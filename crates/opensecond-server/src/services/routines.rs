//! Kernel adapter bridging `opensecond-plugin-routines` to `opensecond-db`, `HookBus`,
//! `RoomsService`, `MeetingPrep`, and `ActivityLog`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::event::NewEvent;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DependencyStore, EventStore, SettingKey, SettingStore};
pub use opensecond_plugin_routines::{
    MemoryRoutineStorage, QUIET_KEY, Quiet, ROUTINES_KEY, Routine, RoutineControlBridge,
    RoutineRoomsReader, RoutineService, RoutineSignalSink, RoutineStorage, RoutineStorageError,
};
use opensecond_plugin_sdk::SignalEvent;

use crate::plugins::HookBus;
use crate::services::activity::ActivityLog;
use crate::services::meeting_prep::MeetingPrep;
use crate::services::messaging::news::NEWS_WAKES;
use crate::services::quiet::{PeriodicTickError, PeriodicTickSource};
use crate::services::rooms::RoomsService;

/// Builds a [`RoutineService`] backed by kernel settings, events, and dependency stores.
#[must_use]
pub fn build_routine_service(
    settings: SettingStore,
    events: EventStore,
    dependencies: DependencyStore,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
) -> RoutineService {
    RoutineService::new(
        Arc::new(KernelRoutineStorage {
            settings,
            events,
            dependencies,
        }),
        clock,
        zone,
    )
}

/// Attaches the kernel [`HookBus`] as the routine signal sink.
pub fn attach_hooks(routines: &RoutineService, hooks: HookBus) {
    routines.use_signal_sink(Arc::new(KernelRoutineSignals(hooks)));
}

/// Adapts [`RoutineService`] and [`RoomsService`] to [`PeriodicTickSource`] so wake scheduling
/// can poll due routines without depending on the routines plugin directly.
#[derive(Clone, Debug)]
pub struct RoutinePeriodicTick {
    routines: RoutineService,
    rooms: RoomsService,
}

impl RoutinePeriodicTick {
    /// Creates a periodic tick adapter driving `routines` with conversation context from `rooms`.
    #[must_use]
    pub fn new(routines: RoutineService, rooms: RoomsService) -> Self {
        Self { routines, rooms }
    }
}

impl PeriodicTickSource for RoutinePeriodicTick {
    fn tick(&self) -> BoxFuture<'_, Result<usize, PeriodicTickError>> {
        Box::pin(async move {
            self.routines
                .tick(&self.rooms)
                .await
                .map_err(|err| PeriodicTickError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelRoutineStorage {
    settings: SettingStore,
    events: EventStore,
    dependencies: DependencyStore,
}

impl RoutineStorage for KernelRoutineStorage {
    fn get_routines(&self) -> BoxFuture<'_, Result<Option<Vec<Routine>>, RoutineStorageError>> {
        let key: SettingKey<Vec<Routine>> = SettingKey::new(ROUTINES_KEY);
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }

    fn set_routines(
        &self,
        routines: Vec<Routine>,
    ) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        let key: SettingKey<Vec<Routine>> = SettingKey::new(ROUTINES_KEY);
        Box::pin(async move {
            self.settings
                .set(&key, &routines)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }

    fn get_quiet(&self) -> BoxFuture<'_, Result<Option<Quiet>, RoutineStorageError>> {
        let key: SettingKey<Quiet> = SettingKey::new(QUIET_KEY);
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }

    fn set_quiet(&self, quiet: Quiet) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        let key: SettingKey<Quiet> = SettingKey::new(QUIET_KEY);
        Box::pin(async move {
            self.settings
                .set(&key, &quiet)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }

    fn set_switch(&self, key: String, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        let key: SettingKey<bool> = SettingKey::named(key);
        Box::pin(async move {
            self.settings
                .set(&key, &on)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }

    fn event_exists(&self, key: &str) -> BoxFuture<'_, Result<bool, RoutineStorageError>> {
        let key = key.to_owned();
        Box::pin(async move {
            self.events
                .exists(&key)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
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
            let event = NewEvent::new(room, "routine", text).once(key);
            self.events
                .add(event, at)
                .await
                .map(|added| added.is_some())
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }

    fn skipped_morning_brief(&self) -> BoxFuture<'_, Result<Vec<String>, RoutineStorageError>> {
        Box::pin(async move {
            crate::services::connections::skipped_for_routine(
                &self.dependencies,
                crate::services::connections::dependencies::MORNING_BRIEF,
            )
            .await
            .map(|items| items.into_iter().map(|s| s.line).collect())
            .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }
}

impl RoutineRoomsReader for RoomsService {
    fn said_since(&self, since: Timestamp) -> BoxFuture<'_, Result<String, RoutineStorageError>> {
        Box::pin(async move {
            self.said_since(since, None)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelRoutineSignals(HookBus);

impl RoutineSignalSink for KernelRoutineSignals {
    fn emit_signal(&self, event: SignalEvent) {
        self.0.on_signal_event(event);
    }
}

/// Kernel control bridge handling `set_routines` side effects.
#[derive(Clone, Debug)]
pub(crate) struct KernelRoutineControl {
    routines: RoutineService,
    meeting_prep: MeetingPrep,
    activity: ActivityLog,
}

impl KernelRoutineControl {
    pub(crate) fn new(
        routines: RoutineService,
        meeting_prep: MeetingPrep,
        activity: ActivityLog,
    ) -> Self {
        Self {
            routines,
            meeting_prep,
            activity,
        }
    }
}

impl RoutineControlBridge for KernelRoutineControl {
    fn set_news_wakes(&self, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async move { self.routines.set_switch_key(NEWS_WAKES.name(), on).await })
    }

    fn set_meeting_prep(&self, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async move {
            self.meeting_prep
                .set_enabled(on)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }

    fn record_activity(&self, note: String) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async move {
            self.activity
                .note(note)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }
}
