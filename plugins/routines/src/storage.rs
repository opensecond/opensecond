//! Domain-neutral persistence, rooms reader, signal sink, control bridge, and telemetry for
//! Routines & Quiet Hours.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SignalEvent, SqlParam};
use serde_json::Value;

use crate::service::{Quiet, Routine};

/// Maximum telemetry entries retained in `plugin_routines_runs`.
const MAX_RUNS_KEPT: usize = 200;

/// Error returned by a [`RoutineStorage`] or bridge backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RoutineStorageError(pub String);

/// Domain-neutral persistence port injected by the microkernel host.
pub trait RoutineStorage: fmt::Debug + Send + Sync {
    /// Reads the saved routine list (`None` when the owner has not customized it yet).
    fn get_routines(&self) -> BoxFuture<'_, Result<Option<Vec<Routine>>, RoutineStorageError>>;

    /// Persists the routine list.
    fn set_routines(
        &self,
        routines: Vec<Routine>,
    ) -> BoxFuture<'_, Result<(), RoutineStorageError>>;

    /// Reads the saved quiet-hours policy.
    fn get_quiet(&self) -> BoxFuture<'_, Result<Option<Quiet>, RoutineStorageError>>;

    /// Persists the quiet-hours policy.
    fn set_quiet(&self, quiet: Quiet) -> BoxFuture<'_, Result<(), RoutineStorageError>>;

    /// Updates a named boolean standing-wake switch setting.
    fn set_switch(&self, key: String, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>>;

    /// Returns whether an event with deduplication `key` already exists.
    fn event_exists(&self, key: &str) -> BoxFuture<'_, Result<bool, RoutineStorageError>>;

    /// Inserts a once-keyed routine event into `room`; returns `true` if newly inserted.
    fn add_routine_event(
        &self,
        room: RoomId,
        text: String,
        key: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, RoutineStorageError>>;

    /// Returns human-readable lines for sources skipped during morning brief generation.
    fn skipped_morning_brief(&self) -> BoxFuture<'_, Result<Vec<String>, RoutineStorageError>>;
}

/// Narrow reader returning recent room conversation summaries for morning briefs.
pub trait RoutineRoomsReader: fmt::Debug + Send + Sync {
    /// Returns formatted text of what rooms said since `since`.
    fn said_since(&self, since: Timestamp) -> BoxFuture<'_, Result<String, RoutineStorageError>>;
}

/// Narrow sink receiving fired routine signal events.
pub trait RoutineSignalSink: fmt::Debug + Send + Sync {
    /// Emits a fired routine signal event to interested kernel hooks.
    fn emit_signal(&self, event: SignalEvent);
}

/// Narrow bridge letting the `set_routines` tool toggle standing wakes and log activity.
pub trait RoutineControlBridge: fmt::Debug + Send + Sync {
    /// Enables or disables wakes for new incoming messages.
    fn set_news_wakes(&self, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>>;

    /// Enables or disables automated meeting-prep tasks.
    fn set_meeting_prep(&self, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>>;

    /// Appends a short line to the server activity log.
    fn record_activity(&self, note: String) -> BoxFuture<'_, Result<(), RoutineStorageError>>;
}

/// Default rooms reader returning empty conversation text.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRoutineRooms;

impl RoutineRoomsReader for NoRoutineRooms {
    fn said_since(&self, _since: Timestamp) -> BoxFuture<'_, Result<String, RoutineStorageError>> {
        Box::pin(async { Ok(String::new()) })
    }
}

/// Default control bridge rejecting side-effect toggles until bound by the kernel host.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRoutineControl;

impl RoutineControlBridge for NoRoutineControl {
    fn set_news_wakes(&self, _on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async { Ok(()) })
    }

    fn set_meeting_prep(&self, _on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async { Ok(()) })
    }

    fn record_activity(&self, _note: String) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async { Ok(()) })
    }
}

/// In-memory [`RoutineStorage`] implementation for standalone unit tests.
#[derive(Debug, Default)]
pub struct MemoryRoutineStorage {
    state: Mutex<MemoryState>,
}

#[derive(Debug, Default)]
struct MemoryState {
    routines: Option<Vec<Routine>>,
    quiet: Option<Quiet>,
    switches: BTreeMap<String, bool>,
    keys: BTreeSet<String>,
    events: Vec<(RoomId, String, String, Timestamp)>,
    skipped: Vec<String>,
}

impl MemoryRoutineStorage {
    /// Creates an empty in-memory routine store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures skipped-source lines returned for morning briefs.
    pub fn set_skipped(&self, lines: Vec<String>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .skipped = lines;
    }

    /// Returns recorded routine events `(room, text, key, at)`.
    #[must_use]
    pub fn events(&self) -> Vec<(RoomId, String, String, Timestamp)> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .events
            .clone()
    }

    /// Returns the saved value of a boolean switch setting.
    #[must_use]
    pub fn switch(&self, key: &str) -> Option<bool> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .switches
            .get(key)
            .copied()
    }
}

impl RoutineStorage for MemoryRoutineStorage {
    fn get_routines(&self) -> BoxFuture<'_, Result<Option<Vec<Routine>>, RoutineStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .routines
                .clone())
        })
    }

    fn set_routines(
        &self,
        routines: Vec<Routine>,
    ) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async move {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .routines = Some(routines);
            Ok(())
        })
    }

    fn get_quiet(&self) -> BoxFuture<'_, Result<Option<Quiet>, RoutineStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .quiet
                .clone())
        })
    }

    fn set_quiet(&self, quiet: Quiet) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async move {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .quiet = Some(quiet);
            Ok(())
        })
    }

    fn set_switch(&self, key: String, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async move {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .switches
                .insert(key, on);
            Ok(())
        })
    }

    fn event_exists(&self, key: &str) -> BoxFuture<'_, Result<bool, RoutineStorageError>> {
        let key = key.to_owned();
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .keys
                .contains(&key))
        })
    }

    fn add_routine_event(
        &self,
        room: RoomId,
        text: String,
        key: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, RoutineStorageError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if !guard.keys.insert(key.clone()) {
                return Ok(false);
            }
            guard.events.push((room, text, key, at));
            Ok(true)
        })
    }

    fn skipped_morning_brief(&self) -> BoxFuture<'_, Result<Vec<String>, RoutineStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .skipped
                .clone())
        })
    }
}

/// Plugin-isolated SQLite telemetry store backed by `plugin_routines_runs`.
#[derive(Clone, Debug)]
pub(crate) struct RoutinesTelemetryStore {
    store: PluginStoreHandle,
}

impl RoutinesTelemetryStore {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn record(
        &self,
        run_id: String,
        kind: &str,
        scheduled_at: Option<String>,
        summary: Option<String>,
        created_at_secs: i64,
    ) -> Result<(), PluginError> {
        let scheduled_param = scheduled_at.map_or(SqlParam::Null, SqlParam::Text);
        let summary_param = summary.map_or(SqlParam::Null, SqlParam::Text);
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_routines_runs \
                 (run_id, kind, scheduled_at, summary, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(run_id),
                    SqlParam::Text(kind.to_owned()),
                    scheduled_param,
                    summary_param,
                    SqlParam::Integer(created_at_secs),
                ],
            )
            .await?;
        self.prune().await
    }

    async fn prune(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_RUNS_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT run_id FROM plugin_routines_runs \
                 ORDER BY created_at_secs DESC, run_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Some(id) = row.get("run_id").and_then(Value::as_str) {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_routines_runs WHERE run_id = ?",
                        vec![SqlParam::Text(id.to_owned())],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn count(&self) -> Result<usize, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT COUNT(*) AS cnt FROM plugin_routines_runs",
                Vec::new(),
            )
            .await?;
        let cnt = rows
            .first()
            .and_then(|r| r.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        Ok(usize::try_from(cnt).unwrap_or(0))
    }
}
