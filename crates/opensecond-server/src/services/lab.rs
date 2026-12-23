//! Kernel adapter bridging `opensecond-plugin-lab` to `opensecond-db::LabStore` and
//! `opensecond-plugin-beliefs`'s snapshot decoder.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::Clock;
use opensecond_db::LabStore;
use opensecond_plugin_lab::{
    BeliefStateStats, BeliefsReceiptRow, CompactTurnRow, FocusEventRow, LabStorage,
    LabStorageError, PerceiveDecisionRow, StoredLabLabel, WakeCounts, WakeReceiptRow,
};
pub use opensecond_plugin_lab::{LabError, LabService};

use crate::services::talk::QUIET_TURN_LINE;

/// Builds a [`LabService`] backed by `store` and `clock`.
#[must_use]
pub fn build_lab_service(store: LabStore, clock: Arc<dyn Clock>) -> LabService {
    LabService::new(Arc::new(KernelLabStorage(store)), clock, QUIET_TURN_LINE)
}

#[derive(Clone, Debug)]
struct KernelLabStorage(LabStore);

#[expect(
    clippy::needless_pass_by_value,
    reason = "passed directly to Result::map_err"
)]
fn err_map(err: opensecond_db::DbError) -> LabStorageError {
    LabStorageError(err.to_string())
}

fn map_label(label: opensecond_db::LabLabel) -> StoredLabLabel {
    StoredLabLabel {
        receipt_id: label.receipt_id,
        verdict: label.verdict,
        note: label.note,
        at: label.at,
    }
}

impl LabStorage for KernelLabStorage {
    fn perceive_decisions(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<PerceiveDecisionRow>, LabStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .perceive_decisions(since_secs, limit)
                .await
                .map_err(err_map)?
                .into_iter()
                .map(|r| PerceiveDecisionRow {
                    decision_id: r.decision_id,
                    room_id: r.room_id,
                    message_id: r.message_id,
                    social_tone: r.social_tone,
                    dialogue_act: r.dialogue_act,
                    modality: r.modality,
                    cascade_action: r.cascade_action,
                    calibrated_confidence: r.calibrated_confidence,
                    mutated_claims: r.mutated_claims,
                    quarantined_claims: r.quarantined_claims,
                    requires_escalation: r.requires_escalation,
                    saturated: r.saturated,
                    decision_json: r.decision_json,
                    created_at_secs: r.created_at_secs,
                })
                .collect())
        })
    }

    fn perceive_snapshot(&self) -> BoxFuture<'_, Result<Option<String>, LabStorageError>> {
        Box::pin(async move { self.0.perceive_snapshot().await.map_err(err_map) })
    }

    fn focus_events(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<FocusEventRow>, LabStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .focus_events(since_secs, limit)
                .await
                .map_err(err_map)?
                .into_iter()
                .map(|r| FocusEventRow {
                    id: r.id,
                    scope_id: r.scope_id,
                    kind: r.kind,
                    summary: r.summary,
                    payload_json: r.payload_json,
                    created_at_secs: r.created_at_secs,
                })
                .collect())
        })
    }

    fn focus_snapshot(&self) -> BoxFuture<'_, Result<Option<String>, LabStorageError>> {
        Box::pin(async move { self.0.focus_snapshot().await.map_err(err_map) })
    }

    fn beliefs_receipts(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<BeliefsReceiptRow>, LabStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .beliefs_receipts(since_secs, limit)
                .await
                .map_err(err_map)?
                .into_iter()
                .map(|r| BeliefsReceiptRow {
                    event_id: r.event_id,
                    task_id: r.task_id,
                    outcome: r.outcome,
                    label: r.label,
                    note: r.note,
                    at_secs: r.at_secs,
                })
                .collect())
        })
    }

    fn beliefs_state_stats(
        &self,
    ) -> BoxFuture<'_, Result<Option<BeliefStateStats>, LabStorageError>> {
        Box::pin(async move {
            let raw = self.0.beliefs_state().await.map_err(err_map)?;
            Ok(raw
                .as_deref()
                .and_then(opensecond_plugin_beliefs::lab::state_stats)
                .map(|s| BeliefStateStats {
                    linked_entities: s.linked_entities,
                    open_asks: s.open_asks,
                    settled_asks: s.settled_asks,
                    active_claims: s.active_claims,
                    held_claims: s.held_claims,
                    superseded_claims: s.superseded_claims,
                    retracted_claims: s.retracted_claims,
                    contested_claims: s.contested_claims,
                }))
        })
    }

    fn wake_counts<'a>(
        &'a self,
        since: Timestamp,
        quiet_line: &'a str,
    ) -> BoxFuture<'a, Result<WakeCounts, LabStorageError>> {
        Box::pin(async move {
            let counts = self
                .0
                .wake_counts(since, quiet_line)
                .await
                .map_err(err_map)?;
            Ok(WakeCounts {
                event_turns: counts.event_turns,
                quiet_turns: counts.quiet_turns,
            })
        })
    }

    fn wake_receipts(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<WakeReceiptRow>, LabStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .wake_receipts(since_secs, limit)
                .await
                .map_err(err_map)?
                .into_iter()
                .map(|r| WakeReceiptRow {
                    receipt_id: r.receipt_id,
                    room_id: r.room_id,
                    created_at_secs: r.created_at_secs,
                    mode: r.mode,
                    verdict: r.verdict,
                    applied: r.applied,
                    event_count: r.event_count,
                    kinds: r.kinds,
                    benefit: r.benefit,
                    measured_cost: r.measured_cost,
                    base_cost: r.base_cost,
                    quiet: r.quiet,
                    message_id: r.message_id,
                    outcome: r.outcome,
                    tool_count: r.tool_count,
                    detail_json: r.detail_json,
                })
                .collect())
        })
    }

    fn compact_turns(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<CompactTurnRow>, LabStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .compact_turns(since_secs, limit)
                .await
                .map_err(err_map)?
                .into_iter()
                .map(|r| CompactTurnRow {
                    id: r.id,
                    room_id: r.room_id,
                    session_id: r.session_id,
                    turn_index: r.turn_index,
                    message_id: r.message_id,
                    at_secs: r.at_secs,
                    mode: r.mode,
                    model: r.model,
                    input_tokens: r.input_tokens,
                    cache_read_tokens: r.cache_read_tokens,
                    cache_write_tokens: r.cache_write_tokens,
                    cache_write_1h_tokens: r.cache_write_1h_tokens,
                    output_tokens: r.output_tokens,
                    api_calls: r.api_calls,
                    context_tokens: r.context_tokens,
                    compacted: r.compacted,
                    fresh_session: r.fresh_session,
                    decision: r.decision,
                    action: r.action,
                    net_saving_usd: r.net_saving_usd,
                    tokens_saved_per_turn: r.tokens_saved_per_turn,
                    receipt_json: r.receipt_json,
                })
                .collect())
        })
    }

    fn label_map(
        &self,
    ) -> BoxFuture<'_, Result<BTreeMap<String, StoredLabLabel>, LabStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .label_map()
                .await
                .map_err(err_map)?
                .into_iter()
                .map(|(k, v)| (k, map_label(v)))
                .collect())
        })
    }

    fn labels(&self, limit: u64) -> BoxFuture<'_, Result<Vec<StoredLabLabel>, LabStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .labels(limit)
                .await
                .map_err(err_map)?
                .into_iter()
                .map(map_label)
                .collect())
        })
    }

    fn save_label<'a>(
        &'a self,
        receipt_id: &'a str,
        verdict: &'a str,
        note: Option<&'a str>,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<StoredLabLabel, LabStorageError>> {
        Box::pin(async move {
            self.0
                .put_label(receipt_id, verdict, note, at)
                .await
                .map(map_label)
                .map_err(err_map)
        })
    }
}
