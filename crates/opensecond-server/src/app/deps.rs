//! Swappable external dependencies used to construct [`super::AppState`].

use std::path::PathBuf;
use std::sync::Arc;

use opensecond_core::{Clock, OsRandom, RandomSource, SystemClock};

use crate::identity::Machine;
use crate::services::agent_provider::bridge::BridgeAccess;
use crate::services::agent_provider::{ClaudeCliProbe, NoClaudeProbe, NoProviderApi, ProviderApi};
use crate::services::agents::slack::{AgentSlack, NoAgentSlack};
use crate::services::approvals::channels::ApprovalDeps;
use crate::services::browser::desk::{StepGate, TaskDesk};
use crate::services::browser::engine::{BrowserEngine, NoBrowser};
use crate::services::chrome::ChromeProfileDiscoverer;
use crate::services::coding_app::{CodingThreadApp, NoCodingApp};
use crate::services::dark::DarkModels;
use crate::services::family::{FamilyDirectory, NoFamily, NoReminders, RoomReminders};
use crate::services::guard::{GuardConfig, Judge, NoJudge, RepoRemotes};
use crate::services::messaging::MessagingDeps;
use crate::services::personal::PersonalDependencies;
use crate::services::push::PushSenders;
use crate::services::recall::{Embedder, NoEmbedder, RecallReranker};
use crate::services::runner_api::{NoRunners, RunnerApi};
use crate::services::scheduled::ScheduleSource;
use crate::services::talk::{Assistant, Silent};
use crate::services::tasks::{Ffmpeg, TaskWorkers, Thumbnailer};
use crate::services::workers_view::{AssistantTasks, NoWorkers as NoWorkerViews, WorkerSessions};
use opensecond_plugin_hands::mac::{MacHelper, NoMacHelper};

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
    /// The workers' area: a worker started on a task, or stopped (`None` uses the unified
    /// runner dispatcher).
    pub workers: Option<Arc<dyn TaskWorkers>>,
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
    /// Optional Stage-2 neural cross-encoder reranker for recall search and episode recall.
    pub reranker: Option<Arc<dyn RecallReranker>>,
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
    /// Whether an agent CLI is configured on this server (for setup status).
    pub agent_configured: bool,
    /// Optional explicit server Claude account list (overrides `assistant.accounts()` when non-empty).
    pub server_accounts: Vec<crate::services::claude::AgentAccount>,
    /// Maximum concurrent active runner task sessions; `None` means uncapped.
    pub max_working: Option<usize>,
    /// The browser the assistant drives (none set up by default).
    pub browser: Arc<dyn BrowserEngine>,
    /// The browser's live view address, for the app.
    pub browser_view: Option<String>,
    /// The tasks, as the browser and the Mac tools reach them; none (the default): the
    /// server's own tasks ([`crate::services::browser::GuardDesk`]).
    pub desk: Option<Arc<dyn TaskDesk>>,
    /// The owner's OK on final steps; none: the guard rails' Go ahead cards
    /// ([`crate::services::browser::GuardGate`]), or, over a desk given here, Go ahead cards
    /// on the step's task ([`crate::services::browser::desk::CardGate`]).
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
    /// Microkernel plugins booted and hosted by [`crate::plugins::PluginRegistry`] (none by default).
    pub plugins: Vec<Arc<dyn opensecond_plugin_sdk::OpenSecondPlugin>>,
    /// Optional directory scanned for drop-in runtime extensions (`manifest.json` + `view.json`).
    /// Defaults to `OPENSECOND_EXTENSIONS_DIR` or `<home>/.opensecond/extensions`.
    pub runtime_extensions_dir: Option<PathBuf>,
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
            workers: None,
            zone: jiff::tz::TimeZone::try_system().unwrap_or(jiff::tz::TimeZone::UTC),
            home: std::env::var_os("HOME").map(PathBuf::from),
            thumbnailer: Arc::new(Ffmpeg::new(PathBuf::from("ffmpeg"))),
            task_plans: false,
            stall_after: opensecond_core::task::live::STALL_AFTER,
            program_key: None,
            schedule: Vec::new(),
            embedder: Arc::new(NoEmbedder),
            reranker: None,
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
            agent_configured: false,
            server_accounts: Vec::new(),
            max_working: None,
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
            runtime_extensions_dir: None,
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
