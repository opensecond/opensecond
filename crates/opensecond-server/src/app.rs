//! The app: its state (the services, wired once) and the router with its middleware.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{MatchedPath, State};
use axum::http::{HeaderName, Method, Request, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use opensecond_api::paths;
use opensecond_core::lag::masked_path;
use opensecond_core::{Clock, OsRandom, RandomSource, SystemClock};
use opensecond_db::{Database, MessageStore, MessageTraceStore, PinnedMessageStore};
use opensecond_identity::Scheme;
use tokio_util::sync::CancellationToken;
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{
    DefaultPredicate, NotForContentType, Predicate, SizeAbove,
};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::sensitive_headers::SetSensitiveRequestHeadersLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::config::AuthMode;
use crate::error::ApiError;
use crate::identity::Machine;
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::plugins::PluginRegistry;
use crate::routes;
use crate::services::accounts::AccountService;
use crate::services::activity::ActivityLog;
use crate::services::agent_permissions::AgentPermissionsService;
use crate::services::agent_provider::bridge::BridgeAccess;
use crate::services::agent_provider::{
    AgentLogin, AgentProviderService, ClaudeCliProbe, NoClaudeProbe, NoProviderApi, ProviderApi,
    ProviderParts, ProviderStore,
};
use crate::services::agents::scope::AgentRoots;
use crate::services::agents::slack::{AgentSlack, NoAgentSlack};
use crate::services::agents::{AgentConversations, AgentService, ConversationParts};
use crate::services::approvals::channels::ApprovalDeps;
use crate::services::approvals::{ApprovalParts, ApprovalService};
use crate::services::auth::AuthService;
use crate::services::awareness::AwarenessService;
use crate::services::backup::BackupService;
use crate::services::browser::BrowserService;
use crate::services::browser::desk::{CardGate, NoDesk, StepGate, TaskDesk};
use crate::services::browser::engine::{BrowserEngine, NoBrowser};
use crate::services::browser::files::Places;
use crate::services::browser::surface::Kit;
use crate::services::calendar::CalendarService;
use crate::services::calls::CallService;
use crate::services::chrome::{ChromeProfileDiscoverer, ChromeService, LocalChromeDiscoverer};
use crate::services::coding_app::{CodingThreadApp, NoCodingApp};
use crate::services::compute::{ComputeError, ComputeParts, ComputeService};
use crate::services::context::ContextService;
use crate::services::dark::{DarkModels, DarkService};
use crate::services::display::DisplayService;
use crate::services::ember_name::EmberNameService;
use crate::services::environments::EnvironmentService;
use crate::services::execution_gate::ExecutionGateService;
use crate::services::facts::FactService;
use crate::services::family::{
    FamilyDirectory, FamilyService, NoFamily, NoReminders, RoomReminders,
};
use crate::services::guard::desk::{GuardDesk, GuardGate, GuardHeard};
use crate::services::guard::{Guard, GuardConfig, GuardParts, Judge, NoJudge, RepoRemotes};
use crate::services::hands::HandsService;
use crate::services::health::{LoopMonitor, measure};
use crate::services::health_data::HealthDataService;
use crate::services::history::HistoryService;
use crate::services::jobs::JobService;
use crate::services::learning::LearningService;
use crate::services::live::LiveHub;
use crate::services::live_call::LiveCallService;
use crate::services::mac::{MacHelper, MacService, NoMacHelper};
use crate::services::machines::MachineService;
use crate::services::messaging::hooks::{ServerTasks, WhatsAppAnswers};
use crate::services::messaging::{Messaging, MessagingDeps};
use crate::services::nodes::NodeService;
use crate::services::notes::NoteService;
use crate::services::paired_runners::PairedRunners;
use crate::services::pairing::PairingService;
use crate::services::personal::{PersonalDependencies, PersonalServices};
use crate::services::plan::PlanService;
use crate::services::pools::{LivePools, PoolParts, PoolService};
use crate::services::presence::Presence;
use crate::services::push::live_activity::LiveActivityService;
use crate::services::push::{PushSenders, PushService};
use crate::services::recall::{Embedder, NoEmbedder};
use crate::services::report::ReportLog;
use crate::services::rooms::RoomsService;
use crate::services::routines::RoutineService;
use crate::services::runner_api::{HttpRunners, LinkedRunners, NoRunners, RunnerApi};
use crate::services::runner_links::RunnerLinks;
use crate::services::runner_pairing::{RunnerPairingParts, RunnerPairingService};
use crate::services::runner_registry::RunnerRegistry;
use crate::services::runners::{RunnerParts, RunnerService};
use crate::services::schedule_sources::AssistantSchedule;
use crate::services::scheduled::{ScheduleSource, ScheduledService};
use crate::services::secret_links::{SecretLinkParts, SecretLinkService};
use crate::services::settings_build::BuildService;
use crate::services::setup::{SetupParts, SetupService};
use crate::services::state::{Sections, StateService};
use crate::services::switches::{SwitchParts, SwitchService};
use crate::services::talk::{Assistant, Silent, TalkParts, TalkService};
use crate::services::task_threads::{TaskThreadParts, TaskThreadService};
use crate::services::tasks::{
    ArtifactFiles, Ffmpeg, NoWorkers, TaskParts, TaskService, TaskWorkers, Thumbnailer,
};
use crate::services::theme::ThemeService;
use crate::services::threads::ThreadService;
use crate::services::transfer::{Roots, TransferParts, TransferService};
use crate::services::uploads::UploadService;
use crate::services::voice::VoiceService;
use crate::services::wake::{WakeParts, WakeService};
use crate::services::workers::{LateWorkers, WorkerParts, WorkerRuntime, WorkerService};
use crate::services::workers_view::{AssistantTasks, NoWorkers as NoWorkerViews, WorkerSessions};

/// The header that carries a request's id, set when the client sent none and echoed back.
const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Bodies at least this big are gzipped for a client that takes it: the state, mostly.
const COMPRESS_FROM: u64 = 16 * 1024;

/// The longest request id taken from a client; a longer one is replaced.
const REQUEST_ID_LIMIT: usize = 64;

/// Everything a handler can reach: the services, wired once at start-up. Cheap to clone.
#[derive(Clone, Debug)]
pub struct AppState {
    inner: Arc<Inner>,
}

#[derive(Debug)]
pub(crate) struct KernelCore {
    clock: Arc<dyn Clock>,
    stopping: CancellationToken,
    lag: LoopMonitor,
    kernel_events: opensecond_plugin_sdk::KernelEventPublisher,
    activity: ActivityLog,
    backups: BackupService,
    builds: BuildService,
    hosting: crate::config::HostingConfig,
    public_url: String,
    /// The base of the server's MCP URLs, as this machine's agent sessions reach it.
    local_url: String,
    has_relay: bool,
}

#[derive(Debug)]
pub(crate) struct AuthKernel {
    auth: AuthService,
    pairing: PairingService,
    auth_mode: AuthMode,
    report_log: ReportLog,
    secret_links: SecretLinkService,
    machine: Option<Arc<Machine>>,
    pairing_routes: Vec<String>,
    direct_scheme: Scheme,
    sealed: crate::sealed::SealedState,
    setup: SetupService,
    program_key: Option<String>,
}

#[derive(Debug)]
pub(crate) struct ChatKernel {
    state: StateService,
    talk: TalkService,
    rooms: RoomsService,
    history: HistoryService,
    messages: MessageStore,
    message_traces: MessageTraceStore,
    pinned_messages: PinnedMessageStore,
    uploads: UploadService,
    live: LiveHub,
    presence: Presence,
    push: PushService,
    live_activities: LiveActivityService,
    room_notifications: crate::services::room_notifications::RoomNotificationService,
    room_context: crate::services::room_context::RoomContextService,
    room_targets: crate::services::room_target::RoomTargetService,
    display: DisplayService,
    intake_privacy: crate::services::intake_privacy::IntakePrivacyService,
}

#[derive(Debug)]
pub(crate) struct ThreadWorkKernel {
    tasks: TaskService,
    task_threads: TaskThreadService,
    proposals: crate::services::proposals::ProposalService,
    nodes: NodeService,
    threads: ThreadService,
    plan: PlanService,
    scheduled: ScheduledService,
    delegation: crate::services::delegation::DelegationService,
    wake: WakeService,
    context: ContextService,
    /// Tasks carry plans.
    task_plans: bool,
}

#[derive(Debug)]
pub(crate) struct AgentKernel {
    agents: AgentService,
    /// Multi-agent turns between the Agents of a Scope (ADR 0045).
    agent_turns: crate::services::agent_turns::AgentTurns,
    agent_conversations: AgentConversations,
    agent_permissions: AgentPermissionsService,
    agent_account_ids: Vec<String>,
    agent_provider: AgentProviderService,
    providers: crate::services::providers::ProviderService,
    pools: PoolService,
    compute: ComputeService,
    ember_name: EmberNameService,
    ember_models: crate::services::ember_model::EmberModels,
    ember_lite: crate::services::ember_lite::EmberLite,
    builtin_ai: crate::services::builtin_ai::BuiltinAi,
    guard: Guard,
    approvals: ApprovalService,
    waitlist: crate::services::waitlist::WaitlistService,
}

#[derive(Debug)]
pub(crate) struct ExecutionKernel {
    execution_tokens: ExecutionTokenRegistry,
    execution_gate: ExecutionGateService,
    budget_ledger: crate::services::budget_ledger::BudgetLedgerService,
    workers: WorkerService,
    worker_sessions: Arc<dyn WorkerSessions>,
    assistant_tasks: Arc<dyn AssistantTasks>,
    huts: Arc<crate::services::hut_turns::HutAssistant>,
}

#[derive(Debug)]
pub(crate) struct RunnerKernel {
    runners: RunnerService,
    engine_setup: crate::services::engine_setup::EngineSetupService,
    runner_pairing: RunnerPairingService,
    runner_links: RunnerLinks,
    runner_mcp: Option<PathBuf>,
    machines: MachineService,
    accounts: AccountService,
    transfer: TransferService,
    jobs: JobService,
    switches: SwitchService,
    environments: EnvironmentService,
}

#[derive(Debug)]
pub(crate) struct Inner {
    core: KernelCore,
    auth: AuthKernel,
    chat: ChatKernel,
    threads: ThreadWorkKernel,
    agents: AgentKernel,
    execution: ExecutionKernel,
    runners: RunnerKernel,
    plugins: PluginRegistry,
}

#[derive(Clone, Debug)]
struct KernelMemoryExportNotes(NoteService);

impl opensecond_plugin_memory::MemoryExportNotesReader for KernelMemoryExportNotes {
    fn list_notes_json(
        &self,
    ) -> futures_util::future::BoxFuture<
        '_,
        Result<Vec<serde_json::Value>, opensecond_plugin_memory::MemoryStorageError>,
    > {
        Box::pin(async move {
            let notes = self
                .0
                .list(None, None)
                .await
                .map_err(|err| opensecond_plugin_memory::MemoryStorageError(err.to_string()))?;
            notes
                .into_iter()
                .map(|note| {
                    serde_json::to_value(crate::services::notes::note_to_api(note)).map_err(|err| {
                        opensecond_plugin_memory::MemoryStorageError(err.to_string())
                    })
                })
                .collect()
        })
    }
}

#[derive(Clone, Debug, Default)]
struct KernelMemoryToolHost {
    inner: Arc<OnceLock<Weak<Inner>>>,
}

impl KernelMemoryToolHost {
    fn bind(&self, inner: Weak<Inner>) {
        drop(self.inner.set(inner));
    }

    fn app(&self) -> Option<AppState> {
        self.inner
            .get()
            .and_then(Weak::upgrade)
            .map(AppState::from_inner)
    }
}

impl opensecond_plugin_memory::MemoryToolHost for KernelMemoryToolHost {
    fn room_space(
        &self,
        room: opensecond_core::RoomId,
    ) -> futures_util::future::BoxFuture<'_, opensecond_core::SpaceId> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return opensecond_core::SpaceId::PERSONAL;
            };
            let Some(connections) = app.connections() else {
                return opensecond_core::SpaceId::PERSONAL;
            };
            connections
                .scope_meta(room)
                .await
                .ok()
                .flatten()
                .map_or(opensecond_core::SpaceId::PERSONAL, |meta| meta.space)
        })
    }

    fn turn_start(
        &self,
        room: opensecond_core::RoomId,
    ) -> Option<opensecond_plugin_memory::MemoryTurnStart> {
        let start = self.app()?.talk().started(room)?;
        Some(opensecond_plugin_memory::MemoryTurnStart {
            by_owner: start.by_owner,
            message: start.message,
        })
    }
}

/// What the services are built from, besides the database: the dependencies a test swaps.
#[derive(Clone, Debug)]
pub struct Dependencies {
    /// The ember's model settings, over the assistant's models (none: Claude's alone, as
    /// configured nowhere: the API says there is no model).
    pub ember_models: Option<crate::services::ember_model::EmberModels>,
    /// Optional operator override for Claude CLI permission mode (`--agent-permission-mode` /
    /// `OPENSECOND_AGENT_PERMISSION_MODE`).
    pub agent_permission_override: Option<String>,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// Where secrets get their randomness.
    pub random: Arc<dyn RandomSource>,
    /// What answers the person.
    pub assistant: Arc<dyn Assistant>,
    /// The push services (none by default).
    pub push: PushSenders,
    /// Where secrets typed into secret links go.
    pub secrets_dir: PathBuf,
    /// The address links point at, without a final `/`.
    pub public_url: String,
    /// The helper on the owner's Mac.
    pub mac: Arc<dyn MacHelper>,
    /// The coding-thread app on the person's machines.
    pub coding_app: Arc<dyn CodingThreadApp>,
    /// The workers' area: a worker started on a task, or stopped.
    pub workers: Arc<dyn TaskWorkers>,
    /// The server's time zone: days, the week, deadlines, routines and quiet hours are its.
    pub zone: jiff::tz::TimeZone,
    /// The server user's home: a task's files may come from under it, and files sent to a
    /// runner may be in it.
    pub home: Option<PathBuf>,
    /// What makes the thumbnails of a task's pictures and videos.
    pub thumbnailer: Arc<dyn Thumbnailer>,
    /// Tasks carry plans: shown in the state and on task pages, written with the plan tools,
    /// asked for in the agents' briefs (off by default).
    pub task_plans: bool,
    /// With plans: how long a task sits between turns, nothing run, before it is stalled and
    /// its assistant is woken for it.
    pub stall_after: jiff::SignedDuration,
    /// The key a program on this machine hands the assistant a job with (`POST /api/tasks`);
    /// none: no program can.
    pub program_key: Option<String>,
    /// What the Scheduled page lists, besides what the server schedules itself.
    pub schedule: Vec<Arc<dyn ScheduleSource>>,
    /// The embedding model recall searches by meaning with (none: by words alone).
    pub embedder: Arc<dyn Embedder>,
    /// The folder of agent transcripts recall indexes, if any.
    pub transcripts: Option<PathBuf>,
    /// The runners the server's configuration names on the person's machines. The runners
    /// paired at run time are added to them.
    pub runners: Arc<dyn RunnerApi>,
    /// The file of MCP servers the runners' sessions get too (`{ "mcpServers": { ... } }`).
    pub runner_mcp: Option<PathBuf>,
    /// The address the server's own agent sessions reach it at (the listen address; `127.0.0.1`
    /// for one listening on every address), without a final `/`: the base of the MCP URLs they
    /// are given, the runners' sessions' one too.
    pub local_url: String,
    /// The assistant's workers, as the sessions `w-<task>` show them, when no worker runtime
    /// runs (no agent CLI is configured): `NoWorkers` by default. With one, the workers are
    /// shown by the workers service itself.
    pub worker_sessions: Arc<dyn WorkerSessions>,
    /// The assistant's own background tasks (`stopTask`): the agent runtime's, `NoWorkers`
    /// (the default) for the silent assistant.
    pub assistant_tasks: Arc<dyn AssistantTasks>,
    /// The files the server keeps keys and tokens in besides its secrets folder (the
    /// configured token and key files): never sent to a runner's machine. The database, its
    /// journals and the machine's key beside it are added to them.
    pub private_files: Vec<PathBuf>,
    /// The providers of the calls, voice, calendar and health services.
    pub personal: PersonalDependencies,
    /// The outside services the owner's messages come from and go to.
    pub messaging: MessagingDeps,
    /// The connections' outside world: OAuth providers, the apps' APIs, local MCP servers.
    pub connections: crate::services::connections::ConnectionDeps,
    /// The guard rails' setup and outside services.
    pub guard: GuardDeps,
    /// How the server runs the assistant's workers.
    pub worker_setup: WorkerSetup,
    /// The browser the assistant drives (none set up by default).
    pub browser: Arc<dyn BrowserEngine>,
    /// The browser's live view address, for the app.
    pub browser_view: Option<String>,
    /// The tasks, as the browser and the Mac tools reach them; none (the default): the
    /// server's own tasks ([`GuardDesk`]).
    pub desk: Option<Arc<dyn TaskDesk>>,
    /// The owner's OK on final steps; none: the guard rails' Go ahead cards ([`GuardGate`]),
    /// or, over a desk given here, Go ahead cards on the step's task ([`CardGate`]).
    pub gate: Option<Arc<dyn StepGate>>,
    /// The owner's home folder: where browser uploads may come from and downloads go; none:
    /// `home`.
    pub browser_home: Option<PathBuf>,
    /// The browser extension's build, served to the owner's Chrome profiles.
    pub chrome_extension_zip: Option<PathBuf>,
    /// The address the owner's Chrome profiles reach the server at; none: `public_url`.
    pub chrome_url: Option<String>,
    /// Reader for local `Local State` Chrome profile discovery (none: default host reader over
    /// `browser_home` / `home`).
    pub chrome_discoverer: Option<Arc<dyn ChromeProfileDiscoverer>>,
    /// The models the off-the-record room talks with.
    pub dark: DarkModels,
    /// Who a family member's device key belongs to.
    pub family_directory: Arc<dyn FamilyDirectory>,
    /// The check-ins each room asked for.
    pub room_reminders: Arc<dyn RoomReminders>,
    /// The machine's identity: its key and name (ADR 0007). None (the default, for tests):
    /// pairing answers carry no `machine` and no link, as a legacy host's, and the machine
    /// signs no link statement.
    pub machine: Option<Arc<Machine>>,
    /// The routes a pairing link names, best first (none by default).
    pub pairing_routes: Vec<String>,
    /// The configured addresses a new runner is given to reach the server at, best first
    /// (`services::advertise::runner_routes`; none by default).
    pub runner_routes: Vec<String>,
    /// The outside services approvals are routed through, and the server's public address
    /// (none by default: approvals are made in the apps only).
    pub approvals: ApprovalDeps,
    /// Slack, as configured agents' own bots post and read there.
    pub agent_slack: Arc<dyn AgentSlack>,
    /// The model providers' APIs, which check a provider before it is saved for the agent
    /// (none by default: every check is unanswered).
    pub provider_api: Arc<dyn ProviderApi>,
    /// What probes the host's `claude` CLI and its sign-in status (disabled by default in tests).
    pub claude_probe: Arc<dyn ClaudeCliProbe>,
    /// The `OpenAI` bridge the agent CLI reaches `openai` and `openai-compatible` through (none by
    /// default: those are saved but not run on).
    pub agent_bridge: Option<BridgeAccess>,
    /// Microkernel plugins booted and hosted by [`PluginRegistry`] (none by default).
    pub plugins: Vec<Arc<dyn opensecond_plugin_sdk::OpenSecondPlugin>>,
    /// Ember Lite, reached with the sign-in the apps forward (held in memory only).
    pub ember_lite: crate::services::ember_lite::EmberLite,
    /// The built-in AI setting the plugins were built around (none: a default one over
    /// `ember_lite`); its choices are kept in the settings.
    pub builtin_ai: Option<crate::services::builtin_ai::BuiltinAi>,
    /// Optional explicit path to `machine.key` (default: sibling to SQLite database).
    pub machine_key_path: Option<PathBuf>,
    /// Optional relay domain for primary-role handover verification.
    pub relay_domain: Option<opensecond_identity::RelayDomain>,
    /// Optional relay account directory HTTP/HTTPS base URL for primary cutover.
    pub directory_url: Option<String>,
    /// Open-core hosting mode and optional distribution-supplied hosted provider configuration.
    pub hosting: crate::config::HostingConfig,
    /// Open-core self-hosted server provisioning configuration and test overrides.
    pub provisioning: crate::services::provisioning::ProvisioningConfig,
}

/// How the server runs the assistant's workers: the CLI (none: no workers, and the
/// `workers` and `worker_sessions` dependencies stand in), the ultra runs' caps, the runner
/// lanes start on, and a ceiling on workers at once.
#[derive(Clone, Debug, Default)]
pub struct WorkerSetup {
    /// The CLI and how it starts.
    pub runtime: Option<WorkerRuntime>,
    /// The ACP agent the workers on its models run on (none: every worker runs on the CLI).
    pub acp: Option<crate::services::acp::worker::AcpWorkers>,
    /// The ultra runs' caps.
    pub limits: opensecond_core::ultra::Limits,
    /// The runner machine an ultra run's lanes start on; none: the first runner configured.
    pub lane_machine: Option<String>,
    /// The most workers at once; none: no ceiling.
    pub max_working: Option<usize>,
}

/// The guard rails' setup and outside services: what a test swaps.
#[derive(Clone, Debug)]
pub struct GuardDeps {
    /// The setup.
    pub config: GuardConfig,
    /// The ask guard's judge model (none: the guard is off).
    pub judge: Arc<dyn Judge>,
    /// A folder's git remotes.
    pub remotes: Arc<dyn RepoRemotes>,
}

impl Default for GuardDeps {
    /// No repository always let through, nobody messaged without an OK, no judge, and
    /// `git remote -v` for a folder's remotes.
    fn default() -> Self {
        Self {
            config: GuardConfig::default(),
            judge: Arc::new(NoJudge),
            remotes: Arc::new(crate::services::guard::GitRemotes),
        }
    }
}

impl Default for Dependencies {
    /// The system's clock and randomness, the silent stand-in assistant, no push services,
    /// `secrets` for the secrets, the default listen address for links, no Mac helper and no
    /// coding-thread app, no model for the off-the-record room, no family members,
    /// no check-ins, and no identity of the machine's own.
    fn default() -> Self {
        Self {
            ember_models: None,
            agent_permission_override: None,
            clock: Arc::new(SystemClock),
            random: Arc::new(OsRandom),
            assistant: Arc::new(Silent),
            push: PushSenders::default(),
            secrets_dir: PathBuf::from("secrets"),
            public_url: "http://127.0.0.1:18990".to_owned(),
            mac: Arc::new(NoMacHelper),
            coding_app: Arc::new(NoCodingApp),
            workers: Arc::new(NoWorkers),
            zone: jiff::tz::TimeZone::try_system().unwrap_or(jiff::tz::TimeZone::UTC),
            home: std::env::var_os("HOME").map(PathBuf::from),
            thumbnailer: Arc::new(Ffmpeg::new(PathBuf::from("ffmpeg"))),
            task_plans: false,
            stall_after: opensecond_core::task::live::STALL_AFTER,
            program_key: None,
            schedule: Vec::new(),
            embedder: Arc::new(NoEmbedder),
            transcripts: None,
            runners: Arc::new(NoRunners),
            runner_mcp: None,
            local_url: "http://127.0.0.1:18990".to_owned(),
            worker_sessions: Arc::new(NoWorkerViews),
            assistant_tasks: Arc::new(NoWorkerViews),
            private_files: Vec::new(),
            personal: PersonalDependencies::default(),
            messaging: MessagingDeps::default(),
            connections: crate::services::connections::ConnectionDeps::default(),
            guard: GuardDeps::default(),
            worker_setup: WorkerSetup::default(),
            browser: Arc::new(NoBrowser),
            browser_view: None,
            desk: None,
            gate: None,
            browser_home: None,
            chrome_extension_zip: None,
            chrome_url: None,
            chrome_discoverer: None,
            dark: DarkModels::default(),
            family_directory: Arc::new(NoFamily),
            room_reminders: Arc::new(NoReminders),
            machine: None,
            pairing_routes: Vec::new(),
            runner_routes: Vec::new(),
            approvals: ApprovalDeps::default(),
            agent_slack: Arc::new(NoAgentSlack),
            provider_api: Arc::new(NoProviderApi),
            claude_probe: Arc::new(NoClaudeProbe),
            agent_bridge: None,
            plugins: Vec::new(),
            ember_lite: crate::services::ember_lite::EmberLite::default(),
            builtin_ai: None,
            machine_key_path: None,
            relay_domain: None,
            directory_url: None,
            hosting: crate::config::HostingConfig::default(),
            provisioning: crate::services::provisioning::ProvisioningConfig::default(),
        }
    }
}

impl AppState {
    /// Every service over `db`, wired once from `dependencies`.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "every service, wired once in one place"
    )]
    pub fn new(db: &Database, dependencies: Dependencies, auth_mode: AuthMode) -> Self {
        let Dependencies {
            ember_models,
            agent_permission_override,
            clock,
            random,
            assistant,
            push,
            secrets_dir,
            public_url,
            mac,
            coding_app,
            workers,
            zone,
            home,
            thumbnailer,
            task_plans,
            stall_after,
            program_key,
            schedule,
            embedder,
            transcripts,
            runners,
            runner_mcp,
            local_url,
            worker_sessions,
            assistant_tasks,
            mut private_files,
            personal,
            mut messaging,
            connections: connections_deps,
            guard,
            worker_setup,
            browser,
            browser_view,
            desk,
            gate,
            browser_home,
            chrome_extension_zip,
            chrome_url,
            chrome_discoverer,
            dark,
            family_directory,
            room_reminders,
            machine,
            pairing_routes,
            runner_routes,
            approvals: approval_deps,
            agent_slack,
            provider_api,
            claude_probe,
            agent_bridge,
            plugins: registered_plugins,
            ember_lite,
            builtin_ai,
            machine_key_path,
            relay_domain,
            directory_url,
            hosting,
            provisioning: provisioning_config,
        } = dependencies;
        let state_public_url = public_url.clone();
        let has_relay = relay_domain.is_some();
        let workspace_secrets_dir = secrets_dir.clone();
        let workspace_public_url = public_url.clone();
        let builtin_ai = builtin_ai.unwrap_or_else(|| {
            crate::services::builtin_ai::BuiltinAi::new(
                &crate::config::FocusExtractorConfig::default(),
                &secrets_dir,
                &reqwest::Client::new(),
                ember_lite.clone(),
            )
        });
        builtin_ai.attach(db.settings());
        let runner_own = public_url.clone();
        let WorkerSetup {
            runtime: worker_runtime,
            acp: worker_acp,
            limits: worker_limits,
            lane_machine,
            max_working,
        } = worker_setup;
        let late_workers = LateWorkers::default();
        let workers: Arc<dyn TaskWorkers> = if worker_runtime.is_some() || workers.is_noop() {
            Arc::new(late_workers.clone())
        } else {
            workers
        };
        let execution_tokens = ExecutionTokenRegistry::new(
            Arc::clone(&random),
            Arc::clone(&clock),
            db.token_leases(),
            db.rooms(),
        );
        let execution_gate =
            ExecutionGateService::new(db.agents(), db.tasks(), execution_tokens.clone())
                .with_budget_ledger(db.budget_ledger());
        let (secrets_dir_for_messaging, public_url_for_messaging) =
            (secrets_dir.clone(), public_url.clone());
        let (connections_secrets_dir, connections_public_url) =
            (secrets_dir.clone(), public_url.clone());
        let direct_scheme = direct_scheme(&public_url);
        let configured_public_url = approval_deps.public_url.clone();
        let mut provider_store = ProviderStore::new(
            crate::services::messaging::secrets::Secrets::new(secrets_dir.clone()),
            db.settings(),
        );
        if let Some(access) = agent_bridge {
            provider_store = provider_store.with_bridge(access);
        }
        private_files.extend(crate::services::transfer::beside_database(db.path()));
        let private_dir = secrets_dir.clone();
        let home_for_guard = home.clone();
        let activity = ActivityLog::new(db.clone(), Arc::clone(&clock));
        let plan = PlanService::new(db.settings(), db.log(), Arc::clone(&clock));
        let thumbs = db
            .path()
            .parent()
            .map_or_else(|| PathBuf::from("thumbs"), |dir| dir.join("thumbs"));
        let tasks = TaskService::new(TaskParts {
            db: db.clone(),
            clock: Arc::clone(&clock),
            zone: zone.clone(),
            plan: plan.clone(),
            activity: activity.clone(),
            files: ArtifactFiles::new(home.clone(), &secrets_dir, thumbs, thumbnailer),
            workers,
            task_plans,
            stall_after,
        });
        let guard = Guard::new(GuardParts {
            db: db.clone(),
            tasks: tasks.clone(),
            clock: Arc::clone(&clock),
            zone: tasks.zone().clone(),
            config: GuardConfig {
                home: guard.config.home.clone().or_else(|| home_for_guard.clone()),
                ..guard.config
            },
            judge: guard.judge,
            remotes: guard.remotes,
        });
        let auth = AuthService::new(db.sessions(), Arc::clone(&clock), Arc::clone(&random));
        let pairing = PairingService::new(db.pairing(), Arc::clone(&clock), Arc::clone(&random));
        let sealed = crate::sealed::SealedState::new(db.device_keys());
        auth.on_sign_out(Arc::new(sealed.clone()));
        // What never leaves the server, the same for a file shown in the chat and one sent to
        // a runner's machine.
        let private = crate::services::private::PrivatePaths::new(
            std::iter::once(private_dir)
                .chain(
                    home.iter()
                        .flat_map(|home| crate::services::private::in_home(home)),
                )
                .chain(private_files),
        );
        let data_dir = db
            .path()
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let work_dir = data_dir.join(crate::services::agents::scope::WORK_FOLDER);
        let agent_roots = AgentRoots::new(data_dir.clone(), work_dir.clone(), db.tasks());
        let approvals = ApprovalService::new(ApprovalParts {
            approvals: db.approvals(),
            agents: db.agents(),
            tasks: db.tasks(),
            clock: Arc::clone(&clock),
            random: Arc::clone(&random),
            zone: zone.clone(),
            secrets_dir: secrets_dir.clone(),
            private: private.clone(),
            deps: approval_deps,
            roots: agent_roots.clone(),
        });
        let agents = AgentService::new(
            db.agents(),
            db.approvals(),
            db.scopes(),
            db.spaces(),
            db.compute(),
            Arc::clone(&clock),
        );
        agents.use_execution_gate(execution_gate.clone());
        let uploads = UploadService::new(
            db.files(),
            UploadService::folder_beside(db.path()),
            private.clone(),
            Arc::clone(&clock),
            Arc::clone(&random),
        );
        let history = HistoryService::new(db.snapshots(), Arc::clone(&clock))
            .with_refs(db.message_refs())
            .with_traces(db.message_traces())
            .with_proposals(db.message_proposals())
            .with_suggested_replies(db.suggested_replies())
            .with_blocks(db.message_blocks());
        let live = LiveHub::default();
        let plugins = PluginRegistry::new(
            db.clone(),
            live.clone(),
            Arc::clone(&clock),
            registered_plugins,
        );
        let personal = PersonalServices::new(
            db,
            &tasks,
            &activity,
            &clock,
            &random,
            &mac,
            personal,
            plugins.plugin_as::<opensecond_plugin_health::HealthPlugin>(
                opensecond_plugin_health::HEALTH_PLUGIN_ID,
            ),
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
            execution_gate.clone(),
            kernel_events.clone(),
            Arc::clone(&clock),
            Arc::clone(&random),
        );
        let readiness_reader = Arc::new(crate::plugins::KernelWorkspaceReadinessReader::new(
            db.clone(),
        ));
        let onboarding_host = Arc::new(crate::plugins::KernelOnboardingHost::new(db.clone()));
        plugins.use_workspace_readiness_reader(Arc::clone(&readiness_reader) as _);
        plugins.use_onboarding_host(Arc::clone(&onboarding_host) as _);
        let room_context = crate::services::room_context::RoomContextService::new(
            db.room_context(),
            db.settings(),
            live.clone(),
            Arc::clone(&clock),
        )
        .with_turn_log(db.turn_usage());
        let display = DisplayService::new(db.settings(), db.log(), Arc::clone(&clock))
            .with_task_plans(task_plans);
        let theme = crate::services::theme::build_theme_service(
            db.settings(),
            db.log(),
            Arc::clone(&clock),
        );
        let ember_name = EmberNameService::new(db.settings(), db.log(), Arc::clone(&clock));
        let agent_permissions = AgentPermissionsService::new(
            db.settings(),
            db.log(),
            Arc::clone(&clock),
            agent_permission_override.as_deref(),
        );
        let ember_models = ember_models.unwrap_or_else(|| {
            crate::services::ember_model::EmberModels::new(
                db.settings(),
                db.rooms(),
                db.messages(),
                Arc::clone(&clock),
                crate::services::ember_model::Catalog::default(),
                None,
            )
        });
        let browser_secrets = secrets_dir.clone();
        let browser_url = chrome_url.unwrap_or_else(|| public_url.clone());
        let secret_links = SecretLinkService::new(SecretLinkParts {
            links: db.secret_links(),
            messages: db.messages(),
            clock: Arc::clone(&clock),
            random: Arc::clone(&random),
            secrets_dir,
            public_url,
        });
        let presence = Presence::new(Arc::clone(&clock));
        let push = PushService::new(
            db.push(),
            db.rooms(),
            Arc::clone(&clock),
            presence.clone(),
            push,
        )
        .with_family(db.family())
        .with_names(db.settings())
        .with_room_notifications(db.room_notifications());
        let room_notifications = crate::services::room_notifications::RoomNotificationService::new(
            db.room_notifications(),
            db.rooms(),
            Arc::clone(&clock),
        );
        let builds = BuildService::new(db.builds());
        let (browser, kit) = browser_service(
            db,
            BrowserWiring {
                engine: browser,
                live_view: browser_view,
                desk,
                gate,
                guard: guard.clone(),
                home: browser_home.or_else(|| home.clone()),
                secrets_dir: browser_secrets,
                extension_zip: chrome_extension_zip,
                chrome_url: browser_url,
                mac: Arc::clone(&mac),
                chrome_discoverer,
            },
            crate::services::browser::build_kit(
                Arc::new(NoDesk),
                Arc::new(CardGate::new(Arc::new(NoDesk), Arc::clone(&clock))),
                Some(push.clone()),
                activity.clone(),
                Arc::clone(&clock),
                &data_dir_of(db),
            ),
            &random,
        );
        let hands = crate::services::hands::build_hands_service(
            Arc::clone(&mac),
            kit,
            db.settings(),
            &data_dir_of(db),
        );
        let threads = ThreadService::new(db.threads(), Arc::clone(&clock), coding_app);
        let stopping = CancellationToken::new();
        let routines = crate::services::routines::build_routine_service(
            db.settings(),
            db.events(),
            db.dependencies(),
            Arc::clone(&clock),
            zone.clone(),
        );
        let notes = crate::services::notes::build_note_service(
            db.notes(),
            db.settings(),
            Arc::clone(&clock),
            zone.clone(),
        );
        let memory_plugin = plugins
            .plugin_as::<opensecond_plugin_memory::MemoryPlugin>(
                opensecond_plugin_memory::MEMORY_PLUGIN_ID,
            )
            .cloned();
        let learning = crate::services::learning::build_learning_service(
            db.corrections(),
            db.settings(),
            db.conversation(),
            Arc::clone(&clock),
        );
        let assistant_weak = Arc::downgrade(&assistant);
        let node_service = NodeService::new(db, Arc::clone(&clock));
        tasks.use_nodes(node_service.clone());
        tasks.use_hooks(plugins.hooks().clone());
        tasks.use_live(live.clone());
        let live_activities = LiveActivityService::new(
            db,
            tasks.clone(),
            live.clone(),
            plugins.events().clone(),
            push.apns(),
            Arc::clone(&clock),
        );
        plugins.use_ask_resolver(Arc::new(crate::plugins::KernelAskResolver::new(
            db.tasks(),
            tasks.clone(),
        )));
        let talk = TalkService::new(TalkParts {
            messages: db.messages(),
            rooms: db.rooms(),
            live: live.clone(),
            clock: Arc::clone(&clock),
            assistant,
            stopping: stopping.clone(),
            push: push.clone(),
            tokens: execution_tokens.clone(),
            routines: routines.clone(),
            activity: activity.clone(),
            refs: db.message_refs(),
            traces: db.message_traces(),
            proposals: db.message_proposals(),
            suggested_replies: db.suggested_replies(),
            blocks: db.message_blocks(),
            settings: db.settings(),
            notes: notes.clone(),
            events: db.events(),
            learning: learning.clone(),
            agents: db.agents(),
            tasks: db.tasks(),
            files: db.files(),
            held: db.queued_messages(),
            uploads: uploads.clone(),
            private: private.clone(),
        });
        let rooms = RoomsService::new(db.rooms(), db.messages(), db.events(), Arc::clone(&clock))
            .with_projects(db.projects())
            .with_spaces(db.spaces())
            .with_scopes(db.scopes())
            .with_cards(db.room_cards())
            .with_agents(db.agents())
            .with_family(db.family());
        let wake = WakeService::new(WakeParts {
            settings: db.settings(),
            events: db.events(),
            rooms: db.rooms(),
            talk: talk.clone(),
            threads: threads.clone(),
            routines: routines.clone(),
            room_service: rooms.clone(),
            activity: activity.clone(),
            clock: Arc::clone(&clock),
        });
        let agent_conversations = AgentConversations::new(ConversationParts {
            agents: db.agents(),
            messages: db.messages(),
            secrets: crate::services::messaging::secrets::Secrets::new(
                secrets_dir_for_messaging.clone(),
            ),
            slack: agent_slack,
            talk: talk.clone(),
            wake: wake.clone(),
            private: private.clone(),
            roots: agent_roots.clone(),
            clock: Arc::clone(&clock),
        });
        // The assistant's own watches, check-ins and routines are on the Scheduled page too.
        let mut schedule = schedule;
        schedule.push(Arc::new(AssistantSchedule::new(
            wake.clone(),
            routines.clone(),
            db.tasks(),
        )));
        let scheduled = ScheduledService::new(schedule, db.tasks());
        let facts = crate::services::facts::build_fact_service(
            FactService::folder_beside(db.path()),
            Arc::clone(&clock),
            db.events(),
            memory_plugin.as_ref(),
        );
        plugins.use_time_zone(zone.clone());
        plugins.use_calendar_reader(Arc::new(crate::plugins::KernelCalendarReader::new(
            personal.calendar.clone(),
        )));
        plugins.use_health_reader(Arc::new(crate::plugins::KernelHealthReader::new(
            personal.health_data.clone(),
        )));
        crate::services::routines::attach_hooks(&routines, plugins.hooks().clone());
        let briefings = plugins
            .plugin_as::<opensecond_plugin_briefings::BriefingsPlugin>(
                opensecond_plugin_briefings::BRIEFINGS_PLUGIN_ID,
            )
            .cloned();
        let recall = crate::services::recall::build_recall_service(
            crate::services::recall::KernelRecallParts {
                store: db.recall(),
                conversation: db.conversation(),
                notes: db.notes(),
                facts: facts.clone(),
                tasks: db.tasks(),
                voice: db.voice_notes(),
                scopes: Some(db.scopes()),
                embedder,
                transcripts,
                zone: zone.clone(),
            },
            Some(Arc::clone(&clock)),
            memory_plugin.as_ref(),
        );
        let memory_tool_host = Arc::new(KernelMemoryToolHost::default());
        if let Some(plugin) = memory_plugin.as_ref() {
            plugin.bind_runtime(opensecond_plugin_memory::MemoryRuntime {
                facts: facts.clone(),
                learning: learning.clone(),
                recall: recall.clone(),
                export_notes: Arc::new(KernelMemoryExportNotes(notes.clone())),
                tool_host: Arc::clone(&memory_tool_host) as _,
            });
        }
        plugins.use_memory_reader(Arc::new(
            crate::plugins::KernelMemoryReader::new(learning.clone(), facts.clone())
                .with_recall(recall.clone())
                .with_projects(db.projects()),
        ));
        let profile = crate::services::profile::build_profile_service(
            facts.clone(),
            db.projects(),
            Arc::clone(&clock),
            zone.clone(),
        );
        drop(crate::services::nightly::build_nightly_service(
            crate::services::nightly::NightlyParts {
                settings: db.settings(),
                learning: learning.clone(),
                facts: facts.clone(),
                profile,
                talk: talk.clone(),
                clock: Arc::clone(&clock),
                zone,
            },
            briefings.as_ref(),
        ));
        let context = ContextService::new(db.settings(), Arc::clone(&clock));
        let RunnerArea {
            transfer,
            runner_service,
            runner_pairing,
            runner_links,
            machines,
            jobs,
            accounts,
            switches,
            environments,
        } = runner_area(RunnerInputs {
            db,
            activity: &activity,
            clock: &clock,
            random: &random,
            threads: &threads,
            uploads: uploads.dir().to_path_buf(),
            home,
            private: private.clone(),
            runners,
            assistant_tasks: &assistant_tasks,
            tasks: &tasks,
            advertised: runner_routes,
            own: runner_own.clone(),
        });
        let room_targets = crate::services::room_target::RoomTargetService::new(
            crate::services::room_target::RoomTargetParts {
                settings: db.settings(),
                rooms: db.rooms(),
                messages: db.messages(),
                agents: db.agents(),
                family: db.family(),
                runners: runner_service.clone(),
                links: runner_links.clone(),
                machines: machines.clone(),
                models: ember_models.clone(),
                execution_tokens: execution_tokens.clone(),
                clock: Arc::clone(&clock),
            },
        );
        room_targets.use_talk(talk.clone());
        accounts.use_assistant(talk.assistant_weak());
        runner_pairing.use_execution_tokens(execution_tokens.clone());
        let huts = Arc::new(crate::services::hut_turns::HutAssistant::new(
            crate::services::hut_turns::HutParts {
                api: Arc::clone(runner_service.shared_api()),
                targets: room_targets.clone(),
                models: ember_models.clone(),
                execution_tokens: execution_tokens.clone(),
                transfer: transfer.clone(),
                settings: db.settings(),
                messages: db.messages(),
                traces: db.message_traces(),
                live: live.clone(),
                private: private.clone(),
                clock: Arc::clone(&clock),
                mcp_url: format!("{}{}", runner_own.trim_end_matches('/'), paths::MCP_HUT),
            },
        ));
        huts.use_assistant(assistant_weak);
        huts.use_nodes(node_service.clone());
        huts.use_room_context(room_context.clone());
        huts.use_uploads(uploads.clone());
        talk.assistant()
            .use_huts(Arc::clone(&huts), room_targets.clone());
        talk.assistant().use_nodes(node_service.clone());
        talk.assistant().use_room_context(room_context.clone());
        talk.use_turn_usage(room_context.clone());
        talk.use_targets(room_targets.clone());
        talk.use_heard(Arc::new(GuardHeard(guard.clone())));
        talk.use_transfer(transfer.clone());
        talk.use_hooks(plugins.hooks().clone());
        talk.use_browser(browser.clone());
        let agent_turns = crate::services::agent_turns::AgentTurns::new(db, Arc::clone(&clock));
        if let Some(feed) = builtin_ai.local_feed() {
            agent_turns.use_perceive(feed);
        }
        talk.use_agent_turns(agent_turns.clone());
        rooms.use_targets(room_targets.clone());
        wake.use_targets(room_targets.clone());
        wake.use_hooks(plugins.hooks().clone());
        guard.use_memory(learning.clone(), facts.clone());
        guard.use_agents(approvals.clone(), db.agents(), agent_roots.clone());
        messaging.oks = Arc::new(crate::services::guard::send_tap::GuardOks::new(
            guard.clone(),
            messaging.oks,
        ));
        tasks.hand_answers_to(Arc::new(crate::services::guard::send_tap::GuardAnswers(
            guard.clone(),
        )));
        let workers = WorkerService::new(WorkerParts {
            db: db.clone(),
            tasks: tasks.clone(),
            guard: guard.clone(),
            runners: runner_service.clone(),
            machines: machines.clone(),
            activity: activity.clone(),
            clock: Arc::clone(&clock),
            tokens: execution_tokens.clone(),
            work_dir: work_dir.clone(),
            runtime: worker_runtime.clone(),
            acp: worker_acp,
            limits: worker_limits,
            lane_machine: lane_machine.clone(),
            max_working,
        });
        late_workers.set(workers.clone());
        workers.use_nodes(node_service.clone());
        workers.use_browser(browser.clone());
        workers.use_threads(crate::services::workers::ThreadRuntime {
            rooms: db.rooms(),
            messages: db.messages(),
            traces: db.message_traces(),
            live: live.clone(),
            targets: room_targets.clone(),
            models: ember_models.clone(),
            huts: Arc::clone(&huts),
            talk: talk.clone(),
            private: private.clone(),
        });
        runner_service.use_execution_tokens(execution_tokens.clone());
        runner_service.use_mcp_base_url(runner_own);
        runner_service.use_threads(crate::services::runners::RunnerThreads {
            rooms: db.rooms(),
            messages: db.messages(),
            blocks: db.message_blocks(),
            traces: db.message_traces(),
            settings: db.settings(),
            live: live.clone(),
            private,
        });
        let task_threads = TaskThreadService::new(TaskThreadParts {
            db: db.clone(),
            clock: Arc::clone(&clock),
            tasks: tasks.clone(),
            workers: workers.clone(),
            runners: runner_service.clone(),
            ember_models: ember_models.clone(),
            room_targets: room_targets.clone(),
            live: live.clone(),
            family: db.family(),
        });
        history.use_task_threads(task_threads.clone());
        let proposals =
            crate::services::proposals::ProposalService::new(db.message_proposals(), db.messages());
        tasks.hand_answers_to(Arc::new(crate::services::workers::ultra::UltraAnswers(
            workers.clone(),
        )));
        let worker_sessions: Arc<dyn WorkerSessions> = if worker_runtime.is_some() {
            Arc::new(workers.clone())
        } else {
            worker_sessions
        };
        let cloud_vm =
            crate::services::cloud_vm::build_cloud_vm_service(db.settings(), Arc::clone(&clock));
        execution_gate.add_revoker(Arc::new(crate::services::cloud_vm::KernelCloudVmRevoker(
            cloud_vm.clone(),
        )));
        let live_screen = crate::services::live_screen::build_live_screen_service(
            cloud_vm.clone(),
            Arc::clone(&clock),
            Arc::clone(&random),
        );
        let versioner =
            crate::services::state_version::StateVersioner::with_db_probe(db.version_probe());
        let state = StateService::new(
            db.rooms(),
            db.snapshots(),
            live.clone(),
            auth.clone(),
            auth_mode,
            Arc::clone(&clock),
            Sections {
                display: display.clone(),
                theme: theme.clone(),
                ember_name: ember_name.clone(),
                ember_models: ember_models.clone(),
                room_targets: room_targets.clone(),
                room_context: room_context.clone(),
                builds: builds.clone(),
                threads: threads.clone(),
                tasks: tasks.clone(),
                plan: plan.clone(),
                wake: wake.clone(),
                log: db.log(),
                awareness: AwarenessService::new(threads.clone()),
                refs: db.message_refs(),
                traces: db.message_traces(),
                proposals: db.message_proposals(),
                suggested_replies: db.suggested_replies(),
                blocks: db.message_blocks(),
                context: context.clone(),
                runners: runner_service.clone(),
                accounts: accounts.clone(),
                calls: personal.calls.clone(),
                voice: personal.voice.clone(),
                health_data: personal.health_data.clone(),
                workers: workers.clone(),
                browser: browser.clone(),
                agents: agents.clone(),
                scopes: crate::services::scopes::ScopeService::new(db, Arc::clone(&clock)),
                approvals: approvals.clone(),
                task_threads: task_threads.clone(),
                nodes: node_service.clone(),
                talk: talk.clone(),
                cloud_vm: cloud_vm.clone(),
                live_screen: live_screen.clone(),
            },
        )
        .with_push(push.clone())
        .with_versioner(versioner.clone());
        wire_state_versioner(
            &versioner,
            &live,
            &rooms,
            &approvals,
            &room_notifications,
            &room_context,
            &tasks,
            &plan,
            &plugins,
            &threads,
            &runner_service,
            &runner_links,
            &workers,
            &cloud_vm,
            &live_screen,
        );
        let backups = BackupService::new(db.backups(), Arc::clone(&clock), stopping.clone());
        let (workspace_transfer, workspace_transfer_hooks) =
            crate::services::workspace_transfer::build_workspace_transfer_service(
                crate::services::workspace_transfer::KernelWorkspaceTransferParts {
                    backups: db.backups(),
                    settings: db.settings(),
                    paths:
                        crate::services::workspace_transfer::archive::WorkspacePaths::from_locations(
                            db.backups().file().to_path_buf(),
                            workspace_secrets_dir,
                            machine_key_path,
                        ),
                    public_url: workspace_public_url,
                    machine: machine.clone(),
                    clock: Arc::clone(&clock),
                    random: Arc::clone(&random),
                    http: crate::http::shared_client().unwrap_or_default(),
                    stopping: stopping.clone(),
                    relay_domain,
                    directory_url,
                },
            );
        let provisioning = crate::services::provisioning::build_provisioning_service(
            crate::services::provisioning::KernelProvisioningParts {
                settings: db.settings(),
                workspace_transfer: workspace_transfer.clone(),
                live: live.clone(),
                clock: Arc::clone(&clock),
                random: Arc::clone(&random),
                stopping: stopping.clone(),
                config: provisioning_config,
            },
        );
        let (connections, connections_host) =
            crate::services::connections::build_connection_service(
                db,
                crate::services::connections::ConnectionParts {
                    clock: Arc::clone(&clock),
                    random: Arc::clone(&random),
                    secrets_dir: connections_secrets_dir,
                    public_url: connections_public_url,
                    google_redirect: messaging.gmail_callback.clone(),
                    deps: connections_deps,
                },
            );
        // Sending as the owner through WhatsApp Web goes through the server's own browser
        // whenever none other was given; without a browser it reads `read_only`.
        if !messaging.wa_web.available() {
            messaging.wa_web = Arc::new(
                crate::services::messaging::whatsapp_web::BrowserWhatsAppWeb::new(browser.clone()),
            );
        }
        connections.set_whatsapp_web(messaging.wa_web.available());
        let messaging = crate::services::messaging::build_messaging(
            db,
            messaging,
            crate::services::messaging::KernelMessagingParams {
                card_oks_only: auth_mode == AuthMode::Report,
                clock: Arc::clone(&clock),
                random: Arc::clone(&random),
                push: push.clone(),
                secrets_dir: secrets_dir_for_messaging,
                public_url: public_url_for_messaging,
                tasks: Arc::new(ServerTasks::new(
                    tasks.clone(),
                    db.rooms(),
                    db.events(),
                    push.clone(),
                    Arc::clone(&clock),
                )),
                facts: Some(facts.clone()),
                mail_auth: Arc::new(crate::services::connections::KernelConnectionsMailAuth(
                    connections.clone(),
                )),
                slack_poster: Arc::new(crate::services::connections::KernelConnectionsSlackPoster(
                    connections.clone(),
                )),
            },
        );
        messaging.use_ledger(Arc::new(
            crate::services::connections::KernelConnectionsSendLedger(connections.clone()),
        ));
        tasks.hand_answers_to(Arc::new(WhatsAppAnswers(messaging.whatsapp().clone())));
        let mut server_accounts = worker_runtime
            .as_ref()
            .map_or_else(Vec::new, |runtime| runtime.config.accounts.clone());
        let agent_account_ids: Vec<String> = if server_accounts.is_empty() {
            let ids: Vec<String> = talk
                .assistant()
                .accounts()
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            server_accounts = ids
                .iter()
                .map(|id| crate::services::claude::AgentAccount {
                    id: id.clone(),
                    config_dir: None,
                })
                .collect();
            ids
        } else {
            server_accounts.iter().map(|a| a.id.clone()).collect()
        };
        let live_pools = LivePools::new();
        if let Some(policy) = opensecond_core::providers::pools::PoolPolicy::from_agent_accounts(
            &agent_account_ids,
            &[],
        ) {
            live_pools.upsert_policy(&policy);
        }
        let providers = crate::services::providers::ProviderService::new(
            crate::services::providers::ProviderParts {
                runners: runner_service.clone(),
                settings: db.settings(),
                probe: Arc::clone(&claude_probe),
                clock: Arc::clone(&clock),
                accounts: server_accounts,
                usage: db.usage(),
                pools: db.pools(),
                live_pools: live_pools.clone(),
                models: Some(ember_models.clone()),
            },
        );
        let pools = PoolService::new(PoolParts {
            pools: db.pools(),
            failover_events: db.failover_events(),
            usage: db.usage(),
            settings: db.settings(),
            log: db.log(),
            providers: providers.clone(),
            live_pools,
            clock: Arc::clone(&clock),
        });
        let compute = ComputeService::new(ComputeParts {
            db: db.clone(),
            providers: providers.clone(),
            runners: runner_service.clone(),
            pools: pools.clone(),
            clock: Arc::clone(&clock),
        });
        talk.assistant().use_pools(pools.clone());
        runner_service.use_pools(pools.clone());
        ember_models.use_compute(compute.clone());
        accounts.use_compute(compute.clone());
        talk.assistant().use_compute(compute.clone());
        huts.use_compute(compute.clone());
        runner_service.use_compute(compute.clone());
        workers.use_compute(compute.clone());
        let agent_provider = AgentProviderService::new(ProviderParts {
            store: provider_store,
            clock: Arc::clone(&clock),
            api: provider_api,
            claude_probe,
            login: match &worker_runtime {
                None => AgentLogin::Off,
                Some(runtime) if runtime.config.accounts.is_empty() => AgentLogin::Saved,
                Some(runtime) => AgentLogin::Accounts(runtime.config.accounts.len()),
            },
        });
        let mac_service = MacService::new(Arc::clone(&mac));
        let setup = SetupService::new(SetupParts {
            agent: worker_runtime.is_some(),
            provider: agent_provider.clone(),
            public_url: configured_public_url,
            auth: auth.clone(),
            accounts: accounts.clone(),
            runners: runner_service.clone(),
            push: push.clone(),
            mac: mac_service.clone(),
            chrome: browser.chrome().clone(),
            messaging: messaging.clone(),
        });
        guard.use_messaging(messaging.clone());
        crate::services::messaging::attach_hooks(&messaging, plugins.hooks().clone());
        let dark_plugin = plugins.plugin_as::<opensecond_plugin_dark::DarkPlugin>(
            opensecond_plugin_dark::DARK_PLUGIN_ID,
        );
        let (dark, family) = side_apps(
            db,
            &clock,
            &stopping,
            &theme,
            SideParts {
                dark,
                family_directory,
                room_reminders,
            },
            dark_plugin,
        );
        plugins.use_dark_status_reader(Arc::new(crate::plugins::KernelDarkStatusReader::new(dark)));
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_calendar::CalendarPlugin>(
            opensecond_plugin_calendar::CALENDAR_PLUGIN_ID,
        ) {
            plugin.bind_service(personal.calendar.clone());
            plugin.bind_cloud(Arc::new(
                crate::services::calendar::KernelCloudCalendar::new(connections.clone()),
            ));
        }
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_voice::VoicePlugin>(
            opensecond_plugin_voice::VOICE_PLUGIN_ID,
        ) {
            plugin.bind_service(personal.voice.clone());
            plugin.bind_talk(Arc::new(
                crate::services::voice::KernelVoiceTalkBridge::new(talk.clone()),
            ));
        }
        let meeting_prep = crate::services::meeting_prep::build_meeting_prep(
            personal.calendar.clone(),
            tasks.clone(),
            db.settings(),
            Arc::clone(&clock),
            briefings.as_ref(),
        );
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_routines::RoutinesPlugin>(
            opensecond_plugin_routines::ROUTINES_PLUGIN_ID,
        ) {
            plugin.bind_service(routines.clone());
            plugin.bind_control(Arc::new(
                crate::services::routines::KernelRoutineControl::new(
                    routines.clone(),
                    meeting_prep.clone(),
                    activity.clone(),
                ),
            ));
        }
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_notes::NotesPlugin>(
            opensecond_plugin_notes::NOTES_PLUGIN_ID,
        ) {
            plugin.bind_service(notes.clone());
            plugin.bind_recall(Arc::new(crate::services::notes::KernelNoteRecall::new(
                recall.clone(),
            )));
        }
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_family::FamilyPlugin>(
            opensecond_plugin_family::FAMILY_PLUGIN_ID,
        ) {
            plugin.bind_service(family.clone());
            plugin.bind_host(Arc::new(crate::services::family::KernelFamilyHost::new(
                presence.clone(),
                live.clone(),
                stopping.clone(),
                talk.clone(),
            )));
        }
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_theme::ThemePlugin>(
            opensecond_plugin_theme::THEME_PLUGIN_ID,
        ) {
            plugin.bind_service(theme.clone());
        }
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_calls::CallsPlugin>(
            opensecond_plugin_calls::CALLS_PLUGIN_ID,
        ) {
            plugin.bind_services(personal.calls.clone(), personal.live_calls.clone());
        }
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_hands::HandsPlugin>(
            opensecond_plugin_hands::HANDS_PLUGIN_ID,
        ) {
            plugin.bind_services(
                browser.clone(),
                browser.chrome().clone(),
                hands.clone(),
                mac_service.clone(),
                Arc::new(crate::services::chrome::KernelRemoteChromeDiscovery::new(
                    runner_service.clone(),
                )),
                Arc::new(crate::services::hands::KernelBrowserGateControl::new(
                    guard.clone(),
                )),
            );
        }
        let messaging_connection_host = Arc::new(
            crate::services::messaging::KernelMessagingConnectionHost::new(connections.clone()),
        );
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_messaging::MessagingPlugin>(
            opensecond_plugin_messaging::MESSAGING_PLUGIN_ID,
        ) {
            plugin.bind_services(
                messaging.clone(),
                Arc::clone(&messaging_connection_host) as _,
            );
        }
        if let Some(plugin) = plugins
            .plugin_as::<opensecond_plugin_lab::LabPlugin>(opensecond_plugin_lab::LAB_PLUGIN_ID)
        {
            plugin.bind_service(crate::services::lab::build_lab_service(
                db.lab(),
                Arc::clone(&clock),
            ));
        }
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_connections::ConnectionsPlugin>(
            opensecond_plugin_connections::CONNECTIONS_PLUGIN_ID,
        ) {
            plugin.bind_service(connections.clone());
        }
        if let Some(plugin) = plugins
            .plugin_as::<opensecond_plugin_workspace_transfer::WorkspaceTransferPlugin>(
                opensecond_plugin_workspace_transfer::WORKSPACE_TRANSFER_PLUGIN_ID,
            )
        {
            plugin.bind_service(workspace_transfer);
        }
        if let Some(plugin) = plugins
            .plugin_as::<opensecond_plugin_provisioning::ProvisioningPlugin>(
                opensecond_plugin_provisioning::PROVISIONING_PLUGIN_ID,
            )
        {
            plugin.bind_services(provisioning, cloud_vm);
        }
        if let Some(plugin) = plugins.plugin_as::<opensecond_plugin_screen::ScreenPlugin>(
            opensecond_plugin_screen::SCREEN_PLUGIN_ID,
        ) {
            plugin.bind_service(live_screen);
        }
        let report_log = match briefings {
            Some(plugin) => ReportLog::with_tracker(Arc::clone(&clock), plugin.report_tracker()),
            None => ReportLog::new(Arc::clone(&clock)),
        };
        let inner = Arc::new(Inner {
            core: KernelCore {
                clock: Arc::clone(&clock),
                stopping,
                lag: LoopMonitor::new(),
                kernel_events,
                activity,
                backups,
                builds,
                hosting,
                public_url: state_public_url,
                local_url,
                has_relay,
            },
            auth: AuthKernel {
                auth,
                pairing,
                auth_mode,
                report_log,
                secret_links,
                machine,
                pairing_routes,
                direct_scheme,
                sealed,
                setup,
                program_key,
            },
            chat: ChatKernel {
                state,
                talk,
                rooms,
                history,
                messages: db.messages(),
                message_traces: db.message_traces(),
                pinned_messages: db.pinned_messages(),
                uploads,
                live,
                presence,
                push,
                live_activities,
                room_notifications,
                room_context,
                room_targets,
                display,
                intake_privacy: crate::services::intake_privacy::IntakePrivacyService::new(
                    db.settings(),
                    db.rooms(),
                ),
            },
            threads: ThreadWorkKernel {
                tasks,
                task_threads,
                proposals,
                nodes: node_service,
                threads,
                plan,
                scheduled,
                delegation,
                wake,
                context,
                task_plans,
            },
            agents: AgentKernel {
                agents,
                agent_turns,
                agent_conversations,
                agent_permissions,
                agent_account_ids,
                agent_provider,
                providers,
                pools,
                compute,
                ember_name,
                ember_models,
                ember_lite,
                builtin_ai: builtin_ai.clone(),
                guard,
                approvals,
                waitlist: crate::services::waitlist::WaitlistService::new(
                    db.settings(),
                    Arc::clone(&clock),
                ),
            },
            execution: ExecutionKernel {
                execution_tokens,
                execution_gate,
                budget_ledger,
                workers,
                worker_sessions,
                assistant_tasks,
                huts,
            },
            runners: RunnerKernel {
                engine_setup: crate::services::engine_setup::EngineSetupService::new(
                    Arc::new(runner_service.clone()),
                    builtin_ai.clone(),
                ),
                runners: runner_service,
                runner_pairing,
                runner_links,
                runner_mcp,
                machines,
                accounts,
                transfer,
                jobs,
                switches,
                environments,
            },
            plugins,
        });
        readiness_reader.bind(Arc::downgrade(&inner));
        onboarding_host.bind(Arc::downgrade(&inner));
        connections_host.bind(Arc::downgrade(&inner));
        workspace_transfer_hooks.bind(Arc::downgrade(&inner));
        memory_tool_host.bind(Arc::downgrade(&inner));
        Self { inner }
    }

    pub(crate) fn from_inner(inner: Arc<Inner>) -> Self {
        Self { inner }
    }

    /// Configured hosting settings for onboarding `hosting_choices`.
    #[must_use]
    pub fn hosting(&self) -> &crate::config::HostingConfig {
        &self.inner.core.hosting
    }

    /// Base public URL configured on this server.
    #[must_use]
    pub fn public_url(&self) -> &str {
        &self.inner.core.public_url
    }

    /// Whether this server is configured with a relay uplink domain.
    #[must_use]
    pub fn has_relay(&self) -> bool {
        self.inner.core.has_relay
    }

    /// Configured agent CLI account identifiers.
    #[must_use]
    pub fn agent_account_ids(&self) -> &[String] {
        &self.inner.agents.agent_account_ids
    }

    /// Re-evaluates onboarding readiness and broadcasts `onboarding_changed` when a step or
    /// stage transitioned. Safe no-op when the onboarding plugin is disabled or unbooted.
    pub async fn notify_onboarding_changed(&self) {
        let Some(plugin) = self
            .plugins()
            .plugin_as::<opensecond_plugin_onboarding::OnboardingPlugin>(
                opensecond_plugin_onboarding::ONBOARDING_PLUGIN_ID,
            )
        else {
            return;
        };
        if let Err(error) = plugin.notify_readiness_changed().await {
            tracing::debug!(%error, "onboarding readiness notification skipped");
        }
    }

    /// Guided engine setup's jobs.
    #[must_use]
    pub fn engine_setup(&self) -> &crate::services::engine_setup::EngineSetupService {
        &self.inner.runners.engine_setup
    }

    /// The owner's intake privacy policy: local-only chats, sources and rooms, and overrides.
    #[must_use]
    pub fn intake_privacy(&self) -> &crate::services::intake_privacy::IntakePrivacyService {
        &self.inner.chat.intake_privacy
    }

    /// How the built-in services run their model calls.
    #[must_use]
    pub fn builtin_ai(&self) -> &crate::services::builtin_ai::BuiltinAi {
        &self.inner.agents.builtin_ai
    }

    /// Ember Lite, with the sign-in the apps last forwarded (held in memory only).
    #[must_use]
    pub fn ember_lite(&self) -> &crate::services::ember_lite::EmberLite {
        &self.inner.agents.ember_lite
    }

    /// Sealed sessions through the relay: their registry, the device keys and tickets.
    #[must_use]
    pub fn sealed(&self) -> &crate::sealed::SealedState {
        &self.inner.auth.sealed
    }

    /// Microkernel plugin registry, hook bus, tool registry, and kernel event bus.
    #[must_use]
    pub fn plugins(&self) -> &PluginRegistry {
        &self.inner.plugins
    }

    /// The machine's identity, when the server has one (always, when it serves).
    #[must_use]
    pub fn machine(&self) -> Option<&Machine> {
        self.inner.auth.machine.as_deref()
    }

    /// The routes a pairing link names, best first.
    #[must_use]
    pub fn pairing_routes(&self) -> &[String] {
        &self.inner.auth.pairing_routes
    }

    /// The scheme a direct listener's requests come in with, which a probe's host is
    /// normalized against: the public URL's when it is `https` (the listener sits behind a TLS
    /// proxy), and `http` otherwise.
    #[must_use]
    pub fn direct_scheme(&self) -> Scheme {
        self.inner.auth.direct_scheme
    }

    /// The setup checklist the apps' onboarding walks.
    #[must_use]
    pub fn setup(&self) -> &SetupService {
        &self.inner.auth.setup
    }

    /// The model provider the agent runs on, as the owner saves it from the apps.
    #[must_use]
    pub fn agent_provider(&self) -> &AgentProviderService {
        &self.inner.agents.agent_provider
    }

    /// Provider instances on every device, and changes to a runner's.
    #[must_use]
    pub fn providers(&self) -> &crate::services::providers::ProviderService {
        &self.inner.agents.providers
    }

    /// Connections and Spaces (ADR 0046): the composite view, the Space bindings and the gate
    /// every connection-bound tool call goes through.
    #[must_use]
    pub fn connections(&self) -> Option<&crate::services::connections::ConnectionService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_connections::ConnectionsPlugin>(
                opensecond_plugin_connections::CONNECTIONS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_connections::ConnectionsPlugin::service)
    }

    /// Unified failover pools and failover history.
    #[must_use]
    pub fn pools(&self) -> &PoolService {
        &self.inner.agents.pools
    }

    /// Authoritative compute routing, hysteresis health, Space grants, Agent Brains, and swarm gating.
    #[must_use]
    pub fn compute(&self) -> &ComputeService {
        &self.inner.agents.compute
    }

    /// Idempotently migrates legacy picker/pin settings into compute policies, Space grants, and
    /// Agent Brains.
    ///
    /// # Errors
    ///
    /// [`DbError`](opensecond_db::DbError) when reading or writing compute tables fails.
    pub async fn migrate_compute(&self) -> Result<(), opensecond_db::DbError> {
        match self.inner.agents.compute.migrate_legacy().await {
            Ok(()) => Ok(()),
            Err(ComputeError::Database(err)) => Err(err),
            Err(other) => {
                tracing::warn!(error = %other, "compute legacy migration reported non-fatal error");
                Ok(())
            }
        }
    }

    /// Seeds the `"server-claude"` failover pool from configured agent accounts and loads all
    /// stored pools into live cooldown tracking.
    ///
    /// # Errors
    ///
    /// [`DbError`](opensecond_db::DbError) when reading preferences or stored pools fails.
    pub async fn seed_pools(&self) -> Result<(), opensecond_db::DbError> {
        self.inner
            .agents
            .pools
            .seed_from_agent_accounts(&self.inner.agents.agent_account_ids)
            .await
    }

    /// Agents, approvers and trusted requesters, as the owner configures them.
    #[must_use]
    pub fn agents(&self) -> &AgentService {
        &self.inner.agents.agents
    }

    /// Configured agents' conversations in their channels: inbound messages, their answers
    /// and the threads they read.
    #[must_use]
    pub fn agent_conversations(&self) -> &AgentConversations {
        &self.inner.agents.agent_conversations
    }

    /// Approval requests: asked for, routed, decided, used and expired.
    #[must_use]
    pub fn approvals(&self) -> &ApprovalService {
        &self.inner.agents.approvals
    }

    /// The assistant's workers and ultra runs.
    #[must_use]
    pub fn workers(&self) -> &WorkerService {
        &self.inner.execution.workers
    }

    /// The unified SHA-256 execution token registry.
    #[must_use]
    pub fn execution_tokens(&self) -> &ExecutionTokenRegistry {
        &self.inner.execution.execution_tokens
    }

    /// The thin execution gate adapter enforcing kill-switch, mandatory fence, and revocation.
    #[must_use]
    pub fn execution_gate(&self) -> &ExecutionGateService {
        &self.inner.execution.execution_gate
    }

    /// The USD LLM execution and delegation budget ledger service.
    #[must_use]
    pub fn budget_ledger(&self) -> &crate::services::budget_ledger::BudgetLedgerService {
        &self.inner.execution.budget_ledger
    }

    /// The formal 8-state Thread delegation engine service.
    #[must_use]
    pub fn delegation(&self) -> &crate::services::delegation::DelegationService {
        &self.inner.threads.delegation
    }

    /// The kernel-scoped `PluginEvent` publisher (`plugin_id = "kernel"`).
    #[must_use]
    pub fn kernel_events(&self) -> &opensecond_plugin_sdk::KernelEventPublisher {
        &self.inner.core.kernel_events
    }

    /// The guard rails: the owner's OKs, outward steps, Go ahead cards, the ask guard and the
    /// cards' Send it.
    #[must_use]
    pub fn guard(&self) -> &Guard {
        &self.inner.agents.guard
    }

    /// The facts: the context folder, when the Memory plugin is registered.
    #[must_use]
    pub fn facts(&self) -> Option<&FactService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_memory::MemoryPlugin>(
                opensecond_plugin_memory::MEMORY_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_memory::MemoryPlugin::facts)
    }

    /// The quick notes and the diary, when the Notes plugin is registered.
    #[must_use]
    pub fn notes(&self) -> Option<&NoteService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_notes::NotesPlugin>(
                opensecond_plugin_notes::NOTES_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_notes::NotesPlugin::service)
    }

    /// The corrections, standing rules, trial rules and the chat log, when the Memory plugin is
    /// registered.
    #[must_use]
    pub fn learning(&self) -> Option<&LearningService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_memory::MemoryPlugin>(
                opensecond_plugin_memory::MEMORY_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_memory::MemoryPlugin::learning)
    }

    /// Recall: the search over everything said, when the Memory plugin is registered.
    #[must_use]
    pub fn recall(&self) -> Option<&opensecond_plugin_memory::RecallService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_memory::MemoryPlugin>(
                opensecond_plugin_memory::MEMORY_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_memory::MemoryPlugin::recall)
    }

    /// The nightly memory review, when the Briefings plugin is registered.
    #[must_use]
    pub fn nightly(&self) -> Option<&crate::services::nightly::NightlyService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_briefings::BriefingsPlugin>(
                opensecond_plugin_briefings::BRIEFINGS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_briefings::BriefingsPlugin::nightly)
    }

    /// The assistant's running awareness (its open loops and notes).
    #[must_use]
    pub fn context(&self) -> &ContextService {
        &self.inner.threads.context
    }

    /// Device sessions.
    #[must_use]
    pub fn auth(&self) -> &AuthService {
        &self.inner.auth.auth
    }

    /// Pairing codes.
    #[must_use]
    pub fn pairing(&self) -> &PairingService {
        &self.inner.auth.pairing
    }

    /// The app's state for a room.
    #[must_use]
    pub fn state(&self) -> &StateService {
        &self.inner.chat.state
    }

    /// Epoch and response-cache coordinator backing `GET /api/state`.
    #[must_use]
    pub fn state_versioner(&self) -> &crate::services::state_version::StateVersioner {
        self.inner.chat.state.versioner()
    }

    /// Saying something, and the assistant's turns.
    #[must_use]
    pub fn talk(&self) -> &TalkService {
        &self.inner.chat.talk
    }

    /// Coding threads and the ones the assistant follows.
    #[must_use]
    pub fn threads(&self) -> &ThreadService {
        &self.inner.threads.threads
    }

    /// What the assistant is doing in each room.
    #[must_use]
    pub fn live(&self) -> &LiveHub {
        &self.inner.chat.live
    }

    /// Which rooms are on screen.
    #[must_use]
    pub fn presence(&self) -> &Presence {
        &self.inner.chat.presence
    }

    /// The phones' push addresses, and pushing to them.
    #[must_use]
    pub fn push(&self) -> &PushService {
        &self.inner.chat.push
    }

    /// The live activities on the iPhones' lock screens.
    #[must_use]
    pub fn live_activities(&self) -> &LiveActivityService {
        &self.inner.chat.live_activities
    }

    /// One-time secret links.
    #[must_use]
    pub fn secret_links(&self) -> &SecretLinkService {
        &self.inner.auth.secret_links
    }

    /// Report mode's notes of requests without a session.
    #[must_use]
    pub fn report_log(&self) -> &ReportLog {
        &self.inner.auth.report_log
    }

    /// What the app shows and hides.
    #[must_use]
    pub fn display(&self) -> &DisplayService {
        &self.inner.chat.display
    }

    /// The theme choice, when the Theme plugin is registered.
    #[must_use]
    pub fn theme(&self) -> Option<&ThemeService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_theme::ThemePlugin>(
                opensecond_plugin_theme::THEME_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_theme::ThemePlugin::service)
    }

    /// The waitlists kept on this server.
    #[must_use]
    pub fn waitlist(&self) -> &crate::services::waitlist::WaitlistService {
        &self.inner.agents.waitlist
    }

    /// What the owner calls their ember.
    #[must_use]
    pub fn ember_name(&self) -> &EmberNameService {
        &self.inner.agents.ember_name
    }

    /// The server's agent permission mode and effective CLI flags.
    #[must_use]
    pub fn agent_permissions(&self) -> &AgentPermissionsService {
        &self.inner.agents.agent_permissions
    }

    /// The ember's model: the default and each room's.
    #[must_use]
    pub fn ember_models(&self) -> &crate::services::ember_model::EmberModels {
        &self.inner.agents.ember_models
    }

    /// Execution targets for rooms (`Server` vs runner huts).
    #[must_use]
    pub fn room_targets(&self) -> &crate::services::room_target::RoomTargetService {
        &self.inner.chat.room_targets
    }

    /// Per-room notification preferences and live SSE change events.
    #[must_use]
    pub fn room_notifications(
        &self,
    ) -> &crate::services::room_notifications::RoomNotificationService {
        &self.inner.chat.room_notifications
    }

    /// Per-room conversation context window usage, visibility preference, and SSE updates.
    #[must_use]
    pub fn room_context(&self) -> &crate::services::room_context::RoomContextService {
        &self.inner.chat.room_context
    }

    /// Pages of a room's chat.
    #[must_use]
    pub fn history(&self) -> &HistoryService {
        &self.inner.chat.history
    }

    /// The rooms' messages.
    #[must_use]
    pub fn messages(&self) -> &MessageStore {
        &self.inner.chat.messages
    }

    /// The answers' tool traces.
    #[must_use]
    pub fn message_traces(&self) -> &MessageTraceStore {
        &self.inner.chat.message_traces
    }

    /// The rooms' pinned messages.
    #[must_use]
    pub fn pinned_messages(&self) -> &PinnedMessageStore {
        &self.inner.chat.pinned_messages
    }

    /// The chat's files.
    #[must_use]
    pub fn uploads(&self) -> &UploadService {
        &self.inner.chat.uploads
    }

    /// How late the runtime is, and the work that held it.
    #[must_use]
    pub fn lag(&self) -> &LoopMonitor {
        &self.inner.core.lag
    }

    /// What time it is.
    #[must_use]
    pub fn clock(&self) -> &dyn Clock {
        self.inner.core.clock.as_ref()
    }

    /// What happens to a request that needs a session and has none.
    #[must_use]
    pub fn auth_mode(&self) -> AuthMode {
        self.inner.auth.auth_mode
    }

    /// The owner's Mac, through its helper, when the Hands plugin is registered.
    #[must_use]
    pub fn mac(&self) -> Option<&MacService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_hands::HandsPlugin>(
                opensecond_plugin_hands::HANDS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_hands::HandsPlugin::mac)
    }

    /// The server's backups.
    #[must_use]
    pub fn backups(&self) -> &BackupService {
        &self.inner.core.backups
    }

    /// Live-screen session, single-use token, and `Selkies` signaling service, when enabled.
    #[must_use]
    pub fn live_screen(&self) -> Option<&crate::services::live_screen::LiveScreenService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_screen::ScreenPlugin>(
                opensecond_plugin_screen::SCREEN_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_screen::ScreenPlugin::service)
    }

    /// The newest builds of the app.
    #[must_use]
    pub fn builds(&self) -> &BuildService {
        &self.inner.core.builds
    }

    /// The activity log.
    #[must_use]
    pub fn activity(&self) -> &ActivityLog {
        &self.inner.core.activity
    }

    /// The person's plan: goals, the Focus list, open loops, the concern, background jobs.
    #[must_use]
    pub fn plan(&self) -> &PlanService {
        &self.inner.threads.plan
    }

    /// The tasks, their projects and areas.
    #[must_use]
    pub fn tasks(&self) -> &TaskService {
        &self.inner.threads.tasks
    }

    /// The Scheduled page.
    #[must_use]
    pub fn scheduled(&self) -> &ScheduledService {
        &self.inner.threads.scheduled
    }

    /// The key programs on this machine use to hand the assistant a job.
    #[must_use]
    pub fn program_key(&self) -> Option<&str> {
        self.inner.auth.program_key.as_deref()
    }

    /// The rooms as the assistant sees them: finding one, handing something to another.
    #[must_use]
    pub fn rooms(&self) -> &RoomsService {
        &self.inner.chat.rooms
    }

    /// The routines and quiet hours, when the Routines plugin is registered.
    #[must_use]
    pub fn routines(&self) -> Option<&RoutineService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_routines::RoutinesPlugin>(
                opensecond_plugin_routines::ROUTINES_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_routines::RoutinesPlugin::service)
    }

    /// The wake rule: the switch, check-ins, watches and events.
    #[must_use]
    pub fn wake(&self) -> &WakeService {
        &self.inner.threads.wake
    }

    /// Meeting prep: a task to prepare the owner before each meeting, when the Briefings plugin
    /// is registered.
    #[must_use]
    pub fn meeting_prep(&self) -> Option<&crate::services::meeting_prep::MeetingPrep> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_briefings::BriefingsPlugin>(
                opensecond_plugin_briefings::BRIEFINGS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_briefings::BriefingsPlugin::meeting_prep)
    }

    /// The runners' sessions.
    #[must_use]
    pub fn runners(&self) -> &RunnerService {
        &self.inner.runners.runners
    }

    /// Pairing runners at run time, and the list of every runner the server knows.
    #[must_use]
    pub fn runner_pairing(&self) -> &RunnerPairingService {
        &self.inner.runners.runner_pairing
    }

    /// The runners' own connections to the server, for runners it can't call.
    #[must_use]
    pub fn runner_links(&self) -> &RunnerLinks {
        &self.inner.runners.runner_links
    }

    /// Runs room turns on pinned runner huts.
    #[must_use]
    pub fn huts(&self) -> &Arc<crate::services::hut_turns::HutAssistant> {
        &self.inner.execution.huts
    }

    /// The runner machines' samples and states.
    #[must_use]
    pub fn machines(&self) -> &MachineService {
        &self.inner.runners.machines
    }

    /// The assistant's accounts.
    #[must_use]
    pub fn accounts(&self) -> &AccountService {
        &self.inner.runners.accounts
    }

    /// Files to and from the runners' machines.
    #[must_use]
    pub fn transfer(&self) -> &TransferService {
        &self.inner.runners.transfer
    }

    /// The assistant's workers, as the sessions `w-<task>` show them.
    #[must_use]
    pub fn worker_sessions(&self) -> &dyn WorkerSessions {
        self.inner.execution.worker_sessions.as_ref()
    }

    /// Slack-style task threads, branching, session promotion, and steering.
    #[must_use]
    pub fn task_threads(&self) -> &TaskThreadService {
        &self.inner.threads.task_threads
    }

    /// Canonical unified Thread HTTP service (`/api/threads/*`).
    #[must_use]
    pub fn canonical_threads(&self) -> crate::services::canonical_threads::CanonicalThreadService {
        crate::services::canonical_threads::CanonicalThreadService::new(self.clone())
    }

    /// The tasks the assistant proposed in the chat: starting and setting them aside.
    #[must_use]
    pub fn proposals(&self) -> &crate::services::proposals::ProposalService {
        &self.inner.threads.proposals
    }

    /// Node cards, sideways links, permissioned node reads, context assembly, and roll-ups.
    #[must_use]
    pub fn nodes(&self) -> &NodeService {
        &self.inner.threads.nodes
    }

    /// Multi-agent turns between the Agents of a Scope, and the Scopes' rosters (ADR 0045).
    #[must_use]
    pub fn agent_turns(&self) -> &crate::services::agent_turns::AgentTurns {
        &self.inner.agents.agent_turns
    }

    /// What the Scope routes do: Channels, rosters, stars and external connections.
    #[must_use]
    pub fn scope_routes(&self) -> crate::services::scopes::ScopeRoutes {
        crate::services::scopes::ScopeRoutes::new(
            self.inner.agents.agent_turns.clone(),
            self.rooms().store().clone(),
            Arc::clone(&self.inner.core.clock),
        )
    }

    /// The MCP servers and skills switches.
    #[must_use]
    pub fn switches(&self) -> &SwitchService {
        &self.inner.runners.switches
    }

    /// The Environments page.
    #[must_use]
    pub fn environments(&self) -> &EnvironmentService {
        &self.inner.runners.environments
    }

    /// The background jobs on the runners' machines.
    #[must_use]
    pub fn jobs(&self) -> &JobService {
        &self.inner.runners.jobs
    }

    /// The assistant's own background tasks.
    #[must_use]
    pub fn assistant_tasks(&self) -> &dyn AssistantTasks {
        self.inner.execution.assistant_tasks.as_ref()
    }

    /// Whether tasks carry plans (`--task-plans`): their fields, the plan tools and the
    /// briefs' words about them are there only then.
    #[must_use]
    pub fn task_plans(&self) -> bool {
        self.inner.threads.task_plans
    }

    /// The file of MCP servers the runners' sessions get too, when one is set.
    #[must_use]
    pub fn runner_mcp(&self) -> Option<&Path> {
        self.inner.runners.runner_mcp.as_deref()
    }

    /// The URL of the server's MCP endpoint at `path`, as this machine's agent sessions reach
    /// it.
    #[must_use]
    pub fn mcp_url(&self, path: &str) -> String {
        format!("{}{path}", self.inner.core.local_url)
    }

    /// The owner's calendar and reminders, when the Calendar plugin is registered.
    #[must_use]
    pub fn calendar(&self) -> Option<&CalendarService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_calendar::CalendarPlugin>(
                opensecond_plugin_calendar::CALENDAR_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_calendar::CalendarPlugin::service)
    }

    /// Recorded and shared calls, and their transcripts, when the Calls plugin is registered.
    #[must_use]
    pub fn calls(&self) -> Option<&CallService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_calls::CallsPlugin>(
                opensecond_plugin_calls::CALLS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_calls::CallsPlugin::calls)
    }

    /// Calls being recorded: their live transcript and copilot, when the Calls plugin is
    /// registered.
    #[must_use]
    pub fn live_calls(&self) -> Option<&LiveCallService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_calls::CallsPlugin>(
                opensecond_plugin_calls::CALLS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_calls::CallsPlugin::live_calls)
    }

    /// Voice calls and dictation, when the Voice plugin is registered.
    #[must_use]
    pub fn voice(&self) -> Option<&VoiceService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_voice::VoicePlugin>(
                opensecond_plugin_voice::VOICE_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_voice::VoicePlugin::service)
    }

    /// The owner's health and screen time, when the Health plugin is registered.
    #[must_use]
    pub fn health_data(&self) -> Option<&HealthDataService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_health::HealthPlugin>(
                opensecond_plugin_health::HEALTH_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_health::HealthPlugin::data_service)
    }

    /// The owner's messages from outside the app, and the assistant's own WhatsApp number, when
    /// the Messaging plugin is registered.
    #[must_use]
    pub fn messaging(&self) -> Option<&Messaging> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_messaging::MessagingPlugin>(
                opensecond_plugin_messaging::MESSAGING_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_messaging::MessagingPlugin::service)
    }

    /// The browser the assistant drives, when the Hands plugin is registered.
    #[must_use]
    pub fn browser(&self) -> Option<&BrowserService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_hands::HandsPlugin>(
                opensecond_plugin_hands::HANDS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_hands::HandsPlugin::browser)
    }

    /// The assistant's Mac tools, through the Mac helper, when the Hands plugin is registered.
    #[must_use]
    pub fn hands(&self) -> Option<&HandsService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_hands::HandsPlugin>(
                opensecond_plugin_hands::HANDS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_hands::HandsPlugin::hands)
    }

    /// The owner's Chrome profiles with the browser extension, when the Hands plugin is
    /// registered.
    #[must_use]
    pub fn chrome(&self) -> Option<&ChromeService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_hands::HandsPlugin>(
                opensecond_plugin_hands::HANDS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_hands::HandsPlugin::chrome)
    }

    /// Family members' rooms, theme and phones, when the Family plugin is registered.
    #[must_use]
    pub fn family(&self) -> Option<&FamilyService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_family::FamilyPlugin>(
                opensecond_plugin_family::FAMILY_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_family::FamilyPlugin::service)
    }

    /// The off-the-record room, when the Dark plugin is registered.
    #[must_use]
    pub fn dark(&self) -> Option<&DarkService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_dark::DarkPlugin>(opensecond_plugin_dark::DARK_PLUGIN_ID)
            .and_then(opensecond_plugin_dark::DarkPlugin::service)
    }

    /// Cancelled when the server starts shutting down, so long-lived responses (live streams)
    /// can end instead of holding the shutdown up.
    #[must_use]
    pub fn stopping(&self) -> &CancellationToken {
        &self.inner.core.stopping
    }
}

/// What [`runner_area`] builds the runners' services from.
struct RunnerInputs<'a> {
    db: &'a Database,
    activity: &'a ActivityLog,
    clock: &'a Arc<dyn Clock>,
    random: &'a Arc<dyn RandomSource>,
    threads: &'a ThreadService,
    uploads: PathBuf,
    home: Option<PathBuf>,
    private: crate::services::private::PrivatePaths,
    runners: Arc<dyn RunnerApi>,
    assistant_tasks: &'a Arc<dyn AssistantTasks>,
    tasks: &'a TaskService,
    /// The configured addresses a new runner is given, best first.
    advertised: Vec<String>,
    /// The server's own address, its links' base.
    own: String,
}

/// The runners' services, wired together.
struct RunnerArea {
    transfer: TransferService,
    runner_service: RunnerService,
    runner_pairing: RunnerPairingService,
    runner_links: RunnerLinks,
    machines: MachineService,
    jobs: JobService,
    accounts: AccountService,
    switches: SwitchService,
    environments: EnvironmentService,
}

/// Each runner's name in words, by its machine id, for the Tasks list's hut filter.
fn hut_names(runners: &RunnerService) -> std::collections::BTreeMap<String, String> {
    runners
        .machines()
        .into_iter()
        .map(|m| {
            let place = runners.place(&m);
            (m, place)
        })
        .collect()
}

/// The runners' services: their sessions, machines, accounts, files, jobs, switches and the
/// Environments page.
fn runner_area(inputs: RunnerInputs<'_>) -> RunnerArea {
    let RunnerInputs {
        db,
        activity,
        clock,
        random,
        threads,
        uploads,
        home,
        private,
        runners: configured,
        assistant_tasks,
        tasks,
        advertised,
        own,
    } = inputs;
    let paired = PairedRunners::new(db.paired_runners());
    let (runners, runner_links) = linked_runners(&configured, &paired);
    let runner_pairing = RunnerPairingService::new(RunnerPairingParts {
        paired,
        configured,
        links: runner_links.clone(),
        clock: Arc::clone(clock),
        random: Arc::clone(random),
        advertised,
        own,
    });
    let transfer = TransferService::new(TransferParts {
        api: Arc::clone(&runners),
        pulls: db.pulls(),
        activity: activity.clone(),
        roots: Roots {
            uploads,
            home,
            private,
        },
        clock: Arc::clone(clock),
        random: Arc::clone(random),
    });
    let runner_service = RunnerService::new(RunnerParts {
        api: runners,
        threads: threads.clone(),
        store: db.threads(),
        usage: db.usage(),
        activity: activity.clone(),
        transfer: transfer.clone(),
        clock: Arc::clone(clock),
        tasks: tasks.clone(),
    });
    tasks.name_huts(hut_names(&runner_service));
    let machines = MachineService::new(
        db.machines(),
        db.threads(),
        db.usage(),
        runner_service.clone(),
        Arc::clone(clock),
    );
    let jobs = JobService::new(runner_service.clone(), activity.clone(), Arc::clone(clock));
    let accounts = AccountService::new(
        db.usage(),
        runner_service.clone(),
        activity.clone(),
        Arc::clone(clock),
    )
    .with_rooms(db.rooms());
    let switches = SwitchService::new(SwitchParts {
        settings: db.settings(),
        runners: runner_service.clone(),
        threads: threads.clone(),
        accounts: accounts.clone(),
        session: Arc::clone(assistant_tasks),
        activity: activity.clone(),
        clock: Arc::clone(clock),
    });
    let environments = EnvironmentService::new(
        runner_service.clone(),
        threads.clone(),
        db.threads(),
        accounts.clone(),
        Arc::clone(clock),
    );
    RunnerArea {
        transfer,
        runner_service,
        runner_pairing,
        runner_links,
        machines,
        jobs,
        accounts,
        switches,
        environments,
    }
}

/// Every runner, configured or paired, reached over its own connection while it has one and at
/// its address otherwise, and the registry of those connections.
fn linked_runners(
    configured: &Arc<dyn RunnerApi>,
    paired: &PairedRunners,
) -> (Arc<dyn RunnerApi>, RunnerLinks) {
    let paired_api: Arc<dyn RunnerApi> = match crate::http::shared_client() {
        Ok(client) => Arc::new(HttpRunners::over(client, Arc::new(paired.clone()))),
        Err(error) => {
            tracing::error!(error = %crate::error::chain(&error), "paired runners can't be reached");
            Arc::new(NoRunners)
        }
    };
    let registry = Arc::new(RunnerRegistry::new(Arc::clone(configured), paired_api));
    let links = RunnerLinks::new();
    (Arc::new(LinkedRunners::new(registry, links.clone())), links)
}

/// What the browser is wired from.
struct BrowserWiring {
    engine: Arc<dyn BrowserEngine>,
    live_view: Option<String>,
    desk: Option<Arc<dyn TaskDesk>>,
    gate: Option<Arc<dyn StepGate>>,
    guard: Guard,
    home: Option<PathBuf>,
    secrets_dir: PathBuf,
    extension_zip: Option<PathBuf>,
    chrome_url: String,
    mac: Arc<dyn MacHelper>,
    chrome_discoverer: Option<Arc<dyn ChromeProfileDiscoverer>>,
}

/// The data folder: the database's.
fn data_dir_of(db: &Database) -> PathBuf {
    let dir = db
        .path()
        .parent()
        .map_or_else(PathBuf::new, Path::to_path_buf);
    std::path::absolute(&dir).unwrap_or(dir)
}

/// The browser and the owner's Chrome profiles, over `kit` (its desk and gate replaced by the
/// wiring's).
fn browser_service(
    db: &Database,
    wiring: BrowserWiring,
    mut kit: Kit,
    random: &Arc<dyn RandomSource>,
) -> (BrowserService, Kit) {
    let (desk, gate): (Arc<dyn TaskDesk>, Arc<dyn StepGate>) = match wiring.desk {
        Some(desk) => {
            let gate = wiring.gate.unwrap_or_else(|| {
                Arc::new(CardGate::new(Arc::clone(&desk), Arc::clone(&kit.clock)))
            });
            (desk, gate)
        }
        None => (
            Arc::new(GuardDesk(wiring.guard.clone())),
            wiring
                .gate
                .unwrap_or_else(|| Arc::new(GuardGate(wiring.guard))),
        ),
    };
    kit.desk = desk;
    kit.gate = gate;
    let discoverer = wiring
        .chrome_discoverer
        .unwrap_or_else(|| Arc::new(LocalChromeDiscoverer::new(wiring.home.clone())));
    let chrome = crate::services::chrome::build_chrome_service(
        crate::services::chrome::KernelChromeParams {
            store: db.chrome(),
            kit: kit.clone(),
            random: Arc::clone(random),
            base_url: wiring.chrome_url.trim_end_matches('/').to_owned(),
            extension_zip: wiring.extension_zip,
            mac: wiring.mac,
            discoverer,
        },
    );
    let browser = crate::services::browser::build_browser_service(
        wiring.engine,
        kit.clone(),
        db.settings(),
        Places {
            home: wiring.home,
            data_dir: data_dir_of(db),
            secrets_dir: wiring.secrets_dir,
        },
        wiring.live_view,
        chrome,
    );
    (browser, kit)
}

/// What the side apps are built from, besides the database, clock and theme.
struct SideParts {
    dark: DarkModels,
    family_directory: Arc<dyn FamilyDirectory>,
    room_reminders: Arc<dyn RoomReminders>,
}

/// The side apps: the off-the-record room (kept beside the database) and family
/// members' rooms.
fn side_apps(
    db: &Database,
    clock: &Arc<dyn Clock>,
    stopping: &CancellationToken,
    theme: &ThemeService,
    parts: SideParts,
    dark_plugin: Option<&opensecond_plugin_dark::DarkPlugin>,
) -> (DarkService, FamilyService) {
    let folder = db.path().parent().unwrap_or_else(|| Path::new(""));
    let dark = crate::services::dark::build_dark_service(
        folder,
        Arc::clone(clock),
        parts.dark,
        stopping.clone(),
        dark_plugin,
    );
    let family = crate::services::family::build_family_service(
        db.family(),
        Arc::clone(clock),
        parts.family_directory,
        parts.room_reminders,
        theme.clone(),
    );
    (dark, family)
}

/// The whole HTTP app: every route, behind the middleware every request goes through.
///
/// From the outside in: secrets in headers are kept out of logs; each request gets an id
/// (the client's `x-request-id` when it is at most 64 visible ASCII characters, else a new
/// UUID) that its log span carries and its response echoes; each response is logged with its
/// status and latency; a panicking handler answers 500; a body over 16 KiB is gzipped for a
/// client that takes it; a request that takes longer than `request_timeout` answers 503 (an
/// upload or a backup excepted); and every poll of a handler that holds a worker 50 ms or more
/// is noted for `GET /api/loop`.
pub fn router(state: AppState, request_timeout: Duration) -> Router {
    let routes = routes::router_for(&state);
    with_middleware(routes, state, request_timeout)
}

/// The scheme of a direct listener whose links point at `public_url` ([`AppState::direct_scheme`]).
fn direct_scheme(public_url: &str) -> Scheme {
    match url::Url::parse(public_url) {
        Ok(url) if url.scheme() == "https" => Scheme::Https,
        _ => Scheme::Http,
    }
}

fn with_middleware(routes: Router<AppState>, state: AppState, request_timeout: Duration) -> Router {
    let middleware = ServiceBuilder::new()
        .layer(SetSensitiveRequestHeadersLayer::new([
            header::AUTHORIZATION,
            header::COOKIE,
            HeaderName::from_static(opensecond_api::provisioning::PROVIDER_API_TOKEN_HEADER),
        ]))
        .layer(axum::middleware::map_request(drop_unusable_request_id))
        .layer(SetRequestIdLayer::new(REQUEST_ID, MakeRequestUuid))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(request_span)
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(PropagateRequestIdLayer::new(REQUEST_ID))
        .layer(CatchPanicLayer::custom(panicked))
        .layer(CompressionLayer::new().compress_when(compress_when()))
        .layer(axum::middleware::from_fn_with_state(
            request_timeout,
            time_limit,
        ));
    routes
        .layer(axum::middleware::from_fn_with_state(state.clone(), measure))
        .layer(middleware)
        .with_state(state)
}

/// When to gzip an answer: when the client takes gzip and the body is [big enough](COMPRESS_FROM).
/// tower-http's default predicate also leaves out images, gRPC and event streams, so the live
/// stream is never held back to be compressed; and a body that is gzip already (the backup) is
/// not gzipped twice.
fn compress_when() -> impl Predicate {
    DefaultPredicate::new()
        .and(SizeAbove::new(COMPRESS_FROM))
        .and(NotForContentType::const_new("application/gzip"))
        .and(NotForContentType::const_new("application/octet-stream"))
}

/// Connects every broadcast hub and in-memory state holder to the shared `StateVersioner`.
#[expect(
    clippy::too_many_arguments,
    reason = "centralizes all StateVersioner bindings in one explicit wiring site"
)]
fn wire_state_versioner(
    versioner: &crate::services::state_version::StateVersioner,
    live: &LiveHub,
    rooms: &RoomsService,
    approvals: &ApprovalService,
    room_notifications: &crate::services::room_notifications::RoomNotificationService,
    room_context: &crate::services::room_context::RoomContextService,
    tasks: &TaskService,
    plan: &PlanService,
    plugins: &PluginRegistry,
    threads: &ThreadService,
    runners: &RunnerService,
    runner_links: &RunnerLinks,
    workers: &WorkerService,
    cloud_vm: &crate::services::cloud_vm::CloudVmService,
    live_screen: &crate::services::live_screen::LiveScreenService,
) {
    live.use_versioner(versioner.clone());
    rooms.events().use_versioner(versioner.clone());
    approvals.events().use_versioner(versioner.clone());
    room_notifications.events().use_versioner(versioner.clone());
    room_context.events().use_versioner(versioner.clone());
    tasks.use_versioner(versioner.clone());
    plan.use_versioner(versioner.clone());
    plugins.events().use_versioner(versioner.clone());
    threads.use_versioner(versioner.clone());
    runners.use_versioner(versioner.clone());
    runner_links.use_versioner(versioner.clone());
    workers.use_versioner(versioner.clone());
    cloud_vm.use_state_notifier(crate::services::cloud_vm::cloud_vm_state_notifier(
        versioner.clone(),
    ));
    live_screen.use_state_notifier(crate::services::live_screen::live_screen_state_notifier(
        versioner.clone(),
    ));
}

/// Drops a client's request id that is too long or not plain visible ASCII, so the server
/// makes its own: the id is logged and echoed, and a client should not choose what goes into
/// the logs.
async fn drop_unusable_request_id<B>(mut request: Request<B>) -> Request<B> {
    let usable = request.headers().get(REQUEST_ID).is_none_or(|id| {
        let id = id.as_bytes();
        !id.is_empty() && id.len() <= REQUEST_ID_LIMIT && id.iter().all(u8::is_ascii_graphic)
    });
    if !usable {
        request.headers_mut().remove(REQUEST_ID);
    }
    request
}

/// The span every request's log lines belong to. It names the route that matched (`/s/{token}`),
/// never the path as sent: a path can carry a credential (a one-time link's token), and the
/// logs are not a place for one. A path no route matched is logged with its ids and keys
/// masked ([`masked_path`]).
fn request_span<B>(request: &Request<B>) -> tracing::Span {
    let id = request
        .headers()
        .get(REQUEST_ID)
        .and_then(|id| id.to_str().ok())
        .unwrap_or("-");
    tracing::info_span!(
        "request",
        method = %request.method(),
        path = %logged_path(request),
        id,
    )
}

/// The path a request's log lines name: the matched route's template, else the masked path.
fn logged_path<B>(request: &Request<B>) -> String {
    request.extensions().get::<MatchedPath>().map_or_else(
        || masked_path(request.uri().path()),
        |matched| matched.as_str().to_owned(),
    )
}

/// The answer to a handler's panic, which is logged here.
#[expect(
    clippy::needless_pass_by_value,
    reason = "CatchPanicLayer hands the panic over by value"
)]
fn panicked(panic: Box<dyn std::any::Any + Send + 'static>) -> Response {
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(not a string)");
    tracing::error!(panic = message, "request handler panicked");
    ApiError::Internal.into_response()
}

/// Answers 503 for a request that takes longer than `limit`. An upload is let run: a phone's
/// video takes minutes to arrive, and an upload that stops arriving is given up on by the
/// uploads service itself ([`crate::services::uploads::IDLE`]). So are a worker's endpoint and
/// its gate, and the few routes that wait on something slow by design ([`routes::takes_long`]:
/// a call's audio, a transcription).
async fn time_limit(State(limit): State<Duration>, request: Request<Body>, next: Next) -> Response {
    // An upload reads its body as it comes, and a backup copies the database before its
    // first byte: both take as long as the data does, so neither has the time limit. A worker's
    // tools wait by design (`ultra_wait` for its lanes, `task_ask` for the ask guard's judge),
    // and the gate asks the owner before it answers; each bounds its own wait.
    let path = request.uri().path();
    let unlimited = (request.method() == Method::POST
        && [
            paths::UPLOADS,
            paths::MCP_WORKER,
            paths::ULTRA_GATE,
            paths::WORKSPACE_EXPORT,
            paths::WORKSPACE_RESTORE,
        ]
        .contains(&path))
        || (request.method() == Method::GET && path == paths::BACKUP);
    if unlimited {
        return next.run(request).await;
    }
    if request.method() == Method::POST && routes::takes_long(request.uri().path()) {
        return next.run(request).await;
    }
    tokio::time::timeout(limit, next.run(request))
        .await
        .unwrap_or_else(|_| ApiError::Timeout.into_response())
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::StatusCode;
    use axum::routing::get;
    use http_body_util::BodyExt as _;
    use opensecond_db::DatabaseUrl;
    use serde_json::{Value, json};
    use tower::ServiceExt as _;

    use super::*;

    /// The middleware around two misbehaving routes.
    async fn misbehaving(dir: &tempfile::TempDir) -> Router {
        let url: DatabaseUrl = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let state = AppState::new(&db, Dependencies::default(), AuthMode::Enforce);
        #[expect(
            clippy::disallowed_methods,
            reason = "test-only routes that misbehave on purpose; they are not part of the API"
        )]
        let routes = Router::new()
            .route(
                "/slow",
                get(|| async { tokio::time::sleep(Duration::from_secs(60)).await }),
            )
            .route("/panic", get(|| async { panic!("a handler bug") }))
            .route(
                paths::MCP_WORKER,
                axum::routing::post(|| async {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    "ok"
                }),
            )
            .route(
                paths::ULTRA_GATE,
                axum::routing::post(|| async {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    "ok"
                }),
            );
        with_middleware(routes, state, Duration::from_secs(1))
    }

    async fn answer(app: Router, path: &str) -> (StatusCode, Value) {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn a_slow_request_is_answered_with_503() {
        let dir = tempfile::tempdir().unwrap();
        let app = misbehaving(&dir).await;
        // Paused only now: opening the database waits on real I/O.
        tokio::time::pause();
        let (status, body) = answer(app, "/slow").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            body,
            json!({ "error": "The server took too long to answer. Try again." })
        );
    }

    #[tokio::test]
    async fn a_worker_s_endpoint_and_its_gate_have_no_time_limit() {
        let dir = tempfile::tempdir().unwrap();
        let app = misbehaving(&dir).await;
        tokio::time::pause();
        for path in [paths::MCP_WORKER, paths::ULTRA_GATE] {
            let request = Request::post(path).body(Body::empty()).unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
    }

    #[tokio::test]
    async fn a_panicking_handler_is_answered_with_500() {
        let dir = tempfile::tempdir().unwrap();
        let (status, body) = answer(misbehaving(&dir).await, "/panic").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            body,
            json!({ "error": "Something went wrong on the server." })
        );
    }
}
