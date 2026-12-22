//! Scoped SQLite persistence over `PluginStoreHandle` (`plugin_health_*` tables and
//! `plugin:health:*` settings).

use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use serde_json::Value;

use crate::dto::{HealthConfigView, HealthSyncEventView, HealthWalkClosureView};
use crate::ingest::{DEFAULT_MIN_WALK_MINUTES, DEFAULT_STEPS_TARGET};

const KEY_TURN_CONTEXT_ENABLED: &str = "turnContextEnabled";
const KEY_AUTO_CLOSE_WALK_TASKS: &str = "autoCloseWalkTasks";
const KEY_STEPS_TARGET: &str = "stepsTarget";
const KEY_MIN_WALK_MINUTES: &str = "minWalkMinutes";

const MAX_SYNC_EVENTS_KEPT: usize = 200;
const MAX_CLOSURES_KEPT: usize = 200;

/// Persistent store adapter over `PluginStoreHandle` scoped strictly to `plugin_health_*`.
#[derive(Clone, Debug)]
pub(crate) struct HealthPersistence {
    store: PluginStoreHandle,
}

impl HealthPersistence {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn set_turn_context_enabled(&self, enabled: bool) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_TURN_CONTEXT_ENABLED, &enabled)
            .await
    }

    pub(crate) async fn set_auto_close_walk_tasks(&self, enabled: bool) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_AUTO_CLOSE_WALK_TASKS, &enabled)
            .await
    }

    pub(crate) async fn set_steps_target(&self, target: f64) -> Result<(), PluginError> {
        let clamped = target.clamp(500.0, 100_000.0);
        self.store.set_setting_as(KEY_STEPS_TARGET, &clamped).await
    }

    pub(crate) async fn set_min_walk_minutes(&self, minutes: f64) -> Result<(), PluginError> {
        let clamped = minutes.clamp(5.0, 240.0);
        self.store
            .set_setting_as(KEY_MIN_WALK_MINUTES, &clamped)
            .await
    }

    pub(crate) async fn get_steps_target_override(&self) -> Result<Option<f64>, PluginError> {
        self.store.get_setting_as::<f64>(KEY_STEPS_TARGET).await
    }

    pub(crate) async fn load_config(&self) -> Result<HealthConfigView, PluginError> {
        let turn_context_enabled = self
            .store
            .get_setting_as::<bool>(KEY_TURN_CONTEXT_ENABLED)
            .await?
            .unwrap_or(true);
        let auto_close_walk_tasks = self
            .store
            .get_setting_as::<bool>(KEY_AUTO_CLOSE_WALK_TASKS)
            .await?
            .unwrap_or(true);
        let steps_target = self
            .store
            .get_setting_as::<f64>(KEY_STEPS_TARGET)
            .await?
            .unwrap_or(DEFAULT_STEPS_TARGET)
            .clamp(500.0, 100_000.0);
        let min_walk_minutes = self
            .store
            .get_setting_as::<f64>(KEY_MIN_WALK_MINUTES)
            .await?
            .unwrap_or(DEFAULT_MIN_WALK_MINUTES)
            .clamp(5.0, 240.0);

        Ok(HealthConfigView {
            turn_context_enabled,
            auto_close_walk_tasks,
            steps_target,
            min_walk_minutes,
        })
    }

    pub(crate) async fn insert_sync_event(
        &self,
        event: &HealthSyncEventView,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_health_sync_events \
                 (event_id, source, days_saved, note, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(event.event_id.clone()),
                    SqlParam::Text(event.source.clone()),
                    SqlParam::Integer(i64::from(event.days_saved)),
                    event.note.clone().into(),
                    SqlParam::Integer(event.created_at),
                ],
            )
            .await?;
        self.prune_sync_events().await
    }

    async fn prune_sync_events(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_SYNC_EVENTS_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT event_id FROM plugin_health_sync_events \
                 ORDER BY created_at_secs DESC, event_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Ok(id) = row_str(&row, "event_id") {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_health_sync_events WHERE event_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn list_sync_events(
        &self,
        limit: usize,
    ) -> Result<Vec<HealthSyncEventView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(100);
        let rows = self
            .store
            .query(
                "SELECT event_id, source, days_saved, note, created_at_secs \
                 FROM plugin_health_sync_events \
                 ORDER BY created_at_secs DESC, event_id DESC \
                 LIMIT ?",
                vec![SqlParam::Integer(capped)],
            )
            .await?;
        rows.iter().map(decode_sync_event).collect()
    }

    pub(crate) async fn count_sync_events(&self) -> Result<usize, PluginError> {
        count_table(&self.store, "plugin_health_sync_events").await
    }

    pub(crate) async fn insert_walk_closure(
        &self,
        closure: &HealthWalkClosureView,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_health_walk_closures \
                 (closure_id, day, task_id, action, evidence, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(closure.closure_id.clone()),
                    SqlParam::Text(closure.day.clone()),
                    SqlParam::Integer(closure.task_id),
                    SqlParam::Text(closure.action.clone()),
                    SqlParam::Text(closure.evidence.clone()),
                    SqlParam::Integer(closure.created_at),
                ],
            )
            .await?;
        self.prune_walk_closures().await
    }

    async fn prune_walk_closures(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_CLOSURES_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT closure_id FROM plugin_health_walk_closures \
                 ORDER BY created_at_secs DESC, closure_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Ok(id) = row_str(&row, "closure_id") {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_health_walk_closures WHERE closure_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn list_walk_closures(
        &self,
        limit: usize,
    ) -> Result<Vec<HealthWalkClosureView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(100);
        let rows = self
            .store
            .query(
                "SELECT closure_id, day, task_id, action, evidence, created_at_secs \
                 FROM plugin_health_walk_closures \
                 ORDER BY created_at_secs DESC, closure_id DESC \
                 LIMIT ?",
                vec![SqlParam::Integer(capped)],
            )
            .await?;
        rows.iter().map(decode_walk_closure).collect()
    }

    pub(crate) async fn count_walk_closures(&self) -> Result<usize, PluginError> {
        count_table(&self.store, "plugin_health_walk_closures").await
    }
}

async fn count_table(store: &PluginStoreHandle, table: &str) -> Result<usize, PluginError> {
    let sql = format!("SELECT COUNT(*) AS cnt FROM {table}");
    let rows = store.query(&sql, Vec::new()).await?;
    let cnt = rows
        .first()
        .and_then(|r| r.get("cnt"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    Ok(usize::try_from(cnt).unwrap_or(0))
}

fn decode_sync_event(row: &SqlRow) -> Result<HealthSyncEventView, PluginError> {
    let days = u32::try_from(row_i64(row, "days_saved").max(0)).unwrap_or(0);
    Ok(HealthSyncEventView {
        event_id: row_str(row, "event_id")?,
        source: row_str(row, "source")?,
        days_saved: days,
        note: row_opt_str(row, "note"),
        created_at: row_i64(row, "created_at_secs"),
    })
}

fn decode_walk_closure(row: &SqlRow) -> Result<HealthWalkClosureView, PluginError> {
    Ok(HealthWalkClosureView {
        closure_id: row_str(row, "closure_id")?,
        day: row_str(row, "day")?,
        task_id: row_i64(row, "task_id"),
        action: row_str(row, "action")?,
        evidence: row_str(row, "evidence")?,
        created_at: row_i64(row, "created_at_secs"),
    })
}

fn row_str(row: &SqlRow, key: &str) -> Result<String, PluginError> {
    match row.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(PluginError::Storage(format!(
            "expected string column '{key}', got {other}"
        ))),
        None => Err(PluginError::Storage(format!(
            "missing column '{key}' in health store row"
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
