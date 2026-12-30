//! Kernel adapter bridging `opensecond-plugin-calendar` to `opensecond-db` stores,
//! `ActivityLog`, and Space-scoped cloud calendar connectors.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::task::TaskId;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{CalendarStore, DayEvent, SettingKey, SettingStore};
pub use opensecond_plugin_calendar::{
    CalendarError, CalendarItems, CalendarProvider, CalendarService, CalendarStorage,
    CalendarStorageError, CalendarViewError, CloudCalendarBridge, CloudNewEvent, DayEventRecord,
    HttpMacCalendar, ItemsError, NoCalendar, NoItems, number, text_of, truthy,
};
use serde_json::Value;

use crate::services::activity::ActivityLog;
use crate::services::connections::ConnectionService;

/// What the kernel calendar service adapter is built from.
#[derive(Debug)]
pub struct CalendarParts {
    /// Where the events and reminders come from.
    pub provider: Arc<dyn CalendarProvider>,
    /// What the person has to work on.
    pub items: Arc<dyn CalendarItems>,
    /// The days seen.
    pub days: CalendarStore,
    /// The settings (the blocks, the tools' last reads).
    pub settings: SettingStore,
    /// The activity log.
    pub activity: ActivityLog,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// The server's time zone: whose days these are.
    pub zone: TimeZone,
}

/// Builds a [`CalendarService`] backed by the kernel SQLite/settings/activity storage adapter.
#[must_use]
pub fn build_calendar_service(parts: CalendarParts) -> CalendarService {
    let CalendarParts {
        provider,
        items,
        days,
        settings,
        activity,
        clock,
        zone,
    } = parts;
    CalendarService::new(opensecond_plugin_calendar::CalendarParts {
        provider,
        items,
        storage: Arc::new(KernelCalendarStorage {
            days,
            settings,
            activity,
        }),
        clock,
        zone,
    })
}

/// Kernel persistence adapter implementing [`CalendarStorage`] over `opensecond-db`.
#[derive(Clone, Debug)]
struct KernelCalendarStorage {
    days: CalendarStore,
    settings: SettingStore,
    activity: ActivityLog,
}

impl CalendarStorage for KernelCalendarStorage {
    fn between(
        &self,
        from: &str,
        to: &str,
    ) -> BoxFuture<'_, Result<Vec<String>, CalendarStorageError>> {
        let from = from.to_owned();
        let to = to.to_owned();
        Box::pin(async move {
            self.days
                .between(&from, &to)
                .await
                .map_err(|err| CalendarStorageError(err.to_string()))
        })
    }

    fn replace_days(
        &self,
        days: Vec<String>,
        rows: Vec<DayEventRecord>,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CalendarStorageError>> {
        Box::pin(async move {
            let db_rows: Vec<DayEvent> = rows
                .into_iter()
                .map(|row| DayEvent {
                    day: row.day,
                    id: row.id,
                    event: row.event,
                })
                .collect();
            self.days
                .replace(&days, db_rows, at)
                .await
                .map_err(|err| CalendarStorageError(err.to_string()))
        })
    }

    fn get_setting_json(
        &self,
        key: &str,
    ) -> BoxFuture<'_, Result<Option<Value>, CalendarStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map_err(|err| CalendarStorageError(err.to_string()))
        })
    }

    fn set_setting_json(
        &self,
        key: &str,
        value: Value,
    ) -> BoxFuture<'_, Result<(), CalendarStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .set(&key, &value)
                .await
                .map_err(|err| CalendarStorageError(err.to_string()))
        })
    }

    fn record_activity(&self, note: String) -> BoxFuture<'_, Result<(), CalendarStorageError>> {
        Box::pin(async move {
            self.activity
                .note(note)
                .await
                .map_err(|err| CalendarStorageError(err.to_string()))
        })
    }
}

/// Space-scoped cloud calendar connector bridge implementing [`CloudCalendarBridge`].
#[derive(Clone, Debug)]
pub(crate) struct KernelCloudCalendar {
    connections: ConnectionService,
}

impl KernelCloudCalendar {
    pub(crate) fn new(connections: ConnectionService) -> Self {
        Self { connections }
    }

    async fn caller_space(&self, room: RoomId, worker: Option<TaskId>) -> SpaceId {
        if let Some(task) = worker
            && let Ok(all) = self.connections.scopes_all_meta().await
            && let Some(meta) = all.into_iter().find(|m| m.task == Some(task))
        {
            return meta.space;
        }
        match self.connections.scope_meta(room).await {
            Ok(Some(meta)) => meta.space,
            _ => SpaceId::PERSONAL,
        }
    }
}

impl CloudCalendarBridge for KernelCloudCalendar {
    fn upcoming(
        &self,
        room: RoomId,
        worker: Option<TaskId>,
        days: u32,
    ) -> BoxFuture<'_, Option<Result<String, String>>> {
        Box::pin(async move {
            let space = self.caller_space(room, worker).await;
            let external = self.connections.external_connectors()?;
            let cloud = external.cloud_calendar(space).await?;
            Some(
                external
                    .calendar_upcoming(&cloud, days)
                    .await
                    .map_err(|why| format!("{}: {why}", cloud.id)),
            )
        })
    }

    fn add_event(
        &self,
        room: RoomId,
        worker: Option<TaskId>,
        event: CloudNewEvent,
    ) -> BoxFuture<'_, Option<Result<String, String>>> {
        Box::pin(async move {
            let space = self.caller_space(room, worker).await;
            let external = self.connections.external_connectors()?;
            let cloud = external.cloud_calendar(space).await?;
            let mapped = crate::services::connections::ExternalCalendarEvent {
                title: event.title,
                start: event.start,
                end: event.end,
                location: event.location,
                notes: event.notes,
            };
            Some(
                external
                    .calendar_add(&cloud, &mapped)
                    .await
                    .map_err(|why| format!("{}: {why}", cloud.id)),
            )
        })
    }
}
