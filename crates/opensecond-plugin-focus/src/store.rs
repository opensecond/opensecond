//! Scoped SQLite persistence over `PluginStoreHandle` (`plugin_focus_*` tables).

use opensecond_core::RoomId;
use opensecond_focus::{FocusEngine, FocusSnapshot, ScopeId};
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SignalEvent, SqlParam, SqlRow};
use serde_json::Value;

use std::collections::HashMap;

use crate::dto::FocusSignalView;
use crate::hygiene::CandidateMeta;

/// Builds the canonical `opensecond_focus::ScopeId` for an OpenSecond room.
#[must_use]
pub(crate) fn room_scope(room: RoomId) -> ScopeId {
    ScopeId::new(format!("room:{}", room.get()))
}

/// Parses a room identifier from a `"room:<id>"` scope string when possible.
#[must_use]
pub(crate) fn parse_room_from_scope(scope: &str) -> Option<i64> {
    scope
        .strip_prefix("room:")
        .and_then(|rest| rest.parse::<i64>().ok())
        .filter(|&id| id >= 1)
}

/// Persisted snapshot metadata without loading full frame/step lists twice.
#[derive(Clone, Debug)]
pub(crate) struct PersistedSnapshotRecord {
    pub(crate) room_id: Option<i64>,
    pub(crate) engine: FocusEngine,
    pub(crate) updated_at_secs: i64,
}

/// Durable adapter storing `FocusSnapshot`s, routing audit logs, and scored signals inside
/// `plugin_focus_*` SQLite tables via `PluginStoreHandle`.
#[derive(Clone, Debug)]
pub(crate) struct FocusPersistence {
    store: PluginStoreHandle,
}

impl FocusPersistence {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn default_token_budget(&self) -> Result<usize, PluginError> {
        let configured = self
            .store
            .get_setting_as::<u64>("defaultTokenBudget")
            .await?;
        let raw = configured.unwrap_or(600).clamp(120, 4_000);
        Ok(usize::try_from(raw).unwrap_or(600))
    }

    pub(crate) async fn load_engine(&self, scope: &ScopeId) -> Result<FocusEngine, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT snapshot_json FROM plugin_focus_snapshots WHERE scope_id = ? LIMIT 1",
                vec![SqlParam::Text(scope.as_str().to_owned())],
            )
            .await?;

        let Some(row) = rows.into_iter().next() else {
            return Ok(FocusEngine::new(scope.clone()));
        };

        let raw_json = row_str(&row, "snapshot_json")?;
        let snapshot: FocusSnapshot = serde_json::from_str(&raw_json)
            .map_err(|err| PluginError::Storage(format!("corrupt focus snapshot JSON: {err}")))?;
        FocusEngine::from_snapshot(snapshot)
            .map_err(|err| PluginError::Storage(format!("invalid persisted focus snapshot: {err}")))
    }

    pub(crate) async fn save_engine(
        &self,
        room: Option<RoomId>,
        engine: &FocusEngine,
        updated_at_secs: i64,
    ) -> Result<(), PluginError> {
        let snapshot = engine.export_snapshot();
        let snapshot_json = serde_json::to_string(&snapshot).map_err(|err| {
            PluginError::Storage(format!("failed serializing focus snapshot: {err}"))
        })?;
        let active_frame_id = engine.active_frame().map(|f| f.id.as_str().to_owned());
        let frame_count = i64::try_from(snapshot.frames.len()).unwrap_or(i64::MAX);
        let candidate_count = i64::try_from(snapshot.candidates.len()).unwrap_or(i64::MAX);
        let schema_version = i64::from(snapshot.schema_version);
        let room_param = room.map_or(SqlParam::Null, |r| SqlParam::Integer(r.get()));

        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_focus_snapshots \
                 (scope_id, room_id, schema_version, snapshot_json, active_frame_id, frame_count, candidate_count, updated_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(snapshot.scope.as_str().to_owned()),
                    room_param,
                    SqlParam::Integer(schema_version),
                    SqlParam::Text(snapshot_json),
                    active_frame_id.into(),
                    SqlParam::Integer(frame_count),
                    SqlParam::Integer(candidate_count),
                    SqlParam::Integer(updated_at_secs),
                ],
            )
            .await?;
        Ok(())
    }

    /// Semantic metadata of every candidate in `scope`, by candidate id.
    pub(crate) async fn candidate_meta(
        &self,
        scope: &ScopeId,
    ) -> Result<HashMap<String, CandidateMeta>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT candidate_id, confidence, goal_summary, steps_json \
                 FROM plugin_focus_candidate_meta WHERE scope_id = ?",
                vec![SqlParam::Text(scope.as_str().to_owned())],
            )
            .await?;
        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            let candidate_id = row_str(&row, "candidate_id")?;
            let steps: Vec<String> =
                serde_json::from_str(&row_str(&row, "steps_json")?).unwrap_or_default();
            #[expect(
                clippy::cast_possible_truncation,
                reason = "stored from an f32 confidence"
            )]
            let confidence = row_f64(&row, "confidence") as f32;
            out.insert(
                candidate_id.clone(),
                CandidateMeta {
                    candidate_id,
                    confidence,
                    goal_summary: row_opt_str(&row, "goal_summary").unwrap_or_default(),
                    steps,
                },
            );
        }
        Ok(out)
    }

    /// Stores (or replaces) one candidate's semantic metadata.
    pub(crate) async fn put_candidate_meta(
        &self,
        scope: &ScopeId,
        meta: &CandidateMeta,
        updated_at_secs: i64,
    ) -> Result<(), PluginError> {
        let steps_json = serde_json::to_string(&meta.steps)
            .map_err(|err| PluginError::Storage(format!("failed serializing steps: {err}")))?;
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_focus_candidate_meta \
                 (scope_id, candidate_id, confidence, goal_summary, steps_json, updated_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(scope.as_str().to_owned()),
                    SqlParam::Text(meta.candidate_id.clone()),
                    SqlParam::Real(f64::from(meta.confidence)),
                    SqlParam::Text(meta.goal_summary.clone()),
                    SqlParam::Text(steps_json),
                    SqlParam::Integer(updated_at_secs),
                ],
            )
            .await?;
        Ok(())
    }

    /// Drops metadata of candidates in `scope` that are no longer in `keep`.
    pub(crate) async fn prune_candidate_meta(
        &self,
        scope: &ScopeId,
        stored: &HashMap<String, CandidateMeta>,
        keep: &std::collections::BTreeSet<String>,
    ) -> Result<(), PluginError> {
        for id in stored.keys().filter(|id| !keep.contains(*id)) {
            self.store
                .execute(
                    "DELETE FROM plugin_focus_candidate_meta WHERE scope_id = ? AND candidate_id = ?",
                    vec![
                        SqlParam::Text(scope.as_str().to_owned()),
                        SqlParam::Text(id.clone()),
                    ],
                )
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn append_event(
        &self,
        scope: &ScopeId,
        kind: &str,
        summary: &str,
        payload: &Value,
        created_at_secs: i64,
    ) -> Result<(), PluginError> {
        let payload_json = serde_json::to_string(payload).map_err(|err| {
            PluginError::Storage(format!("failed serializing focus event: {err}"))
        })?;
        self.store
            .execute(
                "INSERT INTO plugin_focus_events \
                 (scope_id, kind, summary, payload_json, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(scope.as_str().to_owned()),
                    SqlParam::Text(kind.to_owned()),
                    SqlParam::Text(summary.to_owned()),
                    SqlParam::Text(payload_json),
                    SqlParam::Integer(created_at_secs),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn record_signal(
        &self,
        scope: &ScopeId,
        signal: &SignalEvent,
        top_frame_id: Option<&str>,
        top_affinity: f64,
        scored_at_secs: i64,
    ) -> Result<(), PluginError> {
        let urgency = match signal.urgency {
            opensecond_plugin_sdk::SignalUrgency::Low => "low",
            opensecond_plugin_sdk::SignalUrgency::Normal => "normal",
            opensecond_plugin_sdk::SignalUrgency::High => "high",
            opensecond_plugin_sdk::SignalUrgency::Critical => "critical",
        };
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_focus_signals \
                 (signal_id, scope_id, source, kind, urgency, top_frame_id, top_affinity, summary, scored_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(signal.id.clone()),
                    SqlParam::Text(scope.as_str().to_owned()),
                    SqlParam::Text(signal.source.clone()),
                    SqlParam::Text(signal.kind.clone()),
                    SqlParam::Text(urgency.to_owned()),
                    top_frame_id.map(str::to_owned).into(),
                    SqlParam::Real(top_affinity),
                    SqlParam::Text(signal.summary.clone()),
                    SqlParam::Integer(scored_at_secs),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn recent_signals(
        &self,
        scope: &ScopeId,
        limit: i64,
    ) -> Result<Vec<FocusSignalView>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT signal_id, source, kind, urgency, top_frame_id, top_affinity, summary, scored_at_secs \
                 FROM plugin_focus_signals \
                 WHERE scope_id = ? \
                 ORDER BY scored_at_secs DESC, signal_id ASC \
                 LIMIT ?",
                vec![
                    SqlParam::Text(scope.as_str().to_owned()),
                    SqlParam::Integer(limit.max(1)),
                ],
            )
            .await?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(FocusSignalView {
                signal_id: row_str(&row, "signal_id")?,
                source: row_str(&row, "source")?,
                kind: row_str(&row, "kind")?,
                urgency: row_str(&row, "urgency")?,
                top_frame_id: row_opt_str(&row, "top_frame_id"),
                top_affinity: row_f64(&row, "top_affinity"),
                summary: row_str(&row, "summary")?,
                scored_at: row_i64(&row, "scored_at_secs"),
            });
        }
        Ok(out)
    }

    pub(crate) async fn list_all_snapshots(
        &self,
    ) -> Result<Vec<PersistedSnapshotRecord>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT scope_id, room_id, snapshot_json, updated_at_secs \
                 FROM plugin_focus_snapshots \
                 ORDER BY updated_at_secs DESC, scope_id ASC",
                Vec::new(),
            )
            .await?;

        let mut records = Vec::with_capacity(rows.len());
        for row in rows {
            let scope_id = row_str(&row, "scope_id")?;
            let room_id = row_opt_i64(&row, "room_id").or_else(|| parse_room_from_scope(&scope_id));
            let raw_json = row_str(&row, "snapshot_json")?;
            let snapshot: FocusSnapshot = serde_json::from_str(&raw_json).map_err(|err| {
                PluginError::Storage(format!("corrupt focus snapshot JSON for {scope_id}: {err}"))
            })?;
            let engine = FocusEngine::from_snapshot(snapshot).map_err(|err| {
                PluginError::Storage(format!(
                    "invalid persisted focus snapshot for {scope_id}: {err}"
                ))
            })?;
            let updated_at_secs = row_i64(&row, "updated_at_secs");
            records.push(PersistedSnapshotRecord {
                room_id,
                engine,
                updated_at_secs,
            });
        }
        Ok(records)
    }
}

fn row_str(row: &SqlRow, key: &str) -> Result<String, PluginError> {
    match row.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(PluginError::Storage(format!(
            "expected string column '{key}', got {other}"
        ))),
        None => Err(PluginError::Storage(format!(
            "missing column '{key}' in focus store row"
        ))),
    }
}

fn row_opt_str(row: &SqlRow, key: &str) -> Option<String> {
    match row.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn row_i64(row: &SqlRow, key: &str) -> i64 {
    row.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn row_opt_i64(row: &SqlRow, key: &str) -> Option<i64> {
    row.get(key).and_then(Value::as_i64)
}

fn row_f64(row: &SqlRow, key: &str) -> f64 {
    row.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}
