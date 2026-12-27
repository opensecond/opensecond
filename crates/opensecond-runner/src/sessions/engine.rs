//! The sessions: each one runs the agent in a folder, keeps its agent session id, takes its
//! next turn when the server sends one, can be interrupted or stopped, and reports every change
//! as it happens.
//!
//! - A turn is one message and its answer. Turns queue one behind the other (never folded into
//!   the running one), so each answer belongs to exactly one turn.
//! - A session starts on the account with the most room. When a turn ends on a usage limit, the
//!   account is marked out and the session moves to the next one and carries on with the same
//!   turn. All out: the turn fails, saying when one is free, and the session carries on then by
//!   itself.
//! - A runner restart (or a crashed agent process) resumes every turn that was running, by
//!   session id, with a short "carry on" message; queued turns follow.
//! - The owner's own sessions (`meta.direct`) are driven from an app: no work instructions,
//!   their own words, and a question (`AskUserQuestion`) goes to the app as a card while the
//!   session waits for the answer.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant};

use std::fmt::Write as _;

use opensecond_api::compute::{
    ComputeDirectiveDto, DriverKindDto, GitWorktreeSnapshotDto, QuotaHitDto, SwarmModeDto,
};
use opensecond_core::failover::says_out_of_usage_for;
use opensecond_core::providers::continuation::{
    ContinuationOutcome, ContinuationStrategy, strategy_for,
};
use opensecond_core::providers::{
    AcpModelError, CompactionPolicy, DriverKind, IdleCompactionMode, ProviderRecord, compaction,
    continuation_family, is_invalid_argument_error, is_not_found_error,
};
use opensecond_core::session_lifecycle::RUNNER_IDLE_TIMEOUT;
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, mpsc};

use super::folders::{self, WorktreeAsk};
use super::live::Watchers;
use super::prompts;
use crate::accounts::{self, Account, Accounts, PoolWork, Provider, Work};
use crate::config::Config;
use crate::engine::switch::{Engines, Route};
use crate::engine::{
    Agent, AgentOutput, DriverStrategy, Engine, Launch, LiveReconfigure, PermissionPolicy,
    ReconfigureResult, ReconfigureStrategy, SessionStart,
};
use crate::files::Files;
use crate::report::Reporter;
use crate::store::{self, SessionChange, Store, event, now, session, turn};
use crate::text::{clip, diff_of_limit, doing, mb, tool_summary};
use crate::wire::{self, Refused, event as ev, live};

/// A session with nothing to do closes its agent process after this long; its next turn resumes it.
const IDLE: Duration = RUNNER_IDLE_TIMEOUT;
/// How often the sessions waiting for a free account look for one.
const RESUME_EVERY: Duration = Duration::from_mins(1);
/// How often the watchdog looks for a running turn whose agent has gone quiet.
const WATCH_EVERY: Duration = Duration::from_mins(1);
/// A running turn whose agent has said nothing for this long is asked to stop, then carried on.
const QUIET: Duration = Duration::from_mins(30);
/// The session meta's key for the ACP agent's id of its conversation.
const ACP_SESSION: &str = "acpSession";
/// The session meta's key for the Codex thread id.
const CODEX_THREAD: &str = "codexThread";
/// The session meta's key for the `OpenCode` session id.
const OPENCODE_SESSION: &str = "opencodeSession";

type Boxed<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// Controls whether an emitted `ev::ACCOUNT` payload omits or includes `resumeAt`.
#[derive(Clone, Copy)]
enum ResumeAtField<'a> {
    Omit,
    Emit(Option<&'a str>),
}

/// The running turn's output tokens so far.
#[derive(Debug, Clone, Copy, Default)]
struct Tok {
    out: u64,
    thought: u64,
    think: u64,
    chars: u64,
    at: Option<Instant>,
}

/// A sub-agent the session runs, for the live head.
#[derive(Debug, Clone)]
struct AgentInfo {
    id: String,
    description: String,
    tokens: u64,
    tools: u64,
    last: Option<String>,
    running: bool,
    started: String,
    ended: Option<Instant>,
}

/// What the machine sample and `/health` read of a session without waiting for its lock: a
/// session busy with its agent's messages holds its lock for a while, and counting the running
/// turns must not queue behind every one of them.
#[derive(Debug, Default)]
struct Flags {
    /// A turn runs.
    running: AtomicBool,
    /// Its agent process is open.
    open: AtomicBool,
}

/// A session's flags and its live state, as the runner keeps them.
type Slot = (Arc<Flags>, Arc<Mutex<Live>>);

/// Live reconfiguration updates deferred until the active turn or compaction finishes.
#[derive(Debug, Default)]
struct PendingReconfigure {
    model: Option<(String, Option<String>)>,
    permission: Option<PermissionPolicy>,
}

impl PendingReconfigure {
    fn clear(&mut self) {
        self.model = None;
        self.permission = None;
    }
}

/// A session's live state while the runner runs it.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate fact about the running turn, set and cleared at different times"
)]
struct Live {
    id: String,
    /// Its turn and agent, readable without the lock; kept by `set_turn` and `set_agent`.
    flags: Arc<Flags>,
    agent: Option<Agent>,
    /// Which agent process is the current one: a process replaced on purpose stops being heard.
    generation: u64,
    turn: Option<String>,
    limit: Option<(Option<String>, String)>,
    interrupting: bool,
    stopping: bool,
    moving: bool,
    reopen: bool,
    asked: bool,
    crashes: u32,
    acp_not_found_retries: u8,
    acp_invalid_argument_retries: u8,
    acp_invalid_argument_session: Option<String>,
    last_text: String,
    told_at: Option<Instant>,
    used_at: Instant,
    background: i64,
    doing: String,
    partial: String,
    usage: Option<(u64, Option<f64>)>,
    thinking: String,
    think_at: Option<(Instant, String)>,
    tok: Tok,
    todos: Option<Vec<Value>>,
    creating: HashMap<String, Value>,
    agents: HashMap<String, AgentInfo>,
    is_room: bool,
    mcp_token: Option<String>,
    permission: Option<String>,
    secret_calls: HashSet<String>,
    context: super::context::ContextTracker,
    compacting: bool,
    compacted_while_idle: bool,
    last_turn_ended_at: Option<Instant>,
    pending_reconfigure: PendingReconfigure,
}

impl Live {
    fn new(id: &str, flags: Arc<Flags>) -> Self {
        Self {
            id: id.to_owned(),
            flags,
            agent: None,
            generation: 0,
            turn: None,
            limit: None,
            interrupting: false,
            stopping: false,
            moving: false,
            reopen: false,
            asked: false,
            crashes: 0,
            acp_not_found_retries: 0,
            acp_invalid_argument_retries: 0,
            acp_invalid_argument_session: None,
            last_text: String::new(),
            told_at: None,
            used_at: Instant::now(),
            background: 0,
            doing: String::new(),
            partial: String::new(),
            usage: None,
            thinking: String::new(),
            think_at: None,
            tok: Tok::default(),
            todos: None,
            creating: HashMap::new(),
            agents: HashMap::new(),
            is_room: false,
            mcp_token: None,
            permission: None,
            secret_calls: HashSet::new(),
            context: super::context::ContextTracker::default(),
            compacting: false,
            compacted_while_idle: false,
            last_turn_ended_at: None,
            pending_reconfigure: PendingReconfigure::default(),
        }
    }

    fn tokens(&self) -> u64 {
        self.tok.out + self.tok.thought + self.tok.think + self.tok.chars.div_ceil(4)
    }

    /// Clears what belonged to the turn that just ended.
    /// The running turn (or none), with its flag.
    fn set_turn(&mut self, turn: Option<String>) {
        self.flags.running.store(turn.is_some(), Ordering::Relaxed);
        self.turn = turn;
    }

    /// The agent process (or none), with its flag.
    fn set_agent(&mut self, agent: Option<Agent>) {
        self.flags.open.store(agent.is_some(), Ordering::Relaxed);
        self.agent = agent;
    }

    /// Takes the agent process out, clearing its flag.
    fn take_agent(&mut self) -> Option<Agent> {
        self.flags.open.store(false, Ordering::Relaxed);
        self.agent.take()
    }

    fn turn_ended(&mut self) {
        self.set_turn(None);
        self.last_text.clear();
        self.limit = None;
        self.interrupting = false;
        self.crashes = 0;
        self.acp_not_found_retries = 0;
        self.acp_invalid_argument_retries = 0;
        self.doing.clear();
        self.partial.clear();
        self.asked = false;
        self.thinking.clear();
        self.think_at = None;
        self.tok = Tok::default();
        self.secret_calls.clear();
        self.context.begin_turn();
    }
}

/// What kind of ACP failure triggered a fresh-session recovery retry.
#[derive(Clone, Copy)]
enum AcpRecoveryKind {
    NotFound,
    InvalidArgument,
}

/// What the machine sample says of the sessions.
#[derive(Debug, Clone, Default)]
pub struct Summary {
    /// Turns running now.
    pub running: u64,
    /// Sessions with an agent process open.
    pub open: u64,
    /// Turns waiting.
    pub queued: u64,
    /// The sessions that are doing something, up to 40.
    pub list: Vec<Value>,
}

/// What `POST /sessions` takes.
pub type OpenAsk = Map<String, Value>;

/// The MCP servers and skills the owner turned off.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Off {
    /// MCP servers.
    pub mcp: Vec<String>,
    /// Skills.
    pub skills: Vec<String>,
}

fn meta_of(s: &session::Model) -> Map<String, Value> {
    s.meta
        .as_deref()
        .and_then(|m| serde_json::from_str::<Value>(m).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn directive_of(s: &session::Model) -> Option<ComputeDirectiveDto> {
    meta_of(s)
        .get("computeDirective")
        .and_then(|v| serde_json::from_value::<ComputeDirectiveDto>(v.clone()).ok())
}

const fn driver_from_api(driver: DriverKindDto) -> DriverKind {
    match driver {
        DriverKindDto::Claude => DriverKind::Claude,
        DriverKindDto::Acp => DriverKind::Acp,
        DriverKindDto::Codex => DriverKind::Codex,
        DriverKindDto::OpenCode => DriverKind::OpenCode,
        DriverKindDto::Http => DriverKind::Http,
    }
}

fn apply_directive_env(set_env: &mut Vec<(String, String)>, directive: &ComputeDirectiveDto) {
    set_env.push((
        "OPENSECOND_DIRECTIVE_ID".to_owned(),
        directive.directive_id.clone(),
    ));
    if let Some(fence) = directive.fence_token {
        set_env.push(("OPENSECOND_FENCE_TOKEN".to_owned(), fence.to_string()));
    }
    if let Some(budget) = &directive.swarm_budget {
        let mode = match &budget.mode {
            SwarmModeDto::Single { .. } => "single",
            SwarmModeDto::NativeSwarm { .. } => "native_swarm",
            SwarmModeDto::MacroDag { .. } => "macro_dag",
        };
        set_env.push(("OPENSECOND_SWARM_MODE".to_owned(), mode.to_owned()));
        set_env.push((
            "OPENSECOND_SWARM_MAX_PARALLEL".to_owned(),
            budget.max_parallel().to_string(),
        ));
        set_env.push((
            "OPENSECOND_SWARM_TOKEN_BUDGET".to_owned(),
            budget.total_token_budget(3_000_000).to_string(),
        ));
    }
}

fn snapshot_to_dto(snap: opensecond_compute::GitWorktreeSnapshot) -> GitWorktreeSnapshotDto {
    GitWorktreeSnapshotDto {
        worktree_path: snap.worktree_path,
        branch: snap.branch,
        base_sha: snap.base_sha,
        head_sha: snap.head_sha,
        staged_files: snap.staged_files,
        unstaged_diff_stat: snap.unstaged_diff_stat,
        untracked_files: snap.untracked_files,
    }
}

fn is_direct(s: &session::Model) -> bool {
    meta_of(s).get("direct") == Some(&Value::Bool(true))
}

fn secret_in_input(name: &str, input: &Value) -> bool {
    for key in ["file_path", "path", "Path", "target_file"] {
        if let Some(p) = input.get(key).and_then(Value::as_str)
            && Files::is_secret_path(p)
        {
            return true;
        }
    }
    if name == "Bash"
        && let Some(cmd) = input.get("command").and_then(Value::as_str)
    {
        return cmd.split_whitespace().any(Files::is_secret_path);
    }
    false
}

/// A JSON value as text (a string as it is, a number or a bool printed).
fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// Ensures an HTTP MCP server entry (one carrying a string `url`) specifies `"type": "http"`.
fn ensure_http_type(entry: &mut Map<String, Value>) {
    if entry.get("url").and_then(Value::as_str).is_some()
        && entry
            .get("type")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        entry.insert("type".to_owned(), Value::String("http".to_owned()));
    }
}

/// Normalizes a room session's `mcp` metadata into a `mcpServers` map (`{ name: { type, ... } }`),
/// wrapping a legacy flat `{ url, headers }` object under [`wire::SERVER_NAME`] and ensuring HTTP
/// entries carry `"type": "http"`.
fn normalize_room_mcp(mcp: &Value) -> Option<Value> {
    let Value::Object(obj) = mcp else {
        return None;
    };
    if obj.is_empty() {
        return None;
    }
    if obj.get("url").and_then(Value::as_str).is_some() {
        let mut entry = obj.clone();
        ensure_http_type(&mut entry);
        let servers = Map::from_iter([(wire::SERVER_NAME.to_owned(), Value::Object(entry))]);
        return Some(Value::Object(servers));
    }
    let mut servers = Map::new();
    for (name, value) in obj {
        if let Value::Object(mut entry) = value.clone() {
            ensure_http_type(&mut entry);
            servers.insert(name.clone(), Value::Object(entry));
        }
    }
    (!servers.is_empty()).then_some(Value::Object(servers))
}

fn iso_of(at: std::time::SystemTime) -> String {
    jiff::Timestamp::try_from(at).map_or_else(
        |_| now(),
        |t| t.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
    )
}

/// A model id as the agent takes it (an alias, a full id, `[1m]`, a provider's id).
///
/// # Errors
/// 400 for anything else.
pub fn model_of(m: Option<&Value>) -> Result<Option<String>, Refused> {
    let s = text(m);
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let ok = s.len() <= 160
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.:/-[]".contains(c));
    if ok {
        Ok(Some(s.to_owned()))
    } else {
        Err(Refused::bad(format!(
            "no model {}",
            clip(&format!("{s:?}"), 90)
        )))
    }
}

fn effort_of(v: Option<&Value>) -> Result<Option<String>, Refused> {
    let e = text(v);
    if e.is_empty() {
        return Ok(None);
    }
    if wire::EFFORTS.contains(&e.as_str()) {
        Ok(Some(e))
    } else {
        Err(Refused::bad(format!("no effort {e}")))
    }
}

fn db(e: &store::StoreError) -> Refused {
    tracing::error!("{e}");
    Refused::new(500, "the runner's database failed")
}

/// A random id part: `n` bytes as lowercase hex.
fn hex(n: usize) -> String {
    let mut b = vec![0_u8; n];
    if getrandom::getrandom(&mut b).is_err() {
        // No system randomness: the time keeps ids apart well enough for one runner.
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for (i, x) in b.iter_mut().enumerate() {
            *x = u8::try_from((t >> (i * 8)) & 0xff).unwrap_or_default();
        }
    }
    b.iter().fold(String::with_capacity(n * 2), |mut s, x| {
        use std::fmt::Write as _;
        write!(s, "{x:02x}").unwrap_or_default();
        s
    })
}

/// A random UUID (version 4), as the agent takes a session id.
#[must_use]
pub fn uuid() -> String {
    let h = hex(16);
    let mut c: Vec<char> = h.chars().collect();
    c[12] = '4';
    c[16] = ['8', '9', 'a', 'b'][usize::from(
        c[16]
            .to_digit(16)
            .map_or(0, |d| u8::try_from(d % 4).unwrap_or(0)),
    )];
    let s: String = c.into_iter().collect();
    format!(
        "{}-{}-{}-{}-{}",
        &s[0..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..32]
    )
}

/// The runner's sessions.
#[derive(Debug)]
pub struct Sessions {
    store: Store,
    accounts: Arc<Accounts>,
    reporter: Arc<Reporter>,
    files: Arc<Files>,
    config: Arc<Config>,
    engines: Engines,
    lives: StdMutex<HashMap<String, Slot>>,
    /// Who watches each session live.
    pub watchers: Watchers,
    off: StdMutex<Off>,
    generations: AtomicU64,
    me: Weak<Self>,
}

impl Sessions {
    /// The sessions of this runner.
    #[must_use]
    pub fn new(
        store: Store,
        accounts: Arc<Accounts>,
        reporter: Arc<Reporter>,
        files: Arc<Files>,
        config: Arc<Config>,
        engines: Engines,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            store,
            accounts,
            reporter,
            files,
            config,
            engines,
            lives: StdMutex::default(),
            watchers: Watchers::default(),
            off: StdMutex::default(),
            generations: AtomicU64::new(1),
            me: me.clone(),
        })
    }

    /// The store.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    fn live(&self, id: &str) -> Arc<Mutex<Live>> {
        let made = || {
            let flags = Arc::new(Flags::default());
            (
                Arc::clone(&flags),
                Arc::new(Mutex::new(Live::new(id, flags))),
            )
        };
        let Ok(mut m) = self.lives.lock() else {
            return made().1;
        };
        Arc::clone(&m.entry(id.to_owned()).or_insert_with(made).1)
    }

    fn all_lives(&self) -> Vec<Arc<Mutex<Live>>> {
        self.lives.lock().map_or_else(
            |_| Vec::new(),
            |m| m.values().map(|(_, l)| Arc::clone(l)).collect(),
        )
    }

    /// Every session's flags, by id, read without their locks.
    fn all_flags(&self) -> Vec<(String, bool, bool)> {
        self.lives.lock().map_or_else(
            |_| Vec::new(),
            |m| {
                m.iter()
                    .map(|(id, (f, _))| {
                        (
                            id.clone(),
                            f.running.load(Ordering::Relaxed),
                            f.open.load(Ordering::Relaxed),
                        )
                    })
                    .collect()
            },
        )
    }

    async fn session(&self, id: &str) -> Option<session::Model> {
        self.store.session(id).await.ok().flatten()
    }

    async fn turn_row(&self, id: Option<&str>) -> Option<turn::Model> {
        self.store.turn(id?).await.ok().flatten()
    }

    async fn change(&self, id: &str, c: SessionChange) {
        if let Err(e) = self.store.change_session(id, c).await {
            tracing::error!(session = id, "{e}");
        }
    }

    async fn save_turn(&self, t: turn::Model) {
        if let Err(e) = self.store.save_turn(t).await {
            tracing::error!("{e}");
        }
    }

    // ── Shapes ──────────────────────────────────────────────────────────────────────────────

    /// Whether `s` is a room-backed hut session (`meta.kind == "room"`), excluded from the
    /// Sessions list while still counted in runner capacity.
    #[must_use]
    pub fn is_room(s: &session::Model) -> bool {
        meta_of(s).get("kind").and_then(Value::as_str) == Some("room")
    }

    /// A session as the protocol carries it.
    #[must_use]
    pub fn shape(&self, s: &session::Model) -> Map<String, Value> {
        let meta = s
            .meta
            .as_deref()
            .and_then(|m| serde_json::from_str::<Value>(m).ok())
            .unwrap_or(Value::Null);
        let engine_word = match self.session_driver(s) {
            DriverKind::Acp => "acp",
            DriverKind::Codex => "codex",
            DriverKind::OpenCode => "opencode",
            DriverKind::Claude | DriverKind::Http | DriverKind::Other(_) => "claude",
        };
        let mut map = obj(json!({
            "id": s.id, "title": s.title, "cwd": s.cwd, "project": s.project, "status": s.status, "account": s.account,
            "claude": s.claude, "worktree": s.worktree, "branch": s.branch, "meta": meta, "created": s.created,
            "updated": s.updated, "model": s.model.clone().or_else(|| self.config.model.clone()), "effort": s.effort,
            "engine": engine_word,
        }));
        if let Some(kind) = meta.get("kind").and_then(Value::as_str) {
            map.insert("kind".to_owned(), Value::String(kind.to_owned()));
        }
        map
    }

    /// A turn as the protocol carries it.
    #[must_use]
    pub fn turn_shape(t: Option<&turn::Model>) -> Value {
        let Some(t) = t else { return Value::Null };
        let accounts = t
            .accounts
            .as_deref()
            .and_then(|a| serde_json::from_str::<Value>(a).ok())
            .unwrap_or_else(|| json!([]));
        json!({ "id": t.id, "n": t.n, "prompt": t.prompt, "by": t.by, "requested": t.requested, "started": t.started,
                "ended": t.ended, "outcome": t.outcome, "last": t.last, "accounts": accounts })
    }

    /// A stored step as the transcript carries it.
    #[must_use]
    pub fn step_of(e: &event::Model) -> Value {
        let mut m = obj(json!({ "seq": e.seq, "turn": e.turn, "at": e.at, "kind": e.kind }));
        if let Some(Value::Object(data)) =
            e.data.as_deref().and_then(|d| serde_json::from_str(d).ok())
        {
            for (k, v) in data {
                m.entry(k).or_insert(v);
            }
        }
        Value::Object(m)
    }

    fn head_with(
        &self,
        s: &session::Model,
        l: Option<&Live>,
        started: Option<String>,
        queued: u64,
    ) -> Value {
        let mut h = self.shape(s);
        let running = l.is_some_and(|l| l.turn.is_some());
        let agents: Vec<Value> = l.map_or_else(Vec::new, |l| {
            l.agents
                .values()
                .filter(|a| a.running || a.ended.is_some_and(|e| e.elapsed() < Duration::from_mins(10)))
                .map(|a| json!({ "id": a.id, "description": a.description, "tokens": a.tokens, "tools": a.tools,
                                 "last": a.last, "running": a.running, "started": a.started }))
                .collect()
        });
        h.insert("running".to_owned(), Value::Bool(running));
        h.insert(
            "doing".to_owned(),
            l.filter(|l| l.turn.is_some() && !l.doing.is_empty())
                .map_or(Value::Null, |l| Value::String(l.doing.clone())),
        );
        h.insert(
            "since".to_owned(),
            started.map_or(Value::Null, Value::String),
        );
        h.insert(
            "turn".to_owned(),
            l.and_then(|l| l.turn.clone())
                .map_or(Value::Null, Value::String),
        );
        h.insert(
            "tokens".to_owned(),
            l.filter(|l| l.turn.is_some())
                .map_or(Value::Null, |l| json!(l.tokens())),
        );
        h.insert("agents".to_owned(), Value::Array(agents));
        h.insert("queued".to_owned(), json!(queued));
        if let Some(ctx) = l.and_then(|l| l.context.snapshot()) {
            h.insert("context".to_owned(), ctx);
        }
        Value::Object(h)
    }

    async fn head_locked(&self, l: &Live) -> Option<Value> {
        let s = self.session(&l.id).await?;
        let started = self
            .turn_row(l.turn.as_deref())
            .await
            .and_then(|t| t.started);
        let queued = self.store.queued(&l.id).await.unwrap_or(0);
        Some(self.head_with(&s, Some(l), started, queued))
    }

    /// The session's head: as stored, plus what runs now (its step, since when, tokens,
    /// sub-agents, what waits).
    pub async fn head_of(&self, id: &str) -> Option<Value> {
        let live = self.live(id);
        let l = live.lock().await;
        self.head_locked(&l).await
    }

    /// What the running turn is typing and thinking now, for a watcher who joins late.
    pub async fn typing(&self, id: &str) -> Option<(String, String, String, Option<String>)> {
        let live = self.live(id);
        let l = live.lock().await;
        let turn = l.turn.clone()?;
        Some((
            turn,
            l.partial.clone(),
            l.thinking.clone(),
            l.think_at.as_ref().map(|(_, s)| s.clone()),
        ))
    }

    async fn push_head(&self, l: &Live) {
        if self.watchers.has(&l.id)
            && let Some(h) = self.head_locked(l).await
        {
            self.watchers
                .send(&l.id, &json!({ "type": live::HEAD, "session": h }));
        }
    }

    // ── Steps and events ────────────────────────────────────────────────────────────────────

    /// Writes a transcript step and sends it to whoever watches live.
    async fn note(&self, l: &mut Live, turn: Option<&str>, kind: &str, data: Value) {
        let mut data = obj(data);
        data.retain(|_, v| !v.is_null());
        let parent = data.contains_key("parent");
        match self
            .store
            .add_event(&l.id, turn, kind, &Value::Object(data))
            .await
        {
            Ok(e) => {
                if self.watchers.has(&l.id) {
                    self.watchers.send(
                        &l.id,
                        &json!({ "type": live::STEP, "step": Self::step_of(&e) }),
                    );
                }
            }
            Err(e) => tracing::error!(session = %l.id, "cannot write a step: {e}"),
        }
        if kind == "text" && !parent {
            l.partial.clear();
        }
    }

    /// Reports a change of a session to the server, with the session as it is now.
    async fn tell(&self, l: &Live, kind: &str, extra: Value) {
        let Some(s) = self.session(&l.id).await else {
            return;
        };
        let mut body = obj(extra);
        body.insert("session".to_owned(), Value::Object(self.shape(&s)));
        self.reporter.tell(&l.id, kind, body).await;
        self.push_head(l).await;
    }

    /// Writes a `system` step in a session's transcript (a file arrived, for one).
    pub async fn note_system(&self, id: &str, words: &str) {
        let live = self.live(id);
        let mut l = live.lock().await;
        self.note(&mut l, None, "system", json!({ "text": words }))
            .await;
    }

    // ── Accounts ────────────────────────────────────────────────────────────────────────────

    fn work(&self, s: &session::Model) -> Work {
        let meta = meta_of(s);
        let model = s.model.clone().or_else(|| self.config.model.clone());
        let pin = meta.get("pin").and_then(Value::as_str);
        let only = self.accounts.only_for(pin, model.as_deref());
        Work {
            project: s.project.clone(),
            cwd: Some(s.origin.clone().unwrap_or_else(|| s.cwd.clone())),
            opt_in: meta.get("optIn") == Some(&Value::Bool(true)) || only.is_some(),
            only,
            model,
            ..Work::default()
        }
    }

    fn account_for(&self, s: &session::Model) -> Option<Account> {
        self.accounts.pick(&Work {
            prefer: s.account.clone(),
            ..self.work(s)
        })
    }

    fn pool_id_of(meta: &Map<String, Value>) -> String {
        meta.get("poolId")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .unwrap_or("direct")
            .to_owned()
    }

    fn session_record(&self, s: &session::Model) -> Option<ProviderRecord> {
        let model = s.model.as_deref().or(self.config.model.as_deref());
        let providers = self.accounts.providers().list();
        if let Some(id) = s.account.as_deref()
            && let Some(rec) = providers.iter().find(|r| r.id.as_str() == id)
        {
            return Some(rec.clone());
        }
        self.engines.record_for(s.account.as_deref(), model)
    }

    fn family_of(&self, s: &session::Model, rec: Option<&ProviderRecord>) -> String {
        if let Some(r) = rec {
            return continuation_family(r);
        }
        match self.session_driver(s) {
            DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
            DriverKind::Codex => "codex:~/.codex".to_owned(),
            DriverKind::OpenCode => "opencode:local".to_owned(),
            DriverKind::Acp => format!("acp:{}", s.account.as_deref().unwrap_or("acp")),
            DriverKind::Other(w) => format!("{w}:{}", s.account.as_deref().unwrap_or(w.as_str())),
        }
    }

    fn pool_pick_for(&self, s: &session::Model, exclude: &[&str]) -> Option<ProviderRecord> {
        let rec = self.session_record(s);
        let family = self.family_of(s, rec.as_ref());
        let w = self.work(s);
        let cwd = w.cwd.as_deref();
        let req = PoolWork {
            current: s.account.as_deref(),
            exclude,
            project: s.project.as_deref(),
            cwd,
            model: w.model.as_deref(),
            opt_in: w.opt_in,
            only: w.only.as_deref(),
        };
        self.accounts.pick_in_family(&family, &req)
    }

    fn continuation_outcome_for(
        from_rec: Option<&ProviderRecord>,
        to_rec: &ProviderRecord,
        resumed: bool,
        force_afresh: bool,
    ) -> (ContinuationOutcome, String) {
        if force_afresh {
            return (
                ContinuationOutcome::ManualReset,
                "manual start afresh".to_owned(),
            );
        }
        let strategy = from_rec.map_or_else(
            || match to_rec.driver {
                DriverKind::Claude | DriverKind::Http => ContinuationStrategy::RelinkTranscript,
                DriverKind::Codex | DriverKind::OpenCode => ContinuationStrategy::SharedStore,
                DriverKind::Acp | DriverKind::Other(_) => ContinuationStrategy::FreshOnly,
            },
            |from| strategy_for(from, to_rec, true, false),
        );
        match (strategy, resumed) {
            (ContinuationStrategy::RelinkTranscript, true) => (
                ContinuationOutcome::Relinked,
                format!("relinked transcript to {}", to_rec.id),
            ),
            (ContinuationStrategy::SharedStore, true) => {
                let what = match to_rec.driver {
                    DriverKind::Codex => "codex thread",
                    DriverKind::OpenCode => "opencode session",
                    _ => "shared session",
                };
                (
                    ContinuationOutcome::ResumedShared,
                    format!("resumed shared {what} on {}", to_rec.id),
                )
            }
            _ => (
                ContinuationOutcome::StartedAfresh,
                format!("started fresh session on {}", to_rec.id),
            ),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "structured ev::ACCOUNT builder keeps failover and manual-switch payloads uniform"
    )]
    fn account_event_payload(
        turn: Option<&turn::Model>,
        from: Option<&str>,
        to: Option<&str>,
        why: &str,
        from_name: &str,
        to_name: Option<&str>,
        resume_at: ResumeAtField<'_>,
        pool_id: &str,
        family: &str,
        driver: &DriverKind,
        outcome: ContinuationOutcome,
        detail: Option<&str>,
    ) -> Value {
        let mut obj = Map::new();
        if let Some(t) = turn {
            obj.insert("turn".to_owned(), Self::turn_shape(Some(t)));
        }
        obj.insert("from".to_owned(), from.map_or(Value::Null, |f| json!(f)));
        obj.insert("to".to_owned(), to.map_or(Value::Null, |t| json!(t)));
        obj.insert("why".to_owned(), json!(why));
        obj.insert("fromName".to_owned(), json!(from_name));
        if let Some(tn) = to_name {
            obj.insert("toName".to_owned(), json!(tn));
        }
        if let ResumeAtField::Emit(ra) = resume_at {
            obj.insert("resumeAt".to_owned(), json!(ra));
        }
        obj.insert("poolId".to_owned(), json!(pool_id));
        obj.insert("continuationFamily".to_owned(), json!(family));
        obj.insert("driver".to_owned(), json!(driver.as_str()));
        obj.insert("outcome".to_owned(), json!(outcome.as_str()));
        if let Some(d) = detail {
            obj.insert("detail".to_owned(), json!(d));
        }
        Value::Object(obj)
    }

    fn name_of(&self, id: Option<&str>) -> String {
        self.accounts.name_of(id)
    }

    /// The runner's engines.
    #[must_use]
    pub const fn engines(&self) -> &Engines {
        &self.engines
    }

    /// The driver running `s`.
    fn session_driver(&self, s: &session::Model) -> DriverKind {
        if let Some(dir) = directive_of(s) {
            return driver_from_api(dir.target.driver);
        }
        let model = s.model.as_deref().or(self.config.model.as_deref());
        if let Some(rec) = self.engines.record_for(s.account.as_deref(), model) {
            return rec.driver;
        }
        match model.map(|m| self.engines.route(m)) {
            Some(Route::Acp | Route::AcpOff(_)) => DriverKind::Acp,
            Some(Route::Codex) => DriverKind::Codex,
            Some(Route::OpenCode) => DriverKind::OpenCode,
            _ => DriverKind::Claude,
        }
    }

    /// Whether the session runs on a non-Claude engine (`acp`, `codex`, or `opencode`).
    fn is_non_claude(&self, s: &session::Model) -> bool {
        !self.session_driver(s).is_account()
    }

    fn driver_strategy(&self, s: &session::Model) -> DriverStrategy {
        DriverStrategy::for_driver(&self.session_driver(s))
    }

    fn compaction_policy(&self, s: &session::Model) -> Option<CompactionPolicy> {
        let strategy = self.driver_strategy(s);
        let model = s.model.as_deref().or(self.config.model.as_deref());
        let configured = self.engines.compaction_policy(s.account.as_deref(), model);
        strategy.compact.resolve_policy(configured.as_ref())
    }

    fn idle_timeout(&self, s: Option<&session::Model>) -> Duration {
        let Some(s) = s else {
            return IDLE;
        };
        let Some(policy) = self.compaction_policy(s) else {
            return IDLE;
        };
        if policy.idle_timeout_minutes.is_some() {
            compaction::effective_idle_timeout(Some(&policy))
        } else {
            IDLE
        }
    }

    /// Why `(instance_id, model)` can't run on a non-Claude engine here.
    fn non_claude_refusal(
        &self,
        instance_id: Option<&str>,
        model: Option<&str>,
    ) -> Option<Refused> {
        if let Some(id) = instance_id
            && let Some(rec) = self.engines.record_for(Some(id), model)
            && !rec.driver.is_account()
        {
            if !rec.enabled {
                return Some(Refused::conflict(format!(
                    "{} is turned off on {}",
                    rec.label, self.config.name
                )));
            }
            if rec.driver == DriverKind::Acp
                && !self.engines.has_acp()
                && rec.command.is_none()
                && rec.registry.is_none()
            {
                return Some(Refused::conflict(format!(
                    "{} runs on an ACP agent, and none is set up on {}",
                    rec.label, self.config.name
                )));
            }
            return None;
        }
        if let Some(label) = self.engines.acp_off(model) {
            return Some(Refused::conflict(format!(
                "{} runs on the ACP agent {label}, which is turned off on {}",
                model.unwrap_or("that model"),
                self.config.name
            )));
        }
        if let Some(m) = model
            && let Route::Disabled(label) = self.engines.route(m)
        {
            return Some(Refused::conflict(format!(
                "{m} runs on {label}, which is turned off on {}",
                self.config.name
            )));
        }
        if self.engines.wants_acp(model) && !self.engines.can_run_acp(model) {
            return Some(Refused::conflict(format!(
                "{} runs on an ACP agent, and none is set up on {}",
                model.unwrap_or("that model"),
                self.config.name
            )));
        }
        None
    }

    /// The MCP servers and skills turned off: the sessions the assistant starts next get them.
    pub fn set_off(&self, body: &Value) -> Off {
        let names = |k: &str| -> Vec<String> {
            body.get(k)
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .filter(|n| !n.is_empty() && n.len() <= 120)
                        .map(str::to_owned)
                        .collect()
                })
        };
        let off = Off {
            mcp: names("mcp"),
            skills: names("skills"),
        };
        if let Ok(mut o) = self.off.lock() {
            o.clone_from(&off);
        }
        off
    }

    fn off_settings(&self) -> Map<String, Value> {
        let off = self
            .off
            .lock()
            .map_or_else(|_| Off::default(), |o| o.clone());
        let mut m = Map::new();
        if !off.mcp.is_empty() {
            m.insert(
                "deniedMcpServers".to_owned(),
                off.mcp.iter().map(|n| json!({ "serverName": n })).collect(),
            );
        }
        if !off.skills.is_empty() {
            m.insert(
                "skillOverrides".to_owned(),
                Value::Object(
                    off.skills
                        .iter()
                        .map(|n| (n.clone(), json!("off")))
                        .collect(),
                ),
            );
        }
        m
    }

    // ── The agent process ───────────────────────────────────────────────────────────────────

    fn room_launch_parts(
        &self,
        l: &mut Live,
        s: &session::Model,
        cwd: &Path,
        origin: &Path,
    ) -> (Option<Value>, Option<String>, Option<String>, bool) {
        let meta = meta_of(s);
        let room = Self::is_room(s);
        l.is_room = room;
        let direct = is_direct(s);
        let have = folders::instruction_files(cwd);
        let missing: Vec<String> = folders::instruction_files(origin)
            .into_iter()
            .filter(|f| !have.contains(f))
            .collect();
        let project = (!missing.is_empty()).then(|| prompts::project_note(origin, &missing));
        let mcp_servers = if room {
            meta.get("mcp").and_then(normalize_room_mcp)
        } else {
            let mut merged = if self.config.share_mcp {
                self.reporter.shared_mcp()
            } else {
                Map::new()
            };
            if let Some(Value::Object(extra)) = meta.get("mcp").and_then(normalize_room_mcp) {
                for (name, cfg) in extra {
                    merged.insert(name, cfg);
                }
            }
            (!merged.is_empty()).then_some(Value::Object(merged))
        };
        let room_sys = room
            .then(|| {
                meta.get("system")
                    .and_then(Value::as_str)
                    .filter(|p| !p.trim().is_empty())
                    .map(str::to_owned)
            })
            .flatten();
        let append_system_prompt = match (room_sys, project.as_deref()) {
            (Some(mut sys), Some(proj)) => {
                sys.push_str("\n\n");
                sys.push_str(proj);
                Some(sys)
            }
            (Some(sys), None) => Some(sys),
            (None, proj) => Some(prompts::system_append(
                &self.config.instructions,
                direct,
                &self.files.inbox_of(&l.id),
                proj,
            )),
        };
        let permission_mode = if room {
            let resolved = l.permission.clone().or_else(|| {
                meta.get("permission")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
            if l.permission.is_none() {
                l.permission.clone_from(&resolved);
            }
            resolved
        } else {
            None
        };
        let ask_runner = direct || permission_mode.as_deref() == Some("ask");
        (
            mcp_servers,
            append_system_prompt,
            permission_mode,
            ask_runner,
        )
    }

    /// Opens the session's agent process: resumed by its id once it has a transcript, else
    /// started with that id.
    #[expect(
        clippy::too_many_lines,
        reason = "one launch, every one of its options in one place"
    )]
    async fn open_agent(&self, l: &mut Live) -> Result<bool, String> {
        let s = self
            .session(&l.id)
            .await
            .ok_or_else(|| "the session is gone".to_owned())?;
        if self.is_non_claude(&s) {
            return self.open_non_claude(l, &s).await;
        }
        let directive = directive_of(&s);
        let a = if let Some(dir) = directive.as_ref().filter(|d| d.strict_directive) {
            let target_id = dir.target.instance_id.as_str();
            let account = self
                .accounts
                .get(Some(target_id))
                .filter(Account::is_enabled)
                .ok_or_else(|| format!("directive instance `{target_id}` is unavailable"))?;
            if self.accounts.is_limited(&account.id) {
                return Err(format!(
                    "directive instance `{}` is currently on cooldown",
                    account.id
                ));
            }
            account
        } else {
            self.account_for(&s)
                .ok_or_else(|| "no account has room now".to_owned())?
        };
        if Some(&a.id) != s.account.as_ref() {
            self.change(
                &l.id,
                SessionChange {
                    account: Some(Some(a.id.clone())),
                    ..SessionChange::default()
                },
            )
            .await;
        }
        let claude = s.claude.clone().unwrap_or_else(uuid);
        let resumed = s.claude.is_some()
            && self
                .accounts
                .logins
                .link_session(&claude, &a, &self.accounts.list());
        l.moving = false;
        l.reopen = false;
        l.pending_reconfigure.clear();
        let direct = is_direct(&s);
        let origin = PathBuf::from(s.origin.clone().unwrap_or_else(|| s.cwd.clone()));
        let cwd = PathBuf::from(&s.cwd);
        let (mcp_servers, append_system_prompt, permission_mode, ask_runner) =
            self.room_launch_parts(l, &s, &cwd, &origin);
        let model = s.model.clone().or_else(|| self.config.model.clone());
        let mut settings = obj(json!({
            "autoMemoryDirectory": self.accounts.logins.memory_dir(&origin).await,
            "includeCoAuthoredBy": false,
            "attribution": { "commit": "", "pr": "", "sessionUrl": false },
        }));
        if !direct && !l.is_room {
            settings.extend(self.off_settings());
        }
        let env = self
            .accounts
            .logins
            .env_for(&a, self.config.skills_dir.as_deref());
        let mut set_env = env.set;
        set_env.push(("CLAUDE_CODE_ENABLE_TODO_TOOLS".to_owned(), "1".to_owned()));
        // The session's id, which the shared MCP list's session header names: the server
        // knows which session (and so which task) a call is from.
        set_env.push((wire::SESSION_VAR.to_owned(), l.id.clone()));
        if l.is_room
            && let Some(tok) = &l.mcp_token
        {
            set_env.push(("OPENSECOND_MCP_TOKEN".to_owned(), tok.clone()));
        }
        if let Some(dir) = &directive {
            apply_directive_env(&mut set_env, dir);
        }
        let launch = Launch {
            cwd: cwd.clone(),
            set_env,
            remove_env: env.remove,
            model: model.map(|m| a.model_for(&m)),
            effort: s.effort.clone(),
            session: if resumed {
                SessionStart::Resume(claude.clone())
            } else {
                SessionStart::New(claude.clone())
            },
            append_system_prompt,
            settings: Some(Value::Object(settings)),
            mcp_servers,
            add_dirs: if same_dir(&cwd, &origin) {
                Vec::new()
            } else {
                vec![origin]
            },
            // A session the assistant runs puts its questions in its answer, where the server reads them.
            disallowed_tools: if ask_runner {
                Vec::new()
            } else {
                vec!["AskUserQuestion".to_owned()]
            },
            ask_runner,
            permission_mode,
            partial_messages: true,
            strict_mcp: false,
            instance: Some(a.id.clone()),
            program: None,
            program_args: Vec::new(),
            ..Launch::default()
        };
        let (agent, rx) = self.engines.start(&launch).map_err(|e| e.to_string())?;
        if s.claude.is_none() {
            self.change(
                &l.id,
                SessionChange {
                    claude: Some(Some(claude)),
                    ..SessionChange::default()
                },
            )
            .await;
        }
        l.generation = self.generations.fetch_add(1, Ordering::Relaxed);
        l.set_agent(Some(agent));
        if let Some(me) = self.me.upgrade() {
            tokio::spawn(listen(me, l.id.clone(), l.generation, rx, a.id.clone()));
        }
        Ok(resumed)
    }

    /// Opens the session's agent on a non-Claude engine (`acp`, `codex`, or `opencode`).
    #[expect(
        clippy::too_many_lines,
        reason = "resolves non-Claude pool instance, updates session metadata, and spawns launch"
    )]
    async fn open_non_claude(&self, l: &mut Live, s: &session::Model) -> Result<bool, String> {
        let driver = self.session_driver(s);
        let directive = directive_of(s);
        let strict_target = directive.as_ref().filter(|d| d.strict_directive);
        let model = s.model.clone().or_else(|| self.config.model.clone());
        let origin = PathBuf::from(s.origin.clone().unwrap_or_else(|| s.cwd.clone()));
        let cwd = PathBuf::from(&s.cwd);
        let providers = self.accounts.providers().list();
        let current_non_claude = s
            .account
            .as_deref()
            .and_then(|id| providers.iter().find(|r| r.id.as_str() == id))
            .filter(|r| !r.driver.is_account())
            .cloned();
        // If s.account held a Claude account before switching to a non-Claude model, clear it
        // unless pinned by a strict ComputeDirective.
        if strict_target.is_none() && s.account.is_some() && current_non_claude.is_none() {
            self.change(
                &l.id,
                SessionChange {
                    account: Some(None),
                    ..SessionChange::default()
                },
            )
            .await;
        }
        let target_rec = if let Some(dir) = strict_target {
            let target_id = dir.target.instance_id.as_str();
            let found = providers
                .iter()
                .find(|r| r.id.as_str() == target_id)
                .cloned();
            if self.accounts.is_limited(target_id) {
                return Err(format!(
                    "directive target `{target_id}` is currently on cooldown"
                ));
            }
            match dir.target.driver {
                DriverKindDto::Codex | DriverKindDto::OpenCode => {
                    let rec = found.ok_or_else(|| {
                        format!("directive target `{target_id}` was not found on this runner")
                    })?;
                    if !rec.enabled {
                        return Err(format!(
                            "{} is turned off on {}",
                            rec.label, self.config.name
                        ));
                    }
                    Some(rec)
                }
                DriverKindDto::Acp => {
                    if let Some(rec) = &found
                        && !rec.enabled
                    {
                        return Err(format!(
                            "{} is turned off on {}",
                            rec.label, self.config.name
                        ));
                    }
                    if found.is_none() && !self.engines.has_acp() {
                        return Err(format!(
                            "directive ACP target `{target_id}` is unavailable on {}",
                            self.config.name
                        ));
                    }
                    found
                }
                DriverKindDto::Claude | DriverKindDto::Http => found,
            }
        } else if let Some(cur) = current_non_claude {
            let family = continuation_family(&cur);
            let w = self.work(s);
            let req = PoolWork {
                current: Some(cur.id.as_str()),
                exclude: &[],
                project: s.project.as_deref(),
                cwd: w.cwd.as_deref(),
                model: model.as_deref(),
                opt_in: w.opt_in,
                only: w.only.as_deref(),
            };
            if let Some(picked) = self.accounts.pick_in_family(&family, &req) {
                if Some(picked.id.as_str()) != s.account.as_deref() {
                    self.change(
                        &l.id,
                        SessionChange {
                            account: Some(Some(picked.id.as_str().to_owned())),
                            ..SessionChange::default()
                        },
                    )
                    .await;
                }
                Some(picked)
            } else if let Some(free) = self.accounts.next_free_in_family(&family, &req) {
                return Err(format!(
                    "no {} instance is available now (the first is free at {free})",
                    cur.driver.as_str()
                ));
            } else if !cur.enabled {
                return Err(format!(
                    "{} is turned off on {}",
                    cur.label, self.config.name
                ));
            } else {
                return Err(format!(
                    "no {} instance can take this session now",
                    cur.driver.as_str()
                ));
            }
        } else if matches!(driver, DriverKind::Codex | DriverKind::OpenCode) {
            let origin_str = origin.display().to_string();
            let picked = self.accounts.pick_initial_non_claude(
                &driver,
                model.as_deref(),
                s.project.as_deref(),
                Some(&origin_str),
            )?;
            if let Some(rec) = &picked {
                self.change(
                    &l.id,
                    SessionChange {
                        account: Some(Some(rec.id.as_str().to_owned())),
                        ..SessionChange::default()
                    },
                )
                .await;
            }
            picked
        } else {
            self.engines.record_for(None, model.as_deref())
        };

        l.moving = false;
        l.reopen = false;
        l.pending_reconfigure.clear();
        let meta = meta_of(s);
        let meta_key = match driver {
            DriverKind::Codex => CODEX_THREAD,
            DriverKind::OpenCode => OPENCODE_SESSION,
            _ => ACP_SESSION,
        };
        let kept = meta
            .get(meta_key)
            .or_else(|| meta.get(ACP_SESSION))
            .and_then(Value::as_str)
            .filter(|k| !k.is_empty())
            .map(str::to_owned);
        let resumed = kept.is_some();
        let (mcp_servers, append_system_prompt, permission_mode, ask_runner) =
            self.room_launch_parts(l, s, &cwd, &origin);
        let mut set_env = vec![(wire::SESSION_VAR.to_owned(), l.id.clone())];
        if l.is_room
            && let Some(tok) = &l.mcp_token
        {
            set_env.push(("OPENSECOND_MCP_TOKEN".to_owned(), tok.clone()));
        }
        if let Some(dir) = &directive {
            apply_directive_env(&mut set_env, dir);
        }
        let instance_id = target_rec
            .as_ref()
            .filter(|r| !r.driver.is_account())
            .map(|r| r.id.as_str().to_owned());
        let listen_account = instance_id.clone().unwrap_or_default();
        let launch = Launch {
            cwd: cwd.clone(),
            set_env,
            // Not a Claude Code session's child: nothing of the runner's own Claude Code reaches it.
            remove_env: vec![
                "CLAUDECODE".to_owned(),
                "CLAUDE_CODE_ENTRYPOINT".to_owned(),
                "CLAUDE_CONFIG_DIR".to_owned(),
            ],
            model,
            effort: s.effort.clone(),
            session: kept.map_or(SessionStart::Fresh, SessionStart::Resume),
            append_system_prompt,
            settings: None,
            mcp_servers,
            add_dirs: if same_dir(&cwd, &origin) {
                Vec::new()
            } else {
                vec![origin]
            },
            disallowed_tools: Vec::new(),
            ask_runner,
            permission_mode,
            partial_messages: true,
            strict_mcp: false,
            instance: instance_id,
            program: None,
            program_args: Vec::new(),
            ..Launch::default()
        };
        let (agent, rx) = self.engines.start(&launch).map_err(|e| e.to_string())?;
        l.generation = self.generations.fetch_add(1, Ordering::Relaxed);
        l.set_agent(Some(agent));
        if let Some(me) = self.me.upgrade() {
            tokio::spawn(listen(me, l.id.clone(), l.generation, rx, listen_account));
        }
        Ok(resumed)
    }

    /// Closes the session's agent process (on purpose: it is not heard any more).
    async fn close(&self, l: &mut Live, why: &str) {
        l.pending_reconfigure.clear();
        if let Some(agent) = l.take_agent() {
            l.moving = true;
            l.generation = 0;
            agent.close().await;
            tracing::info!(session = %l.id, "closed ({why})");
        }
    }

    async fn reconfigure_live(
        &self,
        l: &mut Live,
        strategy: DriverStrategy,
        change: LiveReconfigure,
        why: &str,
    ) {
        if l.agent.is_none() {
            return;
        }
        let busy = l.turn.is_some() || l.compacting;
        match strategy.reconfigure_strategy(&change) {
            ReconfigureStrategy::Restart => {
                if busy {
                    l.reopen = true;
                } else {
                    self.close(l, why).await;
                }
            }
            ReconfigureStrategy::InPlace => {
                if busy {
                    match change {
                        LiveReconfigure::Model { model, effort } => {
                            l.pending_reconfigure.model = Some((model, effort));
                        }
                        LiveReconfigure::Permission(policy) => {
                            l.pending_reconfigure.permission = Some(policy);
                        }
                    }
                    return;
                }
                self.apply_in_place_or_restart(l, change, why).await;
            }
        }
    }

    async fn apply_in_place_or_restart(&self, l: &mut Live, change: LiveReconfigure, why: &str) {
        let Some(agent) = l.agent.clone() else {
            return;
        };
        match agent.reconfigure(change).await {
            Ok(ReconfigureResult::Applied { model }) => {
                if let Some(m) = model {
                    l.context.note_init(Some(m));
                }
            }
            Ok(ReconfigureResult::RestartRequired) => {
                self.close(l, why).await;
            }
            Err(e) => {
                tracing::warn!(
                    session = %l.id,
                    "in-place reconfigure failed ({why}: {e}); falling back to process restart"
                );
                self.close(l, why).await;
            }
        }
    }

    async fn flush_pending_reconfigure(&self, l: &mut Live) {
        if l.agent.is_none() || l.turn.is_some() || l.compacting {
            return;
        }
        if l.reopen {
            self.close(l, "new settings").await;
            return;
        }
        if let Some((model, effort)) = l.pending_reconfigure.model.take() {
            self.apply_in_place_or_restart(
                l,
                LiveReconfigure::Model { model, effort },
                "new settings",
            )
            .await;
            if l.agent.is_none() {
                return;
            }
        }
        if let Some(policy) = l.pending_reconfigure.permission.take() {
            self.apply_in_place_or_restart(
                l,
                LiveReconfigure::Permission(policy),
                "room permission updated",
            )
            .await;
        }
    }

    /// Says something to the session's agent.
    async fn say(&self, l: &Live, text: &str) -> Result<(), String> {
        let agent = l
            .agent
            .clone()
            .ok_or_else(|| "the agent isn't running".to_owned())?;
        agent.say(text).await.map_err(|e| e.to_string())
    }

    async fn on_exit(&self, generation: u64, l: &mut Live, why: &str) {
        if l.generation != generation {
            return;
        }
        l.set_agent(None);
        if l.compacting {
            l.compacting = false;
            self.pump(l).await;
            return;
        }
        if l.moving || l.turn.is_none() {
            return;
        }
        tracing::warn!(session = %l.id, "ended mid-turn: {why}");
        if !l.interrupting
            && !l.stopping
            && let Some(s) = self.session(&l.id).await
        {
            let driver = self.session_driver(&s);
            if says_out_of_usage_for(&driver, why) || accounts::says_limit(why) {
                let flat: String = why.split_whitespace().collect::<Vec<_>>().join(" ");
                let reason = format!("hit its usage limit ({})", clip(&flat, 120));
                return Box::pin(self.move_account(l, &reason, None)).await;
            }
        }
        l.crashes += 1;
        if l.crashes <= 2 {
            let turn = l.turn.clone();
            self.note(
                l,
                turn.as_deref(),
                "system",
                json!({ "text": format!("The agent stopped ({}); carrying on", clip(why, 160)) }),
            )
            .await;
            return self.restart_turn(l, prompts::RESTARTED).await;
        }
        self.finish_turn(
            l,
            "failed",
            &format!("The agent stopped and didn't come back: {}", clip(why, 300)),
        )
        .await;
    }

    async fn on_message(&self, l: &mut Live, m: &Value, account: &str) {
        l.used_at = Instant::now();
        let kind = m.get("type").and_then(Value::as_str).unwrap_or_default();
        let subtype = m.get("subtype").and_then(Value::as_str).unwrap_or_default();
        let parent = m
            .get("parent_tool_use_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(ctx) = self.track_init_and_usage(l, m, parent.is_none()).await {
            self.send_context(l, &ctx);
        }
        match (kind, subtype) {
            ("system", "init")
                if matches!(
                    m.get("engine").and_then(Value::as_str),
                    Some("acp" | "codex" | "opencode")
                ) =>
            {
                self.acp_started(l, m).await;
            }
            ("system", "init") => {
                let claude = m
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                self.change(
                    &l.id,
                    SessionChange {
                        materialized: Some(1),
                        claude: claude.map(Some),
                        ..SessionChange::default()
                    },
                )
                .await;
                l.crashes = 0;
            }
            ("system", "compact_boundary") => {
                let ctx = l.context.on_compacted(m, &now());
                self.send_context(l, &ctx);
                l.compacted_while_idle = true;
                let turn = l.turn.clone();
                self.note(
                    l,
                    turn.as_deref(),
                    "system",
                    json!({ "text": "Conversation compacted" }),
                )
                .await;
            }
            ("system", "background_tasks_changed") => {
                let n = m.get("tasks").and_then(Value::as_array).map_or(0, |t| {
                    t.iter()
                        .filter(|t| t.get("ambient") != Some(&Value::Bool(true)))
                        .count()
                });
                l.background = i64::try_from(n).unwrap_or(0);
                self.change(
                    &l.id,
                    SessionChange {
                        background: Some(l.background),
                        ..SessionChange::default()
                    },
                )
                .await;
            }
            ("system", "task_started" | "task_progress" | "task_notification" | "task_updated") => {
                return self.agent_seen(l, m).await;
            }
            ("system", "thinking_tokens") => {
                l.tok.think = m
                    .get("estimated_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                self.tokens(l, false);
            }
            ("rate_limit_event", _) => {
                let info = m.get("rate_limit_info").cloned().unwrap_or(Value::Null);
                self.accounts.observe(account, &info).await;
                if accounts::refused(&info) {
                    let kind = info
                        .get("rateLimitType")
                        .and_then(Value::as_str)
                        .unwrap_or("usage");
                    l.limit = Some((accounts::resets_of(&info), format!("hit its {kind} limit")));
                }
            }
            ("stream_event", _) if parent.is_none() => self.streamed(l, m),
            ("assistant", _) => self.assistant(l, m, account).await,
            ("user", _) => self.tool_results(l, m, parent).await,
            ("result", _) => self.end_of_turn(l, m).await,
            _ => {}
        }
    }

    /// A non-Claude engine's session started: its conversation/thread id is kept in meta
    /// (for resume) and any advertised ACP models are noted.
    async fn acp_started(&self, l: &mut Live, m: &Value) {
        let Some(s) = self.session(&l.id).await else {
            return;
        };
        let engine = m.get("engine").and_then(Value::as_str).unwrap_or("acp");
        let meta_key = match engine {
            "codex" => CODEX_THREAD,
            "opencode" => OPENCODE_SESSION,
            _ => ACP_SESSION,
        };
        let id = text(m.get("session_id"));
        let mut meta = meta_of(&s);
        let had_session = meta
            .get(meta_key)
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty());
        if m.get("resumed").and_then(Value::as_bool) == Some(false) && had_session {
            l.context.clear();
        }
        l.context
            .note_init(m.get("model").and_then(Value::as_str).map(str::to_owned));
        if !id.is_empty() && meta.get(meta_key).and_then(Value::as_str) != Some(id.as_str()) {
            meta.insert(meta_key.to_owned(), json!(id));
        }
        self.change(
            &l.id,
            SessionChange {
                materialized: Some(1),
                meta: Some(Some(Value::Object(meta).to_string())),
                ..SessionChange::default()
            },
        )
        .await;
        let models: Vec<String> =
            m.get("models")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                });
        if engine == "acp" {
            self.engines.saw_models(models);
        }
        l.crashes = 0;
    }

    async fn tool_results(&self, l: &mut Live, m: &Value, parent: Option<String>) {
        let Some(content) = m.pointer("/message/content").and_then(Value::as_array) else {
            return;
        };
        for c in content
            .iter()
            .filter(|c| c.get("type").and_then(Value::as_str) == Some("tool_result"))
        {
            let out = match c.get("content") {
                Some(Value::Array(parts)) => parts
                    .iter()
                    .filter(|x| x.get("type").and_then(Value::as_str) == Some("text"))
                    .map(|x| text(x.get("text")))
                    .collect::<Vec<_>>()
                    .join("\n"),
                other => text(other),
            };
            let error = c.get("is_error") == Some(&Value::Bool(true));
            let call = c
                .get("tool_use_id")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let secret = l.is_room
                && call
                    .as_ref()
                    .is_some_and(|cid| l.secret_calls.contains(cid));
            let (shown, lines) = if secret {
                (String::new(), 0)
            } else {
                // Long output keeps its start and its end (a command's last lines say how it went),
                // with its real line count.
                let chars: Vec<char> = out.chars().collect();
                let shown = if chars.len() > 4000 {
                    format!(
                        "{}\n…\n{}",
                        chars[..2800].iter().collect::<String>(),
                        chars[chars.len() - 1200..].iter().collect::<String>()
                    )
                } else {
                    out.clone()
                };
                let lines = if out.is_empty() {
                    0
                } else {
                    out.split('\n').count()
                };
                (shown, lines)
            };
            let turn = l.turn.clone();
            self.note(l, turn.as_deref(), "result", json!({ "id": call, "error": error, "text": shown, "lines": lines, "parent": parent })).await;
            if parent.is_none()
                && !error
                && let Some(call) = call
            {
                self.todos_seen(l, "result", &call, None, Some(&out)).await;
            }
        }
    }

    /// Words and thinking as they are typed: to live watchers only, never stored.
    #[expect(
        clippy::many_single_char_names,
        reason = "the live state, the message and its parts, read side by side"
    )]
    fn streamed(&self, l: &mut Live, m: &Value) {
        if l.compacting {
            return;
        }
        let e = m.get("event").cloned().unwrap_or(Value::Null);
        let et = e.get("type").and_then(Value::as_str).unwrap_or_default();
        let block = e.pointer("/content_block/type").and_then(Value::as_str);
        let d = e.get("delta");
        let dt = d.and_then(|d| d.get("type")).and_then(Value::as_str);
        let send = |p: Value| self.watchers.send(&l.id, &p);
        match (et, block, dt) {
            ("content_block_start", Some("text"), _) => {
                l.partial.clear();
                send(json!({ "type": live::DELTA, "turn": l.turn, "start": true, "text": "" }));
            }
            ("content_block_start", Some("thinking"), _) => {
                l.tok.thought += l.tok.think;
                l.tok.think = 0;
                l.thinking.clear();
                let since = now();
                l.think_at = Some((Instant::now(), since.clone()));
                send(
                    json!({ "type": live::THINK, "turn": l.turn, "start": true, "text": "", "since": since }),
                );
            }
            ("content_block_delta", _, Some("text_delta")) => {
                let t = text(d.and_then(|d| d.get("text")));
                if !t.is_empty() {
                    l.partial.push_str(&t);
                    l.tok.chars += t.chars().count() as u64;
                    send(json!({ "type": live::DELTA, "turn": l.turn, "text": t }));
                }
            }
            ("content_block_delta", _, Some("thinking_delta")) => {
                let t = text(d.and_then(|d| d.get("thinking")));
                if !t.is_empty() {
                    l.thinking.push_str(&t);
                    send(json!({ "type": live::THINK, "turn": l.turn, "text": t }));
                }
            }
            ("content_block_delta", _, Some("input_json_delta")) => {
                l.tok.chars += text(d.and_then(|d| d.get("partial_json"))).chars().count() as u64;
            }
            ("message_delta", _, _) if e.pointer("/usage/output_tokens").is_some() => {
                // The call's real count replaces the estimate.
                let out = e
                    .pointer("/usage/output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                l.tok = Tok {
                    out: l.tok.out + out,
                    at: l.tok.at,
                    ..Tok::default()
                };
                return self.tokens(l, true);
            }
            _ => {}
        }
        self.tokens(l, false);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one message, every kind of block it can hold"
    )]
    async fn assistant(&self, l: &mut Live, m: &Value, account: &str) {
        if l.compacting {
            return;
        }
        if l.turn.is_none() {
            // The agent took a turn on its own (a background job it waited on ended).
            self.self_turn(l).await;
        }
        let per_token = self
            .accounts
            .get(Some(account))
            .is_some_and(|a| a.provider() != Provider::Claude);
        let later = |mins: u64| accounts::from_now(Duration::from_mins(mins));
        if l.limit.is_none() {
            l.limit = match m.get("error").and_then(Value::as_str) {
                Some("rate_limit") if per_token => {
                    Some((Some(later(15)), "was throttled by its provider".to_owned()))
                }
                Some("rate_limit") => Some((None, "hit its usage limit".to_owned())),
                Some(e @ ("billing_error" | "server_error")) if per_token => {
                    Some((Some(later(15)), format!("got {e} from its provider")))
                }
                Some(
                    e @ ("authentication_failed" | "oauth_org_not_allowed" | "account_on_hold"),
                ) => Some((Some(later(360)), format!("login problem ({e})"))),
                _ => None,
            };
        }
        let parent = m
            .get("parent_tool_use_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if parent.is_none()
            && let Some(ctx) = l.context.on_assistant(m, &now())
        {
            self.send_context(l, &ctx);
        }
        let content = m
            .pointer("/message/content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for c in content {
            let turn = l.turn.clone();
            match c.get("type").and_then(Value::as_str) {
                Some("thinking") => {
                    let t = text(c.get("thinking"));
                    if parent.is_none() || !t.trim().is_empty() {
                        let ms = if parent.is_none() {
                            l.think_at.as_ref().map(|(at, _)| at.elapsed().as_millis())
                        } else {
                            None
                        };
                        self.note(
                            l,
                            turn.as_deref(),
                            "thinking",
                            json!({ "text": clip(&t, 8000), "ms": ms, "parent": parent }),
                        )
                        .await;
                        if parent.is_none() {
                            l.thinking.clear();
                            l.think_at = None;
                        }
                    }
                }
                Some("text") => {
                    let t = text(c.get("text"));
                    if !t.trim().is_empty() {
                        if parent.is_none() {
                            l.last_text.clone_from(&t);
                        }
                        self.note(
                            l,
                            turn.as_deref(),
                            "text",
                            json!({ "text": clip(&t, 12_000), "parent": parent }),
                        )
                        .await;
                    }
                }
                Some("tool_use") => {
                    let name = text(c.get("name"));
                    if name.is_empty() {
                        continue;
                    }
                    let input = c.get("input").cloned().unwrap_or_else(|| json!({}));
                    let call = c.get("id").and_then(Value::as_str).map(str::to_owned);
                    let secret = l.is_room && secret_in_input(&name, &input);
                    if secret && let Some(cid) = &call {
                        l.secret_calls.insert(cid.clone());
                    }
                    let now_ = if secret {
                        format!("Using {name} (private path)")
                    } else {
                        doing(&name, &input)
                    };
                    let (summary, shown, diff) = if secret {
                        (String::new(), Value::Null, None)
                    } else {
                        let shown = serde_json::to_string_pretty(&input).unwrap_or_default();
                        let diff_limit = if l.is_room { 16 * 1024 } else { 4000 };
                        (
                            tool_summary(&name, &input),
                            Value::String(clip(&shown, 4000)),
                            diff_of_limit(&name, &input, diff_limit),
                        )
                    };
                    self.note(
                        l,
                        turn.as_deref(),
                        "tool",
                        json!({ "id": call, "name": name, "summary": summary, "doing": now_, "parent": parent,
                                "input": shown, "diff": diff }),
                    )
                    .await;
                    if parent.is_none()
                        && let Some(call) = &call
                    {
                        self.todos_seen(l, &name, call, Some(&input), None).await;
                    }
                    l.doing = if parent.is_some() {
                        format!("Helper agent · {now_}")
                    } else {
                        now_.clone()
                    };
                    self.push_head(l).await;
                    if parent.is_none()
                        && l.told_at
                            .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
                    {
                        l.told_at = Some(Instant::now());
                        let t = self.turn_row(l.turn.as_deref()).await;
                        self.tell(
                            l,
                            ev::ACTIVITY,
                            json!({ "turn": Self::turn_shape(t.as_ref()), "doing": now_ }),
                        )
                        .await;
                    }
                }
                _ => {}
            }
        }
    }

    /// The agent started a turn by itself: it becomes a turn here too, so the server sees the
    /// session working.
    async fn self_turn(&self, l: &mut Live) {
        let Some(s) = self.session(&l.id).await else {
            return;
        };
        let n = s.seq + 1;
        let id = format!("{}:{n}", l.id);
        let t = turn::Model {
            id: id.clone(),
            session: l.id.clone(),
            n,
            prompt: Some(String::new()),
            by: Some("self".to_owned()),
            requested: Some(now()),
            started: Some(now()),
            ended: None,
            outcome: None,
            last: None,
            accounts: Some(json!([s.account]).to_string()),
        };
        if self.store.add_turn(t.clone()).await.is_err() {
            return;
        }
        self.change(
            &l.id,
            SessionChange {
                seq: Some(n),
                status: Some("running".to_owned()),
                ..SessionChange::default()
            },
        )
        .await;
        l.set_turn(Some(id));
        l.context.begin_turn();
        self.tell(
            l,
            ev::TURN_STARTED,
            json!({ "turn": Self::turn_shape(Some(&t)) }),
        )
        .await;
    }

    async fn finish_compacting(&self, l: &mut Live) {
        l.compacting = false;
        l.last_turn_ended_at = Some(Instant::now());
        self.flush_pending_reconfigure(l).await;
        self.pump(l).await;
    }

    async fn end_of_turn(&self, l: &mut Live, m: &Value) {
        if l.turn.is_none() {
            if l.compacting {
                self.finish_compacting(l).await;
            }
            return;
        }
        // A result while this turn's message still waits in the agent's queue isn't this turn's
        // (a resumed session first wraps up a background job a restart cut off).
        if m.get("queued_turn_count")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0
        {
            return;
        }
        let answer = Some(text(m.get("result")))
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| l.last_text.clone());
        let u = m.get("usage").cloned().unwrap_or(Value::Null);
        let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
        l.usage = Some((
            n("input_tokens")
                + n("cache_creation_input_tokens")
                + n("cache_read_input_tokens")
                + n("output_tokens"),
            m.get("total_cost_usd").and_then(Value::as_f64),
        ));
        if let Some(ctx) = l.context.on_result(m, &now()) {
            self.send_context(l, &ctx);
        }
        let is_error = m.get("is_error") == Some(&Value::Bool(true));
        let joined_errors = Self::join_result_errors(m);
        let err_probe = if answer.is_empty() {
            &joined_errors
        } else {
            &answer
        };
        if self
            .try_failover_on_turn_limit(l, is_error, err_probe)
            .await
        {
            return;
        }
        if m.get("acp_model_error").is_some() {
            l.reopen = true;
        }
        if self
            .try_recover_acp_error(l, m, &answer, is_error, err_probe)
            .await
        {
            return;
        }
        let outcome = if l.interrupting || l.stopping {
            "interrupted"
        } else if m.get("subtype").and_then(Value::as_str) == Some("success") && !is_error {
            l.acp_invalid_argument_session = None;
            "completed"
        } else {
            "failed"
        };
        let last = if !answer.is_empty() || outcome != "failed" {
            answer
        } else {
            let errors: Vec<String> = m
                .get("errors")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |e| e.iter().map(|x| text(Some(x))).collect());
            if errors.is_empty() {
                format!(
                    "Turn ended: {}",
                    m.get("subtype").and_then(Value::as_str).unwrap_or("error")
                )
            } else {
                errors.join("; ")
            }
        };
        self.finish_turn(l, outcome, &last).await;
    }

    async fn try_recover_acp_error(
        &self,
        l: &mut Live,
        m: &Value,
        answer: &str,
        is_error: bool,
        err_probe: &str,
    ) -> bool {
        let has_structured_not_found = m
            .pointer("/acp_model_error/not_found")
            .and_then(Value::as_bool)
            == Some(true);
        let has_inline_not_found =
            AcpModelError::split_from_text(answer).is_some_and(|(err, _)| err.is_not_found());
        let is_acp_not_found = has_structured_not_found
            || has_inline_not_found
            || (is_error && is_not_found_error(err_probe));
        if is_acp_not_found
            && !l.interrupting
            && !l.stopping
            && let Some(session_row) = self.session(&l.id).await
            && self.session_driver(&session_row) == DriverKind::Acp
        {
            if l.acp_not_found_retries == 0 {
                Box::pin(self.recover_acp_session(
                    l,
                    &session_row,
                    AcpRecoveryKind::NotFound,
                    err_probe,
                ))
                .await;
                return true;
            }
            self.close(l, "acp not found (404)").await;
            self.clear_acp_session_meta(&session_row).await;
            l.acp_invalid_argument_session = None;
            self.finish_turn(
                l,
                "failed",
                "Gemini lost its session entity (NOT_FOUND, HTTP 404) even after retrying in a fresh session.",
            )
            .await;
            return true;
        }
        let has_structured_invalid_arg = m
            .pointer("/acp_model_error/invalid_argument")
            .and_then(Value::as_bool)
            == Some(true);
        let has_inline_invalid_arg = AcpModelError::split_from_text(answer)
            .is_some_and(|(err, _)| err.is_invalid_argument());
        let is_acp_invalid_argument = has_structured_invalid_arg
            || has_inline_invalid_arg
            || (is_error && is_invalid_argument_error(err_probe));
        if is_acp_invalid_argument
            && !l.interrupting
            && !l.stopping
            && let Some(session_row) = self.session(&l.id).await
            && self.session_driver(&session_row) == DriverKind::Acp
        {
            if l.acp_invalid_argument_retries > 0 {
                self.close(l, "acp invalid argument (400)").await;
                self.clear_acp_session_meta(&session_row).await;
                l.acp_invalid_argument_session = None;
                self.finish_turn(
                    l,
                    "failed",
                    "Gemini refused this request (INVALID_ARGUMENT, HTTP 400) even after retrying in a fresh session.",
                )
                .await;
                return true;
            }
            let current_acp_sid = meta_of(&session_row)
                .get(ACP_SESSION)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let repeated = current_acp_sid.is_some()
                && (l.acp_invalid_argument_session == current_acp_sid
                    || self
                        .previous_turn_hit_invalid_argument(&l.id, l.turn.as_deref())
                        .await);
            if repeated {
                l.acp_invalid_argument_retries = l.acp_invalid_argument_retries.saturating_add(1);
                l.acp_invalid_argument_session = None;
                Box::pin(self.recover_acp_session(
                    l,
                    &session_row,
                    AcpRecoveryKind::InvalidArgument,
                    err_probe,
                ))
                .await;
                return true;
            }
            l.acp_invalid_argument_session = current_acp_sid;
            l.reopen = true;
        }
        false
    }

    fn join_result_errors(m: &Value) -> String {
        m.get("errors")
            .and_then(Value::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .map(|x| text(Some(x)))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("; ")
            })
    }

    async fn clear_acp_session_meta(&self, session_row: &session::Model) {
        let mut meta = meta_of(session_row);
        if meta.remove(ACP_SESSION).is_some() {
            self.change(
                &session_row.id,
                SessionChange {
                    meta: Some(Some(Value::Object(meta).to_string())),
                    ..SessionChange::default()
                },
            )
            .await;
        }
    }

    async fn previous_turn_hit_invalid_argument(
        &self,
        session_id: &str,
        current_turn: Option<&str>,
    ) -> bool {
        let Ok(rows) = self.store.turns(session_id, 4).await else {
            return false;
        };
        rows.into_iter()
            .find(|row| Some(row.id.as_str()) != current_turn && row.ended.is_some())
            .is_some_and(|row| {
                row.outcome.as_deref() == Some("failed")
                    && row.last.as_deref().is_some_and(is_invalid_argument_error)
            })
    }

    async fn acp_recovery_handoff(
        &self,
        l: &Live,
        session_row: &session::Model,
        kind: AcpRecoveryKind,
        current_prompt: &str,
    ) -> String {
        let mut prior_turns = Vec::new();
        if let Ok(rows) = self.store.turns(&l.id, 8).await {
            for row in rows {
                if Some(row.id.as_str()) == l.turn.as_deref() || row.ended.is_none() {
                    continue;
                }
                let ask = row.prompt.as_deref().map_or_default(str::trim);
                let ans = row.last.as_deref().map_or_default(str::trim);
                if ask.is_empty() && ans.is_empty() {
                    continue;
                }
                let pure_refusal = AcpModelError::split_from_text(ans).is_some_and(|(e, b)| {
                    (e.is_not_found() || e.is_invalid_argument()) && b.is_empty()
                }) || (is_invalid_argument_error(ans)
                    && ans.starts_with("Gemini refused this request:"));
                let ans = if pure_refusal {
                    String::new()
                } else {
                    clip(ans, 700)
                };
                prior_turns.push((row.n, clip(ask, 500), ans));
                if prior_turns.len() >= 4 {
                    break;
                }
            }
            prior_turns.reverse();
        }
        let mut current_turn_tools = Vec::new();
        if let Ok(steps) = self.store.events_newest(&l.id, 80).await {
            for step in steps {
                if step.turn.as_deref() != l.turn.as_deref() || step.kind.as_deref() != Some("tool")
                {
                    continue;
                }
                let data: Value = step
                    .data
                    .as_deref()
                    .and_then(|raw| serde_json::from_str(raw).ok())
                    .unwrap_or(Value::Null);
                let doing_str = data
                    .get("doing")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let summary_str = data
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let name_str = data
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let entry = match (doing_str, summary_str, name_str) {
                    (Some(d), Some(s), _) if !d.contains(s) => format!("{d} ({s})"),
                    (Some(d), _, _) => d.to_owned(),
                    (_, Some(s), Some(n)) => format!("{n}: {s}"),
                    (_, _, Some(n)) => n.to_owned(),
                    _ => continue,
                };
                current_turn_tools.push(entry);
            }
            if current_turn_tools.len() > 12 {
                let keep_from = current_turn_tools.len() - 12;
                current_turn_tools.drain(..keep_from);
            }
        }
        match kind {
            AcpRecoveryKind::NotFound => prompts::acp_not_found_handoff(
                session_row.title.as_deref(),
                &prior_turns,
                &current_turn_tools,
                current_prompt,
            ),
            AcpRecoveryKind::InvalidArgument => prompts::acp_invalid_argument_handoff(
                session_row.title.as_deref(),
                &prior_turns,
                &current_turn_tools,
                current_prompt,
            ),
        }
    }

    async fn recover_acp_session(
        &self,
        l: &mut Live,
        session_row: &session::Model,
        kind: AcpRecoveryKind,
        why: &str,
    ) {
        let (log_msg, note_msg, close_reason) = match kind {
            AcpRecoveryKind::NotFound => {
                l.acp_not_found_retries = l.acp_not_found_retries.saturating_add(1);
                (
                    "ACP turn hit NOT_FOUND (404); retrying in a fresh ACP session with context handoff",
                    "ACP session hit NOT_FOUND (404); starting a fresh ACP session with recent context and retrying this turn",
                    "acp not found (404)",
                )
            }
            AcpRecoveryKind::InvalidArgument => (
                "ACP turn repeatedly hit INVALID_ARGUMENT (400); retrying in a fresh ACP session with context handoff",
                "ACP session repeatedly hit INVALID_ARGUMENT (400); starting a fresh ACP session with recent context and retrying this turn",
                "acp invalid argument (400)",
            ),
        };
        tracing::warn!(
            session = %l.id,
            turn = ?l.turn,
            why = %clip(why, 160),
            "{log_msg}"
        );
        let turn_id = l.turn.clone();
        self.note(l, turn_id.as_deref(), "system", json!({ "text": note_msg }))
            .await;
        self.close(l, close_reason).await;
        self.clear_acp_session_meta(session_row).await;
        l.acp_invalid_argument_session = None;
        l.context.clear();
        l.last_text.clear();
        l.partial.clear();
        l.thinking.clear();
        l.think_at = None;
        "Starting a fresh ACP session".clone_into(&mut l.doing);
        self.push_head(l).await;
        self.watchers.send(
            &l.id,
            &json!({ "type": live::DELTA, "turn": l.turn, "start": true, "text": "" }),
        );
        let current_prompt = self
            .turn_row(l.turn.as_deref())
            .await
            .and_then(|t| t.prompt)
            .unwrap_or_default();
        let handoff = self
            .acp_recovery_handoff(l, session_row, kind, &current_prompt)
            .await;
        match self.open_agent(l).await {
            Ok(_) => {
                if let Err(e) = self.say(l, &handoff).await {
                    self.finish_turn(l, "failed", &e).await;
                }
            }
            Err(e) => self.finish_turn(l, "failed", &e).await,
        }
    }

    async fn try_failover_on_turn_limit(
        &self,
        live: &mut Live,
        is_error: bool,
        err_probe: &str,
    ) -> bool {
        let session = self.session(&live.id).await;
        let driver = session
            .as_ref()
            .map_or(DriverKind::Claude, |row| self.session_driver(row));
        // An error result saying so, never an answer that talks about limits.
        let limit_text = is_error
            && (says_out_of_usage_for(&driver, err_probe) || accounts::says_limit(err_probe));
        let on = session
            .as_ref()
            .and_then(|row| self.accounts.get(row.account.as_deref()));
        if live.limit.is_none()
            && is_error
            && on.is_some_and(|acc| acc.provider() != Provider::Claude)
            && accounts::says_provider_down(err_probe)
        {
            let flat: String = err_probe.split_whitespace().collect::<Vec<_>>().join(" ");
            live.limit = Some((
                Some(accounts::from_now(Duration::from_mins(15))),
                format!("was refused by its provider ({})", clip(&flat, 120)),
            ));
        }
        if live.interrupting || live.stopping || (live.limit.is_none() && !limit_text) {
            return false;
        }
        let has_pool_target = session
            .as_ref()
            .is_some_and(|row| row.account.is_some() || self.session_record(row).is_some());
        if !has_pool_target {
            return false;
        }
        let (until, why) = live.limit.clone().unwrap_or_else(|| {
            let flat: String = err_probe.split_whitespace().collect::<Vec<_>>().join(" ");
            let reason = if flat.is_empty() {
                "hit its usage limit".to_owned()
            } else {
                format!("hit its usage limit ({})", clip(&flat, 120))
            };
            (None, reason)
        });
        Box::pin(self.move_account(live, &why, until)).await;
        true
    }

    fn finish_turn<'a>(&'a self, l: &'a mut Live, outcome: &'a str, last: &'a str) -> Boxed<'a> {
        Box::pin(async move {
            let Some(id) = l.turn.clone() else { return };
            let Some(mut t) = self.turn_row(Some(&id)).await else {
                return;
            };
            t.ended = Some(now());
            t.outcome = Some(outcome.to_owned());
            t.last = Some(last.to_owned());
            self.save_turn(t.clone()).await;
            // The owner's session that asked a question waits for the answer.
            let status = match outcome {
                "completed" if l.asked => "waiting",
                "cancelled" => "interrupted",
                o => o,
            };
            self.change(
                &l.id,
                SessionChange {
                    status: Some(status.to_owned()),
                    ..SessionChange::default()
                },
            )
            .await;
            let context_snap = l.context.snapshot();
            let mut end_payload = json!({ "outcome": outcome, "n": t.n });
            if let Some(map) = end_payload.as_object_mut() {
                if !last.is_empty() {
                    map.insert("last".to_owned(), json!(last));
                }
                if let Some(ctx) = &context_snap {
                    map.insert("context".to_owned(), ctx.clone());
                }
            }
            self.note(l, Some(&id), "end", end_payload).await;
            l.last_turn_ended_at = Some(Instant::now());
            l.turn_ended();
            l.compacted_while_idle = false;
            let mut extra = obj(json!({ "turn": Self::turn_shape(Some(&t)) }));
            if let Some(ctx) = context_snap {
                extra.insert("context".to_owned(), ctx);
            }
            if let Some((tokens, cost)) = l.usage.take() {
                extra.insert(
                    "usage".to_owned(),
                    json!({ "tokens": tokens, "cost": cost }),
                );
            }
            self.tell(l, ev::TURN_FINISHED, Value::Object(extra)).await;
            if l.stopping {
                l.stopping = false;
                self.close(l, "stopped").await;
                return;
            }
            self.flush_pending_reconfigure(l).await;
            self.pump(l).await;
        })
    }

    /// An owner's session asks a question: it goes to the app as a card, the agent is told to
    /// end its turn, and the session waits.
    async fn ask_owner(&self, l: &mut Live, request_id: &str, input: &Value, call: Option<String>) {
        let qs = input
            .get("questions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let questions: Vec<Value> = qs
            .iter()
            .map(|q| {
                let options: Vec<Value> = q
                    .get("options")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |os| {
                        os.iter()
                            .map(|o| {
                                let d = text(o.get("description"));
                                json!({ "label": clip(&text(o.get("label")), 80), "description": (!d.is_empty()).then(|| clip(&d, 300)) })
                            })
                            .collect()
                    })
                    ;
                json!({ "question": clip(&text(q.get("question")), 600), "header": q.get("header"),
                        "multiSelect": q.get("multiSelect") == Some(&Value::Bool(true)), "options": options })
            })
            .collect();
        let turn = l.turn.clone();
        self.note(
            l,
            turn.as_deref(),
            "question",
            json!({ "id": call, "questions": questions }),
        )
        .await;
        l.asked = true;
        let t = self.turn_row(l.turn.as_deref()).await;
        let words: Vec<String> = qs.iter().map(|q| text(q.get("question"))).collect();
        self.tell(
            l,
            ev::QUESTION,
            json!({ "turn": Self::turn_shape(t.as_ref()), "text": words.join(" / ") }),
        )
        .await;
        if let Some(agent) = &l.agent
            && let Err(e) = agent
                .answer(request_id, Err(prompts::ASKED.to_owned()))
                .await
        {
            tracing::warn!(session = %l.id, "cannot answer the question's permission: {e}");
        }
    }

    /// The instance ran out mid-turn: it's marked out, and the session moves to the next eligible
    /// member in the same continuation family and carries on with the same turn. None left: the
    /// turn fails, and the session carries on when the first member is free again.
    #[expect(
        clippy::too_many_lines,
        reason = "handles limit recording, pool failover/exhaustion, continuation strategy, and ev::ACCOUNT"
    )]
    async fn move_account(&self, live: &mut Live, why: &str, until: Option<String>) {
        let Some(session) = self.session(&live.id).await else {
            return;
        };
        let meta = meta_of(&session);
        let pool_id = Self::pool_id_of(&meta);
        let from = session.account.clone();
        let from_rec = self.session_record(&session);
        let family = self.family_of(&session, from_rec.as_ref());
        let driver = from_rec
            .as_ref()
            .map_or_else(|| self.session_driver(&session), |rec| rec.driver.clone());
        let mark_id = from
            .as_deref()
            .or_else(|| from_rec.as_ref().map(|rec| rec.id.as_str()));
        if let Some(mark) = mark_id {
            self.accounts.mark_limited(mark, until, why).await;
        }
        let from_name = self.name_of(from.as_deref());
        let turn_row = self.turn_row(live.turn.as_deref()).await;
        if let Some(dir) = directive_of(&session).filter(|d| d.strict_directive) {
            let worktree = folders::capture_worktree_snapshot(
                Path::new(&session.cwd),
                session.branch.as_deref(),
            )
            .await;
            let turn_id = live.turn.clone();
            self.note(
                live,
                turn_id.as_deref(),
                "system",
                json!({
                    "text": format!(
                        "{from_name} {why}; reported quota hit under strict directive `{}`",
                        dir.directive_id
                    )
                }),
            )
            .await;
            self.tell(
                live,
                ev::QUOTA_HIT,
                json!({
                    "directiveId": dir.directive_id,
                    "turn": Self::turn_shape(turn_row.as_ref()),
                    "target": dir.target,
                    "from": from,
                    "why": why,
                    "quotaHit": QuotaHitDto {
                        kind: "rate_limit".to_owned(),
                        retry_after_ms: None,
                        reset_at_ms: None,
                        message: why.to_owned(),
                    },
                    "worktree": snapshot_to_dto(worktree),
                }),
            )
            .await;
            let last = format!(
                "Stopped: {from_name} {why}. Coordinator handoff required (strict directive)."
            );
            return self.finish_turn(live, "failed", &last).await;
        }
        let exclude: Vec<&str> = mark_id.into_iter().collect();
        let next = self.pool_pick_for(&session, &exclude);
        let Some(next_rec) = next else {
            let work = self.work(&session);
            let free = self.accounts.next_free_in_family(
                &family,
                &PoolWork {
                    current: None,
                    exclude: &[],
                    project: session.project.as_deref(),
                    cwd: work.cwd.as_deref(),
                    model: work.model.as_deref(),
                    opt_in: work.opt_in,
                    only: work.only.as_deref(),
                },
            );
            let at = free
                .clone()
                .unwrap_or_else(|| accounts::from_now(Duration::from_hours(1)));
            self.change(
                &live.id,
                SessionChange {
                    resume_at: Some(Some(at)),
                    ..SessionChange::default()
                },
            )
            .await;
            let when = free.as_ref().map_or_else(
                || "in an hour".to_owned(),
                |free_at| format!("at {free_at}"),
            );
            let turn = live.turn.clone();
            self.note(live, turn.as_deref(), "system", json!({ "text": format!("{from_name} {why}; every other account is out too. Carrying on {when}.") })).await;
            let detail = format!("all members in {family} exhausted; retrying {when}");
            let payload = Self::account_event_payload(
                turn_row.as_ref(),
                from.as_deref(),
                None,
                why,
                &from_name,
                None,
                ResumeAtField::Emit(free.as_deref()),
                &pool_id,
                &family,
                &driver,
                ContinuationOutcome::Exhausted,
                Some(&detail),
            );
            self.tell(live, ev::ACCOUNT, payload).await;
            let last = format!(
                "Stopped: {from_name} {why} and every other account is out too. It carries on by itself {when}."
            );
            return self.finish_turn(live, "failed", &last).await;
        };
        let next_id = next_rec.id.as_str().to_owned();
        let next_name = next_rec.label.clone();
        self.close(live, &format!("moving to {next_id}")).await;
        self.change(
            &live.id,
            SessionChange {
                account: Some(Some(next_id.clone())),
                ..SessionChange::default()
            },
        )
        .await;
        if let Some(mut turn_mut) = turn_row.clone() {
            let mut list: Vec<Value> = turn_mut
                .accounts
                .as_deref()
                .and_then(|raw| serde_json::from_str(raw).ok())
                .unwrap_or_default();
            list.push(json!(next_id));
            turn_mut.accounts = Some(Value::Array(list).to_string());
            self.save_turn(turn_mut).await;
        }
        let turn = live.turn.clone();
        self.note(
            live,
            turn.as_deref(),
            "system",
            json!({ "text": format!("Moved from {from_name} to {next_name}: {from_name} {why}") }),
        )
        .await;
        let turn_after = self.turn_row(live.turn.as_deref()).await;
        live.limit = None;
        match self.open_agent(live).await {
            Ok(resumed) => {
                let (outcome, detail) =
                    Self::continuation_outcome_for(from_rec.as_ref(), &next_rec, resumed, false);
                let payload = Self::account_event_payload(
                    turn_after.as_ref(),
                    from.as_deref(),
                    Some(&next_id),
                    why,
                    &from_name,
                    Some(&next_name),
                    ResumeAtField::Omit,
                    &pool_id,
                    &family,
                    &next_rec.driver,
                    outcome,
                    Some(&detail),
                );
                self.tell(live, ev::ACCOUNT, payload).await;
                tracing::info!(
                    session = %live.id,
                    "{} {why}; moved to {next_id} ({})",
                    from.as_deref().unwrap_or("?"),
                    outcome.as_str()
                );
                self.prompt_after_open(live, resumed, prompts::MOVED).await;
            }
            Err(err) => {
                let payload = Self::account_event_payload(
                    turn_after.as_ref(),
                    from.as_deref(),
                    Some(&next_id),
                    why,
                    &from_name,
                    Some(&next_name),
                    ResumeAtField::Omit,
                    &pool_id,
                    &family,
                    &next_rec.driver,
                    ContinuationOutcome::StartedAfresh,
                    Some(&err),
                );
                self.tell(live, ev::ACCOUNT, payload).await;
                self.finish_turn(live, "failed", &err).await;
            }
        }
    }

    async fn prompt_after_open(&self, l: &mut Live, resumed: bool, why: &str) {
        // No transcript yet (it stopped before its first message was written): the
        // turn's own message again.
        let words = if resumed {
            why.to_owned()
        } else {
            self.turn_row(l.turn.as_deref())
                .await
                .and_then(|t| t.prompt)
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| why.to_owned())
        };
        if let Err(e) = self.say(l, &words).await {
            self.finish_turn(l, "failed", &e).await;
        }
    }

    /// The same turn, carried on in a new agent process (after a restart or a crash).
    async fn restart_turn(&self, l: &mut Live, why: &str) {
        match self.open_agent(l).await {
            Ok(resumed) => self.prompt_after_open(l, resumed, why).await,
            Err(e) => self.finish_turn(l, "failed", &e).await,
        }
    }

    fn rehome_details(
        &self,
        s: &session::Model,
        meta: &Map<String, Value>,
        from_rec: Option<&ProviderRecord>,
        to: &ProviderRecord,
    ) -> (String, bool) {
        let to_id = to.id.as_str();
        let why = if to.driver.is_account() {
            if Some(to_id) == self.accounts.default_account().as_deref() {
                format!("{} is the default account", to.label)
            } else {
                s.account
                    .as_deref()
                    .map_or_else(|| "no account".to_owned(), |a| self.accounts.low_why(a))
            }
        } else if let Some(old_id) = s.account.as_deref() {
            let old_name = self.name_of(Some(old_id));
            if self.accounts.is_limited(old_id) {
                format!("{old_name} is on cooldown")
            } else if from_rec.is_some_and(|r| !r.enabled) {
                format!("{old_name} is turned off")
            } else {
                format!("{} took priority", to.label)
            }
        } else {
            format!("moving to {}", to.label)
        };
        let resumed = match to.driver {
            DriverKind::Claude | DriverKind::Http => s.claude.as_deref().is_some_and(|c| {
                self.accounts
                    .logins
                    .link_session(c, &Account::from(to), &self.accounts.list())
            }),
            DriverKind::Codex => meta
                .get(CODEX_THREAD)
                .and_then(Value::as_str)
                .is_some_and(|k| !k.is_empty()),
            DriverKind::OpenCode => meta
                .get(OPENCODE_SESSION)
                .and_then(Value::as_str)
                .is_some_and(|k| !k.is_empty()),
            _ => false,
        };
        (why, resumed)
    }

    /// Between turns an open session goes where it should be now: onto the default account when
    /// one is set, off one nearly full, or off an instance that became disabled/limited/ineligible.
    /// Not while its background jobs or sub-agents run (they live in that process).
    async fn rehome(&self, l: &mut Live) {
        if l.agent.is_none() || l.background > 0 || l.agents.values().any(|a| a.running) {
            return;
        }
        let Some(s) = self.session(&l.id).await else {
            return;
        };
        if directive_of(&s).is_some_and(|d| d.strict_directive) {
            return;
        }
        let Some(to) = self.pool_pick_for(&s, &[]) else {
            return;
        };
        let to_id = to.id.as_str().to_owned();
        if Some(&to_id) == s.account.as_ref()
            || (s.account.is_none() && to.driver == DriverKind::Acp)
        {
            return;
        }
        let from_rec = self.session_record(&s);
        let family = self.family_of(&s, Some(&to));
        let meta = meta_of(&s);
        let pool_id = Self::pool_id_of(&meta);
        let (why, resumed) = self.rehome_details(&s, &meta, from_rec.as_ref(), &to);
        let (outcome, detail) =
            Self::continuation_outcome_for(from_rec.as_ref(), &to, resumed, false);
        self.close(l, &format!("moving to {to_id}")).await;
        self.change(
            &l.id,
            SessionChange {
                account: Some(Some(to_id.clone())),
                ..SessionChange::default()
            },
        )
        .await;
        let from_name = self.name_of(s.account.as_deref());
        self.note(
            l,
            None,
            "system",
            json!({ "text": format!("Moved from {from_name} to {}: {why}", to.label) }),
        )
        .await;
        let payload = Self::account_event_payload(
            None,
            s.account.as_deref(),
            Some(&to_id),
            &why,
            &from_name,
            Some(&to.label),
            ResumeAtField::Omit,
            &pool_id,
            &family,
            &to.driver,
            outcome,
            Some(&detail),
        );
        self.tell(l, ev::ACCOUNT, payload).await;
    }

    fn schedule_idle_tasks(&self, s: Option<&session::Model>, l: &Live) {
        if l.agent.is_none() {
            return;
        }
        let Some(me) = self.me.upgrade() else {
            return;
        };
        let timeout = self.idle_timeout(s);
        let policy = s.and_then(|s| self.compaction_policy(s));
        let id = l.id.clone();
        tokio::spawn(async move {
            tokio::time::sleep(timeout + Duration::from_secs(1)).await;
            me.idle_close(&id).await;
        });
        if policy.as_ref().is_some_and(|p| {
            compaction::effective_idle_compaction(Some(p)) == IdleCompactionMode::BeforeCacheExpires
        }) && !l.compacted_while_idle
            && let Some(me) = self.me.upgrade()
        {
            let id = l.id.clone();
            tokio::spawn(async move {
                tokio::time::sleep(
                    compaction::CACHE_EXPIRY_COMPACT_THRESHOLD + Duration::from_millis(50),
                )
                .await;
                me.proactive_compact(&id).await;
            });
        }
    }

    async fn maybe_compact_on_return(&self, l: &mut Live, turn_id: &str) -> bool {
        let Some(s) = self.session(&l.id).await else {
            return false;
        };
        if l.compacted_while_idle {
            return false;
        }
        let Some(policy) = self.compaction_policy(&s) else {
            return false;
        };
        let idle_elapsed = l
            .last_turn_ended_at
            .map_or(Duration::ZERO, |t0| t0.elapsed());
        if !compaction::should_compact_on_return(
            Some(&policy),
            idle_elapsed,
            l.context.used_tokens(),
        ) {
            return false;
        }
        if l.agent.is_none()
            && let Err(e) = self.open_agent(l).await
        {
            l.set_turn(Some(turn_id.to_owned()));
            self.finish_turn(l, "failed", &e).await;
            return true;
        }
        l.compacting = true;
        l.compacted_while_idle = true;
        if let Err(e) = self.say(l, "/compact").await {
            tracing::warn!(session = %l.id, "on-return compact failed: {e}");
            l.compacting = false;
            return false;
        }
        let emergency =
            compaction::is_emergency_pre_turn_compact(Some(&policy), l.context.used_tokens());
        tracing::info!(
            session = %l.id,
            idle_secs = idle_elapsed.as_secs(),
            used_tokens = l.context.used_tokens(),
            "{}",
            if emergency {
                "triggered emergency hard-ceiling /compact before queued turn"
            } else {
                "triggered on-return /compact before queued turn"
            }
        );
        true
    }

    /// The next queued turn starts when nothing runs.
    fn pump<'a>(&'a self, l: &'a mut Live) -> Boxed<'a> {
        Box::pin(async move {
            if l.turn.is_some() || l.compacting {
                return;
            }
            let Ok(Some(mut t)) = self.store.next_turn(&l.id).await else {
                let s = self.session(&l.id).await;
                self.schedule_idle_tasks(s.as_ref(), l);
                return;
            };
            if self.maybe_compact_on_return(l, &t.id).await {
                return;
            }
            l.compacted_while_idle = false;

            self.rehome(l).await;
            l.set_turn(Some(t.id.clone()));
            l.context.begin_turn();
            t.started = Some(now());
            self.save_turn(t.clone()).await;
            if l.agent.is_none()
                && let Err(e) = self.open_agent(l).await
            {
                return self.finish_turn(l, "failed", &e).await;
            }
            let account = self.session(&l.id).await.and_then(|s| s.account);
            t.accounts = Some(json!([account]).to_string());
            self.save_turn(t.clone()).await;
            self.change(
                &l.id,
                SessionChange {
                    status: Some("running".to_owned()),
                    ..SessionChange::default()
                },
            )
            .await;
            if let Err(e) = self.say(l, t.prompt.as_deref().unwrap_or_default()).await {
                return self.finish_turn(l, "failed", &e).await;
            }
            self.tell(
                l,
                ev::TURN_STARTED,
                json!({ "turn": Self::turn_shape(Some(&t)) }),
            )
            .await;
        })
    }

    async fn idle_close(&self, id: &str) {
        let s = self.session(id).await;
        let timeout = self.idle_timeout(s.as_ref());
        let live = self.live(id);
        let mut l = live.lock().await;
        if l.agent.is_some()
            && l.turn.is_none()
            && !l.compacting
            && l.background == 0
            && l.used_at.elapsed() >= timeout
        {
            self.close(&mut l, "idle").await;
        }
    }

    async fn proactive_compact(&self, id: &str) {
        let live = self.live(id);
        let mut l = live.lock().await;
        self.maybe_proactive_compact(&mut l).await;
    }

    async fn maybe_proactive_compact(&self, l: &mut Live) {
        if l.agent.is_none()
            || l.turn.is_some()
            || l.compacting
            || l.compacted_while_idle
            || l.background != 0
            || l.agents.values().any(|a| a.running)
        {
            return;
        }
        let Some(s) = self.session(&l.id).await else {
            return;
        };
        let Some(policy) = self.compaction_policy(&s) else {
            return;
        };
        let timeout = self.idle_timeout(Some(&s));
        let idle_elapsed = l
            .last_turn_ended_at
            .or(Some(l.used_at))
            .map_or(Duration::ZERO, |t0| t0.elapsed());
        if idle_elapsed >= timeout {
            return;
        }
        if !compaction::should_compact_before_cache_expires(
            Some(&policy),
            idle_elapsed,
            l.context.used_tokens(),
        ) {
            return;
        }
        l.compacting = true;
        l.compacted_while_idle = true;
        if let Err(e) = self.say(l, "/compact").await {
            tracing::warn!(session = %l.id, "proactive cache-expiry compact failed: {e}");
            l.compacting = false;
        } else {
            tracing::info!(
                session = %l.id,
                idle_secs = idle_elapsed.as_secs(),
                used_tokens = l.context.used_tokens(),
                "triggered proactive /compact before prompt cache expiry"
            );
        }
    }

    // ── Sub-agents, tokens and to-dos (for the live head) ──────────────────────────────────

    async fn agent_seen(&self, l: &mut Live, m: &Value) {
        if let Some(tt) = m.get("task_type").and_then(Value::as_str)
            && !(tt.contains("agent") || tt.contains("workflow"))
        {
            // A background shell command.
            return;
        }
        let subtype = m.get("subtype").and_then(Value::as_str).unwrap_or_default();
        let key = text(m.get("task_id"));
        if !l.agents.contains_key(&key)
            && subtype == "task_started"
            && let Some(call) = m.get("tool_use_id").and_then(Value::as_str)
        {
            l.agents.insert(
                key.clone(),
                AgentInfo {
                    id: call.to_owned(),
                    description: String::new(),
                    tokens: 0,
                    tools: 0,
                    last: None,
                    running: true,
                    started: now(),
                    ended: None,
                },
            );
        }
        let Some(i) = l.agents.get_mut(&key) else {
            return;
        };
        let description = text(m.get("description"));
        if !description.is_empty() && (subtype == "task_started" || i.description.is_empty()) {
            i.description = clip(&description, 120);
        }
        if let Some(u) = m.get("usage") {
            i.tokens = u
                .get("total_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(i.tokens);
            i.tools = u
                .get("tool_uses")
                .and_then(Value::as_u64)
                .unwrap_or(i.tools);
        }
        if subtype == "task_progress" {
            let last = [
                text(m.get("summary")),
                description,
                text(m.get("last_tool_name")),
            ]
            .into_iter()
            .find(|s| !s.is_empty());
            if let Some(last) = last {
                i.last = Some(clip(&last, 120));
            }
        }
        let status = m.pointer("/patch/status").and_then(Value::as_str);
        if i.running
            && (subtype == "task_notification"
                || (subtype == "task_updated" && status.is_some_and(|s| s != "running")))
        {
            i.running = false;
            i.ended = Some(Instant::now());
        }
        self.push_head(l).await;
    }

    /// Updates session context tracking on assistant messages, Claude inits, and ACP updates.
    async fn track_init_and_usage(
        &self,
        l: &mut Live,
        m: &Value,
        top_level: bool,
    ) -> Option<Value> {
        let kind = m.get("type").and_then(Value::as_str).unwrap_or_default();
        let subtype = m.get("subtype").and_then(Value::as_str).unwrap_or_default();
        if top_level && let Some(ctx) = l.context.on_assistant(m, &now()) {
            return Some(ctx);
        }
        match (kind, subtype) {
            ("system", "init") if m.get("engine").and_then(Value::as_str) != Some("acp") => {
                let claude = m
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let (Some(new_id), Some(existing)) =
                    (claude.as_deref(), self.session(&l.id).await)
                    && existing.materialized > 0
                    && existing.claude.as_deref() != Some(new_id)
                {
                    l.context.clear();
                }
                l.context
                    .note_init(m.get("model").and_then(Value::as_str).map(str::to_owned));
                None
            }
            ("system", "context_usage") => l.context.on_context_usage(m, &now()),
            _ => None,
        }
    }

    /// Sends the latest conversation context window snapshot to live watchers.
    fn send_context(&self, l: &Live, ctx: &Value) {
        if !self.watchers.has(&l.id) {
            return;
        }
        self.watchers.send(
            &l.id,
            &json!({ "type": live::CONTEXT, "turn": l.turn, "context": ctx }),
        );
    }

    /// The turn's output tokens so far, to live watchers at most every 400 ms (and at once when
    /// a call's real count lands).
    fn tokens(&self, l: &mut Live, at_once: bool) {
        if l.turn.is_none()
            || !self.watchers.has(&l.id)
            || (!at_once
                && l.tok
                    .at
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(400)))
        {
            return;
        }
        l.tok.at = Some(Instant::now());
        self.watchers.send(
            &l.id,
            &json!({ "type": live::TOKENS, "turn": l.turn, "tokens": l.tokens() }),
        );
    }

    /// Its to-do list, as a `todos` step each time it changes: `TodoWrite` gives the whole list;
    /// `TaskCreate` adds one (its id comes back in the result: "Task #3 created…"), `TaskUpdate`
    /// changes one. After a restart it carries on from the last one.
    async fn todos_seen(
        &self,
        l: &mut Live,
        name: &str,
        call: &str,
        input: Option<&Value>,
        result: Option<&str>,
    ) {
        if l.todos.is_none() {
            let newest = self
                .store
                .last_event_of(&l.id, "todos")
                .await
                .ok()
                .flatten();
            let list = newest
                .and_then(|e| e.data)
                .and_then(|d| serde_json::from_str::<Value>(&d).ok())
                .and_then(|v| v.get("todos").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            l.todos = Some(list);
        }
        let mut list = l.todos.clone().unwrap_or_default();
        let field = |k: &str| input.and_then(|i| i.get(k));
        match name {
            "TodoWrite" if field("todos").is_some_and(Value::is_array) => {
                list = field("todos")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |ts| {
                        ts.iter()
                            .map(|t| {
                                let mut o = obj(json!({ "content": clip(&text(t.get("content")), 300), "status": text(t.get("status")) }));
                                let af = text(t.get("activeForm"));
                                if !af.is_empty() {
                                    o.insert("activeForm".to_owned(), json!(clip(&af, 120)));
                                }
                                Value::Object(o)
                            })
                            .collect()
                    })
                    ;
            }
            "TaskCreate" => {
                let mut o = obj(
                    json!({ "content": clip(&text(field("subject")), 300), "status": "pending" }),
                );
                let af = text(field("activeForm"));
                if !af.is_empty() {
                    o.insert("activeForm".to_owned(), json!(clip(&af, 120)));
                }
                l.creating.insert(call.to_owned(), Value::Object(o));
                return;
            }
            "TaskUpdate" if field("taskId").is_some_and(|v| !v.is_null()) => {
                let id = text(field("taskId"));
                let status = text(field("status"));
                if status == "deleted" {
                    list.retain(|t| text(t.get("id")) != id);
                } else {
                    for t in list.iter_mut().filter(|t| text(t.get("id")) == id) {
                        if let Value::Object(o) = t {
                            if !status.is_empty() {
                                o.insert("status".to_owned(), json!(status));
                            }
                            let subject = text(field("subject"));
                            if !subject.is_empty() {
                                o.insert("content".to_owned(), json!(clip(&subject, 300)));
                            }
                            let af = text(field("activeForm"));
                            if !af.is_empty() {
                                o.insert("activeForm".to_owned(), json!(clip(&af, 120)));
                            }
                        }
                    }
                }
            }
            "result" if l.creating.contains_key(call) => {
                let Some(mut t) = l.creating.remove(call) else {
                    return;
                };
                let tid = result.and_then(|r| r.split('#').nth(1)).map(|r| {
                    r.chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect::<String>()
                });
                if let (Some(tid), Value::Object(o)) = (tid.filter(|t| !t.is_empty()), &mut t) {
                    o.insert("id".to_owned(), json!(tid));
                }
                list.push(t);
            }
            _ => return,
        }
        l.todos = Some(list.clone());
        let turn = l.turn.clone();
        self.note(l, turn.as_deref(), "todos", json!({ "todos": list }))
            .await;
    }

    // ── Actions ─────────────────────────────────────────────────────────────────────────────

    /// Opens a session: in a folder (and its own worktree when asked), on an account that may
    /// take its work, with its first turn.
    ///
    /// # Errors
    /// The folder, model, effort or account is wrong, or no account can take it now.
    #[expect(
        clippy::too_many_lines,
        reason = "every check before a session is made, in the order they refuse"
    )]
    pub async fn open(&self, b: &OpenAsk) -> Result<Value, Refused> {
        let raw = text(b.get("cwd"));
        let user = self.config.user.clone();
        let cwd = if raw == "~" || raw.starts_with("~/") {
            crate::config::untilde(&raw, &user).display().to_string()
        } else {
            raw
        };
        if cwd.is_empty() || !Path::new(&cwd).is_dir() {
            return Err(Refused::bad(format!(
                "no folder {} on {}",
                if cwd.is_empty() { "(none given)" } else { &cwd },
                self.config.name
            )));
        }
        let mut meta = b
            .get("meta")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let kind = Some(text(b.get("kind"))).filter(|k| !k.is_empty());
        let room_session = kind.as_deref() == Some("room");
        let room_token = Some(text(b.get("token"))).filter(|t| !t.is_empty());
        let room_permission = Some(text(b.get("permission"))).filter(|p| !p.is_empty());
        let resume_id = Some(text(b.get("resume"))).filter(|r| !r.is_empty());
        if room_session {
            meta.insert("kind".to_owned(), json!("room"));
            if let Some(room) = b.get("room").filter(|r| !r.is_null()) {
                meta.insert("room".to_owned(), room.clone());
            }
            let sys = text(b.get("system"));
            if !sys.trim().is_empty() {
                meta.insert("system".to_owned(), json!(sys));
            }
            if let Some(mcp) = b.get("mcp").filter(|m| !m.is_null()) {
                meta.insert("mcp".to_owned(), mcp.clone());
            }
            if let Some(perm) = &room_permission {
                meta.insert("permission".to_owned(), json!(perm));
            }
        }
        let direct = meta.get("direct") == Some(&Value::Bool(true));
        let directive: Option<ComputeDirectiveDto> = match b.get("computeDirective") {
            Some(raw) if !raw.is_null() => Some(
                serde_json::from_value(raw.clone())
                    .map_err(|e| Refused::bad(format!("invalid computeDirective: {e}")))?,
            ),
            _ => None,
        };
        let directive_route = directive
            .as_ref()
            .map(|dir| self.engines.route_directive(dir))
            .transpose()?;
        if let Some(dir) = &directive
            && let Ok(val) = serde_json::to_value(dir)
        {
            meta.insert("computeDirective".to_owned(), val);
        }
        let mut model = model_of(b.get("model"))?;
        let mut asked = text(b.get("account"));
        if let Some(dir) = &directive {
            if !dir.target.model.trim().is_empty() {
                model = Some(dir.target.model.trim().to_owned());
            }
            asked.clone_from(&dir.target.instance_id);
        }
        let effort = effort_of(b.get("effort"))?;
        let project = Some(text(b.get("project"))).filter(|p| !p.is_empty());
        let mut first = Some(text(b.get("prompt")))
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| text(b.get("text")));
        if let Some(handoff) = directive.as_ref().and_then(|d| d.handoff.as_ref())
            && !handoff.user_turn_envelope.trim().is_empty()
        {
            first = if first.trim().is_empty() {
                handoff.user_turn_envelope.clone()
            } else {
                format!("{}\n\n{first}", handoff.user_turn_envelope)
            };
        }
        let wanted = model.clone().or_else(|| self.config.model.clone());
        let providers = self.accounts.providers().list();
        let asked_rec = (!asked.is_empty())
            .then(|| providers.iter().find(|r| r.id.as_str() == asked).cloned())
            .flatten();
        let explicit_rec = (!asked.is_empty())
            .then(|| self.engines.record_for(Some(&asked), wanted.as_deref()))
            .flatten();
        if directive.is_none()
            && let Some(refused) = self.non_claude_refusal(
                (!asked.is_empty()).then_some(asked.as_str()),
                wanted.as_deref(),
            )
        {
            return Err(refused);
        }
        let explicit_non_claude = explicit_rec
            .or_else(|| asked_rec.filter(|r| !r.driver.is_account()))
            .filter(|r| !r.driver.is_account());
        let model_non_claude = wanted
            .as_deref()
            .is_some_and(|m| self.engines.route(m) != Route::Claude);
        let non_claude = if let Some(dir) = &directive {
            !driver_from_api(dir.target.driver).is_account()
        } else {
            explicit_non_claude.is_some() || model_non_claude
        };
        let target_driver = if let Some(dir) = &directive {
            Some(driver_from_api(dir.target.driver))
        } else if let Some(ref rec) = explicit_non_claude {
            Some(rec.driver.clone())
        } else if model_non_claude {
            wanted.as_deref().map(|m| match self.engines.route(m) {
                Route::Codex => DriverKind::Codex,
                Route::OpenCode => DriverKind::OpenCode,
                Route::Acp | Route::AcpOff(_) | Route::Disabled(_) => DriverKind::Acp,
                Route::Claude => DriverKind::Claude,
            })
        } else {
            None
        };
        if directive.as_ref().is_none_or(|d| !d.strict_directive)
            && let Some(why) = self.accounts.refusal_for_driver(
                target_driver.as_ref(),
                project.as_deref(),
                Some(&cwd),
            )
        {
            return Err(Refused::conflict(why));
        }
        let id = format!("r-{}", hex(4));
        let first_line: String = first
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(70)
            .collect();
        let folder_name = Path::new(&cwd)
            .file_name()
            .map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
        let given = text(b.get("title"));
        let title: String = (if !given.is_empty() {
            given
        } else if room_session {
            b.get("room")
                .filter(|r| !r.is_null())
                .map_or_else(|| "Room session".to_owned(), |r| format!("Room {r}"))
        } else if !first_line.is_empty() {
            first_line
        } else if direct {
            folder_name
        } else {
            "Session".to_owned()
        })
        .chars()
        .take(120)
        .collect();
        let mut prompt = first;
        let mut dir = cwd.clone();
        let mut wt = None;
        let mut handoff_worktree: Option<String> = None;
        let mut handoff_branch: Option<String> = None;
        if let Some(handoff) = directive.as_ref().and_then(|d| d.handoff.as_ref()) {
            if let Some(wt_path) = handoff
                .worktree_path
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                && Path::new(wt_path).is_dir()
            {
                dir = wt_path.to_owned();
                handoff_worktree = Some(wt_path.to_owned());
            }
            handoff_branch.clone_from(&handoff.branch);
        }
        if let Some(ask) = b.get("worktree").and_then(WorktreeAsk::from_json) {
            let w = folders::make_worktree(
                Path::new(&cwd),
                &ask,
                &title,
                &self.config.worktrees_dir,
                &self.config.branch_prefix,
            )
            .await?;
            if same_dir(&w.top, Path::new(&cwd)) {
                dir = w.dir.display().to_string();
            } else {
                write!(
                    prompt,
                    "\n\nYour git worktree for this work: {} (branch {}, from {}). Make your changes there, not in the main checkout.",
                    w.dir.display(),
                    w.branch,
                    w.top.display()
                )
                .unwrap_or_default();
            }
            wt = Some(w);
        }
        let (account_id, mut keep, driver_for_resume) = if let Some(dir) = &directive {
            if dir.strict_directive && self.accounts.is_limited(&dir.target.instance_id) {
                return Err(Refused::conflict(format!(
                    "Compute target `{}` is on cooldown under strict directive",
                    dir.target.instance_id
                )));
            }
            let _ = &directive_route;
            (
                Some(dir.target.instance_id.clone()),
                meta,
                driver_from_api(dir.target.driver),
            )
        } else if let Some(rec) = explicit_non_claude {
            let in_groups = self.accounts.groups_of(project.as_deref(), Some(&cwd));
            if !self.accounts.record_takes(&rec, &in_groups) {
                let scope = if in_groups.is_empty() {
                    "general".to_owned()
                } else {
                    in_groups.join(" or ")
                };
                return Err(Refused::conflict(format!(
                    "{} doesn't take {scope} work",
                    rec.label
                )));
            }
            if rec.opt_in {
                if self.accounts.is_limited(rec.id.as_str()) {
                    return Err(Refused::conflict(format!(
                        "{} can't take work now: not started on another instance",
                        rec.label
                    )));
                }
                meta.insert("optIn".to_owned(), Value::Bool(true));
                meta.insert("pin".to_owned(), json!(rec.id.as_str()));
                (Some(rec.id.as_str().to_owned()), meta, rec.driver)
            } else if self.accounts.is_limited(rec.id.as_str()) {
                let family = continuation_family(&rec);
                let req = PoolWork {
                    current: None,
                    exclude: &[rec.id.as_str()],
                    project: project.as_deref(),
                    cwd: Some(&cwd),
                    model: wanted.as_deref(),
                    opt_in: false,
                    only: None,
                };
                if let Some(fallback) = self.accounts.pick_in_family(&family, &req) {
                    (Some(fallback.id.as_str().to_owned()), meta, fallback.driver)
                } else {
                    let free = self
                        .accounts
                        .next_free_in_family(&family, &req)
                        .map_or_else(String::new, |f| format!(" (the first is free at {f})"));
                    return Err(Refused::conflict(format!(
                        "no {} instance is available now{free}",
                        rec.driver.as_str()
                    )));
                }
            } else {
                (Some(rec.id.as_str().to_owned()), meta, rec.driver)
            }
        } else if model_non_claude {
            let driver = match wanted.as_deref().map(|m| self.engines.route(m)) {
                Some(Route::Codex) => DriverKind::Codex,
                Some(Route::OpenCode) => DriverKind::OpenCode,
                _ => DriverKind::Acp,
            };
            let picked = self
                .accounts
                .pick_initial_non_claude(&driver, wanted.as_deref(), project.as_deref(), Some(&cwd))
                .map_err(Refused::conflict)?;
            // Implicit ACP model routing keeps account null; Codex/OpenCode records its instance.
            let acc_id = match driver {
                DriverKind::Codex | DriverKind::OpenCode => {
                    picked.as_ref().map(|r| r.id.as_str().to_owned())
                }
                _ => None,
            };
            (acc_id, meta, picked.map_or(driver, |r| r.driver))
        } else {
            let (a, keep) =
                self.account_to_open(b, model.as_deref(), project.as_deref(), &cwd, meta)?;
            (Some(a.id), keep, DriverKind::Claude)
        };
        if non_claude && let Some(r) = &resume_id {
            let meta_key = match driver_for_resume {
                DriverKind::Codex => CODEX_THREAD,
                DriverKind::OpenCode => OPENCODE_SESSION,
                _ => ACP_SESSION,
            };
            keep.insert(meta_key.to_owned(), json!(r));
        }
        let claude_id = if non_claude {
            Some(uuid())
        } else {
            Some(resume_id.unwrap_or_else(uuid))
        };
        let s = session::Model {
            id: id.clone(),
            title: Some(title.clone()),
            cwd: dir.clone(),
            project,
            model: model.clone(),
            effort,
            account: account_id.clone(),
            claude: claude_id,
            materialized: 0,
            status: if prompt.trim().is_empty() {
                "idle"
            } else {
                "queued"
            }
            .to_owned(),
            worktree: handoff_worktree.or_else(|| wt.as_ref().map(|w| w.dir.display().to_string())),
            branch: handoff_branch.or_else(|| wt.as_ref().map(|w| w.branch.clone())),
            meta: (!keep.is_empty()).then(|| Value::Object(keep).to_string()),
            seq: 0,
            resume_at: None,
            created: Some(now()),
            updated: Some(now()),
            background: 0,
            origin: Some(cwd),
        };
        self.store
            .add_session(s.clone())
            .await
            .map_err(|e| db(&e))?;
        let on = account_id.unwrap_or_else(|| "a non-Claude engine".to_owned());
        tracing::info!(session = %id, "\"{title}\" in {dir} on {on}{}", if direct { " (the owner's)" } else { "" });
        {
            let live = self.live(&id);
            let mut l = live.lock().await;
            l.is_room = room_session;
            l.mcp_token = room_token;
            l.permission = room_permission;
            self.tell(&l, ev::SESSION, json!({})).await;
        }
        let turn = if prompt.trim().is_empty() {
            Value::Null
        } else {
            let by = Some(text(b.get("by")))
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| wire::DEFAULT_BY.to_owned());
            json!(
                self.send_with(&id, &prompt, &by, b.get("files"), None, None)
                    .await?
                    .0
            )
        };
        let s = self.session(&id).await.unwrap_or(s);
        let mut out = self.shape(&s);
        out.insert("turn".to_owned(), turn);
        Ok(Value::Object(out))
    }

    /// The account a new Claude Code session opens on, and its meta with the pin it got: the
    /// one asked for (an opt-in one pins it there), or the one with the most room.
    fn account_to_open(
        &self,
        b: &OpenAsk,
        model: Option<&str>,
        project: Option<&str>,
        cwd: &str,
        meta: Map<String, Value>,
    ) -> Result<(Account, Map<String, Value>), Refused> {
        let model = model.map(str::to_owned);
        let project = project.map(str::to_owned);
        let asked = text(b.get("account"));
        let want = if asked.is_empty() {
            None
        } else {
            Some(self.accounts.get(Some(&asked)).ok_or_else(|| {
                Refused::bad(format!("no account {asked} on {}", self.config.name))
            })?)
        };
        // An opt-in account asked for by id pins the session there; a model only one provider
        // runs keeps it there. Either one that can't take it now is refused, never started
        // quietly elsewhere.
        let pin = want
            .as_ref()
            .filter(|w| w.is_opt_in())
            .map(|w| w.id.clone());
        let only = self.accounts.only_for(pin.as_deref(), model.as_deref());
        if let (Some(w), Some(o)) = (&want, &only)
            && !o.contains(&w.id)
        {
            return Err(Refused::conflict(format!(
                "{} doesn't run on {}",
                model.as_deref().unwrap_or("that model"),
                w.name
            )));
        }
        let work = Work {
            project: project.clone(),
            cwd: Some(cwd.to_owned()),
            opt_in: only.is_some(),
            only: only.clone(),
            model: model.clone().or_else(|| self.config.model.clone()),
            ..Work::default()
        };
        let ranked = self.accounts.ranked(&work);
        let a = match want {
            Some(w) if ranked.iter().any(|r| r.account.id == w.id) => Some(w),
            _ => ranked.into_iter().next().map(|r| r.account),
        };
        let Some(a) = a else {
            if let Some(o) = &only {
                let names: Vec<String> = o.iter().map(|x| self.name_of(Some(x))).collect();
                let names = if names.is_empty() {
                    "no listed account".to_owned()
                } else {
                    names.join(", ")
                };
                return Err(Refused::conflict(format!(
                    "{names} can't take work now: not started on another account"
                )));
            }
            let free = self
                .accounts
                .next_free(&work)
                .map_or_else(String::new, |f| format!(" (the first is free at {f})"));
            return Err(Refused::conflict(format!("no account has room now{free}")));
        };
        let mut keep = meta;
        if only.is_some() {
            keep.insert("optIn".to_owned(), Value::Bool(true));
        }
        if let Some(p) = &pin {
            keep.insert("pin".to_owned(), json!(p));
        }
        Ok((a, keep))
    }

    /// Queues a turn: it runs when the one before it ends. Files that arrived since the last
    /// turn are named in it. Returns the turn's id and whether it waits behind another.
    ///
    /// # Errors
    /// No such session, or nothing to send.
    pub async fn send(
        &self,
        id: &str,
        said: &str,
        by: &str,
        files: Option<&Value>,
    ) -> Result<(String, bool), Refused> {
        self.send_with(id, said, by, files, None, None).await
    }

    async fn apply_room_updates(
        &self,
        id: &str,
        l: &mut Live,
        s: &session::Model,
        token: Option<&str>,
        permission: Option<&str>,
    ) {
        l.is_room = Self::is_room(s);
        let clean_token = token.filter(|t| !t.is_empty());
        let mut token_changed = false;
        if let Some(tok) = clean_token
            && l.mcp_token.as_deref() != Some(tok)
        {
            l.mcp_token = Some(tok.to_owned());
            token_changed = true;
        }
        let clean_perm = permission.filter(|p| !p.is_empty());
        let desired_permission = if let Some(perm) = clean_perm {
            Some(Some(perm))
        } else if l.is_room && clean_token.is_some() {
            Some(None)
        } else {
            None
        };
        let mut permission_changed = false;
        if let Some(next_perm) = desired_permission {
            let mut meta = meta_of(s);
            let current_perm = l.permission.clone().or_else(|| {
                meta.get("permission")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
            l.permission = next_perm.map(str::to_owned);
            if current_perm.as_deref() != next_perm {
                match next_perm {
                    Some(perm) => {
                        meta.insert("permission".to_owned(), json!(perm));
                    }
                    None => {
                        meta.remove("permission");
                    }
                }
                self.change(
                    id,
                    SessionChange {
                        meta: Some(Some(Value::Object(meta).to_string())),
                        ..SessionChange::default()
                    },
                )
                .await;
                permission_changed = true;
            }
        }
        if l.agent.is_some() {
            if token_changed {
                if l.turn.is_some() || l.compacting {
                    l.reopen = true;
                } else {
                    self.close(l, "room token updated").await;
                }
            } else if permission_changed {
                let policy = PermissionPolicy {
                    mode: l.permission.clone(),
                    ask_runner: is_direct(s) || l.permission.as_deref() == Some("ask"),
                };
                self.reconfigure_live(
                    l,
                    self.driver_strategy(s),
                    LiveReconfigure::Permission(policy),
                    "room permission updated",
                )
                .await;
            }
        }
    }

    /// Queues a turn, optionally updating the room session's in-memory MCP `token` and
    /// `permission` mode first (respawning the agent on the next turn when either changed).
    ///
    /// # Errors
    /// No such session, or nothing to send.
    pub async fn send_with(
        &self,
        id: &str,
        said: &str,
        by: &str,
        files: Option<&Value>,
        token: Option<&str>,
        permission: Option<&str>,
    ) -> Result<(String, bool), Refused> {
        self.send_with_directive(id, said, by, files, token, permission, None)
            .await
    }

    /// Queues a turn, optionally applying an authoritative [`ComputeDirectiveDto`] and updating
    /// the room session's MCP `token` and `permission` mode first.
    ///
    /// # Errors
    /// No such session, invalid directive, or nothing to send.
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "forwards room updates and optional compute directive in one locked turn queue"
    )]
    pub async fn send_with_directive(
        &self,
        id: &str,
        said: &str,
        by: &str,
        files: Option<&Value>,
        token: Option<&str>,
        permission: Option<&str>,
        directive: Option<&ComputeDirectiveDto>,
    ) -> Result<(String, bool), Refused> {
        let live = self.live(id);
        let mut l = live.lock().await;
        let mut s = self
            .session(id)
            .await
            .ok_or_else(|| Refused::missing(format!("no session {id} on {}", self.config.name)))?;
        if said.trim().is_empty() {
            return Err(Refused::bad("nothing to send"));
        }
        if let Some(dir) = directive {
            self.engines.route_directive(dir)?;
            let mut meta = meta_of(&s);
            if let Ok(val) = serde_json::to_value(dir) {
                meta.insert("computeDirective".to_owned(), val);
            }
            let model_patch = (!dir.target.model.trim().is_empty())
                .then(|| Some(dir.target.model.trim().to_owned()));
            self.change(
                id,
                SessionChange {
                    account: Some(Some(dir.target.instance_id.clone())),
                    model: model_patch,
                    meta: Some(Some(Value::Object(meta).to_string())),
                    ..SessionChange::default()
                },
            )
            .await;
            if l.agent.is_some() {
                if l.turn.is_some() {
                    l.reopen = true;
                } else {
                    self.close(&mut l, "compute directive updated").await;
                }
            }
            if let Some(fresh) = self.session(id).await {
                s = fresh;
            }
        }
        self.apply_room_updates(id, &mut l, &s, token, permission)
            .await;
        let who = if by.is_empty() { wire::DEFAULT_BY } else { by };
        let direct = is_direct(&s);
        // The agent knows it isn't the owner typing.
        let mut prompt = if who == "assistant" && direct {
            format!("{}{said}", wire::FROM_ASSISTANT)
        } else {
            said.to_owned()
        };
        let arrived = self.files.arrived(id).await;
        if !arrived.is_empty() {
            let list: Vec<String> = arrived
                .iter()
                .map(|f| format!("{} ({}, from {})", f.path, mb(f.size), f.by))
                .collect();
            write!(
                prompt,
                "\n\n(Files sent to you since your last turn, in {}: {})",
                self.files.inbox_of(id).display(),
                list.join(", ")
            )
            .unwrap_or_default();
        }
        let n = s.seq + 1;
        let tid = format!("{id}:{n}");
        let t = turn::Model {
            id: tid.clone(),
            session: id.to_owned(),
            n,
            prompt: Some(prompt.clone()),
            by: Some(who.to_owned()),
            requested: Some(now()),
            started: None,
            ended: None,
            outcome: None,
            last: None,
            accounts: None,
        };
        self.store.add_turn(t.clone()).await.map_err(|e| db(&e))?;
        let queued = l.turn.is_some();
        self.change(
            id,
            SessionChange {
                seq: Some(n),
                resume_at: Some(None),
                status: (!queued).then(|| "queued".to_owned()),
                ..SessionChange::default()
            },
        )
        .await;
        let shown: Vec<Value> = files.and_then(Value::as_array).map_or_else(Vec::new, |fs| {
            fs.iter()
                .filter(|f| f.get("url").is_some_and(Value::is_string))
                .take(20)
                .map(|f| {
                    let name = Some(text(f.get("name")))
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "file".to_owned());
                    let kind = Some(text(f.get("kind")))
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "file".to_owned());
                    json!({ "name": name, "url": text(f.get("url")), "kind": kind })
                })
                .collect()
        });
        let mut step =
            obj(json!({ "text": clip(if direct { said } else { &prompt }, 12_000), "by": who }));
        if !shown.is_empty() {
            step.insert("files".to_owned(), Value::Array(shown));
        }
        self.note(&mut l, Some(&tid), "user", Value::Object(step))
            .await;
        self.tell(
            &l,
            ev::TURN_QUEUED,
            json!({ "turn": Self::turn_shape(Some(&t)) }),
        )
        .await;
        self.pump(&mut l).await;
        Ok((tid, queued))
    }

    /// Ends the running turn; with `stop` the queued turns go too and the process closes after
    /// it. Whether a turn was running.
    ///
    /// # Errors
    /// No such session.
    pub async fn interrupt(&self, id: &str, stop: bool) -> Result<bool, Refused> {
        let live = self.live(id);
        let agent = {
            let mut l = live.lock().await;
            if self.session(id).await.is_none() {
                return Err(Refused::missing(format!(
                    "no session {id} on {}",
                    self.config.name
                )));
            }
            if stop {
                for mut t in self.store.waiting_turns(id).await.map_err(|e| db(&e))? {
                    t.ended = Some(now());
                    t.outcome = Some("cancelled".to_owned());
                    self.save_turn(t.clone()).await;
                    self.tell(
                        &l,
                        ev::TURN_FINISHED,
                        json!({ "turn": Self::turn_shape(Some(&t)) }),
                    )
                    .await;
                }
                self.change(
                    id,
                    SessionChange {
                        resume_at: Some(None),
                        ..SessionChange::default()
                    },
                )
                .await;
            }
            if l.turn.is_none() {
                if stop {
                    self.close(&mut l, "stopped").await;
                }
                return Ok(false);
            }
            if stop {
                l.stopping = true;
            } else {
                l.interrupting = true;
            }
            let Some(agent) = l.agent.clone() else {
                self.finish_turn(&mut l, "interrupted", "Stopped").await;
                return Ok(true);
            };
            agent
        };
        // Outside the session's lock: the agent's answer comes through its messages, which take it.
        if let Err(e) = agent.interrupt().await {
            tracing::warn!(
                session = id,
                "the agent didn't take the interrupt ({e}); stopping its process"
            );
            let mut l = live.lock().await;
            if l.turn.is_some() {
                self.close(&mut l, "interrupt not taken").await;
                self.finish_turn(&mut l, "interrupted", "Stopped").await;
            }
        }
        Ok(true)
    }

    /// The owner changes a session's model, effort, title or account: its next turn opens with
    /// them (a running turn ends first). Returns the session's new head.
    ///
    /// # Errors
    /// No such session, or a setting is wrong.
    #[expect(
        clippy::too_many_lines,
        reason = "every setting checked, then changed and told, in one place"
    )]
    pub async fn settings(&self, id: &str, b: &Map<String, Value>) -> Result<Value, Refused> {
        let live = self.live(id);
        let mut l = live.lock().await;
        let s = self
            .session(id)
            .await
            .ok_or_else(|| Refused::missing(format!("no session {id} on {}", self.config.name)))?;
        let effort = match b.get("effort") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(effort_of(Some(v))?),
        };
        let model = match b.get("model") {
            None => None,
            Some(v) => Some(model_of(Some(v))?),
        };
        let next = match &model {
            Some(m) => m.clone(),
            None => s.model.clone(),
        }
        .or_else(|| self.config.model.clone());
        let account = text(b.get("account"));
        if let Some(refused) = self.non_claude_refusal(
            (!account.is_empty()).then_some(account.as_str()),
            next.as_deref(),
        ) {
            return Err(refused);
        }
        let asked_non_claude = (!account.is_empty())
            .then(|| self.engines.record_for(Some(&account), next.as_deref()))
            .flatten()
            .filter(|r| !r.driver.is_account());
        let to_acp = self.engines.wants_acp(next.as_deref());
        let to_non_claude = asked_non_claude.is_some()
            || next
                .as_deref()
                .is_some_and(|m| self.engines.route(m) != Route::Claude);
        if to_acp && !account.is_empty() && asked_non_claude.is_none() {
            return Err(Refused::bad(
                "a session on the ACP agent runs on its own sign-in, not an account",
            ));
        }
        if to_non_claude != self.is_non_claude(&s) {
            let words = if to_non_claude {
                format!(
                    "Now on {}: its next turn starts a conversation there; the transcript so far stays here",
                    next.as_deref().unwrap_or("non-Claude engine")
                )
            } else {
                "Back on Claude Code: its next turn carries on its Claude conversation".to_owned()
            };
            self.note(&mut l, None, "system", json!({ "text": words }))
                .await;
        }
        let to = if account.is_empty() || asked_non_claude.is_some() {
            None
        } else {
            Some(
                self.move_to(
                    &s,
                    &account,
                    model
                        .clone()
                        .flatten()
                        .or_else(|| s.model.clone())
                        .as_deref(),
                )?,
            )
        };
        if let Some(ref rec) = asked_non_claude {
            let in_groups = self.accounts.groups_of(
                s.project.as_deref(),
                Some(s.origin.as_deref().unwrap_or(&s.cwd)),
            );
            if !self.accounts.record_takes(rec, &in_groups) {
                let scope = if in_groups.is_empty() {
                    "general".to_owned()
                } else {
                    in_groups.join(" or ")
                };
                return Err(Refused::conflict(format!(
                    "{} doesn't take {scope} work",
                    rec.label
                )));
            }
            if self.accounts.is_limited(rec.id.as_str()) {
                return Err(Refused::conflict(format!(
                    "{} is on cooldown right now",
                    rec.label
                )));
            }
        }
        let force_afresh = b.get("startAfresh") == Some(&Value::Bool(true));
        let prev_driver = self.session_driver(&s);
        let prev_account = s.account.clone();
        let from_rec = self.session_record(&s);
        let prev_record_id = from_rec.as_ref().map(|r| r.id.as_str().to_owned());
        let prev_effective_model = s.model.clone().or_else(|| self.config.model.clone());
        let prev_effort = s.effort.clone();
        let from_name = self.name_of(s.account.as_deref());
        let title = text(b.get("title"));
        self.change(
            id,
            SessionChange {
                model,
                effort,
                title: (!title.is_empty()).then(|| title.chars().take(120).collect()),
                ..SessionChange::default()
            },
        )
        .await;
        if let Some(rec) = asked_non_claude {
            let rec_id = rec.id.as_str().to_owned();
            let mut meta = meta_of(&s);
            let pool_id = Self::pool_id_of(&meta);
            let family = continuation_family(&rec);
            meta.remove("optIn");
            meta.remove("pin");
            if rec.opt_in {
                meta.insert("optIn".to_owned(), Value::Bool(true));
                meta.insert("pin".to_owned(), json!(rec_id));
            }
            let cross_family = from_rec
                .as_ref()
                .is_some_and(|fr| continuation_family(fr) != family);
            if force_afresh || cross_family {
                meta.remove(CODEX_THREAD);
                meta.remove(OPENCODE_SESSION);
                meta.remove(ACP_SESSION);
                l.acp_invalid_argument_session = None;
            }
            let meta_key = match rec.driver {
                DriverKind::Codex => CODEX_THREAD,
                DriverKind::OpenCode => OPENCODE_SESSION,
                _ => ACP_SESSION,
            };
            let resumed = !force_afresh
                && !cross_family
                && meta
                    .get(meta_key)
                    .and_then(Value::as_str)
                    .is_some_and(|k| !k.is_empty());
            let (outcome, detail) =
                Self::continuation_outcome_for(from_rec.as_ref(), &rec, resumed, force_afresh);
            self.change(
                id,
                SessionChange {
                    account: Some(Some(rec_id.clone())),
                    meta: Some(Some(Value::Object(meta).to_string())),
                    ..SessionChange::default()
                },
            )
            .await;
            if s.account.as_deref() != Some(rec_id.as_str()) || force_afresh {
                let why = if force_afresh {
                    "manual start afresh"
                } else {
                    "asked for"
                };
                self.note(
                    &mut l,
                    None,
                    "system",
                    json!({ "text": format!("Moved from {from_name} to {}: {why}", rec.label) }),
                )
                .await;
                let payload = Self::account_event_payload(
                    None,
                    s.account.as_deref(),
                    Some(&rec_id),
                    why,
                    &from_name,
                    Some(&rec.label),
                    ResumeAtField::Omit,
                    &pool_id,
                    &family,
                    &rec.driver,
                    outcome,
                    Some(&detail),
                );
                self.tell(&l, ev::ACCOUNT, payload).await;
            }
        } else if let Some(to) = to {
            let mut meta = meta_of(&s);
            let pool_id = Self::pool_id_of(&meta);
            meta.remove("optIn");
            meta.remove("pin");
            if to.is_opt_in() {
                meta.insert("optIn".to_owned(), Value::Bool(true));
                meta.insert("pin".to_owned(), json!(to.id));
            }
            let to_rec = self
                .accounts
                .providers()
                .list()
                .into_iter()
                .find(|r| r.id.as_str() == to.id);
            let family = to_rec
                .as_ref()
                .map_or_else(|| "claude".to_owned(), continuation_family);
            let driver = to_rec
                .as_ref()
                .map_or(DriverKind::Claude, |r| r.driver.clone());
            let resumed = !force_afresh
                && s.claude.as_deref().is_some_and(|c| {
                    self.accounts
                        .logins
                        .link_session(c, &to, &self.accounts.list())
                });
            let (outcome, detail) = if let Some(ref tr) = to_rec {
                Self::continuation_outcome_for(from_rec.as_ref(), tr, resumed, force_afresh)
            } else if force_afresh {
                (
                    ContinuationOutcome::ManualReset,
                    "manual start afresh".to_owned(),
                )
            } else if resumed {
                (
                    ContinuationOutcome::Relinked,
                    format!("relinked transcript to {}", to.id),
                )
            } else {
                (
                    ContinuationOutcome::StartedAfresh,
                    format!("started fresh session on {}", to.id),
                )
            };
            self.change(
                id,
                SessionChange {
                    account: Some(Some(to.id.clone())),
                    claude: force_afresh.then(|| Some(uuid())),
                    meta: Some(Some(Value::Object(meta).to_string())),
                    ..SessionChange::default()
                },
            )
            .await;
            let why = if force_afresh {
                "manual start afresh"
            } else {
                "asked for"
            };
            self.note(
                &mut l,
                None,
                "system",
                json!({ "text": format!("Moved from {from_name} to {}: {why}", to.name) }),
            )
            .await;
            let payload = Self::account_event_payload(
                None,
                s.account.as_deref(),
                Some(&to.id),
                why,
                &from_name,
                Some(&to.name),
                ResumeAtField::Omit,
                &pool_id,
                &family,
                &driver,
                outcome,
                Some(&detail),
            );
            self.tell(&l, ev::ACCOUNT, payload).await;
        }
        if l.agent.is_some() {
            let updated = self.session(id).await.unwrap_or(s);
            let next_driver = self.session_driver(&updated);
            let next_record_id = self
                .session_record(&updated)
                .map(|r| r.id.as_str().to_owned());
            let next_effective_model = updated.model.clone().or_else(|| self.config.model.clone());
            let must_restart = force_afresh
                || next_driver != prev_driver
                || updated.account != prev_account
                || next_record_id != prev_record_id;
            let model_or_effort_changed =
                next_effective_model != prev_effective_model || updated.effort != prev_effort;
            let busy = l.turn.is_some() || l.compacting;
            if must_restart {
                if busy {
                    l.reopen = true;
                } else {
                    self.close(&mut l, "new settings").await;
                }
            } else if model_or_effort_changed {
                if let Some(target_model) = next_effective_model {
                    self.reconfigure_live(
                        &mut l,
                        DriverStrategy::for_driver(&next_driver),
                        LiveReconfigure::Model {
                            model: target_model,
                            effort: updated.effort.clone(),
                        },
                        "new settings",
                    )
                    .await;
                } else if busy {
                    l.reopen = true;
                } else {
                    self.close(&mut l, "new settings").await;
                }
            }
        }
        self.tell(&l, ev::NOTE, json!({ "text": "Settings changed" }))
            .await;
        self.head_locked(&l)
            .await
            .ok_or_else(|| Refused::missing(format!("no session {id}")))
    }

    fn move_to(
        &self,
        s: &session::Model,
        id: &str,
        model: Option<&str>,
    ) -> Result<Account, Refused> {
        let a = self
            .accounts
            .get(Some(id))
            .ok_or_else(|| Refused::bad(format!("no account {id} on {}", self.config.name)))?;
        let only = self
            .accounts
            .only_for(a.is_opt_in().then_some(a.id.as_str()), model);
        if only.as_ref().is_some_and(|o| !o.contains(&a.id)) {
            return Err(Refused::conflict(format!(
                "{} doesn't run on {}",
                model.unwrap_or("that model"),
                a.name
            )));
        }
        let w = Work {
            opt_in: a.is_opt_in(),
            only: Some(vec![a.id.clone()]),
            ..self.work(s)
        };
        if self.accounts.ranked(&w).is_empty() {
            return Err(Refused::conflict(format!(
                "{} can't take this session now ({})",
                a.name,
                self.accounts.low_why(&a.id)
            )));
        }
        Ok(a)
    }

    // ── Start, timers and the watchdog ──────────────────────────────────────────────────────

    /// Carries on what a restart cut off: running turns resume, sessions that waited on
    /// background jobs hear they stopped, queued turns run. Then the timers start.
    pub async fn boot(self: &Arc<Self>) {
        for t in self.store.cut_off_turns().await.unwrap_or_default() {
            let live = self.live(&t.session);
            let mut l = live.lock().await;
            if l.turn.is_some() {
                continue;
            }
            l.set_turn(Some(t.id.clone()));
            self.note(
                &mut l,
                Some(&t.id),
                "system",
                json!({ "text": "The runner restarted; carrying on" }),
            )
            .await;
            self.tell(&l, ev::NOTE, json!({ "turn": Self::turn_shape(Some(&t)), "text": "The runner restarted mid-turn; the session carries on from where it was." })).await;
            tracing::info!(session = %t.session, "resuming turn {} after a restart", t.n);
            self.restart_turn(&mut l, prompts::RESTARTED).await;
        }
        for s in self
            .store
            .sessions_with_background()
            .await
            .unwrap_or_default()
        {
            self.change(
                &s.id,
                SessionChange {
                    background: Some(0),
                    ..SessionChange::default()
                },
            )
            .await;
            let running = self.live(&s.id).lock().await.turn.is_some();
            if !running && let Err(e) = self.send(&s.id, prompts::JOBS_LOST, "runner", None).await {
                tracing::warn!(session = %s.id, "{e}");
            }
        }
        for id in self
            .store
            .sessions_with_waiting_turns()
            .await
            .unwrap_or_default()
        {
            let live = self.live(&id);
            let mut l = live.lock().await;
            self.pump(&mut l).await;
        }
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(RESUME_EVERY);
            loop {
                every.tick().await;
                me.resume_due().await;
            }
        });
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(WATCH_EVERY);
            loop {
                every.tick().await;
                me.watchdog().await;
            }
        });
    }

    /// Sessions waiting for a free instance carry on when one is.
    async fn resume_due(&self) {
        for s in self.store.sessions_due(&now()).await.unwrap_or_default() {
            let has_candidate = if self.session_record(&s).is_some() || !self.is_non_claude(&s) {
                self.pool_pick_for(&s, &[]).is_some()
            } else {
                true
            };
            if !has_candidate {
                continue;
            }
            self.change(
                &s.id,
                SessionChange {
                    resume_at: Some(None),
                    ..SessionChange::default()
                },
            )
            .await;
            if let Err(e) = self.send(&s.id, prompts::FREE_AGAIN, "runner", None).await {
                tracing::warn!(session = %s.id, "{e}");
            }
        }
    }

    /// A running turn whose agent has gone quiet for half an hour (no message at all, not
    /// waiting on background jobs or sub-agents) is interrupted and carried on in a new process.
    async fn watchdog(&self) {
        for live in self.all_lives() {
            let Ok(mut l) = live.try_lock() else { continue };
            if l.turn.is_none() {
                self.maybe_proactive_compact(&mut l).await;
                continue;
            }
            let quiet = l.turn.is_some()
                && l.background == 0
                && !l.agents.values().any(|a| a.running)
                && l.used_at.elapsed() > QUIET;
            if !quiet {
                continue;
            }
            tracing::warn!(session = %l.id, "no word from the agent in {} minutes; carrying the turn on in a new process", QUIET.as_secs() / 60);
            let turn = l.turn.clone();
            self.note(
                &mut l,
                turn.as_deref(),
                "system",
                json!({ "text": "The agent went quiet; carrying on in a new process" }),
            )
            .await;
            self.close(&mut l, "quiet").await;
            l.used_at = Instant::now();
            self.restart_turn(&mut l, prompts::RESTARTED).await;
        }
    }

    /// What the machine sample says of the sessions.
    pub async fn summary(&self) -> Summary {
        let mut running = 0;
        let mut open = 0;
        let mut busy = HashMap::new();
        for (id, is_running, is_open) in self.all_flags() {
            running += u64::from(is_running);
            open += u64::from(is_open);
            busy.insert(id, is_running);
        }
        let rows = self.store.sessions(200).await.unwrap_or_default();
        let list = rows
            .iter()
            .filter(|r| {
                !Self::is_room(r)
                    && (matches!(r.status.as_str(), "running" | "queued" | "waiting")
                        || busy.get(&r.id) == Some(&true))
            })
            .take(40)
            .map(|r| json!({ "id": r.id, "title": clip(r.title.as_deref().unwrap_or_default(), 120), "status": r.status, "account": r.account, "running": busy.get(&r.id) == Some(&true) }))
            .collect();
        Summary {
            running,
            open,
            queued: self.store.queued_all().await.unwrap_or(0),
            list,
        }
    }

    /// How many turns run now.
    pub fn running_count(&self) -> u64 {
        self.all_flags()
            .iter()
            .map(|(_, running, _)| u64::from(*running))
            .sum()
    }

    /// Closes every agent process (running turns resume at the next start).
    pub async fn shutdown(&self) {
        for live in self.all_lives() {
            let mut l = live.lock().await;
            if let Some(agent) = l.take_agent() {
                l.generation = 0;
                agent.close().await;
            }
        }
        self.watchers.close_all();
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// Reads one agent process's output for as long as it runs.
fn listen(
    me: Arc<Sessions>,
    id: String,
    generation: u64,
    mut rx: mpsc::UnboundedReceiver<AgentOutput>,
    account: String,
) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    // Boxed: a listener can open the next agent process, which starts the next listener.
    Box::pin(async move {
        let live = me.live(&id);
        while let Some(out) = rx.recv().await {
            let mut l = live.lock().await;
            if l.generation != generation {
                return;
            }
            match out {
                AgentOutput::Message(m) => me.on_message(&mut l, &m, &account).await,
                AgentOutput::Permission {
                    request_id,
                    tool,
                    input,
                    tool_use_id,
                } => {
                    if tool == "AskUserQuestion" {
                        me.ask_owner(&mut l, &request_id, &input, tool_use_id).await;
                    } else if let Some(agent) = &l.agent
                        && let Err(e) = agent.answer(&request_id, Ok(input)).await
                    {
                        tracing::warn!(session = %id, "cannot answer a permission question: {e}");
                    }
                }
                AgentOutput::Exited { why } => {
                    me.on_exit(generation, &mut l, &why).await;
                    return;
                }
            }
        }
        let mut l = live.lock().await;
        me.on_exit(generation, &mut l, "its output ended").await;
    })
}

/// When this process started, as the runner writes times (for its log).
#[must_use]
pub fn started_at() -> String {
    iso_of(std::time::SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Control;

    #[test]
    fn a_sessions_flags_follow_its_turn_and_agent() {
        let flags = Arc::new(Flags::default());
        let mut l = Live::new("r-00000001", Arc::clone(&flags));
        l.set_turn(Some("r-00000001:1".to_owned()));
        assert!(flags.running.load(Ordering::Relaxed));
        l.turn_ended();
        assert!(!flags.running.load(Ordering::Relaxed) && l.turn.is_none());
        assert!(l.take_agent().is_none() && !flags.open.load(Ordering::Relaxed));
    }

    #[test]
    fn ids_and_models_are_what_the_protocol_takes() {
        assert!(wire::is_session_id(&format!("r-{}", hex(4))));
        let u = uuid();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert_eq!(
            model_of(Some(&json!("claude-opus-5-5[1m]")))
                .unwrap()
                .as_deref(),
            Some("claude-opus-5-5[1m]")
        );
        assert!(model_of(Some(&json!("rm -rf /"))).is_err());
        assert_eq!(model_of(Some(&json!(""))).unwrap(), None);
        assert!(effort_of(Some(&json!("loud"))).is_err());
    }

    #[test]
    fn normalize_room_mcp_handles_wrapped_and_legacy_flat_payloads() {
        let flat = json!({
            "url": "http://127.0.0.1:8080/mcp/hut",
            "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
        });
        assert_eq!(
            normalize_room_mcp(&flat),
            Some(json!({
                "opensecond": {
                    "type": "http",
                    "url": "http://127.0.0.1:8080/mcp/hut",
                    "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
                }
            }))
        );

        let missing_type = json!({
            "opensecond": {
                "url": "http://127.0.0.1:8080/mcp/hut",
                "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
            }
        });
        assert_eq!(normalize_room_mcp(&missing_type), normalize_room_mcp(&flat));

        let wrapped = json!({
            "opensecond": {
                "type": "http",
                "url": "http://127.0.0.1:8080/mcp/hut",
                "headers": {
                    "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}",
                    "x-opensecond-session": "${OPENSECOND_SESSION}"
                }
            }
        });
        assert_eq!(normalize_room_mcp(&wrapped), Some(wrapped));

        let mixed = json!({
            "events": { "type": "sse", "url": "http://127.0.0.1:8080/sse" },
            "tool": { "command": "npx", "args": ["tool"] }
        });
        assert_eq!(normalize_room_mcp(&mixed), Some(mixed));
        assert_eq!(normalize_room_mcp(&json!({})), None);
        assert_eq!(normalize_room_mcp(&Value::Null), None);
    }

    #[test]
    fn room_mcp_produces_valid_claude_cli_config_and_acp_servers() {
        let wrapped = json!({
            "opensecond": {
                "type": "http",
                "url": "http://127.0.0.1:8080/mcp/hut",
                "headers": {
                    "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}",
                    "x-opensecond-session": "${OPENSECOND_SESSION}"
                }
            }
        });
        let legacy_flat = json!({
            "url": "http://127.0.0.1:8080/mcp/hut",
            "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
        });

        for (raw, expect_session_header) in [(wrapped, true), (legacy_flat, false)] {
            let launch = Launch {
                set_env: vec![
                    (wire::SESSION_VAR.to_owned(), "r-room-1".to_owned()),
                    ("OPENSECOND_MCP_TOKEN".to_owned(), "tok-test-1".to_owned()),
                ],
                mcp_servers: normalize_room_mcp(&raw),
                ..Launch::default()
            };

            let args = crate::engine::claude::ClaudeCode::args(&launch);
            assert!(!args.iter().any(|arg| arg.contains("tok-test-1")));
            let idx = args.iter().position(|a| a == "--mcp-config").unwrap();
            let parsed: Value = serde_json::from_str(&args[idx + 1]).unwrap();
            assert_eq!(parsed["mcpServers"]["opensecond"]["type"], "http");
            assert_eq!(
                parsed["mcpServers"]["opensecond"]["url"],
                "http://127.0.0.1:8080/mcp/hut"
            );
            assert_eq!(
                parsed["mcpServers"]["opensecond"]["headers"]["Authorization"],
                "Bearer ${OPENSECOND_MCP_TOKEN}"
            );
            if expect_session_header {
                assert_eq!(
                    parsed["mcpServers"]["opensecond"]["headers"]["x-opensecond-session"],
                    "${OPENSECOND_SESSION}"
                );
            }

            let acp_list =
                crate::engine::acp::mcp_servers(launch.mcp_servers.as_ref(), &launch.set_env);
            let entries = acp_list.as_array().unwrap();
            assert_eq!(entries.len(), 1, "{acp_list}");
            assert_eq!(entries[0]["name"], "opensecond");
            assert_eq!(entries[0]["type"], "http");
            assert_eq!(entries[0]["url"], "http://127.0.0.1:8080/mcp/hut");
            let headers = entries[0]["headers"].as_array().unwrap();
            assert!(
                headers.contains(&json!({ "name": "Authorization", "value": "Bearer tok-test-1" }))
            );
            assert!(
                headers.contains(
                    &json!({ "name": crate::engine::acp::SCHEMAS_HEADER, "value": "flat" })
                )
            );
            if expect_session_header {
                assert!(
                    headers
                        .contains(&json!({ "name": "x-opensecond-session", "value": "r-room-1" }))
                );
            }
        }
    }

    #[derive(Debug)]
    struct CaptureAgent {
        said: Arc<StdMutex<Vec<String>>>,
        tx: StdMutex<Option<mpsc::UnboundedSender<AgentOutput>>>,
    }

    impl CaptureAgent {
        fn new(said: Arc<StdMutex<Vec<String>>>) -> Self {
            Self {
                said,
                tx: StdMutex::new(None),
            }
        }
    }

    impl Control for CaptureAgent {
        fn say<'a>(
            &'a self,
            text: &'a str,
        ) -> futures_util::future::BoxFuture<'a, Result<(), crate::engine::EngineError>> {
            self.said
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(text.to_owned());
            Box::pin(async move { Ok(()) })
        }

        fn request(
            &self,
            _request: Value,
            _within: Duration,
        ) -> futures_util::future::BoxFuture<'_, Result<Value, crate::engine::EngineError>>
        {
            Box::pin(async move { Ok(json!({})) })
        }

        fn interrupt(
            &self,
        ) -> futures_util::future::BoxFuture<'_, Result<(), crate::engine::EngineError>> {
            Box::pin(async move { Ok(()) })
        }

        fn answer<'a>(
            &'a self,
            _request_id: &'a str,
            _allow: Result<Value, String>,
        ) -> futures_util::future::BoxFuture<'a, Result<(), crate::engine::EngineError>> {
            Box::pin(async move { Ok(()) })
        }

        fn close(&self) -> futures_util::future::BoxFuture<'_, ()> {
            *self
                .tx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            Box::pin(async move {})
        }
    }

    #[derive(Debug)]
    struct CaptureEngine {
        said: Arc<StdMutex<Vec<String>>>,
    }

    impl Engine for CaptureEngine {
        fn start(
            &self,
            _launch: &Launch,
        ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), crate::engine::EngineError>
        {
            let (tx, rx) = mpsc::unbounded_channel();
            Ok((
                Agent::new(Arc::new(CaptureAgent {
                    said: Arc::clone(&self.said),
                    tx: StdMutex::new(Some(tx)),
                })),
                rx,
            ))
        }
    }

    async fn make_test_sessions(
        dir: &Path,
        records: Vec<ProviderRecord>,
        claude_engine: Arc<dyn Engine>,
        codex_engine: Arc<dyn Engine>,
        oc_engine: Arc<dyn Engine>,
    ) -> Arc<Sessions> {
        make_test_sessions_with_acp(dir, records, claude_engine, None, codex_engine, oc_engine)
            .await
    }

    async fn make_test_sessions_with_acp(
        dir: &Path,
        records: Vec<ProviderRecord>,
        claude_engine: Arc<dyn Engine>,
        acp_engine: Option<Arc<dyn Engine>>,
        codex_engine: Arc<dyn Engine>,
        oc_engine: Arc<dyn Engine>,
    ) -> Arc<Sessions> {
        use crate::accounts::Logins;
        use crate::engine::switch::{AcpFactory, CodexFactory, OpenCodeFactory};
        use crate::providers::ProviderStore;
        use crate::report::Link;

        let home = dir.join("runner-home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("config.json"),
            json!({ "name": "test-runner", "server": "http://127.0.0.1:19999", "port": 0 })
                .to_string(),
        )
        .unwrap();
        let h_str = home.display().to_string();
        let u_str = dir.display().to_string();
        let env = move |k: &str| match k {
            "OPENSECOND_RUNNER_HOME" => Some(h_str.clone()),
            "HOME" => Some(u_str.clone()),
            _ => None,
        };
        let config = Arc::new(Config::load(&env, "test-runner").unwrap());
        let pstore = ProviderStore::at(
            config.providers_file.clone(),
            config.accounts_file.clone(),
            config.acp.clone(),
        );
        pstore.write(&records).unwrap();

        let store = Store::open(&config.home).await.unwrap();
        let logins = Logins::new(config.user.clone(), config.secrets_dir(), false);
        let accounts = Arc::new(
            Accounts::open(&config, logins, Arc::clone(&claude_engine))
                .await
                .unwrap(),
        );
        let acp_factory_engine = acp_engine.clone();
        let mut engines = Engines::new(claude_engine, acp_engine, Vec::new(), None)
            .with_runner_home(config.home.clone())
            .with_providers(accounts.providers().clone())
            .with_codex_factory(CodexFactory::new(move |_, _| Arc::clone(&codex_engine)))
            .with_opencode_factory(OpenCodeFactory::new(move |_, _, _, _| {
                Arc::clone(&oc_engine)
            }));
        if let Some(acp) = acp_factory_engine {
            engines = engines.with_acp_factory(AcpFactory::new(move |_, _| Arc::clone(&acp)));
        }
        let link = Link {
            server: config.server.clone(),
            token: Arc::new(|| None),
            name: config.name.clone(),
            http: crate::client::client().unwrap(),
        };
        let reporter = Reporter::new(store.clone(), link);
        let files = Arc::new(Files::new(
            store.clone(),
            config.home.clone(),
            config.name.clone(),
            config.max_file_bytes,
            dir.join("tmp"),
        ));
        Sessions::new(store, accounts, reporter, files, config, engines)
    }

    fn seed_claude_context(l: &mut Live, used_tokens: u64) {
        l.context.on_assistant(
            &json!({
                "message": {
                    "model": "claude-sonnet-4-6",
                    "usage": { "input_tokens": used_tokens, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0 }
                }
            }),
            "2026-01-01T00:00:00Z",
        );
    }

    #[tokio::test]
    async fn non_claude_codex_and_opencode_sessions_open_without_claude_accounts() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();

        let mut codex = ProviderRecord::new(
            InstanceId::new("cdx-1").unwrap(),
            DriverKind::Codex,
            "Codex Work",
        );
        codex.acp_models = vec!["gpt-5.4".to_owned()];

        let mut oc = ProviderRecord::new(
            InstanceId::new("oc-1").unwrap(),
            DriverKind::OpenCode,
            "OpenCode Local",
        );
        oc.server_url = Some("http://127.0.0.1:4096".to_owned());

        let said_cdx = Arc::new(StdMutex::default());
        let cdx_engine = Arc::new(CaptureEngine {
            said: Arc::clone(&said_cdx),
        });
        let said_oc = Arc::new(StdMutex::default());
        let oc_engine = Arc::new(CaptureEngine {
            said: Arc::clone(&said_oc),
        });
        let claude_engine = Arc::new(CaptureEngine {
            said: Arc::default(),
        });

        let sessions = make_test_sessions(
            dir.path(),
            vec![codex, oc],
            claude_engine,
            cdx_engine,
            oc_engine,
        )
        .await;

        let opened_cdx = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "account": "cdx-1",
                "model": "gpt-5.4",
                "prompt": "Hello Codex"
            })))
            .await
            .unwrap();
        assert_eq!(opened_cdx["engine"], "codex");
        assert_eq!(opened_cdx["account"], "cdx-1");
        assert_eq!(*said_cdx.lock().unwrap(), vec!["Hello Codex".to_owned()]);

        let opened_oc = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "account": "oc-1",
                "prompt": "Hello OpenCode"
            })))
            .await
            .unwrap();
        assert_eq!(opened_oc["engine"], "opencode");
        assert_eq!(opened_oc["account"], "oc-1");
        assert_eq!(*said_oc.lock().unwrap(), vec!["Hello OpenCode".to_owned()]);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "verifies idle timeout and all three IdleCompactionMode behaviors"
    )]
    #[tokio::test]
    async fn claude_compaction_modes_and_idle_timeout_enforced() {
        use opensecond_core::providers::{
            CompactionPolicy, DriverKind, InstanceId, ProviderRecord,
        };

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let cred_dir = dir.path().join("claude-cfg");
        std::fs::create_dir_all(&cred_dir).unwrap();
        std::fs::write(cred_dir.join(".credentials.json"), "{}").unwrap();

        let mk_claude = |id: &str, mode: IdleCompactionMode, timeout_m: u32| {
            let mut rec = ProviderRecord::new(InstanceId::new(id).unwrap(), DriverKind::Claude, id);
            rec.config_dir = Some(cred_dir.display().to_string());
            rec.compaction = Some(CompactionPolicy {
                idle_timeout_minutes: Some(timeout_m),
                auto_compact_window: Some(200_000),
                idle_compaction: Some(mode),
            });
            rec
        };

        let said = Arc::new(StdMutex::new(Vec::<String>::new()));
        let claude_engine = Arc::new(CaptureEngine {
            said: Arc::clone(&said),
        });
        let dummy = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let records = vec![
            mk_claude("c-ret", IdleCompactionMode::OnReturn, 1),
            mk_claude("c-cache", IdleCompactionMode::BeforeCacheExpires, 15),
            mk_claude("c-never", IdleCompactionMode::Never, 5),
        ];
        let sessions =
            make_test_sessions(dir.path(), records, claude_engine, dummy.clone(), dummy).await;

        // 1. Per-instance idle_timeout_minutes and idle_close enforcement.
        let s_ret = sessions
            .open(&obj(
                json!({ "cwd": work.display().to_string(), "account": "c-ret" }),
            ))
            .await
            .unwrap();
        let ret_id = s_ret["id"].as_str().unwrap().to_owned();
        let ret_row = sessions.session(&ret_id).await.unwrap();
        assert_eq!(
            sessions.idle_timeout(Some(&ret_row)),
            Duration::from_mins(1)
        );
        {
            let live = sessions.live(&ret_id);
            let mut l = live.lock().await;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.used_at = Instant::now().checked_sub(Duration::from_secs(70)).unwrap();
        }
        sessions.idle_close(&ret_id).await;
        assert!(sessions.live(&ret_id).lock().await.agent.is_none());

        // 2. OnReturn triggers /compact before delivering queued turn, then proceeds on result.
        let (tx_ret, rx_ret) = mpsc::unbounded_channel();
        let gen_ret = 99_u64;
        {
            let live = sessions.live(&ret_id);
            let mut l = live.lock().await;
            l.generation = gen_ret;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(360))
                    .unwrap(),
            );
            seed_claude_context(&mut l, 150_000);
        }
        tokio::spawn(listen(
            Arc::clone(&sessions),
            ret_id.clone(),
            gen_ret,
            rx_ret,
            "c-ret".to_owned(),
        ));
        sessions
            .send(&ret_id, "After return", "owner", None)
            .await
            .unwrap();
        assert_eq!(*said.lock().unwrap(), vec!["/compact".to_owned()]);
        tx_ret
            .send(AgentOutput::Message(
                json!({ "type": "result", "subtype": "success", "is_error": false, "result": "" }),
            ))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(
            *said.lock().unwrap(),
            vec!["/compact".to_owned(), "After return".to_owned()]
        );

        // 3. BeforeCacheExpires triggers proactive /compact once after 240s idle.
        said.lock().unwrap().clear();
        let s_cache = sessions
            .open(&obj(
                json!({ "cwd": work.display().to_string(), "account": "c-cache" }),
            ))
            .await
            .unwrap();
        let cache_id = s_cache["id"].as_str().unwrap().to_owned();
        {
            let live = sessions.live(&cache_id);
            let mut l = live.lock().await;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(250))
                    .unwrap(),
            );
            seed_claude_context(&mut l, 150_000);
            sessions.maybe_proactive_compact(&mut l).await;
            sessions.maybe_proactive_compact(&mut l).await;
        }
        assert_eq!(*said.lock().unwrap(), vec!["/compact".to_owned()]);

        // 4. Never mode disables both proactive and on-return auto compaction.
        said.lock().unwrap().clear();
        let s_never = sessions
            .open(&obj(
                json!({ "cwd": work.display().to_string(), "account": "c-never" }),
            ))
            .await
            .unwrap();
        let never_id = s_never["id"].as_str().unwrap().to_owned();
        {
            let live = sessions.live(&never_id);
            let mut l = live.lock().await;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(400))
                    .unwrap(),
            );
            seed_claude_context(&mut l, 150_000);
            sessions.maybe_proactive_compact(&mut l).await;
        }
        assert!(said.lock().unwrap().is_empty());
        sessions
            .send(&never_id, "Direct prompt", "owner", None)
            .await
            .unwrap();
        assert_eq!(*said.lock().unwrap(), vec!["Direct prompt".to_owned()]);
    }

    async fn drain_all_events(store: &Store) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(Some(row)) = store.first_outbox().await {
            if let Some(body) = row.body.as_deref()
                && let Ok(v) = serde_json::from_str::<Value>(body)
            {
                out.push(v);
            }
            drop(store.drop_outbox(row.id).await);
        }
        out
    }

    async fn drain_account_events(store: &Store) -> Vec<Value> {
        drain_all_events(store)
            .await
            .into_iter()
            .filter(|v| v.get("kind").and_then(Value::as_str) == Some(ev::ACCOUNT))
            .collect()
    }

    #[derive(Debug)]
    struct ScriptedPoolAgent {
        engine_word: String,
        init_session_id: String,
        error_on_say: Option<String>,
        tx: mpsc::UnboundedSender<AgentOutput>,
    }

    impl Control for ScriptedPoolAgent {
        fn say<'a>(
            &'a self,
            _text: &'a str,
        ) -> futures_util::future::BoxFuture<'a, Result<(), crate::engine::EngineError>> {
            Box::pin(async move {
                drop(self.tx.send(AgentOutput::Message(json!({
                    "type": "system",
                    "subtype": "init",
                    "engine": self.engine_word,
                    "session_id": self.init_session_id,
                    "resumed": false,
                }))));
                if let Some(err) = &self.error_on_say {
                    drop(self.tx.send(AgentOutput::Message(json!({
                        "type": "result",
                        "subtype": "error_during_execution",
                        "is_error": true,
                        "result": err,
                        "errors": [err],
                    }))));
                } else {
                    drop(self.tx.send(AgentOutput::Message(json!({
                        "type": "assistant",
                        "message": { "role": "assistant", "content": [{ "type": "text", "text": "Done on backup" }] }
                    }))));
                    drop(self.tx.send(AgentOutput::Message(json!({
                        "type": "result",
                        "subtype": "success",
                        "is_error": false,
                        "result": "Done on backup",
                    }))));
                }
                Ok(())
            })
        }

        fn request(
            &self,
            _control: Value,
            _within: Duration,
        ) -> futures_util::future::BoxFuture<'_, Result<Value, crate::engine::EngineError>>
        {
            Box::pin(async move { Ok(json!({})) })
        }

        fn interrupt(
            &self,
        ) -> futures_util::future::BoxFuture<'_, Result<(), crate::engine::EngineError>> {
            Box::pin(async move { Ok(()) })
        }

        fn answer<'a>(
            &'a self,
            _request_id: &'a str,
            _allow: Result<Value, String>,
        ) -> futures_util::future::BoxFuture<'a, Result<(), crate::engine::EngineError>> {
            Box::pin(async move { Ok(()) })
        }

        fn close(&self) -> futures_util::future::BoxFuture<'_, ()> {
            Box::pin(async move {})
        }
    }

    #[derive(Debug)]
    struct ScriptedPoolEngine {
        engine_word: String,
        init_session_id: String,
        launches: Arc<StdMutex<Vec<Launch>>>,
        errors_by_instance: StdMutex<HashMap<String, String>>,
    }

    impl Engine for ScriptedPoolEngine {
        fn start(
            &self,
            launch: &Launch,
        ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), crate::engine::EngineError>
        {
            self.launches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(launch.clone());
            let inst = launch.instance.clone().unwrap_or_default();
            let err = self
                .errors_by_instance
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&inst)
                .cloned();
            let (tx, rx) = mpsc::unbounded_channel();
            Ok((
                Agent::new(Arc::new(ScriptedPoolAgent {
                    engine_word: self.engine_word.clone(),
                    init_session_id: self.init_session_id.clone(),
                    error_on_say: err,
                    tx,
                })),
                rx,
            ))
        }
    }

    async fn wait_session_done(sessions: &Sessions, id: &str) -> session::Model {
        for _ in 0..200 {
            if let Some(s) = sessions.session(id).await
                && matches!(s.status.as_str(), "completed" | "failed" | "idle")
            {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        sessions.session(id).await.unwrap()
    }

    #[tokio::test]
    async fn codex_shadow_home_pool_failover_resumes_shared_thread_and_emits_structured_event() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let shared = dir.path().join("shared-codex");
        let sh1 = dir.path().join("shadow-1");
        let sh2 = dir.path().join("shadow-2");

        let mut cdx1 = ProviderRecord::new(
            InstanceId::new("cdx-1").unwrap(),
            DriverKind::Codex,
            "Codex Primary",
        );
        cdx1.codex_home = Some(shared.display().to_string());
        cdx1.shadow_home = Some(sh1.display().to_string());
        cdx1.order = Some(1);

        let mut cdx2 = ProviderRecord::new(
            InstanceId::new("cdx-2").unwrap(),
            DriverKind::Codex,
            "Codex Backup",
        );
        cdx2.codex_home = Some(shared.display().to_string());
        cdx2.shadow_home = Some(sh2.display().to_string());
        cdx2.order = Some(2);

        let family = continuation_family(&cdx1);
        let launches = Arc::new(StdMutex::default());
        let mut errs = HashMap::new();
        errs.insert("cdx-1".to_owned(), "usage limit reached".to_owned());
        let cdx_engine: Arc<dyn Engine> = Arc::new(ScriptedPoolEngine {
            engine_word: "codex".to_owned(),
            init_session_id: "thr-shared-1".to_owned(),
            launches: Arc::clone(&launches),
            errors_by_instance: StdMutex::new(errs),
        });
        let noop: Arc<dyn Engine> = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions = make_test_sessions(
            dir.path(),
            vec![cdx1, cdx2],
            Arc::clone(&noop),
            cdx_engine,
            noop,
        )
        .await;

        let opened = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "model": "gpt-5.4",
                "prompt": "Run checks",
                "meta": { "poolId": "pool-codex" }
            })))
            .await
            .unwrap();
        let sid = opened["id"].as_str().unwrap().to_owned();
        let done = wait_session_done(&sessions, &sid).await;
        assert_eq!(done.status, "completed");
        assert_eq!(done.account.as_deref(), Some("cdx-2"));
        assert!(sessions.accounts.is_limited("cdx-1"));
        assert!(shared.join("sessions").is_dir());

        let recorded_launches = launches.lock().unwrap().clone();
        assert_eq!(recorded_launches.len(), 2);
        assert_eq!(recorded_launches[0].instance.as_deref(), Some("cdx-1"));
        assert_eq!(recorded_launches[1].instance.as_deref(), Some("cdx-2"));
        assert_eq!(
            recorded_launches[1].session,
            SessionStart::Resume("thr-shared-1".to_owned())
        );

        let codex_home_of = |l: &Launch| {
            l.set_env
                .iter()
                .find(|(k, _)| k == "CODEX_HOME")
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            codex_home_of(&recorded_launches[0]),
            Some(sh1.display().to_string())
        );
        assert_eq!(
            codex_home_of(&recorded_launches[1]),
            Some(sh2.display().to_string())
        );

        let account_events = drain_account_events(&sessions.store).await;
        assert_eq!(account_events.len(), 1);
        let ev = &account_events[0];
        assert_eq!(ev["from"], "cdx-1");
        assert_eq!(ev["to"], "cdx-2");
        assert_eq!(ev["continuationFamily"], family);
        assert_eq!(ev["driver"], "codex");
        assert_eq!(ev["outcome"], ContinuationOutcome::ResumedShared.as_str());
        assert_eq!(ev["poolId"], "pool-codex");
        assert!(ev["detail"].as_str().unwrap().contains("cdx-2"));
    }

    #[tokio::test]
    async fn different_codex_home_instances_do_not_fail_over_and_emit_exhausted() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();

        let mut cdx_a = ProviderRecord::new(
            InstanceId::new("cdx-a").unwrap(),
            DriverKind::Codex,
            "Codex Home A",
        );
        cdx_a.codex_home = Some(dir.path().join("codex-a").display().to_string());
        cdx_a.order = Some(1);

        let mut cdx_b = ProviderRecord::new(
            InstanceId::new("cdx-b").unwrap(),
            DriverKind::Codex,
            "Codex Home B",
        );
        cdx_b.codex_home = Some(dir.path().join("codex-b").display().to_string());
        cdx_b.order = Some(2);

        let family_a = continuation_family(&cdx_a);
        assert_ne!(family_a, continuation_family(&cdx_b));

        let launches = Arc::new(StdMutex::default());
        let mut errs = HashMap::new();
        errs.insert("cdx-a".to_owned(), "rate_limit_exceeded".to_owned());
        let cdx_engine: Arc<dyn Engine> = Arc::new(ScriptedPoolEngine {
            engine_word: "codex".to_owned(),
            init_session_id: "thr-a-1".to_owned(),
            launches: Arc::clone(&launches),
            errors_by_instance: StdMutex::new(errs),
        });
        let noop: Arc<dyn Engine> = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions = make_test_sessions(
            dir.path(),
            vec![cdx_a, cdx_b],
            Arc::clone(&noop),
            cdx_engine,
            noop,
        )
        .await;

        let opened = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "account": "cdx-a",
                "model": "gpt-5.4",
                "prompt": "Run checks"
            })))
            .await
            .unwrap();
        let sid = opened["id"].as_str().unwrap().to_owned();
        let done = wait_session_done(&sessions, &sid).await;
        assert_eq!(done.status, "failed");
        assert!(done.resume_at.is_some());
        assert_eq!(done.account.as_deref(), Some("cdx-a"));
        assert_eq!(launches.lock().unwrap().len(), 1);

        let account_events = drain_account_events(&sessions.store).await;
        assert_eq!(account_events.len(), 1);
        let ev = &account_events[0];
        assert_eq!(ev["from"], "cdx-a");
        assert_eq!(ev["to"], Value::Null);
        assert_eq!(ev["continuationFamily"], family_a);
        assert_eq!(ev["driver"], "codex");
        assert_eq!(ev["outcome"], ContinuationOutcome::Exhausted.as_str());
        assert_eq!(ev["poolId"], "direct");
        assert!(ev["resumeAt"].is_string());
    }

    #[tokio::test]
    async fn opencode_rehome_and_settings_emit_structured_account_events() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();

        let mut oc1 = ProviderRecord::new(
            InstanceId::new("oc-1").unwrap(),
            DriverKind::OpenCode,
            "OpenCode 1",
        );
        oc1.server_url = Some("http://127.0.0.1:4096".to_owned());
        oc1.order = Some(1);

        let mut oc2 = ProviderRecord::new(
            InstanceId::new("oc-2").unwrap(),
            DriverKind::OpenCode,
            "OpenCode 2",
        );
        oc2.server_url = Some("http://127.0.0.1:4096".to_owned());
        oc2.order = Some(2);

        let family = continuation_family(&oc1);
        let launches = Arc::new(StdMutex::default());
        let oc_engine: Arc<dyn Engine> = Arc::new(ScriptedPoolEngine {
            engine_word: "opencode".to_owned(),
            init_session_id: "oc-sess-1".to_owned(),
            launches: Arc::clone(&launches),
            errors_by_instance: StdMutex::default(),
        });
        let noop: Arc<dyn Engine> = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions = make_test_sessions(
            dir.path(),
            vec![oc1, oc2],
            Arc::clone(&noop),
            noop,
            oc_engine,
        )
        .await;

        let opened = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "account": "oc-1",
                "prompt": "Turn 1"
            })))
            .await
            .unwrap();
        let sid = opened["id"].as_str().unwrap().to_owned();
        let done1 = wait_session_done(&sessions, &sid).await;
        assert_eq!(done1.status, "completed");

        // Cooldown on oc-1 triggers between-turn rehome to oc-2 on next send.
        sessions
            .accounts
            .mark_limited("oc-1", None, "rate limit")
            .await;
        sessions.send(&sid, "Turn 2", "owner", None).await.unwrap();
        let done2 = {
            let mut latest = sessions.session(&sid).await.unwrap();
            for _ in 0..200 {
                if latest.account.as_deref() == Some("oc-2")
                    && matches!(latest.status.as_str(), "completed" | "failed" | "idle")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
                latest = sessions.session(&sid).await.unwrap();
            }
            latest
        };
        assert_eq!(done2.status, "completed");
        assert_eq!(done2.account.as_deref(), Some("oc-2"));

        let events_after_rehome = drain_account_events(&sessions.store).await;
        assert_eq!(events_after_rehome.len(), 1);
        assert_eq!(events_after_rehome[0]["from"], "oc-1");
        assert_eq!(events_after_rehome[0]["to"], "oc-2");
        assert_eq!(events_after_rehome[0]["driver"], "opencode");
        assert_eq!(events_after_rehome[0]["continuationFamily"], family);
        assert_eq!(
            events_after_rehome[0]["outcome"],
            ContinuationOutcome::ResumedShared.as_str()
        );
        assert_eq!(events_after_rehome[0]["poolId"], "direct");

        // Settings switch back to oc-1 (after cooldown cleared) with startAfresh -> ManualReset.
        sessions.accounts.clear_limit("oc-1").await;
        sessions
            .settings(
                &sid,
                &obj(json!({ "account": "oc-1", "startAfresh": true })),
            )
            .await
            .unwrap();
        let events_after_settings = drain_account_events(&sessions.store).await;
        assert_eq!(events_after_settings.len(), 1);
        assert_eq!(events_after_settings[0]["from"], "oc-2");
        assert_eq!(events_after_settings[0]["to"], "oc-1");
        assert_eq!(
            events_after_settings[0]["outcome"],
            ContinuationOutcome::ManualReset.as_str()
        );
    }

    fn test_directive(
        id: &str,
        instance_id: &str,
        driver: DriverKindDto,
        model: &str,
        strict: bool,
    ) -> ComputeDirectiveDto {
        use opensecond_api::compute::{
            ActorKindDto, ComputeTargetDto, CostClassDto, SwarmBudgetDto, SwarmModeDto,
            WorkerProfileDto,
        };
        ComputeDirectiveDto {
            directive_id: id.to_owned(),
            space_id: 1,
            actor: ActorKindDto::TaskWorker {
                profile: WorkerProfileDto::Coding,
                task_id: 42,
            },
            target: ComputeTargetDto {
                device: "runner".to_owned(),
                instance_id: instance_id.to_owned(),
                driver,
                continuation_family: match driver {
                    DriverKindDto::Codex => "codex:~/.codex".to_owned(),
                    DriverKindDto::OpenCode => "opencode:local".to_owned(),
                    DriverKindDto::Acp => "acp:server-acp".to_owned(),
                    _ => "claude".to_owned(),
                },
                model: model.to_owned(),
                options: std::collections::BTreeMap::default(),
                cost_class: CostClassDto::IncludedQuota,
                supports_native_swarm: matches!(driver, DriverKindDto::Claude),
                supports_guarded_gate: true,
            },
            fence_token: Some(7),
            swarm_budget: Some(SwarmBudgetDto {
                mode: SwarmModeDto::NativeSwarm {
                    max_parallel: 3,
                    token_budget: 900_000,
                    allow_subagent_model_downgrade: true,
                },
                requires_owner_approval: false,
            }),
            handoff: None,
            strict_directive: strict,
        }
    }

    #[tokio::test]
    async fn strict_compute_directive_launches_exact_target_with_env_vars_and_handoff() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let handoff_wt = dir.path().join("preserved-wt");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&handoff_wt).unwrap();

        let mut cdx = ProviderRecord::new(
            InstanceId::new("cdx-primary").unwrap(),
            DriverKind::Codex,
            "Codex Primary",
        );
        cdx.codex_home = Some(dir.path().join("codex-home").display().to_string());

        let launches = Arc::new(StdMutex::default());
        let cdx_engine: Arc<dyn Engine> = Arc::new(ScriptedPoolEngine {
            engine_word: "codex".to_owned(),
            init_session_id: "thr-dir-1".to_owned(),
            launches: Arc::clone(&launches),
            errors_by_instance: StdMutex::default(),
        });
        let noop: Arc<dyn Engine> = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions =
            make_test_sessions(dir.path(), vec![cdx], Arc::clone(&noop), cdx_engine, noop).await;

        let mut directive = test_directive(
            "dir-strict-1",
            "cdx-primary",
            DriverKindDto::Codex,
            "gpt-5.4",
            true,
        );
        directive.handoff = Some(opensecond_api::compute::HandoffPayloadDto {
            worktree_path: Some(handoff_wt.display().to_string()),
            branch: Some("fix/handoff-branch".to_owned()),
            user_turn_envelope: "[Handoff]\nContinue from preserved worktree.".to_owned(),
            from_target: Some(("runner".to_owned(), "acct-1".to_owned())),
            to_target: Some(("runner".to_owned(), "cdx-primary".to_owned())),
        });

        let opened = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "computeDirective": directive
            })))
            .await
            .unwrap();
        let sid = opened["id"].as_str().unwrap().to_owned();
        let done = wait_session_done(&sessions, &sid).await;
        assert_eq!(done.status, "completed");
        assert_eq!(
            done.worktree.as_deref(),
            Some(handoff_wt.to_string_lossy().as_ref())
        );
        assert_eq!(done.branch.as_deref(), Some("fix/handoff-branch"));

        let recorded = launches.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].cwd, handoff_wt);
        assert_eq!(recorded[0].instance.as_deref(), Some("cdx-primary"));
        assert_eq!(recorded[0].model.as_deref(), Some("gpt-5.4"));
        let env_val = |key: &str| {
            recorded[0]
                .set_env
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            env_val("OPENSECOND_DIRECTIVE_ID").as_deref(),
            Some("dir-strict-1")
        );
        assert_eq!(env_val("OPENSECOND_FENCE_TOKEN").as_deref(), Some("7"));
        assert_eq!(
            env_val("OPENSECOND_SWARM_MODE").as_deref(),
            Some("native_swarm")
        );
        assert_eq!(
            env_val("OPENSECOND_SWARM_MAX_PARALLEL").as_deref(),
            Some("3")
        );
        assert_eq!(
            env_val("OPENSECOND_SWARM_TOKEN_BUDGET").as_deref(),
            Some("900000")
        );
    }

    #[tokio::test]
    async fn strict_directive_skips_rehome_and_emits_quota_hit_without_local_failover() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git_ok = |args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(&repo)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git_ok(&["init", "-q", "-b", "feature/handoff"]);
        git_ok(&["config", "user.name", "T"]);
        git_ok(&["config", "user.email", "t@example.com"]);
        git_ok(&["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join("file.txt"), "v1\n").unwrap();
        git_ok(&["add", "."]);
        git_ok(&["commit", "-q", "-m", "init"]);
        std::fs::write(repo.join("file.txt"), "v2 dirty\n").unwrap();

        let mut oc1 = ProviderRecord::new(
            InstanceId::new("oc-1").unwrap(),
            DriverKind::OpenCode,
            "OpenCode 1",
        );
        oc1.server_url = Some("http://127.0.0.1:4096".to_owned());
        let mut oc2 = ProviderRecord::new(
            InstanceId::new("oc-2").unwrap(),
            DriverKind::OpenCode,
            "OpenCode 2",
        );
        oc2.server_url = Some("http://127.0.0.1:4096".to_owned());

        let launches = Arc::new(StdMutex::default());
        let mut errs = HashMap::new();
        errs.insert("oc-1".to_owned(), "rate_limit_exceeded".to_owned());
        let oc_engine: Arc<dyn Engine> = Arc::new(ScriptedPoolEngine {
            engine_word: "opencode".to_owned(),
            init_session_id: "oc-sess-1".to_owned(),
            launches: Arc::clone(&launches),
            errors_by_instance: StdMutex::new(errs),
        });
        let noop: Arc<dyn Engine> = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions = make_test_sessions(
            dir.path(),
            vec![oc1, oc2],
            Arc::clone(&noop),
            noop,
            oc_engine,
        )
        .await;

        let directive = test_directive(
            "dir-quota-1",
            "oc-1",
            DriverKindDto::OpenCode,
            "opencode/default",
            true,
        );
        let opened = sessions
            .open(&obj(json!({
                "cwd": repo.display().to_string(),
                "prompt": "Make changes",
                "computeDirective": directive
            })))
            .await
            .unwrap();
        let sid = opened["id"].as_str().unwrap().to_owned();
        let done = wait_session_done(&sessions, &sid).await;
        assert_eq!(done.status, "failed");
        assert_eq!(done.account.as_deref(), Some("oc-1"));
        assert_eq!(
            launches.lock().unwrap().len(),
            1,
            "no local failover launch"
        );

        let all_events = drain_all_events(&sessions.store).await;
        let quota_events: Vec<&Value> = all_events
            .iter()
            .filter(|v| v.get("kind").and_then(Value::as_str) == Some(ev::QUOTA_HIT))
            .collect();
        let account_events: Vec<&Value> = all_events
            .iter()
            .filter(|v| v.get("kind").and_then(Value::as_str) == Some(ev::ACCOUNT))
            .collect();
        assert_eq!(quota_events.len(), 1);
        assert_eq!(quota_events[0]["directiveId"], "dir-quota-1");
        assert_eq!(quota_events[0]["target"]["instanceId"], "oc-1");
        assert_eq!(quota_events[0]["worktree"]["branch"], "feature/handoff");
        assert!(
            quota_events[0]["worktree"]["unstagedDiffStat"]
                .as_str()
                .unwrap()
                .contains("file.txt")
        );
        assert_eq!(account_events, Vec::<&Value>::new());
    }

    #[tokio::test]
    async fn send_with_directive_switches_engines_and_updates_session_target() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();

        let mut cdx = ProviderRecord::new(
            InstanceId::new("cdx-1").unwrap(),
            DriverKind::Codex,
            "Codex 1",
        );
        cdx.codex_home = Some(dir.path().join("cdx").display().to_string());
        let mut oc = ProviderRecord::new(
            InstanceId::new("oc-1").unwrap(),
            DriverKind::OpenCode,
            "OpenCode 1",
        );
        oc.server_url = Some("http://127.0.0.1:4096".to_owned());

        let launches = Arc::new(StdMutex::default());
        let cdx_engine: Arc<dyn Engine> = Arc::new(ScriptedPoolEngine {
            engine_word: "codex".to_owned(),
            init_session_id: "thr-1".to_owned(),
            launches: Arc::clone(&launches),
            errors_by_instance: StdMutex::default(),
        });
        let oc_engine: Arc<dyn Engine> = Arc::new(ScriptedPoolEngine {
            engine_word: "opencode".to_owned(),
            init_session_id: "oc-1-sess".to_owned(),
            launches: Arc::clone(&launches),
            errors_by_instance: StdMutex::default(),
        });
        let noop: Arc<dyn Engine> = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions =
            make_test_sessions(dir.path(), vec![cdx, oc], noop, cdx_engine, oc_engine).await;

        let dir1 = test_directive("dir-1", "cdx-1", DriverKindDto::Codex, "gpt-5.4", true);
        let opened = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "prompt": "Turn 1",
                "computeDirective": dir1
            })))
            .await
            .unwrap();
        let sid = opened["id"].as_str().unwrap().to_owned();
        let done1 = wait_session_done(&sessions, &sid).await;
        assert_eq!(done1.status, "completed");

        let dir2 = test_directive(
            "dir-2",
            "oc-1",
            DriverKindDto::OpenCode,
            "opencode/default",
            true,
        );
        sessions
            .send_with_directive(&sid, "Turn 2", "assistant", None, None, None, Some(&dir2))
            .await
            .unwrap();
        let done2 = {
            let mut latest = sessions.session(&sid).await.unwrap();
            for _ in 0..200 {
                if latest.account.as_deref() == Some("oc-1")
                    && latest.seq >= 2
                    && matches!(latest.status.as_str(), "completed" | "failed" | "idle")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
                latest = sessions.session(&sid).await.unwrap();
            }
            latest
        };
        assert_eq!(done2.account.as_deref(), Some("oc-1"));
        assert_eq!(done2.model.as_deref(), Some("opencode/default"));
        let recorded = launches.lock().unwrap().clone();
        assert!(
            recorded
                .iter()
                .any(|l| l.instance.as_deref() == Some("cdx-1"))
        );
        assert!(
            recorded
                .iter()
                .any(|l| l.instance.as_deref() == Some("oc-1"))
        );
    }

    fn seed_acp_context(l: &mut Live, used_tokens: u64) {
        l.context.on_context_usage(
            &json!({
                "used": used_tokens,
                "size": 1_000_000,
                "model": "gemini-4-neon-medium",
            }),
            "2026-01-01T00:00:00Z",
        );
    }

    #[derive(Debug)]
    struct ReconfigAgent {
        engine_word: String,
        init_id: String,
        said: Arc<StdMutex<Vec<String>>>,
        reconfigures: Arc<StdMutex<Vec<LiveReconfigure>>>,
        closed: Arc<std::sync::atomic::AtomicUsize>,
        fail_next_model: Arc<AtomicBool>,
        hold_turns: Arc<AtomicBool>,
        tx: StdMutex<Option<mpsc::UnboundedSender<AgentOutput>>>,
    }

    impl Control for ReconfigAgent {
        fn say<'a>(
            &'a self,
            text: &'a str,
        ) -> futures_util::future::BoxFuture<'a, Result<(), crate::engine::EngineError>> {
            self.said
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(text.to_owned());
            let hold = self.hold_turns.load(Ordering::Relaxed);
            let tx = self
                .tx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let engine_word = self.engine_word.clone();
            let init_id = self.init_id.clone();
            Box::pin(async move {
                if let Some(tx) = tx {
                    drop(tx.send(AgentOutput::Message(json!({
                        "type": "system",
                        "subtype": "init",
                        "engine": engine_word,
                        "session_id": init_id,
                        "resumed": false,
                    }))));
                    if !hold {
                        drop(tx.send(AgentOutput::Message(json!({
                            "type": "result",
                            "subtype": "success",
                            "is_error": false,
                            "result": "ok",
                        }))));
                    }
                }
                Ok(())
            })
        }

        fn request(
            &self,
            _request: Value,
            _within: Duration,
        ) -> futures_util::future::BoxFuture<'_, Result<Value, crate::engine::EngineError>>
        {
            Box::pin(async move { Ok(json!({})) })
        }

        fn interrupt(
            &self,
        ) -> futures_util::future::BoxFuture<'_, Result<(), crate::engine::EngineError>> {
            Box::pin(async move { Ok(()) })
        }

        fn answer<'a>(
            &'a self,
            _request_id: &'a str,
            _allow: Result<Value, String>,
        ) -> futures_util::future::BoxFuture<'a, Result<(), crate::engine::EngineError>> {
            Box::pin(async move { Ok(()) })
        }

        fn reconfigure(
            &self,
            change: LiveReconfigure,
        ) -> futures_util::future::BoxFuture<
            '_,
            Result<ReconfigureResult, crate::engine::EngineError>,
        > {
            self.reconfigures
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(change.clone());
            let fail = matches!(change, LiveReconfigure::Model { .. })
                && self.fail_next_model.swap(false, Ordering::Relaxed);
            Box::pin(async move {
                if self.engine_word != "acp" {
                    return Ok(ReconfigureResult::RestartRequired);
                }
                if fail {
                    return Err(crate::engine::EngineError::Refused {
                        subtype: "session/set_model".to_owned(),
                        why: "unsupported".to_owned(),
                    });
                }
                let model = match change {
                    LiveReconfigure::Model { model, effort } => Some(
                        effort
                            .as_deref()
                            .map_or(model.clone(), |e| format!("{model}-{e}")),
                    ),
                    LiveReconfigure::Permission(_) => None,
                };
                Ok(ReconfigureResult::Applied { model })
            })
        }

        fn close(&self) -> futures_util::future::BoxFuture<'_, ()> {
            self.closed.fetch_add(1, Ordering::Relaxed);
            *self
                .tx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            Box::pin(async move {})
        }
    }

    #[derive(Debug)]
    struct ReconfigEngine {
        engine_word: String,
        init_id: String,
        launches: Arc<StdMutex<Vec<Launch>>>,
        said: Arc<StdMutex<Vec<String>>>,
        reconfigures: Arc<StdMutex<Vec<LiveReconfigure>>>,
        closed: Arc<std::sync::atomic::AtomicUsize>,
        fail_next_model: Arc<AtomicBool>,
        hold_turns: Arc<AtomicBool>,
        last_tx: Arc<StdMutex<Option<mpsc::UnboundedSender<AgentOutput>>>>,
    }

    impl Engine for ReconfigEngine {
        fn start(
            &self,
            launch: &Launch,
        ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), crate::engine::EngineError>
        {
            self.launches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(launch.clone());
            let (tx, rx) = mpsc::unbounded_channel();
            *self
                .last_tx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx.clone());
            Ok((
                Agent::new(Arc::new(ReconfigAgent {
                    engine_word: self.engine_word.clone(),
                    init_id: self.init_id.clone(),
                    said: Arc::clone(&self.said),
                    reconfigures: Arc::clone(&self.reconfigures),
                    closed: Arc::clone(&self.closed),
                    fail_next_model: Arc::clone(&self.fail_next_model),
                    hold_turns: Arc::clone(&self.hold_turns),
                    tx: StdMutex::new(Some(tx)),
                })),
                rx,
            ))
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "verifies ACP default/proactive/never compaction and Codex skip in one setup"
    )]
    #[tokio::test]
    async fn acp_compaction_on_return_proactive_and_codex_skipped() {
        use opensecond_core::providers::{
            CompactionPolicy, DriverKind, InstanceId, ProviderRecord,
        };

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();

        let mk_acp = |id: &str, model: &str, compaction: Option<CompactionPolicy>| {
            let mut rec = ProviderRecord::new(InstanceId::new(id).unwrap(), DriverKind::Acp, id);
            rec.acp_models = vec![model.to_owned()];
            rec.compaction = compaction;
            rec
        };
        let mut codex = ProviderRecord::new(
            InstanceId::new("cdx-skip").unwrap(),
            DriverKind::Codex,
            "Codex Skip",
        );
        codex.acp_models = vec!["gpt-5.4".to_owned()];

        let said = Arc::new(StdMutex::new(Vec::<String>::new()));
        let acp_engine = Arc::new(CaptureEngine {
            said: Arc::clone(&said),
        });
        let dummy = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let records = vec![
            mk_acp("acp-default", "gemini-4-neon", None),
            mk_acp(
                "acp-cache",
                "gemini-helium",
                Some(CompactionPolicy {
                    idle_timeout_minutes: Some(15),
                    auto_compact_window: Some(450_000),
                    idle_compaction: Some(IdleCompactionMode::BeforeCacheExpires),
                }),
            ),
            mk_acp(
                "acp-never",
                "gemini-never",
                Some(CompactionPolicy {
                    idle_compaction: Some(IdleCompactionMode::Never),
                    ..CompactionPolicy::default()
                }),
            ),
            codex,
        ];
        let sessions = make_test_sessions_with_acp(
            dir.path(),
            records,
            dummy.clone(),
            Some(acp_engine),
            dummy.clone(),
            dummy,
        )
        .await;

        // 1. Default ACP policy is proactive idle (BeforeCacheExpires): returning at 51% (230K)
        // does not stall synchronously; >= 90% (410K) triggers the emergency hard-ceiling guard;
        // idle past 240s at 230K triggers proactive idle /compact once.
        let s_def = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "account": "acp-default",
                "model": "gemini-4-neon",
            })))
            .await
            .unwrap();
        let def_id = s_def["id"].as_str().unwrap().to_owned();
        let (tx_def, rx_def) = mpsc::unbounded_channel();
        let gen_def = 42_u64;
        {
            let live = sessions.live(&def_id);
            let mut l = live.lock().await;
            l.generation = gen_def;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(360))
                    .unwrap(),
            );
            seed_acp_context(&mut l, 230_000);
        }
        tokio::spawn(listen(
            Arc::clone(&sessions),
            def_id.clone(),
            gen_def,
            rx_def,
            "acp-default".to_owned(),
        ));
        sessions
            .send(&def_id, "After return ACP", "owner", None)
            .await
            .unwrap();
        assert_eq!(*said.lock().unwrap(), vec!["After return ACP".to_owned()]);
        tx_def
            .send(AgentOutput::Message(
                json!({ "type": "result", "subtype": "success", "is_error": false, "result": "ok" }),
            ))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;

        said.lock().unwrap().clear();
        {
            let live = sessions.live(&def_id);
            let mut l = live.lock().await;
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(360))
                    .unwrap(),
            );
            seed_acp_context(&mut l, 410_000);
        }
        sessions
            .send(&def_id, "Emergency ceiling ACP", "owner", None)
            .await
            .unwrap();
        assert_eq!(*said.lock().unwrap(), vec!["/compact".to_owned()]);
        tx_def
            .send(AgentOutput::Message(
                json!({ "type": "result", "subtype": "success", "is_error": false, "result": "" }),
            ))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(
            *said.lock().unwrap(),
            vec!["/compact".to_owned(), "Emergency ceiling ACP".to_owned()]
        );

        said.lock().unwrap().clear();
        {
            let live = sessions.live(&def_id);
            let mut l = live.lock().await;
            l.turn = None;
            l.compacting = false;
            l.compacted_while_idle = false;
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(250))
                    .unwrap(),
            );
            seed_acp_context(&mut l, 230_000);
            sessions.maybe_proactive_compact(&mut l).await;
            sessions.maybe_proactive_compact(&mut l).await;
        }
        assert_eq!(*said.lock().unwrap(), vec!["/compact".to_owned()]);

        // 2. ACP BeforeCacheExpires fires proactive /compact once after 240s at >= 225K.
        said.lock().unwrap().clear();
        let s_cache = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "account": "acp-cache",
                "model": "gemini-helium",
            })))
            .await
            .unwrap();
        let cache_id = s_cache["id"].as_str().unwrap().to_owned();
        {
            let live = sessions.live(&cache_id);
            let mut l = live.lock().await;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(250))
                    .unwrap(),
            );
            seed_acp_context(&mut l, 230_000);
            sessions.maybe_proactive_compact(&mut l).await;
            sessions.maybe_proactive_compact(&mut l).await;
        }
        assert_eq!(*said.lock().unwrap(), vec!["/compact".to_owned()]);

        // 3. ACP Never disables both proactive and on-return compaction.
        said.lock().unwrap().clear();
        let s_never = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "account": "acp-never",
                "model": "gemini-never",
            })))
            .await
            .unwrap();
        let never_id = s_never["id"].as_str().unwrap().to_owned();
        {
            let live = sessions.live(&never_id);
            let mut l = live.lock().await;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(400))
                    .unwrap(),
            );
            seed_acp_context(&mut l, 300_000);
            sessions.maybe_proactive_compact(&mut l).await;
        }
        assert!(said.lock().unwrap().is_empty());
        sessions
            .send(&never_id, "Direct ACP", "owner", None)
            .await
            .unwrap();
        assert_eq!(*said.lock().unwrap(), vec!["Direct ACP".to_owned()]);

        // 4. Codex skips both proactive and on-return compaction.
        said.lock().unwrap().clear();
        let s_cdx = sessions
            .open(&obj(json!({
                "cwd": work.display().to_string(),
                "account": "cdx-skip",
                "model": "gpt-5.4",
            })))
            .await
            .unwrap();
        let cdx_id = s_cdx["id"].as_str().unwrap().to_owned();
        {
            let live = sessions.live(&cdx_id);
            let mut l = live.lock().await;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.last_turn_ended_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_secs(400))
                    .unwrap(),
            );
            seed_acp_context(&mut l, 300_000);
            sessions.maybe_proactive_compact(&mut l).await;
        }
        assert!(said.lock().unwrap().is_empty());
        sessions
            .send(&cdx_id, "Direct Codex", "owner", None)
            .await
            .unwrap();
        assert_eq!(*said.lock().unwrap(), vec!["Direct Codex".to_owned()]);
    }

    #[tokio::test]
    async fn finish_turn_emits_last_and_context_on_end_step_and_turn_finished() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let dummy = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions =
            make_test_sessions(dir.path(), Vec::new(), dummy.clone(), dummy.clone(), dummy).await;
        let id = "s-end-meta".to_owned();
        sessions
            .store
            .add_session(session::Model {
                id: id.clone(),
                title: Some("End meta test".to_owned()),
                cwd: work.display().to_string(),
                project: None,
                model: None,
                effort: None,
                account: None,
                claude: None,
                materialized: 0,
                status: "running".to_owned(),
                worktree: None,
                branch: None,
                meta: None,
                seq: 1,
                resume_at: None,
                created: Some(now()),
                updated: Some(now()),
                background: 0,
                origin: None,
            })
            .await
            .unwrap();
        let turn_id = {
            let live = sessions.live(&id);
            let mut l = live.lock().await;
            let t = turn::Model {
                id: format!("{id}:1"),
                session: id.clone(),
                n: 1,
                prompt: Some("hi".to_owned()),
                by: Some("owner".to_owned()),
                requested: Some(now()),
                started: Some(now()),
                ended: None,
                outcome: None,
                last: None,
                accounts: None,
            };
            sessions.store.add_turn(t.clone()).await.unwrap();
            l.set_turn(Some(t.id.clone()));
            seed_acp_context(&mut l, 42_000);
            sessions.finish_turn(&mut l, "completed", "All done").await;
            t.id
        };
        let events = drain_all_events(&sessions.store).await;
        let finished = events
            .iter()
            .find(|e| e.get("kind").and_then(Value::as_str) == Some(ev::TURN_FINISHED))
            .expect("turn_finished event");
        assert_eq!(finished["context"]["usedTokens"], 42_000);
        let stored_events = sessions.store.events_after(&id, 0, 50).await.unwrap();
        let end_step = stored_events
            .iter()
            .rev()
            .find(|e| {
                e.kind.as_deref() == Some("end") && e.turn.as_deref() == Some(turn_id.as_str())
            })
            .expect("end transcript step");
        let payload: Value = serde_json::from_str(end_step.data.as_deref().unwrap()).unwrap();
        assert_eq!(payload["last"], "All done");
        assert_eq!(payload["context"]["usedTokens"], 42_000);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "verifies ACP in-place model/permission, fallback, deferral, token restart, and Claude restart"
    )]
    #[tokio::test]
    async fn acp_settings_and_permission_reconfigure_in_place_fallback_and_claude_restart() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let cred_dir = dir.path().join("claude-cfg");
        std::fs::create_dir_all(&cred_dir).unwrap();
        std::fs::write(cred_dir.join(".credentials.json"), "{}").unwrap();

        let mut claude_rec = ProviderRecord::new(
            InstanceId::new("c-1").unwrap(),
            DriverKind::Claude,
            "Claude 1",
        );
        claude_rec.config_dir = Some(cred_dir.display().to_string());
        let mut acp_rec =
            ProviderRecord::new(InstanceId::new("acp-1").unwrap(), DriverKind::Acp, "ACP 1");
        acp_rec.acp_models = vec!["gemini-helium".to_owned(), "gemini-4-neon".to_owned()];

        let acp_launches = Arc::new(StdMutex::default());
        let acp_said = Arc::new(StdMutex::default());
        let acp_reconfigs = Arc::new(StdMutex::default());
        let acp_closed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let acp_fail_next = Arc::new(AtomicBool::new(false));
        let acp_hold = Arc::new(AtomicBool::new(false));
        let acp_last_tx = Arc::new(StdMutex::new(None));
        let acp_engine = Arc::new(ReconfigEngine {
            engine_word: "acp".to_owned(),
            init_id: "acp-sess-1".to_owned(),
            launches: Arc::clone(&acp_launches),
            said: Arc::clone(&acp_said),
            reconfigures: Arc::clone(&acp_reconfigs),
            closed: Arc::clone(&acp_closed),
            fail_next_model: Arc::clone(&acp_fail_next),
            hold_turns: Arc::clone(&acp_hold),
            last_tx: Arc::clone(&acp_last_tx),
        });

        let claude_launches = Arc::new(StdMutex::default());
        let claude_closed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let claude_engine = Arc::new(ReconfigEngine {
            engine_word: "claude".to_owned(),
            init_id: "claude-sess-1".to_owned(),
            launches: Arc::clone(&claude_launches),
            said: Arc::default(),
            reconfigures: Arc::default(),
            closed: Arc::clone(&claude_closed),
            fail_next_model: Arc::new(AtomicBool::new(false)),
            hold_turns: Arc::new(AtomicBool::new(false)),
            last_tx: Arc::new(StdMutex::new(None)),
        });
        let dummy = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions = make_test_sessions_with_acp(
            dir.path(),
            vec![claude_rec, acp_rec],
            claude_engine,
            Some(acp_engine),
            dummy.clone(),
            dummy,
        )
        .await;

        let mcp = json!({
            "opensecond": {
                "type": "http",
                "url": "http://127.0.0.1:18990/mcp/room",
                "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
            }
        });
        let opened_acp = sessions
            .open(&obj(json!({
                "kind": "room",
                "cwd": work.display().to_string(),
                "model": "gemini-helium",
                "effort": "low",
                "mcp": mcp,
                "token": "tok-acp-1",
                "permission": "ask",
                "prompt": "Turn 1"
            })))
            .await
            .unwrap();
        let acp_id = opened_acp["id"].as_str().unwrap().to_owned();
        wait_session_done(&sessions, &acp_id).await;
        assert_eq!(acp_launches.lock().unwrap().len(), 1);

        // Idle model/effort switch updates in-place with 0 respawns.
        sessions
            .settings(
                &acp_id,
                &obj(json!({ "model": "gemini-4-neon", "effort": "medium" })),
            )
            .await
            .unwrap();
        assert_eq!(acp_launches.lock().unwrap().len(), 1);
        assert_eq!(acp_closed.load(Ordering::Relaxed), 0);
        assert_eq!(
            *acp_reconfigs.lock().unwrap(),
            vec![LiveReconfigure::Model {
                model: "gemini-4-neon".to_owned(),
                effort: Some("medium".to_owned()),
            }]
        );

        // Permission toggles ask -> dontAsk -> None -> ask update in-memory with 0 respawns.
        for (perm, expected_mode, expected_ask) in [
            (Some("dontAsk"), Some("dontAsk"), false),
            (None, None, false),
            (Some("ask"), Some("ask"), true),
        ] {
            sessions
                .send_with(&acp_id, "Perm step", "wake", None, Some("tok-acp-1"), perm)
                .await
                .unwrap();
            wait_session_done(&sessions, &acp_id).await;
            assert_eq!(acp_launches.lock().unwrap().len(), 1);
            assert_eq!(acp_closed.load(Ordering::Relaxed), 0);
            assert_eq!(
                acp_reconfigs.lock().unwrap().last(),
                Some(&LiveReconfigure::Permission(PermissionPolicy {
                    mode: expected_mode.map(str::to_owned),
                    ask_runner: expected_ask,
                }))
            );
        }

        // Mid-turn model + permission changes defer until the running turn finishes (0 respawns).
        acp_reconfigs.lock().unwrap().clear();
        acp_hold.store(true, Ordering::Relaxed);
        sessions
            .send_with(
                &acp_id,
                "Held turn",
                "owner",
                None,
                Some("tok-acp-1"),
                Some("ask"),
            )
            .await
            .unwrap();
        for _ in 0..50 {
            if sessions.live(&acp_id).lock().await.turn.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        sessions
            .settings(
                &acp_id,
                &obj(json!({ "model": "gemini-helium", "effort": "low" })),
            )
            .await
            .unwrap();
        sessions
            .send_with(
                &acp_id,
                "After deferred",
                "wake",
                None,
                Some("tok-acp-1"),
                Some("dontAsk"),
            )
            .await
            .unwrap();
        assert!(acp_reconfigs.lock().unwrap().is_empty());
        assert_eq!(acp_closed.load(Ordering::Relaxed), 0);
        acp_hold.store(false, Ordering::Relaxed);
        let held_tx = acp_last_tx.lock().unwrap().clone().unwrap();
        held_tx
            .send(AgentOutput::Message(json!({
                "type": "result",
                "subtype": "success",
                "is_error": false,
                "result": "held-done",
            })))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(acp_launches.lock().unwrap().len(), 1);
        assert_eq!(acp_closed.load(Ordering::Relaxed), 0);
        assert_eq!(
            *acp_reconfigs.lock().unwrap(),
            vec![
                LiveReconfigure::Model {
                    model: "gemini-helium".to_owned(),
                    effort: Some("low".to_owned()),
                },
                LiveReconfigure::Permission(PermissionPolicy {
                    mode: Some("dontAsk".to_owned()),
                    ask_runner: false,
                }),
            ]
        );

        // Room token rotation restarts the ACP process.
        sessions
            .send_with(
                &acp_id,
                "New token",
                "wake",
                None,
                Some("tok-acp-2"),
                Some("dontAsk"),
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(acp_closed.load(Ordering::Relaxed), 1);
        assert_eq!(acp_launches.lock().unwrap().len(), 2);

        // Failed session/set_model falls back cleanly to closing and respawning on next turn.
        acp_fail_next.store(true, Ordering::Relaxed);
        sessions
            .settings(&acp_id, &obj(json!({ "model": "gemini-4-neon" })))
            .await
            .unwrap();
        assert_eq!(acp_closed.load(Ordering::Relaxed), 2);
        sessions
            .send(&acp_id, "After fallback", "owner", None)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(acp_launches.lock().unwrap().len(), 3);

        // Claude keeps restart strategy for both settings and room permission toggle.
        let opened_claude = sessions
            .open(&obj(json!({
                "kind": "room",
                "cwd": work.display().to_string(),
                "account": "c-1",
                "model": "sonnet",
                "mcp": mcp,
                "token": "tok-claude-1",
                "permission": "ask",
                "prompt": "Claude turn 1"
            })))
            .await
            .unwrap();
        let claude_id = opened_claude["id"].as_str().unwrap().to_owned();
        wait_session_done(&sessions, &claude_id).await;
        assert_eq!(claude_launches.lock().unwrap().len(), 1);

        sessions
            .settings(&claude_id, &obj(json!({ "effort": "high" })))
            .await
            .unwrap();
        assert_eq!(claude_closed.load(Ordering::Relaxed), 1);
        sessions
            .send(&claude_id, "Claude turn 2", "owner", None)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(claude_launches.lock().unwrap().len(), 2);

        sessions
            .send_with(
                &claude_id,
                "Claude turn 3",
                "wake",
                None,
                Some("tok-claude-1"),
                Some("dontAsk"),
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(claude_closed.load(Ordering::Relaxed), 2);
        assert_eq!(claude_launches.lock().unwrap().len(), 3);
        let third_launch = claude_launches.lock().unwrap()[2].clone();
        assert_eq!(third_launch.permission_mode.as_deref(), Some("dontAsk"));
        assert!(!third_launch.ask_runner);
    }

    #[tokio::test]
    async fn default_runner_idle_timeout_is_unified_at_30_minutes() {
        use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord};

        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let cred_dir = dir.path().join("claude-cfg");
        std::fs::create_dir_all(&cred_dir).unwrap();
        std::fs::write(cred_dir.join(".credentials.json"), "{}").unwrap();

        let mut rec = ProviderRecord::new(
            InstanceId::new("c-default").unwrap(),
            DriverKind::Claude,
            "c-default",
        );
        rec.config_dir = Some(cred_dir.display().to_string());

        let said = Arc::new(StdMutex::new(Vec::<String>::new()));
        let claude_engine = Arc::new(CaptureEngine {
            said: Arc::clone(&said),
        });
        let dummy = Arc::new(CaptureEngine {
            said: Arc::default(),
        });
        let sessions =
            make_test_sessions(dir.path(), vec![rec], claude_engine, dummy.clone(), dummy).await;

        assert_eq!(sessions.idle_timeout(None), RUNNER_IDLE_TIMEOUT);

        let opened = sessions
            .open(&obj(
                json!({ "cwd": work.display().to_string(), "account": "c-default" }),
            ))
            .await
            .unwrap();
        let id = opened["id"].as_str().unwrap().to_owned();
        let row = sessions.session(&id).await.unwrap();
        assert_eq!(sessions.idle_timeout(Some(&row)), RUNNER_IDLE_TIMEOUT);

        // Idle for 15 minutes (previously closed at 10m): stays warm.
        {
            let live = sessions.live(&id);
            let mut l = live.lock().await;
            l.set_agent(Some(Agent::new(Arc::new(CaptureAgent::new(Arc::clone(
                &said,
            ))))));
            l.used_at = Instant::now().checked_sub(Duration::from_mins(15)).unwrap();
        }
        sessions.idle_close(&id).await;
        assert!(
            sessions.live(&id).lock().await.agent.is_some(),
            "session idle 15m must stay warm under 30m unified timeout"
        );

        // Idle for 30+ minutes: closes cleanly.
        {
            let live = sessions.live(&id);
            let mut l = live.lock().await;
            l.used_at = Instant::now()
                .checked_sub(RUNNER_IDLE_TIMEOUT + Duration::from_secs(5))
                .unwrap();
        }
        sessions.idle_close(&id).await;
        assert!(
            sessions.live(&id).lock().await.agent.is_none(),
            "session idle past 30m should close"
        );
    }
}
