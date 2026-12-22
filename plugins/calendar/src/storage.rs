//! Domain-neutral persistence, cloud bridge, and plugin-isolated sync telemetry for Calendar.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam};
use serde_json::Value;

/// Maximum telemetry entries retained in `plugin_calendar_sync_log`.
const MAX_LOGS_KEPT: usize = 200;

/// One cached event row belonging to a calendar day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayEventRecord {
    /// Day string (`YYYY-MM-DD`).
    pub day: String,
    /// Stable event identifier.
    pub id: String,
    /// Raw JSON object string for the event.
    pub event: String,
}

/// Error returned by a [`CalendarStorage`] backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CalendarStorageError(pub String);

/// Domain-neutral persistence port injected by the microkernel host.
pub trait CalendarStorage: fmt::Debug + Send + Sync {
    /// Returns stored event JSON strings for days within `from..=to`.
    fn between(
        &self,
        from: &str,
        to: &str,
    ) -> BoxFuture<'_, Result<Vec<String>, CalendarStorageError>>;

    /// Replaces cached rows for `days` with `rows`, recorded at timestamp `at`.
    fn replace_days(
        &self,
        days: Vec<String>,
        rows: Vec<DayEventRecord>,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CalendarStorageError>>;

    /// Reads a JSON setting value by key.
    fn get_setting_json(
        &self,
        key: &str,
    ) -> BoxFuture<'_, Result<Option<Value>, CalendarStorageError>>;

    /// Persists a JSON setting value by key.
    fn set_setting_json(
        &self,
        key: &str,
        value: Value,
    ) -> BoxFuture<'_, Result<(), CalendarStorageError>>;

    /// Appends a short human-readable activity log line.
    fn record_activity(&self, note: String) -> BoxFuture<'_, Result<(), CalendarStorageError>>;
}

/// In-memory [`CalendarStorage`] implementation for standalone unit tests.
#[derive(Debug, Default)]
pub struct MemoryCalendarStorage {
    state: Mutex<MemoryState>,
}

#[derive(Debug, Default)]
struct MemoryState {
    days: BTreeMap<String, Vec<String>>,
    settings: BTreeMap<String, Value>,
    activity: Vec<String>,
}

impl MemoryCalendarStorage {
    /// Creates an empty in-memory calendar store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns recorded activity notes.
    #[must_use]
    pub fn activity(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .activity
            .clone()
    }
}

impl CalendarStorage for MemoryCalendarStorage {
    fn between(
        &self,
        from: &str,
        to: &str,
    ) -> BoxFuture<'_, Result<Vec<String>, CalendarStorageError>> {
        let from = from.to_owned();
        let to = to.to_owned();
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let mut out = Vec::new();
            for (day, events) in guard.days.range(from..=to) {
                let _ = day;
                out.extend(events.iter().cloned());
            }
            Ok(out)
        })
    }

    fn replace_days(
        &self,
        days: Vec<String>,
        rows: Vec<DayEventRecord>,
        _at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CalendarStorageError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            for day in days {
                guard.days.insert(day, Vec::new());
            }
            for row in rows {
                guard.days.entry(row.day).or_default().push(row.event);
            }
            Ok(())
        })
    }

    fn get_setting_json(
        &self,
        key: &str,
    ) -> BoxFuture<'_, Result<Option<Value>, CalendarStorageError>> {
        let key = key.to_owned();
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(guard.settings.get(&key).cloned())
        })
    }

    fn set_setting_json(
        &self,
        key: &str,
        value: Value,
    ) -> BoxFuture<'_, Result<(), CalendarStorageError>> {
        let key = key.to_owned();
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.settings.insert(key, value);
            Ok(())
        })
    }

    fn record_activity(&self, note: String) -> BoxFuture<'_, Result<(), CalendarStorageError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.activity.push(note);
            Ok(())
        })
    }
}

/// Event payload forwarded to an optional cloud calendar connector (Google Calendar / Outlook).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudNewEvent {
    /// Event title.
    pub title: String,
    /// RFC 3339 start timestamp with offset.
    pub start: String,
    /// RFC 3339 end timestamp with offset.
    pub end: String,
    /// Optional location.
    pub location: Option<String>,
    /// Optional notes.
    pub notes: Option<String>,
}

/// Optional host bridge routing `calendar` and `add_event` through Space-scoped cloud connectors.
pub trait CloudCalendarBridge: fmt::Debug + Send + Sync {
    /// Fetches upcoming events from the Space's cloud calendar, returning `None` when no cloud
    /// calendar is configured/usable for the caller so execution falls back to the Mac helper.
    fn upcoming(
        &self,
        room: RoomId,
        worker: Option<TaskId>,
        days: u32,
    ) -> BoxFuture<'_, Option<Result<String, String>>>;

    /// Adds an event via the Space's cloud calendar, returning `None` when no cloud calendar is
    /// configured/usable for the caller.
    fn add_event(
        &self,
        room: RoomId,
        worker: Option<TaskId>,
        event: CloudNewEvent,
    ) -> BoxFuture<'_, Option<Result<String, String>>>;
}

/// Default bridge with no cloud calendar connectors configured.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoCloudCalendar;

impl CloudCalendarBridge for NoCloudCalendar {
    fn upcoming(
        &self,
        _room: RoomId,
        _worker: Option<TaskId>,
        _days: u32,
    ) -> BoxFuture<'_, Option<Result<String, String>>> {
        Box::pin(async { None })
    }

    fn add_event(
        &self,
        _room: RoomId,
        _worker: Option<TaskId>,
        _event: CloudNewEvent,
    ) -> BoxFuture<'_, Option<Result<String, String>>> {
        Box::pin(async { None })
    }
}

/// Plugin-isolated SQLite telemetry store backed by `plugin_calendar_sync_log`.
#[derive(Clone, Debug)]
pub(crate) struct CalendarTelemetryStore {
    store: PluginStoreHandle,
}

impl CalendarTelemetryStore {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn record(
        &self,
        event_id: String,
        action: &str,
        detail: Option<String>,
        created_at_secs: i64,
    ) -> Result<(), PluginError> {
        let detail_param = detail.map_or(SqlParam::Null, SqlParam::Text);
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_calendar_sync_log \
                 (event_id, action, detail, created_at_secs) \
                 VALUES (?, ?, ?, ?)",
                vec![
                    SqlParam::Text(event_id),
                    SqlParam::Text(action.to_owned()),
                    detail_param,
                    SqlParam::Integer(created_at_secs),
                ],
            )
            .await?;
        self.prune().await
    }

    async fn prune(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_LOGS_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT event_id FROM plugin_calendar_sync_log \
                 ORDER BY created_at_secs DESC, event_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Some(id) = row.get("event_id").and_then(Value::as_str) {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_calendar_sync_log WHERE event_id = ?",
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
                "SELECT COUNT(*) AS cnt FROM plugin_calendar_sync_log",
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
