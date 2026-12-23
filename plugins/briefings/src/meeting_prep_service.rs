//! Meeting prep runtime service owned by [`crate::BriefingsPlugin`].

use std::sync::Arc;
use std::time::Duration;

use opensecond_core::Clock;
use tokio_util::sync::CancellationToken;

use crate::host::{BriefingsHostError, MeetingPrepHost};
use crate::meeting_prep::{MEETING_PREP_TICK, MeetingEventInput, plan_meeting_preps, prep_window};
use crate::service::BriefingsService;

/// Kernel setting key controlling whether meetings get a prep task.
pub const MEETING_PREP_KEY: &str = "meetingPrep";
/// How often the calendar is looked at.
pub const TICK: Duration = MEETING_PREP_TICK;

/// Why a meeting prep look failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PrepError {
    /// Host storage, calendar, or task creation failed.
    #[error("{0}")]
    Host(#[from] BriefingsHostError),
}

/// Prepares the owner for upcoming meetings and records dispatches in `BriefingsService`.
#[derive(Clone, Debug)]
pub struct MeetingPrep {
    host: Arc<dyn MeetingPrepHost>,
    clock: Arc<dyn Clock>,
    briefings: Option<BriefingsService>,
}

impl MeetingPrep {
    /// Creates a [`MeetingPrep`] service backed by `host` and `clock`.
    #[must_use]
    pub fn new(host: Arc<dyn MeetingPrepHost>, clock: Arc<dyn Clock>) -> Self {
        Self {
            host,
            clock,
            briefings: None,
        }
    }

    #[must_use]
    pub(crate) fn with_briefings_service(mut self, briefings: BriefingsService) -> Self {
        self.briefings = Some(briefings);
        self
    }

    /// Whether meeting prep is currently enabled.
    ///
    /// # Errors
    ///
    /// [`BriefingsHostError`].
    pub async fn is_enabled(&self) -> Result<bool, BriefingsHostError> {
        if let Some(briefings) = &self.briefings
            && briefings.is_initialized()
            && let Ok(Some(enabled)) = briefings.meeting_prep_enabled_override().await
        {
            return Ok(enabled);
        }
        Ok(self.host.get_bool(MEETING_PREP_KEY).await?.unwrap_or(true))
    }

    /// Turns meeting prep on or off, synchronizing kernel setting and plugin config.
    ///
    /// # Errors
    ///
    /// [`BriefingsHostError`].
    pub async fn set_enabled(&self, on: bool) -> Result<(), BriefingsHostError> {
        self.host.set_bool(MEETING_PREP_KEY, on).await?;
        if let Some(briefings) = &self.briefings
            && briefings.is_initialized()
            && let Err(error) = briefings.sync_meeting_prep_enabled(on).await
        {
            tracing::warn!(%error, "meeting prep: failed syncing toggle to briefings plugin");
        }
        Ok(())
    }

    /// Runs one meeting prep scan; returns how many prep tasks were created.
    ///
    /// # Errors
    ///
    /// [`PrepError`].
    pub async fn tick(&self) -> Result<usize, PrepError> {
        if !self.is_enabled().await? {
            return Ok(0);
        }
        let now = self.clock.now();
        let (from, to) = prep_window(now);
        let soon = self.host.calendar_starting(from, to).await?;
        if soon.is_empty() {
            return Ok(0);
        }

        let inputs: Vec<MeetingEventInput> =
            soon.iter().map(MeetingEventInput::from_json_map).collect();
        let prepped = self.host.get_prepped().await?;
        let (plans, updated_prepped) = plan_meeting_preps(&inputs, &prepped, self.host.zone());
        if plans.is_empty() {
            return Ok(0);
        }

        self.host.set_prepped(updated_prepped).await?;
        let mut made = 0;
        for plan in plans {
            let dispatch_guard = self
                .briefings
                .as_ref()
                .filter(|b| b.is_initialized())
                .map(|b| b.begin_meeting_prep_dispatch(&plan.task_title));
            let task_id = self
                .host
                .create_prep_task(plan.task_title.clone(), plan.task_body.clone())
                .await?;
            if let Some(briefings) = &self.briefings
                && briefings.is_initialized()
                && let Err(error) = briefings
                    .record_meeting_prep_dispatched(&plan, Some(task_id))
                    .await
            {
                tracing::warn!(%error, "meeting prep: failed recording task in briefings plugin");
            }
            drop(dispatch_guard);
            made += 1;
        }
        Ok(made)
    }

    /// Runs every `every` until `stop`.
    pub async fn keep_ticking(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            if let Err(error) = self.tick().await {
                tracing::warn!(%error, "meeting prep: the calendar wasn't looked at");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use crate::meeting_prep::{MeetingEventInput, format_prep_brief};

    #[test]
    fn the_brief_says_where_and_with_how_many() {
        let Value::Object(event) =
            json!({ "location": "Room 2", "people": 3, "notes": "bring the plan" })
        else {
            return;
        };
        let mut with_title = event;
        with_title.insert("title".to_owned(), Value::String("Review".to_owned()));
        let text = format_prep_brief(&MeetingEventInput::from_json_map(&with_title), "10:00");
        assert!(text.starts_with(
            "The owner has \"Review\" at 10:00, Room 2, with 3 people. Notes: bring the plan \
             Prepare them"
        ));

        let mut plain = Map::new();
        plain.insert("title".to_owned(), Value::String("Call".to_owned()));
        let text = format_prep_brief(&MeetingEventInput::from_json_map(&plain), "09:30");
        assert!(text.starts_with("The owner has \"Call\" at 09:30. Prepare them"));
    }
}
