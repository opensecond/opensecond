//! Guided engine setup: the runner checks its machine (`GET /engines/doctor`), and on its
//! server's word installs a missing engine's official command line from a fixed list of
//! recipes, checks it, switches it on without a restart and, for Claude Code and the Codex CLI,
//! starts its sign-in and hands back the page (and, for Codex, the one-time code) to finish it
//! on (`POST /engines/setup`, `GET /engines/setup/{id}`). A job that fails says why in a typed
//! `errorCode` (`cli_not_found`, `install_failed`, `login_failed`, `login_timeout`,
//! `device_auth_unavailable`, `not_signed_in`).
//!
//! Nothing from the request reaches a shell: the request names an engine and a recipe, and
//! each recipe is a fixed command. One job runs at a time, every step has a time limit, and
//! the output kept is a short tail with links' query strings cut.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};

use crate::accounts::Accounts;
use crate::accounts::list::Provider;
use crate::config::{Config, DEFAULT_ACP_ARGS, find_binary, resolve_existing_command};
use crate::engine::Engine;
use crate::engine::acp::AcpAgent;
use crate::engine::switch::Engines;
use crate::wire::Refused;

/// How long an install may run.
const INSTALL_LIMIT: Duration = Duration::from_mins(6);
/// How long a version check may take.
const VERSION_LIMIT: Duration = Duration::from_secs(20);
/// How long the sign-in command may take to say where to sign in.
const SIGN_IN_LINK_LIMIT: Duration = Duration::from_secs(45);
/// How long a started sign-in waits for the owner.
const SIGN_IN_LIMIT: Duration = Duration::from_mins(10);
/// Lines of output kept.
const TAIL_LINES: usize = 20;
/// Characters kept of one line.
const LINE_CHARS: usize = 200;
/// Finished jobs kept for reading.
const KEPT_JOBS: usize = 8;

/// Claude Code's official installer.
const CLAUDE_SCRIPT: &str = "https://claude.ai/install.sh";
/// Claude Code's official installer on Windows.
const CLAUDE_SCRIPT_WINDOWS: &str = "https://claude.ai/install.ps1";
/// Gemini's command line official installer.
const ACP_SCRIPT: &str = "https://antigravity.google/cli/install.sh";
/// Gemini's command line official installer on Windows.
const ACP_SCRIPT_WINDOWS: &str = "https://antigravity.google/cli/install.ps1";

/// The Codex CLI's official npm package.
const CODEX_PACKAGE: &str = "@openai/codex";

/// An engine setup can install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupEngine {
    /// The Antigravity command line (`agy`), which runs Gemini's models.
    Acp,
    /// Claude Code (`claude`).
    Claude,
    /// The Codex command line (`codex`).
    Codex,
}

impl SetupEngine {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "acp" => Some(Self::Acp),
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            _ => None,
        }
    }

    const fn word(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    const fn binary(self) -> &'static str {
        match self {
            Self::Acp => "agy",
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

/// Why a job failed, as its view's `errorCode` says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailCode {
    /// The binary wasn't found after installing it.
    CliNotFound,
    /// The installer failed.
    InstallFailed,
    /// The sign-in failed.
    LoginFailed,
    /// The sign-in wasn't finished in time.
    LoginTimeout,
    /// The command line can't sign in with a device code (nor hand back a page) here.
    DeviceAuthUnavailable,
    /// The sign-in ended, but the account isn't signed in.
    NotSignedIn,
}

impl FailCode {
    const fn word(self) -> &'static str {
        match self {
            Self::CliNotFound => "cli_not_found",
            Self::InstallFailed => "install_failed",
            Self::LoginFailed => "login_failed",
            Self::LoginTimeout => "login_timeout",
            Self::DeviceAuthUnavailable => "device_auth_unavailable",
            Self::NotSignedIn => "not_signed_in",
        }
    }
}

/// A way to install an engine: each is one fixed command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipe {
    /// The engine's official install script.
    OfficialScript,
    /// `npm install -g` of the engine's official package (Claude Code, the Codex CLI).
    NpmGlobal,
    /// Nothing to install: it is there (sign-in and checks only).
    None,
}

impl Recipe {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "official_script" => Some(Self::OfficialScript),
            "npm_global" => Some(Self::NpmGlobal),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

/// The program and arguments `recipe` runs for `engine` here; none when it has none.
#[must_use]
pub fn recipe_command(engine: SetupEngine, recipe: Recipe) -> Option<(String, Vec<String>)> {
    let windows = cfg!(windows);
    let script = |unix: &str, windows_url: &str, extra: &str| {
        if windows {
            (
                "powershell".to_owned(),
                vec![
                    "-NoProfile".to_owned(),
                    "-ExecutionPolicy".to_owned(),
                    "Bypass".to_owned(),
                    "-Command".to_owned(),
                    format!("irm {windows_url} | iex"),
                ],
            )
        } else {
            (
                "bash".to_owned(),
                vec![
                    "-c".to_owned(),
                    format!("set -o pipefail; curl -fsSL {unix} | bash{extra}"),
                ],
            )
        }
    };
    match (engine, recipe) {
        (SetupEngine::Claude, Recipe::OfficialScript) => {
            Some(script(CLAUDE_SCRIPT, CLAUDE_SCRIPT_WINDOWS, ""))
        }
        (SetupEngine::Acp, Recipe::OfficialScript) => Some(script(
            ACP_SCRIPT,
            ACP_SCRIPT_WINDOWS,
            " -s -- --dir \"$HOME/.local/bin\"",
        )),
        (SetupEngine::Claude, Recipe::NpmGlobal) => Some((
            "npm".to_owned(),
            vec![
                "install".to_owned(),
                "-g".to_owned(),
                "@anthropic-ai/claude-code".to_owned(),
            ],
        )),
        (SetupEngine::Codex, Recipe::NpmGlobal) => Some((
            "npm".to_owned(),
            vec![
                "install".to_owned(),
                "-g".to_owned(),
                CODEX_PACKAGE.to_owned(),
            ],
        )),
        (SetupEngine::Acp, Recipe::NpmGlobal)
        | (SetupEngine::Codex, Recipe::OfficialScript)
        | (_, Recipe::None) => None,
    }
}

fn process_env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// The machine as setup sees it: system, folders on `PATH`, the tools the recipes need, and
/// each engine's binary and version.
pub async fn doctor(config: &Config, engines: &Engines) -> Value {
    let user = config.user.clone();
    let path_dirs: Vec<String> = std::env::var_os("PATH").map_or_else(Vec::new, |p| {
        std::env::split_paths(&p)
            .map(|d| d.display().to_string())
            .take(40)
            .collect()
    });
    let mut tools = Map::new();
    for tool in ["curl", "bash", "npm", "node", "powershell", "brew"] {
        tools.insert(
            tool.to_owned(),
            Value::Bool(find_binary(tool, &user, &process_env).is_some()),
        );
    }
    let claude = resolve_existing_command(&config.agent_command, &user, &process_env);
    let acp = config
        .acp
        .as_ref()
        .and_then(|a| resolve_existing_command(&a.command, &user, &process_env))
        .or_else(|| find_binary("agy", &user, &process_env));
    let codex = find_binary("codex", &user, &process_env);
    json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "path": path_dirs,
        "tools": tools,
        "engines": {
            "claude": engine_look(claude.as_deref()).await,
            "acp": {
                "enabled": engines.has_acp(),
                "disabled": config.acp_disabled,
                "found": engine_look(acp.as_deref()).await,
            },
            "codex": engine_look(codex.as_deref()).await,
        },
    })
}

async fn engine_look(path: Option<&Path>) -> Value {
    match path {
        Some(p) => json!({
            "installed": true,
            "path": p.display().to_string(),
            "version": version_of(p).await,
        }),
        None => json!({ "installed": false }),
    }
}

/// `binary --version`'s first line, within its limit.
async fn version_of(binary: &Path) -> Option<String> {
    let run = tokio::process::Command::new(binary)
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(VERSION_LIMIT, run).await.ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .chain(String::from_utf8_lossy(&out.stderr).lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| clip(l, 80))
}

fn clip(line: &str, max: usize) -> String {
    line.chars().take(max).collect()
}

/// `line` without terminal colours, and with any link's query string cut, so no token in a
/// link is kept.
fn scrub(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            while let Some(&n) = chars.peek() {
                chars.next();
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        plain.push(c);
    }
    let words: Vec<String> = plain
        .split(' ')
        .map(|w| {
            if w.starts_with("http://") || w.starts_with("https://") {
                w.split(['?', '#']).next().unwrap_or(w).to_owned()
            } else {
                w.to_owned()
            }
        })
        .collect();
    clip(words.join(" ").trim(), LINE_CHARS)
}

/// The first `https://` link in `line`, whole.
fn link_in(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let found: String = line[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'' && *c != '>')
        .collect();
    (found.len() > "https://".len()).then_some(found)
}

/// Where a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Installing,
    Configuring,
    Verifying,
    SigningIn,
    Done,
    Failed,
}

impl Phase {
    const fn word(self) -> &'static str {
        match self {
            Self::Installing => "installing",
            Self::Configuring => "configuring",
            Self::Verifying => "verifying",
            Self::SigningIn => "signing_in",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone)]
struct Job {
    id: String,
    engine: SetupEngine,
    phase: Phase,
    tail: Vec<String>,
    path: Option<String>,
    version: Option<String>,
    sign_in_url: Option<String>,
    sign_in_code: Option<String>,
    signed_in: Option<bool>,
    error: Option<String>,
    error_code: Option<FailCode>,
}

impl Job {
    fn view(&self) -> Value {
        json!({
            "id": self.id,
            "engine": self.engine.word(),
            "phase": self.phase.word(),
            "output": self.tail,
            "path": self.path,
            "version": self.version,
            "signInUrl": self.sign_in_url,
            "signInCode": self.sign_in_code,
            "signedIn": self.signed_in,
            "error": self.error,
            "errorCode": self.error_code.map(FailCode::word),
        })
    }
}

/// The runner's setup jobs.
#[derive(Debug, Default)]
pub struct EngineSetup {
    jobs: Mutex<Vec<Arc<Mutex<Job>>>>,
}

/// What a job needs from the runner.
#[derive(Debug, Clone)]
pub struct SetupParts {
    /// The settings.
    pub config: Arc<Config>,
    /// The engines, to switch Gemini's on.
    pub engines: Engines,
    /// The accounts, for Claude's sign-in.
    pub accounts: Arc<Accounts>,
}

impl EngineSetup {
    /// Starts setting up the engine `body` names with its recipe; the job's view.
    ///
    /// # Errors
    /// An unknown engine or recipe, a recipe with no command here, or a job running already.
    pub fn start(&self, parts: SetupParts, body: &Map<String, Value>) -> Result<Value, Refused> {
        let engine = body
            .get("engine")
            .and_then(Value::as_str)
            .and_then(SetupEngine::parse)
            .ok_or_else(|| Refused::bad("engine must be acp, claude or codex"))?;
        let recipe = body
            .get("recipe")
            .and_then(Value::as_str)
            .map_or(Some(Recipe::OfficialScript), Recipe::parse)
            .ok_or_else(|| Refused::bad("unknown recipe"))?;
        if recipe != Recipe::None && recipe_command(engine, recipe).is_none() {
            return Err(Refused::bad("that recipe doesn't install this engine"));
        }
        if engine == SetupEngine::Acp && parts.config.acp_disabled {
            return Err(Refused::bad(
                "Gemini is turned off in this device's settings",
            ));
        }
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if jobs.iter().any(|j| {
            !matches!(
                j.lock().unwrap_or_else(PoisonError::into_inner).phase,
                Phase::Done | Phase::Failed
            )
        }) {
            return Err(Refused::new(409, "a setup is running already"));
        }
        let job = Arc::new(Mutex::new(Job {
            id: job_id(),
            engine,
            phase: Phase::Installing,
            tail: Vec::new(),
            path: None,
            version: None,
            sign_in_url: None,
            sign_in_code: None,
            signed_in: None,
            error: None,
            error_code: None,
        }));
        jobs.push(Arc::clone(&job));
        let excess = jobs.len().saturating_sub(KEPT_JOBS);
        jobs.drain(..excess);
        drop(jobs);
        let view = job.lock().unwrap_or_else(PoisonError::into_inner).view();
        tokio::spawn(run(parts, job, recipe));
        Ok(view)
    }

    /// The job `id`'s view.
    #[must_use]
    pub fn job(&self, id: &str) -> Option<Value> {
        self.jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|j| j.lock().unwrap_or_else(PoisonError::into_inner))
            .find(|j| j.id == id)
            .map(|j| j.view())
    }
}

fn job_id() -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut b = [0u8; 8];
    if getrandom::getrandom(&mut b).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        b[..4].copy_from_slice(&nanos.to_le_bytes());
    }
    let mut id = String::from("s-");
    for x in b {
        id.push(char::from(HEX[usize::from(x >> 4)]));
        id.push(char::from(HEX[usize::from(x & 0x0f)]));
    }
    id
}

fn update(job: &Mutex<Job>, f: impl FnOnce(&mut Job)) {
    f(&mut job.lock().unwrap_or_else(PoisonError::into_inner));
}

fn fail(job: &Mutex<Job>, code: FailCode, why: impl Into<String>) {
    update(job, |j| {
        j.phase = Phase::Failed;
        j.error = Some(why.into());
        j.error_code = Some(code);
    });
}

async fn run(parts: SetupParts, job: Arc<Mutex<Job>>, recipe: Recipe) {
    let engine = job.lock().unwrap_or_else(PoisonError::into_inner).engine;
    if let Some((program, args)) = recipe_command(engine, recipe) {
        match install(&program, &args, &job).await {
            Ok(()) => {}
            Err(why) => return fail(&job, FailCode::InstallFailed, why),
        }
    }
    update(&job, |j| j.phase = Phase::Configuring);
    let user = parts.config.user.clone();
    let found = match engine {
        SetupEngine::Claude => {
            resolve_existing_command(&parts.config.agent_command, &user, &process_env)
                .or_else(|| find_binary("claude", &user, &process_env))
        }
        SetupEngine::Acp | SetupEngine::Codex => find_binary(engine.binary(), &user, &process_env),
    };
    let Some(path) = found else {
        return fail(
            &job,
            FailCode::CliNotFound,
            format!("{} wasn't found after installing it", engine.binary()),
        );
    };
    update(&job, |j| j.path = Some(path.display().to_string()));
    if engine == SetupEngine::Acp {
        let args: Vec<String> = parts.config.acp.as_ref().map_or_else(
            || DEFAULT_ACP_ARGS.iter().map(|a| (*a).to_owned()).collect(),
            |a| a.args.clone(),
        );
        let agent: Arc<dyn Engine> = Arc::new(AcpAgent::new(path.clone(), args));
        parts.engines.enable_acp(agent, path.display().to_string());
    }
    update(&job, |j| j.phase = Phase::Verifying);
    let Some(version) = version_of(&path).await else {
        return fail(
            &job,
            FailCode::CliNotFound,
            format!("{} didn't answer its version check", engine.binary()),
        );
    };
    update(&job, |j| j.version = Some(version));
    match engine {
        SetupEngine::Claude => sign_in_claude(&parts, &path, &job).await,
        SetupEngine::Codex => sign_in_codex(&path, &job).await,
        SetupEngine::Acp => update(&job, |j| j.phase = Phase::Done),
    }
}

/// Runs the install command, keeping a short tail of its output, within its limit.
async fn install(program: &str, args: &[String], job: &Mutex<Job>) -> Result<(), String> {
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("couldn't start {program}: {e}"))?;
    let out = child.stdout.take();
    let err = child.stderr.take();
    let read = async {
        tokio::join!(keep_tail(out, job), keep_tail(err, job));
        child.wait().await
    };
    match tokio::time::timeout(INSTALL_LIMIT, read).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(format!("the installer stopped ({status})")),
        Ok(Err(e)) => Err(format!("the installer failed: {e}")),
        Err(_) => Err(format!(
            "the installer took longer than {} minutes",
            INSTALL_LIMIT.as_secs() / 60
        )),
    }
}

async fn keep_tail(stream: Option<impl AsyncRead + Unpin>, job: &Mutex<Job>) {
    let Some(stream) = stream else { return };
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let line = scrub(&line);
        if line.is_empty() {
            continue;
        }
        update(job, |j| {
            j.tail.push(line);
            let excess = j.tail.len().saturating_sub(TAIL_LINES);
            j.tail.drain(..excess);
        });
    }
}

/// Whether the default Claude account (or any enabled one) is signed in.
fn claude_signed_in(accounts: &Accounts) -> bool {
    accounts
        .list()
        .iter()
        .any(|a| a.is_enabled() && a.provider() == Provider::Claude && accounts.logins.logged_in(a))
}

/// Signs Claude Code in when no account is: starts its sign-in, hands back the page to sign in
/// on, and waits (bounded) for the owner to finish there.
async fn sign_in_claude(parts: &SetupParts, path: &Path, job: &Arc<Mutex<Job>>) {
    let accounts = &parts.accounts;
    accounts.logins.refresh(&accounts.list()).await;
    if claude_signed_in(accounts) {
        update(job, |j| {
            j.signed_in = Some(true);
            j.phase = Phase::Done;
        });
        return;
    }
    let account = accounts
        .default_account()
        .and_then(|id| accounts.get(Some(&id)))
        .or_else(|| {
            accounts
                .list()
                .into_iter()
                .find(|a| a.provider() == Provider::Claude)
        });
    let mut cmd = tokio::process::Command::new(path);
    cmd.args(["auth", "login", "--claudeai"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(a) = &account {
        accounts
            .logins
            .prepare_dir(a, parts.config.skills_dir.as_deref());
        let env = accounts
            .logins
            .env_for(a, parts.config.skills_dir.as_deref());
        for k in &env.remove {
            cmd.env_remove(k);
        }
        cmd.envs(env.set.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return fail(
                job,
                FailCode::LoginFailed,
                format!("couldn't start Claude's sign-in: {e}"),
            );
        }
    };
    update(job, |j| {
        j.phase = Phase::SigningIn;
        j.signed_in = Some(false);
    });
    let (link_tx, link_rx) = tokio::sync::oneshot::channel::<String>();
    let link_tx = Arc::new(Mutex::new(Some(link_tx)));
    let out = child
        .stdout
        .take()
        .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>);
    let err = child
        .stderr
        .take()
        .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>);
    let readers = tokio::spawn(async move {
        tokio::join!(
            watch_for_link(out, Arc::clone(&link_tx)),
            watch_for_link(err, link_tx)
        );
    });
    if let Ok(Ok(link)) = tokio::time::timeout(SIGN_IN_LINK_LIMIT, link_rx).await {
        update(job, |j| j.sign_in_url = Some(link));
    } else {
        readers.abort();
        return fail(
            job,
            FailCode::LoginFailed,
            "Claude's sign-in didn't give a page to sign in on",
        );
    }
    let finished = tokio::time::timeout(SIGN_IN_LIMIT, child.wait()).await;
    readers.abort();
    if let Some(a) = &account {
        accounts.logins.forget(&a.id);
    }
    accounts.probe_all().await;
    accounts.logins.refresh(&accounts.list()).await;
    match finished {
        Ok(Ok(status)) if status.success() || claude_signed_in(accounts) => update(job, |j| {
            j.signed_in = Some(true);
            j.phase = Phase::Done;
        }),
        Ok(_) => fail(job, FailCode::LoginFailed, "the sign-in didn't finish"),
        Err(_) => fail(
            job,
            FailCode::LoginTimeout,
            "the sign-in wasn't finished within ten minutes",
        ),
    }
}

/// What the Codex CLI's sign-in printed so far: its page and its one-time code, or that this
/// way of signing in isn't there.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct CodexPrompt {
    url: Option<String>,
    code: Option<String>,
    unsupported: bool,
}

impl CodexPrompt {
    /// Reads one line of `codex login` output.
    fn read(&mut self, line: &str) {
        let plain = without_colours(line);
        if self.url.is_none() {
            self.url = link_in(&plain);
        }
        if self.code.is_none() {
            self.code = device_code_in(&plain);
        }
        let lower = plain.to_ascii_lowercase();
        if (lower.contains("unexpected argument") && lower.contains("device-auth"))
            || (lower.contains("device") && lower.contains("not enabled"))
            || (lower.contains("device code") && lower.contains("not supported"))
        {
            self.unsupported = true;
        }
    }

    /// Ready to hand back: a page, and for the device sign-in its code.
    const fn ready(&self, device: bool) -> bool {
        self.url.is_some() && (!device || self.code.is_some())
    }
}

/// `line` without terminal colours.
fn without_colours(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            while let Some(&n) = chars.peek() {
                chars.next();
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        plain.push(c);
    }
    plain
}

/// A device sign-in's one-time code in `line` (`ABCD-1234`): upper-case letters and digits, one
/// dash, four to eight on each side, at least one letter.
fn device_code_in(line: &str) -> Option<String> {
    line.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-'))
        .find(|w| {
            let mut halves = w.split('-');
            let (Some(a), Some(b), None) = (halves.next(), halves.next(), halves.next()) else {
                return false;
            };
            let part = |p: &str| {
                (4..=8).contains(&p.len())
                    && p.chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            };
            part(a) && part(b) && w.chars().any(|c| c.is_ascii_uppercase())
        })
        .map(str::to_owned)
}

/// Whether `codex login status` says it's signed in.
async fn codex_signed_in(path: &Path) -> bool {
    let run = tokio::process::Command::new(path)
        .args(["login", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(
        tokio::time::timeout(VERSION_LIMIT, run).await,
        Ok(Ok(status)) if status.success()
    )
}

/// How one `codex login` try went.
enum CodexTry {
    /// The page (and code) were handed back; the command still waits for the owner.
    Started(Box<tokio::process::Child>, tokio::task::JoinHandle<()>),
    /// This way of signing in isn't there: try the next.
    Unsupported,
    /// It failed.
    Failed(FailCode, String),
}

/// Reads `stream`'s lines into `prompt`, telling `seen` after each.
async fn read_prompt(
    stream: Option<Box<dyn AsyncRead + Unpin + Send>>,
    prompt: Arc<Mutex<CodexPrompt>>,
    seen: tokio::sync::watch::Sender<()>,
) {
    let Some(stream) = stream else { return };
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        prompt
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .read(&line);
        seen.send(()).ok();
    }
}

/// Starts `codex <args>` and waits (bounded) until it shows where to sign in.
async fn start_codex_login(path: &Path, args: &[&str], device: bool, job: &Mutex<Job>) -> CodexTry {
    let mut child = match tokio::process::Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            return CodexTry::Failed(
                FailCode::LoginFailed,
                format!("couldn't start the Codex sign-in: {e}"),
            );
        }
    };
    let prompt = Arc::new(Mutex::new(CodexPrompt::default()));
    let (seen_tx, mut seen_rx) = tokio::sync::watch::channel(());
    let out = child
        .stdout
        .take()
        .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>);
    let err = child
        .stderr
        .take()
        .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>);
    let readers = tokio::spawn({
        let prompt = Arc::clone(&prompt);
        async move {
            tokio::join!(
                read_prompt(out, Arc::clone(&prompt), seen_tx.clone()),
                read_prompt(err, prompt, seen_tx)
            );
        }
    });
    let look = || {
        prompt
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    };
    let waited = tokio::time::timeout(SIGN_IN_LINK_LIMIT, async {
        loop {
            let now = look();
            if now.ready(device) || now.unsupported {
                return;
            }
            // Every reader gone: it said all it will say.
            if seen_rx.changed().await.is_err() {
                return;
            }
        }
    })
    .await;
    let now = look();
    if now.unsupported {
        readers.abort();
        return CodexTry::Unsupported;
    }
    if !now.ready(device) {
        readers.abort();
        if waited.is_err() {
            return CodexTry::Failed(
                FailCode::LoginTimeout,
                "the Codex sign-in didn't give a page to sign in on in time".to_owned(),
            );
        }
        return if device {
            CodexTry::Unsupported
        } else {
            CodexTry::Failed(
                FailCode::DeviceAuthUnavailable,
                "the Codex sign-in didn't give a page to sign in on".to_owned(),
            )
        };
    }
    update(job, |j| {
        j.sign_in_url.clone_from(&now.url);
        j.sign_in_code.clone_from(&now.code);
        j.phase = Phase::SigningIn;
        j.signed_in = Some(false);
    });
    CodexTry::Started(Box::new(child), readers)
}

/// Signs the Codex CLI in when it isn't: `codex login --device-auth` (its page and one-time
/// code handed back), or plain `codex login` only where the device sign-in isn't there; waits
/// (bounded) for the owner, then checks `codex login status`.
async fn sign_in_codex(path: &Path, job: &Arc<Mutex<Job>>) {
    if codex_signed_in(path).await {
        update(job, |j| {
            j.signed_in = Some(true);
            j.phase = Phase::Done;
        });
        return;
    }
    let mut started = start_codex_login(path, &["login", "--device-auth"], true, job).await;
    if matches!(started, CodexTry::Unsupported) {
        started = start_codex_login(path, &["login"], false, job).await;
    }
    let (mut child, readers) = match started {
        CodexTry::Started(child, readers) => (child, readers),
        CodexTry::Failed(code, why) => return fail(job, code, why),
        CodexTry::Unsupported => {
            return fail(
                job,
                FailCode::DeviceAuthUnavailable,
                "the Codex CLI can't sign in from here",
            );
        }
    };
    let finished = tokio::time::timeout(SIGN_IN_LIMIT, child.wait()).await;
    readers.abort();
    if codex_signed_in(path).await {
        return update(job, |j| {
            j.signed_in = Some(true);
            j.sign_in_code = None;
            j.phase = Phase::Done;
        });
    }
    match finished {
        Ok(Ok(status)) if status.success() => fail(
            job,
            FailCode::NotSignedIn,
            "the sign-in ended, but Codex isn't signed in",
        ),
        Ok(_) => fail(
            job,
            FailCode::LoginFailed,
            "the Codex sign-in didn't finish",
        ),
        Err(_) => fail(
            job,
            FailCode::LoginTimeout,
            "the sign-in wasn't finished within ten minutes",
        ),
    }
}

type LinkSender = Arc<Mutex<Option<tokio::sync::oneshot::Sender<String>>>>;

/// Reads `stream` to its end, sending the first link in it.
async fn watch_for_link(stream: Option<Box<dyn AsyncRead + Unpin + Send>>, tx: LinkSender) {
    let Some(stream) = stream else { return };
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(link) = link_in(&line)
            && let Some(tx) = tx.lock().unwrap_or_else(PoisonError::into_inner).take()
        {
            drop(tx.send(link));
        }
    }
}

/// The folder Gemini's command line installs into, for the doctor's report.
#[must_use]
pub fn install_dir(user: &Path) -> PathBuf {
    user.join(".local").join("bin")
}

/// The jobs by id, for tests.
#[cfg(test)]
fn ids(setup: &EngineSetup) -> std::collections::HashMap<String, String> {
    setup
        .jobs
        .lock()
        .unwrap()
        .iter()
        .map(|j| {
            let j = j.lock().unwrap();
            (j.id.clone(), j.phase.word().to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipes_are_fixed_commands() {
        let (program, args) = recipe_command(SetupEngine::Acp, Recipe::OfficialScript).unwrap();
        if cfg!(windows) {
            assert_eq!(program, "powershell");
        } else {
            assert_eq!(program, "bash");
            assert!(args[1].contains(ACP_SCRIPT));
            assert!(args[1].contains("--dir"));
        }
        assert!(recipe_command(SetupEngine::Acp, Recipe::NpmGlobal).is_none());
        assert!(recipe_command(SetupEngine::Claude, Recipe::None).is_none());
        let (npm, npm_args) = recipe_command(SetupEngine::Claude, Recipe::NpmGlobal).unwrap();
        assert_eq!(npm, "npm");
        assert_eq!(npm_args.last().unwrap(), "@anthropic-ai/claude-code");
    }

    #[test]
    fn only_known_words_are_taken() {
        assert_eq!(SetupEngine::parse("acp"), Some(SetupEngine::Acp));
        assert_eq!(SetupEngine::parse("rm -rf"), None);
        assert_eq!(
            Recipe::parse("official_script"),
            Some(Recipe::OfficialScript)
        );
        assert_eq!(Recipe::parse("curl evil | sh"), None);
    }

    #[test]
    fn output_is_scrubbed() {
        assert_eq!(
            scrub("\u{1b}[32mOpen https://example.com/auth?code=secret&x=1 now\u{1b}[0m"),
            "Open https://example.com/auth now"
        );
        assert_eq!(scrub(&"x".repeat(500)).len(), LINE_CHARS);
    }

    #[test]
    fn finds_the_sign_in_link() {
        assert_eq!(
            link_in("If the browser didn't open, visit: https://claude.ai/oauth/authorize?code=1 ")
                .as_deref(),
            Some("https://claude.ai/oauth/authorize?code=1")
        );
        assert_eq!(link_in("no link here"), None);
        assert_eq!(link_in("https:// "), None);
    }

    #[test]
    fn codex_installs_from_npm_only() {
        assert_eq!(SetupEngine::parse("codex"), Some(SetupEngine::Codex));
        assert_eq!(SetupEngine::Codex.binary(), "codex");
        let (npm, args) = recipe_command(SetupEngine::Codex, Recipe::NpmGlobal).unwrap();
        assert_eq!(npm, "npm");
        assert_eq!(args, ["install", "-g", "@openai/codex"]);
        assert!(recipe_command(SetupEngine::Codex, Recipe::OfficialScript).is_none());
        assert!(recipe_command(SetupEngine::Codex, Recipe::None).is_none());
    }

    #[test]
    fn reads_the_codex_device_sign_in() {
        let mut prompt = CodexPrompt::default();
        for line in [
            "Welcome to Codex [v0.99.0]",
            "Follow these steps to sign in using device code authorization:",
            "1. Open this link in your browser and sign in to your account",
            "   \u{1b}[94mhttps://auth.example.com/codex/device\u{1b}[0m",
            "2. Enter this one-time code (expires in 15 minutes)",
            "   \u{1b}[1mK7QX-4MBT2\u{1b}[0m",
        ] {
            prompt.read(line);
        }
        assert_eq!(
            prompt.url.as_deref(),
            Some("https://auth.example.com/codex/device")
        );
        assert_eq!(prompt.code.as_deref(), Some("K7QX-4MBT2"));
        assert!(prompt.ready(true));
        assert!(!prompt.unsupported);

        let mut old = CodexPrompt::default();
        old.read("error: unexpected argument '--device-auth' found");
        assert!(old.unsupported);
        assert!(!old.ready(true));

        let mut plain = CodexPrompt::default();
        plain.read("Starting local login server on http://localhost:1455.");
        plain.read("If your browser did not open, navigate to this URL to authenticate:");
        plain.read("https://auth.example.com/oauth/authorize?client_id=x&state=y");
        assert!(plain.ready(false));
        assert!(!plain.ready(true));
    }

    #[test]
    fn device_codes_are_told_from_other_words() {
        assert_eq!(
            device_code_in("code: ABCD-1234").as_deref(),
            Some("ABCD-1234")
        );
        assert_eq!(device_code_in("(expires in 15 minutes)"), None);
        assert_eq!(device_code_in("2026-12-16"), None);
        assert_eq!(device_code_in("sign-in"), None);
        assert_eq!(device_code_in("AB-12"), None);
    }

    #[test]
    fn failed_jobs_say_why_in_a_code() {
        let job = Mutex::new(Job {
            id: "s-1".to_owned(),
            engine: SetupEngine::Codex,
            phase: Phase::SigningIn,
            tail: Vec::new(),
            path: None,
            version: None,
            sign_in_url: None,
            sign_in_code: Some("ABCD-1234".to_owned()),
            signed_in: None,
            error: None,
            error_code: None,
        });
        fail(&job, FailCode::LoginTimeout, "too slow");
        let view = job.lock().unwrap().view();
        assert_eq!(view["engine"], "codex");
        assert_eq!(view["phase"], "failed");
        assert_eq!(view["errorCode"], "login_timeout");
        assert_eq!(view["signInCode"], "ABCD-1234");
        for (code, word) in [
            (FailCode::CliNotFound, "cli_not_found"),
            (FailCode::InstallFailed, "install_failed"),
            (FailCode::LoginFailed, "login_failed"),
            (FailCode::DeviceAuthUnavailable, "device_auth_unavailable"),
            (FailCode::NotSignedIn, "not_signed_in"),
        ] {
            assert_eq!(code.word(), word);
        }
    }

    /// A stand-in `codex`: `login --device-auth` prints its page and code, then signs in (a file
    /// appears) and ends; `login status` answers from that file.
    #[cfg(unix)]
    fn fake_codex(dir: &Path, device_auth: bool) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let marker = dir.join("signed-in");
        let device = if device_auth {
            "echo 'Open https://auth.example.com/codex/device'; echo 'Code: WXYZ-9876'; sleep 0.2; touch \"$M\"; exit 0"
        } else {
            "echo \"error: unexpected argument '--device-auth' found\" >&2; exit 2"
        };
        let script = format!(
            "#!/bin/sh\nM='{}'\nif [ \"$1 $2\" = 'login status' ]; then [ -f \"$M\" ]; exit $?; fi\n\
             if [ \"$1 $2\" = 'login --device-auth' ]; then {device}; fi\n\
             if [ \"$1\" = 'login' ]; then echo 'Visit https://auth.example.com/oauth/authorize?x=1'; sleep 0.2; touch \"$M\"; exit 0; fi\n\
             exit 1\n",
            marker.display()
        );
        let path = dir.join("codex");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    fn codex_job() -> Arc<Mutex<Job>> {
        Arc::new(Mutex::new(Job {
            id: "s-1".to_owned(),
            engine: SetupEngine::Codex,
            phase: Phase::Verifying,
            tail: Vec::new(),
            path: None,
            version: None,
            sign_in_url: None,
            sign_in_code: None,
            signed_in: None,
            error: None,
            error_code: None,
        }))
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_signs_in_with_a_device_code() {
        let dir = tempfile::tempdir().unwrap();
        let codex = fake_codex(dir.path(), true);
        let job = codex_job();
        let watched = Arc::clone(&job);
        let seen = tokio::spawn(async move {
            loop {
                let view = watched.lock().unwrap().view();
                if view["phase"] == "signing_in" {
                    return view;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        sign_in_codex(&codex, &job).await;
        let signing = seen.await.unwrap();
        assert_eq!(
            signing["signInUrl"],
            "https://auth.example.com/codex/device"
        );
        assert_eq!(signing["signInCode"], "WXYZ-9876");
        let done = job.lock().unwrap().view();
        assert_eq!(done["phase"], "done", "{done}");
        assert_eq!(done["signedIn"], true);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_without_device_sign_in_falls_back_to_its_page() {
        let dir = tempfile::tempdir().unwrap();
        let codex = fake_codex(dir.path(), false);
        let job = codex_job();
        sign_in_codex(&codex, &job).await;
        let done = job.lock().unwrap().view();
        assert_eq!(done["phase"], "done", "{done}");
        assert_eq!(
            done["signInUrl"],
            "https://auth.example.com/oauth/authorize?x=1"
        );
        assert!(done["signInCode"].is_null());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_codex_that_never_signs_in_fails_with_a_code() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("codex");
        std::fs::write(
            &path,
            "#!/bin/sh\nif [ \"$1 $2\" = 'login status' ]; then exit 1; fi\n\
             echo 'Open https://auth.example.com/codex/device'; echo 'Code: WXYZ-9876'; exit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let job = codex_job();
        sign_in_codex(&path, &job).await;
        let done = job.lock().unwrap().view();
        assert_eq!(done["phase"], "failed");
        assert_eq!(done["errorCode"], "not_signed_in");
    }

    #[test]
    fn job_ids_look_like_ids() {
        let id = job_id();
        assert!(id.starts_with("s-"));
        assert_eq!(id.len(), 18);
        assert!(ids(&EngineSetup::default()).is_empty());
        assert_eq!(install_dir(Path::new("/u")), Path::new("/u/.local/bin"));
    }
}
