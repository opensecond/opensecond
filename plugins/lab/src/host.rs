//! Domain-neutral storage port and row DTOs for the Developer Mode Lab plugin.

use std::collections::BTreeMap;
use std::fmt;

use futures_util::future::BoxFuture;
use jiff::Timestamp;

/// Maximum number of stored Lab labels returned in one read.
pub const MAX_LAB_LABELS: u64 = 5_000;

/// Error returned by [`LabStorage`] operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct LabStorageError(pub String);

/// One stored owner verdict on a receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredLabLabel {
    /// The labeled receipt identifier.
    pub receipt_id: String,
    /// The verdict wire name.
    pub verdict: String,
    /// Optional owner note.
    pub note: Option<String>,
    /// When the label was saved.
    pub at: Timestamp,
}

/// One stored Perceive decision row.
#[derive(Clone, Debug, PartialEq)]
pub struct PerceiveDecisionRow {
    /// Decision identifier.
    pub decision_id: String,
    /// Room associated with the decision, if any.
    pub room_id: Option<i64>,
    /// Message associated with the decision, if any.
    pub message_id: Option<i64>,
    /// Perceived social tone.
    pub social_tone: String,
    /// Perceived dialogue act, if parsed.
    pub dialogue_act: Option<String>,
    /// Perceived modality, if parsed.
    pub modality: Option<String>,
    /// Cascade verdict (`accept_local`, `escalate`, or `abstain`).
    pub cascade_action: String,
    /// Calibrated confidence score.
    pub calibrated_confidence: f64,
    /// Count of claims admitted to mutate beliefs.
    pub mutated_claims: i64,
    /// Count of quarantined claims.
    pub quarantined_claims: i64,
    /// Whether escalation to a stronger model was required.
    pub requires_escalation: bool,
    /// Whether forced syntax masked low decision confidence.
    pub saturated: bool,
    /// Raw serialized decision JSON.
    pub decision_json: String,
    /// Creation timestamp (epoch seconds).
    pub created_at_secs: i64,
}

/// One stored Focus event row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusEventRow {
    /// Event identifier.
    pub id: i64,
    /// Scope identifier (`room:<id>`).
    pub scope_id: String,
    /// Event kind (`stack_updated`, `candidate_created`, `abstained`, etc.).
    pub kind: String,
    /// One-line event summary.
    pub summary: String,
    /// Raw serialized payload JSON.
    pub payload_json: String,
    /// Creation timestamp (epoch seconds).
    pub created_at_secs: i64,
}

/// One stored Beliefs receipt row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeliefsReceiptRow {
    /// Receipt event identifier.
    pub event_id: String,
    /// Task identifier referenced by the ask.
    pub task_id: i64,
    /// Outcome (`withdrawn`, `already_closed`, or `may_be_stale`).
    pub outcome: String,
    /// Ask label.
    pub label: String,
    /// Explanation of what settled the ask.
    pub note: String,
    /// Event timestamp (epoch seconds).
    pub at_secs: i64,
}

/// Counts over the stored Beliefs state snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BeliefStateStats {
    /// Linked entities (tasks, pull requests, releases, builds).
    pub linked_entities: u64,
    /// Asks still watched.
    pub open_asks: u64,
    /// Asks already settled.
    pub settled_asks: u64,
    /// Claims believed now.
    pub active_claims: u64,
    /// Claims recorded as held.
    pub held_claims: u64,
    /// Claims replaced by newer revisions.
    pub superseded_claims: u64,
    /// Withdrawn claims.
    pub retracted_claims: u64,
    /// Claims in unresolved conflict.
    pub contested_claims: u64,
}

/// One stored Wake gate receipt row.
#[derive(Clone, Debug, PartialEq)]
pub struct WakeReceiptRow {
    /// Receipt identifier.
    pub receipt_id: String,
    /// Room identifier.
    pub room_id: i64,
    /// Creation timestamp (epoch seconds).
    pub created_at_secs: i64,
    /// Mode (`off`, `shadow`, or `active`).
    pub mode: String,
    /// Verdict (`wake`, `ask`, `defer`, or `drop`).
    pub verdict: String,
    /// Applied decision (`wake`, `ask`, or `hold`).
    pub applied: String,
    /// Number of events in the batch.
    pub event_count: i64,
    /// Comma-separated event kinds.
    pub kinds: String,
    /// Total batch benefit.
    pub benefit: f64,
    /// Measured wake cost plus lowest source offset.
    pub measured_cost: f64,
    /// Base wake cost in effect.
    pub base_cost: f64,
    /// Whether quiet hours applied.
    pub quiet: bool,
    /// Posted message identifier, once known.
    pub message_id: Option<i64>,
    /// Turn outcome (`replied`, `worked`, `no_reply`, or `cut`), once known.
    pub outcome: Option<String>,
    /// Tool call count during the turn.
    pub tool_count: Option<i64>,
    /// Raw serialized receipt detail JSON.
    pub detail_json: String,
}

/// Wake event turn counts for the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WakeCounts {
    /// Event lines posted in chats.
    pub event_turns: u64,
    /// Event turns ending quietly.
    pub quiet_turns: u64,
}

/// One stored Compact turn row.
#[derive(Clone, Debug, PartialEq)]
pub struct CompactTurnRow {
    /// Row identifier.
    pub id: i64,
    /// Room identifier.
    pub room_id: i64,
    /// Session identifier, if known.
    pub session_id: Option<String>,
    /// Turn index in the room/session.
    pub turn_index: i64,
    /// Posted message identifier, if any.
    pub message_id: Option<i64>,
    /// Turn completion timestamp (epoch seconds).
    pub at_secs: i64,
    /// Mode (`off`, `shadow`, or `active`).
    pub mode: String,
    /// Model name, if reported.
    pub model: Option<String>,
    /// Uncached input tokens.
    pub input_tokens: i64,
    /// Cache read tokens.
    pub cache_read_tokens: i64,
    /// 5-minute cache write tokens.
    pub cache_write_tokens: i64,
    /// 1-hour cache write tokens.
    pub cache_write_1h_tokens: i64,
    /// Output tokens generated.
    pub output_tokens: i64,
    /// API calls inside the turn.
    pub api_calls: i64,
    /// Context size after the turn.
    pub context_tokens: i64,
    /// Whether auto-compaction fired.
    pub compacted: bool,
    /// Whether a fresh session started.
    pub fresh_session: bool,
    /// Trigger decision (`fire` or `hold`), when scored.
    pub decision: Option<String>,
    /// Trigger action wire name, when scored.
    pub action: Option<String>,
    /// Predicted net USD savings, when scored.
    pub net_saving_usd: Option<f64>,
    /// Predicted tokens saved per turn, when scored.
    pub tokens_saved_per_turn: Option<i64>,
    /// Raw serialized compact receipt JSON, when scored.
    pub receipt_json: Option<String>,
}

/// Read-only gate receipt access plus label persistence for [`crate::LabService`].
pub trait LabStorage: fmt::Debug + Send + Sync {
    /// Perceive decisions created at or after `since_secs`, newest first.
    fn perceive_decisions(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<PerceiveDecisionRow>, LabStorageError>>;

    /// Current serialized Perceive engine snapshot, if persisted.
    fn perceive_snapshot(&self) -> BoxFuture<'_, Result<Option<String>, LabStorageError>>;

    /// Focus events created at or after `since_secs`, newest first.
    fn focus_events(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<FocusEventRow>, LabStorageError>>;

    /// Current serialized Focus engine snapshot, if persisted.
    fn focus_snapshot(&self) -> BoxFuture<'_, Result<Option<String>, LabStorageError>>;

    /// Beliefs receipts created at or after `since_secs`, newest first.
    fn beliefs_receipts(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<BeliefsReceiptRow>, LabStorageError>>;

    /// Aggregate counts over the current Beliefs state, if available.
    fn beliefs_state_stats(
        &self,
    ) -> BoxFuture<'_, Result<Option<BeliefStateStats>, LabStorageError>>;

    /// Event and quiet turn counts since `since`.
    fn wake_counts<'a>(
        &'a self,
        since: Timestamp,
        quiet_line: &'a str,
    ) -> BoxFuture<'a, Result<WakeCounts, LabStorageError>>;

    /// Wake gate receipts created at or after `since_secs`, newest first.
    fn wake_receipts(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<WakeReceiptRow>, LabStorageError>>;

    /// Compact turn rows completed at or after `since_secs`, newest first.
    fn compact_turns(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<CompactTurnRow>, LabStorageError>>;

    /// All stored labels keyed by receipt identifier.
    fn label_map(&self)
    -> BoxFuture<'_, Result<BTreeMap<String, StoredLabLabel>, LabStorageError>>;

    /// Stored labels ordered newest first, capped at `limit`.
    fn labels(&self, limit: u64) -> BoxFuture<'_, Result<Vec<StoredLabLabel>, LabStorageError>>;

    /// Persists or replaces a label verdict for `receipt_id`.
    fn save_label<'a>(
        &'a self,
        receipt_id: &'a str,
        verdict: &'a str,
        note: Option<&'a str>,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<StoredLabLabel, LabStorageError>>;
}

/// Empty no-op [`LabStorage`] used in tests or before binding.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoLabStorage;

impl LabStorage for NoLabStorage {
    fn perceive_decisions(
        &self,
        _since_secs: i64,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<PerceiveDecisionRow>, LabStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn perceive_snapshot(&self) -> BoxFuture<'_, Result<Option<String>, LabStorageError>> {
        Box::pin(async { Ok(None) })
    }

    fn focus_events(
        &self,
        _since_secs: i64,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<FocusEventRow>, LabStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn focus_snapshot(&self) -> BoxFuture<'_, Result<Option<String>, LabStorageError>> {
        Box::pin(async { Ok(None) })
    }

    fn beliefs_receipts(
        &self,
        _since_secs: i64,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<BeliefsReceiptRow>, LabStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn beliefs_state_stats(
        &self,
    ) -> BoxFuture<'_, Result<Option<BeliefStateStats>, LabStorageError>> {
        Box::pin(async { Ok(None) })
    }

    fn wake_counts<'a>(
        &'a self,
        _since: Timestamp,
        _quiet_line: &'a str,
    ) -> BoxFuture<'a, Result<WakeCounts, LabStorageError>> {
        Box::pin(async { Ok(WakeCounts::default()) })
    }

    fn wake_receipts(
        &self,
        _since_secs: i64,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<WakeReceiptRow>, LabStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn compact_turns(
        &self,
        _since_secs: i64,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<CompactTurnRow>, LabStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn label_map(
        &self,
    ) -> BoxFuture<'_, Result<BTreeMap<String, StoredLabLabel>, LabStorageError>> {
        Box::pin(async { Ok(BTreeMap::new()) })
    }

    fn labels(&self, _limit: u64) -> BoxFuture<'_, Result<Vec<StoredLabLabel>, LabStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn save_label<'a>(
        &'a self,
        receipt_id: &'a str,
        verdict: &'a str,
        note: Option<&'a str>,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<StoredLabLabel, LabStorageError>> {
        let receipt_id = receipt_id.to_owned();
        let verdict = verdict.to_owned();
        let note = note.map(str::to_owned);
        Box::pin(async move {
            Ok(StoredLabLabel {
                receipt_id,
                verdict,
                note,
                at,
            })
        })
    }
}
