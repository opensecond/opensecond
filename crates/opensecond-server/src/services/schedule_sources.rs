//! Kernel schedule source and periodic routine tick adapters bridging
//! `opensecond-plugin-routines` cleanly to `WakeService`, `RoomsService`, and `ScheduledService`.

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::scheduled::{ScheduledItem, ScheduledTask};
use opensecond_api::wake::Watch;
use opensecond_core::RoomId;
use opensecond_core::schedule::every;
use opensecond_plugin_routines::{
    AssistantSchedule as PluginAssistantSchedule, OpenTaskRef, RoutineRoomsReader,
    RoutineStorageError, RoutinesPlugin, ScheduleSourcesData, ScheduledCheckin,
};

use crate::services::quiet::{PeriodicTickError, PeriodicTickSource};
use crate::services::rooms::RoomsService;
use crate::services::scheduled::{ScheduleSource, tasks_in};
use crate::services::wake::WakeService;

impl RoutineRoomsReader for RoomsService {
    fn said_since(&self, since: Timestamp) -> BoxFuture<'_, Result<String, RoutineStorageError>> {
        Box::pin(async move {
            self.said_since(since, None)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }
}

/// Adapts an optional [`RoutinesPlugin`] and [`RoomsService`] to [`PeriodicTickSource`] so wake
/// scheduling can poll due routines without querying `plugin_routines_kv` when the routines
/// plugin is absent or disabled.
#[derive(Clone, Debug)]
pub struct RoutinePeriodicTick {
    plugin: Option<RoutinesPlugin>,
    rooms: RoomsService,
}

impl RoutinePeriodicTick {
    /// Creates a periodic tick adapter driving `plugin`'s `RoutineService` once initialized.
    #[must_use]
    pub const fn new(plugin: Option<RoutinesPlugin>, rooms: RoomsService) -> Self {
        Self { plugin, rooms }
    }
}

impl PeriodicTickSource for RoutinePeriodicTick {
    fn tick(&self) -> BoxFuture<'_, Result<usize, PeriodicTickError>> {
        Box::pin(async move {
            let Some(plugin) = self.plugin.as_ref() else {
                return Ok(0);
            };
            if plugin.plugin_store().is_none() {
                return Ok(0);
            }
            let Some(service) = plugin.service() else {
                return Ok(0);
            };
            service
                .tick(&self.rooms)
                .await
                .map_err(|err| PeriodicTickError(err.to_string()))
        })
    }
}

/// Kernel schedule source exposing watches, check-ins, and (when enabled) routines to the
/// Scheduled page.
#[derive(Clone, Debug)]
pub struct AssistantSchedule {
    data: KernelScheduleData,
    routines: Option<RoutinesPlugin>,
}

impl AssistantSchedule {
    /// Builds a schedule source reading watches/check-ins from `wake` and routines from
    /// `routines` when initialized.
    #[must_use]
    pub const fn new(wake: WakeService, routines: Option<RoutinesPlugin>) -> Self {
        Self {
            data: KernelScheduleData { wake },
            routines,
        }
    }
}

#[derive(Clone, Debug)]
struct KernelScheduleData {
    wake: WakeService,
}

impl ScheduleSourcesData for KernelScheduleData {
    fn watches(&self) -> BoxFuture<'_, Vec<Watch>> {
        Box::pin(async move {
            match self.wake.watches().await {
                Ok(watches) => watches,
                Err(error) => {
                    tracing::warn!(%error, "the watches can't be read");
                    Vec::new()
                }
            }
        })
    }

    fn checkins(&self) -> BoxFuture<'_, Vec<ScheduledCheckin>> {
        Box::pin(async move {
            match self.wake.checkins().await {
                Ok(checkins) => checkins
                    .into_iter()
                    .map(|checkin| {
                        let task_ids = tasks_in(&checkin.why)
                            .into_iter()
                            .map(opensecond_api::ids::TaskId::get)
                            .collect();
                        ScheduledCheckin { checkin, task_ids }
                    })
                    .collect(),
                Err(error) => {
                    tracing::warn!(%error, "the check-ins can't be read");
                    Vec::new()
                }
            }
        })
    }

    fn open_tasks(&self) -> BoxFuture<'_, Vec<OpenTaskRef>> {
        Box::pin(async { Vec::new() })
    }
}

impl ScheduleSource for AssistantSchedule {
    fn items(&self) -> BoxFuture<'_, Vec<ScheduledItem>> {
        Box::pin(async move {
            if let Some(plugin) = self.routines.as_ref()
                && plugin.plugin_store().is_some()
                && let Some(service) = plugin.service()
            {
                return PluginAssistantSchedule::new(self.data.clone(), service.clone())
                    .read()
                    .await;
            }
            let mut items = Vec::new();
            let main_room = opensecond_api::ids::RoomId::new(RoomId::MAIN.get());
            for watch in self.data.watches().await {
                let runner = format!("watch:{}", watch.id);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a watch's period in minutes: positive and far inside u64's range"
                )]
                let whole_minutes = watch.every.max(0.0).round() as u64;
                items.push(ScheduledItem {
                    id: runner,
                    kind: "watch".into(),
                    title: watch.title.unwrap_or(watch.what),
                    next_at: Some(watch.next_at),
                    repeat: Some(every(whole_minutes)),
                    room: watch.room.unwrap_or(main_room),
                    note: Some(watch.note).filter(|note| !note.is_empty()),
                    note_at: watch.note_at,
                    tasks: Vec::new(),
                    watch: Some(opensecond_api::ids::WatchId::new(watch.id)),
                    checkin: None,
                });
            }
            for entry in self.data.checkins().await {
                let checkin = entry.checkin;
                let at = checkin.at.as_str().to_owned();
                items.push(ScheduledItem {
                    id: format!("checkin:{at}"),
                    kind: "checkin".into(),
                    title: checkin.why,
                    next_at: Some(checkin.at),
                    repeat: None,
                    room: checkin.room.unwrap_or(main_room),
                    note: None,
                    note_at: None,
                    tasks: entry
                        .task_ids
                        .into_iter()
                        .take(1)
                        .map(|id| ScheduledTask {
                            id: opensecond_api::ids::TaskId::new(id),
                            title: String::new(),
                            status: "".into(),
                        })
                        .collect(),
                    watch: None,
                    checkin: Some(opensecond_api::time::Timestamp::from(at)),
                });
            }
            items
        })
    }
}
