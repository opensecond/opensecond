//! Nightly memory review runtime service owned by [`crate::BriefingsPlugin`].

use std::sync::Arc;

use jiff::civil::{Time, Weekday};
use jiff::tz::TimeZone;
use opensecond_core::Clock;
use opensecond_core::memory::learning::{TRIAL_DAYS, TrialJudge};
use tokio_util::sync::CancellationToken;

use crate::host::{BriefingsHostError, NightlyHost};
use crate::nightly::{
    NIGHTLY_AT, NIGHTLY_WEEKLY, NightlyPlanInput, duration_until_next, is_nightly_due,
    plan_nightly_review,
};
use crate::service::BriefingsService;

/// Kernel setting key controlling whether nightly memory review runs.
pub const NIGHTLY_ON_KEY: &str = "memoryNightly";
/// When it runs, in the server's time zone.
pub const AT: Time = NIGHTLY_AT;
/// The day the weekly card comes with it.
pub const WEEKLY: Weekday = NIGHTLY_WEEKLY;

/// Why a night's review stopped.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NightlyError {
    /// A host port failed.
    #[error("{0}")]
    Host(#[from] BriefingsHostError),
}

/// Outcome of a single nightly review pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Night {
    /// The trial rules kept, by id.
    pub kept: Vec<i64>,
    /// The trial rules left for the weekly card, by id.
    pub held: Vec<i64>,
    /// Number of candidate corrections sent for triage.
    pub triage: usize,
    /// Whether the weekly card was requested.
    pub weekly: bool,
    /// Prompt posted to Main room, if any.
    pub asked: Option<String>,
}

/// Runs nightly memory review passes and records executions in `BriefingsService`.
#[derive(Clone, Debug)]
pub struct NightlyService {
    host: Arc<dyn NightlyHost>,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
    briefings: Option<BriefingsService>,
}

impl NightlyService {
    /// Creates a [`NightlyService`] over `host`, `clock`, and `zone`.
    #[must_use]
    pub fn new(host: Arc<dyn NightlyHost>, clock: Arc<dyn Clock>, zone: TimeZone) -> Self {
        Self {
            host,
            clock,
            zone,
            briefings: None,
        }
    }

    #[must_use]
    pub(crate) fn with_briefings_service(mut self, briefings: BriefingsService) -> Self {
        self.briefings = Some(briefings);
        self
    }

    /// Whether the nightly review runs.
    ///
    /// # Errors
    ///
    /// [`BriefingsHostError`].
    pub async fn is_on(&self) -> Result<bool, BriefingsHostError> {
        if let Some(briefings) = &self.briefings
            && briefings.is_initialized()
            && let Ok(Some(enabled)) = briefings.nightly_review_enabled_override().await
        {
            return Ok(enabled);
        }
        Ok(self.host.get_bool(NIGHTLY_ON_KEY).await?.unwrap_or(true))
    }

    /// Turns the nightly review on or off, synchronizing kernel setting and plugin config.
    ///
    /// # Errors
    ///
    /// [`BriefingsHostError`].
    pub async fn set_on(&self, on: bool) -> Result<(), BriefingsHostError> {
        self.host.set_bool(NIGHTLY_ON_KEY, on).await?;
        if let Some(briefings) = &self.briefings
            && briefings.is_initialized()
            && let Err(error) = briefings.sync_nightly_review_enabled(on).await
        {
            tracing::warn!(%error, "nightly review: failed syncing toggle to briefings plugin");
        }
        Ok(())
    }

    /// Runs one night's review now.
    ///
    /// # Errors
    ///
    /// [`NightlyError`].
    pub async fn run(&self) -> Result<Night, NightlyError> {
        self.run_with_day(None).await
    }

    async fn run_with_day(&self, day: Option<&str>) -> Result<Night, NightlyError> {
        let now = self.clock.now();
        self.host.refresh_profile().await?;

        let corrections = self.host.corrections(TRIAL_DAYS * 2).await?;
        let trials = self.host.trials().await?;
        let untriaged = self.host.untriaged(TRIAL_DAYS).await?;
        let pending_facts = self.host.pending_facts().await?;

        let plan = plan_nightly_review(NightlyPlanInput {
            now,
            zone: self.zone.clone(),
            trials,
            corrections,
            untriaged,
            pending_facts,
        });

        let mut night = Night {
            kept: Vec::new(),
            held: plan.held,
            triage: plan.triage,
            weekly: plan.weekly,
            asked: None,
        };
        for id in plan.to_keep {
            if self
                .host
                .keep_trial(id, TrialJudge::Review)
                .await?
                .is_some()
            {
                night.kept.push(id);
            }
        }
        if let Some(brief) = plan.prompt {
            match self.host.post_main_message(brief.clone()).await {
                Ok(()) => night.asked = Some(brief),
                Err(error) => {
                    tracing::warn!(%error, "the nightly memory review could not ask the assistant");
                }
            }
        }

        if let Some(briefings) = &self.briefings
            && briefings.is_initialized()
            && let Err(error) = briefings
                .record_nightly_review_run(
                    night.kept.len(),
                    night.held.len(),
                    night.triage,
                    night.weekly,
                    night.asked.is_some(),
                    day,
                )
                .await
        {
            tracing::warn!(%error, "nightly review: failed recording run in briefings plugin");
        }
        Ok(night)
    }

    /// Runs the review every night at [`AT`] until `stop`.
    pub async fn keep_running(self, stop: CancellationToken) {
        loop {
            if let Err(error) = self.run_if_due().await {
                tracing::warn!(%error, "the nightly memory review failed; it runs again tomorrow");
            }
            let wait = duration_until_next(self.clock.now(), &self.zone);
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    async fn run_if_due(&self) -> Result<(), NightlyError> {
        if !self.is_on().await? {
            return Ok(());
        }
        let now = self.clock.now();
        let last = self.host.get_last_day().await?;
        let Some(today) = is_nightly_due(now, &self.zone, last.as_deref()) else {
            return Ok(());
        };
        let night = self.run_with_day(Some(&today)).await?;
        tracing::info!(
            kept = night.kept.len(),
            held = night.held.len(),
            triage = night.triage,
            weekly = night.weekly,
            "the nightly memory review ran"
        );
        self.host.set_last_day(&today).await?;
        Ok(())
    }
}
