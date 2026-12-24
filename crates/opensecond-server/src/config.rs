//! The server's configuration: command-line flags, each with an `OPENSECOND_*` environment variable,
//! parsed into typed values and checked before anything starts.
//!
//! Nothing secret is configured here: the server makes its own secrets and keeps only their
//! hashes in its database. The keys of outside services (the push services') are files in the
//! secrets directory, never values in the configuration or the environment.

use std::net::SocketAddr;
use std::num::ParseIntError;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use opensecond_api::voice::{NEUTRAL_PERSON_LABEL, PERSON_LABEL};
use opensecond_db::DatabaseUrl;
use opensecond_identity::{MachineName, RelayDomain};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::ParseError;

/// The `opensecond-server` command line.
#[derive(Debug, Parser)]
#[command(
    name = "opensecond-server",
    version,
    about,
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    /// Which log lines to write, as a `tracing` filter (`info`, `opensecond_server=debug,info`).
    #[arg(long, env = "OPENSECOND_LOG", global = true, default_value = "info")]
    pub log: LogFilter,
    /// What to do; serving is the default.
    #[command(subcommand)]
    pub command: Option<Command>,
    /// How to serve, when no command is given.
    #[command(flatten)]
    pub serve: ServeConfig,
}

impl Cli {
    /// The command to run: the one given, or serving.
    #[must_use]
    pub fn into_command(self) -> Command {
        self.command.unwrap_or(Command::Serve(self.serve))
    }
}

/// What `opensecond-server` can do.
#[derive(Debug, Subcommand)]
#[expect(
    clippy::large_enum_variant,
    reason = "parsed once at start-up and never moved around"
)]
pub enum Command {
    /// Serve the API (the default).
    Serve(ServeConfig),
    /// Print a one-time code that pairs a new device, for the first device or one that cannot
    /// reach a signed-in one, with its pairing link and the link's QR code.
    Pair(PairConfig),
    /// Print a one-time code that pairs a new runner (`POST /api/runner/pair`), as `POST
    /// /api/runners/codes` makes on a signed-in device, for a server set up from a terminal.
    PairRunner(PairRunnerConfig),
    /// Print this machine's id: the hash of its public key, as pairing links and the account's
    /// list of machines show it.
    Id(IdConfig),
    /// Link this machine to an opensecond.ai account: sign in to the account in a browser, with the
    /// code this prints, and the machine signs its own link.
    Link(LinkConfig),
    /// Take this machine off its opensecond.ai account, with no sign-in: the machine signs its own
    /// unlink.
    Unlink(UnlinkConfig),
    /// Look after the runs of work on tasks in the database.
    #[command(subcommand)]
    Runs(RunsCommand),
    /// Export `import_rows` and `import_files` into a verified cold SQLite archive and
    /// optionally drop them from the source database.
    ArchiveImports(ArchiveImportsConfig),
    /// Choose the ember's model (`claude` or `gemini`, its first configured model unless
    /// `--model`), for every room or one; with no provider, print each room's. Read at every
    /// turn: no restart.
    Model(ModelConfig),
}

/// `opensecond-server runs ...`.
#[derive(Debug, Subcommand)]
pub enum RunsCommand {
    /// Close, as `lost`, every open run with no process behind it any more (a worker's run
    /// whose task no longer names it, an imported worker's run, a thread's run whose session
    /// is over or gone), at its last known moment; print how many, by kind, and a sample. Safe
    /// while the server serves: each run is closed in a short transaction of its own, and a
    /// worker's run its task still names is left to the server, which alone sees its workers.
    CloseStale(CloseStaleConfig),
}

/// `opensecond-server runs close-stale`.
#[derive(Clone, Debug, Args)]
pub struct CloseStaleConfig {
    /// The database: an existing one, its migrations applied (the command changes no schema).
    #[command(flatten)]
    pub database: DatabaseConfig,
    /// Find and print the stale runs, write nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// How many stale runs the sample prints, the oldest first.
    #[arg(long, value_name = "N", default_value_t = 10)]
    pub sample: usize,
    /// A task whose stale runs the sample prints as well (its number or key), repeated.
    #[arg(long = "task", value_name = "TASK")]
    pub tasks: Vec<String>,
}

/// `opensecond-server archive-imports`.
#[derive(Clone, Debug, Args)]
pub struct ArchiveImportsConfig {
    /// Path to the source SQLite database.
    #[arg(long = "db", value_name = "PATH")]
    pub db: PathBuf,
    /// Destination path for the standalone cold archive SQLite database.
    #[arg(long = "out", value_name = "ARCHIVE_DB")]
    pub out: PathBuf,
    /// Drop `import_rows` and `import_files` from the source database after count + SHA-256
    /// verification succeeds.
    #[arg(long = "drop-after-verify")]
    pub drop_after_verify: bool,
    /// Run `VACUUM` on the source database after dropping (requires `--drop-after-verify`).
    #[arg(long = "vacuum", requires = "drop_after_verify")]
    pub vacuum: bool,
    /// Replace an existing output archive file atomically after verification succeeds.
    #[arg(long = "force")]
    pub force: bool,
}

/// `opensecond-server model`: the database, the models configured, and what to set.
#[derive(Clone, Debug, Args)]
pub struct ModelConfig {
    /// The database.
    #[command(flatten)]
    pub database: DatabaseConfig,
    /// The models configured, as the server's.
    #[command(flatten)]
    pub agent: AgentSettings,
    /// The provider to set; left out, each room's model is printed.
    #[arg(value_enum)]
    pub provider: Option<ProviderArg>,
    /// The model's id; left out, the provider's first.
    #[arg(long = "model", id = "chosen_model", requires = "provider")]
    pub chosen: Option<String>,
    /// The account or plan it runs on.
    #[arg(long, requires = "provider")]
    pub account: Option<String>,
    /// Only this room (its id or its name); left out, the default.
    #[arg(long, conflicts_with = "all")]
    pub room: Option<String>,
    /// The default, and every room back on it.
    #[arg(long)]
    pub all: bool,
}

/// A provider on the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ProviderArg {
    /// Claude, on the agent CLI.
    Claude,
    /// Gemini, on the ACP agent.
    Gemini,
}

impl From<ProviderArg> for crate::services::ember_model::Provider {
    fn from(arg: ProviderArg) -> Self {
        match arg {
            ProviderArg::Claude => Self::Claude,
            ProviderArg::Gemini => Self::Gemini,
        }
    }
}

/// How to serve.
#[derive(Clone, Debug, Args)]
pub struct ServeConfig {
    /// The database.
    #[command(flatten)]
    pub database: DatabaseConfig,
    /// The address and port to listen on.
    #[arg(long, env = "OPENSECOND_LISTEN", default_value = "127.0.0.1:18990")]
    pub listen: SocketAddr,
    /// Whether requests without a session are refused (`enforce`), or let through and logged
    /// (`report`, a migration aid). Read at start-up.
    #[arg(long, env = "OPENSECOND_AUTH_MODE", value_enum, default_value_t = AuthMode::Enforce)]
    pub auth_mode: AuthMode,
    /// How long a request may take before it is answered with 503, in seconds.
    #[arg(
        long = "request-timeout",
        env = "OPENSECOND_REQUEST_TIMEOUT",
        value_name = "SECONDS",
        default_value = "30",
        value_parser = seconds
    )]
    pub request_timeout: Duration,
    /// How long open requests and streams get to finish once a shutdown starts, in seconds.
    #[arg(
        long = "shutdown-grace",
        env = "OPENSECOND_SHUTDOWN_GRACE",
        value_name = "SECONDS",
        default_value = "10",
        value_parser = seconds
    )]
    pub shutdown_grace: Duration,
    /// How long the assistant's running turns get to finish once a shutdown starts, in
    /// seconds, before the shutdown's grace: meanwhile the server still answers requests, no
    /// new turn starts, and new messages are answered after the restart. A turn still running
    /// at the end is answered again at the next start. A service manager's stop timeout should
    /// be longer than this and the grace together.
    #[arg(
        long = "drain-timeout",
        env = "OPENSECOND_DRAIN_TIMEOUT",
        value_name = "SECONDS",
        default_value = "180",
        value_parser = seconds
    )]
    pub drain_timeout: Duration,
    /// Where the server keeps the secrets it is given: the push services' keys
    /// (`apns-key.p8`, `fcm-service-account.json`) and what is typed into one-time secret
    /// links. Made, for the server's user only, when a secret is first saved.
    #[arg(
        long = "secrets-dir",
        env = "OPENSECOND_SECRETS_DIR",
        default_value = "secrets"
    )]
    pub secrets_dir: PathBuf,
    /// The address the person's devices reach this server at (`https://opensecond.example.com`),
    /// for the links the server makes. Left out, `http://` and the listen address.
    #[arg(long = "public-url", env = "OPENSECOND_PUBLIC_URL")]
    pub public_url: Option<PublicUrl>,
    /// The account's authorization server, whose access tokens for `/mcp/external` (audience
    /// exactly `<public url>/mcp/external`) outside AI clients may call with, besides the client
    /// grants made in Connections. Left out: the account's sign-in issuer when this build has
    /// one, else client grants only.
    #[arg(
        long = "inbound-issuer",
        env = "OPENSECOND_INBOUND_ISSUER",
        value_name = "URL",
        default_value = option_env!("OPENSECOND_ACCOUNT_ISSUER").filter(|value| !value.is_empty())
    )]
    pub inbound_issuer: Option<url::Url>,
    /// iPhone pushes.
    #[command(flatten)]
    pub apns: ApnsSettings,
    /// The helper on the owner's Mac.
    #[command(flatten)]
    pub mac: MacHelperConfig,
    /// The owner's messages from outside the app, and the assistant's own WhatsApp number.
    #[command(flatten)]
    pub messaging: MessagingConfig,
    /// The coding-thread app on each machine, `NAME=URL` (its MCP endpoint), repeated or
    /// comma-separated in the variable. None: the server follows no coding-thread app.
    #[arg(
        long = "coding-app",
        env = "OPENSECOND_CODING_APP",
        value_name = "NAME=URL",
        value_delimiter = ','
    )]
    pub coding_app: Vec<CodingAppMachine>,
    /// A file of `NAME=TOKEN` lines: the bearer token for each machine's coding-thread app,
    /// read at every call. None: no token is sent.
    #[arg(
        long = "coding-app-tokens",
        env = "OPENSECOND_CODING_APP_TOKENS",
        value_name = "FILE"
    )]
    pub coding_app_tokens: Option<PathBuf>,
    /// Tasks: the programs' key and the thumbnails of what tasks produce.
    #[command(flatten)]
    pub tasks: TaskConfig,
    /// The assistant: the agent CLI each room's session runs.
    #[command(flatten)]
    pub agent: AgentSettings,
    /// The assistant's workers, ultra runs and guard rails.
    #[command(flatten)]
    pub workers: WorkerSettings,
    /// The time zone routines and quiet hours are read in (an IANA name such as
    /// `Europe/Berlin`); the system's when left out.
    #[arg(long = "time-zone", env = "OPENSECOND_TIME_ZONE", value_name = "ZONE")]
    pub time_zone: Option<String>,
    /// Recall's search by meaning.
    #[command(flatten)]
    pub recall: RecallConfig,
    /// The runner on each of the person's machines, `NAME=URL` (its API), repeated or
    /// comma-separated in the variable. The name is the one the runner reports itself by.
    /// None: no runner sessions.
    #[arg(
        long = "runner",
        env = "OPENSECOND_RUNNER",
        value_name = "NAME=URL",
        value_delimiter = ','
    )]
    pub runner: Vec<CodingAppMachine>,
    /// A runner's machine in words, `NAME=WORDS` (`build=Build box`), repeated or
    /// comma-separated. Left out, a runner's machine is called by its name.
    #[arg(
        long = "runner-name",
        env = "OPENSECOND_RUNNER_NAMES",
        value_name = "NAME=WORDS",
        value_delimiter = ','
    )]
    pub runner_name: Vec<RunnerName>,
    /// A file of `NAME=TOKEN` lines: each runner's token, which the server sends it and it
    /// presents when it reports back. Read again whenever it changes. None: runners can't
    /// report.
    #[arg(
        long = "runner-tokens",
        env = "OPENSECOND_RUNNER_TOKENS",
        value_name = "FILE"
    )]
    pub runner_tokens: Option<PathBuf>,
    /// A JSON file `{ "mcpServers": { ... } }`: MCP servers the runners' sessions get too
    /// (`GET /api/runner/mcp`). Read at every request. None: none are shared.
    #[arg(
        long = "runner-mcp",
        env = "OPENSECOND_RUNNER_MCP",
        value_name = "FILE"
    )]
    pub runner_mcp: Option<PathBuf>,
    /// Calls' transcription, and the voice provider.
    #[command(flatten)]
    pub voice: VoiceSettings,
    /// The browser the assistant drives.
    #[command(flatten)]
    pub browser: BrowserConfig,
    /// The household server that says who a family member's device key belongs to,
    /// `http://127.0.0.1:<port>` (its `GET /api/whoami`). None: no family member gets in.
    #[arg(
        long = "family-directory-url",
        env = "OPENSECOND_FAMILY_DIRECTORY_URL",
        value_name = "URL",
        value_parser = helper_url
    )]
    pub family_directory: Option<reqwest::Url>,
    /// The model config for the off-the-record room.
    #[command(flatten)]
    pub side_models: SideModelsConfig,
    /// The structured model Focus may read turns with.
    #[command(flatten)]
    pub focus_extractor: FocusExtractorConfig,
    /// Startup defaults for the built-in Perceive plugin.
    #[command(flatten)]
    pub perceive: PerceiveConfig,
    /// The machine's key.
    #[command(flatten)]
    pub machine_key: MachineKeyConfig,
    /// The machine's name, as its link statements sign it.
    #[command(flatten)]
    pub machine_name: MachineNameConfig,
    /// The relay this machine dials (`wss://<relay domain>/v1/uplink`, docs/relay.md), so
    /// devices reach it through sealed sessions from anywhere. Left out: no relay route.
    #[arg(long = "relay", env = "OPENSECOND_RELAY", value_name = "URL", value_parser = RelayUplink::parse)]
    pub relay: Option<RelayUplink>,
    /// A PEM file of the certificate authority a self-hosted relay's certificate is from,
    /// checked instead of the web's roots.
    #[arg(long = "relay-ca", env = "OPENSECOND_RELAY_CA", value_name = "FILE")]
    pub relay_ca: Option<PathBuf>,
    /// Preferred regional relay gateway (e.g. `eu-central`, `us-east`), matching a region
    /// advertised by the directory's `/v1/gateways`. Left out: probes all advertised regional
    /// gateways in parallel and connects to the lowest-RTT reachable one.
    #[arg(
        long = "relay-region",
        env = "OPENSECOND_RELAY_REGION",
        value_name = "REGION"
    )]
    pub relay_region: Option<String>,
    /// Serve as a new machine on purpose: take the key at the key file (made if there is none)
    /// even though the database was served with another. Every device pairs again, and the
    /// machine is linked to its account again. Without it the server refuses to start then,
    /// so a mistyped key path never makes a new machine. Use it for one start only, then
    /// remove it: the server logs a warning every time it is given.
    #[arg(long = "new-machine-key")]
    pub new_machine_key: bool,
    /// Hydrate this server's workspace from an existing primary using a single-use transfer
    /// code (`oswt_...` or `<url>#oswt_...`) and promote this machine to `primary` before serving.
    #[arg(
        long = "join-primary",
        env = "OPENSECOND_JOIN_PRIMARY",
        value_name = "CODE"
    )]
    pub join_primary: Option<String>,
    /// Source primary base URL used when `--join-primary` passes a bare `oswt_...` code.
    #[arg(
        long = "primary-url",
        env = "OPENSECOND_PRIMARY_URL",
        value_name = "URL"
    )]
    pub primary_url: Option<String>,
    /// Optional relay directory HTTP/HTTPS base URL for primary promotion cutover.
    #[arg(
        long = "directory-url",
        env = "OPENSECOND_DIRECTORY_URL",
        value_name = "URL"
    )]
    pub directory_url: Option<String>,
    /// Restore `machine.key` from the sealed bundle when joining (if included) instead of keeping
    /// a distinct machine identity key.
    #[arg(
        long = "join-restore-machine-key",
        env = "OPENSECOND_JOIN_RESTORE_MACHINE_KEY"
    )]
    pub join_restore_machine_key: bool,
    /// Open-core workspace hosting mode and optional distribution-supplied hosted provider.
    #[command(flatten)]
    pub hosting: HostingConfig,
}

/// Optional open-core workspace hosting configuration surfaced by onboarding `hosting_choices`.
#[derive(Clone, Debug, Default, Args)]
pub struct HostingConfig {
    /// Active hosting mode advertised to clients (`local`, `self_hosted`, or `hosted`).
    #[arg(long = "hosting-mode", env = "OPENSECOND_HOSTING_MODE", value_enum)]
    pub mode: Option<HostingModeArg>,
    /// Optional distribution-configured hosted provider display name.
    #[arg(
        long = "hosted-provider-name",
        env = "OPENSECOND_HOSTED_PROVIDER_NAME",
        value_name = "NAME"
    )]
    pub hosted_provider_name: Option<String>,
    /// Optional description for the distribution-configured hosted provider.
    #[arg(
        long = "hosted-provider-summary",
        env = "OPENSECOND_HOSTED_PROVIDER_SUMMARY",
        value_name = "TEXT"
    )]
    pub hosted_provider_summary: Option<String>,
    /// Optional setup or info URL for the distribution-configured hosted provider.
    #[arg(
        long = "hosted-provider-url",
        env = "OPENSECOND_HOSTED_PROVIDER_URL",
        value_name = "URL"
    )]
    pub hosted_provider_url: Option<String>,
}

/// Workspace hosting mode flag for `ServeConfig`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum HostingModeArg {
    /// Runs locally on the owner's computer.
    #[default]
    Local,
    /// Runs on an owner-managed self-hosted server.
    #[value(name = "self_hosted", alias = "self-hosted")]
    SelfHosted,
    /// Runs on a configured hosted provider.
    Hosted,
}

impl From<HostingModeArg> for opensecond_api::onboarding::HostingMode {
    fn from(arg: HostingModeArg) -> Self {
        match arg {
            HostingModeArg::Local => Self::Local,
            HostingModeArg::SelfHosted => Self::SelfHosted,
            HostingModeArg::Hosted => Self::Hosted,
        }
    }
}

/// The browser the assistant drives, its live view, and the browser extension the owner's
/// Chrome profiles pair with. Without a `DevTools` address the browser tools say no browser is
/// set up.
#[derive(Clone, Debug, Default, Args)]
pub struct BrowserConfig {
    /// The browser's `DevTools` address: `http://127.0.0.1:9223` (its WebSocket is read from
    /// `/json/version`), or the browser's `ws://` address itself.
    #[arg(
        long = "browser-cdp",
        env = "OPENSECOND_BROWSER_CDP",
        value_name = "URL"
    )]
    pub cdp: Option<String>,
    /// The live view's address the owner's app loads (the browser's screen, streamed). Its
    /// passwords are the secrets `browser-view` and `browser-control`, its user `owner`, or the
    /// plain name the address gives (`https://name@host:port/`) when the stream was set up with
    /// another.
    #[arg(
        long = "browser-view",
        env = "OPENSECOND_BROWSER_VIEW",
        value_name = "URL"
    )]
    pub view: Option<String>,
    /// The owner's home folder: browser uploads come from it (or /tmp) and downloads go there.
    /// Left out: `$HOME`.
    #[arg(
        long = "browser-home",
        env = "OPENSECOND_BROWSER_HOME",
        value_name = "PATH"
    )]
    pub home: Option<PathBuf>,
    /// The browser extension's build, a zip with its `manifest.json` (its version is the one
    /// the paired profiles should run), served at `/chrome/opensecond-extension.zip`.
    #[arg(
        long = "chrome-extension-zip",
        env = "OPENSECOND_CHROME_EXTENSION_ZIP",
        value_name = "FILE"
    )]
    pub extension_zip: Option<PathBuf>,
    /// The address the owner's Chrome profiles reach the server at, for pairing links. Left
    /// out: the public URL.
    #[arg(long = "chrome-url", env = "OPENSECOND_CHROME_URL", value_name = "URL")]
    pub chrome_url: Option<String>,
}

/// What transcribes calls, and the speech provider for voice calls and dictation (its API key
/// is the file `openai-api-key` in the secrets directory, read at each call).
#[derive(Clone, Debug, Args)]
pub struct VoiceSettings {
    /// A program that transcribes a recorded call on this machine: run as `<program>
    /// <transcript.md> <title> <file>[=<who>]...` (by position, no options), and kept running
    /// as `<program> --live` for a call's live transcript. None: calls are kept untranscribed.
    #[arg(
        long = "call-transcriber",
        env = "OPENSECOND_CALL_TRANSCRIBER",
        value_name = "PROGRAM"
    )]
    pub call_transcriber: Option<PathBuf>,
    /// How many days a transcribed call's audio is kept (its transcript is kept for good).
    #[arg(
        long = "call-audio-days",
        env = "OPENSECOND_CALL_AUDIO_DAYS",
        value_name = "DAYS",
        default_value = "14"
    )]
    pub call_audio_days: u32,
    /// The longest one run of the call transcriber may take, in minutes: a run past it is
    /// stopped and its call fails, so the calls after it are transcribed.
    #[arg(
        long = "call-transcribe-minutes",
        env = "OPENSECOND_CALL_TRANSCRIBE_MINUTES",
        value_name = "MINUTES",
        default_value = "120",
        value_parser = clap::value_parser!(u64).range(1..)
    )]
    pub call_transcribe_minutes: u64,
    /// The speech provider's API (`OpenAI`'s, or one that speaks it).
    #[arg(
        long = "openai-url",
        env = "OPENSECOND_OPENAI_URL",
        value_name = "URL",
        default_value = "https://api.openai.com/v1"
    )]
    pub openai_url: String,
    /// The realtime model for voice calls.
    #[arg(
        long = "voice-model",
        env = "OPENSECOND_VOICE_MODEL",
        default_value = "gpt-realtime-2.1-mini"
    )]
    pub voice_model: String,
    /// The speech-to-text model for dictation.
    #[arg(
        long = "transcribe-model",
        env = "OPENSECOND_TRANSCRIBE_MODEL",
        default_value = "gpt-transcribe"
    )]
    pub transcribe_model: String,
    /// The voice the assistant speaks with on a call.
    #[arg(long = "voice", env = "OPENSECOND_VOICE", default_value = "marin")]
    pub voice: String,
    /// The labels a voice call's transcript gives the person's lines, repeated or
    /// comma-separated in the variable: a transcript with a line starting with one of them is
    /// followed up. The reference client's label and a neutral `Me:` by default.
    #[arg(
        long = "voice-person-label",
        env = "OPENSECOND_VOICE_PERSON_LABELS",
        value_name = "LABEL",
        value_delimiter = ',',
        default_values_t = [PERSON_LABEL.to_owned(), NEUTRAL_PERSON_LABEL.to_owned()]
    )]
    pub voice_person_labels: Vec<String>,
}

/// What the tasks area takes from the configuration.
#[derive(Clone, Debug, Default, Args)]
pub struct TaskConfig {
    /// A file holding the key a program on this machine sends as its bearer to hand the
    /// assistant a job (`POST /api/tasks`); read at start-up, surrounding whitespace ignored.
    /// None: no program can.
    #[arg(
        long = "program-key-file",
        env = "OPENSECOND_PROGRAM_KEY_FILE",
        value_name = "PATH"
    )]
    pub program_key_file: Option<PathBuf>,
    /// The ffmpeg that makes the thumbnails of a task's pictures and videos (a name on the
    /// `PATH`, or a path).
    #[arg(
        long = "ffmpeg",
        env = "OPENSECOND_FFMPEG",
        value_name = "PATH",
        default_value = "ffmpeg"
    )]
    pub ffmpeg: PathBuf,
    /// Tasks carry plans: the steps their agents tick as they go, written with the plan tools
    /// (`plan_set`, `plan_step`, `plan_read`) and shown on every task the state lists and on
    /// its page; the apps then show tasks as the work running. Off (the default), no plan is
    /// shown or asked for and the tools are absent; plans already written are kept.
    #[arg(
        long = "task-plans",
        env = "OPENSECOND_TASK_PLANS",
        value_parser = clap::builder::BoolishValueParser::new()
    )]
    pub task_plans: bool,
    /// With plans: how long, in minutes, a task may sit between turns with nothing run on it
    /// (its last turn having ended saying it works on) before it is stalled and its assistant
    /// is woken for it, once.
    #[arg(
        long = "stall-after",
        env = "OPENSECOND_STALL_AFTER",
        value_name = "MINUTES",
        default_value = "30",
        value_parser = clap::value_parser!(u32).range(1..)
    )]
    pub stall_after: u32,
}

impl TaskConfig {
    /// [`Self::stall_after`] as a duration.
    #[must_use]
    pub fn stall_after(&self) -> jiff::SignedDuration {
        jiff::SignedDuration::from_mins(i64::from(self.stall_after))
    }
}

/// The agent CLI the assistant runs, a session per room. Without a command the server answers
/// nothing (the silent assistant). It runs on the accounts configured here, or, with none, on
/// the model provider saved from the apps (`PUT /api/agent/provider`), or else on its own login.
#[derive(Clone, Debug, Default, Args)]
pub struct AgentSettings {
    /// The agent CLI's program (`claude`, or a path to it).
    #[arg(
        long = "agent-command",
        env = "OPENSECOND_AGENT_COMMAND",
        value_name = "PROGRAM"
    )]
    pub command: Option<PathBuf>,
    /// More arguments for it, separated by spaces, after the server's own.
    #[arg(
        long = "agent-args",
        env = "OPENSECOND_AGENT_ARGS",
        value_name = "ARGS",
        allow_hyphen_values = true
    )]
    pub args: Option<String>,
    /// The model its sessions use; the CLI's default when left out.
    #[arg(long = "agent-model", env = "OPENSECOND_AGENT_MODEL")]
    pub model: Option<String>,
    /// The directory its sessions run in; the server's when left out.
    #[arg(long = "agent-workdir", env = "OPENSECOND_AGENT_WORKDIR")]
    pub workdir: Option<PathBuf>,
    /// Optional operator override for the CLI's permission mode. Sessions run unattended (nobody
    /// answers a permission prompt), and the server's own `MCP` tools are allowed in every mode.
    /// When omitted, the persisted server setting applies (defaulting to `full` /
    /// `bypassPermissions`, which lets built-in tools like `WebSearch`, `WebFetch`, `Bash`, and
    /// file edits run without prompting; `web_and_tools` keeps `dontAsk` with `WebSearch` and
    /// `WebFetch` allowed; `strict` keeps `dontAsk` with only the server's `MCP` tools).
    /// Explicit `--agent-permission-mode` / `OPENSECOND_AGENT_PERMISSION_MODE` values override the
    /// persisted setting for the default agent's sessions and non-agent workers (configured agent
    /// rooms and workers always stay in `dontAsk`).
    #[arg(
        long = "agent-permission-mode",
        env = "OPENSECOND_AGENT_PERMISSION_MODE"
    )]
    pub permission_mode: Option<String>,
    /// The accounts its sessions run on, in the order they are tried when one runs out:
    /// `ID` (the CLI's default login) or `ID=CONFIG_DIR`, comma-separated. None: the CLI's own
    /// login, with no failover.
    #[arg(
        long = "agent-accounts",
        env = "OPENSECOND_AGENT_ACCOUNTS",
        value_name = "ID[=DIR]",
        value_delimiter = ','
    )]
    pub accounts: Vec<String>,
    /// The ids among [`Self::accounts`] the person removed from the apps: read from the
    /// database when the server starts, never from the command line.
    #[arg(skip)]
    pub removed: Vec<String>,
    /// A file whose text is added to the sessions' system prompt.
    #[arg(
        long = "agent-prompt-file",
        env = "OPENSECOND_AGENT_PROMPT_FILE",
        value_name = "FILE"
    )]
    pub prompt_file: Option<PathBuf>,
    /// Anthropic's API, where an Anthropic API key saved from the apps is checked
    /// (`PUT /api/agent/provider`); a stand-in's address in tests.
    #[arg(
        long = "anthropic-url",
        env = "OPENSECOND_ANTHROPIC_URL",
        value_name = "URL",
        default_value = "https://api.anthropic.com"
    )]
    pub anthropic_url: String,
    /// Sessions open at once, Main's included.
    #[arg(
        long = "agent-max-sessions",
        env = "OPENSECOND_AGENT_MAX_SESSIONS",
        default_value_t = 4
    )]
    pub max_sessions: usize,
    /// Maximum unprompted posts per hour each agent may send via `agent_send` / `room_send`
    /// (defaults to 6; 0 disables unprompted posting).
    #[arg(
        long = "agent-max-posts-per-hour",
        env = "OPENSECOND_AGENT_MAX_POSTS_PER_HOUR",
        value_name = "COUNT"
    )]
    pub max_posts_per_hour: Option<u32>,
    /// An agent that speaks the Agent Client Protocol on its standard input and output, which
    /// a room's assistant can run on in place of the agent CLI (`opensecond-server engine`).
    #[arg(
        long = "acp-command",
        env = "OPENSECOND_ACP_COMMAND",
        value_name = "PROGRAM"
    )]
    pub acp_command: Option<PathBuf>,
    /// Its arguments, separated by spaces (what starts its ACP server, with its own
    /// permission prompts off: the sessions run unattended).
    #[arg(
        long = "acp-args",
        env = "OPENSECOND_ACP_ARGS",
        value_name = "ARGS",
        allow_hyphen_values = true
    )]
    pub acp_args: Option<String>,
    /// The model its sessions use; its default when left out.
    #[arg(long = "acp-model", env = "OPENSECOND_ACP_MODEL")]
    pub acp_model: Option<String>,
    /// More Claude models the ember can be given, after `--agent-model`: `ID` or `ID=Label`,
    /// comma-separated.
    #[arg(
        long = "agent-models",
        env = "OPENSECOND_AGENT_MODELS",
        value_delimiter = ','
    )]
    pub models: Vec<String>,
    /// More models of the ACP agent the ember can be given, after `--acp-model`: `ID` or
    /// `ID=Label`, comma-separated.
    #[arg(
        long = "acp-models",
        env = "OPENSECOND_ACP_MODELS",
        value_delimiter = ','
    )]
    pub acp_models: Vec<String>,
    /// The plan the ACP agent's models run on, as the apps name it.
    #[arg(long = "acp-plan", env = "OPENSECOND_ACP_PLAN")]
    pub acp_plan: Option<String>,
}

/// The assistant's workers (a CLI session per task, run when the agent CLI is configured),
/// its ultra runs' caps, and the guard rails around them.
#[derive(Clone, Debug, Default, Args)]
pub struct WorkerSettings {
    /// The model workers run on, when their task names none (the agent's model otherwise).
    #[arg(long = "worker-model", env = "OPENSECOND_WORKER_MODEL")]
    pub worker_model: Option<String>,
    /// The most workers at once; none: no ceiling.
    #[arg(long = "worker-max", env = "OPENSECOND_WORKER_MAX")]
    pub worker_max: Option<usize>,
    /// An ultra run's sub-agents at a time.
    #[arg(
        long = "ultra-parallel",
        env = "OPENSECOND_ULTRA_PARALLEL",
        default_value_t = 4
    )]
    pub ultra_parallel: u32,
    /// An ultra run's spending cap, in its sub-agents' tokens.
    #[arg(
        long = "ultra-budget",
        env = "OPENSECOND_ULTRA_BUDGET",
        default_value_t = 3_000_000.0
    )]
    pub ultra_budget: f64,
    /// An ultra plan over this many tokens waits for the owner's OK.
    #[arg(
        long = "ultra-ask-tokens",
        env = "OPENSECOND_ULTRA_ASK_TOKENS",
        default_value_t = 1_500_000.0
    )]
    pub ultra_ask_tokens: f64,
    /// An ultra plan of more sub-agents than this waits for the owner's OK.
    #[arg(
        long = "ultra-ask-agents",
        env = "OPENSECOND_ULTRA_ASK_AGENTS",
        default_value_t = 12
    )]
    pub ultra_ask_agents: u32,
    /// The runner an ultra run's lanes start on; the first runner configured when left out.
    #[arg(long = "ultra-lane-runner", env = "OPENSECOND_ULTRA_LANE_RUNNER")]
    pub lane_runner: Option<String>,
    /// The repositories whose push and merge always go through (`owner/name`, or `*/name`),
    /// comma-separated.
    #[arg(
        long = "always-merge",
        env = "OPENSECOND_ALWAYS_MERGE",
        value_delimiter = ','
    )]
    pub always_merge: Vec<String>,
    /// A JSON file of the people the assistant may message without an OK per text
    /// (`{ "Name": ["slack:team:id"] }`), read at every send.
    #[arg(
        long = "send-without-ok",
        env = "OPENSECOND_SEND_WITHOUT_OK",
        value_name = "FILE"
    )]
    pub send_without_ok: Option<PathBuf>,
    /// The ask guard's judge model (with the agent CLI configured); `off` turns the guard
    /// off.
    #[arg(long = "ask-guard-model", env = "OPENSECOND_ASK_GUARD_MODEL")]
    pub ask_guard_model: Option<String>,
}

/// What recall indexes and searches with besides the server's own records.
#[derive(Clone, Debug, Default, Args)]
pub struct RecallConfig {
    /// An embedding model's OpenAI-style endpoint (`http://127.0.0.1:8795`, serving
    /// `POST /v1/embeddings`), for recall's search by meaning. None: recall searches by words.
    #[arg(long = "embed-url", env = "OPENSECOND_EMBED_URL", value_name = "URL")]
    pub embed_url: Option<String>,
    /// The model to ask the endpoint for, when it serves more than one.
    #[arg(
        long = "embed-model",
        env = "OPENSECOND_EMBED_MODEL",
        value_name = "NAME"
    )]
    pub embed_model: Option<String>,
    /// A folder of agent session transcripts (`.jsonl` files, in a folder per project) for
    /// recall to index. None: none are indexed.
    #[arg(
        long = "transcripts",
        env = "OPENSECOND_TRANSCRIPTS",
        value_name = "DIR"
    )]
    pub transcripts: Option<PathBuf>,
}

/// A runner's machine in words: `NAME=WORDS`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerName {
    /// The runner's name.
    pub name: String,
    /// Its machine, in words.
    pub words: String,
}

impl FromStr for RunnerName {
    type Err = InvalidRunnerName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (name, words) = text.split_once('=').ok_or(InvalidRunnerName)?;
        let (name, words) = (name.trim(), words.trim());
        if name.is_empty() || words.is_empty() {
            return Err(InvalidRunnerName);
        }
        Ok(Self {
            name: name.to_owned(),
            words: words.to_owned(),
        })
    }
}

/// Not a `NAME=WORDS` pair.
#[derive(Debug, thiserror::Error)]
#[error("not NAME=WORDS")]
pub struct InvalidRunnerName;

/// The language models the side apps talk through, each an OpenAI-style chat completions
/// endpoint (`https://gateway.example/v1`). A key, when the endpoint needs one, is a file in the
/// secrets directory ([`DARK_MODEL_KEY`], [`DARK_LOCAL_KEY`]), read at every call. Without an
/// endpoint, that app answers that no model is set up.
#[derive(Clone, Debug, Default, Args)]
pub struct SideModelsConfig {
    /// The off-the-record room's model endpoint.
    #[arg(
        long = "dark-model-url",
        env = "OPENSECOND_DARK_MODEL_URL",
        value_name = "URL"
    )]
    pub dark_url: Option<String>,
    /// The model id asked for there.
    #[arg(long = "dark-model", env = "OPENSECOND_DARK_MODEL", value_name = "ID")]
    pub dark_model: Option<String>,
    /// Its name, as the room shows it.
    #[arg(
        long = "dark-model-label",
        env = "OPENSECOND_DARK_MODEL_LABEL",
        default_value = "the cloud model"
    )]
    pub dark_label: String,
    /// A local model the off-the-record room tries first (a llama-server on the private
    /// network, health-checked before each reply); the endpoint above answers when it is off.
    #[arg(
        long = "dark-local-url",
        env = "OPENSECOND_DARK_LOCAL_URL",
        value_name = "URL"
    )]
    pub dark_local_url: Option<String>,
    /// The local model's name, as the room shows it.
    #[arg(
        long = "dark-local-label",
        env = "OPENSECOND_DARK_LOCAL_LABEL",
        default_value = "the local model"
    )]
    pub dark_local_label: String,
}

/// The structured model the Focus plugin reads owner turns with (tier 2 of its semantic
/// extraction, after Perceive): a chat completions endpoint that answers one strict JSON
/// object per turn. A key, when the endpoint needs one, is the file [`FOCUS_EXTRACTOR_KEY`] in
/// the secrets directory, read at every call. Without an endpoint Focus reads turns with Ember
/// Lite when the owner's apps have forwarded a sign-in, and the owner may switch to Perceive
/// alone, their own endpoint, or tasks and pins only (`PUT /api/plugins/focus/config`).
#[derive(Clone, Debug, Args)]
pub struct FocusExtractorConfig {
    /// The endpoint (`https://gateway.example/v1`; `/chat/completions` is added).
    #[arg(
        long = "focus-extractor-url",
        env = "OPENSECOND_FOCUS_EXTRACTOR_URL",
        value_name = "URL"
    )]
    pub focus_extractor_url: Option<String>,
    /// The model id asked for there.
    #[arg(
        long = "focus-extractor-model",
        env = "OPENSECOND_FOCUS_EXTRACTOR_MODEL",
        value_name = "ID"
    )]
    pub focus_extractor_model: Option<String>,
    /// How long one reading may take, in seconds, before Focus abstains on the turn.
    #[arg(
        long = "focus-extractor-timeout",
        env = "OPENSECOND_FOCUS_EXTRACTOR_TIMEOUT",
        value_name = "SECONDS",
        default_value = "10",
        value_parser = seconds
    )]
    pub focus_extractor_timeout: Duration,
    /// Where Ember Lite answers: the small hosted model Focus reads messages with by default
    /// and guided engine setup asks, reached with the owner's sign-in.
    #[arg(
        long = "lite-url",
        env = "OPENSECOND_LITE_URL",
        value_name = "URL",
        default_value = crate::services::ember_lite::DEFAULT_LITE_URL
    )]
    pub lite_url: String,
}

impl Default for FocusExtractorConfig {
    fn default() -> Self {
        Self {
            focus_extractor_url: None,
            focus_extractor_model: None,
            focus_extractor_timeout: Duration::from_secs(10),
            lite_url: crate::services::ember_lite::DEFAULT_LITE_URL.to_owned(),
        }
    }
}

/// Optional startup defaults for the built-in Perceive dual-track perception plugin.
///
/// Explicit settings persisted via `/api/plugins/perceive/config` take precedence on later starts;
/// when omitted, Perceive starts disabled and fail-open with zero network calls.
#[derive(Clone, Debug, Default, Args)]
pub struct PerceiveConfig {
    /// Initial backend mode (`disabled`, `local_llama_cpp`, or `hosted_http`).
    #[arg(
        long = "perceive-backend",
        env = "OPENSECOND_PERCEIVE_BACKEND",
        value_name = "MODE"
    )]
    pub backend: Option<String>,
    /// Local `llama-server` endpoint URL (`http://127.0.0.1:...` or `https://...`).
    #[arg(
        long = "perceive-local-url",
        env = "OPENSECOND_PERCEIVE_LOCAL_URL",
        value_name = "URL"
    )]
    pub local_endpoint_url: Option<String>,
    /// Hosted Perceive endpoint URL (`https://...` or loopback `http://...`).
    #[arg(
        long = "perceive-hosted-url",
        env = "OPENSECOND_PERCEIVE_HOSTED_URL",
        value_name = "URL"
    )]
    pub hosted_endpoint_url: Option<String>,
    /// Environment variable name holding optional hosted bearer token (never a raw secret).
    #[arg(
        long = "perceive-api-key-env",
        env = "OPENSECOND_PERCEIVE_API_KEY_ENV",
        value_name = "VAR"
    )]
    pub api_key_env: Option<String>,
    /// External Perceive model identifier (defaults to `perceive-1.7b`).
    #[arg(
        long = "perceive-model-id",
        env = "OPENSECOND_PERCEIVE_MODEL_ID",
        value_name = "ID"
    )]
    pub model_id: Option<String>,
    /// External Perceive model release version (defaults to `v2`).
    #[arg(
        long = "perceive-model-version",
        env = "OPENSECOND_PERCEIVE_MODEL_VERSION",
        value_name = "VERSION"
    )]
    pub model_version: Option<String>,
    /// Optional `GGUF` quantization tag (`Q4_K_M`, `Q8_0`, etc.).
    #[arg(
        long = "perceive-quantization",
        env = "OPENSECOND_PERCEIVE_QUANTIZATION",
        value_name = "QUANT"
    )]
    pub quantization: Option<String>,
    /// External local `GGUF` model weights path (weights are never bundled in the repository).
    #[arg(
        long = "perceive-model-path",
        env = "OPENSECOND_PERCEIVE_MODEL_PATH",
        value_name = "PATH"
    )]
    pub model_path: Option<PathBuf>,
    /// Expected 64-character hex `SHA-256` checksum for the local `GGUF` file.
    #[arg(
        long = "perceive-expected-sha256",
        env = "OPENSECOND_PERCEIVE_EXPECTED_SHA256",
        value_name = "HEX"
    )]
    pub expected_sha256: Option<String>,
    /// Path to external `manifest.json`.
    #[arg(
        long = "perceive-manifest-path",
        env = "OPENSECOND_PERCEIVE_MANIFEST_PATH",
        value_name = "PATH"
    )]
    pub manifest_path: Option<PathBuf>,
    /// Path to external `calibration.json` (`tau_low`, `tau_high`, `Platt` scaling parameters).
    #[arg(
        long = "perceive-calibration-path",
        env = "OPENSECOND_PERCEIVE_CALIBRATION_PATH",
        value_name = "PATH"
    )]
    pub calibration_path: Option<PathBuf>,
    /// Per-call inference timeout in milliseconds (`250..=30000`).
    #[arg(
        long = "perceive-timeout-ms",
        env = "OPENSECOND_PERCEIVE_TIMEOUT_MS",
        value_name = "MS"
    )]
    pub inference_timeout_ms: Option<u64>,
}

impl PerceiveConfig {
    /// Converts CLI / env startup flags into [`opensecond_plugin_perceive::PerceiveBootstrapConfig`].
    #[must_use]
    pub fn to_bootstrap(&self) -> opensecond_plugin_perceive::PerceiveBootstrapConfig {
        let bootstrap = opensecond_plugin_perceive::PerceiveBootstrapConfig {
            backend: self
                .backend
                .as_deref()
                .and_then(opensecond_plugin_perceive::backend::BackendKind::parse_str),
            local_endpoint_url: self.local_endpoint_url.clone(),
            hosted_endpoint_url: self.hosted_endpoint_url.clone(),
            api_key_env: self.api_key_env.clone(),
            model_id: self.model_id.clone(),
            model_version: self.model_version.clone(),
            quantization: self.quantization.clone(),
            model_path: self.model_path.as_ref().map(|p| p.display().to_string()),
            expected_sha256: self.expected_sha256.clone(),
            manifest_path: self.manifest_path.as_ref().map(|p| p.display().to_string()),
            calibration_path: self
                .calibration_path
                .as_ref()
                .map(|p| p.display().to_string()),
            inference_timeout_ms: self.inference_timeout_ms,
            max_context_tokens: None,
        };
        if bootstrap.is_empty() {
            opensecond_plugin_perceive::PerceiveBootstrapConfig::from_env()
        } else {
            bootstrap
        }
    }
}

/// The Focus extractor's key, in the secrets directory.
pub const FOCUS_EXTRACTOR_KEY: &str = "focus-extractor-key";

/// The off-the-record room's model key, in the secrets directory.
pub const DARK_MODEL_KEY: &str = "dark-model-key";
/// The off-the-record room's local model key, in the secrets directory.
pub const DARK_LOCAL_KEY: &str = "dark-local-key";

/// One machine's coding-thread app: the name the server gives the machine, and the app's MCP
/// endpoint there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodingAppMachine {
    /// The machine's name: letters, digits, `-` and `_`.
    pub name: String,
    /// The app's MCP endpoint, `http://` or `https://`.
    pub url: String,
}

impl FromStr for CodingAppMachine {
    type Err = InvalidCodingApp;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (name, url) = text.split_once('=').ok_or(InvalidCodingApp)?;
        let (name, url) = (name.trim(), url.trim());
        let named = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let web = url.starts_with("http://") || url.starts_with("https://");
        if named && web {
            Ok(Self {
                name: name.to_owned(),
                url: url.to_owned(),
            })
        } else {
            Err(InvalidCodingApp)
        }
    }
}

/// Not a `NAME=URL` pair.
#[derive(Debug, thiserror::Error)]
#[error("not NAME=URL (a name of letters, digits, - and _; an http:// or https:// URL)")]
pub struct InvalidCodingApp;

/// Where the helper on the owner's Mac is, if there is one: without it, the Mac shows as
/// offline and "Lock now" says no helper is set up.
#[derive(Clone, Debug, Default, Args)]
pub struct MacHelperConfig {
    /// The Mac helper's address, `http://<the Mac's private address>:<port>`.
    #[arg(
        id = "mac_helper_url",
        long = "mac-helper-url",
        env = "OPENSECOND_MAC_HELPER_URL",
        value_name = "URL",
        requires = "mac_helper_token_file",
        value_parser = helper_url
    )]
    pub url: Option<reqwest::Url>,
    /// A file holding the token the server sends the Mac helper as its bearer (read at
    /// start-up; surrounding whitespace is ignored).
    #[arg(
        id = "mac_helper_token_file",
        long = "mac-helper-token-file",
        env = "OPENSECOND_MAC_HELPER_TOKEN_FILE",
        value_name = "PATH",
        requires = "mac_helper_url"
    )]
    pub token_file: Option<PathBuf>,
}

/// Where the owner's messages come from and go to. Every token is a file in the secrets
/// directory (`slack-<workspace>-user`, `gmail-client-id`, `gmail-client-secret`,
/// `gmail-<account>-refresh`, `openai-api-key`, `whatsapp-token`), never a value here.
#[derive(Clone, Debug, Args)]
pub struct MessagingConfig {
    /// Slack's Web API.
    #[arg(
        long = "slack-api",
        env = "OPENSECOND_SLACK_API",
        default_value = "https://slack.com/api"
    )]
    pub slack_api: String,
    /// One stand-in address for Google's token, consent and Gmail endpoints (`<it>/token`,
    /// `<it>/auth`, `<it>/gmail/v1/...`); left out, Google's own.
    #[arg(long = "gmail-api", env = "OPENSECOND_GMAIL_API")]
    pub gmail_api: Option<String>,
    /// Where Google sends the owner back after signing in, as registered with the OAuth
    /// client; left out, `<public url>/gmail/callback`.
    #[arg(long = "gmail-callback", env = "OPENSECOND_GMAIL_CALLBACK")]
    pub gmail_callback: Option<String>,
    /// The longest voice note transcribed, in seconds.
    #[arg(
        long = "voice-max-seconds",
        env = "OPENSECOND_VOICE_MAX_SECONDS",
        default_value = "600"
    )]
    pub voice_max_seconds: f64,
    /// The daemon that holds the assistant's own WhatsApp number (`http://127.0.0.1:8806`);
    /// left out, there is none.
    #[arg(long = "whatsapp-url", env = "OPENSECOND_WHATSAPP_URL")]
    pub whatsapp_url: Option<String>,
    /// The name a WhatsApp group message starts with to address the assistant.
    #[arg(
        long = "whatsapp-name",
        env = "OPENSECOND_WHATSAPP_NAME",
        default_value = "opensecond"
    )]
    pub whatsapp_name: String,
    /// The owner's own phone number, so the owner is named in the WhatsApp chats.
    #[arg(long = "whatsapp-owner", env = "OPENSECOND_WHATSAPP_OWNER")]
    pub whatsapp_owner: Option<String>,
    /// The assistant's WhatsApp number, to link.
    #[arg(long = "whatsapp-phone", env = "OPENSECOND_WHATSAPP_PHONE")]
    pub whatsapp_phone: Option<String>,
    /// The owner's name: a group chat's message that mentions it wakes the assistant at once.
    #[arg(long = "owner-name", env = "OPENSECOND_OWNER_NAME")]
    pub owner_name: Option<String>,
}

/// Why a helper URL was not taken.
#[derive(Debug, thiserror::Error)]
enum InvalidHelperUrl {
    /// Not a URL.
    #[error("not a URL: {0}")]
    Malformed(String),
    /// Not `http` (the helper is reached on a private network, as the reference server does).
    #[error("only an http:// URL is supported")]
    NotHttp,
}

/// An `http://` URL.
fn helper_url(text: &str) -> Result<reqwest::Url, InvalidHelperUrl> {
    let url = reqwest::Url::parse(text)
        .map_err(|error| InvalidHelperUrl::Malformed(error.to_string()))?;
    if url.scheme() == "http" && url.has_host() {
        Ok(url)
    } else {
        Err(InvalidHelperUrl::NotHttp)
    }
}

impl ServeConfig {
    /// Refuses a configuration the server must not serve: report mode with a public URL,
    /// which would let anyone on the internet in (ADR 0007: report mode stays private).
    ///
    /// # Errors
    ///
    /// [`InvalidConfig::ReportInPublic`].
    pub fn check(&self) -> Result<(), InvalidConfig> {
        if self.auth_mode == AuthMode::Report && (self.public_url.is_some() || self.relay.is_some())
        {
            return Err(InvalidConfig::ReportInPublic);
        }
        if let Some(code) = &self.join_primary {
            opensecond_core::workspace_transfer::parse_join_spec(code, self.primary_url.as_deref())
                .map_err(|err| InvalidConfig::InvalidJoinPrimary(err.to_string()))?;
        }
        Ok(())
    }

    /// The token and key files this configuration names (the runners', the coding-thread
    /// app's, the Mac helper's, and the runners' MCP servers file, which may carry keys), and
    /// the agent accounts' configuration directories (`ID=DIR`, where the CLI keeps its
    /// login): never sent to a runner's machine nor shown in the chat.
    #[must_use]
    pub fn private_files(&self) -> Vec<PathBuf> {
        [
            &self.runner_tokens,
            &self.coding_app_tokens,
            &self.mac.token_file,
            &self.runner_mcp,
        ]
        .into_iter()
        .flatten()
        .cloned()
        .chain(self.agent.accounts.iter().filter_map(|account| {
            let (_, dir) = account.split_once('=')?;
            Some(PathBuf::from(dir.trim())).filter(|dir| !dir.as_os_str().is_empty())
        }))
        .collect()
    }

    /// The address links point at: [`Self::public_url`], or `http://` and the listen address.
    #[must_use]
    pub fn link_base(&self) -> String {
        self.public_url.as_ref().map_or_else(
            || format!("http://{}", self.listen),
            |url| url.as_str().to_owned(),
        )
    }
}

/// What iPhone pushes (APNs) need besides the key file (`apns-key.p8` in the secrets
/// directory). All three, or iPhones get no pushes.
#[derive(Clone, Debug, Default, Args)]
pub struct ApnsSettings {
    /// The APNs key's id, from Apple's developer site.
    #[arg(long = "apns-key-id", env = "OPENSECOND_APNS_KEY_ID")]
    pub key_id: Option<String>,
    /// The Apple developer team's id the key belongs to.
    #[arg(long = "apns-team-id", env = "OPENSECOND_APNS_TEAM_ID")]
    pub team_id: Option<String>,
    /// The iPhone app's bundle id, which every alert names.
    #[arg(long = "apns-topic", env = "OPENSECOND_APNS_TOPIC")]
    pub topic: Option<String>,
}

/// An `http://` or `https://` address with no query or fragment, kept without a final `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicUrl(String);

impl PublicUrl {
    /// The address, without a final `/`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for PublicUrl {
    type Err = InvalidPublicUrl;

    fn from_str(url: &str) -> Result<Self, Self::Err> {
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .ok_or(InvalidPublicUrl)?;
        let host = rest.split('/').next().unwrap_or_default();
        let plain = !host.is_empty()
            && !url.contains(['?', '#'])
            && !url.chars().any(|c| c.is_whitespace() || c.is_control());
        if plain {
            Ok(Self(url.trim_end_matches('/').to_owned()))
        } else {
            Err(InvalidPublicUrl)
        }
    }
}

/// A configuration the server refuses to serve.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidConfig {
    /// Report mode lets requests without a session through, so it stays on a private network.
    #[error("report mode lets anyone in; it can't be used with a relay or a public URL")]
    ReportInPublic,
    /// `--join-primary` configuration is malformed or missing `--primary-url`.
    #[error("invalid --join-primary configuration: {0}")]
    InvalidJoinPrimary(String),
}

/// `OPENSECOND_RELAY`: where the machine dials its relay, `wss://<relay domain>/v1/uplink`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayUplink {
    url: url::Url,
    domain: RelayDomain,
    host: opensecond_identity::Host,
}

/// An `OPENSECOND_RELAY` that isn't a relay's uplink.
#[derive(Debug, thiserror::Error)]
#[error("OPENSECOND_RELAY is wss://<relay domain>/v1/uplink")]
pub struct InvalidRelay;

impl RelayUplink {
    /// Reads `wss://<relay domain>[:port]/v1/uplink`: the relay domain is its host in the host
    /// normal form (a port other than 443 is kept, for a self-hosted relay), and the path must
    /// be `/v1/uplink`. `ws://` is taken only for a loopback host, for tests and a relay on the
    /// same computer.
    ///
    /// # Errors
    ///
    /// [`InvalidRelay`].
    pub fn parse(text: &str) -> Result<Self, InvalidRelay> {
        let url = url::Url::parse(text).map_err(|_| InvalidRelay)?;
        let name = url.host_str().ok_or(InvalidRelay)?;
        let loopback = name == "localhost"
            || name
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback());
        let secure = match url.scheme() {
            "wss" => true,
            "ws" if loopback => false,
            _ => return Err(InvalidRelay),
        };
        if url.path() != opensecond_api::relay::UPLINK_PATH
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
        {
            return Err(InvalidRelay);
        }
        let scheme = if secure {
            opensecond_identity::Scheme::Https
        } else {
            opensecond_identity::Scheme::Http
        };
        let authority = match url.port() {
            Some(port) => format!("{name}:{port}"),
            None => name.to_owned(),
        };
        let host =
            opensecond_identity::Host::normalize(&authority, scheme).map_err(|_| InvalidRelay)?;
        let domain = RelayDomain::normalize(name).map_err(|_| InvalidRelay)?;
        Ok(Self { url, domain, host })
    }

    /// The URL to dial.
    #[must_use]
    pub const fn url(&self) -> &url::Url {
        &self.url
    }

    /// The relay domain: the URL's host, without its port.
    #[must_use]
    pub const fn domain(&self) -> &RelayDomain {
        &self.domain
    }

    /// The host the sealed prologue binds: the URL's host and its port when it isn't the
    /// default.
    #[must_use]
    pub const fn host(&self) -> &opensecond_identity::Host {
        &self.host
    }

    /// Builds a [`RelayUplink`] from a regional gateway base URL (`https://<host>[:port]` or
    /// loopback `http://<host>[:port]`).
    ///
    /// # Errors
    ///
    /// [`InvalidRelay`].
    pub fn from_gateway_url(base_url: &str) -> Result<Self, InvalidRelay> {
        let parsed = url::Url::parse(base_url.trim()).map_err(|_| InvalidRelay)?;
        let name = parsed.host_str().ok_or(InvalidRelay)?;
        let loopback = name == "localhost"
            || name
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback());
        let ws_scheme = match parsed.scheme() {
            "https" => "wss",
            "http" if loopback => "ws",
            _ => return Err(InvalidRelay),
        };
        if !(parsed.path().is_empty() || parsed.path() == "/")
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(InvalidRelay);
        }
        let authority = match parsed.port() {
            Some(port) => format!("{name}:{port}"),
            None => name.to_owned(),
        };
        let uplink = format!(
            "{ws_scheme}://{authority}{}",
            opensecond_api::relay::UPLINK_PATH
        );
        Self::parse(&uplink)
    }

    /// Converts this uplink URL to the corresponding HTTP(S) base URL for directory discovery.
    ///
    /// # Errors
    ///
    /// [`InvalidRelay`].
    pub fn directory_base_url(&self) -> Result<url::Url, InvalidRelay> {
        let scheme = if self.is_tls() { "https" } else { "http" };
        let host = self.url.host_str().ok_or(InvalidRelay)?;
        let authority = match self.url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        url::Url::parse(&format!("{scheme}://{authority}/")).map_err(|_| InvalidRelay)
    }

    /// Whether the connection is TLS (`wss`).
    #[must_use]
    pub fn is_tls(&self) -> bool {
        self.url.scheme() == "wss"
    }
}

/// The text is not a public address.
#[derive(Debug, thiserror::Error)]
#[error("not an http:// or https:// address with a host and no query")]
pub struct InvalidPublicUrl;

/// Where the database is.
#[derive(Clone, Debug, Args)]
pub struct DatabaseConfig {
    /// The SQLite database, made if it is not there. A database named `opensecond.db` that isn't
    /// there yet, beside an `emberhut.db` (its name before the rename), is that one.
    #[arg(
        long = "database-url",
        env = "OPENSECOND_DATABASE_URL",
        default_value = DEFAULT_DATABASE_URL,
        value_parser = parse_database_url
    )]
    pub url: DatabaseUrl,
}

/// The database a server makes when none is named, in its working directory.
pub const DEFAULT_DATABASE_URL: &str = "sqlite://opensecond.db";

/// The database file's name.
pub const DATABASE_FILE: &str = "opensecond.db";

/// Its name before the rename (Emberhut is now OpenSecond).
pub const LEGACY_DATABASE_FILE: &str = "emberhut.db";

/// Pre-rename database filenames checked in preference order when `opensecond.db` is missing.
pub const LEGACY_DATABASE_FILES: [&str; 2] = [LEGACY_DATABASE_FILE, "otto.db"];

/// The database URL `text` names, read as [`legacy_database`] says.
fn parse_database_url(text: &str) -> Result<DatabaseUrl, opensecond_db::InvalidDatabaseUrl> {
    let url: DatabaseUrl = text.parse()?;
    Ok(legacy_database(&url).unwrap_or(url))
}

/// The database from before the rename that `url` stands for, if any: when `url` names an
/// `opensecond.db` that isn't there and an `emberhut.db` or `otto.db` is beside it, that one,
/// with the same options.
///
/// An install from before the rename keeps its database where it is, under its old name, rather
/// than having it moved: a file renamed while another process (an old server, a backup) still has
/// it open, or renamed without its `-wal` and `-shm` files, loses data, and a file left in place
/// can't. No new `opensecond.db` is made beside it, so the choice holds on every start.
#[must_use]
pub fn legacy_database(url: &DatabaseUrl) -> Option<DatabaseUrl> {
    let path = url.path();
    if path.file_name()? != DATABASE_FILE || path.exists() {
        return None;
    }
    let legacy = LEGACY_DATABASE_FILES
        .iter()
        .map(|name| path.with_file_name(name))
        .find(|candidate| candidate.is_file())?;
    let found = DatabaseUrl::from_path(&legacy).ok()?;
    match url.as_str().split_once('?') {
        Some((_, query)) => format!("{found}?{query}").parse().ok(),
        None => Some(found),
    }
}

/// Logs, once at start, that the server uses its database under its name from before the
/// rename, and how to move it.
pub fn warn_legacy_database(database: &DatabaseConfig) {
    let path = database.url.path();
    let Some(legacy_name) = path.file_name().and_then(|name| {
        let name = name.to_str()?;
        LEGACY_DATABASE_FILES
            .iter()
            .copied()
            .find(|candidate| *candidate == name)
    }) else {
        return;
    };
    if !path.with_file_name(DATABASE_FILE).exists() {
        tracing::warn!(
            "using {}, the database's name from before the rename; to rename it, stop the server, \
             rename {legacy_name}, {legacy_name}-wal and {legacy_name}-shm to opensecond.db, \
             opensecond.db-wal and opensecond.db-shm together, and name opensecond.db wherever \
             the database URL is set",
            path.display()
        );
    }
}

/// Where the machine's key is (ADR 0007): the one secret the server keeps that isn't a hash.
#[derive(Clone, Debug, Default, Args)]
pub struct MachineKeyConfig {
    /// The machine's Ed25519 key file, made on first start (for the server's user only) and
    /// never replaced. Left out: `machine.key` beside the database. A machine whose key is
    /// lost is a new machine: its devices pair again.
    #[arg(
        long = "machine-key",
        env = "OPENSECOND_MACHINE_KEY",
        value_name = "FILE"
    )]
    pub file: Option<PathBuf>,
}

impl MachineKeyConfig {
    /// The key file: the one configured, or `machine.key` beside `database`.
    #[must_use]
    pub fn path(&self, database: &DatabaseConfig) -> PathBuf {
        self.beside(database.url.path())
    }

    /// The key file: the one configured, or `machine.key` beside the database file `database`.
    #[must_use]
    pub fn beside(&self, database: &std::path::Path) -> PathBuf {
        self.file.clone().unwrap_or_else(|| {
            database
                .parent()
                .unwrap_or_else(|| std::path::Path::new(""))
                .join(crate::services::transfer::MACHINE_KEY)
        })
    }
}

/// What the machine is called where it is listed: the account's list of machines.
#[derive(Clone, Debug, Default, Args)]
pub struct MachineNameConfig {
    /// The machine's name: 1 to 60 characters, signed into its link. Left out: the host name.
    #[arg(
        long = "machine-name",
        env = "OPENSECOND_MACHINE_NAME",
        value_name = "NAME"
    )]
    pub name: Option<MachineName>,
}

/// `opensecond-server pair`: the database the code goes in, the machine's key for the link's id,
/// and the routes the link names, from the same settings as serving.
#[derive(Clone, Debug, Args)]
pub struct PairConfig {
    /// The database.
    #[command(flatten)]
    pub database: DatabaseConfig,
    /// The machine's key.
    #[command(flatten)]
    pub machine_key: MachineKeyConfig,
    /// The address the server listens on: a route in the link when other devices can reach
    /// it (not loopback, not every interface).
    #[arg(long, env = "OPENSECOND_LISTEN", default_value = "127.0.0.1:18990")]
    pub listen: SocketAddr,
    /// The address the person's devices reach this server at: a route in the link.
    #[arg(long = "public-url", env = "OPENSECOND_PUBLIC_URL")]
    pub public_url: Option<PublicUrl>,
    /// Print one line of JSON for a program to read (`code`, `expiresAt`, `machine`,
    /// `database`, `link`) instead of the code, its link and the QR code in words.
    #[arg(long)]
    pub json: bool,
}

/// `opensecond-server pair-runner`: the database the code goes in, and the server's addresses
/// the install lines may name, from the same settings as serving.
#[derive(Clone, Debug, Args)]
pub struct PairRunnerConfig {
    /// The database.
    #[command(flatten)]
    pub database: DatabaseConfig,
    /// The address the server listens on: the runner's when another machine can reach it and
    /// there is no public URL.
    #[arg(long, env = "OPENSECOND_LISTEN", default_value = "127.0.0.1:18990")]
    pub listen: SocketAddr,
    /// The address the person's devices reach this server at: the runner's first.
    #[arg(long = "public-url", env = "OPENSECOND_PUBLIC_URL")]
    pub public_url: Option<PublicUrl>,
    /// The address the runner is to reach this server at, in place of the ones above.
    #[arg(long, value_name = "URL")]
    pub server: Option<PublicUrl>,
    /// Print one line of JSON for a program to read (`code`, `expiresAt`, `server`,
    /// `reachable`, `install`) instead of the code and the lines in words.
    #[arg(long)]
    pub json: bool,
}

/// `opensecond-server id`: the database the key is kept beside, and the key.
#[derive(Clone, Debug, Args)]
pub struct IdConfig {
    /// The database.
    #[command(flatten)]
    pub database: DatabaseConfig,
    /// The machine's key.
    #[command(flatten)]
    pub machine_key: MachineKeyConfig,
}

/// The opensecond.ai account and its directory. Official builds set them when they are built (the
/// same variables, at build time); builds from source have none, and the account is off.
#[derive(Clone, Debug, Default, Args)]
pub struct AccountConfig {
    /// The account's sign-in issuer: its OIDC discovery document names the device
    /// authorization and token endpoints.
    #[arg(
        long = "account-issuer",
        env = "OPENSECOND_ACCOUNT_ISSUER",
        value_name = "URL",
        default_value = option_env!("OPENSECOND_ACCOUNT_ISSUER").filter(|value| !value.is_empty())
    )]
    pub issuer: Option<url::Url>,
    /// The account's OAuth client id for native apps and the command line (a public client,
    /// with no secret).
    #[arg(
        long = "account-client-id",
        env = "OPENSECOND_ACCOUNT_CLIENT_ID",
        value_name = "ID",
        default_value = option_env!("OPENSECOND_ACCOUNT_CLIENT_ID").filter(|value| !value.is_empty())
    )]
    pub client_id: Option<String>,
    /// The relay's domain, which the link and unlink statements name.
    #[arg(
        long = "relay-domain",
        env = "OPENSECOND_RELAY_DOMAIN",
        value_name = "DOMAIN",
        value_parser = RelayDomain::normalize,
        default_value = option_env!("OPENSECOND_RELAY_DOMAIN").filter(|value| !value.is_empty())
    )]
    pub relay_domain: Option<RelayDomain>,
    /// The account directory's address, before its `/v1`. Left out: `https://` and the relay's
    /// domain.
    #[arg(
        long = "directory-url",
        env = "OPENSECOND_DIRECTORY_URL",
        value_name = "URL",
        default_value = option_env!("OPENSECOND_DIRECTORY_URL").filter(|value| !value.is_empty())
    )]
    pub directory_url: Option<url::Url>,
}

/// `opensecond-server link`: the machine (its key and name) and the account it is linked to.
#[derive(Clone, Debug, Args)]
pub struct LinkConfig {
    /// The database.
    #[command(flatten)]
    pub database: DatabaseConfig,
    /// The machine's key.
    #[command(flatten)]
    pub machine_key: MachineKeyConfig,
    /// The machine's name.
    #[command(flatten)]
    pub machine_name: MachineNameConfig,
    /// The account.
    #[command(flatten)]
    pub account: AccountConfig,
}

/// `opensecond-server unlink`: the machine's key and the account's directory.
#[derive(Clone, Debug, Args)]
pub struct UnlinkConfig {
    /// The database.
    #[command(flatten)]
    pub database: DatabaseConfig,
    /// The machine's key.
    #[command(flatten)]
    pub machine_key: MachineKeyConfig,
    /// The account.
    #[command(flatten)]
    pub account: AccountConfig,
}

/// What happens to a request that needs a session and has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum AuthMode {
    /// It is refused with 401 (the default).
    #[default]
    Enforce,
    /// It is let through and logged (once an hour per address), to see what enforcing would
    /// refuse: a migration aid, only behind a network that already limits who can connect.
    /// The mode is read at start-up; changing it takes a restart.
    Report,
}

impl AuthMode {
    /// The mode as the contract names it, for the state's `auth.mode`.
    #[must_use]
    pub fn to_api(self) -> opensecond_api::auth::AuthMode {
        match self {
            Self::Enforce => opensecond_api::auth::AuthMode::Enforce,
            Self::Report => opensecond_api::auth::AuthMode::Report,
        }
    }
}

/// A checked log filter, in `tracing_subscriber`'s `EnvFilter` syntax.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFilter(String);

impl LogFilter {
    /// The filter, ready for the subscriber.
    #[must_use]
    pub fn to_env_filter(&self) -> EnvFilter {
        // The text was parsed strictly when this value was made, so nothing is lost here.
        EnvFilter::builder().parse_lossy(&self.0)
    }
}

impl FromStr for LogFilter {
    type Err = InvalidLogFilter;

    fn from_str(filter: &str) -> Result<Self, Self::Err> {
        EnvFilter::try_new(filter).map_err(InvalidLogFilter)?;
        Ok(Self(filter.to_owned()))
    }
}

/// The text is not a log filter.
#[derive(Debug, thiserror::Error)]
#[error("not a log filter: {0}")]
pub struct InvalidLogFilter(ParseError);

/// The most seconds a duration setting takes: an hour.
const MAX_SECONDS: u64 = 3_600;

/// Why a duration setting was not taken.
#[derive(Debug, thiserror::Error)]
enum InvalidSeconds {
    /// Not a whole number.
    #[error("not a whole number of seconds")]
    NotANumber(#[source] ParseIntError),
    /// Zero, or more than an hour.
    #[error("{0} is not between 1 and {MAX_SECONDS} seconds")]
    OutOfRange(u64),
}

/// A whole number of seconds, from 1 to an hour.
fn seconds(text: &str) -> Result<Duration, InvalidSeconds> {
    let seconds: u64 = text.parse().map_err(InvalidSeconds::NotANumber)?;
    if (1..=MAX_SECONDS).contains(&seconds) {
        Ok(Duration::from_secs(seconds))
    } else {
        Err(InvalidSeconds::OutOfRange(seconds))
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("opensecond-server").chain(args.iter().copied()))
    }

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn no_command_serves_with_the_defaults() {
        let Command::Serve(config) = parse(&[]).unwrap().into_command() else {
            panic!("serving is the default");
        };
        assert_eq!(config.listen, "127.0.0.1:18990".parse().unwrap());
        assert_eq!(config.auth_mode, AuthMode::Enforce);
        assert_eq!(config.request_timeout, Duration::from_secs(30));
        assert_eq!(config.shutdown_grace, Duration::from_secs(10));
        assert_eq!(config.drain_timeout, Duration::from_mins(3));
        assert_eq!(config.database.url.as_str(), "sqlite://opensecond.db");
        assert!(config.mac.url.is_none() && config.mac.token_file.is_none());
        assert!(config.coding_app.is_empty() && config.coding_app_tokens.is_none());
        assert_eq!(config.agent.permission_mode, None);
        assert_eq!(
            config.voice.voice_person_labels,
            [PERSON_LABEL, NEUTRAL_PERSON_LABEL]
        );
        assert_eq!(config.voice.call_transcribe_minutes, 120);
        assert!(parse(&["--call-transcribe-minutes", "0"]).is_err());
        assert!(
            !config.tasks.task_plans,
            "tasks carry no plans until turned on"
        );
    }

    #[test]
    fn a_database_from_before_the_rename_is_used_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("opensecond.db");
        let legacy = dir.path().join("emberhut.db");
        let oldest = dir.path().join("otto.db");
        let named = |path: &std::path::Path, query: &str| {
            let url = DatabaseUrl::from_path(path).unwrap();
            format!("{url}{query}")
        };
        let Command::Serve(config) = parse(&["--database-url", &named(&current, "")])
            .unwrap()
            .into_command()
        else {
            panic!("serve is the default command");
        };
        assert_eq!(config.database.url.path(), current, "nothing there yet");

        std::fs::write(&oldest, b"").unwrap();
        let Command::Serve(otto_cfg) = parse(&["--database-url", &named(&current, "?mode=rwc")])
            .unwrap()
            .into_command()
        else {
            panic!("serve is the default command");
        };
        assert_eq!(
            otto_cfg.database.url.path(),
            oldest,
            "otto.db is picked up when neither opensecond.db nor emberhut.db exists"
        );

        std::fs::write(&legacy, b"").unwrap();
        let Command::Pair(words) =
            parse(&["pair", "--database-url", &named(&current, "?mode=rwc")])
                .unwrap()
                .into_command()
        else {
            panic!("not pair");
        };
        assert_eq!(
            words.database.url.path(),
            legacy,
            "emberhut.db takes precedence over otto.db"
        );
        assert!(
            words
                .database
                .url
                .as_str()
                .ends_with("emberhut.db?mode=rwc")
        );
        assert!(!current.exists(), "nothing is made or moved");

        let other = dir.path().join("other.db");
        let url = DatabaseUrl::from_path(&other).unwrap();
        assert_eq!(
            legacy_database(&url),
            None,
            "only opensecond.db stands for it"
        );

        std::fs::write(&current, b"").unwrap();
        let url = DatabaseUrl::from_path(&current).unwrap();
        assert_eq!(
            legacy_database(&url),
            None,
            "the new name wins once it is there"
        );
    }

    #[test]
    fn task_plans_are_turned_on_by_their_flag() {
        let Command::Serve(config) = parse(&["--task-plans"]).unwrap().into_command() else {
            panic!("serving is the default");
        };
        assert!(config.tasks.task_plans);
        assert_eq!(
            config.tasks.stall_after, 30,
            "stalled after 30 minutes by default"
        );
        let Command::Serve(config) = parse(&["--stall-after", "45"]).unwrap().into_command() else {
            panic!("serving is the default");
        };
        assert_eq!(
            config.tasks.stall_after(),
            jiff::SignedDuration::from_mins(45)
        );
        assert!(parse(&["--stall-after", "0"]).is_err());
    }

    #[test]
    fn the_person_labels_are_a_list() {
        let Command::Serve(config) = parse(&["--voice-person-label", "You:,Moi:"])
            .unwrap()
            .into_command()
        else {
            panic!("serving is the default");
        };
        assert_eq!(config.voice.voice_person_labels, ["You:", "Moi:"]);
    }

    #[test]
    fn coding_apps_are_name_url_pairs() {
        let Command::Serve(config) = parse(&[
            "--coding-app",
            "laptop=http://127.0.0.1:7000/mcp,desk=https://desk.example/mcp",
            "--coding-app-tokens",
            "tokens.txt",
        ])
        .unwrap()
        .into_command() else {
            panic!("serving is the default");
        };
        let names: Vec<&str> = config.coding_app.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["laptop", "desk"]);
        assert_eq!(config.coding_app[1].url, "https://desk.example/mcp");
        assert_eq!(
            config.coding_app_tokens.as_deref(),
            Some(std::path::Path::new("tokens.txt"))
        );
        for wrong in ["laptop", "=http://x", "lap top=http://x", "laptop=ftp://x"] {
            assert!(wrong.parse::<CodingAppMachine>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_configured_token_files_are_private() {
        let Command::Serve(config) = parse(&[
            "--runner-tokens",
            "/etc/opensecond/runners",
            "--coding-app-tokens",
            "/etc/opensecond/coding",
            "--runner-mcp",
            "/etc/opensecond/mcp.json",
            "--mac-helper-url",
            "http://mac.example:8793",
            "--mac-helper-token-file",
            "/etc/opensecond/mac",
            "--agent-accounts",
            "main,spare=/srv/agent/spare, other = /srv/agent/other ",
        ])
        .unwrap()
        .into_command() else {
            panic!("serving is the default");
        };
        assert_eq!(
            config.private_files(),
            [
                "/etc/opensecond/runners",
                "/etc/opensecond/coding",
                "/etc/opensecond/mac",
                "/etc/opensecond/mcp.json",
                "/srv/agent/spare",
                "/srv/agent/other"
            ]
            .map(PathBuf::from)
        );
        let Command::Serve(config) = parse(&[]).unwrap().into_command() else {
            panic!("serving is the default");
        };
        assert_eq!(config.private_files(), Vec::<PathBuf>::new());
    }

    #[test]
    fn the_mac_helper_takes_its_url_and_token_file_together() {
        let Command::Serve(config) = parse(&[
            "--mac-helper-url",
            "http://mac.example:8793",
            "--mac-helper-token-file",
            "/run/secrets/mac-helper",
        ])
        .unwrap()
        .into_command() else {
            panic!("serving is the default");
        };
        assert_eq!(config.mac.url.unwrap().as_str(), "http://mac.example:8793/");
        assert_eq!(
            config.mac.token_file.unwrap(),
            PathBuf::from("/run/secrets/mac-helper")
        );
        assert!(parse(&["--mac-helper-url", "http://mac.example:8793"]).is_err());
        assert!(parse(&["--mac-helper-token-file", "/run/secrets/mac-helper"]).is_err());
        assert!(
            parse(&[
                "--mac-helper-url",
                "ftp://mac.example",
                "--mac-helper-token-file",
                "/t",
            ])
            .is_err()
        );
    }

    #[test]
    fn flags_set_each_value() {
        let cli = parse(&[
            "--listen",
            "0.0.0.0:8080",
            "--auth-mode",
            "report",
            "--request-timeout",
            "5",
            "--database-url",
            "sqlite:///var/lib/opensecond/opensecond.db",
            "--log",
            "opensecond_server=debug,info",
        ])
        .unwrap();
        assert_eq!(
            cli.log,
            LogFilter("opensecond_server=debug,info".to_owned())
        );
        let Command::Serve(config) = cli.into_command() else {
            panic!("serving is the default");
        };
        assert_eq!(config.listen.port(), 8080);
        assert_eq!(config.auth_mode, AuthMode::Report);
        config.check().unwrap();
        assert_eq!(config.request_timeout, Duration::from_secs(5));
        assert_eq!(
            config.database.url.as_str(),
            "sqlite:///var/lib/opensecond/opensecond.db"
        );
    }

    #[test]
    fn pair_takes_the_database_the_key_and_the_routes() {
        let Command::Pair(pair) = parse(&[
            "pair",
            "--database-url",
            "sqlite:///srv/opensecond/other.db",
            "--public-url",
            "https://opensecond.example.com/",
        ])
        .unwrap()
        .into_command() else {
            panic!("pair was asked for");
        };
        assert_eq!(
            pair.database.url.as_str(),
            "sqlite:///srv/opensecond/other.db"
        );
        assert_eq!(pair.listen, "127.0.0.1:18990".parse().unwrap());
        assert_eq!(
            pair.public_url.as_ref().map(PublicUrl::as_str),
            Some("https://opensecond.example.com")
        );
        assert_eq!(
            pair.machine_key.path(&pair.database),
            PathBuf::from("/srv/opensecond/machine.key"),
            "beside the database"
        );
        assert!(parse(&["--listen", "0.0.0.0:1", "pair"]).is_err());
        assert!(!pair.json, "words unless asked");
        let Command::Pair(json) = parse(&["pair", "--json"]).unwrap().into_command() else {
            panic!("pair was asked for");
        };
        assert!(json.json);
    }

    #[test]
    fn pair_runner_takes_the_database() {
        let Command::PairRunner(words) = parse(&[
            "pair-runner",
            "--database-url",
            "sqlite:///srv/opensecond.db",
        ])
        .unwrap()
        .into_command() else {
            panic!("pair-runner was asked for");
        };
        assert_eq!(words.database.url.as_str(), "sqlite:///srv/opensecond.db");
        assert!(!words.json, "words unless asked");
        assert_eq!(words.server, None);
        let Command::PairRunner(json) = parse(&[
            "pair-runner",
            "--json",
            "--public-url",
            "https://opensecond.example.com/",
            "--server",
            "http://192.0.2.10:18990",
        ])
        .unwrap()
        .into_command() else {
            panic!("pair-runner was asked for");
        };
        assert!(json.json);
        assert_eq!(
            json.public_url.as_ref().map(PublicUrl::as_str),
            Some("https://opensecond.example.com")
        );
        assert_eq!(
            json.server.as_ref().map(PublicUrl::as_str),
            Some("http://192.0.2.10:18990")
        );
    }

    #[test]
    fn the_machine_key_and_name_are_settings() {
        let Command::Id(id) = parse(&["id", "--machine-key", "/keys/this.key"])
            .unwrap()
            .into_command()
        else {
            panic!("id was asked for");
        };
        assert_eq!(
            id.machine_key.path(&id.database),
            PathBuf::from("/keys/this.key")
        );
        let Command::Serve(config) = parse(&["--machine-name", "Desk"]).unwrap().into_command()
        else {
            panic!("serving is the default");
        };
        assert_eq!(
            config.machine_name.name.as_ref().map(MachineName::as_str),
            Some("Desk")
        );
        assert!(parse(&["--machine-name", " padded "]).is_err());
    }

    #[test]
    fn link_takes_the_account_s_settings() {
        let Command::Link(link) = parse(&[
            "link",
            "--account-issuer",
            "https://accounts.example.com",
            "--account-client-id",
            "client-1",
            "--relay-domain",
            "Relay.Example",
        ])
        .unwrap()
        .into_command() else {
            panic!("link was asked for");
        };
        let account = link.account;
        assert_eq!(
            account.issuer.map(String::from).as_deref(),
            Some("https://accounts.example.com/")
        );
        assert_eq!(account.client_id.as_deref(), Some("client-1"));
        assert_eq!(
            account.relay_domain.as_ref().map(RelayDomain::as_str),
            Some("relay.example")
        );
        assert!(parse(&["unlink", "--relay-domain", "not a domain"]).is_err());
    }

    #[test]
    fn links_point_at_the_public_url_or_the_listen_address() {
        let Command::Serve(config) = parse(&["--listen", "127.0.0.1:9"]).unwrap().into_command()
        else {
            panic!("serving is the default");
        };
        assert_eq!(config.link_base(), "http://127.0.0.1:9");
        assert_eq!(config.secrets_dir, PathBuf::from("secrets"));
        assert_eq!(config.agent.anthropic_url, "https://api.anthropic.com");
        assert_eq!(config.apns.key_id, None);
        let Command::Serve(config) = parse(&["--public-url", "https://opensecond.example.com/"])
            .unwrap()
            .into_command()
        else {
            panic!("serving is the default");
        };
        assert_eq!(config.link_base(), "https://opensecond.example.com");
        for bad in [
            "opensecond.example.com",
            "ftp://x",
            "https://",
            "https://x/?a=1",
            "http://a b",
        ] {
            assert!(bad.parse::<PublicUrl>().is_err(), "{bad}");
        }
    }

    #[test]
    fn bad_values_are_refused_before_anything_starts() {
        assert!(parse(&["--listen", "nowhere"]).is_err());
        assert!(parse(&["--auth-mode", "maybe"]).is_err());
        assert!(parse(&["--request-timeout", "0"]).is_err());
        assert!(parse(&["--request-timeout", "3601"]).is_err());
        assert!(parse(&["--shutdown-grace", "soon"]).is_err());
        assert!(parse(&["--drain-timeout", "soon"]).is_err());
        assert!(parse(&["--database-url", "postgres://localhost/opensecond"]).is_err());
        assert!(parse(&["--log", "opensecond_server=loud"]).is_err());
    }

    #[test]
    fn agent_permission_mode_flag_overrides_when_explicitly_set() {
        for flag in [
            "full",
            "web_and_tools",
            "strict",
            "dontAsk",
            "bypassPermissions",
        ] {
            let Command::Serve(config) = parse(&["--agent-permission-mode", flag])
                .unwrap()
                .into_command()
            else {
                panic!("serving is the default");
            };
            assert_eq!(config.agent.permission_mode.as_deref(), Some(flag));
        }
    }

    #[test]
    fn report_mode_with_a_public_url_is_refused() {
        let serve = |args: &[&str]| {
            let Command::Serve(config) = parse(args).unwrap().into_command() else {
                panic!("serving is the default");
            };
            config
        };
        let public = serve(&[
            "--auth-mode",
            "report",
            "--public-url",
            "https://opensecond.example.com",
        ]);
        assert!(matches!(public.check(), Err(InvalidConfig::ReportInPublic)));
        assert_eq!(
            public.check().unwrap_err().to_string(),
            "report mode lets anyone in; it can't be used with a relay or a public URL"
        );
        serve(&["--public-url", "https://opensecond.example.com"])
            .check()
            .unwrap();
        serve(&["--auth-mode", "report"]).check().unwrap();
    }

    #[test]
    fn relay_region_and_gateway_url_conversions_work() {
        let Command::Serve(config) = parse(&[
            "--relay",
            "wss://relay.example/v1/uplink",
            "--relay-region",
            "eu-central",
        ])
        .unwrap()
        .into_command() else {
            panic!("serve is the default command");
        };
        assert_eq!(config.relay_region.as_deref(), Some("eu-central"));

        let gw = RelayUplink::from_gateway_url("https://eu-central.relay.example/").unwrap();
        assert_eq!(
            gw.url().as_str(),
            "wss://eu-central.relay.example/v1/uplink"
        );
        assert_eq!(gw.domain().as_str(), "eu-central.relay.example");
        assert_eq!(
            gw.directory_base_url().unwrap().as_str(),
            "https://eu-central.relay.example/"
        );

        let local = RelayUplink::from_gateway_url("http://localhost:18980").unwrap();
        assert_eq!(local.url().as_str(), "ws://localhost:18980/v1/uplink");
        assert_eq!(
            local.directory_base_url().unwrap().as_str(),
            "http://localhost:18980/"
        );

        assert!(RelayUplink::from_gateway_url("http://127.0.0.1:18980").is_err());
        assert!(RelayUplink::from_gateway_url("http://public.example").is_err());
        assert!(RelayUplink::from_gateway_url("https://eu.example/sub").is_err());
    }

    #[test]
    fn archive_imports_parses_flags_and_requires_drop_for_vacuum() {
        let Command::ArchiveImports(cfg) = parse(&[
            "archive-imports",
            "--db",
            "/tmp/source.db",
            "--out",
            "/tmp/archive.db",
            "--drop-after-verify",
            "--vacuum",
            "--force",
        ])
        .unwrap()
        .into_command() else {
            panic!("archive-imports was asked for");
        };
        assert_eq!(cfg.db, PathBuf::from("/tmp/source.db"));
        assert_eq!(cfg.out, PathBuf::from("/tmp/archive.db"));
        assert!(cfg.drop_after_verify);
        assert!(cfg.vacuum);
        assert!(cfg.force);

        assert!(
            parse(&[
                "archive-imports",
                "--db",
                "/tmp/source.db",
                "--out",
                "/tmp/archive.db",
                "--vacuum",
            ])
            .is_err()
        );
    }
}
