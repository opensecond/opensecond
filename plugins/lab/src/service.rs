//! Developer Mode Lab orchestration service over [`LabStorage`].

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use opensecond_api::lab::{
    LAB_DEFAULT_DAYS, LAB_DEFAULT_LIMIT, LAB_MAX_DAYS, LAB_MAX_LIMIT, LAB_NOTE_MAX_CHARS, LabLabel,
    LabLabelRequest, LabLabels, LabReplay, LabReplayRequest, LabScoreboard, LabSource, LabStage,
    LabThresholds, LabTrace, LabTraceQuery, LabVerdict,
};
use opensecond_core::Clock;

use crate::host::{
    BeliefStateStats, BeliefsReceiptRow, CompactTurnRow, FocusEventRow, LabStorage,
    LabStorageError, MAX_LAB_LABELS, PerceiveDecisionRow, StoredLabLabel, WakeCounts,
    WakeReceiptRow,
};
use crate::math::{
    CascadeThresholds, DecisionMath, RouteMath, RouterThresholds, decision_math, route_math,
};
use crate::receipts::{self, Receipt};
use crate::replay;
use crate::score;

/// Most receipts read from one stage for one window.
const READ_CAP: u64 = 20_000;

/// Prefixes allowed on labeled receipt ids.
const RECEIPT_PREFIXES: &[&str] = &["perceive:", "focus:", "beliefs:", "wake:", "compact:"];

/// Longest receipt id accepted.
const MAX_RECEIPT_ID: usize = 200;

/// Why a Lab request was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum LabError {
    /// Request validation failure.
    #[error("{0}")]
    Invalid(String),
    /// Backing storage failure.
    #[error(transparent)]
    Storage(#[from] LabStorageError),
}

/// Time window ending at `now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Window {
    pub(crate) days: u32,
    pub(crate) since: Timestamp,
}

impl Window {
    /// Returns the last `days` before `now` (default 7, clamped `1..=90`).
    pub(crate) fn last(days: Option<u32>, now: Timestamp) -> Self {
        let days = days.unwrap_or(LAB_DEFAULT_DAYS).clamp(1, LAB_MAX_DAYS);
        let since = now
            .checked_sub(SignedDuration::from_hours(i64::from(days) * 24))
            .unwrap_or(Timestamp::UNIX_EPOCH);
        Self { days, since }
    }

    pub(crate) fn since_secs(self) -> i64 {
        self.since.as_second()
    }
}

/// All gate records gathered for a window with decoded math.
#[derive(Debug, Default)]
pub(crate) struct Collected {
    pub(crate) perceive: Vec<(PerceiveDecisionRow, Option<DecisionMath>)>,
    pub(crate) focus: Vec<(FocusEventRow, Option<RouteMath>)>,
    pub(crate) beliefs: Vec<BeliefsReceiptRow>,
    pub(crate) labels: BTreeMap<String, StoredLabLabel>,
    pub(crate) state: Option<BeliefStateStats>,
    pub(crate) cascade: Option<CascadeThresholds>,
    pub(crate) router: Option<RouterThresholds>,
    pub(crate) wake: WakeCounts,
    pub(crate) wake_receipts: Vec<WakeReceiptRow>,
    pub(crate) compact_turns: Vec<CompactTurnRow>,
}

impl Collected {
    pub(crate) fn cascade(&self) -> CascadeThresholds {
        self.cascade
            .unwrap_or_else(|| CascadeThresholds::current(None))
    }

    pub(crate) fn router(&self) -> RouterThresholds {
        self.router
            .unwrap_or_else(|| RouterThresholds::current(None))
    }

    pub(crate) fn verdict_of(&self, id: &str) -> Option<LabVerdict> {
        self.labels
            .get(id)
            .and_then(|label| LabVerdict::from_name(&label.verdict))
    }

    pub(crate) fn thresholds(&self) -> LabThresholds {
        thresholds_of(&self.cascade(), &self.router())
    }

    pub(crate) fn receipts(&self) -> Vec<Receipt> {
        let cascade = self.cascade();
        let router = self.router();
        let mut all: Vec<Receipt> = self
            .perceive
            .iter()
            .map(|(row, math)| receipts::perceive(row, math.as_ref(), &cascade))
            .chain(
                self.focus
                    .iter()
                    .map(|(row, math)| receipts::focus(row, math.as_ref(), &router)),
            )
            .chain(self.beliefs.iter().map(receipts::beliefs))
            .chain(self.wake_receipts.iter().map(receipts::wake))
            .chain(self.compact_turns.iter().filter_map(receipts::compact))
            .collect();
        for receipt in &mut all {
            receipt.view.label = self.labels.get(&receipt.view.id).and_then(label_view);
        }
        all.sort_by(|a, b| {
            b.view
                .at
                .cmp(&a.view.at)
                .then_with(|| a.view.id.cmp(&b.view.id))
        });
        all
    }
}

pub(crate) fn thresholds_of(
    cascade: &CascadeThresholds,
    router: &RouterThresholds,
) -> LabThresholds {
    LabThresholds {
        tau_low: cascade.tau_low,
        tau_high: cascade.tau_high,
        min_mutation_margin: cascade.min_mutation_margin,
        stickiness_kappa: router.stickiness_kappa,
        attach_threshold: router.attach_threshold,
        min_margin: router.min_margin,
        new_topic_threshold: router.new_topic_threshold,
        calibration_n: u64::try_from(cascade.calibration_n).unwrap_or(u64::MAX),
    }
}

fn label_view(label: &StoredLabLabel) -> Option<LabLabel> {
    Some(LabLabel {
        receipt_id: label.receipt_id.clone(),
        verdict: LabVerdict::from_name(&label.verdict)?,
        note: label.note.clone(),
        at: label.at.as_second(),
    })
}

/// Developer Mode Lab service over a [`LabStorage`] adapter.
#[derive(Clone, Debug)]
pub struct LabService {
    storage: Arc<dyn LabStorage>,
    clock: Arc<dyn Clock>,
    quiet_turn_line: String,
}

impl LabService {
    /// Creates a new [`LabService`] backed by `storage`, `clock`, and the log line identifying
    /// quiet event turns.
    #[must_use]
    pub fn new(
        storage: Arc<dyn LabStorage>,
        clock: Arc<dyn Clock>,
        quiet_turn_line: impl Into<String>,
    ) -> Self {
        Self {
            storage,
            clock,
            quiet_turn_line: quiet_turn_line.into(),
        }
    }

    /// Current timestamp from the service clock.
    #[must_use]
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    async fn collect(&self, window: Window) -> Result<Collected, LabStorageError> {
        let since = window.since_secs();
        let perceive = self
            .storage
            .perceive_decisions(since, READ_CAP)
            .await?
            .into_iter()
            .map(|row| {
                let math = decision_math(&row.decision_json);
                (row, math)
            })
            .collect();
        let focus = self
            .storage
            .focus_events(since, READ_CAP)
            .await?
            .into_iter()
            .map(|row| {
                let math = route_math(&row.payload_json);
                (row, math)
            })
            .collect();
        let beliefs = self.storage.beliefs_receipts(since, READ_CAP).await?;
        let labels = self.storage.label_map().await?;
        let state = self.storage.beliefs_state_stats().await?;
        let cascade = Some(CascadeThresholds::current(
            self.storage.perceive_snapshot().await?.as_deref(),
        ));
        let router = Some(RouterThresholds::current(
            self.storage.focus_snapshot().await?.as_deref(),
        ));
        let wake = self
            .storage
            .wake_counts(window.since, &self.quiet_turn_line)
            .await?;
        let wake_receipts = self.storage.wake_receipts(since, READ_CAP).await?;
        let compact_turns = self.storage.compact_turns(since, READ_CAP).await?;
        Ok(Collected {
            perceive,
            focus,
            beliefs,
            labels,
            state,
            cascade,
            router,
            wake,
            wake_receipts,
            compact_turns,
        })
    }

    /// Returns receipts matching `query`, newest first.
    ///
    /// # Errors
    ///
    /// [`LabStorageError`] when reading backing storage fails.
    pub async fn trace(
        &self,
        query: &LabTraceQuery,
        now: Timestamp,
    ) -> Result<LabTrace, LabStorageError> {
        let window = Window::last(query.days, now);
        let collected = self.collect(window).await?;
        let all = collected.receipts();
        let count = |stage: LabStage| all.iter().filter(|r| r.view.stage == stage).count();
        let sources = [
            LabStage::Perceive,
            LabStage::Ground,
            LabStage::Revision,
            LabStage::Focus,
            LabStage::Wake,
            LabStage::Compact,
        ]
        .into_iter()
        .map(|stage| LabSource {
            stage,
            receipts: u64::try_from(count(stage)).unwrap_or(u64::MAX),
            live: !matches!(stage, LabStage::Ground),
        })
        .collect();
        let needle = query
            .q
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_lowercase);
        let matching: Vec<Receipt> = all
            .into_iter()
            .filter(|r| query.stage.is_none_or(|stage| r.view.stage == stage))
            .filter(|r| !query.anomalies.unwrap_or(false) || r.view.anomaly)
            .filter(|r| !query.unlabeled.unwrap_or(false) || r.view.label.is_none())
            .filter(|r| !query.decisions.unwrap_or(false) || r.view.gate_decision)
            .filter(|r| query.message.is_none_or(|m| r.view.message_id == Some(m)))
            .filter(|r| needle.as_deref().is_none_or(|q| r.matches(q)))
            .collect();
        let limit = usize::try_from(
            query
                .limit
                .unwrap_or(LAB_DEFAULT_LIMIT)
                .clamp(1, LAB_MAX_LIMIT),
        )
        .unwrap_or(usize::MAX);
        Ok(LabTrace {
            days: window.days,
            since: window.since_secs(),
            total: u64::try_from(matching.len()).unwrap_or(u64::MAX),
            receipts: matching.into_iter().take(limit).map(|r| r.view).collect(),
            sources,
            thresholds: collected.thresholds(),
        })
    }

    /// Saves or replaces the owner's verdict on a receipt.
    ///
    /// # Errors
    ///
    /// [`LabError::Invalid`] for invalid receipt ids or notes; [`LabError::Storage`] on storage failure.
    pub async fn label(
        &self,
        request: &LabLabelRequest,
        now: Timestamp,
    ) -> Result<LabLabel, LabError> {
        let id = request.receipt_id.trim();
        if id.is_empty()
            || id.len() > MAX_RECEIPT_ID
            || !RECEIPT_PREFIXES
                .iter()
                .any(|p| id.starts_with(p) && id.len() > p.len())
        {
            return Err(LabError::Invalid(
                "receiptId must name a receipt (perceive:, focus:, beliefs:, wake: or compact:)"
                    .to_owned(),
            ));
        }
        let note = request
            .note
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty());
        if note.is_some_and(|n| n.chars().count() > LAB_NOTE_MAX_CHARS) {
            return Err(LabError::Invalid(format!(
                "a note is at most {LAB_NOTE_MAX_CHARS} characters"
            )));
        }
        let kept = self
            .storage
            .save_label(id, request.verdict.as_str(), note, now)
            .await?;
        label_view(&kept).ok_or_else(|| LabError::Invalid("unknown verdict".to_owned()))
    }

    /// Lists all saved labels, newest first.
    ///
    /// # Errors
    ///
    /// [`LabStorageError`] when reading backing storage fails.
    pub async fn labels(&self) -> Result<LabLabels, LabStorageError> {
        Ok(LabLabels {
            labels: self
                .storage
                .labels(MAX_LAB_LABELS)
                .await?
                .iter()
                .filter_map(label_view)
                .collect(),
        })
    }

    /// Computes the window scoreboard.
    ///
    /// # Errors
    ///
    /// [`LabStorageError`] when reading backing storage fails.
    pub async fn scoreboard(
        &self,
        days: Option<u32>,
        now: Timestamp,
    ) -> Result<LabScoreboard, LabStorageError> {
        let window = Window::last(days, now);
        let collected = self.collect(window).await?;
        Ok(score::scoreboard(window, &collected))
    }

    /// Replays the window under candidate thresholds without modifying live state.
    ///
    /// # Errors
    ///
    /// [`LabError::Invalid`] for out-of-range thresholds; [`LabError::Storage`] on storage failure.
    pub async fn replay(
        &self,
        request: &LabReplayRequest,
        now: Timestamp,
    ) -> Result<LabReplay, LabError> {
        let window = Window::last(request.days, now);
        let collected = self.collect(window).await?;
        replay::replay(window, &collected, request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_clamped_to_one_to_ninety_days() {
        let now: Timestamp = "2026-12-10T12:00:00Z".parse().unwrap();
        assert_eq!(Window::last(None, now).days, 7);
        assert_eq!(Window::last(Some(0), now).days, 1);
        assert_eq!(Window::last(Some(400), now).days, 90);
        assert_eq!(
            Window::last(Some(1), now).since,
            "2026-12-09T12:00:00Z".parse::<Timestamp>().unwrap()
        );
    }
}
