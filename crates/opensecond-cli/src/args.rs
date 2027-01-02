//! The command line: every command, its arguments and the switches every command takes.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use opensecond_api::tasks::TaskStatus;
use opensecond_install::Browser;

use crate::host_install::LayoutOverrides;

/// Use your ember from the terminal: sign in to a hut, check it, ask, chat and follow tasks.
///
/// Every command prints text for a person, or JSON with `--json`. Exit codes: 0 done, 1 failed
/// (or `doctor` found a problem), 2 a wrong command line, 3 not signed in, 4 the server can't be
/// reached, 5 not found.
#[derive(Debug, Parser)]
#[command(name = "opensecond", version = crate::commands::version::VERSION, about, long_about)]
pub(crate) struct Cli {
    /// What every command takes.
    #[command(flatten)]
    pub(crate) global: Global,
    /// The command.
    #[command(subcommand)]
    pub(crate) command: Command,
}

/// The switches every command takes.
#[derive(Debug, Clone, Args)]
pub(crate) struct Global {
    /// Print JSON instead of text, for scripts.
    #[arg(long, global = true)]
    pub(crate) json: bool,
    /// When to use colour: auto (on a terminal, unless `NO_COLOR` is set), always or never.
    #[arg(long, global = true, value_enum, default_value_t = ColorChoice::Auto)]
    pub(crate) color: ColorChoice,
    /// The hut's server for this command, instead of the one this computer signed in to.
    #[arg(long, global = true, env = "OPENSECOND_SERVER", value_name = "URL")]
    pub(crate) server: Option<String>,
}

/// When to use colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ColorChoice {
    /// On a terminal, unless `NO_COLOR` is set or `TERM` is `dumb`.
    Auto,
    /// Always, even into a pipe.
    Always,
    /// Never.
    Never,
}

/// The commands.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Sign this computer in to a hut, asking for its address and a pairing code.
    Login(LoginArgs),
    /// Sign this computer in with a pairing code or link, without questions (for scripts).
    Pair(PairArgs),
    /// Sign this computer out: off the server, and its session forgotten here.
    Logout(LogoutArgs),
    /// The server, this device, the huts online and the accounts' room left.
    Status,
    /// Check the server, the huts and runners, the accounts, the extension, the clock and TLS,
    /// and say how to fix each problem.
    Doctor(DoctorArgs),
    /// Install `opensecond` binaries, supervisor daemon hooks, and state directories on this host.
    Install(InstallArgs),
    /// Uninstall managed `opensecond` binaries and OS hooks while keeping user data by default.
    Uninstall(UninstallArgs),
    /// Migrate user state atomically from a legacy directory or join/promote from a primary
    /// server (`--join-primary`).
    Migrate(MigrateArgs),
    /// Sealed workspace transfer and primary-role promotion (`code`, `join`, `status`).
    #[command(subcommand)]
    Promote(PromoteCommand),
    /// Self-hosted server provisioning (`providers`, `command`, `cloud-init`, `create`, `status`,
    /// `destroy`).
    #[command(subcommand)]
    Provision(ProvisionCommand),
    /// The huts: the computers your ember works on.
    #[command(subcommand)]
    Huts(HutsCommand),
    /// Distributed multi-machine batch job queue (`submit`, `status`, `log`, `cancel`, `machines`, `lanes`).
    #[command(subcommand)]
    Queue(QueueCommand),
    /// The rooms, with what waits in each and the model answering there.
    Rooms,
    /// The ember's model: the default and each room's, or change one (`model set gemini`,
    /// `model set default --room Work`). A change applies from the room's next message.
    Model(ModelArgs),
    /// Ask once and print the answer as it comes. Reads stdin when it is piped.
    Ask(AskArgs),
    /// Chat line by line, with each answer streamed and your lines kept in a history.
    Chat(ChatArgs),
    /// List tasks: open ones, unless a filter says otherwise.
    Tasks(TasksArgs),
    /// One task: its plan as ticks, what it needs from you, its last activity.
    Task(TaskArgs),
    /// The Spaces on this server, Personal first.
    Spaces,
    /// Query or update Space-scoped memory from the terminal or scripts.
    Memory(MemoryArgs),
    /// Run a stdio JSON-RPC 2.0 MCP bridge to this server's `/mcp/external` gateway.
    Mcp(McpArgs),
    /// Print a ready-to-paste MCP configuration snippet for a coding client.
    Setup(SetupArgs),
    /// This program's version, and the server's when it says it.
    Version,
    /// Print a completion script for a shell.
    Completions(CompletionsArgs),
}

/// `opensecond model`.
#[derive(Debug, Args)]
pub(crate) struct ModelArgs {
    /// Only this room (its number or name).
    #[arg(long, global = true)]
    pub(crate) room: Option<String>,
    /// What to do; left out, show the models.
    #[command(subcommand)]
    pub(crate) command: Option<ModelCommand>,
}

/// `opensecond model …`.
#[derive(Debug, Subcommand)]
pub(crate) enum ModelCommand {
    /// Set the default model (or the room's, with `--room`): `claude`, `gemini`, a model's id
    /// or a word of its name (`neon`); `default` puts the room back on the default.
    Set(ModelSetArgs),
}

/// `opensecond model set`.
#[derive(Debug, Args)]
pub(crate) struct ModelSetArgs {
    /// `claude`, `gemini`, a model's id, a word of its name, or `default`.
    pub(crate) model: String,
    /// The account or plan it runs on.
    #[arg(long)]
    pub(crate) account: Option<String>,
}

/// `opensecond login`.
#[derive(Debug, Args)]
pub(crate) struct LoginArgs {
    /// Where to keep the session: the OS keychain, or a file only this user can read. The
    /// keychain is used when this computer has one that answers.
    #[arg(long, value_enum, env = "OPENSECOND_CREDENTIALS")]
    pub(crate) credentials: Option<CredentialsChoice>,
}

/// `opensecond pair`.
#[derive(Debug, Args)]
pub(crate) struct PairArgs {
    /// A pairing code (`ABCD-EFGH`) made on a signed-in device, or a pairing link
    /// (`https://opensecond.ai/pair#…`), which names the server too.
    #[arg(value_name = "CODE|LINK")]
    pub(crate) code: String,
    /// Where to keep the session.
    #[arg(long, value_enum, env = "OPENSECOND_CREDENTIALS")]
    pub(crate) credentials: Option<CredentialsChoice>,
}

/// Where a session is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum CredentialsChoice {
    /// The OS keychain (the macOS Keychain, the Windows Credential Manager, the Secret Service).
    Keychain,
    /// A file in the config folder that only this user can read (0600).
    File,
}

/// `opensecond logout`.
#[derive(Debug, Args)]
pub(crate) struct LogoutArgs {
    /// Only forget the session here; the server keeps this device's row until it goes stale.
    #[arg(long)]
    pub(crate) here: bool,
}

/// `opensecond huts …`.
#[derive(Debug, Subcommand)]
pub(crate) enum HutsCommand {
    /// Every hut, with its state.
    List,
    /// One hut in full: its machine, its runner and what runs on it.
    Show(HutArgs),
    /// Add a computer as a hut: a one-time code (ten minutes) and the line that installs its
    /// runner and pairs it.
    Add(AddArgs),
    /// Forget a paired hut: its runner's token stops working at once.
    Forget(HutArgs),
}

/// `opensecond huts add`.
#[derive(Debug, Args)]
pub(crate) struct AddArgs {
    /// The address the new computer reaches this server at, when it isn't the one the server
    /// would pick (`https://hut.example.com`).
    #[arg(long, value_name = "URL")]
    pub(crate) reach: Option<String>,
    /// Show the install line as a QR code too.
    #[arg(long)]
    pub(crate) qr: bool,
}

/// One hut, by name.
#[derive(Debug, Args)]
pub(crate) struct HutArgs {
    /// Its name, as `opensecond huts list` shows it.
    pub(crate) name: String,
}

#[cfg(test)]
impl HutArgs {
    pub(crate) fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
        }
    }
}

/// `opensecond ask`.
#[derive(Debug, Args)]
pub(crate) struct AskArgs {
    /// What to ask. With stdin piped, the piped text comes after it. Words that start with
    /// `-` go after `--`.
    #[arg(value_name = "TEXT")]
    pub(crate) text: Vec<String>,
    /// The room to ask in, by name or number; Main when left out.
    #[arg(long, short)]
    pub(crate) room: Option<String>,
    /// How long to wait for the answer, in seconds.
    #[arg(long, default_value_t = 600, value_name = "SECONDS")]
    pub(crate) wait: u64,
    /// Send it and don't wait for the answer.
    #[arg(long)]
    pub(crate) no_wait: bool,
}

/// `opensecond chat`.
#[derive(Debug, Args)]
pub(crate) struct ChatArgs {
    /// The room to chat in, by name or number; Main when left out.
    #[arg(long, short)]
    pub(crate) room: Option<String>,
    /// How long to wait for each answer, in seconds.
    #[arg(long, default_value_t = 600, value_name = "SECONDS")]
    pub(crate) wait: u64,
}

/// `opensecond tasks`.
#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent command-line switches, one flag each"
)]
pub(crate) struct TasksArgs {
    /// Only tasks whose key or title has this.
    pub(crate) search: Option<String>,
    /// Only tasks in these states (more than once, or comma-separated).
    #[arg(long, short, value_enum, value_delimiter = ',')]
    pub(crate) status: Vec<StatusArg>,
    /// Only tasks that wait on you: a question to answer or something to do.
    #[arg(long)]
    pub(crate) needs_me: bool,
    /// Only one project's tasks, by number; `none` for tasks in no project.
    #[arg(long, value_name = "ID|none")]
    pub(crate) project: Option<String>,
    /// Only one owner's tasks (`me`, `assistant`, an agent's name).
    #[arg(long)]
    pub(crate) owner: Option<String>,
    /// Only finished tasks: done or archived.
    #[arg(long, conflicts_with = "all")]
    pub(crate) closed: bool,
    /// Only archived tasks.
    #[arg(long, conflicts_with = "all")]
    pub(crate) archived: bool,
    /// Every task, open or not.
    #[arg(long)]
    pub(crate) all: bool,
    /// The most tasks to list.
    #[arg(long, default_value_t = 30)]
    pub(crate) limit: u32,
}

/// A task's state, as `--status` takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum StatusArg {
    /// Not started.
    Todo,
    /// Being worked on.
    Working,
    /// Waiting on you.
    Waiting,
    /// Done.
    Done,
    /// Archived.
    Archived,
}

impl StatusArg {
    /// The contract's word for it.
    pub(crate) fn status(self) -> TaskStatus {
        match self {
            Self::Todo => TaskStatus::Todo,
            Self::Working => TaskStatus::Working,
            Self::Waiting => TaskStatus::Waiting,
            Self::Done => TaskStatus::Done,
            Self::Archived => TaskStatus::Canceled,
        }
    }
}

/// `opensecond task`.
#[derive(Debug, Args)]
pub(crate) struct TaskArgs {
    /// The task: its number (`212`) or key (`T-212`).
    pub(crate) task: String,
}

/// `opensecond completions`.
#[derive(Debug, Args)]
pub(crate) struct CompletionsArgs {
    /// The shell.
    #[arg(value_enum)]
    pub(crate) shell: clap_complete::Shell,
}

/// `opensecond doctor`.
#[derive(Debug, Clone, Args, Default)]
pub(crate) struct DoctorArgs {
    /// Inspect local host installation health via `install-receipt.json` without talking to a server.
    #[arg(long)]
    pub(crate) host: bool,
    /// Path to Plane 3 runtime state directory containing `install-receipt.json`.
    #[arg(long, value_name = "DIR")]
    pub(crate) state_dir: Option<PathBuf>,
    /// Path to the host secrets directory to audit with `opensecond-vault` posture checks.
    #[arg(long, value_name = "DIR")]
    pub(crate) secrets_dir: Option<PathBuf>,
}

/// Browser choices accepted by `--browser`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum BrowserArg {
    /// Google Chrome.
    Chrome,
    /// Chromium.
    Chromium,
    /// Brave Browser.
    Brave,
    /// Microsoft Edge.
    Edge,
    /// Mozilla Firefox.
    Firefox,
}

impl From<BrowserArg> for Browser {
    fn from(arg: BrowserArg) -> Self {
        match arg {
            BrowserArg::Chrome => Self::Chrome,
            BrowserArg::Chromium => Self::Chromium,
            BrowserArg::Brave => Self::Brave,
            BrowserArg::Edge => Self::Edge,
            BrowserArg::Firefox => Self::Firefox,
        }
    }
}

/// Shared three-plane directory overrides for `install` and `migrate`.
#[derive(Debug, Clone, Args, Default)]
pub(crate) struct HostLayoutArgs {
    /// Override Plane 1 binary installation directory.
    #[arg(long, value_name = "DIR")]
    pub(crate) bin_dir: Option<PathBuf>,
    /// Override Plane 3 user data and secrets directory.
    #[arg(long, value_name = "DIR")]
    pub(crate) data_dir: Option<PathBuf>,
    /// Override Plane 3 user configuration directory.
    #[arg(long, value_name = "DIR")]
    pub(crate) config_dir: Option<PathBuf>,
    /// Override Plane 3 runtime state and receipt directory.
    #[arg(long, value_name = "DIR")]
    pub(crate) state_dir: Option<PathBuf>,
    /// Override Plane 3 cache directory.
    #[arg(long, value_name = "DIR")]
    pub(crate) cache_dir: Option<PathBuf>,
    /// Override Plane 2 supervisor unit or task definition directory.
    #[arg(long, value_name = "DIR")]
    pub(crate) unit_dir: Option<PathBuf>,
    /// Override Plane 2 CLI symlink shim directory.
    #[arg(long, value_name = "DIR")]
    pub(crate) shim_dir: Option<PathBuf>,
    /// Skip creating a CLI symlink shim.
    #[arg(long)]
    pub(crate) no_shim: bool,
}

impl HostLayoutArgs {
    /// Converts CLI overrides into `LayoutOverrides`.
    pub(crate) fn to_overrides(&self) -> LayoutOverrides {
        LayoutOverrides {
            bin_dir: self.bin_dir.clone(),
            data_dir: self.data_dir.clone(),
            config_dir: self.config_dir.clone(),
            state_dir: self.state_dir.clone(),
            cache_dir: self.cache_dir.clone(),
            unit_dir: self.unit_dir.clone(),
            shim_dir: self.shim_dir.clone(),
            no_shim: self.no_shim,
        }
    }
}

/// `opensecond install`.
#[derive(Debug, Args)]
pub(crate) struct InstallArgs {
    /// Preview planned lifecycle actions without mutating the host.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Shared three-plane directory overrides.
    #[command(flatten)]
    pub(crate) layout: HostLayoutArgs,
    /// Path to an `opensecond-server` executable to install alongside `opensecond`.
    #[arg(long, value_name = "PATH")]
    pub(crate) server_bin: Option<PathBuf>,
    /// Skip installing or enabling the root supervisor daemon service unit.
    #[arg(long)]
    pub(crate) no_service: bool,
    /// Chromium-family extension origin allowed for Native Messaging (`chrome-extension://.../`).
    #[arg(long = "native-messaging-origin", value_name = "ORIGIN")]
    pub(crate) native_messaging_origins: Vec<String>,
    /// Firefox extension ID allowed for Native Messaging.
    #[arg(long = "native-messaging-firefox-id", value_name = "ID")]
    pub(crate) native_messaging_firefox_ids: Vec<String>,
    /// Restrict Native Messaging registration to the named browsers (repeatable).
    #[arg(long = "browser", value_enum, value_name = "BROWSER")]
    pub(crate) browsers: Vec<BrowserArg>,
    /// Legacy service unit name to stop, disable, and delete during reconciliation (repeatable).
    #[arg(long = "retire-unit", value_name = "UNIT")]
    pub(crate) retire_units: Vec<String>,
    /// Overwrite existing unmanaged files at managed target paths.
    #[arg(long)]
    pub(crate) overwrite: bool,
}

/// `opensecond uninstall`.
#[derive(Debug, Args)]
pub(crate) struct UninstallArgs {
    /// Preview teardown actions without mutating the host.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Path to Plane 3 runtime state directory containing `install-receipt.json`.
    #[arg(long, value_name = "DIR")]
    pub(crate) state_dir: Option<PathBuf>,
    /// Delete Plane 3 user data, config, state, and cache directories recursively too.
    #[arg(long)]
    pub(crate) purge_data: bool,
}

/// `opensecond migrate`.
#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent command-line switches, one flag each"
)]
pub(crate) struct MigrateArgs {
    /// Existing legacy data or application directory to migrate from.
    #[arg(
        long,
        value_name = "LEGACY_DIR",
        required_unless_present = "join_primary",
        conflicts_with = "join_primary"
    )]
    pub(crate) from: Option<PathBuf>,
    /// Sealed workspace transfer code (`oswt_...` or `<url>#oswt_...`) for server-to-server
    /// workspace hydration and primary promotion.
    #[arg(long = "join-primary", value_name = "CODE")]
    pub(crate) join_primary: Option<String>,
    /// Source primary URL when `--join-primary` passes a bare transfer code.
    #[arg(long = "primary-url", value_name = "URL")]
    pub(crate) primary_url: Option<String>,
    /// Optional relay directory base URL for primary promotion cutover.
    #[arg(long = "directory-url", value_name = "URL")]
    pub(crate) directory_url: Option<String>,
    /// Optional relay domain for signed identity handover verification.
    #[arg(long = "relay-domain", value_name = "DOMAIN")]
    pub(crate) relay_domain: Option<String>,
    /// Optional account bearer token for relay directory cutover calls.
    #[arg(long = "account-token", value_name = "TOKEN")]
    pub(crate) account_token: Option<String>,
    /// Hydrate workspace data without promoting this server to primary.
    #[arg(long = "no-promote")]
    pub(crate) no_promote: bool,
    /// Replace target `machine.key` if included in the sealed bundle.
    #[arg(long = "restore-machine-key")]
    pub(crate) restore_machine_key: bool,
    /// Start the migration job and return immediately without following SSE progress.
    #[arg(long = "no-follow")]
    pub(crate) no_follow: bool,
    /// Preview migration steps and rollback plan without mutating the host.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Shared three-plane directory overrides.
    #[command(flatten)]
    pub(crate) layout: HostLayoutArgs,
    /// Path to an `opensecond-server` executable to install alongside `opensecond`.
    #[arg(long, value_name = "PATH")]
    pub(crate) server_bin: Option<PathBuf>,
    /// Skip installing or enabling the root supervisor daemon service unit.
    #[arg(long)]
    pub(crate) no_service: bool,
    /// Directory receiving pre-migration snapshot blobs and `snapshot.json`.
    #[arg(long, value_name = "DIR")]
    pub(crate) snapshot_dir: Option<PathBuf>,
    /// Previous application identifier recorded in migration metadata.
    #[arg(long, value_name = "APP_ID")]
    pub(crate) from_app_id: Option<String>,
    /// Explicit identifier for this migration run.
    #[arg(long, value_name = "ID")]
    pub(crate) migration_id: Option<String>,
    /// Legacy service unit name to stop, disable, and retire (repeatable).
    #[arg(long = "retire-unit", value_name = "UNIT")]
    pub(crate) retire_units: Vec<String>,
}

/// `opensecond promote …`.
#[derive(Debug, Subcommand)]
pub(crate) enum PromoteCommand {
    /// Mint a single-use sealed workspace transfer code on the signed-in primary.
    Code(PromoteCodeArgs),
    /// Pull, verify, restore, and promote this server from a single-use transfer code.
    Join(JoinPrimaryArgs),
    /// Check or follow the progress of a running workspace migration job.
    Status(PromoteStatusArgs),
}

/// `opensecond promote code`.
#[derive(Debug, Args)]
pub(crate) struct PromoteCodeArgs {
    /// Lifetime of the single-use code in seconds (`60..=3600`).
    #[arg(long, value_name = "SECONDS")]
    pub(crate) ttl: Option<u64>,
    /// Bundle the server's `machine.key` identity continuity envelope into the sealed export.
    #[arg(long)]
    pub(crate) include_machine_key: bool,
    /// Explicit reachable URL advertised for the target to pull from.
    #[arg(long, value_name = "URL")]
    pub(crate) source_url: Option<String>,
}

/// `opensecond promote join`.
#[derive(Debug, Args)]
pub(crate) struct JoinPrimaryArgs {
    /// Single-use transfer code (`oswt_...` or `<url>#oswt_...`).
    pub(crate) code: String,
    /// Source primary URL when `CODE` has no `<url>#` prefix.
    #[arg(long = "primary-url", value_name = "URL")]
    pub(crate) primary_url: Option<String>,
    /// Optional relay directory HTTP/HTTPS base URL for primary promotion cutover.
    #[arg(long = "directory-url", value_name = "URL")]
    pub(crate) directory_url: Option<String>,
    /// Optional relay domain for signed identity handover verification.
    #[arg(long = "relay-domain", value_name = "DOMAIN")]
    pub(crate) relay_domain: Option<String>,
    /// Optional account bearer token for relay directory cutover calls.
    #[arg(long = "account-token", value_name = "TOKEN")]
    pub(crate) account_token: Option<String>,
    /// Hydrate workspace data without promoting this server to primary.
    #[arg(long = "no-promote")]
    pub(crate) no_promote: bool,
    /// Replace target `machine.key` if included in the sealed bundle.
    #[arg(long = "restore-machine-key")]
    pub(crate) restore_machine_key: bool,
    /// Return after starting the job without streaming SSE progress events.
    #[arg(long = "no-follow")]
    pub(crate) no_follow: bool,
}

/// `opensecond promote status`.
#[derive(Debug, Args)]
pub(crate) struct PromoteStatusArgs {
    /// Migration job id (`mig_...`).
    pub(crate) id: String,
    /// Follow live SSE events until completion if the job is still running.
    #[arg(long)]
    pub(crate) follow: bool,
}

/// Self-hosting cloud/API provider choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ProvisionCloudProviderArg {
    /// Hetzner Cloud (`HCLOUD_TOKEN`).
    Hetzner,
    /// `DigitalOcean` (`DO_API_TOKEN`).
    #[value(name = "digitalocean", alias = "digital_ocean")]
    DigitalOcean,
}

/// Self-hosting target choice for template rendering (`cloud-init`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ProvisionProviderArg {
    /// Hetzner Cloud.
    Hetzner,
    /// `DigitalOcean`.
    #[value(name = "digitalocean", alias = "digital_ocean")]
    DigitalOcean,
    /// Generic Linux host.
    #[value(name = "generic-linux", alias = "generic_linux")]
    GenericLinux,
}

/// `opensecond provision …`.
#[derive(Debug, Subcommand)]
pub(crate) enum ProvisionCommand {
    /// List supported self-hosting providers, allow-listed regions, and sizes.
    Providers,
    /// Print the one-line `curl ... | sudo sh` command for an existing Linux/macOS host.
    Command(ProvisionCommandArgs),
    /// Render deterministic hardened cloud-init YAML without calling any cloud provider API.
    CloudInit(ProvisionCloudInitArgs),
    /// Provision a hardened OpenSecond cloud server on Hetzner or `DigitalOcean`.
    Create(ProvisionCreateArgs),
    /// Show provisioning run status (or list runs when `ID` is omitted).
    Status(ProvisionStatusArgs),
    /// Cancel an active provisioning run or destroy its cloud server.
    Destroy(ProvisionDestroyArgs),
}

/// `opensecond provision command`.
#[derive(Debug, Args)]
pub(crate) struct ProvisionCommandArgs {
    /// Mint a single-use Wave 3A transfer code on the server and embed `--join-primary`.
    #[arg(long = "join-primary")]
    pub(crate) join_primary: bool,
    /// Explicit `--join-primary` transfer code (`oswt_...`).
    #[arg(long = "join-primary-code", value_name = "CODE")]
    pub(crate) join_primary_code: Option<String>,
    /// Lifetime of a newly minted `--join-primary` code in seconds (`60..=3600`).
    #[arg(long = "join-ttl", value_name = "SECONDS")]
    pub(crate) join_ttl: Option<u64>,
    /// Include `machine.key` continuity envelope when minting a `--join-primary` code.
    #[arg(long = "include-machine-key")]
    pub(crate) include_machine_key: bool,
    /// OpenSecond release version (`0.1.0-alpha.19`); omitted uses latest.
    #[arg(long, value_name = "VERSION")]
    pub(crate) version: Option<String>,
    /// Custom HTTPS installer URL mirror.
    #[arg(long = "installer-url", value_name = "URL")]
    pub(crate) installer_url: Option<String>,
}

/// `opensecond provision cloud-init`.
#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "clap boolean CLI flags map cleanly to provisioning options"
)]
pub(crate) struct ProvisionCloudInitArgs {
    /// Target provider (`hetzner`, `digitalocean`, or `generic-linux`).
    #[arg(long, value_enum, default_value_t = ProvisionProviderArg::Hetzner)]
    pub(crate) provider: ProvisionProviderArg,
    /// Region slug (for example `ash`, `nyc3`).
    #[arg(long, value_name = "REGION")]
    pub(crate) region: Option<String>,
    /// Size slug (for example `cpx21`, `s-2vcpu-4gb`).
    #[arg(long, value_name = "SIZE")]
    pub(crate) size: Option<String>,
    /// RFC 1123 hostname (domain names enable automatic Caddy TLS).
    #[arg(long, value_name = "HOSTNAME")]
    pub(crate) hostname: String,
    /// OpenSSH public key line authorized for root (repeatable).
    #[arg(long = "ssh-key", value_name = "PUBLIC_KEY")]
    pub(crate) ssh_keys: Vec<String>,
    /// File containing OpenSSH public key lines (repeatable).
    #[arg(long = "ssh-key-file", value_name = "PATH")]
    pub(crate) ssh_key_files: Vec<PathBuf>,
    /// Mint a single-use Wave 3A transfer code on the server and embed it into cloud-init.
    #[arg(long = "join-primary")]
    pub(crate) join_primary: bool,
    /// Explicit `--join-primary` transfer code (`oswt_...`).
    #[arg(long = "join-primary-code", value_name = "CODE")]
    pub(crate) join_primary_code: Option<String>,
    /// Lifetime of a newly minted `--join-primary` code in seconds (`60..=3600`).
    #[arg(long = "join-ttl", value_name = "SECONDS")]
    pub(crate) join_ttl: Option<u64>,
    /// Include `machine.key` continuity envelope when minting a `--join-primary` code.
    #[arg(long = "include-machine-key")]
    pub(crate) include_machine_key: bool,
    /// Put `/var/lib/opensecond` on a LUKS2-encrypted data volume.
    #[arg(long = "encrypted-data-volume")]
    pub(crate) encrypted_data_volume: bool,
    /// Enable provider automatic backups.
    #[arg(long)]
    pub(crate) backups: bool,
    /// OpenSecond release version (`0.1.0-alpha.19`); omitted uses latest.
    #[arg(long, value_name = "VERSION")]
    pub(crate) version: Option<String>,
}

/// `opensecond provision create`.
#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "clap boolean CLI flags map cleanly to provisioning options"
)]
pub(crate) struct ProvisionCreateArgs {
    /// Cloud provider (`hetzner` or `digitalocean`).
    #[arg(long, value_enum)]
    pub(crate) provider: ProvisionCloudProviderArg,
    /// Allow-listed region slug (`ash`, `nyc3`, ...).
    #[arg(long, value_name = "REGION")]
    pub(crate) region: String,
    /// Allow-listed server size slug (`cpx21`, `s-2vcpu-4gb`, ...).
    #[arg(long, value_name = "SIZE")]
    pub(crate) size: String,
    /// Lowercase RFC 1123 hostname (domain names enable automatic Caddy TLS).
    #[arg(long, value_name = "HOSTNAME")]
    pub(crate) hostname: String,
    /// OpenSSH public key line authorized for root (repeatable).
    #[arg(long = "ssh-key", value_name = "PUBLIC_KEY")]
    pub(crate) ssh_keys: Vec<String>,
    /// File containing OpenSSH public key lines (repeatable).
    #[arg(long = "ssh-key-file", value_name = "PATH")]
    pub(crate) ssh_key_files: Vec<PathBuf>,
    /// Mint a single-use Wave 3A transfer code on the server so the new host joins as primary.
    #[arg(long = "join-primary")]
    pub(crate) join_primary: bool,
    /// Explicit `--join-primary` transfer code (`oswt_...`).
    #[arg(long = "join-primary-code", value_name = "CODE")]
    pub(crate) join_primary_code: Option<String>,
    /// Lifetime of a newly minted `--join-primary` code in seconds (`60..=3600`).
    #[arg(long = "join-ttl", value_name = "SECONDS")]
    pub(crate) join_ttl: Option<u64>,
    /// Include `machine.key` continuity envelope when minting a `--join-primary` code.
    #[arg(long = "include-machine-key")]
    pub(crate) include_machine_key: bool,
    /// Put `/var/lib/opensecond` on a LUKS2-encrypted data volume.
    #[arg(long = "encrypted-data-volume")]
    pub(crate) encrypted_data_volume: bool,
    /// Enable provider automatic backups.
    #[arg(long)]
    pub(crate) backups: bool,
    /// OpenSecond release version (`0.1.0-alpha.19`); omitted uses latest.
    #[arg(long, value_name = "VERSION")]
    pub(crate) version: Option<String>,
    /// Keep the cloud server running if provisioning fails (disabled by default: auto-rollback).
    #[arg(long = "keep-on-failure")]
    pub(crate) keep_on_failure: bool,
    /// Read the provider API token (`DO_API_TOKEN` / `HCLOUD_TOKEN`) from standard input.
    #[arg(long = "token-stdin")]
    pub(crate) token_stdin: bool,
    /// Return immediately after starting the run instead of streaming SSE progress.
    #[arg(long = "no-follow")]
    pub(crate) no_follow: bool,
}

/// `opensecond provision status`.
#[derive(Debug, Args)]
pub(crate) struct ProvisionStatusArgs {
    /// Provisioning run id (`prov_...`); omitted lists all recorded runs.
    pub(crate) id: Option<String>,
    /// Stream live SSE progress events until the run reaches a terminal stage.
    #[arg(short, long)]
    pub(crate) follow: bool,
}

/// `opensecond provision destroy`.
#[derive(Debug, Args)]
pub(crate) struct ProvisionDestroyArgs {
    /// Provisioning run id (`prov_...`).
    pub(crate) id: String,
    /// Cloud provider (`hetzner` or `digitalocean`), optional when inferred from the run record.
    #[arg(long, value_enum)]
    pub(crate) provider: Option<ProvisionCloudProviderArg>,
    /// Read the provider API token (`DO_API_TOKEN` / `HCLOUD_TOKEN`) from standard input.
    #[arg(long = "token-stdin")]
    pub(crate) token_stdin: bool,
    /// Also delete the non-secret run record after destroying the server.
    #[arg(long)]
    pub(crate) delete: bool,
}

/// `opensecond queue …`.
#[derive(Debug, Subcommand)]
pub(crate) enum QueueCommand {
    /// Submit a build, test, Playwright, mobile, or GPU command to the shared fleet queue.
    Submit(Box<QueueSubmitArgs>),
    /// Show the fleet queue overview or one job's detailed status and per-machine blockers.
    Status(QueueStatusArgs),
    /// Read or follow a job's secret-redacted output log.
    Log(QueueLogArgs),
    /// Cancel a queued or running job.
    Cancel(QueueCancelArgs),
    /// List paired queue machines or switch a machine on/off.
    Machines(QueueMachinesArgs),
    /// List fairness lanes or pause/resume a lane.
    Lanes(QueueLanesArgs),
}

/// `opensecond queue submit`.
#[derive(Debug, Args)]
pub(crate) struct QueueSubmitArgs {
    /// Fairness lane name (defaults to `default`).
    #[arg(long)]
    pub(crate) lane: Option<String>,
    /// Priority tier (`top`, `high`, `normal`, `background`).
    #[arg(long)]
    pub(crate) priority: Option<String>,
    /// Workload kind (`check`, `unit`, `spec`, `build`, `measure`, `gate`, `mobile`, `custom`).
    #[arg(long)]
    pub(crate) kind: Option<String>,
    /// Requested core ceiling (`1..=64`).
    #[arg(long, default_value_t = 2)]
    pub(crate) cores: u16,
    /// Initial duration estimate in minutes (`1..=1440`).
    #[arg(long, default_value_t = 5)]
    pub(crate) minutes: u16,
    /// Hard watchdog timeout in minutes (required for `--exclusive`).
    #[arg(long = "max-minutes")]
    pub(crate) max_minutes: Option<u16>,
    /// Hard required capabilities (repeatable, e.g., `--needs browser --needs gpu`).
    #[arg(long)]
    pub(crate) needs: Vec<String>,
    /// Soft preferred capabilities (repeatable, e.g., `--prefers gpu`).
    #[arg(long)]
    pub(crate) prefers: Vec<String>,
    /// GPU pages requested when needing or preferring `gpu`.
    #[arg(long = "gpu-pages")]
    pub(crate) gpu_pages: Option<u16>,
    /// Drain an entire machine before starting (requires `--max-minutes`).
    #[arg(long)]
    pub(crate) exclusive: bool,
    /// Pin execution to one specific paired machine name.
    #[arg(long)]
    pub(crate) pin: Option<String>,
    /// Start only after this predecessor job exits 0.
    #[arg(long)]
    pub(crate) after: Option<String>,
    /// Start after this predecessor job ends (regardless of exit code).
    #[arg(long = "after-end")]
    pub(crate) after_end: Option<String>,
    /// Pin to whichever machine runs the referenced job.
    #[arg(long)]
    pub(crate) same: Option<String>,
    /// Replace any older queued job sharing this deduplication key.
    #[arg(long = "replace-key")]
    pub(crate) replace_key: Option<String>,
    /// Source mode (`commit` or `workspace`).
    #[arg(long)]
    pub(crate) mode: Option<String>,
    /// Git repository URL/slug for `--mode commit`.
    #[arg(long)]
    pub(crate) repo: Option<String>,
    /// Exact commit SHA for `--mode commit`.
    #[arg(long)]
    pub(crate) commit: Option<String>,
    /// Local workspace path for `--mode workspace`.
    #[arg(long)]
    pub(crate) workspace: Option<String>,
    /// Artifact globs to collect on completion (repeatable).
    #[arg(long)]
    pub(crate) keep: Vec<String>,
    /// Block until the job finishes and exit non-zero if it fails.
    #[arg(long)]
    pub(crate) wait: bool,
    /// Command to execute on the selected runner (pass after `--`).
    #[arg(last = true, required = true)]
    pub(crate) command: Vec<String>,
}

/// `opensecond queue status`.
#[derive(Debug, Args)]
pub(crate) struct QueueStatusArgs {
    /// Optional job id to inspect in detail.
    pub(crate) id: Option<String>,
}

/// `opensecond queue log`.
#[derive(Debug, Args)]
pub(crate) struct QueueLogArgs {
    /// Job id whose redacted log to read.
    pub(crate) id: String,
    /// Keep polling until the job finishes.
    #[arg(short, long)]
    pub(crate) follow: bool,
}

/// `opensecond queue cancel`.
#[derive(Debug, Args)]
pub(crate) struct QueueCancelArgs {
    /// Job id to cancel.
    pub(crate) id: String,
}

/// `opensecond queue machines`.
#[derive(Debug, Args)]
pub(crate) struct QueueMachinesArgs {
    /// Switch this paired machine ON for queue placement.
    #[arg(long, conflicts_with = "off")]
    pub(crate) on: Option<String>,
    /// Switch this paired machine OFF for queue placement.
    #[arg(long, conflicts_with = "on")]
    pub(crate) off: Option<String>,
}

/// `opensecond queue lanes`.
#[derive(Debug, Args)]
pub(crate) struct QueueLanesArgs {
    /// Pause dispatching waiting jobs from this fairness lane.
    #[arg(long, conflicts_with = "resume")]
    pub(crate) pause: Option<String>,
    /// Resume dispatching waiting jobs from this fairness lane.
    #[arg(long, conflicts_with = "pause")]
    pub(crate) resume: Option<String>,
}

/// Supported coding agent clients for `opensecond setup <client>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum SetupClient {
    /// T3 Code.
    T3code,
    /// Claude Code.
    Claude,
    /// Cursor.
    Cursor,
    /// Antigravity.
    Agy,
    /// Zed.
    Zed,
    /// Codex.
    Codex,
}

/// `opensecond mcp`.
#[derive(Debug, Clone, Args)]
pub(crate) struct McpArgs {
    /// Inbound client bearer token (`osmcp_…`), or set `OPENSECOND_INBOUND_TOKEN`.
    #[arg(long, env = "OPENSECOND_INBOUND_TOKEN")]
    pub(crate) token: Option<String>,
    /// Default Space ID injected when a tool call omits `space`.
    #[arg(long)]
    pub(crate) space: Option<i64>,
    /// Search across all caller-authorized opted-in Spaces by default on `memory_recall` and
    /// `memory_profile`.
    #[arg(long)]
    pub(crate) all_spaces: bool,
    /// Refuse mutating tool calls locally before forwarding to the server.
    #[arg(long)]
    pub(crate) readonly: bool,
}

/// `opensecond setup <client>`.
#[derive(Debug, Clone, Args)]
pub(crate) struct SetupArgs {
    /// Client target to render configuration for.
    #[arg(value_enum)]
    pub(crate) client: SetupClient,
    /// Binary name or absolute path placed in stdio snippets.
    #[arg(long, default_value = "opensecond")]
    pub(crate) binary: String,
    /// Optional default Space ID passed to `opensecond mcp`.
    #[arg(long)]
    pub(crate) space: Option<i64>,
    /// Enable `--all-spaces` cross-Space recall by default.
    #[arg(long)]
    pub(crate) all_spaces: bool,
    /// Enforce `--readonly` in the stdio bridge.
    #[arg(long)]
    pub(crate) readonly: bool,
    /// Emit direct Streamable HTTP config targeting `/mcp/external` instead of stdio.
    #[arg(long)]
    pub(crate) http: bool,
}

/// `opensecond memory <subcommand>`.
#[derive(Debug, Clone, Args)]
pub(crate) struct MemoryArgs {
    /// Inbound client bearer token (`osmcp_…`), or set `OPENSECOND_INBOUND_TOKEN`.
    #[arg(long, global = true, env = "OPENSECOND_INBOUND_TOKEN")]
    pub(crate) token: Option<String>,
    /// Target Space ID (defaults to the inbound grant's first Space).
    #[arg(long, global = true)]
    pub(crate) space: Option<i64>,
    /// Memory action.
    #[command(subcommand)]
    pub(crate) command: MemoryCommand,
}

/// Subcommands under `opensecond memory`.
#[derive(Debug, Clone, Subcommand)]
pub(crate) enum MemoryCommand {
    /// Read the synthesized non-sensitive owner profile.
    Profile(MemoryProfileArgs),
    /// Search memory by words and meaning.
    Recall(MemoryRecallArgs),
    /// Store or update a non-sensitive fact.
    Remember(MemoryRememberArgs),
    /// List stored facts.
    Facts(MemoryFactsArgs),
    /// Forget a non-sensitive fact by ID.
    Forget(MemoryForgetArgs),
}

/// `opensecond memory profile`.
#[derive(Debug, Clone, Args)]
pub(crate) struct MemoryProfileArgs {
    /// Optional project name to include its slice.
    #[arg(long)]
    pub(crate) project: Option<String>,
    /// Synthesize across all authorized opted-in Spaces.
    #[arg(long)]
    pub(crate) all_spaces: bool,
}

/// `opensecond memory recall`.
#[derive(Debug, Clone, Args)]
pub(crate) struct MemoryRecallArgs {
    /// Search query.
    pub(crate) query: String,
    /// Maximum hits (1..=30).
    #[arg(long, default_value_t = 8)]
    pub(crate) limit: usize,
    /// Optional source filter (`session`, `summary`, `chat`, `task`, `fact`, `voice`, `note`).
    #[arg(long)]
    pub(crate) source: Option<String>,
    /// Only pieces at or after this ISO date or instant.
    #[arg(long)]
    pub(crate) since: Option<String>,
    /// Only pieces at or before this ISO date or instant.
    #[arg(long)]
    pub(crate) until: Option<String>,
    /// Search across all authorized opted-in Spaces.
    #[arg(long)]
    pub(crate) all_spaces: bool,
}

/// `opensecond memory remember`.
#[derive(Debug, Clone, Args)]
pub(crate) struct MemoryRememberArgs {
    /// Fact content text.
    pub(crate) text: String,
    /// Short display title.
    #[arg(long)]
    pub(crate) title: String,
    /// Category (`people`, `work`, `preferences`, `home`, `projects`).
    #[arg(long, default_value = "work")]
    pub(crate) category: String,
    /// Optional project name.
    #[arg(long)]
    pub(crate) project: Option<String>,
    /// Optional source provenance label.
    #[arg(long)]
    pub(crate) source: Option<String>,
}

/// `opensecond memory facts`.
#[derive(Debug, Clone, Args)]
pub(crate) struct MemoryFactsArgs {
    /// Optional category filter.
    #[arg(long)]
    pub(crate) category: Option<String>,
}

/// `opensecond memory forget`.
#[derive(Debug, Clone, Args)]
pub(crate) struct MemoryForgetArgs {
    /// Fact identifier to forget.
    pub(crate) id: String,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::*;

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn json_and_server_go_anywhere_on_the_line() {
        let cli =
            Cli::try_parse_from(["opensecond", "tasks", "--json", "--server", "http://h"]).unwrap();
        assert!(cli.global.json);
        assert_eq!(cli.global.server.as_deref(), Some("http://h"));
    }

    #[test]
    fn statuses_come_comma_separated_or_repeated() {
        let cli = Cli::try_parse_from(["opensecond", "tasks", "-s", "todo,working", "-s", "done"])
            .unwrap();
        let Command::Tasks(tasks) = cli.command else {
            panic!("tasks")
        };
        assert_eq!(
            tasks.status,
            [StatusArg::Todo, StatusArg::Working, StatusArg::Done]
        );
    }

    #[test]
    fn switches_after_the_question_stay_switches() {
        let cli = Cli::try_parse_from(["opensecond", "ask", "ping", "--json"]).unwrap();
        let Command::Ask(ask) = cli.command else {
            panic!("ask")
        };
        assert_eq!(ask.text, ["ping"]);
        assert!(cli.global.json);
    }

    #[test]
    fn ask_takes_its_words_unquoted() {
        let cli =
            Cli::try_parse_from(["opensecond", "ask", "-r", "Work", "what", "broke?"]).unwrap();
        let Command::Ask(ask) = cli.command else {
            panic!("ask")
        };
        assert_eq!(
            (ask.text.join(" "), ask.room.as_deref()),
            ("what broke?".to_owned(), Some("Work"))
        );
    }

    #[test]
    fn lifecycle_commands_parse_flags_and_json() {
        let install = Cli::try_parse_from([
            "opensecond",
            "install",
            "--dry-run",
            "--json",
            "--bin-dir",
            "/srv/app/bin",
            "--data-dir",
            "/srv/app/data",
            "--config-dir",
            "/srv/app/config",
            "--state-dir",
            "/srv/app/state",
            "--cache-dir",
            "/srv/app/cache",
            "--native-messaging-origin",
            "chrome-extension://knldjmfmopnpolahpmmgbagdohdnhkik/",
            "--browser",
            "chrome",
            "--retire-unit",
            "legacy.service",
        ])
        .unwrap();
        assert!(install.global.json);
        let Command::Install(install_args) = install.command else {
            panic!("install")
        };
        assert!(install_args.dry_run);
        assert_eq!(install_args.retire_units, ["legacy.service"]);
        assert_eq!(install_args.browsers, [BrowserArg::Chrome]);

        let uninstall = Cli::try_parse_from([
            "opensecond",
            "uninstall",
            "--purge-data",
            "--dry-run",
            "--state-dir",
            "/srv/app/state",
        ])
        .unwrap();
        let Command::Uninstall(uninstall_args) = uninstall.command else {
            panic!("uninstall")
        };
        assert!(uninstall_args.purge_data);
        assert!(uninstall_args.dry_run);

        let migrate = Cli::try_parse_from([
            "opensecond",
            "migrate",
            "--from",
            "/srv/legacy",
            "--state-dir",
            "/srv/app/state",
            "--snapshot-dir",
            "/srv/app/snap",
            "--retire-unit",
            "legacy.service",
        ])
        .unwrap();
        let Command::Migrate(migrate_args) = migrate.command else {
            panic!("migrate")
        };
        assert_eq!(migrate_args.from, Some(PathBuf::from("/srv/legacy")));
        assert_eq!(migrate_args.retire_units, ["legacy.service"]);

        let doctor_host = Cli::try_parse_from([
            "opensecond",
            "doctor",
            "--host",
            "--state-dir",
            "/srv/s",
            "--secrets-dir",
            "/srv/sec",
        ])
        .unwrap();
        let Command::Doctor(doctor_args) = doctor_host.command else {
            panic!("doctor")
        };
        assert!(doctor_args.host);
        assert_eq!(doctor_args.state_dir, Some(PathBuf::from("/srv/s")));
        assert_eq!(doctor_args.secrets_dir, Some(PathBuf::from("/srv/sec")));
    }

    #[test]
    fn promote_and_migrate_join_commands_parse_cleanly() {
        let promote_code =
            Cli::try_parse_from(["opensecond", "promote", "code", "--ttl", "600"]).unwrap();
        assert!(matches!(
            promote_code.command,
            Command::Promote(PromoteCommand::Code(_))
        ));

        let migrate_join = Cli::try_parse_from([
            "opensecond",
            "migrate",
            "--join-primary",
            "https://primary.example.com#oswt_1234567890",
            "--directory-url",
            "https://relay.example.com",
        ])
        .unwrap();
        let Command::Migrate(join_args) = migrate_join.command else {
            panic!("migrate join")
        };
        assert_eq!(
            join_args.join_primary.as_deref(),
            Some("https://primary.example.com#oswt_1234567890")
        );
        assert!(join_args.from.is_none());
    }

    #[test]
    fn provision_commands_parse_cleanly() {
        let providers = Cli::try_parse_from(["opensecond", "provision", "providers"]).unwrap();
        assert!(matches!(
            providers.command,
            Command::Provision(ProvisionCommand::Providers)
        ));

        let cmd = Cli::try_parse_from([
            "opensecond",
            "provision",
            "command",
            "--join-primary",
            "--join-ttl",
            "600",
        ])
        .unwrap();
        assert!(matches!(
            cmd.command,
            Command::Provision(ProvisionCommand::Command(_))
        ));

        let create = Cli::try_parse_from([
            "opensecond",
            "provision",
            "create",
            "--provider",
            "digitalocean",
            "--region",
            "nyc3",
            "--size",
            "s-2vcpu-4gb",
            "--hostname",
            "opensecond.example.com",
            "--ssh-key",
            "ssh-ed25519 AAAA ops@example.com",
            "--join-primary",
        ])
        .unwrap();
        let Command::Provision(ProvisionCommand::Create(args)) = create.command else {
            panic!("provision create");
        };
        assert_eq!(args.provider, ProvisionCloudProviderArg::DigitalOcean);
        assert!(args.join_primary);

        let destroy = Cli::try_parse_from([
            "opensecond",
            "provision",
            "destroy",
            "prov_123",
            "--delete",
            "--token-stdin",
        ])
        .unwrap();
        let Command::Provision(ProvisionCommand::Destroy(args)) = destroy.command else {
            panic!("provision destroy");
        };
        assert_eq!(args.id, "prov_123");
        assert!(args.delete);
        assert!(args.token_stdin);
    }
}
