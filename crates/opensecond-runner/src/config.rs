//! The runner's settings: where its files live, its name on the server, the server's address,
//! its token, the port it listens on, the worktrees, the account groups and the instructions
//! its sessions get.
//!
//! Everything comes from one JSON file in the runner's home (`config.json`), with a few
//! environment variables on top for service managers and tests. Nothing about one
//! installation is written in the code.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

use crate::relay::RelayRoute;

/// The settings file's name in the runner's home.
pub const CONFIG_FILE: &str = "config.json";
/// The runner's API port when none is set.
pub const DEFAULT_PORT: u16 = 8806;
/// The largest file taken in or sent out when none is set: 200 MiB.
pub const DEFAULT_MAX_FILE: u64 = 200 * 1024 * 1024;
/// How often a machine sample goes to the server when none is set, in milliseconds.
pub const DEFAULT_MACHINE_EVERY_MS: u64 = 20_000;

/// A runner name the server takes: letters, digits, `-` and `_`, 1 to 40 of them.
static NAME: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,40}$").ok());

/// Whether `name` is one the server takes as a runner's name.
#[must_use]
pub fn is_runner_name(name: &str) -> bool {
    NAME.as_ref().is_some_and(|re| re.is_match(name))
}

/// Work that belongs to a group (a client, a team): a session is in it when its project or the
/// folder it was asked to start in matches.
#[derive(Debug, Clone)]
pub struct Group {
    /// Matched case-insensitively against the session's project name.
    pub projects: Option<Regex>,
    /// Matched case-insensitively against the folder the session was asked to start in.
    pub folders: Option<Regex>,
}

impl Group {
    /// Whether work with this project and folder is in the group.
    #[must_use]
    pub fn holds(&self, project: Option<&str>, folder: Option<&str>) -> bool {
        let hit = |re: &Option<Regex>, s: Option<&str>| matches!((re, s), (Some(re), Some(s)) if re.is_match(s));
        hit(&self.projects, project) || hit(&self.folders, folder)
    }
}

/// Text added to every session's system prompt, after the agent's own.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Instructions {
    /// For sessions the assistant opens for work (replaces the default).
    pub work: Option<String>,
    /// For the owner's own sessions, opened and driven from an app (replaces the default).
    pub direct: Option<String>,
    /// About this machine (what it has, what to leave alone), for both.
    pub machine: Option<String>,
}

/// The runner's settings, resolved: every path absolute, every default filled in.
#[derive(Debug, Clone)]
pub struct Config {
    /// The runner's home: its database, providers file, inboxes and secrets.
    pub home: PathBuf,
    /// The user's home folder (where `~` points, and the agent's default folder lives).
    pub user: PathBuf,
    /// The runner's name on the server; the server knows its runners by it.
    pub name: String,
    /// The server's address, or `None` before pairing.
    pub server: Option<String>,
    /// The file holding the runner's token, which both sides present to each other.
    pub token_file: PathBuf,
    /// The port the runner's API listens on (0: one the system picks).
    pub port: u16,
    /// The addresses it listens on.
    pub listen: Vec<IpAddr>,
    /// The address the server calls it at, when pairing (`None`: the first listen address).
    pub advertise: Option<String>,
    /// Whether the runner dials out to its server and keeps a connection open, over which the
    /// server reaches it (`crate::link`). By default, when `advertise` doesn't name an address
    /// another machine reaches: unset, or loopback.
    pub connect: bool,
    /// The Home this runner reaches through the relay, as a Device of it (`join`): its
    /// connections to the server then go through sealed sessions ([`crate::relay`]).
    pub relay: Option<RelayRoute>,
    /// The accounts file of runners from before `providers.json`: read once, by the import that
    /// writes `providers_file` when there is none (`crate::providers::store`), and never again.
    pub accounts_file: PathBuf,
    /// The providers file: every provider instance (account) this runner has, the one list it
    /// reads and writes (`<home>/providers.json`).
    pub providers_file: PathBuf,
    /// Where session worktrees are made: `<worktrees_dir>/<repo>/<branch>`.
    pub worktrees_dir: PathBuf,
    /// The prefix of the branch a session's worktree gets when it names none.
    pub branch_prefix: String,
    /// The model sessions run on when they name none (`None`: the agent's own default).
    pub model: Option<String>,
    /// The account that goes first for any work it may take.
    pub default_account: Option<String>,
    /// Work groups by name.
    pub groups: BTreeMap<String, Group>,
    /// Text added to the sessions' system prompts.
    pub instructions: Instructions,
    /// A folder of skills linked into every account's skills folder.
    pub skills_dir: Option<PathBuf>,
    /// How often a machine sample goes to the server.
    pub machine_every: std::time::Duration,
    /// The largest file taken in or sent out, in bytes.
    pub max_file_bytes: u64,
    /// Whether sessions get the MCP servers the server hands out.
    pub share_mcp: bool,
    /// macOS: launchd labels whose jobs the Background jobs page lists.
    pub job_labels: Option<Regex>,
    /// The agent's command (`claude` resolved on `PATH` or common install folders when not set).
    pub agent_command: PathBuf,
    /// The ACP agent sessions on an ACP model run on (`agy acp`); none: only Claude Code.
    pub acp: Option<AcpSetup>,
    /// Whether ACP was explicitly turned off (`acp: false` or `OPENSECOND_RUNNER_ACP=off`).
    pub acp_disabled: bool,
}

/// How the runner starts its ACP agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpSetup {
    /// Its program (`agy`, or a path).
    pub command: PathBuf,
    /// Its arguments (`acp --dangerously-skip-permissions`).
    pub args: Vec<String>,
    /// Models it runs besides Gemini's.
    pub models: Vec<String>,
}

/// The ACP agent's arguments when the settings give none: its ACP server, with its own
/// permission prompts off (every session runs with full access in its folder).
pub const DEFAULT_ACP_ARGS: [&str; 2] = ["acp", "--dangerously-skip-permissions"];

/// Common user-level binary folders checked as a fallback when an agent CLI is not on `PATH`:
/// `~/.local/bin`, `/opt/homebrew/bin` and `/usr/local/bin` on Unix (or `%LOCALAPPDATA%\agy\bin`
/// on Windows).
#[must_use]
pub fn fallback_bin_dirs(user: &Path, env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut dirs = vec![user.join(".local").join("bin")];
    #[cfg(not(windows))]
    {
        let _ = env;
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    #[cfg(windows)]
    {
        dirs.push(
            env("LOCALAPPDATA")
                .filter(|d| !d.is_empty())
                .map_or_else(|| user.join("AppData").join("Local"), PathBuf::from)
                .join("agy")
                .join("bin"),
        );
    }
    dirs
}

/// Checks whether `name` exists as a regular file inside `dir`.
fn find_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    if Path::new(name).extension().is_none() {
        for ext in [".exe", ".cmd", ""] {
            let p = dir.join(format!("{name}{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
        return None;
    }
    let p = dir.join(name);
    p.is_file().then_some(p)
}

/// Searches `PATH` first, then `fallbacks` in order, for `name`.
fn find_binary_in(
    name: &str,
    env: &dyn Fn(&str) -> Option<String>,
    fallbacks: &[PathBuf],
) -> Option<PathBuf> {
    if let Some(path) = env("PATH")
        && let Some(found) = std::env::split_paths(&path)
            .filter(|dir| !dir.as_os_str().is_empty())
            .find_map(|dir| find_in_dir(&dir, name))
    {
        return Some(found);
    }
    fallbacks.iter().find_map(|dir| find_in_dir(dir, name))
}

/// Locates `name` on `PATH` or in [`fallback_bin_dirs`].
#[must_use]
pub fn find_binary(
    name: &str,
    user: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    find_binary_in(name, env, &fallback_bin_dirs(user, env))
}

/// Whether `raw` is a bare program name with no directory separator.
fn is_bare_command(raw: &str) -> bool {
    !raw.is_empty() && !raw.contains('/') && !raw.contains('\\')
}

/// Resolves a configured or default command string (`claude`, `agy`, or a path).
pub fn resolve_command(raw: &str, user: &Path, env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    if is_bare_command(raw) {
        find_binary(raw, user, env).unwrap_or_else(|| PathBuf::from(raw))
    } else {
        untilde(raw, user)
    }
}

/// Resolves `command` if the binary exists on disk (on `PATH`, in [`fallback_bin_dirs`] for bare
/// names, or at the explicit path).
#[must_use]
pub fn resolve_existing_command(
    command: &Path,
    user: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    if command.components().count() == 1
        && let Some(name) = command.to_str()
        && is_bare_command(name)
    {
        return find_binary(name, user, env);
    }
    if command.is_file() {
        return Some(command.to_path_buf());
    }
    #[cfg(windows)]
    if command.extension().is_none()
        && let (Some(parent), Some(name)) = (
            command.parent(),
            command.file_name().and_then(|n| n.to_str()),
        )
    {
        return find_in_dir(parent, name);
    }
    None
}

/// A setting that is wrong, with the key it came from.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// The settings file can't be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// The settings file isn't the JSON object it should be.
    #[error("{path} is not a settings object: {source}")]
    Parse {
        /// The file.
        path: PathBuf,
        /// Why.
        source: serde_json::Error,
    },
    /// One setting is wrong.
    #[error("{key}: {why}")]
    Invalid {
        /// The setting's key (or environment variable).
        key: String,
        /// What is wrong with it.
        why: String,
    },
    /// No home folder to put the runner's files in.
    #[error("no home folder: set OPENSECOND_RUNNER_HOME")]
    NoHome,
}

fn invalid(key: &str, why: impl Into<String>) -> ConfigError {
    ConfigError::Invalid {
        key: key.to_owned(),
        why: why.into(),
    }
}

/// The settings file as written. Unknown keys are ignored, so a file another version wrote (or
/// one that also holds an older runner's keys) still loads.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    name: Option<String>,
    server: Option<String>,
    token_file: Option<String>,
    port: Option<u16>,
    listen: Option<Vec<String>>,
    advertise: Option<String>,
    connect: Option<bool>,
    accounts_file: Option<String>,
    worktrees_dir: Option<String>,
    branch_prefix: Option<String>,
    model: Option<String>,
    default_account: Option<String>,
    groups: Option<BTreeMap<String, GroupFile>>,
    instructions: Option<Instructions>,
    skills_dir: Option<String>,
    machine_every: Option<u64>,
    max_file_bytes: Option<u64>,
    share_mcp: Option<bool>,
    job_labels: Option<String>,
    agent_command: Option<String>,
    acp: Option<AcpFile>,
    relay: Option<RelayFile>,
}

/// The Home reached through the relay, as written by `join`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayFile {
    url: String,
    home_key: String,
    machine_key: String,
}

/// The ACP agent as written: `false` for none, or its command, arguments and models.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AcpFile {
    On(bool),
    Set {
        command: Option<String>,
        args: Option<Vec<String>>,
        models: Option<Vec<String>>,
    },
}

#[derive(Debug, Default, Deserialize)]
struct GroupFile {
    projects: Option<String>,
    folders: Option<String>,
}

/// The user's home folder, from the environment.
#[must_use]
pub fn user_home(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("HOME")
        .or_else(|| env("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// `~` or `~/…` as the home folder.
#[must_use]
pub fn untilde(p: &str, home: &Path) -> PathBuf {
    match p.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') || rest.starts_with('\\') => home.join(&rest[1..]),
        _ => PathBuf::from(p),
    }
}

/// The runner's home when `OPENSECOND_RUNNER_HOME` doesn't say: the platform's usual place for an
/// app's own data. A runner set up before the rename (Emberhut is now OpenSecond) keeps its home
/// (`Emberhut Runner`, `emberhut-runner`), with its pairing, accounts and log, where it is while
/// no new one has been made.
#[must_use]
pub fn default_home(home: &Path, env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let current = home_named(home, env, "OpenSecond Runner", "opensecond-runner");
    let legacy = home_named(home, env, "Emberhut Runner", "emberhut-runner");
    if !current.exists() && legacy.is_dir() {
        legacy
    } else {
        current
    }
}

/// The platform's place for an app's own data, named `app` (macOS, Windows) or `xdg`.
fn home_named(home: &Path, env: &dyn Fn(&str) -> Option<String>, app: &str, xdg: &str) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support").join(app)
    } else if cfg!(windows) {
        env("LOCALAPPDATA")
            .map_or_else(|| home.join("AppData").join("Local"), PathBuf::from)
            .join(app)
    } else {
        env("XDG_DATA_HOME")
            .map_or_else(|| home.join(".local/share"), PathBuf::from)
            .join(xdg)
    }
}

/// This machine's name as a runner name.
#[must_use]
pub fn machine_name(hostname: &str) -> String {
    let short = hostname
        .split('.')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let mut name: String = short
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    name = name.trim_matches('-').chars().take(40).collect();
    if name.is_empty() {
        "runner".to_owned()
    } else {
        name
    }
}

fn regex(key: &str, s: &str) -> Result<Regex, ConfigError> {
    regex::RegexBuilder::new(s)
        .case_insensitive(true)
        .build()
        .map_err(|e| invalid(key, format!("not a regular expression: {e}")))
}

impl Config {
    /// The settings: `<home>/config.json`, then the environment (`OPENSECOND_RUNNER_HOME`,
    /// `OPENSECOND_RUNNER_NAME`, `OPENSECOND_SERVER`, `OPENSECOND_RUNNER_PORT`,
    /// `OPENSECOND_RUNNER_TOKEN_FILE`, `OPENSECOND_RUNNER_ACCOUNTS` (the old accounts file, only
    /// imported from), `OPENSECOND_RUNNER_PROVIDERS` (the providers file),
    /// `OPENSECOND_RUNNER_AGENT`), then the defaults.
    ///
    /// # Errors
    /// A file that can't be read or parsed, or a setting that is wrong.
    #[expect(
        clippy::too_many_lines,
        reason = "every setting read, checked and defaulted in one place, in the file's order"
    )]
    pub fn load(env: &dyn Fn(&str) -> Option<String>, hostname: &str) -> Result<Self, ConfigError> {
        let user = user_home(env).ok_or(ConfigError::NoHome)?;
        let home = env("OPENSECOND_RUNNER_HOME")
            .map_or_else(|| default_home(&user, env), |h| untilde(&h, &user));
        let f = read_file(&home)?;
        let path = |v: Option<String>, fallback: &str| -> PathBuf {
            let p = untilde(v.as_deref().unwrap_or(fallback), &user);
            if p.is_absolute() { p } else { home.join(p) }
        };

        let name = env("OPENSECOND_RUNNER_NAME")
            .or(f.name)
            .unwrap_or_else(|| machine_name(hostname));
        if !is_runner_name(&name) {
            return Err(invalid(
                "name",
                format!("{name:?}: letters, digits, - and _ only (40 at most)"),
            ));
        }
        let server = env("OPENSECOND_SERVER")
            .or(f.server)
            .map(|s| s.trim_end_matches('/').to_owned());
        if let Some(s) = &server {
            check_url("server", s)?;
        }
        let port = match env("OPENSECOND_RUNNER_PORT") {
            Some(p) => p
                .parse()
                .map_err(|_| invalid("OPENSECOND_RUNNER_PORT", "a port, 0-65535"))?,
            None => f.port.unwrap_or(DEFAULT_PORT),
        };
        let listen = f
            .listen
            .unwrap_or_else(|| vec!["127.0.0.1".to_owned()])
            .iter()
            .map(|a| {
                a.parse::<IpAddr>()
                    .map_err(|_| invalid("listen", format!("{a:?} is not an IP address")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if listen.is_empty() {
            return Err(invalid("listen", "at least one address"));
        }
        let advertise = f.advertise.map(|a| a.trim_end_matches('/').to_owned());
        if let Some(a) = &advertise {
            check_url("advertise", a)?;
        }
        let relay = f
            .relay
            .map(|r| {
                RelayRoute::new(&r.url, &r.home_key, untilde(&r.machine_key, &user))
                    .map_err(|e| invalid("relay", e.0))
            })
            .transpose()?;
        // Through the relay the Home can't call the runner: it dials out.
        let connect = relay.is_some()
            || f.connect
                .unwrap_or_else(|| !advertise.as_deref().is_some_and(reached_from_elsewhere));
        let mut groups = BTreeMap::new();
        for (k, g) in f.groups.unwrap_or_default() {
            let projects = g
                .projects
                .as_deref()
                .map(|r| regex(&format!("groups.{k}.projects"), r))
                .transpose()?;
            let folders = g
                .folders
                .as_deref()
                .map(|r| regex(&format!("groups.{k}.folders"), r))
                .transpose()?;
            groups.insert(k, Group { projects, folders });
        }
        let machine_every = f.machine_every.unwrap_or(DEFAULT_MACHINE_EVERY_MS);
        if machine_every < 1000 {
            return Err(invalid("machineEvery", "1000 ms at least"));
        }
        let (acp, acp_disabled) = acp_setup(env("OPENSECOND_RUNNER_ACP"), f.acp, &user, env);
        let agent_command = env("OPENSECOND_RUNNER_AGENT")
            .or(f.agent_command)
            .filter(|c| !c.is_empty())
            .map_or_else(
                || resolve_command("claude", &user, env),
                |c| resolve_command(&c, &user, env),
            );
        Ok(Self {
            acp,
            acp_disabled,
            name,
            server,
            token_file: path(
                env("OPENSECOND_RUNNER_TOKEN_FILE").or(f.token_file),
                "token",
            ),
            port,
            listen,
            advertise,
            connect,
            relay,
            accounts_file: path(
                env("OPENSECOND_RUNNER_ACCOUNTS").or(f.accounts_file),
                "accounts.json",
            ),
            providers_file: path(env("OPENSECOND_RUNNER_PROVIDERS"), "providers.json"),
            worktrees_dir: untilde(
                f.worktrees_dir
                    .as_deref()
                    .unwrap_or("~/Documents/worktrees"),
                &user,
            ),
            branch_prefix: f.branch_prefix.unwrap_or_else(|| "opensecond/".to_owned()),
            model: f.model.filter(|m| !m.is_empty()),
            default_account: f.default_account.filter(|a| !a.is_empty() && a != "auto"),
            groups,
            instructions: f.instructions.unwrap_or_default(),
            skills_dir: f.skills_dir.map(|s| path(Some(s), "")),
            machine_every: std::time::Duration::from_millis(machine_every),
            max_file_bytes: f.max_file_bytes.unwrap_or(DEFAULT_MAX_FILE),
            share_mcp: f.share_mcp.unwrap_or(true),
            job_labels: f
                .job_labels
                .as_deref()
                .map(|r| regex("jobLabels", r))
                .transpose()?,
            agent_command,
            home,
            user,
        })
    }

    /// The runner's token, or `None` when its file is missing or empty.
    #[must_use]
    pub fn token(&self) -> Option<String> {
        std::fs::read_to_string(&self.token_file)
            .ok()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
    }

    /// The address the server calls this runner at.
    #[must_use]
    pub fn advertised(&self) -> String {
        self.advertise.clone().unwrap_or_else(|| {
            let first = self
                .listen
                .first()
                .copied()
                .unwrap_or(IpAddr::from([127, 0, 0, 1]));
            match first {
                IpAddr::V4(a) => format!("http://{a}:{}", self.port),
                IpAddr::V6(a) => format!("http://[{a}]:{}", self.port),
            }
        })
    }

    /// The runner's secrets folder (a provider's key, for instance), inside its home.
    #[must_use]
    pub fn secrets_dir(&self) -> PathBuf {
        self.home.join("secrets")
    }

    /// A session's inbox, where files sent to it land.
    #[must_use]
    pub fn inbox(&self, session: &str) -> PathBuf {
        self.home.join("inbox").join(session)
    }
}

/// The ACP agent and whether ACP was explicitly turned off: `OPENSECOND_RUNNER_ACP` (its command,
/// or `off`), else the settings' `acp` (`false`, or its `command`, `args` and `models`), else
/// `agy` when found on `PATH` or common user install folders.
fn acp_setup(
    from_env: Option<String>,
    file: Option<AcpFile>,
    user: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> (Option<AcpSetup>, bool) {
    let default_args = || DEFAULT_ACP_ARGS.iter().map(|a| (*a).to_owned()).collect();
    let (command, args, models) = match (from_env.filter(|c| !c.is_empty()), file) {
        (Some(off), _) if off == "off" || off == "false" => return (None, true),
        (Some(command), Some(AcpFile::Set { args, models, .. })) => {
            (Some(resolve_command(&command, user, env)), args, models)
        }
        (Some(command), _) => (Some(resolve_command(&command, user, env)), None, None),
        (None, Some(AcpFile::On(false))) => return (None, true),
        (
            None,
            Some(AcpFile::Set {
                command,
                args,
                models,
            }),
        ) => (
            command
                .filter(|c| !c.is_empty())
                .map(|c| resolve_command(&c, user, env)),
            args,
            models,
        ),
        (None, Some(AcpFile::On(true)) | None) => (None, None, None),
    };
    let Some(command) = command.or_else(|| find_binary("agy", user, env)) else {
        return (None, false);
    };
    (
        Some(AcpSetup {
            command,
            args: args.unwrap_or_else(default_args),
            models: models.unwrap_or_default(),
        }),
        false,
    )
}

/// Writes a file only its owner may read (mode 600 on Unix), replacing it whole.
///
/// # Errors
/// It can't be written.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut f = options.open(&tmp)?;
        std::io::Write::write_all(&mut f, bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// Whether another machine may reach the address `url`: its host isn't loopback (`localhost`,
/// `127.0.0.0/8`, `::1`).
fn reached_from_elsewhere(url: &str) -> bool {
    match url::Url::parse(url).ok().as_ref().and_then(url::Url::host) {
        Some(url::Host::Domain(name)) => !name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => !ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => !ip.is_loopback(),
        None => false,
    }
}

fn check_url(key: &str, s: &str) -> Result<(), ConfigError> {
    let ok = url::Url::parse(s)
        .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some());
    if ok {
        Ok(())
    } else {
        Err(invalid(
            key,
            format!("{s:?} must be an http:// or https:// address"),
        ))
    }
}

fn read_file(home: &Path) -> Result<Stored, ConfigError> {
    let path = home.join(CONFIG_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|source| ConfigError::Parse { path, source })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Stored::default()),
        Err(source) => Err(ConfigError::Read { path, source }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_from_before_the_rename_stays_in_use_until_a_new_one_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let env = env_of(&[
            ("XDG_DATA_HOME", data.to_str().unwrap()),
            ("LOCALAPPDATA", data.to_str().unwrap()),
        ]);
        let current = default_home(dir.path(), &env);
        let legacy = home_named(dir.path(), &env, "Emberhut Runner", "emberhut-runner");
        assert!(!current.to_string_lossy().contains("mberhut"));
        std::fs::create_dir_all(&legacy).unwrap();
        assert_eq!(default_home(dir.path(), &env), legacy);
        std::fs::create_dir_all(&current).unwrap();
        assert_eq!(default_home(dir.path(), &env), current);
    }

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn defaults_fill_in_without_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        let c = Config::load(
            &env_of(&[("HOME", home), ("OPENSECOND_RUNNER_HOME", home)]),
            "Build-Box.local",
        )
        .unwrap();
        assert_eq!(c.name, "build-box");
        assert_eq!(c.port, DEFAULT_PORT);
        assert_eq!(c.token_file, dir.path().join("token"));
        assert_eq!(c.advertised(), "http://127.0.0.1:8806");
        assert!(c.server.is_none() && c.share_mcp);
        assert!(c.connect, "no address of its own: it dials out");
    }

    #[test]
    fn it_dials_out_unless_it_names_an_address_another_machine_reaches() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        let load = |settings: &str| {
            std::fs::write(dir.path().join(CONFIG_FILE), settings).unwrap();
            Config::load(
                &env_of(&[("HOME", home), ("OPENSECOND_RUNNER_HOME", home)]),
                "x",
            )
            .unwrap()
            .connect
        };
        assert!(load(r#"{"advertise": "http://127.0.0.1:8806"}"#));
        assert!(load(r#"{"advertise": "http://localhost:8806"}"#));
        assert!(!load(r#"{"advertise": "http://192.0.2.7:8806"}"#));
        assert!(load(
            r#"{"advertise": "http://192.0.2.7:8806", "connect": true}"#
        ));
        assert!(!load(r#"{"connect": false}"#));
    }

    #[test]
    fn a_runner_that_joined_a_home_reaches_it_through_the_relay_and_dials_out() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        let key = opensecond_identity::SecretKey::from_bytes(&[3; 32]);
        let route = format!("wss://relay.example/v1/sealed/{}", key.machine_id());
        let load = |settings: &str| {
            std::fs::write(dir.path().join(CONFIG_FILE), settings).unwrap();
            Config::load(
                &env_of(&[("HOME", home), ("OPENSECOND_RUNNER_HOME", home)]),
                "x",
            )
        };
        let c = load(&format!(
            r#"{{"connect": false, "relay": {{"url": "{route}", "homeKey": "{}", "machineKey": "~/machine.key"}}}}"#,
            key.public_key()
        ))
        .unwrap();
        let relay = c.relay.unwrap();
        assert_eq!(relay.url, route);
        assert_eq!(relay.home_key, key.public_key());
        assert_eq!(relay.machine_key, dir.path().join("machine.key"));
        assert!(c.connect, "the Home can't call it through the relay");
        assert!(c.server.is_none());
        // A route that isn't one, or a key that isn't one, is refused.
        assert!(
            load(r#"{"relay": {"url": "https://relay.example/x", "homeKey": "AAAA", "machineKey": "k"}}"#)
                .is_err()
        );
    }

    #[test]
    fn a_file_with_another_runners_keys_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(CONFIG_FILE),
            r#"{"runnerPort": 1, "name": "build", "server": "https://hut.example.com/", "listen": ["127.0.0.1", "::1"],
               "groups": {"client": {"folders": "client-work"}}, "tokenFile": "secrets/key"}"#,
        )
        .unwrap();
        let home = dir.path().to_str().unwrap();
        let c = Config::load(
            &env_of(&[("HOME", home), ("OPENSECOND_RUNNER_HOME", home)]),
            "x",
        )
        .unwrap();
        assert_eq!(c.server.as_deref(), Some("https://hut.example.com"));
        assert_eq!(c.listen.len(), 2);
        assert_eq!(c.token_file, dir.path().join("secrets/key"));
        assert!(c.groups["client"].holds(None, Some("/w/client-work/app")));
        assert!(!c.groups["client"].holds(Some("other"), Some("/w/app")));
    }

    #[test]
    fn wrong_settings_say_which() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        std::fs::write(dir.path().join(CONFIG_FILE), r#"{"name": "no spaces"}"#).unwrap();
        let e = Config::load(
            &env_of(&[("HOME", home), ("OPENSECOND_RUNNER_HOME", home)]),
            "x",
        )
        .unwrap_err();
        assert!(e.to_string().starts_with("name:"), "{e}");
        std::fs::write(dir.path().join(CONFIG_FILE), r#"{"server": "ftp://x"}"#).unwrap();
        let e = Config::load(
            &env_of(&[("HOME", home), ("OPENSECOND_RUNNER_HOME", home)]),
            "x",
        )
        .unwrap_err();
        assert!(e.to_string().starts_with("server:"), "{e}");
    }

    #[test]
    fn fallback_bin_dirs_include_common_install_locations() {
        let user = Path::new("/home/user");
        let dirs = fallback_bin_dirs(user, &env_of(&[]));
        assert_eq!(dirs[0], user.join(".local").join("bin"));
        if cfg!(not(windows)) {
            assert_eq!(
                dirs,
                vec![
                    user.join(".local").join("bin"),
                    PathBuf::from("/opt/homebrew/bin"),
                    PathBuf::from("/usr/local/bin"),
                ]
            );
        } else {
            assert_eq!(
                dirs,
                vec![
                    user.join(".local").join("bin"),
                    user.join("AppData").join("Local").join("agy").join("bin"),
                ]
            );
        }
    }

    #[test]
    fn find_binary_prefers_path_and_falls_back_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let path_dir = dir.path().join("path");
        let fb1 = dir.path().join("fb1");
        let fb2 = dir.path().join("fb2");
        std::fs::create_dir_all(&path_dir).unwrap();
        std::fs::create_dir_all(&fb1).unwrap();
        std::fs::create_dir_all(&fb2).unwrap();

        let in_fb2 = fb2.join("agent");
        std::fs::write(&in_fb2, b"").unwrap();
        let empty_env = env_of(&[("PATH", "")]);
        let fallbacks = [fb1.clone(), fb2];
        assert_eq!(
            find_binary_in("agent", &empty_env, &fallbacks),
            Some(in_fb2)
        );

        let in_fb1 = fb1.join("agent");
        std::fs::write(&in_fb1, b"").unwrap();
        assert_eq!(
            find_binary_in("agent", &empty_env, &fallbacks),
            Some(in_fb1)
        );

        let in_path = path_dir.join("agent");
        std::fs::write(&in_path, b"").unwrap();
        let with_path = env_of(&[("PATH", path_dir.to_str().unwrap())]);
        assert_eq!(
            find_binary_in("agent", &with_path, &fallbacks),
            Some(in_path)
        );

        assert_eq!(find_binary_in("missing", &with_path, &fallbacks), None);
    }

    #[test]
    fn config_load_detects_claude_and_acp_in_user_local_bin_without_path() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("user");
        let home = dir.path().join("runner");
        let local_bin = user.join(".local").join("bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        let claude = local_bin.join("claude");
        let agy = local_bin.join("agy");
        std::fs::write(&claude, b"").unwrap();
        std::fs::write(&agy, b"").unwrap();

        let env = env_of(&[
            ("HOME", user.to_str().unwrap()),
            ("OPENSECOND_RUNNER_HOME", home.to_str().unwrap()),
            ("PATH", ""),
        ]);
        let c = Config::load(&env, "box").unwrap();
        assert_eq!(c.agent_command, claude);
        assert!(!c.acp_disabled);
        assert_eq!(c.acp.as_ref().map(|a| a.command.clone()), Some(agy));
    }

    #[test]
    fn config_load_respects_explicit_paths_and_disabled_acp() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("user");
        let home = dir.path().join("runner");
        let local_bin = user.join(".local").join("bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(local_bin.join("agy"), b"").unwrap();

        let base_env = env_of(&[
            ("HOME", user.to_str().unwrap()),
            ("OPENSECOND_RUNNER_HOME", home.to_str().unwrap()),
            ("PATH", ""),
        ]);

        std::fs::write(home.join(CONFIG_FILE), r#"{"acp": false}"#).unwrap();
        let c = Config::load(&base_env, "box").unwrap();
        assert!(c.acp.is_none());
        assert!(c.acp_disabled);

        std::fs::write(home.join(CONFIG_FILE), "{}").unwrap();
        let off_env = env_of(&[
            ("HOME", user.to_str().unwrap()),
            ("OPENSECOND_RUNNER_HOME", home.to_str().unwrap()),
            ("OPENSECOND_RUNNER_ACP", "off"),
            ("PATH", ""),
        ]);
        let c = Config::load(&off_env, "box").unwrap();
        assert!(c.acp.is_none());
        assert!(c.acp_disabled);

        std::fs::write(
            home.join(CONFIG_FILE),
            r#"{"agentCommand": "~/bin/my-claude", "acp": {"command": "~/bin/my-acp"}}"#,
        )
        .unwrap();
        let c = Config::load(&base_env, "box").unwrap();
        assert_eq!(c.agent_command, user.join("bin").join("my-claude"));
        assert_eq!(
            c.acp.as_ref().map(|a| a.command.clone()),
            Some(user.join("bin").join("my-acp"))
        );
        assert!(!c.acp_disabled);
    }
}
