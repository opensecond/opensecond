//! Constructing [`super::AppState`] from [`super::Dependencies`] in focused phases.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use opensecond_core::Clock;
use opensecond_db::Database;
use opensecond_identity::Scheme;
use opensecond_plugin_calls::{
    CALLS_PLUGIN_ID, CallParts, CallService, LiveCallParts, LiveCallService, PluginCallStorage,
};
use opensecond_plugin_hands::mac::MacService;
use opensecond_plugin_hands::{BrowserService, HandsService};
use opensecond_plugin_memory::{FactService, LearningService};
use opensecond_plugin_theme::{PluginThemeStorage, THEME_PLUGIN_ID, ThemeService};
use opensecond_plugin_voice::{PluginVoiceStorage, VOICE_PLUGIN_ID, VoiceParts, VoiceService};
use tokio_util::sync::CancellationToken;

use super::AppState;
use super::deps::{Dependencies, PersonalDependencies};
use super::kernels::{Inner, KernelMemoryExportNotes, KernelMemoryToolHost};
use super::plugin_bridges::{KernelThemeLogSink, build_fact_service, build_learning_service};
use super::plugin_bridges_w23::{
    KernelCallRecorder, KernelCallsHostBridge, KernelVoiceHostBridge, plugin_store_handle,
};
use super::plugins::{BindContext, bind_plugins, build_browser_and_hands};
use super::router::direct_scheme;
use super::wiring::{
    AssembleInputs, assemble_inner, build_messaging_and_compute, build_runners_and_wires,
    build_state_and_backups,
};
use crate::config::AuthMode;
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::plugins::{
    KernelOnboardingHost, KernelRoomWriter, KernelWorkspaceReadinessReader, PluginRegistry,
    TalkCoreRunService,
};
use crate::services::activity::ActivityLog;
use crate::services::agent_permissions::AgentPermissionsService;
use crate::services::agent_provider::ProviderStore;
use crate::services::agents::scope::AgentRoots;
use crate::services::agents::{AgentConversations, AgentService, ConversationParts};
use crate::services::approvals::{ApprovalParts, ApprovalService};
use crate::services::auth::AuthService;
use crate::services::context::ContextService;
use crate::services::display::DisplayService;
use crate::services::ember_name::EmberNameService;
use crate::services::execution_gate::ExecutionGateService;
use crate::services::guard::{Guard, GuardConfig, GuardParts};
use crate::services::history::HistoryService;
use crate::services::live::LiveHub;
use crate::services::nodes::NodeService;
use crate::services::pairing::PairingService;
use crate::services::presence::Presence;
use crate::services::push::PushService;
use crate::services::push::live_activity::LiveActivityService;
use crate::services::rooms::RoomsService;
use crate::services::schedule_sources::{AssistantSchedule, RoutinePeriodicTick};
use crate::services::scheduled::ScheduledService;
use crate::services::scheduled_messages::{CompositePeriodicTick, ScheduledMessagesService};
use crate::services::secret_links::{SecretLinkParts, SecretLinkService};
use crate::services::settings_build::BuildService;
use crate::services::talk::{Assistant, TalkParts, TalkService};
use crate::services::threads::ThreadService;
use crate::services::uploads::UploadService;
use crate::services::wake::{WakeParts, WakeService};

pub(super) struct CorePrimitives {
    pub(super) state_public_url: String,
    pub(super) has_relay: bool,
    pub(super) workspace_secrets_dir: PathBuf,
    pub(super) workspace_public_url: String,
    pub(super) runner_own: String,
    pub(super) secrets_dir_for_messaging: PathBuf,
    pub(super) public_url_for_messaging: String,
    pub(super) connections_secrets_dir: PathBuf,
    pub(super) connections_public_url: String,
    pub(super) direct_scheme: Scheme,
    pub(super) configured_public_url: Option<String>,
    pub(super) builtin_ai: crate::services::builtin_ai::BuiltinAi,
    pub(super) execution_tokens: ExecutionTokenRegistry,
    pub(super) execution_gate: ExecutionGateService,
    pub(super) provider_store: ProviderStore,
    pub(super) activity: ActivityLog,
    pub(super) guard: Guard,
    pub(super) auth: AuthService,
    pub(super) pairing: PairingService,
    pub(super) sealed: crate::sealed::SealedState,
    pub(super) private: crate::services::private::PrivatePaths,
    pub(super) agent_roots: AgentRoots,
}

pub(super) struct Foundation {
    pub(super) core: CorePrimitives,
    pub(super) approvals: ApprovalService,
    pub(super) agents: AgentService,
    pub(super) uploads: UploadService,
    pub(super) history: HistoryService,
    pub(super) live: LiveHub,
    pub(super) plugins: PluginRegistry,
    pub(super) calls: CallService,
    pub(super) live_calls: LiveCallService,
    pub(super) voice: VoiceService,
    pub(super) family_membership:
        Arc<dyn opensecond_server_foundation::family_lookup::FamilyMembership>,
    pub(super) health_reader: Arc<dyn opensecond_plugin_sdk::HealthReader>,
    pub(super) kernel_events: opensecond_plugin_sdk::KernelEventPublisher,
    pub(super) budget_ledger: crate::services::budget_ledger::BudgetLedgerService,
    pub(super) delegation: crate::services::delegation::DelegationService,
    pub(super) readiness_reader: Arc<KernelWorkspaceReadinessReader>,
    pub(super) onboarding_host: Arc<KernelOnboardingHost>,
    pub(super) ops_host: Arc<crate::plugins::KernelOpsHost>,
    pub(super) work_evidence_sink: Arc<crate::plugins::KernelWorkEvidenceSink>,
    pub(super) core_runs: Arc<TalkCoreRunService>,
    pub(super) room_writer: Arc<KernelRoomWriter>,
    pub(super) agents_host: Arc<super::plugin_bridges_agents::KernelAgentsHost>,
}

pub(super) struct UiServices {
    pub(super) room_context: crate::services::room_context::RoomContextService,
    pub(super) display: DisplayService,
    pub(super) theme: Option<ThemeService>,
    pub(super) ember_name: EmberNameService,
    pub(super) agent_permissions: AgentPermissionsService,
    pub(super) ember_models: crate::services::ember_model::EmberModels,
    pub(super) secret_links: SecretLinkService,
    pub(super) presence: Presence,
    pub(super) push: PushService,
    pub(super) room_notifications: crate::services::room_notifications::RoomNotificationService,
    pub(super) builds: BuildService,
    pub(super) browser: BrowserService,
    pub(super) hands: HandsService,
    pub(super) threads: ThreadService,
    pub(super) stopping: CancellationToken,
    pub(super) quiet: crate::services::quiet::QuietService,
    pub(super) routines_plugin: Option<opensecond_plugin_routines::RoutinesPlugin>,
    pub(super) notes_plugin: Option<opensecond_plugin_notes::NotesPlugin>,
    pub(super) memory_plugin: Option<opensecond_plugin_memory::MemoryPlugin>,
    pub(super) learning: LearningService,
    pub(super) assistant_weak: Weak<dyn Assistant>,
    pub(super) node_service: NodeService,
    pub(super) live_activities: LiveActivityService,
}

pub(super) struct TalkAndMemory {
    pub(super) talk: TalkService,
    pub(super) rooms: RoomsService,
    pub(super) wake: WakeService,
    pub(super) agent_conversations: AgentConversations,
    pub(super) scheduled: ScheduledService,
    pub(super) scheduled_messages: ScheduledMessagesService,
    pub(super) facts: FactService,
    pub(super) briefings: Option<opensecond_plugin_briefings::BriefingsPlugin>,
    pub(super) recall: opensecond_plugin_memory::RecallService,
    pub(super) memory_tool_host: Arc<KernelMemoryToolHost>,
    pub(super) context: ContextService,
}

struct ExecAndUrls {
    state_public_url: String,
    has_relay: bool,
    workspace_secrets_dir: PathBuf,
    workspace_public_url: String,
    runner_own: String,
    secrets_dir_for_messaging: PathBuf,
    public_url_for_messaging: String,
    connections_secrets_dir: PathBuf,
    connections_public_url: String,
    direct_scheme: Scheme,
    configured_public_url: Option<String>,
    builtin_ai: crate::services::builtin_ai::BuiltinAi,
    execution_tokens: ExecutionTokenRegistry,
    execution_gate: ExecutionGateService,
    provider_store: ProviderStore,
}

struct DisplayAndPush {
    room_context: crate::services::room_context::RoomContextService,
    display: DisplayService,
    theme: Option<ThemeService>,
    ember_name: EmberNameService,
    agent_permissions: AgentPermissionsService,
    ember_models: crate::services::ember_model::EmberModels,
    secret_links: SecretLinkService,
    presence: Presence,
    push: PushService,
    room_notifications: crate::services::room_notifications::RoomNotificationService,
    builds: BuildService,
}

struct TalkAndWake {
    talk: TalkService,
    rooms: RoomsService,
    wake: WakeService,
    agent_conversations: AgentConversations,
    scheduled: ScheduledService,
    scheduled_messages: ScheduledMessagesService,
}

impl AppState {
    /// Every service over `db`, wired once from `dependencies`.
    #[must_use]
    pub fn new(db: &Database, mut dependencies: Dependencies, auth_mode: AuthMode) -> Self {
        let mut foundation = build_foundation(db, &mut dependencies);
        let ui = build_ui_services(db, &foundation, &mut dependencies);
        let mut talk_mem = build_talk_and_memory(db, &foundation, &ui, &mut dependencies);
        let runners =
            build_runners_and_wires(db, &mut foundation, &ui, &mut talk_mem, &mut dependencies);
        let state_backups = build_state_and_backups(
            db,
            auth_mode,
            &foundation,
            &ui,
            &talk_mem,
            &runners,
            &mut dependencies,
        );
        let msg_compute = build_messaging_and_compute(
            db,
            auth_mode,
            &foundation,
            &ui,
            &talk_mem,
            &runners,
            &mut dependencies,
        );
        state_backups.state.use_compute(msg_compute.compute.clone());
        bind_plugins(&BindContext {
            db,
            foundation: &foundation,
            ui: &ui,
            talk_mem: &talk_mem,
            runners: &runners,
            state_backups: &state_backups,
            msg_compute: &msg_compute,
            deps: &dependencies,
        });
        let readiness_reader = Arc::clone(&foundation.readiness_reader);
        let onboarding_host = Arc::clone(&foundation.onboarding_host);
        let ops_host = Arc::clone(&foundation.ops_host);
        let work_evidence_sink = Arc::clone(&foundation.work_evidence_sink);
        let core_runs = Arc::clone(&foundation.core_runs);
        let room_writer = Arc::clone(&foundation.room_writer);
        let agents_host = Arc::clone(&foundation.agents_host);
        let connections_host = Arc::clone(&msg_compute.connections_host);
        let workspace_transfer_hooks = Arc::clone(&state_backups.workspace_transfer_hooks);
        let memory_tool_host = Arc::clone(&talk_mem.memory_tool_host);
        let scheduled_messages = talk_mem.scheduled_messages.clone();
        let inner: Arc<Inner> = assemble_inner(
            db,
            auth_mode,
            AssembleInputs {
                foundation,
                ui,
                talk_mem,
                runners,
                state_backups,
                msg_compute,
                deps: dependencies,
            },
        );
        super::register_scheduled_messages(&inner, &scheduled_messages);
        readiness_reader.bind(Arc::downgrade(&inner));
        onboarding_host.bind(Arc::downgrade(&inner));
        ops_host.bind(Arc::downgrade(&inner));
        work_evidence_sink.bind(Arc::downgrade(&inner));
        core_runs.bind(Arc::downgrade(&inner));
        room_writer.bind(Arc::downgrade(&inner));
        agents_host.bind(Arc::downgrade(&inner));
        connections_host.bind(Arc::downgrade(&inner));
        workspace_transfer_hooks.bind(Arc::downgrade(&inner));
        memory_tool_host.bind(Arc::downgrade(&inner));
        inner.chat.sync.bind(Arc::downgrade(&inner));
        inner.chat.state.bind(Arc::downgrade(&inner));
        Self {
            inner,
            scheduled_messages,
        }
    }
}

fn build_exec_and_urls(db: &Database, deps: &mut Dependencies) -> ExecAndUrls {
    let clock = Arc::clone(&deps.clock);
    let random = Arc::clone(&deps.random);
    let secrets_dir = deps.secrets_dir.clone();
    let public_url = deps.public_url.clone();
    let state_public_url = public_url.clone();
    let has_relay = deps.relay_domain.is_some();
    let workspace_secrets_dir = secrets_dir.clone();
    let workspace_public_url = public_url.clone();
    let builtin_ai = deps.builtin_ai.take().unwrap_or_else(|| {
        crate::services::builtin_ai::BuiltinAi::new(
            &crate::config::FocusExtractorConfig::default(),
            &secrets_dir,
            &reqwest::Client::new(),
            deps.ember_lite.clone(),
        )
    });
    builtin_ai.attach(db.settings());
    let runner_own = public_url.clone();
    let execution_tokens =
        ExecutionTokenRegistry::new(random, clock, db.token_leases(), db.rooms());
    let execution_gate =
        ExecutionGateService::new(db.agents(), db.rooms(), execution_tokens.clone())
            .with_budget_ledger(db.budget_ledger())
            .with_agent_base_tools(crate::plugins::ToolRegistry::core_agent_base_names);
    let (secrets_dir_for_messaging, public_url_for_messaging) =
        (secrets_dir.clone(), public_url.clone());
    let (connections_secrets_dir, connections_public_url) =
        (secrets_dir.clone(), public_url.clone());
    let direct_scheme = direct_scheme(&public_url);
    let configured_public_url = deps.approvals.public_url.clone();
    let mut provider_store = ProviderStore::new(
        opensecond_plugin_sdk::secrets::Secrets::new(secrets_dir),
        db.settings(),
    );
    if let Some(access) = deps.agent_bridge.take() {
        provider_store = provider_store.with_bridge(access);
    }
    ExecAndUrls {
        state_public_url,
        has_relay,
        workspace_secrets_dir,
        workspace_public_url,
        runner_own,
        secrets_dir_for_messaging,
        public_url_for_messaging,
        connections_secrets_dir,
        connections_public_url,
        direct_scheme,
        configured_public_url,
        builtin_ai,
        execution_tokens,
        execution_gate,
        provider_store,
    }
}

fn build_core_primitives(db: &Database, deps: &mut Dependencies) -> CorePrimitives {
    let exec = build_exec_and_urls(db, deps);
    let clock = Arc::clone(&deps.clock);
    let random = Arc::clone(&deps.random);
    let secrets_dir = deps.secrets_dir.clone();
    let mut private_files = std::mem::take(&mut deps.private_files);
    private_files.extend(crate::services::transfer::beside_database(db.path()));
    let activity = ActivityLog::new(db.clone(), Arc::clone(&clock));
    let guard = Guard::new(GuardParts {
        db: db.clone(),
        clock: Arc::clone(&clock),
        zone: deps.zone.clone(),
        config: GuardConfig {
            home: deps.guard.config.home.clone().or_else(|| deps.home.clone()),
            ..deps.guard.config.clone()
        },
        judge: Arc::clone(&deps.guard.judge),
        remotes: Arc::clone(&deps.guard.remotes),
    });
    let auth = AuthService::new(db.sessions(), Arc::clone(&clock), Arc::clone(&random));
    let pairing = PairingService::new(db.pairing(), clock, random);
    let sealed = crate::sealed::SealedState::new(db.device_keys());
    auth.on_sign_out(Arc::new(sealed.clone()));
    let private = crate::services::private::PrivatePaths::new(
        std::iter::once(secrets_dir)
            .chain(
                deps.home
                    .iter()
                    .flat_map(|home| crate::services::private::in_home(home)),
            )
            .chain(private_files),
    );
    let data_dir = db
        .path()
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let work_dir = data_dir.join(crate::services::agents::scope::WORK_FOLDER);
    let agent_roots = AgentRoots::new(data_dir, work_dir, db.rooms());
    CorePrimitives {
        state_public_url: exec.state_public_url,
        has_relay: exec.has_relay,
        workspace_secrets_dir: exec.workspace_secrets_dir,
        workspace_public_url: exec.workspace_public_url,
        runner_own: exec.runner_own,
        secrets_dir_for_messaging: exec.secrets_dir_for_messaging,
        public_url_for_messaging: exec.public_url_for_messaging,
        connections_secrets_dir: exec.connections_secrets_dir,
        connections_public_url: exec.connections_public_url,
        direct_scheme: exec.direct_scheme,
        configured_public_url: exec.configured_public_url,
        builtin_ai: exec.builtin_ai,
        execution_tokens: exec.execution_tokens,
        execution_gate: exec.execution_gate,
        provider_store: exec.provider_store,
        activity,
        guard,
        auth,
        pairing,
        sealed,
        private,
        agent_roots,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "wires foundation services, plugin hosts, and shared channels in one constructor"
)]
fn build_foundation(db: &Database, deps: &mut Dependencies) -> Foundation {
    let core = build_core_primitives(db, deps);
    let clock = Arc::clone(&deps.clock);
    let random = Arc::clone(&deps.random);
    let approvals = ApprovalService::new(ApprovalParts {
        approvals: db.approvals(),
        agents: db.agents(),
        rooms: db.rooms(),
        clock: Arc::clone(&clock),
        random: Arc::clone(&random),
        zone: deps.zone.clone(),
        secrets_dir: deps.secrets_dir.clone(),
        private: core.private.clone(),
        deps: std::mem::take(&mut deps.approvals),
        roots: core.agent_roots.clone(),
    });
    let agents = AgentService::new(
        db.agents(),
        db.approvals(),
        db.scopes(),
        db.spaces(),
        db.compute(),
        Arc::clone(&clock),
    );
    agents.use_execution_gate(core.execution_gate.clone());
    let uploads = UploadService::new(
        db.files(),
        UploadService::folder_beside(db.path()),
        core.private.clone(),
        Arc::clone(&clock),
        Arc::clone(&random),
    );
    let live = LiveHub::default();
    let plugins = PluginRegistry::new(
        db.clone(),
        live.clone(),
        Arc::clone(&clock),
        std::mem::take(&mut deps.plugins),
    )
    .with_default_policy(deps.plugin_default_policy);
    {
        let tools = plugins.tools().clone();
        core.execution_gate
            .set_dynamic_agent_tools(Arc::new(move || tools.agent_scope_tool_names()));
    }
    let history = HistoryService::new(db.snapshots(), Arc::clone(&clock))
        .with_refs(db.message_refs())
        .with_traces(db.message_traces())
        .with_suggested_replies(db.suggested_replies())
        .with_blocks(db.message_blocks())
        .with_decorators(plugins.state_registry().clone());
    let PersonalDependencies {
        call_transcriber,
        live_transcriber,
        copilot,
        speech,
        realtime,
        zone: voice_zone,
        calls: calls_config,
        voice: voice_config,
        ..
    } = deps.personal.clone();
    let calls_store = plugin_store_handle(db, CALLS_PLUGIN_ID);
    let calls = CallService::new(CallParts {
        storage: Arc::new(PluginCallStorage::new(
            calls_store.clone(),
            Arc::new(KernelCallsHostBridge::new(db.rooms(), db.events(), None)),
        )),
        recorder: Arc::new(KernelCallRecorder(MacService::new(Arc::clone(&deps.mac)))),
        transcriber: call_transcriber,
        clock: Arc::clone(&clock),
        random: Arc::clone(&random),
        data_dir: db.path().parent().map_or_default(Path::to_path_buf),
        uploads_dir: UploadService::folder_beside(db.path()),
        config: calls_config,
    });
    let live_calls = LiveCallService::new(LiveCallParts {
        storage: Arc::new(PluginCallStorage::new(
            calls_store,
            Arc::new(KernelCallsHostBridge::new(
                db.rooms(),
                db.events(),
                Some(db.messages()),
            )),
        )),
        transcriber: live_transcriber,
        copilot,
        clock: Arc::clone(&clock),
        dir: calls.dir().to_path_buf(),
    });
    let voice_store = plugin_store_handle(db, VOICE_PLUGIN_ID);
    let voice = VoiceService::new(VoiceParts {
        speech,
        realtime,
        storage: Arc::new(PluginVoiceStorage::new(
            voice_store,
            Arc::new(KernelVoiceHostBridge::new(
                db.settings(),
                db.events(),
                db.messages(),
            )),
        )),
        clock: Arc::clone(&clock),
        zone: voice_zone,
        config: voice_config,
    });
    let family_plugin = plugins
        .plugin_as::<opensecond_plugin_family::FamilyPlugin>(
            opensecond_plugin_family::FAMILY_PLUGIN_ID,
        )
        .cloned();
    let family_membership: Arc<dyn opensecond_server_foundation::family_lookup::FamilyMembership> =
        Arc::new(crate::plugins::PluginFamilyMembership::new(family_plugin));
    let health_reader: Arc<dyn opensecond_plugin_sdk::HealthReader> = plugins
        .plugin_as::<opensecond_plugin_health::HealthPlugin>(
            opensecond_plugin_health::HEALTH_PLUGIN_ID,
        )
        .map_or_else(
            || Arc::new(crate::plugins::readers::EmptyHealthReader) as _,
            opensecond_plugin_health::HealthPlugin::health_reader,
        );
    let kernel_events = plugins
        .events()
        .publisher_for(opensecond_plugin_sdk::KERNEL_PLUGIN_ID);
    let budget_ledger = crate::services::budget_ledger::BudgetLedgerService::new(
        db.budget_ledger(),
        kernel_events.clone(),
        Arc::clone(&clock),
        Arc::clone(&random),
    );
    let delegation = crate::services::delegation::DelegationService::new(
        db.delegation(),
        db.agents(),
        db.rooms(),
        db.scopes(),
        db.spaces(),
        core.execution_gate.clone(),
        kernel_events.clone(),
        clock,
        random,
    );
    let readiness_reader = Arc::new(KernelWorkspaceReadinessReader::new(db.clone()));
    let onboarding_host = Arc::new(KernelOnboardingHost::new(db.clone()));
    let ops_host = Arc::new(
        crate::plugins::KernelOpsHost::new(db.clone())
            .with_family(Arc::clone(&family_membership))
            .with_owner_name(deps.messaging.owner_name.clone()),
    );
    let work_evidence_sink = Arc::new(crate::plugins::KernelWorkEvidenceSink::new(
        db.clone(),
        Arc::clone(&deps.clock),
    ));
    let core_runs = Arc::new(TalkCoreRunService::new());
    let room_writer = Arc::new(KernelRoomWriter::new());
    let agents_host = Arc::new(super::plugin_bridges_agents::KernelAgentsHost::new());
    plugins.use_workspace_readiness_reader(Arc::clone(&readiness_reader) as _);
    plugins.use_onboarding_host(Arc::clone(&onboarding_host) as _);
    plugins.use_ops_host(Arc::clone(&ops_host) as _);
    plugins.use_work_evidence_sink(Arc::clone(&work_evidence_sink));
    plugins.use_core_runs(Arc::clone(&core_runs) as _);
    plugins.use_room_writer(Arc::clone(&room_writer) as _);
    Foundation {
        core,
        approvals,
        agents,
        uploads,
        history,
        live,
        plugins,
        calls,
        live_calls,
        voice,
        family_membership,
        health_reader,
        kernel_events,
        budget_ledger,
        delegation,
        readiness_reader,
        onboarding_host,
        ops_host,
        work_evidence_sink,
        core_runs,
        room_writer,
        agents_host,
    }
}

fn build_display_and_push(
    db: &Database,
    f: &Foundation,
    deps: &mut Dependencies,
) -> DisplayAndPush {
    let clock: &Arc<dyn Clock> = &deps.clock;
    let room_context = crate::services::room_context::RoomContextService::new(
        db.room_context(),
        db.settings(),
        f.live.clone(),
        Arc::clone(clock),
    )
    .with_turn_log(db.turn_usage());
    let display = DisplayService::new(db.settings(), db.log(), Arc::clone(clock))
        .with_task_plans(deps.task_plans);
    let theme = f.plugins.has_plugin(THEME_PLUGIN_ID).then(|| {
        let store = plugin_store_handle(db, THEME_PLUGIN_ID);
        ThemeService::new(
            Arc::new(PluginThemeStorage::new(
                store,
                Arc::new(KernelThemeLogSink(db.log())),
            )),
            Arc::clone(clock),
        )
    });
    let ember_name = EmberNameService::new(db.settings(), db.log(), Arc::clone(clock));
    let agent_permissions = AgentPermissionsService::new(
        db.settings(),
        db.log(),
        Arc::clone(clock),
        deps.agent_permission_override.as_deref(),
    );
    let ember_models = deps.ember_models.take().unwrap_or_else(|| {
        crate::services::ember_model::EmberModels::new(
            db.settings(),
            db.rooms(),
            db.messages(),
            Arc::clone(clock),
            crate::services::ember_model::Catalog::default(),
            None,
        )
    });
    let secret_links = SecretLinkService::new(SecretLinkParts {
        links: db.secret_links(),
        messages: db.messages(),
        clock: Arc::clone(clock),
        random: Arc::clone(&deps.random),
        secrets_dir: deps.secrets_dir.clone(),
        public_url: deps.public_url.clone(),
    });
    let presence = Presence::new(Arc::clone(clock));
    let push = PushService::new(
        db.push(),
        db.rooms(),
        Arc::clone(clock),
        presence.clone(),
        std::mem::take(&mut deps.push),
    )
    .with_family(Arc::clone(&f.family_membership))
    .with_names(db.settings())
    .with_room_notifications(db.room_notifications());
    let room_notifications = crate::services::room_notifications::RoomNotificationService::new(
        db.room_notifications(),
        db.rooms(),
        Arc::clone(clock),
    );
    let builds = BuildService::new(db.builds());
    DisplayAndPush {
        room_context,
        display,
        theme,
        ember_name,
        agent_permissions,
        ember_models,
        secret_links,
        presence,
        push,
        room_notifications,
        builds,
    }
}

fn build_ui_services(db: &Database, f: &Foundation, deps: &mut Dependencies) -> UiServices {
    let dp = build_display_and_push(db, f, deps);
    let (browser, hands) = build_browser_and_hands(db, f, &dp.push, deps);
    let clock: &Arc<dyn Clock> = &deps.clock;
    let threads = ThreadService::new(
        db.threads(),
        Arc::clone(clock),
        Arc::clone(&deps.coding_app),
    );
    let stopping = CancellationToken::new();
    let quiet = crate::services::quiet::QuietService::new(
        db.settings(),
        Arc::clone(clock),
        deps.zone.clone(),
    );
    let routines_plugin = f
        .plugins
        .plugin_as::<opensecond_plugin_routines::RoutinesPlugin>(
            opensecond_plugin_routines::ROUTINES_PLUGIN_ID,
        )
        .cloned();
    let notes_plugin = f
        .plugins
        .plugin_as::<opensecond_plugin_notes::NotesPlugin>(opensecond_plugin_notes::NOTES_PLUGIN_ID)
        .cloned();
    let memory_plugin = f
        .plugins
        .plugin_as::<opensecond_plugin_memory::MemoryPlugin>(
            opensecond_plugin_memory::MEMORY_PLUGIN_ID,
        )
        .cloned();
    let learning = build_learning_service(db, Arc::clone(clock));
    let assistant_weak = Arc::downgrade(&deps.assistant);
    let node_service =
        NodeService::with_family(db, Arc::clone(clock), Arc::clone(&f.family_membership));
    f.approvals.use_push(dp.push.clone());
    let live_activities = LiveActivityService::with_family(
        db,
        f.live.clone(),
        f.plugins.events().clone(),
        dp.push.apns(),
        Arc::clone(clock),
        Arc::clone(&f.family_membership),
    );
    f.plugins
        .use_ask_resolver(Arc::new(crate::plugins::KernelAskResolver::new()));
    UiServices {
        room_context: dp.room_context,
        display: dp.display,
        theme: dp.theme,
        ember_name: dp.ember_name,
        agent_permissions: dp.agent_permissions,
        ember_models: dp.ember_models,
        secret_links: dp.secret_links,
        presence: dp.presence,
        push: dp.push,
        room_notifications: dp.room_notifications,
        builds: dp.builds,
        browser,
        hands,
        threads,
        stopping,
        quiet,
        routines_plugin,
        notes_plugin,
        memory_plugin,
        learning,
        assistant_weak,
        node_service,
        live_activities,
    }
}

fn build_talk_and_wake(
    db: &Database,
    f: &Foundation,
    ui: &UiServices,
    deps: &mut Dependencies,
) -> TalkAndWake {
    let clock = &deps.clock;
    let talk = TalkService::new(TalkParts {
        messages: db.messages(),
        rooms: db.rooms(),
        live: f.live.clone(),
        clock: Arc::clone(clock),
        assistant: Arc::clone(&deps.assistant),
        stopping: ui.stopping.clone(),
        push: ui.push.clone(),
        tokens: f.core.execution_tokens.clone(),
        quiet: ui.quiet.clone(),
        activity: f.core.activity.clone(),
        refs: db.message_refs(),
        traces: db.message_traces(),
        suggested_replies: db.suggested_replies(),
        blocks: db.message_blocks(),
        settings: db.settings(),
        notes: ui.notes_plugin.clone(),
        events: db.events(),
        learning: ui.learning.clone(),
        agents: db.agents(),
        files: db.files(),
        held: db.queued_messages(),
        uploads: f.uploads.clone(),
        private: f.core.private.clone(),
    });
    let rooms = RoomsService::new(db.rooms(), db.messages(), db.events(), Arc::clone(clock))
        .with_spaces(db.spaces())
        .with_scopes(db.scopes())
        .with_cards(db.room_cards())
        .with_agents(db.agents())
        .with_family(Arc::clone(&f.family_membership));
    let scheduled_messages = ScheduledMessagesService::new(
        db.scheduled_messages(),
        talk.clone(),
        f.uploads.clone(),
        Arc::clone(clock),
    );
    let wake = WakeService::new(WakeParts {
        settings: db.settings(),
        events: db.events(),
        rooms: db.rooms(),
        talk: talk.clone(),
        threads: ui.threads.clone(),
        quiet: ui.quiet.clone(),
        periodic: Some(Arc::new(CompositePeriodicTick::new(vec![
            Arc::new(RoutinePeriodicTick::new(
                ui.routines_plugin.clone(),
                rooms.clone(),
            )),
            Arc::new(scheduled_messages.clone()),
        ]))),
        activity: f.core.activity.clone(),
        clock: Arc::clone(clock),
    });
    let agent_conversations = AgentConversations::new(ConversationParts {
        agents: db.agents(),
        messages: db.messages(),
        secrets: opensecond_plugin_sdk::secrets::Secrets::new(
            f.core.secrets_dir_for_messaging.clone(),
        ),
        slack: Arc::clone(&deps.agent_slack),
        talk: talk.clone(),
        wake: wake.clone(),
        private: f.core.private.clone(),
        roots: f.core.agent_roots.clone(),
        clock: Arc::clone(clock),
    });
    let mut schedule = std::mem::take(&mut deps.schedule);
    schedule.push(Arc::new(AssistantSchedule::new(
        wake.clone(),
        ui.routines_plugin.clone(),
    )));
    let scheduled = ScheduledService::new(schedule);
    TalkAndWake {
        talk,
        rooms,
        wake,
        agent_conversations,
        scheduled,
        scheduled_messages,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "wires talk, facts, recall, nightly, and memory/notes/messaging plugin readers together"
)]
fn build_talk_and_memory(
    db: &Database,
    f: &Foundation,
    ui: &UiServices,
    deps: &mut Dependencies,
) -> TalkAndMemory {
    let tw = build_talk_and_wake(db, f, ui, deps);
    let clock = &deps.clock;
    let facts = build_fact_service(
        FactService::folder_beside(db.path()),
        Arc::clone(clock),
        db.events(),
        ui.memory_plugin.as_ref(),
    );
    f.plugins.use_time_zone(deps.zone.clone());
    let calendar_plugin = f
        .plugins
        .plugin_as::<opensecond_plugin_calendar::CalendarPlugin>(
            opensecond_plugin_calendar::CALENDAR_PLUGIN_ID,
        )
        .cloned();
    f.plugins
        .use_calendar_reader(Arc::new(crate::plugins::KernelCalendarReader::new(
            calendar_plugin,
        )));
    f.plugins.use_health_reader(Arc::clone(&f.health_reader));
    let briefings = f
        .plugins
        .plugin_as::<opensecond_plugin_briefings::BriefingsPlugin>(
            opensecond_plugin_briefings::BRIEFINGS_PLUGIN_ID,
        )
        .cloned();
    let recall_notes = ui
        .notes_plugin
        .clone()
        .map(|plugin| Arc::new(plugin) as Arc<dyn crate::services::recall::RecallNotesSource>);
    let recall_voice = f
        .plugins
        .plugin_as::<opensecond_plugin_messaging::MessagingPlugin>(
            opensecond_plugin_messaging::MESSAGING_PLUGIN_ID,
        )
        .cloned()
        .map(|plugin| Arc::new(plugin) as Arc<dyn crate::services::recall::RecallVoiceNotesSource>);
    let mut recall = crate::services::recall::build_recall_service(
        crate::services::recall::KernelRecallParts {
            store: db.recall(),
            conversation: db.conversation(),
            notes: recall_notes,
            facts: facts.clone(),
            voice: recall_voice,
            scopes: Some(db.scopes()),
            embedder: Arc::clone(&deps.embedder),
            transcripts: deps.transcripts.take(),
            zone: deps.zone.clone(),
        },
        Some(Arc::clone(clock)),
        ui.memory_plugin.as_ref(),
    );
    if let Some(reranker) = deps.reranker.clone() {
        tracing::info!(
            reranker = %reranker.name(),
            "recall: Stage-2 cross-encoder reranker enabled"
        );
        recall = recall.with_reranker(reranker);
    }
    let memory_tool_host = Arc::new(KernelMemoryToolHost::default());
    if let Some(plugin) = ui.memory_plugin.as_ref() {
        plugin.bind_runtime(opensecond_plugin_memory::MemoryRuntime {
            facts: facts.clone(),
            learning: ui.learning.clone(),
            recall: recall.clone(),
            export_notes: Arc::new(KernelMemoryExportNotes(ui.notes_plugin.clone())),
            tool_host: Arc::clone(&memory_tool_host) as _,
        });
    }
    f.plugins.use_memory_reader(Arc::new(
        crate::plugins::KernelMemoryReader::new(ui.learning.clone(), facts.clone())
            .with_recall(recall.clone()),
    ));
    let profile = crate::services::profile::build_profile_service(
        facts.clone(),
        Arc::clone(clock),
        deps.zone.clone(),
    );
    drop(crate::services::nightly::build_nightly_service(
        crate::services::nightly::NightlyParts {
            settings: db.settings(),
            learning: ui.learning.clone(),
            facts: facts.clone(),
            profile,
            talk: tw.talk.clone(),
            clock: Arc::clone(clock),
            zone: deps.zone.clone(),
        },
        briefings.as_ref(),
    ));
    let context = ContextService::new(db.settings(), Arc::clone(clock))
        .with_routines(ui.routines_plugin.clone());
    TalkAndMemory {
        talk: tw.talk,
        rooms: tw.rooms,
        wake: tw.wake,
        agent_conversations: tw.agent_conversations,
        scheduled: tw.scheduled,
        scheduled_messages: tw.scheduled_messages,
        facts,
        briefings,
        recall,
        memory_tool_host,
        context,
    }
}
