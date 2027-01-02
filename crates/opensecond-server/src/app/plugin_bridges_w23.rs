//! Thin host bridges connecting Wave 2 & Wave 3 self-contained plugins (`hands`, `provisioning`,
//! `screen`, `calls`, `voice`, `messaging`) to kernel services (`ActivityLog`, `PushService`,
//! `RunnerService`, `Guard`, `WorkspaceTransferService`, `LiveHub`, `StateVersioner`,
//! `RoomStore`, `EventStore`, `MessageStore`, `SettingStore`, `TalkService`, `LogStore`,
//! `AgentStore`, `FactService`, `HookBus`, `ConnectionService`, `Database`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use axum::response::Response;
use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::connections::{ConnectionStart, OAuthCallbackQuery};
use opensecond_api::provisioning::ProvisionProgressEvent;
use opensecond_api::workspace::{TransferCodeRequest, TransferCodeResponse};
use opensecond_core::agents::AgentId;
use opensecond_core::chrome_profiles::DiscoveredBrowserProfile;
use opensecond_core::event::NewEvent;
use opensecond_core::live_screen::DisplayEndpointConfig;
use opensecond_core::memory::facts::Fact;
use opensecond_core::message::{Author, HistoryQuery, NewMessage};
use opensecond_core::push::Alert;
use opensecond_core::room::Room;
use opensecond_core::task::TaskId;
use opensecond_core::{Clock, MessageId, RoomId, SpaceId};
use opensecond_db::{
    AgentStore, Database, EventStore, LogStore, MessageStore, RoomStore, SettingKey, SettingStore,
};
use opensecond_plugin_calls::{CallRecorderPort, CallStorageError, CallsHostBridge};
use opensecond_plugin_hands::BrowserService;
use opensecond_plugin_hands::browser::desk::{self, StepGate, TaskDesk};
use opensecond_plugin_hands::browser::surface::{BrowserLog, Kit};
use opensecond_plugin_hands::browser::whatsapp::{WaChat as BrowserWaChat, WaError, WaTick};
use opensecond_plugin_hands::host::{
    BrowserGateControl, HandsNotifier, HandsStorageError, RemoteChromeDiscoveryPort,
};
use opensecond_plugin_hands::mac::MacService;
use opensecond_plugin_memory::FactService;
use opensecond_plugin_messaging::whatsapp_web::{Contact, Tick, WebSendError, WhatsAppWeb};
use opensecond_plugin_messaging::{
    ConnectorRoutingRule, IntakeRoutingStorage, IntakeSnapshotData, MESSAGING_PLUGIN_ID,
    MessagingConnectionHost, MessagingCoreStorage, MessagingRoomStore, MessagingSettingsStorage,
    MessagingStorageError, PluginMessagingSettings, PluginWhatsAppStorage, SignalDispatcher,
    WhatsAppStorage as _,
};
use opensecond_plugin_provisioning::{
    CloudVmService, ProvisioningLivePublisher, StateChangeNotifier as ProvisioningStateNotifier,
    TransferCodeMinter,
};
use opensecond_plugin_screen::{ScreenVmBridge, StateChangeNotifier as ScreenStateNotifier};
use opensecond_plugin_sdk::{
    MacError, PluginStoreHandle, PluginToolContext, RecorderCommand, SignalEvent,
};
use opensecond_plugin_voice::{
    VoiceAskOutcome, VoiceHostBridge, VoiceStorageError, VoiceTalkBridge, VoiceTalkError,
};
use serde_json::{Map, Value};

use crate::plugins::{DbPluginStorage, HookBus};
use crate::services::activity::ActivityLog;
use crate::services::connections::ConnectionService;
use crate::services::execution_gate::LeaseRevoker;
use crate::services::guard::Guard;
use crate::services::live::LiveHub;
use crate::services::push::PushService;
use crate::services::runner_api::Verb;
use crate::services::runners::RunnerService;
use crate::services::state_version::StateVersioner;
use crate::services::talk::TalkService;
use crate::services::workspace_transfer::WorkspaceTransferService;

/// Constructs a [`PluginStoreHandle`] backed by Core SQLite for `plugin_id`.
#[expect(
    clippy::expect_used,
    reason = "built-in plugin ids are compile-time static valid identifiers"
)]
pub(super) fn plugin_store_handle(db: &Database, plugin_id: &str) -> PluginStoreHandle {
    let store = db
        .plugin_store(plugin_id)
        .expect("built-in plugin id must be valid");
    PluginStoreHandle::new(Arc::new(DbPluginStorage::new(store)))
}

// ---------------------------------------------------------------------------
// Hands / Browser / Chrome host bridges
// ---------------------------------------------------------------------------

/// Activity log and push alert adapter over `ActivityLog` and `PushService`.
#[derive(Clone, Debug)]
pub(super) struct KernelHandsNotifier {
    activity: ActivityLog,
    push: Option<PushService>,
}

impl KernelHandsNotifier {
    pub(super) fn new(activity: ActivityLog, push: Option<PushService>) -> Self {
        Self { activity, push }
    }
}

impl HandsNotifier for KernelHandsNotifier {
    fn log_activity(&self, line: String) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.activity
                .note(line)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn push_alert(&self, alert: Alert) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(push) = &self.push {
                push.push(&alert).await;
            }
        })
    }
}

/// Builds a kernel-backed [`Kit`] for browser, Chrome, and Mac hands surfaces.
pub(super) fn build_hands_kit(
    desk: Arc<dyn TaskDesk>,
    gate: Arc<dyn StepGate>,
    push: Option<PushService>,
    activity: ActivityLog,
    clock: Arc<dyn Clock>,
    data_dir: &Path,
) -> Kit {
    Kit {
        desk,
        gate,
        notifier: Arc::new(KernelHandsNotifier::new(activity, push)),
        clock,
        logs: BrowserLog::new(data_dir),
    }
}

/// Exposes `RunnerService`'s `/chrome/profiles` endpoint to `opensecond-plugin-hands`.
#[derive(Clone, Debug)]
pub(super) struct KernelRemoteChromeDiscovery(RunnerService);

impl KernelRemoteChromeDiscovery {
    pub(super) fn new(runners: RunnerService) -> Self {
        Self(runners)
    }
}

impl RemoteChromeDiscoveryPort for KernelRemoteChromeDiscovery {
    fn discover_remote(&self) -> BoxFuture<'_, Vec<(DiscoveredBrowserProfile, String)>> {
        Box::pin(async move {
            let mut out = Vec::new();
            for machine in self.0.machines() {
                match self
                    .0
                    .runner_call(&machine, Verb::Get, "/chrome/profiles", None)
                    .await
                {
                    Ok(payload) => {
                        if let Some(items) = payload.get("profiles").cloned()
                            && let Ok(parsed) =
                                serde_json::from_value::<Vec<DiscoveredBrowserProfile>>(items)
                        {
                            for profile in parsed {
                                out.push((profile, machine.clone()));
                            }
                        }
                    }
                    Err(error) => {
                        tracing::debug!(
                            %error,
                            %machine,
                            "chrome discovery: runner /chrome/profiles unavailable"
                        );
                    }
                }
            }
            out
        })
    }
}

/// Exposes `Guard::reraise` and `Guard::clear_gate` to `browser_gate`.
#[derive(Clone, Debug)]
pub(super) struct KernelBrowserGateControl(Guard);

impl KernelBrowserGateControl {
    pub(super) fn new(guard: Guard) -> Self {
        Self(guard)
    }
}

impl BrowserGateControl for KernelBrowserGateControl {
    fn reraise(&self, task: i64) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            self.0
                .reraise(TaskId::new(task))
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn clear_gate(&self, task: i64) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            self.0
                .clear_gate(TaskId::new(task))
                .await
                .map_err(|err| err.to_string())
        })
    }
}

fn warn_on<E: std::fmt::Display>(what: &'static str, result: Result<impl Sized, E>) {
    if let Err(error) = result {
        tracing::warn!(%error, "{what}");
    }
}

/// The tasks, as the browser and Mac tools reach them: the server's own [`Guard`].
#[derive(Clone, Debug)]
pub(super) struct GuardDesk(pub(super) Guard);

impl TaskDesk for GuardDesk {
    fn exists(&self, task: i64) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            match self.0.task(TaskId::new(task)).await {
                Ok(found) => found.is_some(),
                Err(error) => {
                    tracing::warn!(%error, "a task wasn't read");
                    false
                }
            }
        })
    }

    fn note(&self, task: i64, _by: desk::NoteBy, line: String) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let room = self.0.room_of(TaskId::new(task)).await;
            let now = self.0.now();
            warn_on(
                "a browser line wasn't noted on its room",
                self.0
                    .events()
                    .add(NewEvent::new(room, "browser", line), now)
                    .await,
            );
        })
    }

    fn set_action(&self, task: i64, action: Option<String>) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(line) = action {
                let room = self.0.room_of(TaskId::new(task)).await;
                let now = self.0.now();
                warn_on(
                    "a browser action line wasn't noted",
                    self.0
                        .events()
                        .add(NewEvent::new(room, "browser", line), now)
                        .await,
                );
            }
        })
    }

    fn clear_action(&self, _task: i64, _prefix: String) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn ask(&self, task: i64, card: desk::Card) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let room = self.0.room_of(TaskId::new(task)).await;
            let now = self.0.now();
            warn_on(
                "the owner wasn't asked in the room",
                self.0
                    .events()
                    .add(NewEvent::new(room, "browser_ask", card.question), now)
                    .await,
            );
        })
    }

    fn chose_since(&self, _task: i64, _at: Timestamp) -> BoxFuture<'_, Option<String>> {
        Box::pin(async { None })
    }

    fn attach(&self, _task: i64, _path: String, _title: String) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn wake(&self, kind: &'static str, text: String, task: Option<i64>) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let room = match task {
                Some(id) => self.0.room_of(TaskId::new(id)).await,
                None => RoomId::MAIN,
            };
            let now = self.0.now();
            warn_on(
                "the assistant wasn't told",
                self.0
                    .events()
                    .add(NewEvent::new(room, kind, text), now)
                    .await,
            );
        })
    }

    fn wake_task(&self, task: i64, text: String) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            let room = self.0.room_of(TaskId::new(task)).await;
            let now = self.0.now();
            self.0
                .events()
                .add(NewEvent::new(room, "browser", text), now)
                .await
                .is_ok()
        })
    }
}

/// Final-step gate of the browser and Mac tools over [`Guard`].
#[derive(Clone, Debug)]
pub(super) struct GuardGate(pub(super) Guard);

impl StepGate for GuardGate {
    fn step(&self, step: desk::Step) -> BoxFuture<'_, desk::Gated> {
        use crate::services::guard::go_ahead::{GateCard, GateResult};
        Box::pin(async move {
            let card = GateCard {
                question: step.question,
                action: step.action,
                brief: step.brief,
            };
            let composed = step.composed.unwrap_or_default();
            match self
                .0
                .step_gate(
                    TaskId::new(step.task),
                    &step.what,
                    &step.page,
                    &card,
                    &composed,
                )
                .await
            {
                Ok(GateResult::By(by)) => desk::Gated::Through(by),
                Ok(GateResult::Text(text)) => desk::Gated::Wait(text),
                Err(error) => desk::Gated::Wait(format!(
                    "The owner's OK couldn't be checked ({error}): \"{}\" was not done. Try it \
                     again in a moment.",
                    step.what
                )),
            }
        })
    }

    fn plan(&self, task: i64, job: String, steps: Vec<String>) -> BoxFuture<'_, String> {
        Box::pin(async move {
            self.0
                .plan_job(TaskId::new(task), &job, &steps)
                .await
                .unwrap_or_else(|error| format!("Not planned: {error}"))
        })
    }

    fn job_grant(&self, task: i64) -> BoxFuture<'_, Option<String>> {
        Box::pin(async move {
            self.0
                .job_grant(TaskId::new(task))
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "a job's grant wasn't read");
                    None
                })
        })
    }
}

// ---------------------------------------------------------------------------
// Provisioning / Cloud VM / Live Screen host bridges
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(super) struct KernelTransferCodeMinter(pub(super) WorkspaceTransferService);

impl TransferCodeMinter for KernelTransferCodeMinter {
    fn create_transfer_code(
        &self,
        req: TransferCodeRequest,
    ) -> BoxFuture<'_, Result<TransferCodeResponse, String>> {
        Box::pin(async move {
            self.0
                .create_transfer_code(req)
                .await
                .map_err(|err| err.to_string())
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct KernelProvisioningLivePublisher(pub(super) LiveHub);

impl ProvisioningLivePublisher for KernelProvisioningLivePublisher {
    fn publish_progress(&self, event: ProvisionProgressEvent) {
        self.0.publish_provisioning_progress(event);
    }
}

#[derive(Clone, Debug)]
pub(super) struct KernelCloudVmStateNotifier(pub(super) StateVersioner);

impl ProvisioningStateNotifier for KernelCloudVmStateNotifier {
    fn notify_changed(&self) {
        self.0.bump_global();
    }
}

/// Hibernates cloud VMs on agent disable or thread fence bumps.
#[derive(Clone, Debug)]
pub(super) struct KernelCloudVmRevoker(pub(super) CloudVmService);

impl LeaseRevoker for KernelCloudVmRevoker {
    fn revoke_for_agent(&self, agent_id: &AgentId) -> BoxFuture<'_, ()> {
        let svc = self.0.clone();
        let agent = agent_id.clone();
        Box::pin(async move { svc.revoke_for_agent(&agent).await })
    }

    fn revoke_for_thread(&self, thread_id: RoomId) -> BoxFuture<'_, ()> {
        let svc = self.0.clone();
        Box::pin(async move { svc.revoke_for_thread(thread_id).await })
    }
}

#[derive(Clone, Debug)]
pub(super) struct KernelScreenVmBridge(pub(super) CloudVmService);

impl ScreenVmBridge for KernelScreenVmBridge {
    fn display_endpoint_for<'a>(
        &'a self,
        vm_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<DisplayEndpointConfig>, String>> {
        Box::pin(async move {
            self.0
                .display_endpoint_for(vm_id)
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn sync_viewer_delta<'a>(
        &'a self,
        vm_id: &'a str,
        before: usize,
        after: usize,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.0
                .sync_viewer_delta(vm_id, before, after)
                .await
                .map_err(|err| err.to_string())
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct KernelScreenStateNotifier(pub(super) StateVersioner);

impl ScreenStateNotifier for KernelScreenStateNotifier {
    fn notify_changed(&self) {
        self.0.bump_global();
    }
}

// ---------------------------------------------------------------------------
// Calls host bridges
// ---------------------------------------------------------------------------

/// Core room, event, and quiet-message host bridge paired with `PluginCallStorage`.
#[derive(Clone, Debug)]
pub(super) struct KernelCallsHostBridge {
    rooms: RoomStore,
    events: EventStore,
    messages: Option<MessageStore>,
}

impl KernelCallsHostBridge {
    pub(super) fn new(
        rooms: RoomStore,
        events: EventStore,
        messages: Option<MessageStore>,
    ) -> Self {
        Self {
            rooms,
            events,
            messages,
        }
    }
}

impl CallsHostBridge for KernelCallsHostBridge {
    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<Room>, CallStorageError>> {
        Box::pin(async move {
            self.rooms
                .get(id)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<Room>, CallStorageError>> {
        Box::pin(async move {
            self.rooms
                .list()
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn add_event(
        &self,
        new: NewEvent,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, CallStorageError>> {
        Box::pin(async move {
            self.events
                .add(new, at)
                .await
                .map(|ev| ev.is_some())
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn append_message(
        &self,
        new: NewMessage,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CallStorageError>> {
        Box::pin(async move {
            let Some(messages) = &self.messages else {
                return Err(CallStorageError("message store unavailable".to_owned()));
            };
            messages
                .append(new, at)
                .await
                .map(|_| ())
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }
}

/// Exposes [`MacService::record`] to `opensecond-plugin-calls`.
#[derive(Clone, Debug)]
pub(super) struct KernelCallRecorder(pub(super) MacService);

impl CallRecorderPort for KernelCallRecorder {
    fn record(
        &self,
        action: RecorderCommand,
        body: Value,
    ) -> BoxFuture<'_, Result<Map<String, Value>, MacError>> {
        Box::pin(async move { self.0.record(action, body).await })
    }
}

// ---------------------------------------------------------------------------
// Voice host bridges
// ---------------------------------------------------------------------------

/// Core assistant-name, voice-event, and reply-lookup host bridge paired with
/// `PluginVoiceStorage`.
#[derive(Clone, Debug)]
pub(super) struct KernelVoiceHostBridge {
    settings: SettingStore,
    events: EventStore,
    messages: MessageStore,
}

impl KernelVoiceHostBridge {
    pub(super) fn new(settings: SettingStore, events: EventStore, messages: MessageStore) -> Self {
        Self {
            settings,
            events,
            messages,
        }
    }
}

impl VoiceHostBridge for KernelVoiceHostBridge {
    fn assistant_name(&self) -> BoxFuture<'_, Result<Option<String>, VoiceStorageError>> {
        Box::pin(async move {
            crate::services::ember_name::custom_name(&self.settings)
                .await
                .map_err(|err| VoiceStorageError(err.to_string()))
        })
    }

    fn add_voice_event(
        &self,
        room: RoomId,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), VoiceStorageError>> {
        Box::pin(async move {
            self.events
                .add(NewEvent::new(room, "voice", text), at)
                .await
                .map(|_| ())
                .map_err(|err| VoiceStorageError(err.to_string()))
        })
    }

    fn assistant_reply_after(
        &self,
        room: RoomId,
        after: MessageId,
    ) -> BoxFuture<'_, Result<Option<String>, VoiceStorageError>> {
        Box::pin(async move {
            let messages = self
                .messages
                .page(
                    room,
                    HistoryQuery {
                        before: None,
                        after: Some(after),
                    },
                )
                .await
                .map_err(|err| VoiceStorageError(err.to_string()))?;
            Ok(messages
                .into_iter()
                .find(|message| message.author == Author::Assistant && !message.text.is_empty())
                .map(|message| message.text))
        })
    }
}

/// Forwards `POST /api/voice/ask` into [`TalkService`].
#[derive(Clone, Debug)]
pub(super) struct KernelVoiceTalkBridge {
    talk: TalkService,
}

impl KernelVoiceTalkBridge {
    pub(super) fn new(talk: TalkService) -> Self {
        Self { talk }
    }
}

impl VoiceTalkBridge for KernelVoiceTalkBridge {
    fn say_voice(
        &self,
        room: RoomId,
        text: String,
    ) -> BoxFuture<'_, Result<VoiceAskOutcome, VoiceTalkError>> {
        Box::pin(async move {
            let said = self
                .talk
                .talk(room, text, None)
                .await
                .map_err(|err| VoiceTalkError(err.to_string()))?;
            Ok(match said.message() {
                Some(message) => VoiceAskOutcome::Message {
                    id: message.id,
                    draining: self.talk.is_draining(),
                },
                None => VoiceAskOutcome::Queued,
            })
        })
    }
}

// ---------------------------------------------------------------------------
// Messaging host bridges
// ---------------------------------------------------------------------------

/// Core host bridge for `opensecond-plugin-messaging` combining plugin-scoped JSON settings
/// (`PluginMessagingSettings`) with Core shared awareness (`context`), activity log, events,
/// chat, agent rooms, push, and facts.
#[derive(Clone, Debug)]
pub(super) struct KernelMessagingCoreStorage {
    settings: PluginMessagingSettings,
    core_settings: SettingStore,
    log: LogStore,
    events: EventStore,
    chat: MessageStore,
    agents: AgentStore,
    push: PushService,
    facts: Option<FactService>,
}

impl KernelMessagingCoreStorage {
    #[expect(
        clippy::too_many_arguments,
        reason = "composition-root constructor bundling Core messaging host ports"
    )]
    pub(super) fn new(
        settings: PluginMessagingSettings,
        core_settings: SettingStore,
        log: LogStore,
        events: EventStore,
        chat: MessageStore,
        agents: AgentStore,
        push: PushService,
        facts: Option<FactService>,
    ) -> Self {
        Self {
            settings,
            core_settings,
            log,
            events,
            chat,
            agents,
            push,
            facts,
        }
    }

    fn is_core_shared_setting(key: &str) -> bool {
        key == crate::services::context::CONTEXT.name()
    }
}

impl MessagingCoreStorage for KernelMessagingCoreStorage {
    fn get_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, MessagingStorageError>> {
        if Self::is_core_shared_setting(key) {
            let db_key: SettingKey<Value> = SettingKey::named(key.to_owned());
            return Box::pin(async move {
                self.core_settings
                    .get(&db_key)
                    .await
                    .map(|opt| opt.filter(|v| !v.is_null()))
                    .map_err(|err| MessagingStorageError(err.to_string()))
            });
        }
        self.settings.get_json(key)
    }

    fn set_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        if Self::is_core_shared_setting(key) {
            let db_key: SettingKey<Value> = SettingKey::named(key.to_owned());
            return Box::pin(async move {
                self.core_settings
                    .set(&db_key, &value)
                    .await
                    .map_err(|err| MessagingStorageError(err.to_string()))
            });
        }
        self.settings.set_json(key, value)
    }

    fn remove_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        if Self::is_core_shared_setting(key) {
            let db_key: SettingKey<Value> = SettingKey::named(key.to_owned());
            return Box::pin(async move {
                self.core_settings
                    .remove(&db_key)
                    .await
                    .map_err(|err| MessagingStorageError(err.to_string()))
            });
        }
        self.settings.remove_json(key)
    }

    fn update_json<'a>(
        &'a self,
        key: &'a str,
        change: Box<dyn FnOnce(Option<Value>) -> Result<Value, MessagingStorageError> + Send + 'a>,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        if Self::is_core_shared_setting(key) {
            let db_key: SettingKey<Option<Value>> = SettingKey::named(key.to_owned());
            return Box::pin(async move {
                self.core_settings
                    .update(&db_key, None, |slot| {
                        let current = slot.take();
                        match change(current.clone()) {
                            Ok(next) => {
                                *slot = Some(next);
                                Ok(())
                            }
                            Err(err) => {
                                *slot = current;
                                Err(err)
                            }
                        }
                    })
                    .await
                    .map_err(|err| MessagingStorageError(err.to_string()))?
            });
        }
        self.settings.update_json(key, change)
    }

    fn add_log(
        &self,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), MessagingStorageError>> {
        Box::pin(async move {
            self.log
                .add(text, at)
                .await
                .map(|_| ())
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn is_agents_room(&self, room: RoomId) -> BoxFuture<'_, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            let agent = self
                .agents
                .by_dm_room(room)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))?;
            Ok(agent.is_some_and(|a| !a.id.is_main()))
        })
    }

    fn add_event(
        &self,
        new: NewEvent,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.events
                .add(new, at)
                .await
                .map(|inserted| inserted.is_some())
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn handle_kind<'a>(
        &'a self,
        kind: &'a str,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        Box::pin(async move {
            self.events
                .handle_kind(kind)
                .await
                .map(|_| ())
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn append_message(
        &self,
        new: NewMessage,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), MessagingStorageError>> {
        Box::pin(async move {
            self.chat
                .append(new, at)
                .await
                .map(|_| ())
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn push_alert(&self, alert: Alert) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.push.push(&alert).await;
        })
    }

    fn person_for<'a>(
        &'a self,
        chat_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Fact>, MessagingStorageError>> {
        Box::pin(async move {
            let Some(facts) = &self.facts else {
                return Ok(None);
            };
            facts
                .person_for(chat_id)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct KernelMessagingRoomStore(pub(super) RoomStore);

impl MessagingRoomStore for KernelMessagingRoomStore {
    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<Room>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .list()
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<Room>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .get(id)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn create_room<'a>(
        &'a self,
        name: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Room, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .create(name, now)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct KernelIntakeRoutingStorage {
    db: Database,
    whatsapp: PluginWhatsAppStorage,
}

impl KernelIntakeRoutingStorage {
    pub(super) fn new(db: Database, whatsapp: PluginWhatsAppStorage) -> Self {
        Self { db, whatsapp }
    }
}

impl IntakeRoutingStorage for KernelIntakeRoutingStorage {
    fn load_snapshot(&self) -> BoxFuture<'_, Result<IntakeSnapshotData, MessagingStorageError>> {
        let privacy_key: SettingKey<Value> =
            SettingKey::new(opensecond_plugin_sdk::intake_privacy::INTAKE_PRIVACY_SETTING_KEY);
        Box::pin(async move {
            let err_map = |err: opensecond_db::DbError| MessagingStorageError(err.to_string());
            let privacy_json = self
                .db
                .settings()
                .get(&privacy_key)
                .await
                .map_err(err_map)?
                .filter(|v| !v.is_null());
            let rooms = self.db.rooms().owners().await.map_err(err_map)?;
            let scopes = self.db.scopes().all_meta().await.map_err(err_map)?;
            let spaces = self.db.spaces().list().await.map_err(err_map)?;
            let projects = Vec::new();
            let space_bindings = self.db.connections().bindings().await.map_err(err_map)?;
            let connector_routing = self
                .db
                .connections()
                .list_connector_routing()
                .await
                .map_err(err_map)?
                .into_iter()
                .map(|r| ConnectorRoutingRule {
                    connector: r.connector,
                    priority_order: r.priority_order,
                    reply_uses_original: r.reply_uses_original,
                    project_defaults: r.project_defaults,
                    when_unsure: r.when_unsure,
                    updated_at: r.updated_at,
                })
                .collect();
            let wa_chats = match self.whatsapp.chats().await {
                Ok(chats) => chats,
                Err(err) if err.0.contains("no such table") => Vec::new(),
                Err(err) => return Err(err),
            };
            let agents = self.db.agents().list().await.map_err(err_map)?;
            let mut agent_rooms = BTreeSet::new();
            let mut space_cues: BTreeMap<SpaceId, Vec<String>> = BTreeMap::new();
            for agent in agents.into_iter().filter(|agent| !agent.id.is_main()) {
                if let Some(dm) = agent.dm_room_id {
                    agent_rooms.insert(dm);
                }
                if agent.enabled && agent.home_space != SpaceId::PERSONAL {
                    space_cues
                        .entry(agent.home_space)
                        .or_default()
                        .push(agent.name);
                }
            }

            Ok(IntakeSnapshotData {
                privacy_json,
                rooms,
                scopes,
                spaces,
                projects,
                space_bindings,
                connector_routing,
                wa_chats,
                agent_rooms,
                space_cues,
            })
        })
    }
}

/// Constructs an `IntakeRouter` backed by `db` and `PluginWhatsAppStorage`.
#[must_use]
pub fn intake_router(db: &Database) -> opensecond_plugin_messaging::router::IntakeRouter {
    let whatsapp = PluginWhatsAppStorage::new(plugin_store_handle(db, MESSAGING_PLUGIN_ID));
    opensecond_plugin_messaging::router::IntakeRouter::new(Arc::new(
        KernelIntakeRoutingStorage::new(db.clone(), whatsapp),
    ))
}

#[derive(Clone, Debug)]
pub(super) struct KernelSignalDispatcher(pub(super) HookBus);

impl SignalDispatcher for KernelSignalDispatcher {
    fn on_signal_event(&self, event: SignalEvent) {
        self.0.on_signal_event(event);
    }
}

/// Host bridge connecting `gmail_connect`, `GET /gmail/callback`, and the 5 `imap_*` MCP tools
/// to `ConnectionService` and the kernel OAuth callback page renderer.
#[derive(Clone, Debug)]
pub(super) struct KernelMessagingConnectionHost {
    connections: ConnectionService,
}

impl KernelMessagingConnectionHost {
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

impl MessagingConnectionHost for KernelMessagingConnectionHost {
    fn start_gmail_oauth<'a>(
        &'a self,
        account: &'a str,
        email: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let start = ConnectionStart {
                connector: "gmail".to_owned(),
                name: Some(account.to_owned()),
                label: email.filter(|e| !e.trim().is_empty()).map(str::to_owned),
                ..ConnectionStart::default()
            };
            self.connections
                .start_app(&start)
                .await
                .map(|flow| flow.authorize_url)
                .map_err(|err| err.to_string())
        })
    }

    fn oauth_callback_page<'a>(&'a self, query: &'a OAuthCallbackQuery) -> BoxFuture<'a, Response> {
        Box::pin(async move {
            crate::routes::connections::callback_page(&self.connections, query).await
        })
    }

    fn resolve_imap<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        explicit: Option<&'a str>,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move {
            let space = self.caller_space(ctx.room, ctx.worker).await;
            self.connections
                .external_connectors()?
                .resolve_imap(explicit, space)
                .await
        })
    }

    fn imap_list_folders<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_list_folders(id).await
        })
    }

    fn imap_read<'a>(
        &'a self,
        id: &'a str,
        folder: Option<&'a str>,
        limit: Option<u32>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_read(id, folder, limit).await
        })
    }

    fn imap_search<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_search(id, payload).await
        })
    }

    fn imap_draft<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_draft(id, payload).await
        })
    }

    fn imap_send<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_send(id, payload).await
        })
    }
}

/// WhatsApp Web bridge over [`BrowserService`].
#[derive(Clone, Debug)]
pub(super) struct BrowserWhatsAppWeb {
    browser: BrowserService,
}

impl BrowserWhatsAppWeb {
    pub(super) const fn new(browser: BrowserService) -> Self {
        Self { browser }
    }
}

fn from_browser_wa(error: WaError) -> WebSendError {
    match error {
        WaError::NotAvailable => WebSendError::NotAvailable,
        WaError::NotLinked(words) => WebSendError::NotLinked(words),
        WaError::NotLoaded => WebSendError::NotLoaded,
        WaError::NotOne(words) => WebSendError::NotOne(words),
        WaError::NotOpened(words) => WebSendError::NotOpened(words),
        WaError::Changed => WebSendError::Changed,
        WaError::Failed(words) => WebSendError::Failed(words),
        other => WebSendError::Failed(other.to_string()),
    }
}

impl WhatsAppWeb for BrowserWhatsAppWeb {
    fn type_draft<'a>(
        &'a self,
        contact: &'a Contact,
        text: &'a str,
    ) -> BoxFuture<'a, Result<String, WebSendError>> {
        Box::pin(async move {
            let chat = BrowserWaChat {
                name: contact.name.clone(),
                phone: contact.phone.clone(),
                me: contact.me,
            };
            self.browser
                .whatsapp_draft(&chat, text, None)
                .await
                .map_err(from_browser_wa)
        })
    }

    fn send<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Tick, WebSendError>> {
        Box::pin(async move {
            self.browser
                .whatsapp_send(text)
                .await
                .map(|tick| match tick {
                    WaTick::Delivered => Tick::Delivered,
                    WaTick::Sent => Tick::Sent,
                    WaTick::Unconfirmed => Tick::Unconfirmed,
                })
                .map_err(from_browser_wa)
        })
    }

    fn available(&self) -> bool {
        self.browser.configured()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_calls_folder_is_backed_up() {
        assert!(crate::services::backup::DATA_ENTRIES.contains(&opensecond_plugin_calls::FOLDER));
    }
}
