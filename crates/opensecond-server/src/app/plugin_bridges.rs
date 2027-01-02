//! Thin host bridges connecting self-contained Wave 1 (`notes`, `calendar`, `health`, `family`,
//! `routines`) and Wave 4/5 (`lab`, `memory`, `theme`, `onboarding`) plugins to kernel services
//! (`ActivityLog`, `ConnectionService`, `RecallService`, `ThemeService`, `Presence`, `LiveHub`,
//! `TalkService`, `EventStore`, `DependencyStore`, `HookBus`, `MeetingPrep`, `SettingStore`,
//! `LogStore`, `ConversationStore`, `Database`, `PluginRegistry`).

use std::convert::Infallible;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use axum::response::sse::Event;
use futures_util::Stream;
use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::ids::MessageId as ApiMessageId;
use opensecond_api::live::Live;
use opensecond_api::theme::{ThemeChoice, ThemePage};
use opensecond_core::event::NewEvent;
use opensecond_core::memory::recall::{Filter, Found, ReadableScope, source};
use opensecond_core::task::TaskId;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{
    ConversationStore, Database, DependencyStore, EventStore, LogStore, SettingKey, SettingStore,
};
use opensecond_plugin_calendar::{
    CalendarActivitySink, CalendarStorageError, CloudCalendarBridge, CloudNewEvent,
};
use opensecond_plugin_family::{
    FamilyHostBridge, FamilyStorageError, FamilyTalkError, FamilyThemeError, FamilyThemePort,
};
use opensecond_plugin_health::{HealthActivitySink, HealthStorageError};
use opensecond_plugin_lab::{LabPluginStoreProvider, LabStorageError, LabWakeCounter};
use opensecond_plugin_memory::{
    FactEventSink, FactService, LearningChatReader, LearningService, MEMORY_PLUGIN_ID,
    MemoryPlugin, MemoryStorageError, PluginCorrectionStorage, SaidRecord,
};
use opensecond_plugin_messaging::news::NEWS_WAKES;
use opensecond_plugin_notes::{NoteRecallBridge, NoteStorageError};
use opensecond_plugin_onboarding::EnabledPluginCheck;
use opensecond_plugin_routines::{
    PluginRoutineStorage, QUIET_KEY, Quiet, Routine, RoutineControlBridge, RoutineEventBridge,
    RoutineService, RoutineSignalSink, RoutineStorage, RoutineStorageError,
};
use opensecond_plugin_sdk::{PluginStoreHandle, SignalEvent};
use opensecond_plugin_theme::{
    ThemeError, ThemeLogSink, ThemeService, ThemeStorageError, page as theme_page,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::plugin_bridges_w23::plugin_store_handle;
use crate::convert::message_to_api;
use crate::plugins::{DbPluginStorage, HookBus, PluginRegistry};
use crate::services::activity::ActivityLog;
use crate::services::connections::ConnectionService;
use crate::services::live::LiveHub;
use crate::services::meeting_prep::MeetingPrep;
use crate::services::presence::Presence;
use crate::services::recall::RecallService;
use crate::services::talk::{Said, TalkError, TalkService};

/// Activity-log sink bridging `CalendarPlugin` mutations into Core's `ActivityLog`.
#[derive(Clone, Debug)]
pub(super) struct KernelCalendarActivity(pub(super) ActivityLog);

impl CalendarActivitySink for KernelCalendarActivity {
    fn note(&self, text: String) -> BoxFuture<'_, Result<(), CalendarStorageError>> {
        Box::pin(async move {
            self.0
                .note(text)
                .await
                .map_err(|err| CalendarStorageError(err.to_string()))
        })
    }
}

/// Space-scoped cloud calendar connector bridge implementing [`CloudCalendarBridge`].
#[derive(Clone, Debug)]
pub(super) struct KernelCloudCalendar {
    connections: ConnectionService,
}

impl KernelCloudCalendar {
    pub(super) fn new(connections: ConnectionService) -> Self {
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

/// Activity-log sink bridging `HealthPlugin` ingest/walk-closure notes into Core's `ActivityLog`.
#[derive(Clone, Debug)]
pub(super) struct KernelHealthActivity(pub(super) ActivityLog);

impl HealthActivitySink for KernelHealthActivity {
    fn note(&self, text: String) -> BoxFuture<'_, Result<(), HealthStorageError>> {
        Box::pin(async move {
            self.0
                .note(text)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }
}

/// Kernel recall bridge restricting `note_search` queries to the `note` source.
#[derive(Clone, Debug)]
pub(super) struct KernelNoteRecall {
    recall: RecallService,
}

impl KernelNoteRecall {
    pub(super) fn new(recall: RecallService) -> Self {
        Self { recall }
    }
}

impl NoteRecallBridge for KernelNoteRecall {
    fn search_notes<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Found, NoteStorageError>> {
        Box::pin(async move {
            let filter = Filter {
                source: Some(source::NOTE.to_owned()),
                ..Filter::default()
            };
            let scope = ReadableScope::Space {
                space: SpaceId::PERSONAL,
                room_cutoff: None,
            };
            self.recall
                .search(query, limit, &filter, &scope)
                .await
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }
}

/// Theme port bridging `FamilyPlugin` to `ThemeService`.
#[derive(Clone, Debug)]
pub(super) struct KernelFamilyTheme {
    pub(super) theme: ThemeService,
}

impl FamilyThemePort for KernelFamilyTheme {
    fn choice<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<ThemeChoice, FamilyThemeError>> {
        Box::pin(async move {
            self.theme
                .for_person(person)
                .choice()
                .await
                .map_err(|err| FamilyThemeError::Storage(err.to_string()))
        })
    }

    fn page<'a>(&'a self, person: &'a str) -> BoxFuture<'a, Result<ThemePage, FamilyThemeError>> {
        Box::pin(async move {
            self.theme
                .for_person(person)
                .page()
                .await
                .map_err(|err| FamilyThemeError::Storage(err.to_string()))
        })
    }

    fn change<'a>(
        &'a self,
        person: &'a str,
        change: &'a Value,
        preview: bool,
    ) -> BoxFuture<'a, Result<ThemePage, FamilyThemeError>> {
        Box::pin(async move {
            self.theme
                .for_person(person)
                .change(change, preview)
                .await
                .map(|choice| theme_page(&choice))
                .map_err(|err| match err {
                    ThemeError::Refused(refusal) => FamilyThemeError::Refused(refusal.to_string()),
                    ThemeError::Storage(other) => FamilyThemeError::Storage(other.to_string()),
                    _ => FamilyThemeError::Storage(err.to_string()),
                })
        })
    }
}

/// Kernel host bridge exposing presence, live SSE streams, room talk, and read receipts to
/// `FamilyPlugin`.
#[derive(Clone, Debug)]
pub(super) struct KernelFamilyHost {
    pub(super) presence: Presence,
    pub(super) live: LiveHub,
    pub(super) stopping: CancellationToken,
    pub(super) talk: TalkService,
}

impl FamilyHostBridge for KernelFamilyHost {
    fn presence_looking(&self, room: RoomId) {
        self.presence.looking(room);
    }

    fn live_now(&self, room: RoomId) -> Option<Live> {
        self.live.now(room)
    }

    fn live_stream(
        &self,
        room: RoomId,
    ) -> Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> {
        Box::pin(crate::routes::live::events(
            self.live.subscribe(room),
            self.stopping.clone(),
        ))
    }

    fn talk(
        &self,
        room: RoomId,
        text: String,
    ) -> BoxFuture<'_, Result<ApiMessageId, FamilyTalkError>> {
        Box::pin(async move {
            let said = self
                .talk
                .talk(room, text, None)
                .await
                .map_err(|err| match err {
                    TalkError::Busy => FamilyTalkError::TooManyWaiting(err.to_string()),
                    TalkError::ShuttingDown => FamilyTalkError::Draining(err.to_string()),
                    other => FamilyTalkError::Failed(other.to_string()),
                })?;
            Ok(match said {
                Said::Posted(message) | Said::Duplicate(message) => message_to_api(message.id),
                Said::Queued(queued) => ApiMessageId::new(queued.get()),
            })
        })
    }

    fn seen(&self, room: RoomId) -> BoxFuture<'_, Result<(), FamilyStorageError>> {
        Box::pin(async move {
            self.talk
                .seen(room)
                .await
                .map_err(|err| FamilyStorageError(err.to_string()))
        })
    }
}

/// Event dispatch and outage bridge for `PluginRoutineStorage` over Core's `EventStore` and
/// `DependencyStore`.
#[derive(Clone, Debug)]
pub(super) struct KernelRoutineEvents {
    pub(super) events: EventStore,
    pub(super) dependencies: DependencyStore,
}

impl RoutineEventBridge for KernelRoutineEvents {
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

/// Thin wrapper over [`PluginRoutineStorage`] that mirrors `set_quiet` into Core `settings['quiet']`
/// so Core's `QuietService` (`talk`, `wake`) stays synchronized without depending on the routines
/// plugin.
#[derive(Clone, Debug)]
pub(super) struct SyncedRoutineStorage {
    pub(super) inner: PluginRoutineStorage,
    pub(super) settings: SettingStore,
}

impl RoutineStorage for SyncedRoutineStorage {
    fn get_routines(&self) -> BoxFuture<'_, Result<Option<Vec<Routine>>, RoutineStorageError>> {
        self.inner.get_routines()
    }

    fn set_routines(
        &self,
        routines: Vec<Routine>,
    ) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        self.inner.set_routines(routines)
    }

    fn get_quiet(&self) -> BoxFuture<'_, Result<Option<Quiet>, RoutineStorageError>> {
        self.inner.get_quiet()
    }

    fn set_quiet(&self, quiet: Quiet) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async move {
            self.inner.set_quiet(quiet.clone()).await?;
            let key: SettingKey<Quiet> = SettingKey::new(QUIET_KEY);
            self.settings
                .set(&key, &quiet)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
    }

    fn set_switch(&self, key: String, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        self.inner.set_switch(key, on)
    }

    fn get_switch(&self, key: &str) -> BoxFuture<'_, Result<Option<bool>, RoutineStorageError>> {
        self.inner.get_switch(key)
    }

    fn event_exists(&self, key: &str) -> BoxFuture<'_, Result<bool, RoutineStorageError>> {
        self.inner.event_exists(key)
    }

    fn add_routine_event(
        &self,
        room: RoomId,
        text: String,
        key: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, RoutineStorageError>> {
        self.inner.add_routine_event(room, text, key, at)
    }

    fn skipped_morning_brief(&self) -> BoxFuture<'_, Result<Vec<String>, RoutineStorageError>> {
        self.inner.skipped_morning_brief()
    }
}

/// Signal sink forwarding routine signals to the kernel [`HookBus`].
#[derive(Clone, Debug)]
pub(super) struct KernelRoutineSignals(pub(super) HookBus);

impl RoutineSignalSink for KernelRoutineSignals {
    fn emit_signal(&self, event: SignalEvent) {
        self.0.on_signal_event(event);
    }
}

/// Kernel control bridge handling `set_routines` side effects (`news`, `meeting_prep`, activity).
#[derive(Clone, Debug)]
pub(super) struct KernelRoutineControl {
    pub(super) routines: RoutineService,
    pub(super) settings: SettingStore,
    pub(super) meeting_prep: MeetingPrep,
    pub(super) activity: ActivityLog,
}

impl RoutineControlBridge for KernelRoutineControl {
    fn set_news_wakes(&self, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
        Box::pin(async move {
            let db_key = SettingKey::<bool>::new(NEWS_WAKES.name());
            let plugin_key = SettingKey::<bool>::named(format!(
                "plugin:{}:{}",
                opensecond_plugin_messaging::MESSAGING_PLUGIN_ID,
                NEWS_WAKES.name()
            ));
            self.routines.set_switch_key(NEWS_WAKES.name(), on).await?;
            self.settings
                .set(&plugin_key, &on)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))?;
            self.settings
                .set(&db_key, &on)
                .await
                .map_err(|err| RoutineStorageError(err.to_string()))
        })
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

// ---------------------------------------------------------------------------
// Wave 4 & Wave 5 bridges: lab, memory, theme, onboarding
// ---------------------------------------------------------------------------

/// Core provider exposing namespace-isolated [`PluginStoreHandle`]s to `PluginLabStorage`.
#[derive(Clone, Debug)]
pub(super) struct KernelLabPluginStoreProvider(pub(super) Database);

impl LabPluginStoreProvider for KernelLabPluginStoreProvider {
    fn plugin_store(&self, plugin_id: &str) -> Result<PluginStoreHandle, LabStorageError> {
        let store = self
            .0
            .plugin_store(plugin_id)
            .map_err(|err| LabStorageError(err.to_string()))?;
        Ok(PluginStoreHandle::new(Arc::new(DbPluginStorage::new(
            store,
        ))))
    }
}

/// Core wake-turn counter reading `messages` and `log_lines` for `PluginLabStorage`.
#[derive(Clone, Debug)]
pub(super) struct KernelLabWakeCounter {
    pub(super) log: LogStore,
    pub(super) quiet_line: &'static str,
}

impl LabWakeCounter for KernelLabWakeCounter {
    fn wake_counts_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<opensecond_plugin_lab::WakeCounts, LabStorageError>> {
        Box::pin(async move {
            let counts = self
                .log
                .wake_counts_since(since, self.quiet_line)
                .await
                .map_err(|err| LabStorageError(err.to_string()))?;
            Ok(opensecond_plugin_lab::WakeCounts {
                event_turns: counts.event_turns,
                quiet_turns: counts.quiet_turns,
            })
        })
    }
}

/// Kernel event sink forwarding [`FactService`] change events into Core's `EventStore`.
#[derive(Clone, Debug)]
pub(super) struct KernelFactEventSink(pub(super) EventStore);

impl FactEventSink for KernelFactEventSink {
    fn record_event(
        &self,
        event: NewEvent,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<(), MemoryStorageError>> {
        Box::pin(async move {
            self.0
                .add(event, now)
                .await
                .map(drop)
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }
}

/// Builds a [`FactService`] delivering fact change events through `events` and optionally attached
/// to `memory`.
#[must_use]
pub fn build_fact_service(
    root: PathBuf,
    clock: Arc<dyn Clock>,
    events: EventStore,
    memory: Option<&MemoryPlugin>,
) -> FactService {
    let service = FactService::new(root, clock, Arc::new(KernelFactEventSink(events)));
    match memory {
        Some(plugin) => plugin.attach_facts(service),
        None => service,
    }
}

/// Core chat-log reader supplying cross-room messages to [`PluginCorrectionStorage`].
#[derive(Clone, Debug)]
pub(super) struct KernelLearningChatReader(pub(super) ConversationStore);

impl LearningChatReader for KernelLearningChatReader {
    fn said_since(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<SaidRecord>, MemoryStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .said_since(after)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))?
                .into_iter()
                .map(|said| SaidRecord {
                    id: said.id,
                    room: said.room,
                    room_name: said.room_name,
                    mine: said.mine,
                    is_guest: false,
                    text: said.text,
                    at: said.at,
                })
                .collect())
        })
    }
}

/// Builds a [`LearningService`] backed by `PluginCorrectionStorage` (`plugin_memory_corrections`
/// and `plugin:memory:lessons`) plus Core's `ConversationStore`.
#[must_use]
pub fn build_learning_service(db: &Database, clock: Arc<dyn Clock>) -> LearningService {
    let store = plugin_store_handle(db, MEMORY_PLUGIN_ID);
    let storage = Arc::new(PluginCorrectionStorage::new(
        store,
        Arc::new(KernelLearningChatReader(db.conversation())),
    ));
    LearningService::new(storage, clock)
}

/// Core activity-log sink forwarding `PluginThemeStorage` change lines into Core's `LogStore`.
#[derive(Clone, Debug)]
pub(super) struct KernelThemeLogSink(pub(super) LogStore);

impl ThemeLogSink for KernelThemeLogSink {
    fn log_change(
        &self,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), ThemeStorageError>> {
        Box::pin(async move {
            self.0
                .add(text, at)
                .await
                .map(drop)
                .map_err(|err| ThemeStorageError(err.to_string()))
        })
    }
}

/// Cycle-free [`EnabledPluginCheck`] reading live plugin enablement from [`PluginRegistry`].
pub(super) struct KernelEnabledPluginCheck {
    check: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    agents_is_plugin: bool,
}

impl std::fmt::Debug for KernelEnabledPluginCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KernelEnabledPluginCheck")
            .field("agents_is_plugin", &self.agents_is_plugin)
            .finish_non_exhaustive()
    }
}

impl KernelEnabledPluginCheck {
    pub(super) fn new(plugins: &PluginRegistry) -> Self {
        Self {
            check: plugins.enabled_checker(),
            agents_is_plugin: plugins.has_builtin("agents"),
        }
    }
}

impl EnabledPluginCheck for KernelEnabledPluginCheck {
    fn is_plugin_enabled(&self, plugin_id: &str) -> bool {
        if plugin_id == "agents" && !self.agents_is_plugin {
            return true;
        }
        (self.check)(plugin_id)
    }
}
