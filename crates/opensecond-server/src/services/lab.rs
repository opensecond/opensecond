//! Kernel adapter bridging `opensecond-plugin-lab` to `opensecond-db::LabStore`, each gate
//! plugin's namespaced `PluginStore`, and `opensecond-plugin-beliefs`'s snapshot decoder.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::Clock;
use opensecond_db::{LabStore, PluginStore, SqlValue};
use opensecond_plugin_lab::{
    BeliefStateStats, BeliefsReceiptRow, CompactTurnRow, FocusEventRow, LabStorage,
    LabStorageError, PerceiveDecisionRow, StoredLabLabel, WakeCounts, WakeReceiptRow,
};
pub use opensecond_plugin_lab::{LabError, LabService};
use serde_json::Value;

use crate::services::talk::QUIET_TURN_LINE;

/// Builds a [`LabService`] backed by `store` and `clock`.
#[must_use]
pub fn build_lab_service(store: LabStore, clock: Arc<dyn Clock>) -> LabService {
    LabService::new(Arc::new(KernelLabStorage(store)), clock, QUIET_TURN_LINE)
}

#[derive(Clone, Debug)]
struct KernelLabStorage(LabStore);

impl KernelLabStorage {
    fn plugin(&self, id: &str) -> Result<PluginStore, LabStorageError> {
        self.0
            .plugin_store(id)
            .map_err(|err| LabStorageError(err.to_string()))
    }

    async fn beliefs_state(&self) -> Result<Option<String>, LabStorageError> {
        let store = self.plugin("beliefs")?;
        let rows = read(
            &store,
            "SELECT state_json FROM plugin_beliefs_state WHERE id = 1",
            Vec::new(),
        )
        .await?;
        Ok(rows.first().map(|row| text(row, "state_json")))
    }
}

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

/// Runs a read through a plugin's own store; a table the plugin never made reads as no rows.
async fn read(
    store: &PluginStore,
    sql: &str,
    params: Vec<SqlValue>,
) -> Result<Vec<BTreeMap<String, Value>>, LabStorageError> {
    match store.query(sql, params).await {
        Ok(rows) => Ok(rows),
        Err(err) if missing_table(&err) => Ok(Vec::new()),
        Err(err) => Err(LabStorageError(err.to_string())),
    }
}

/// Whether `err` (or what caused it) is SQLite saying the table does not exist.
fn missing_table(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut cause = Some(err);
    while let Some(err) = cause {
        if err.to_string().contains("no such table") {
            return true;
        }
        cause = err.source();
    }
    false
}

fn limit_param(limit: u64) -> SqlValue {
    SqlValue::Integer(i64::try_from(limit).unwrap_or(i64::MAX))
}

fn text(row: &BTreeMap<String, Value>, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .map_or_else(String::new, str::to_owned)
}

fn opt_text(row: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn int(row: &BTreeMap<String, Value>, key: &str) -> Option<i64> {
    row.get(key).and_then(Value::as_i64)
}

fn real(row: &BTreeMap<String, Value>, key: &str) -> f64 {
    row.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn opt_real(row: &BTreeMap<String, Value>, key: &str) -> Option<f64> {
    row.get(key).and_then(Value::as_f64)
}

impl LabStorage for KernelLabStorage {
    fn perceive_decisions(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<PerceiveDecisionRow>, LabStorageError>> {
        Box::pin(async move {
            let store = self.plugin("perceive")?;
            let rows = read(
                &store,
                "SELECT decision_id, room_id, message_id, social_tone, dialogue_act, modality, \
                 cascade_action, calibrated_confidence, mutated_claims, quarantined_claims, \
                 requires_escalation, saturated, decision_json, created_at_secs \
                 FROM plugin_perceive_decisions WHERE created_at_secs >= ? \
                 ORDER BY created_at_secs DESC, decision_id ASC LIMIT ?",
                vec![SqlValue::Integer(since_secs), limit_param(limit)],
            )
            .await?;
            Ok(rows
                .iter()
                .map(|row| PerceiveDecisionRow {
                    decision_id: text(row, "decision_id"),
                    room_id: int(row, "room_id"),
                    message_id: int(row, "message_id"),
                    social_tone: text(row, "social_tone"),
                    dialogue_act: opt_text(row, "dialogue_act"),
                    modality: opt_text(row, "modality"),
                    cascade_action: text(row, "cascade_action"),
                    calibrated_confidence: real(row, "calibrated_confidence"),
                    mutated_claims: int(row, "mutated_claims").unwrap_or_default(),
                    quarantined_claims: int(row, "quarantined_claims").unwrap_or_default(),
                    requires_escalation: int(row, "requires_escalation").unwrap_or_default() != 0,
                    saturated: int(row, "saturated").unwrap_or_default() != 0,
                    decision_json: text(row, "decision_json"),
                    created_at_secs: int(row, "created_at_secs").unwrap_or_default(),
                })
                .collect())
        })
    }

    fn perceive_snapshot(&self) -> BoxFuture<'_, Result<Option<String>, LabStorageError>> {
        Box::pin(async move {
            let store = self.plugin("perceive")?;
            let rows = read(
                &store,
                "SELECT snapshot_json FROM plugin_perceive_snapshots \
                 ORDER BY updated_at_secs DESC LIMIT 1",
                Vec::new(),
            )
            .await?;
            Ok(rows.first().map(|row| text(row, "snapshot_json")))
        })
    }

    fn focus_events(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<FocusEventRow>, LabStorageError>> {
        Box::pin(async move {
            let store = self.plugin("focus")?;
            let rows = read(
                &store,
                "SELECT id, scope_id, kind, summary, payload_json, created_at_secs \
                 FROM plugin_focus_events WHERE created_at_secs >= ? \
                 ORDER BY created_at_secs DESC, id DESC LIMIT ?",
                vec![SqlValue::Integer(since_secs), limit_param(limit)],
            )
            .await?;
            Ok(rows
                .iter()
                .map(|row| FocusEventRow {
                    id: int(row, "id").unwrap_or_default(),
                    scope_id: text(row, "scope_id"),
                    kind: text(row, "kind"),
                    summary: text(row, "summary"),
                    payload_json: text(row, "payload_json"),
                    created_at_secs: int(row, "created_at_secs").unwrap_or_default(),
                })
                .collect())
        })
    }

    fn focus_snapshot(&self) -> BoxFuture<'_, Result<Option<String>, LabStorageError>> {
        Box::pin(async move {
            let store = self.plugin("focus")?;
            let rows = read(
                &store,
                "SELECT snapshot_json FROM plugin_focus_snapshots \
                 ORDER BY updated_at_secs DESC LIMIT 1",
                Vec::new(),
            )
            .await?;
            Ok(rows.first().map(|row| text(row, "snapshot_json")))
        })
    }

    fn beliefs_receipts(
        &self,
        since_secs: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<BeliefsReceiptRow>, LabStorageError>> {
        Box::pin(async move {
            let store = self.plugin("beliefs")?;
            let rows = read(
                &store,
                "SELECT event_id, task_id, outcome, label, note, at_secs \
                 FROM plugin_beliefs_receipts WHERE at_secs >= ? \
                 ORDER BY at_secs DESC, event_id ASC LIMIT ?",
                vec![SqlValue::Integer(since_secs), limit_param(limit)],
            )
            .await?;
            Ok(rows
                .iter()
                .map(|row| BeliefsReceiptRow {
                    event_id: text(row, "event_id"),
                    task_id: int(row, "task_id").unwrap_or_default(),
                    outcome: text(row, "outcome"),
                    label: text(row, "label"),
                    note: text(row, "note"),
                    at_secs: int(row, "at_secs").unwrap_or_default(),
                })
                .collect())
        })
    }

    fn beliefs_state_stats(
        &self,
    ) -> BoxFuture<'_, Result<Option<BeliefStateStats>, LabStorageError>> {
        Box::pin(async move {
            let raw = self.beliefs_state().await?;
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
            let store = self.plugin("wake")?;
            let rows = read(
                &store,
                "SELECT receipt_id, room_id, created_at_secs, mode, verdict, applied, event_count, \
                 kinds, benefit, measured_cost, base_cost, quiet, message_id, outcome, tool_count, \
                 detail_json FROM plugin_wake_receipts WHERE created_at_secs >= ? \
                 ORDER BY created_at_secs DESC, receipt_id ASC LIMIT ?",
                vec![SqlValue::Integer(since_secs), limit_param(limit)],
            )
            .await?;
            Ok(rows
                .iter()
                .map(|row| WakeReceiptRow {
                    receipt_id: text(row, "receipt_id"),
                    room_id: int(row, "room_id").unwrap_or_default(),
                    created_at_secs: int(row, "created_at_secs").unwrap_or_default(),
                    mode: text(row, "mode"),
                    verdict: text(row, "verdict"),
                    applied: text(row, "applied"),
                    event_count: int(row, "event_count").unwrap_or_default(),
                    kinds: text(row, "kinds"),
                    benefit: real(row, "benefit"),
                    measured_cost: real(row, "measured_cost"),
                    base_cost: real(row, "base_cost"),
                    quiet: int(row, "quiet").unwrap_or_default() != 0,
                    message_id: int(row, "message_id"),
                    outcome: opt_text(row, "outcome"),
                    tool_count: int(row, "tool_count"),
                    detail_json: text(row, "detail_json"),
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
            let store = self.plugin("compact")?;
            let rows = read(
                &store,
                "SELECT id, room_id, session_id, turn_index, message_id, at_secs, mode, model, \
                 input_tokens, cache_read_tokens, cache_write_tokens, cache_write_1h_tokens, \
                 output_tokens, api_calls, context_tokens, compacted, fresh_session, decision, \
                 action, net_saving_usd, tokens_saved_per_turn, receipt_json \
                 FROM plugin_compact_turns WHERE at_secs >= ? \
                 ORDER BY at_secs DESC, id DESC LIMIT ?",
                vec![SqlValue::Integer(since_secs), limit_param(limit)],
            )
            .await?;
            Ok(rows
                .iter()
                .map(|row| CompactTurnRow {
                    id: int(row, "id").unwrap_or_default(),
                    room_id: int(row, "room_id").unwrap_or_default(),
                    session_id: opt_text(row, "session_id"),
                    turn_index: int(row, "turn_index").unwrap_or_default(),
                    message_id: int(row, "message_id"),
                    at_secs: int(row, "at_secs").unwrap_or_default(),
                    mode: text(row, "mode"),
                    model: opt_text(row, "model"),
                    input_tokens: int(row, "input_tokens").unwrap_or_default(),
                    cache_read_tokens: int(row, "cache_read_tokens").unwrap_or_default(),
                    cache_write_tokens: int(row, "cache_write_tokens").unwrap_or_default(),
                    cache_write_1h_tokens: int(row, "cache_write_1h_tokens").unwrap_or_default(),
                    output_tokens: int(row, "output_tokens").unwrap_or_default(),
                    api_calls: int(row, "api_calls").unwrap_or_default(),
                    context_tokens: int(row, "context_tokens").unwrap_or_default(),
                    compacted: int(row, "compacted").unwrap_or_default() != 0,
                    fresh_session: int(row, "fresh_session").unwrap_or_default() != 0,
                    decision: opt_text(row, "decision"),
                    action: opt_text(row, "action"),
                    net_saving_usd: opt_real(row, "net_saving_usd"),
                    tokens_saved_per_turn: int(row, "tokens_saved_per_turn"),
                    receipt_json: opt_text(row, "receipt_json"),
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

#[cfg(test)]
mod tests {
    use opensecond_db::{Database, DatabaseUrl, SqlValue};
    use opensecond_plugin_lab::LabStorage;

    use super::KernelLabStorage;

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "covers missing-table fallback and populated reads for all five plugins"
    )]
    async fn plugin_table_reads_go_through_scoped_stores_and_treat_missing_tables_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let storage = KernelLabStorage(db.lab());

        // Missing plugin tables read as empty / None.
        assert_eq!(storage.perceive_decisions(0, 10).await.unwrap(), Vec::new());
        assert_eq!(storage.perceive_snapshot().await.unwrap(), None);
        assert_eq!(storage.focus_events(0, 10).await.unwrap(), Vec::new());
        assert_eq!(storage.focus_snapshot().await.unwrap(), None);
        assert_eq!(storage.beliefs_receipts(0, 10).await.unwrap(), Vec::new());
        assert_eq!(storage.beliefs_state().await.unwrap(), None);
        assert_eq!(storage.beliefs_state_stats().await.unwrap(), None);
        assert_eq!(storage.wake_receipts(0, 10).await.unwrap(), Vec::new());
        assert_eq!(storage.compact_turns(0, 10).await.unwrap(), Vec::new());

        // Perceive.
        let perceive = db.plugin_store("perceive").unwrap();
        perceive
            .execute(
                "CREATE TABLE plugin_perceive_decisions (decision_id TEXT PRIMARY KEY NOT NULL, \
                 room_id INTEGER, message_id INTEGER, social_tone TEXT NOT NULL, \
                 dialogue_act TEXT, modality TEXT, cascade_action TEXT NOT NULL, \
                 calibrated_confidence REAL NOT NULL, mutated_claims INTEGER NOT NULL, \
                 quarantined_claims INTEGER NOT NULL, requires_escalation INTEGER NOT NULL, \
                 saturated INTEGER NOT NULL, decision_json TEXT NOT NULL, \
                 created_at_secs INTEGER NOT NULL)",
                Vec::new(),
            )
            .await
            .unwrap();
        perceive
            .execute(
                "INSERT INTO plugin_perceive_decisions VALUES \
                 ('d-1', 1, 2, 'neutral', '', 'fact', 'accept_local', 0.9, 1, 0, 1, 0, '{}', 20)",
                Vec::new(),
            )
            .await
            .unwrap();
        perceive
            .execute(
                "CREATE TABLE plugin_perceive_snapshots (snapshot_json TEXT NOT NULL, updated_at_secs INTEGER NOT NULL)",
                Vec::new(),
            )
            .await
            .unwrap();
        perceive
            .execute(
                "INSERT INTO plugin_perceive_snapshots VALUES ('{\"p\":1}', 10), ('{\"p\":2}', 20)",
                Vec::new(),
            )
            .await
            .unwrap();
        let decisions = storage.perceive_decisions(15, 10).await.unwrap();
        assert_eq!(decisions.len(), 1);
        assert_eq!(decisions[0].decision_id, "d-1");
        assert_eq!(decisions[0].dialogue_act, None);
        assert_eq!(decisions[0].modality.as_deref(), Some("fact"));
        assert!(decisions[0].requires_escalation);
        assert!(!decisions[0].saturated);
        assert_eq!(
            storage.perceive_snapshot().await.unwrap().as_deref(),
            Some("{\"p\":2}")
        );

        // Focus.
        let focus = db.plugin_store("focus").unwrap();
        focus
            .execute(
                "CREATE TABLE plugin_focus_events (id INTEGER PRIMARY KEY NOT NULL, \
                 scope_id TEXT NOT NULL, kind TEXT NOT NULL, summary TEXT NOT NULL, \
                 payload_json TEXT NOT NULL, created_at_secs INTEGER NOT NULL)",
                Vec::new(),
            )
            .await
            .unwrap();
        focus
            .execute(
                "INSERT INTO plugin_focus_events VALUES (7, 'room:1', 'task_synced', 'Synced', '{}', 25)",
                Vec::new(),
            )
            .await
            .unwrap();
        focus
            .execute(
                "CREATE TABLE plugin_focus_snapshots (snapshot_json TEXT NOT NULL, updated_at_secs INTEGER NOT NULL)",
                Vec::new(),
            )
            .await
            .unwrap();
        focus
            .execute(
                "INSERT INTO plugin_focus_snapshots VALUES ('{\"f\":1}', 25)",
                Vec::new(),
            )
            .await
            .unwrap();
        let events = storage.focus_events(20, 10).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, 7);
        assert_eq!(
            storage.focus_snapshot().await.unwrap().as_deref(),
            Some("{\"f\":1}")
        );

        // Beliefs.
        let beliefs = db.plugin_store("beliefs").unwrap();
        beliefs
            .execute(
                "CREATE TABLE plugin_beliefs_receipts (event_id TEXT PRIMARY KEY NOT NULL, \
                 task_id INTEGER NOT NULL, outcome TEXT NOT NULL, label TEXT NOT NULL, \
                 note TEXT NOT NULL, at_secs INTEGER NOT NULL)",
                Vec::new(),
            )
            .await
            .unwrap();
        for (id, at_secs) in [("old", 10), ("new", 30), ("mid", 20)] {
            beliefs
                .execute(
                    "INSERT INTO plugin_beliefs_receipts VALUES (?, 4, 'withdrawn', 'Ship?', '', ?)",
                    vec![SqlValue::Text(id.to_owned()), SqlValue::Integer(at_secs)],
                )
                .await
                .unwrap();
        }
        beliefs
            .execute(
                "CREATE TABLE plugin_beliefs_state (id INTEGER PRIMARY KEY NOT NULL, state_json TEXT NOT NULL)",
                Vec::new(),
            )
            .await
            .unwrap();
        beliefs
            .execute(
                "INSERT INTO plugin_beliefs_state VALUES (1, '{\"b\":1}')",
                Vec::new(),
            )
            .await
            .unwrap();
        let receipts = storage.beliefs_receipts(15, 10).await.unwrap();
        assert_eq!(
            receipts
                .iter()
                .map(|r| r.event_id.as_str())
                .collect::<Vec<_>>(),
            ["new", "mid"]
        );
        assert_eq!(storage.beliefs_receipts(0, 1).await.unwrap().len(), 1);
        assert_eq!(
            storage.beliefs_state().await.unwrap().as_deref(),
            Some("{\"b\":1}")
        );

        // Wake.
        let wake = db.plugin_store("wake").unwrap();
        wake.execute(
            "CREATE TABLE plugin_wake_receipts (receipt_id TEXT PRIMARY KEY NOT NULL, \
             room_id INTEGER NOT NULL, created_at_secs INTEGER NOT NULL, mode TEXT NOT NULL, \
             verdict TEXT NOT NULL, applied TEXT NOT NULL, event_count INTEGER NOT NULL, \
             kinds TEXT NOT NULL, benefit REAL NOT NULL, measured_cost REAL NOT NULL, \
             base_cost REAL NOT NULL, quiet INTEGER NOT NULL, message_id INTEGER, \
             outcome TEXT, tool_count INTEGER, detail_json TEXT NOT NULL)",
            Vec::new(),
        )
        .await
        .unwrap();
        wake.execute(
            "INSERT INTO plugin_wake_receipts VALUES \
             ('w-1', 3, 40, 'shadow', 'wake', 'hold', 2, 'mail', 1.5, 0.4, 0.8, 1, 9, '', 3, '{}')",
            Vec::new(),
        )
        .await
        .unwrap();
        let wake_rows = storage.wake_receipts(35, 10).await.unwrap();
        assert_eq!(wake_rows.len(), 1);
        assert_eq!(wake_rows[0].receipt_id, "w-1");
        assert!(wake_rows[0].quiet);
        assert_eq!(wake_rows[0].outcome, None);
        assert_eq!(wake_rows[0].tool_count, Some(3));

        // Compact.
        let compact = db.plugin_store("compact").unwrap();
        compact
            .execute(
                "CREATE TABLE plugin_compact_turns (id INTEGER PRIMARY KEY NOT NULL, \
                 room_id INTEGER NOT NULL, session_id TEXT, turn_index INTEGER NOT NULL, \
                 message_id INTEGER, at_secs INTEGER NOT NULL, mode TEXT NOT NULL, model TEXT, \
                 input_tokens INTEGER NOT NULL, cache_read_tokens INTEGER NOT NULL, \
                 cache_write_tokens INTEGER NOT NULL, cache_write_1h_tokens INTEGER NOT NULL, \
                 output_tokens INTEGER NOT NULL, api_calls INTEGER NOT NULL, \
                 context_tokens INTEGER NOT NULL, compacted INTEGER NOT NULL, \
                 fresh_session INTEGER NOT NULL, decision TEXT, action TEXT, \
                 net_saving_usd REAL, tokens_saved_per_turn INTEGER, receipt_json TEXT)",
                Vec::new(),
            )
            .await
            .unwrap();
        compact
            .execute(
                "INSERT INTO plugin_compact_turns VALUES \
                 (11, 2, 's-1', 4, 99, 50, 'shadow', 'claude', 100, 200, 300, 0, 50, 1, 650, \
                  0, 1, 'fire', 'cold_reset_checkpoint', 0.25, 4000, '{}')",
                Vec::new(),
            )
            .await
            .unwrap();
        let turns = storage.compact_turns(45, 10).await.unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].id, 11);
        assert!(!turns[0].compacted);
        assert!(turns[0].fresh_session);
        assert_eq!(turns[0].decision.as_deref(), Some("fire"));
        assert_eq!(turns[0].tokens_saved_per_turn, Some(4000));
    }
}
