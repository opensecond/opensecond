//! Runner sessions: what the runners report of their sessions, the sessions list, a session's
//! transcript and live stream, the person's replies, stops and settings, their own new sessions
//! and the folder and branch pickers, and each runner's accounts and health.
//!
//! A runner's session is a coding thread (`threads`, ADR 0013) on the runner's machine: every
//! event the runner sends (`POST /api/runner/events`) carries the session and its turn as they
//! are now, so taking one twice changes nothing, and [`RunnerService::event`] records the
//! thread's new look through [`ThreadService::record`] (a followed session's end is news for the
//! assistant). The transcript, the live stream and the pickers are the runner's own answers,
//! passed through with what the server knows added. See [`crate::services::runner_api`] for how
//! runners are reached.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use futures_util::StreamExt as _;
use jiff::Timestamp;
use opensecond_api as api;
use opensecond_api::chat::{ChatFile, ChatMessage, DecisionCardBlock, MessageBlock};
use opensecond_api::live::TurnEndReason;
use opensecond_api::tasks::AskKind;
use opensecond_api::wire::session_meta;
use opensecond_core::account::AccountUse;
use opensecond_core::failover::FailoverEvent;
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::message::{Author, HistoryQuery, NewMessage, age_label};
use opensecond_core::providers::DriverKind;
use opensecond_core::providers::continuation::ContinuationOutcome;
use opensecond_core::runner::{LAST_LENGTH, QUESTION_LENGTH, asked, clip, status_line};
use opensecond_core::task::session as task_session;
use opensecond_core::task::session::session_label;
use opensecond_core::task::{Owner, TaskId, Who};
use opensecond_core::thread::{CodingThread, ThreadStatus};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    DbError, MessageBlockStore, MessageStore, MessageTraceStore, RoomStore, SettingKey,
    SettingStore, ThreadStore, UsageStore,
};
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq as _;
use tokio_util::sync::CancellationToken;

use crate::convert::{message_to_api, room_to_api, task_to_api, timestamp_to_api};
use crate::services::activity::ActivityLog;
use crate::services::live::LiveHub;
use crate::services::live_steps::{Activity, RecordedTrace};
use crate::services::private::PrivatePaths;
use crate::services::runner_api::{ByteStream, RunnerApi, RunnerError, Verb, by};
use crate::services::talk::LiveSink;
use crate::services::tasks::{
    SessionMove, SessionMoveError, SessionTask, SessionTurn, TaskError, TaskService, session_rule,
};
use crate::services::threads::{FollowedEnd, ThreadService};
use crate::services::transfer::{TransferError, TransferService};

/// The runner a request names when it names none.
pub const DEFAULT_RUNNER: &str = "runner";

/// How many times a followed session's end is tried to be told before it is logged as lost.
const TELL_TRIES: u32 = 3;

/// How long a followed session's end waits before it is tried to be told again.
const TELL_AGAIN: Duration = Duration::from_secs(1);

/// How many sessions the list has at most.
pub const LIST_LENGTH: usize = 50;

/// The fewest sessions the state lists (more when more are running).
pub const STATE_SESSIONS: usize = 30;

/// How many of the person's own sessions the state lists.
pub const STATE_MINE: usize = 40;

/// How often each runner's health and accounts are looked at.
pub const TICK_EVERY: Duration = Duration::from_secs(60);

/// The text a turn carries when the person sent only files.
pub const SEE_THE_FILES: &str = "(see the files)";

/// Why a runner session operation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SessionError {
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
    /// The runner failed, or there is no such runner.
    #[error(transparent)]
    Runner(#[from] RunnerError),
    /// A file couldn't be sent with the turn.
    #[error(transparent)]
    Transfer(#[from] TransferError),
    /// The request can't be done as asked (nothing to send, nothing to start with).
    #[error("{0}")]
    Refused(String),
    /// The runner's answer isn't what it should be.
    #[error("{0}")]
    Malformed(String),
}

/// A runner session's id, checked: `r-` and 1 to [`SessionId::MAX_HEX`] lowercase hex digits,
/// the form the session routes take. Only such an id is put into a path on a runner: one with
/// `/`, `.`, `?`, `#` or `%` in it would reach another of the runner's endpoints, with the
/// runner's token, so every operation that calls a runner about a session takes this type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionId(String);

impl SessionId {
    /// The most hex digits an id has after `r-`.
    pub const MAX_HEX: usize = 32;

    /// `id` as a session's id.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] when it isn't `r-` and 1 to [`SessionId::MAX_HEX`] lowercase
    /// hex digits.
    pub fn parse(id: &str) -> Result<Self, SessionError> {
        let fits = id.strip_prefix("r-").is_some_and(|hex| {
            (1..=Self::MAX_HEX).contains(&hex.len()) && hex.bytes().all(is_lower_hex)
        });
        if fits {
            Ok(Self(id.to_owned()))
        } else {
            Err(SessionError::Refused(
                "not a runner session's id (r- and its hex digits)".to_owned(),
            ))
        }
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The person's own new session ([`RunnerService::start_direct`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DirectSession {
    /// The runner machine.
    pub machine: String,
    /// The folder there.
    pub cwd: String,
    /// The first message.
    pub message: String,
    /// Files sent with it.
    pub files: Vec<ChatFile>,
    /// The account to run on.
    pub account: Option<String>,
    /// The model.
    pub model: Option<String>,
    /// The reasoning effort.
    pub effort: Option<String>,
    /// A worktree of its own, passed to the runner as is.
    pub worktree: Option<Value>,
    /// Its title.
    pub title: Option<String>,
}

/// A session the assistant starts for a piece of work (the `thread_start` tool).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkSession {
    /// The runner machine.
    pub machine: String,
    /// The folder there.
    pub cwd: String,
    /// The project it is for, by name.
    pub project: Option<String>,
    /// Its title.
    pub title: String,
    /// The brief.
    pub message: String,
    /// The account to run on (the runner picks when none).
    pub account: Option<String>,
    /// The model.
    pub model: Option<String>,
    /// The reasoning effort (default `high`).
    pub effort: Option<String>,
    /// A worktree of its own.
    pub worktree: Option<Value>,
    /// What the session's meta carries (the task it is for).
    pub meta: Map<String, Value>,
    /// The session that starts it, when one does: its meta's `parent`
    /// ([`session_meta::PARENT`]), whose tasks a session with none of its own works for.
    pub parent: Option<String>,
    /// Authoritative compute directive sent to a thin runner when present.
    pub compute_directive: Option<api::compute::ComputeDirectiveDto>,
}

/// What a runner answered when it opened a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    /// The session's id.
    pub id: String,
    /// Its first turn's id.
    pub turn: Option<String>,
    /// The account it runs on.
    pub account: Option<String>,
    /// The folder it works in.
    pub cwd: Option<String>,
    /// Its branch.
    pub branch: Option<String>,
    /// Its model.
    pub model: Option<String>,
}

/// The sessions list's filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only the sessions linked to this task.
    pub task: Option<i64>,
    /// Only this room's (Main: every room's).
    pub room: Option<RoomId>,
    /// Only the person's own.
    pub direct: bool,
}

/// What the server last saw of a runner: when it last answered or reported, and its error at
/// the last look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunnerLook {
    /// When it last answered or reported.
    pub at: Option<Timestamp>,
    /// Its error at the last look (`None`: it answered).
    pub error: Option<String>,
}

/// The parts [`RunnerService`] is built from.
#[derive(Clone, Debug)]
pub struct RunnerParts {
    /// The runners.
    pub api: Arc<dyn RunnerApi>,
    /// Where threads are recorded.
    pub threads: ThreadService,
    /// The threads, to read.
    pub store: ThreadStore,
    /// Each runner's accounts.
    pub usage: UsageStore,
    /// The activity log.
    pub activity: ActivityLog,
    /// Files to and from runners.
    pub transfer: TransferService,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// The tasks the sessions work on: their links and runs.
    pub tasks: TaskService,
}

/// What the server last saw of a runner's engines (`GET /accounts`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunnerEngines {
    /// Whether an ACP engine is configured on the runner.
    pub acp: bool,
    /// Model ids reported for the ACP engine, if any.
    pub acp_models: Vec<String>,
    /// Whether `GET /accounts` has been read cleanly: `Some(true)` if at least one enabled,
    /// logged-in Claude account exists, `Some(false)` if none do, `None` if not checked yet.
    pub claude_accounts: Option<bool>,
    /// Whether Claude Code is installed there (`Some(false)`: the runner looked and didn't
    /// find it; `None`: it didn't say).
    pub claude_installed: Option<bool>,
    /// Every engine it said it has, as `GET /api/runners` lists them.
    pub advert: Vec<api::providers::EngineInfo>,
}

/// Late-bound dependencies for mirroring runner session turns and traces into linked task
/// thread rooms.
#[derive(Clone, Debug)]
pub(crate) struct RunnerThreads {
    pub(crate) rooms: RoomStore,
    pub(crate) messages: MessageStore,
    pub(crate) blocks: MessageBlockStore,
    pub(crate) traces: MessageTraceStore,
    pub(crate) settings: SettingStore,
    pub(crate) live: LiveHub,
    pub(crate) private: PrivatePaths,
}

#[derive(Clone, Debug)]
struct LiveRelay {
    runner_turn: String,
    live_turn: u64,
    cancel: CancellationToken,
}

fn mirrored_turn_key(room: RoomId) -> SettingKey<String> {
    SettingKey::named(format!("threadMirroredTurn:{room}"))
}

pub(crate) fn chat_message_from_stored(
    msg: &opensecond_core::message::Message,
    now: Timestamp,
    blocks: Vec<MessageBlock>,
) -> ChatMessage {
    ChatMessage {
        id: message_to_api(msg.id),
        mine: msg.author == Author::User,
        event: msg.author == Author::Event,
        text: msg.text.clone(),
        time: age_label(msg.created_at, now),
        at: timestamp_to_api(msg.created_at),
        files: Vec::new(),
        reply: None,
        quotes: Vec::new(),
        refs: Vec::new(),
        trace: None,
        threads: Vec::new(),
        rollup: None,
        pinned: false,
        proposals: Vec::new(),
        author_agent_id: msg
            .author_agent_id
            .as_ref()
            .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
        suggested_replies: Vec::new(),
        blocks,
    }
}

fn build_runner_question_block(
    task: TaskId,
    room: RoomId,
    session_id: &str,
    payload: &Value,
) -> Option<(String, DecisionCardBlock)> {
    let mut action: Option<String> = None;
    let mut question_parts: Vec<String> = Vec::new();
    let mut options: Vec<String> = Vec::new();
    let mut multi_select = false;
    if let Some(questions) = payload.get("questions").and_then(Value::as_array) {
        for q in questions {
            if action.is_none() {
                action = q
                    .get("header")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| mask_secrets(s, &[], None));
            }
            if let Some(qt) = q
                .get("question")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                question_parts.push(mask_secrets(qt, &[], None));
            }
            if q.get("multiSelect").and_then(Value::as_bool) == Some(true) {
                multi_select = true;
            }
            if let Some(opts) = q.get("options").and_then(Value::as_array) {
                for opt in opts {
                    if let Some(label) = opt
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        options.push(mask_secrets(label, &[], None));
                    }
                }
            }
        }
    }
    if question_parts.is_empty()
        && let Some(fallback) = payload
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        question_parts.push(mask_secrets(fallback, &[], None));
    }
    let question = question_parts.join("\n\n");
    if question.trim().is_empty() {
        return None;
    }
    let mut markdown = String::new();
    if let Some(headline) = action.as_deref() {
        markdown.push_str("**");
        markdown.push_str(headline);
        markdown.push_str("**\n\n");
    }
    markdown.push_str(&question);
    for opt in &options {
        markdown.push_str("\n- ");
        markdown.push_str(opt);
    }
    let kind = if options.is_empty() {
        AskKind::Do
    } else if options.len() <= 2 {
        AskKind::Approve
    } else {
        AskKind::Choose
    };
    let block = DecisionCardBlock {
        task_id: Some(task_to_api(task)),
        thread_id: Some(room_to_api(room)),
        session_id: Some(session_id.to_owned()),
        action,
        question,
        options,
        brief: None,
        recommend: None,
        draft: None,
        chat: None,
        kind: Some(kind),
        multi_select,
    };
    Some((markdown, block))
}

/// The runners' sessions, as the server sees and drives them.
#[derive(Clone, Debug)]
pub struct RunnerService {
    parts: RunnerParts,
    looks: Arc<Mutex<BTreeMap<String, RunnerLook>>>,
    engines: Arc<Mutex<BTreeMap<String, RunnerEngines>>>,
    /// Held while a session with no task is linked to its parent's or gets one made for it,
    /// and while a session moves to another task: two events of one session taken at once (a
    /// runner sending again what the server was still taking) make one task, not two.
    tasking: Arc<tokio::sync::Mutex<()>>,
    /// The tasks a session is being started for now (`thread_start` under way): its link
    /// lands only once the runner has opened it, and no worker takes the task meanwhile.
    starting: Arc<Mutex<BTreeSet<i64>>>,
    threads: OnceLock<RunnerThreads>,
    pools: OnceLock<crate::services::pools::PoolService>,
    compute: OnceLock<crate::services::compute::ComputeService>,
    execution_tokens: OnceLock<crate::mcp::execution_tokens::ExecutionTokenRegistry>,
    mcp_base_url: OnceLock<String>,
    versioner: OnceLock<crate::services::state_version::StateVersioner>,
    mirrored_turns: Arc<Mutex<HashSet<(RoomId, String)>>>,
    mirrored_prompts: Arc<Mutex<HashSet<(RoomId, String)>>>,
    mirrored_questions: Arc<Mutex<HashSet<(RoomId, String)>>>,
    live_relays: Arc<Mutex<HashMap<(RoomId, String), LiveRelay>>>,
    relay_traces: Arc<Mutex<HashMap<(RoomId, String), RecordedTrace>>>,
}

/// A session being started for a task ([`RunnerService::starting_for`]); dropped, the task is
/// no longer marked.
#[derive(Debug)]
pub struct Starting {
    starting: Arc<Mutex<BTreeSet<i64>>>,
    task: i64,
}

impl Drop for Starting {
    fn drop(&mut self) {
        self.starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.task);
    }
}

impl RunnerService {
    /// The service over `parts`.
    #[must_use]
    pub fn new(parts: RunnerParts) -> Self {
        Self {
            parts,
            looks: Arc::default(),
            engines: Arc::default(),
            tasking: Arc::default(),
            starting: Arc::default(),
            threads: OnceLock::new(),
            pools: OnceLock::new(),
            compute: OnceLock::new(),
            execution_tokens: OnceLock::new(),
            mcp_base_url: OnceLock::new(),
            versioner: OnceLock::new(),
            mirrored_turns: Arc::default(),
            mirrored_prompts: Arc::default(),
            mirrored_questions: Arc::default(),
            live_relays: Arc::default(),
            relay_traces: Arc::default(),
        }
    }

    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) bumped on
    /// runner health/seen updates.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.versioner.set(versioner));
    }

    /// Binds [`PoolService`](crate::services::pools::PoolService) so runner `account` failover
    /// events are recorded into structured failover history.
    pub fn use_pools(&self, pools: crate::services::pools::PoolService) {
        drop(self.pools.set(pools));
    }

    /// Binds [`ComputeService`](crate::services::compute::ComputeService) for authoritative
    /// default coding target resolution and `quota_hit` hysteresis ingestion.
    pub fn use_compute(&self, compute: crate::services::compute::ComputeService) {
        drop(self.compute.set(compute));
    }

    /// Binds task-thread stores and live hub for mirroring runner turns into task threads.
    pub(crate) fn use_threads(&self, threads: RunnerThreads) {
        drop(self.threads.set(threads));
    }

    /// Binds [`ExecutionTokenRegistry`](crate::mcp::execution_tokens::ExecutionTokenRegistry) so
    /// coding runner sessions receive durable per-session SHA-256 leases.
    pub fn use_execution_tokens(
        &self,
        tokens: crate::mcp::execution_tokens::ExecutionTokenRegistry,
    ) {
        drop(self.execution_tokens.set(tokens));
    }

    /// Binds the server's base URL (as runners reach it) for scoped `/mcp/runner` leases.
    pub fn use_mcp_base_url(&self, base_url: String) {
        drop(self.mcp_base_url.set(base_url));
    }

    /// Marks `task` as having a session started for it, until the mark is dropped.
    #[must_use]
    pub fn starting_for(&self, task: TaskId) -> Starting {
        self.starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(task.get());
        Starting {
            starting: Arc::clone(&self.starting),
            task: task.get(),
        }
    }

    /// Whether a session works for `task`, so no worker should take it: one is being started
    /// for it, or one linked to it hasn't failed or been stopped (a linked session the server
    /// no longer sees counts as working).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn works_on(&self, task: TaskId) -> Result<bool, DbError> {
        if self
            .starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&task.get())
        {
            return Ok(true);
        }
        let linked = self.parts.tasks.linked_sessions(task).await?;
        if linked.is_empty() {
            return Ok(false);
        }
        let threads = self.runner_threads().await?;
        Ok(linked.iter().any(|id| {
            threads
                .iter()
                .find(|thread| thread.id == *id)
                .is_none_or(|thread| {
                    !matches!(
                        thread.status,
                        ThreadStatus::Failed | ThreadStatus::Interrupted
                    )
                })
        }))
    }

    /// The runners.
    #[must_use]
    pub fn api(&self) -> &dyn RunnerApi {
        self.parts.api.as_ref()
    }

    /// A cloneable handle to the runner API transport.
    #[must_use]
    pub fn shared_api(&self) -> &Arc<dyn RunnerApi> {
        &self.parts.api
    }

    /// What engines `machine`'s runner last reported on `GET /accounts`.
    #[must_use]
    pub fn engines(&self, machine: &str) -> RunnerEngines {
        self.engines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(machine)
            .cloned()
            .unwrap_or_default()
    }

    /// Every runner account's cached state across all machines.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading the accounts table fails.
    pub async fn all_accounts(&self) -> Result<Vec<AccountUse>, DbError> {
        self.parts.usage.all().await
    }

    /// The known runners' names: the configured ones, then the paired ones.
    #[must_use]
    pub fn machines(&self) -> Vec<String> {
        self.parts.api.machines()
    }

    /// Whether `machine` is a known runner, configured or paired.
    #[must_use]
    pub fn is_runner(&self, machine: &str) -> bool {
        self.machines().iter().any(|known| known == machine)
    }

    /// `machine` in words.
    #[must_use]
    pub fn place(&self, machine: &str) -> String {
        self.parts.api.place(machine)
    }

    /// The runner whose token is `token`, if one is: the tokens are read once, and each is
    /// compared in constant time.
    pub async fn runner_of_token(&self, token: &str) -> Option<String> {
        let tokens = self.parts.api.tokens().await;
        self.machines().into_iter().find(|machine| {
            tokens
                .get(machine)
                .is_some_and(|known| bool::from(known.as_bytes().ct_eq(token.as_bytes())))
        })
    }

    /// What the server last saw of each runner.
    #[must_use]
    pub fn looks(&self) -> BTreeMap<String, RunnerLook> {
        self.looks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Notes that `machine` was heard from now.
    pub fn heard(&self, machine: &str) {
        let now = self.parts.clock.now();
        let changed = {
            let mut looks = self.looks.lock().unwrap_or_else(PoisonError::into_inner);
            let look = looks.entry(machine.to_owned()).or_default();
            let changed = look.at != Some(now);
            look.at = Some(now);
            changed
        };
        if changed && let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
    }

    /// Each runner's error at its last look (`None`: it answered), for the state's `machines`.
    #[must_use]
    pub fn errors(&self) -> BTreeMap<String, Option<String>> {
        let looks = self.looks();
        self.machines()
            .into_iter()
            .filter_map(|machine| {
                let look = looks.get(&machine)?;
                Some((machine, look.error.clone()))
            })
            .collect()
    }

    /// Every thread on the runners' machines.
    async fn runner_threads(&self) -> Result<Vec<CodingThread>, DbError> {
        let mut all = Vec::new();
        for machine in self.machines() {
            all.extend(self.parts.store.on_machine(&machine).await?);
        }
        Ok(all)
    }

    /// The session `id`'s thread, on whichever runner it is.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn session(&self, id: &str) -> Result<Option<CodingThread>, DbError> {
        for machine in self.machines() {
            if let Some(thread) = self.parts.store.get(&machine, id).await? {
                return Ok(Some(thread));
            }
        }
        Ok(None)
    }

    /// The runner the session `id` is on: the one that reported it, else the first runner.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`] with [`RunnerError::Unknown`] when no runner is configured.
    pub async fn machine_of(&self, id: &SessionId) -> Result<String, SessionError> {
        if let Some(thread) = self.session(id.as_str()).await? {
            return Ok(thread.machine);
        }
        self.machines()
            .into_iter()
            .next()
            .ok_or_else(|| RunnerError::Unknown(DEFAULT_RUNNER.to_owned()).into())
    }

    /// The name of the account `id` on `machine`: its runner's name for it, else another
    /// runner's, else the id.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn account_name(
        &self,
        machine: &str,
        id: Option<&str>,
    ) -> Result<Option<String>, DbError> {
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return Ok(None);
        };
        let accounts = self.parts.usage.all().await?;
        Ok(Some(name_in(&accounts, machine, id)))
    }

    /// The sessions list: the runners' sessions `filter` keeps, newest first, [`LIST_LENGTH`] at
    /// most.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn sessions(&self, filter: Filter) -> Result<Vec<api::work::RunnerSession>, DbError> {
        let plans = self.parts.tasks.keeps_plans();
        let linked: Option<Vec<String>> = match filter.task.filter(|task| *task != 0) {
            // Sessions are linked to tasks only on a server that keeps plans.
            Some(_) if !plans => return Ok(Vec::new()),
            Some(task) => Some(self.parts.tasks.linked_sessions(TaskId::new(task)).await?),
            None => None,
        };
        let mut threads: Vec<CodingThread> = self
            .runner_threads()
            .await?
            .into_iter()
            .filter(|thread| {
                filter
                    .room
                    .is_none_or(|room| room == RoomId::MAIN || room_of(thread) == room)
                    && (!filter.direct || thread.direct)
                    && linked.as_ref().is_none_or(|ids| ids.contains(&thread.id))
            })
            .collect();
        threads.sort_by_key(|thread| std::cmp::Reverse(thread.updated_at));
        threads.truncate(LIST_LENGTH);
        let accounts = self.parts.usage.all().await?;
        let tasks = if plans || self.threads.get().is_some() {
            let ids: Vec<String> = threads.iter().map(|thread| thread.id.clone()).collect();
            self.parts.tasks.sessions_tasks(&ids).await?
        } else {
            BTreeMap::new()
        };
        let thread_rooms = self.thread_rooms_map(&tasks).await?;
        Ok(threads
            .iter()
            .map(|thread| {
                let list = tasks.get(&thread.id);
                let thread_room = list.and_then(|ids| {
                    ids.iter()
                        .find_map(|task_id| thread_rooms.get(task_id).copied())
                });
                self.row(thread, &accounts, list, thread_room)
            })
            .collect())
    }

    async fn thread_rooms_map(
        &self,
        tasks: &BTreeMap<String, Vec<TaskId>>,
    ) -> Result<BTreeMap<TaskId, RoomId>, DbError> {
        let Some(rt) = self.threads.get() else {
            return Ok(BTreeMap::new());
        };
        let task_ids: Vec<TaskId> = tasks
            .values()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if task_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        Ok(rt
            .rooms
            .of_tasks(&task_ids)
            .await?
            .into_iter()
            .map(|(task, room)| (task, room.id))
            .collect())
    }

    /// The state's `sessions`: every room's, the running and queued ones first, then the
    /// newest others, [`STATE_SESSIONS`] at least.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn state_sessions(&self) -> Result<Vec<api::work::RunnerSession>, DbError> {
        let all = self.sessions(Filter::default()).await?;
        let busy =
            |row: &api::work::RunnerSession| matches!(row.status.as_str(), "running" | "queued");
        let running = all.iter().filter(|row| busy(row)).count();
        let (first, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(busy);
        Ok(first
            .into_iter()
            .chain(rest)
            .take(STATE_SESSIONS.max(running))
            .collect())
    }

    /// The state's `mySessions`: the person's own, every room's, [`STATE_MINE`] at most.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn my_sessions(&self) -> Result<Vec<api::work::RunnerSession>, DbError> {
        let mut mine = self
            .sessions(Filter {
                direct: true,
                ..Filter::default()
            })
            .await?;
        mine.truncate(STATE_MINE);
        Ok(mine)
    }

    /// Reads both `state_sessions` and `my_sessions` while loading `runner_threads()` and
    /// `usage.all()` only once.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn state_and_my_sessions(
        &self,
    ) -> Result<(Vec<api::work::RunnerSession>, Vec<api::work::RunnerSession>), DbError> {
        let mut all_threads = self.runner_threads().await?;
        all_threads.sort_by_key(|thread| std::cmp::Reverse(thread.updated_at));
        let mut state_threads: Vec<CodingThread> =
            all_threads.iter().take(LIST_LENGTH).cloned().collect();
        let mut mine_threads: Vec<CodingThread> = all_threads
            .into_iter()
            .filter(|thread| thread.direct)
            .take(STATE_MINE)
            .collect();
        let plans = self.parts.tasks.keeps_plans();
        let accounts = self.parts.usage.all().await?;
        let tasks = if plans || self.threads.get().is_some() {
            let ids: Vec<String> = state_threads
                .iter()
                .chain(mine_threads.iter())
                .map(|thread| thread.id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            self.parts.tasks.sessions_tasks(&ids).await?
        } else {
            BTreeMap::new()
        };
        let thread_rooms = self.thread_rooms_map(&tasks).await?;
        let map_row = |thread: &CodingThread| {
            let list = tasks.get(&thread.id);
            let thread_room = list.and_then(|ids| {
                ids.iter()
                    .find_map(|task_id| thread_rooms.get(task_id).copied())
            });
            self.row(thread, &accounts, list, thread_room)
        };
        let all_state: Vec<api::work::RunnerSession> =
            state_threads.drain(..).map(|t| map_row(&t)).collect();
        let busy =
            |row: &api::work::RunnerSession| matches!(row.status.as_str(), "running" | "queued");
        let running = all_state.iter().filter(|row| busy(row)).count();
        let (first, rest): (Vec<_>, Vec<_>) = all_state.into_iter().partition(busy);
        let state_sessions = first
            .into_iter()
            .chain(rest)
            .take(STATE_SESSIONS.max(running))
            .collect();
        let my_sessions = mine_threads.drain(..).map(|t| map_row(&t)).collect();
        Ok((state_sessions, my_sessions))
    }

    fn row(
        &self,
        thread: &CodingThread,
        accounts: &[AccountUse],
        tasks: Option<&Vec<TaskId>>,
        thread_room: Option<RoomId>,
    ) -> api::work::RunnerSession {
        let running = thread.status == ThreadStatus::Running;
        api::work::RunnerSession {
            id: thread.id.clone().into(),
            machine: thread.machine.clone().into(),
            title: thread.title.clone(),
            project: thread.project.clone(),
            status: thread.status.as_str().to_owned(),
            updated_at: timestamp_to_api(thread.updated_at),
            place: self.place(&thread.machine),
            doing: thread.doing.clone(),
            account: thread.account.clone(),
            account_name: thread
                .account
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(|id| name_in(accounts, &thread.machine, id)),
            ask: thread.ask.clone(),
            last: thread.last.clone(),
            direct: thread.direct,
            model: thread.model.clone(),
            cwd: thread.cwd.clone(),
            branch: thread.branch.clone(),
            status_line: thread.status_line.clone(),
            since: thread.since.filter(|_| running).map(timestamp_to_api),
            effort: thread.effort.clone(),
            question: thread.question.clone(),
            tasks: tasks
                .into_iter()
                .flatten()
                .map(|task| api::ids::TaskId::new(task.get()))
                .collect(),
            room: room_to_api(room_of(thread)),
            thread_room: thread_room.map(room_to_api),
        }
    }

    /// Takes `machine`'s event: the session's thread gets its new look (what it is doing, what
    /// it was asked, its latest answer, its question), and a note or an account move goes to
    /// the activity log.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] when it isn't a runner event of `machine`'s (no session id, or
    /// another runner's name); [`SessionError::Database`].
    #[expect(clippy::too_many_lines, reason = "one case per kind of event")]
    pub async fn event(&self, machine: &str, event: &Value) -> Result<(), SessionError> {
        let named = text(event, "machine").unwrap_or_default();
        let session = event.get("session").unwrap_or(&Value::Null);
        let Some(id) = text(session, "id").filter(|id| !id.is_empty()) else {
            return Err(SessionError::Refused(format!(
                "not a runner event ({named})"
            )));
        };
        if named != machine || !self.is_runner(machine) {
            return Err(SessionError::Refused(format!(
                "not a runner event ({named})"
            )));
        }
        self.heard(machine);
        let session_kind = text(session, "kind")
            .or_else(|| text(session.get("meta").unwrap_or(&Value::Null), "kind"));
        if session_kind.as_deref() == Some("room") {
            return Ok(());
        }
        let now = self.parts.clock.now();
        let title = text(session, "title").unwrap_or_default();
        let kind = text(event, "kind").unwrap_or_default();
        let was = self.parts.store.get(machine, &id).await?;
        let at = text(event, "at")
            .and_then(|at| at.parse::<Timestamp>().ok())
            .unwrap_or(now);
        let mut thread = was.clone().unwrap_or_else(|| {
            CodingThread::new(machine, id.clone(), "", ThreadStatus::Queued, at)
        });
        thread.title.clone_from(&title);
        thread.project = text(session, "project").unwrap_or_default();
        thread.status = ThreadStatus::from(text(session, "status").unwrap_or_default().as_str());
        thread.updated_at = at;
        thread.parent = None;
        thread.account = text(session, "account");
        thread.cwd = text(session, "cwd");
        thread.branch = text(session, "branch");
        if truthy(session.pointer(&format!("/meta/{}", session_meta::DIRECT))) {
            thread.direct = true;
            thread.model = text(session, "model");
            thread.effort = text(session, "effort");
        }
        let turn = event.get("turn").filter(|turn| turn.is_object());
        match (kind.as_str(), turn) {
            ("turn_queued", Some(turn)) => {
                let from = text(turn, "by").unwrap_or_default();
                if let Some(prompt) = text(turn, "prompt").filter(|prompt| !prompt.is_empty())
                    && !matches!(from.as_str(), by::SELF | by::RUNNER)
                {
                    let ask = asked(&prompt);
                    thread.ask.get_or_insert_with(|| ask.clone());
                    thread.last_ask = Some(ask);
                }
            }
            ("turn_started", _) => {
                thread.doing = Some("Starting".to_owned());
                thread.since = turn
                    .and_then(|turn| text(turn, "started"))
                    .or_else(|| text(event, "at"))
                    .and_then(|at| at.parse().ok());
                thread.question = None;
            }
            ("activity", _) => {
                if let Some(doing) = text(event, "doing") {
                    thread.doing = Some(doing);
                }
            }
            ("turn_finished", Some(turn)) => {
                thread.doing = None;
                thread.since = None;
                if text(turn, "outcome").as_deref() != Some("cancelled") {
                    thread.last = Some(clip(&text(turn, "last").unwrap_or_default(), LAST_LENGTH));
                }
            }
            ("question", _) => {
                if let Some(question) = text(event, "text").filter(|question| !question.is_empty())
                {
                    thread.question = Some(clip(&question, QUESTION_LENGTH));
                }
            }
            _ => {}
        }
        if let Some(line) = thread.last.as_deref().and_then(status_line) {
            thread.status_line = Some(line);
        }
        let end = self
            .parts
            .threads
            .record(&thread)
            .await
            .map_err(|error| match error {
                crate::services::threads::ThreadError::Database(error) => {
                    SessionError::Database(error)
                }
                other => SessionError::Malformed(other.to_string()),
            })?;
        // A session's task is followed only on a server that keeps plans.
        let mut working_on = Vec::new();
        if self.parts.tasks.keeps_plans() {
            let first_seen = was.is_none();
            match self
                .session_work(machine, &id, session, &thread, first_seen, &kind, turn)
                .await
            {
                Ok(tasks) => {
                    if let Some(&task) = tasks.first() {
                        self.keep_turn(machine, &id, &thread, task, first_seen, &kind, turn)
                            .await;
                        if kind == "activity" && thread.doing.is_some() {
                            self.parts.tasks.emit_task_live_snapshot(task).await;
                        }
                        self.mirror_session_turn(
                            machine, &id, &thread, task, &kind, event, turn, at,
                        )
                        .await;
                    }
                    working_on = tasks;
                }
                // The task's bookkeeping never fails the event: its note and account lines
                // go on.
                Err(error) => tracing::warn!(
                    %machine,
                    session = %id,
                    %error,
                    "a runner session's task could not be found or made"
                ),
            }
        } else if let Ok(linked) = self.parts.tasks.session_tasks(&id).await
            && let Some(&task) = linked.first()
        {
            // Without plans no session is linked or given a task here, but one already linked
            // (by `thread_start`, or while plans were on) still works for its task: its turns
            // are the task's runs, so the task shows running while it works (ADR 0044).
            self.keep_turn(machine, &id, &thread, task, false, &kind, turn)
                .await;
            if kind == "activity" && thread.doing.is_some() {
                self.parts.tasks.emit_task_live_snapshot(task).await;
            }
            if self.threads.get().is_some() {
                self.mirror_session_turn(machine, &id, &thread, task, &kind, event, turn, at)
                    .await;
            }
            working_on = linked;
        }
        if let Some(&task) = working_on.first() {
            match self.parts.tasks.ensure_thread_room(task).await {
                Ok(Some(room)) => {
                    if let Err(error) = self
                        .parts
                        .threads
                        .set_thread_room(machine, &id, room.id)
                        .await
                    {
                        tracing::warn!(
                            %machine,
                            session = %id,
                            task = task.get(),
                            %error,
                            "could not link runner session to task thread room"
                        );
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(
                        %machine,
                        session = %id,
                        task = task.get(),
                        %error,
                        "could not ensure task thread room for runner session"
                    );
                }
            }
        } else if matches!(
            self.parts.threads.thread_room_of(&id, Some(machine)).await,
            Ok(None)
        ) && let Err(error) = self
            .parts
            .threads
            .ensure_thread_room(machine, &id, &thread.title, at)
            .await
        {
            tracing::warn!(
                %machine,
                session = %id,
                %error,
                "could not ensure thread room for direct runner session"
            );
        }
        if let Some(end) = end {
            self.tell_end(&end, &working_on).await;
        }
        // A turn the assistant sent is followed to its end even when it waited behind another:
        // the end of the turn ahead of it took the follow away (the runner says a session is
        // `completed` at each turn's end, its next turn queued or not). The runner sends its
        // events one at a time, in order, so that end was recorded before this start.
        if kind == "turn_started"
            && turn.and_then(|turn| text(turn, "by")).as_deref() == Some(by::ASSISTANT)
            && let Ok(session) = SessionId::parse(&id)
        {
            self.follow_turn(machine, &session).await;
        }
        match kind.as_str() {
            "note" => {
                if let Some(note) = text(event, "text").filter(|note| !note.is_empty()) {
                    self.note(format!("Runner session \"{title}\": {note}"))
                        .await;
                }
            }
            "account" => {
                self.record_account_failover(machine, &id, &working_on, at, event)
                    .await;
                let line = self.moved_line(machine, event).await?;
                self.note(format!("Runner session \"{title}\": {line}"))
                    .await;
            }
            "quota_hit" => {
                self.record_runner_quota_hit(machine, &id, &title, event)
                    .await;
            }
            _ => {}
        }
        Ok(())
    }

    /// The tasks the session `id` on `machine` works for, as this event finds it (on a server
    /// that keeps plans): the tasks it is linked to (a session moved to another task stays
    /// there, whatever its meta says); else the task its meta names; else, for a session new
    /// enough ([`TaskService::is_new_session`]), its parent session's tasks (`meta.parent`),
    /// linked now, or, for one of the person's own sessions whose first message this event
    /// carries, a task made for it now. None for any other session.
    #[expect(
        clippy::too_many_arguments,
        reason = "what one event says of its session"
    )]
    async fn session_work(
        &self,
        machine: &str,
        id: &str,
        session: &Value,
        thread: &CodingThread,
        first_seen: bool,
        kind: &str,
        turn: Option<&Value>,
    ) -> Result<Vec<TaskId>, TaskError> {
        let tasks = &self.parts.tasks;
        let mut linked = tasks.session_tasks(id).await?;
        let named = task_in(session);
        if !linked.is_empty() {
            // Its turns are runs of the task its meta names while it is linked to it, as
            // before it was linked to others too.
            if let Some(at) = named.and_then(|named| linked.iter().position(|task| *task == named))
            {
                linked[..=at].rotate_right(1);
            }
            return Ok(linked);
        }
        if let Some(task) = named {
            return Ok(vec![task]);
        }
        let parent = session
            .pointer(&format!("/meta/{}", session_meta::PARENT))
            .and_then(Value::as_str)
            .filter(|parent| !parent.is_empty() && *parent != id);
        // The person's own session gets a task when its first message is sent.
        let messaged = thread.direct && matches!(kind, "turn_queued" | "turn_started");
        if parent.is_none() && !messaged {
            return Ok(Vec::new());
        }
        let created = text(session, "created").and_then(|at| at.parse::<Timestamp>().ok());
        if !tasks.is_new_session(created, first_seen).await? {
            return Ok(Vec::new());
        }
        let place = self.place(machine);
        let title = messaged.then(|| {
            let prompt = turn
                .and_then(|turn| text(turn, "prompt"))
                .map(|prompt| asked(&prompt))
                .or_else(|| thread.ask.clone())
                .unwrap_or_default();
            task_session::title_from(&prompt)
                .or_else(|| task_session::title_from(&thread.title))
                .unwrap_or_else(|| task_session::session_title("", &place))
        });
        // Done to its end even when the event's request is dropped half way (the runner gave
        // up waiting and sends it again): a task made and not yet linked would be made again.
        let this = self.clone();
        let (machine, id, parent) = (machine.to_owned(), id.to_owned(), parent.map(str::to_owned));
        tokio::spawn(async move {
            this.link_or_make(&machine, &id, parent.as_deref(), title, &place)
                .await
        })
        .await
        .unwrap_or_else(|error| Err(TaskError::refused(error.to_string())))
    }

    /// Links the session `id` on `machine`, which has no task, to its `parent`'s tasks, else
    /// (with a `title`: one of the person's own sessions, at its first message) to a task made
    /// for it now; one event of a session at a time, so a second finds what the first did.
    async fn link_or_make(
        &self,
        machine: &str,
        id: &str,
        parent: Option<&str>,
        title: Option<String>,
        place: &str,
    ) -> Result<Vec<TaskId>, TaskError> {
        let _one = self.tasking.lock().await;
        let tasks = &self.parts.tasks;
        let linked = tasks.session_tasks(id).await?;
        if !linked.is_empty() {
            return Ok(linked);
        }
        if let Some(parent) = parent {
            let theirs = tasks.session_tasks(parent).await?;
            let linked = tasks.link_session(&theirs, id, machine).await?;
            if !linked.is_empty() {
                return Ok(linked);
            }
        }
        let Some(title) = title else {
            return Ok(Vec::new());
        };
        let made = tasks
            .make_session_task(SessionTask {
                title,
                owner: Owner::Person,
                why: task_session::opened_from(place),
                session: Some(id.to_owned()),
            })
            .await?;
        tasks.link_session(&[made.id], id, machine).await?;
        tracing::info!(task = %made.key(), %machine, session = %id, "a task was made for a session");
        Ok(vec![made.id])
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "mirrors runner turn lifecycle events, live relays, questions, and traces into the linked Thread"
    )]
    async fn mirror_session_turn(
        &self,
        machine: &str,
        id: &str,
        thread: &CodingThread,
        task: TaskId,
        kind: &str,
        event: &Value,
        turn: Option<&Value>,
        at: Timestamp,
    ) {
        let Some(rt) = self.threads.get() else {
            return;
        };
        let Ok(Some(room)) = rt.rooms.of_task(task).await else {
            return;
        };
        let turn_id = turn.and_then(|v| text(v, "id")).filter(|s| !s.is_empty());
        match kind {
            "turn_queued" | "turn_started" => {
                if let Some(turn_val) = turn
                    && let Some(prompt) = text(turn_val, "prompt").filter(|p| !p.trim().is_empty())
                    && !matches!(text(turn_val, "by").as_deref(), Some(by::SELF | by::RUNNER))
                {
                    let from = text(turn_val, "by");
                    self.mirror_session_prompt(
                        rt,
                        room.id,
                        id,
                        task,
                        turn_id.as_deref(),
                        from.as_deref(),
                        thread.direct,
                        &prompt,
                        at,
                    )
                    .await;
                }
                if kind == "turn_started" {
                    self.start_live_relay(
                        rt,
                        machine,
                        id,
                        room.id,
                        task,
                        turn_id.as_deref().unwrap_or_default(),
                        at,
                    );
                }
            }
            "activity" => {
                self.start_live_relay(
                    rt,
                    machine,
                    id,
                    room.id,
                    task,
                    turn_id.as_deref().unwrap_or_default(),
                    at,
                );
                if let Some(doing) = thread.doing.clone() {
                    rt.live.update(room.id, |l| l.doing = Some(doing));
                }
            }
            "question" => {
                let live_turn = self.stop_live_relay(room.id, id);
                let payload = if event.get("questions").is_some_and(Value::is_array) {
                    event.clone()
                } else {
                    self.resolve_question_payload(machine, id, event, thread)
                        .await
                };
                let msg_id = self
                    .mirror_session_question(
                        rt,
                        room.id,
                        task,
                        id,
                        turn_id.as_deref(),
                        &payload,
                        live_turn,
                        at,
                    )
                    .await;
                if let Some(turn) = live_turn {
                    rt.live
                        .end_turn(room.id, Some(turn), TurnEndReason::Replied, msg_id);
                } else {
                    rt.live.set(room.id, None);
                }
            }
            "turn_finished" => {
                let live_turn = self.stop_live_relay(room.id, id);
                if turn.and_then(|v| text(v, "outcome")).as_deref() == Some("cancelled") {
                    if let Some(turn) = live_turn {
                        rt.live
                            .end_turn(room.id, Some(turn), TurnEndReason::Stopped, None);
                    } else {
                        rt.live.set(room.id, None);
                    }
                    return;
                }
                let answer = turn
                    .and_then(|v| text(v, "last"))
                    .or_else(|| thread.last.clone())
                    .unwrap_or_default();
                let turn_key = turn_id.as_deref().map_or_else(
                    || format!("anon:{}:{}", at.as_millisecond(), answer.len()),
                    str::to_owned,
                );
                if !self.claim_mirrored_turn(rt, room.id, &turn_key).await {
                    if let Some(turn) = live_turn {
                        rt.live
                            .end_turn(room.id, Some(turn), TurnEndReason::Idle, None);
                    } else {
                        rt.live.set(room.id, None);
                    }
                    return;
                }
                let relayed_trace = turn_id.as_deref().and_then(|tid| {
                    self.relay_traces
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&(room.id, tid.to_owned()))
                });
                let trace = match relayed_trace {
                    Some(trace) => Some(trace),
                    None => match turn_id.as_deref() {
                        Some(tid) => self.fetch_turn_trace(rt, machine, id, tid).await,
                        None => None,
                    },
                };
                let masked = mask_secrets(&answer, &[], None);
                let text = masked.trim();
                if text.is_empty() {
                    if let Some(turn) = live_turn {
                        rt.live
                            .end_turn(room.id, Some(turn), TurnEndReason::NoReply, None);
                    } else {
                        rt.live.set(room.id, None);
                    }
                    return;
                }
                let agent_id = self.resolve_session_agent(id, task).await;
                match rt
                    .messages
                    .append_attributed(
                        NewMessage {
                            room: room.id,
                            author: Author::Assistant,
                            text: text.to_owned(),
                            reply_to: None,
                        },
                        Some(&agent_id),
                        0,
                        None,
                        at,
                    )
                    .await
                {
                    Ok(msg) => {
                        let summary = match trace {
                            Some(trace) => crate::services::traces::keep(&rt.traces, msg.id, trace)
                                .await
                                .unwrap_or_else(|error| {
                                    tracing::warn!(%error, session = %id, "session trace wasn't kept");
                                    None
                                }),
                            None => None,
                        };
                        let mut chat_msg =
                            chat_message_from_stored(&msg, self.parts.clock.now(), Vec::new());
                        chat_msg.trace = summary;
                        rt.live.push_message(room.id, live_turn, chat_msg);
                        if let Some(turn) = live_turn {
                            rt.live.end_turn(
                                room.id,
                                Some(turn),
                                TurnEndReason::Replied,
                                Some(message_to_api(msg.id)),
                            );
                        } else {
                            rt.live.set(room.id, None);
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, session = %id, "session reply wasn't mirrored");
                        if let Some(turn) = live_turn {
                            rt.live
                                .end_turn(room.id, Some(turn), TurnEndReason::Failed, None);
                        } else {
                            rt.live.set(room.id, None);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "spawns one live SSE relay per active (thread_room, session, turn)"
    )]
    fn start_live_relay(
        &self,
        rt: &RunnerThreads,
        machine: &str,
        session_id: &str,
        room: RoomId,
        task: TaskId,
        runner_turn: &str,
        at: Timestamp,
    ) {
        let key = (room, session_id.to_owned());
        {
            let relays = self
                .live_relays
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(existing) = relays.get(&key)
                && (existing.runner_turn == runner_turn || runner_turn.is_empty())
            {
                return;
            }
        }
        let previous = self
            .live_relays
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        if let Some(prev) = previous {
            prev.cancel.cancel();
            rt.live
                .end_turn(room, Some(prev.live_turn), TurnEndReason::Idle, None);
        }
        let live_turn = rt
            .live
            .begin_turn(room, timestamp_to_api(at), Some("Starting".to_owned()));
        let cancel = CancellationToken::new();
        {
            self.live_relays
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    key.clone(),
                    LiveRelay {
                        runner_turn: runner_turn.to_owned(),
                        live_turn,
                        cancel: cancel.clone(),
                    },
                );
        }
        let this = self.clone();
        let rt = rt.clone();
        let machine = machine.to_owned();
        let session_id = session_id.to_owned();
        let runner_turn = runner_turn.to_owned();
        tokio::spawn(async move {
            let path = format!("/sessions/{session_id}/live?after=0");
            let mut stream = match this.parts.api.stream(&machine, &path).await {
                Ok(stream) => stream,
                Err(error) => {
                    tracing::debug!(%machine, session = %session_id, %error, "runner live relay unavailable");
                    this.remove_live_relay_if(&key, live_turn);
                    return;
                }
            };
            let sink = LiveSink::new(rt.live.clone(), room).with_private(rt.private.clone());
            let mut activity = Activity::new(sink.clone());
            activity.set_session(&session_id);
            let mut buf: Vec<u8> = Vec::new();
            let mut last_text = String::new();
            let mut end_outcome: Option<String> = None;
            loop {
                let next = tokio::select! {
                    () = cancel.cancelled() => break,
                    item = stream.next() => item,
                };
                let Some(item) = next else {
                    break;
                };
                let Ok(bytes) = item else {
                    break;
                };
                buf.extend_from_slice(&bytes);
                let mut questions = Vec::new();
                crate::services::traces::drain_runner_live_sse(
                    &mut buf,
                    &runner_turn,
                    &mut activity,
                    &mut last_text,
                    &mut end_outcome,
                    &mut questions,
                );
                for question in questions {
                    let q_turn = question
                        .get("turn")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .or_else(|| (!runner_turn.is_empty()).then_some(runner_turn.as_str()));
                    let _ = this
                        .mirror_session_question(
                            &rt,
                            room,
                            task,
                            &session_id,
                            q_turn,
                            &question,
                            Some(live_turn),
                            this.parts.clock.now(),
                        )
                        .await;
                }
                if end_outcome.is_some() {
                    break;
                }
            }
            activity.finish();
            if !cancel.is_cancelled()
                && !runner_turn.is_empty()
                && let Some(trace) = sink.take_trace()
            {
                this.relay_traces
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert((room, runner_turn), trace);
            }
            this.remove_live_relay_if(&key, live_turn);
        });
    }

    fn stop_live_relay(&self, room: RoomId, session_id: &str) -> Option<u64> {
        let key = (room, session_id.to_owned());
        let relay = self
            .live_relays
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key)?;
        relay.cancel.cancel();
        Some(relay.live_turn)
    }

    fn remove_live_relay_if(&self, key: &(RoomId, String), live_turn: u64) {
        let mut relays = self
            .live_relays
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if relays
            .get(key)
            .is_some_and(|relay| relay.live_turn == live_turn)
        {
            relays.remove(key);
        }
    }

    async fn resolve_question_payload(
        &self,
        machine: &str,
        session_id: &str,
        event: &Value,
        thread: &CodingThread,
    ) -> Value {
        if let Ok(transcript) = self
            .parts
            .api
            .call(
                machine,
                Verb::Get,
                &format!("/sessions/{session_id}/transcript?limit=20"),
                None,
            )
            .await
            && let Some(found) =
                transcript
                    .get("events")
                    .and_then(Value::as_array)
                    .and_then(|events| {
                        events.iter().rev().find(|step| {
                            step.get("kind").and_then(Value::as_str) == Some("question")
                        })
                    })
        {
            return found.clone();
        }
        let fallback = text(event, "text")
            .or_else(|| thread.question.clone())
            .unwrap_or_default();
        json!({ "text": fallback })
    }

    async fn resolve_session_agent(
        &self,
        session_id: &str,
        task: TaskId,
    ) -> opensecond_core::agents::AgentId {
        if let Ok(Some(agent)) = self.parts.store.agent_id_of(session_id).await {
            return agent;
        }
        if let Some(agent) = self.parts.tasks.assignee_agent_id(task).await {
            return agent;
        }
        opensecond_core::agents::AgentId::MAIN
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors one runner question event into the linked thread room as a DecisionCardBlock"
    )]
    async fn mirror_session_question(
        &self,
        rt: &RunnerThreads,
        room: RoomId,
        task: TaskId,
        session_id: &str,
        turn_id: Option<&str>,
        payload: &Value,
        live_turn: Option<u64>,
        at: Timestamp,
    ) -> Option<api::ids::MessageId> {
        let (markdown, block) = build_runner_question_block(task, room, session_id, payload)?;
        let dedup_key = payload
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || format!("q:{}:{}", turn_id.unwrap_or_default(), block.question),
                |id| format!("qid:{id}"),
            );
        {
            let mut seen = self
                .mirrored_questions
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !seen.insert((room, dedup_key)) {
                return None;
            }
        }
        let already = rt
            .messages
            .page(room, HistoryQuery::default())
            .await
            .ok()
            .and_then(|page| {
                page.into_iter()
                    .rfind(|m| m.author == Author::Assistant)
                    .map(|m| m.text.trim() == markdown.trim())
            })
            .unwrap_or(false);
        if already {
            return None;
        }
        let agent_id = self.resolve_session_agent(session_id, task).await;
        let msg = match rt
            .messages
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: markdown,
                    reply_to: None,
                },
                Some(&agent_id),
                0,
                None,
                at,
            )
            .await
        {
            Ok(msg) => msg,
            Err(error) => {
                tracing::warn!(%error, %room, session = %session_id, "runner question wasn't mirrored");
                return None;
            }
        };
        let msg_block = MessageBlock::Decision(Box::new(block));
        if let Err(error) = crate::services::message_blocks::keep(
            &rt.blocks,
            msg.id,
            std::slice::from_ref(&msg_block),
            at,
        )
        .await
        {
            tracing::warn!(%error, %room, session = %session_id, "runner question block wasn't saved");
        }
        let chat_msg = chat_message_from_stored(&msg, self.parts.clock.now(), vec![msg_block]);
        rt.live.push_message(room, live_turn, chat_msg);
        Some(message_to_api(msg.id))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "attributes mirrored prompt to its real sender (owner vs assistant)"
    )]
    async fn mirror_session_prompt(
        &self,
        rt: &RunnerThreads,
        room: RoomId,
        session_id: &str,
        task: TaskId,
        turn_id: Option<&str>,
        from: Option<&str>,
        direct: bool,
        prompt: &str,
        at: Timestamp,
    ) {
        let author = match from {
            Some(by::PERSON) => Author::User,
            None if direct => Author::User,
            _ => Author::Assistant,
        };
        let cleaned = if author == Author::Assistant {
            let trimmed = asked(prompt);
            if trimmed.trim().is_empty() {
                prompt.to_owned()
            } else {
                trimmed
            }
        } else {
            prompt.to_owned()
        };
        let masked = mask_secrets(&cleaned, &[], None);
        let text = masked.trim();
        if text.is_empty() {
            return;
        }
        let key = turn_id.map_or_else(|| format!("text:{text}"), str::to_owned);
        {
            let mut seen = self
                .mirrored_prompts
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !seen.insert((room, key)) {
                return;
            }
        }
        let already = rt
            .messages
            .page(room, HistoryQuery::default())
            .await
            .ok()
            .and_then(|page| {
                page.into_iter()
                    .rfind(|m| m.author != Author::Event)
                    .map(|m| m.author == author && m.text.trim() == text)
            })
            .unwrap_or(false);
        if already {
            return;
        }
        let new_msg = NewMessage {
            room,
            author,
            text: text.to_owned(),
            reply_to: None,
        };
        let saved = if author == Author::Assistant {
            let agent_id = self.resolve_session_agent(session_id, task).await;
            rt.messages
                .append_attributed(new_msg, Some(&agent_id), 0, None, at)
                .await
        } else {
            rt.messages.append(new_msg, at).await
        };
        match saved {
            Ok(msg) => {
                let chat_msg = chat_message_from_stored(&msg, self.parts.clock.now(), Vec::new());
                rt.live.push_message(room, None, chat_msg);
            }
            Err(error) => {
                tracing::warn!(%error, %room, "session prompt wasn't mirrored");
            }
        }
    }

    async fn claim_mirrored_turn(&self, rt: &RunnerThreads, room: RoomId, turn_key: &str) -> bool {
        {
            let seen = self
                .mirrored_turns
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if seen.contains(&(room, turn_key.to_owned())) {
                return false;
            }
        }
        let stored_same = rt
            .settings
            .get(&mirrored_turn_key(room))
            .await
            .ok()
            .flatten()
            .as_deref()
            == Some(turn_key);
        let inserted = {
            let mut seen = self
                .mirrored_turns
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let fresh = seen.insert((room, turn_key.to_owned()));
            fresh && !stored_same
        };
        if !inserted {
            return false;
        }
        if let Err(error) = rt
            .settings
            .set(&mirrored_turn_key(room), &turn_key.to_owned())
            .await
        {
            tracing::debug!(%error, %room, "failed to store mirrored turn key");
        }
        true
    }

    async fn fetch_turn_trace(
        &self,
        rt: &RunnerThreads,
        machine: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Option<RecordedTrace> {
        let transcript = self
            .parts
            .api
            .call(
                machine,
                Verb::Get,
                &format!("/sessions/{session_id}/transcript?limit=400"),
                None,
            )
            .await
            .ok()?;
        let events = transcript.get("events").and_then(Value::as_array)?;
        crate::services::traces::from_transcript_steps(events, turn_id, session_id, &rt.private)
    }

    /// Keeps this event's turn of the session `id` on its task `task`: its run opens, starts or
    /// closes ([`TaskService::session_turn`]). Its failure is logged, not the event's.
    #[expect(
        clippy::too_many_arguments,
        reason = "what one event says of its session"
    )]
    async fn keep_turn(
        &self,
        machine: &str,
        id: &str,
        thread: &CodingThread,
        task: TaskId,
        first_seen: bool,
        kind: &str,
        turn: Option<&Value>,
    ) {
        let outcome = turn
            .and_then(|turn| text(turn, "outcome"))
            .unwrap_or_else(|| "completed".to_owned());
        let turn = match (kind, &thread.status) {
            ("turn_finished", _) => SessionTurn::Finished {
                outcome: &outcome,
                last: thread.last.as_deref(),
            },
            (_, ThreadStatus::Running) => SessionTurn::Running {
                asked: thread.last_ask.as_deref(),
            },
            (_, ThreadStatus::Queued) => SessionTurn::Queued {
                asked: thread.last_ask.as_deref(),
            },
            (_, ThreadStatus::Other(_)) => SessionTurn::Unknown,
            (_, status) => SessionTurn::Stopped {
                status: status.as_str(),
                last: thread.last.as_deref(),
            },
        };
        // The link is written when a turn is sent or starts, or the session is new, not on
        // every event (an `activity` comes every few seconds).
        let link = first_seen || matches!(kind, "turn_queued" | "turn_started");
        if let Err(error) = self
            .parts
            .tasks
            .session_turn(task, machine, id, turn, link)
            .await
        {
            tracing::warn!(
                task = %task.key(),
                %machine,
                session = %id,
                %error,
                "a runner session's turn could not be kept on its task"
            );
        }
    }

    /// Records a runner's structured `"account"` failover event into [`PoolService`].
    async fn record_account_failover(
        &self,
        machine: &str,
        session_id: &str,
        working_on: &[TaskId],
        at: Timestamp,
        event: &Value,
    ) {
        let Some(pools) = self.pools.get() else {
            return;
        };
        let driver = text(event, "driver")
            .filter(|s| !s.is_empty())
            .map_or(DriverKind::Claude, |d| DriverKind::from(d.as_str()));
        let continuation_family = text(event, "continuationFamily")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| match &driver {
                DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
                DriverKind::Codex => "codex:~/.codex".to_owned(),
                DriverKind::OpenCode => "opencode:local".to_owned(),
                other => other.as_str().to_owned(),
            });
        let pool_id = text(event, "poolId")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{machine}-{}", driver.as_str()));
        let from_instance = text(event, "from")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".to_owned());
        let to_instance = text(event, "to").filter(|s| !s.is_empty());
        let outcome = text(event, "outcome")
            .and_then(|o| ContinuationOutcome::parse(&o))
            .unwrap_or_else(|| {
                if to_instance.is_some() {
                    ContinuationOutcome::Relinked
                } else {
                    ContinuationOutcome::Exhausted
                }
            });
        let reason = text(event, "why")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "account failover".to_owned());
        let detail = text(event, "detail").filter(|s| !s.is_empty());
        let resume_at = text(event, "resumeAt")
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<Timestamp>().ok());
        let mut room_id = text(event, "roomId")
            .and_then(|r| r.parse::<i64>().ok())
            .or_else(|| event.get("roomId").and_then(Value::as_i64))
            .map(RoomId::new);
        if room_id.is_none()
            && let Some(task) = working_on.first()
            && let Some(rt) = self.threads.get()
            && let Ok(Some(room)) = rt.rooms.of_task(*task).await
        {
            room_id = Some(room.id);
        }
        let failover = FailoverEvent {
            id: 0,
            at,
            pool_id,
            continuation_family,
            driver,
            device: machine.to_owned(),
            room_id,
            session_id: Some(session_id.to_owned()),
            from_instance,
            to_instance,
            reason,
            outcome,
            detail,
            resume_at,
        };
        if let Err(error) = pools.record_failover(failover).await {
            tracing::warn!(%machine, %session_id, %error, "could not record runner failover event");
        }
    }

    /// Records a structured `"quota_hit"` event reported by a thin runner into [`ComputeService`].
    async fn record_runner_quota_hit(
        &self,
        machine: &str,
        session_id: &str,
        title: &str,
        event: &Value,
    ) {
        let target = event.get("target");
        let device = target
            .and_then(|t| text(t, "device"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| machine.to_owned());
        let instance_id = target
            .and_then(|t| text(t, "instanceId"))
            .or_else(|| text(event, "from"))
            .unwrap_or_default();
        let hit = event
            .get("quotaHit")
            .and_then(|raw| serde_json::from_value::<api::compute::QuotaHitDto>(raw.clone()).ok())
            .map_or_else(
                || opensecond_core::compute::QuotaHit {
                    kind: text(event, "why").unwrap_or_else(|| "rate_limit".to_owned()),
                    retry_after_ms: None,
                    reset_at_ms: None,
                    message: text(event, "why").unwrap_or_default(),
                },
                |dto| crate::services::compute::convert::quota_hit_from_api(&dto),
            );
        if !instance_id.is_empty()
            && let Some(compute) = self.compute.get()
            && let Err(error) = compute
                .record_quota_hit(
                    &device,
                    &instance_id,
                    &hit,
                    opensecond_core::compute::DEFAULT_MAX_COOLDOWN_MS,
                )
                .await
        {
            tracing::warn!(%machine, %session_id, %error, "could not record runner quota hit");
        }
        let target_label = if instance_id.is_empty() {
            "active target"
        } else {
            instance_id.as_str()
        };
        self.note(format!(
            "Runner session \"{title}\": hit quota limit on {target_label}"
        ))
        .await;
    }

    /// An account move's line: to which account and why, or that none was left.
    async fn moved_line(&self, machine: &str, event: &Value) -> Result<String, DbError> {
        let accounts = self.parts.usage.all().await?;
        let name = |id: Option<String>| {
            id.filter(|id| !id.is_empty())
                .map_or_else(|| "?".to_owned(), |id| name_in(&accounts, machine, &id))
        };
        let why = text(event, "why").unwrap_or_default();
        let from = name(text(event, "from"));
        Ok(
            if let Some(to) = text(event, "to").filter(|to| !to.is_empty()) {
                format!(
                    "Moved to another account ({}): {from} {why}",
                    name(Some(to))
                )
            } else {
                let when = text(event, "resumeAt")
                    .filter(|at| !at.is_empty())
                    .map_or_else(|| "in an hour".to_owned(), |at| format!("at {at}"));
                format!(
                    "{from} {why}, and every other account is out too: it carries on by itself {when}"
                )
            },
        )
    }

    /// Tells the assistant that the followed session of `end`, working on `tasks`, came to an
    /// end or waits for an answer ([`TaskService::tell_session_end`]), after its turn was
    /// kept, so the task it hears of shows the turn's end: the room of its task's project, or
    /// Main, wakes for it. Never fails the event: the end is recorded already (and the session
    /// no longer followed), so a runner sending the event again would not tell it. A failure
    /// (a busy database) is tried again [`TELL_TRIES`] times in all, [`TELL_AGAIN`] apart (the
    /// event's key keeps it told once), then logged as an error.
    async fn tell_end(&self, end: &FollowedEnd, tasks: &[TaskId]) {
        let mut tries = 1;
        loop {
            match self.parts.tasks.tell_session_end(end, tasks).await {
                Ok(told) => {
                    tracing::info!(
                        machine = %end.thread.machine,
                        thread = %end.thread.id,
                        status = %end.thread.status,
                        why = %end.followed.why,
                        told,
                        tries,
                        "a followed session came to an end"
                    );
                    return;
                }
                Err(error) if tries < TELL_TRIES => {
                    tracing::warn!(
                        machine = %end.thread.machine,
                        thread = %end.thread.id,
                        %error,
                        tries,
                        "a followed session's end could not be told yet"
                    );
                    tries += 1;
                    tokio::time::sleep(TELL_AGAIN).await;
                }
                Err(error) => {
                    tracing::error!(
                        machine = %end.thread.machine,
                        thread = %end.thread.id,
                        %error,
                        tries,
                        "a followed session's end could not be told"
                    );
                    return;
                }
            }
        }
    }

    async fn note(&self, text: String) {
        if let Err(error) = self.parts.activity.note(text).await {
            tracing::warn!(%error, "an activity line could not be written");
        }
    }

    /// The transcript of the session `id`: the runner's, `after` the step it names and at most
    /// `limit` of them, its head with what the server knows of it added (`place`,
    /// `accountName`, `tasks`, `doing`, `project`).
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Malformed`] when the runner's answer has no
    /// session.
    pub async fn transcript(
        &self,
        id: &SessionId,
        after: &str,
        limit: &str,
    ) -> Result<Map<String, Value>, SessionError> {
        let machine = self.machine_of(id).await?;
        let query = form(&[("after", after), ("limit", limit)]);
        let answer = self
            .parts
            .api
            .call(
                &machine,
                Verb::Get,
                &format!("/sessions/{id}/transcript?{query}"),
                None,
            )
            .await?;
        let Value::Object(mut answer) = answer else {
            return Err(SessionError::Malformed(
                "the runner's transcript is not an object".to_owned(),
            ));
        };
        let Some(Value::Object(mut head)) = answer.remove("session") else {
            return Err(SessionError::Malformed(
                "the runner's transcript has no session".to_owned(),
            ));
        };
        head.insert("place".to_owned(), Value::String(self.place(&machine)));
        let account = head
            .get("account")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let name = self.account_name(&machine, account.as_deref()).await?;
        head.insert(
            "accountName".to_owned(),
            name.map_or(Value::Null, Value::String),
        );
        if let Some(mine) = self.parts.store.get(&machine, id.as_str()).await? {
            let accounts = self.parts.usage.all().await?;
            let tasks = if self.parts.tasks.keeps_plans() || self.threads.get().is_some() {
                self.parts.tasks.session_tasks(id.as_str()).await?
            } else {
                Vec::new()
            };
            let thread_room = if let Some(rt) = self.threads.get()
                && !tasks.is_empty()
            {
                let rooms = rt.rooms.of_tasks(&tasks).await?;
                tasks.iter().find_map(|tid| rooms.get(tid).map(|r| r.id))
            } else {
                None
            };
            let row = self.row(&mine, &accounts, Some(&tasks), thread_room);
            head.insert("accountName".to_owned(), json!(row.account_name));
            head.insert("tasks".to_owned(), json!(row.tasks));
            head.insert("doing".to_owned(), json!(row.doing));
            head.insert("project".to_owned(), json!(row.project));
            head.insert("threadRoom".to_owned(), json!(row.thread_room));
        }
        answer.insert("session".to_owned(), Value::Object(head));
        if !answer.get("events").is_some_and(Value::is_array) {
            answer.insert("events".to_owned(), Value::Array(Vec::new()));
        }
        Ok(answer)
    }

    /// The session `id`'s live stream from its runner, from the step after `after`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn live(&self, id: &SessionId, after: &str) -> Result<ByteStream, SessionError> {
        let machine = self.machine_of(id).await?;
        let after = after
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        let path = format!(
            "/sessions/{id}/live?after={}",
            opensecond_core::machine::num(after.trunc())
        );
        Ok(self.parts.api.stream(&machine, &path).await?)
    }

    /// The person's reply in the session `id`: `text` (or, with files alone, a line saying so)
    /// and `files`, as its next turn. The runner's answer (`{ turn, queued }`).
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] with nothing to send; [`SessionError::Runner`];
    /// [`SessionError::Transfer`].
    pub async fn reply(
        &self,
        id: &SessionId,
        text: &str,
        files: &[ChatFile],
    ) -> Result<Map<String, Value>, SessionError> {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return Err(SessionError::Refused("nothing to send".to_owned()));
        }
        let machine = self.machine_of(id).await?;
        let message = if text.is_empty() { SEE_THE_FILES } else { text };
        let answer = self
            .send_turn(&machine, id, message, by::PERSON, files)
            .await?;
        let title = self
            .parts
            .store
            .get(&machine, id.as_str())
            .await?
            .map_or_else(|| id.to_string(), |thread| thread.title);
        self.note(format!("Replied in runner session {title} from the app"))
            .await;
        Ok(answer)
    }

    /// The next turn of the session `id` on `machine`, sent `by` someone, with `files` put in
    /// its inbox first: the runner's answer (`{ turn, queued }`).
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Transfer`].
    pub async fn send_turn(
        &self,
        machine: &str,
        id: &SessionId,
        message: &str,
        from: &str,
        files: &[ChatFile],
    ) -> Result<Map<String, Value>, SessionError> {
        for file in files {
            if let Some(path) = &file.path {
                self.parts.transfer.push(machine, id, path, from).await?;
            }
        }
        let mut body = json!({ "prompt": message, "by": from });
        if !files.is_empty() {
            body["files"] = Value::Array(
                files
                    .iter()
                    .map(|file| json!({ "name": file.name, "url": file.url, "kind": file.kind }))
                    .collect(),
            );
        }
        let answer = self
            .parts
            .api
            .call(
                machine,
                Verb::Post,
                &format!("/sessions/{id}/send"),
                Some(body),
            )
            .await?;
        if from == by::ASSISTANT {
            self.follow_turn(machine, id).await;
        }
        Ok(object(answer))
    }

    /// Follows the session `id` on `machine` again for a turn the assistant sent it (when it
    /// sends it, and again when that turn starts), so that turn's end is news as its first one
    /// was: a followed session is no longer followed once a turn of it ends, and a follow-up
    /// turn on it, sent or queued behind the one running, would otherwise end unheard. A session
    /// the person drives themselves, or one still followed (its reason kept), is left as it was.
    /// Never fails the send or the event: logged.
    async fn follow_turn(&self, machine: &str, id: &SessionId) {
        match self.parts.threads.followed().await {
            Ok(followed) if followed.iter().any(|thread| thread.id == id.as_str()) => return,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%machine, session = %id, %error, "the followed sessions could not be read");
            }
        }
        let thread = match self.parts.store.get(machine, id.as_str()).await {
            Ok(thread) => thread,
            Err(error) => {
                tracing::warn!(%machine, session = %id, %error, "a session sent a turn could not be read to follow it");
                return;
            }
        };
        if thread.as_ref().is_some_and(|thread| thread.direct) {
            return;
        }
        let why = thread.map_or_else(|| id.to_string(), |thread| thread.title);
        if let Err(error) = self.parts.threads.follow(machine, id.as_str(), &why).await {
            tracing::warn!(%machine, session = %id, %error, "a session sent a turn could not be followed");
        }
    }

    /// Stops the session `id`'s running turn (`interrupt`), or it and its queued turns
    /// (`stop`): the runner's answer (`{ running }`).
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn halt(
        &self,
        id: &SessionId,
        stop: bool,
    ) -> Result<Map<String, Value>, SessionError> {
        let machine = self.machine_of(id).await?;
        let what = if stop { "stop" } else { "interrupt" };
        let answer = self
            .parts
            .api
            .call(
                &machine,
                Verb::Post,
                &format!("/sessions/{id}/{what}"),
                None,
            )
            .await?;
        let done = if stop { "Stopped" } else { "Interrupted" };
        self.note(format!("{done} runner session {id}")).await;
        Ok(object(answer))
    }

    /// Changes the session `id`'s settings (`model`, `effort`, `title`) as `body` asks: its new
    /// head, as the runner answered.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn settings(&self, id: &SessionId, body: Value) -> Result<Value, SessionError> {
        let machine = self.machine_of(id).await?;
        Ok(self
            .parts
            .api
            .call(
                &machine,
                Verb::Post,
                &format!("/sessions/{id}/settings"),
                Some(body),
            )
            .await?)
    }

    /// The person's own session, from the app: on the machine and in the folder they picked,
    /// their first message (and files) its first turn. Not followed: the assistant sees it in
    /// its threads at once. On a server that keeps plans it works for a task made for it now
    /// (the person's, titled from the message, working), named in its meta, and its first turn
    /// asks it to keep that task's plan ([`session_rule`]); a session the runner then doesn't
    /// open puts that task away. The runner's session answer, with the first turn's id.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`] for a machine that isn't a runner, or the runner's refusal;
    /// [`SessionError::Refused`] with nothing to start it with; [`SessionError::Transfer`];
    /// [`SessionError::Database`].
    pub async fn start_direct(
        &self,
        ask: DirectSession,
    ) -> Result<Map<String, Value>, SessionError> {
        if !self.is_runner(&ask.machine) {
            return Err(RunnerError::Unknown(ask.machine).into());
        }
        let message = ask.message.trim().to_owned();
        if message.is_empty() && ask.files.is_empty() {
            return Err(SessionError::Refused(
                "say something to start it with".to_owned(),
            ));
        }
        let mut body = direct_body(&ask);
        match self.model_on(&ask.machine, ask.model.as_deref()).await? {
            Some(model) => body.insert("model".to_owned(), Value::String(model)),
            None => body.remove("model"),
        };
        let title = ask
            .title
            .clone()
            .filter(|title| !title.is_empty())
            .or_else(|| {
                message
                    .is_empty()
                    .then(|| ask.files.first().map(|file| file.name.clone()))
                    .flatten()
            });
        let task = self.direct_task(&ask, &message).await?;
        if let Some(title) = title {
            body.insert("title".to_owned(), Value::String(title));
        }
        let mut meta = Map::new();
        meta.insert(session_meta::DIRECT.to_owned(), Value::Bool(true));
        if let Some(task) = task {
            meta.insert(session_meta::TASK.to_owned(), json!(task.get()));
        }
        let issued_lease = if self.parts.tasks.keeps_plans() || task.is_some() {
            self.issue_runner_mcp_lease(&ask.machine, task, &mut meta)
                .await
        } else {
            None
        };
        body.insert("meta".to_owned(), Value::Object(meta));
        body.insert("by".to_owned(), Value::String(by::PERSON.to_owned()));
        let handle = self.direct_thread_handle(task).await;
        let first = |message: &str| match handle.as_deref() {
            Some(handle) => format!("{message}\n\n{}", session_rule(handle)),
            None => message.to_owned(),
        };
        if ask.files.is_empty() {
            body.insert("prompt".to_owned(), Value::String(first(&message)));
        }
        let opened = match self.open(&ask.machine, body).await {
            Ok(opened) => opened,
            Err(error) => {
                self.revoke_runner_mcp_lease(issued_lease).await;
                if let Some(task) = task {
                    self.not_started(task, &error).await;
                }
                return Err(error);
            }
        };
        if let Some(id) = opened.get("id").and_then(Value::as_str) {
            self.finalize_runner_mcp_lease(&ask.machine, id, issued_lease)
                .await;
            if let Some(task) = task {
                self.parts
                    .tasks
                    .made_for_session(task, id)
                    .await
                    .map_err(task_error)?;
            }
        } else {
            self.revoke_runner_mcp_lease(issued_lease).await;
        }
        if ask.files.is_empty() {
            return Ok(opened);
        }
        // Opened empty: the files go in first, then the message.
        let mut opened = opened;
        let id = opened
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| SessionId::parse(id).ok())
            .ok_or_else(|| {
                SessionError::Malformed("the runner opened no session it can be sent".to_owned())
            })?;
        let message = if message.is_empty() {
            SEE_THE_FILES
        } else {
            &message
        };
        let sent = self
            .send_turn(&ask.machine, &id, &first(message), by::PERSON, &ask.files)
            .await?;
        opened.insert(
            "turn".to_owned(),
            sent.get("turn").cloned().unwrap_or(Value::Null),
        );
        Ok(opened)
    }

    /// The task made for the person's new session `ask`, whose first message is `message`, on
    /// a server that keeps plans: titled from the message (else the title they gave, else
    /// `Session on the <place>`), theirs, working.
    async fn direct_task(
        &self,
        ask: &DirectSession,
        message: &str,
    ) -> Result<Option<TaskId>, SessionError> {
        if !self.parts.tasks.keeps_plans() {
            return Ok(None);
        }
        let place = self.place(&ask.machine);
        let title = task_session::title_from(message)
            .or_else(|| ask.title.as_deref().and_then(task_session::title_from))
            .unwrap_or_else(|| task_session::session_title("", &place));
        let made = self
            .parts
            .tasks
            .make_session_task(SessionTask {
                title,
                owner: Owner::Person,
                why: task_session::opened_from(&place),
                session: None,
            })
            .await
            .map_err(task_error)?;
        Ok(Some(made.id))
    }

    /// Issues a durable per-session `CodingRunner` lease and writes `meta.mcp.opensecond`.
    async fn issue_runner_mcp_lease(
        &self,
        machine: &str,
        task_id: Option<TaskId>,
        meta: &mut Map<String, Value>,
    ) -> Option<(
        opensecond_core::Token,
        opensecond_core::agents::AgentId,
        u64,
    )> {
        let tokens = self.execution_tokens.get()?;
        let (actor_agent_id, space_id, scope_id, thread_id, fence_token) =
            if let Some(tid) = task_id {
                let agent = match self.parts.tasks.store().assignee_of_task(tid).await {
                    Ok(Some((_, opensecond_core::task::ThreadAssignee::Agent(id)))) => id,
                    _ => opensecond_core::agents::AgentId::MAIN,
                };
                let room_row = match self.threads.get().map(|t| t.rooms.clone()) {
                    Some(rs) => rs.of_task(tid).await.ok().flatten(),
                    None => None,
                };
                let scope = room_row.as_ref().map_or(RoomId::MAIN, |r| r.id);
                let space = self
                    .parts
                    .tasks
                    .store()
                    .space_of_room(scope)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(opensecond_core::SpaceId::PERSONAL);
                let fence = self
                    .parts
                    .tasks
                    .store()
                    .fence_token_of_task(tid)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(1);
                (agent, space, scope, room_row.map(|r| r.id), fence)
            } else {
                (
                    opensecond_core::agents::AgentId::MAIN,
                    opensecond_core::SpaceId::PERSONAL,
                    RoomId::MAIN,
                    None,
                    1,
                )
            };
        let lane = match thread_id {
            Some(tid) => opensecond_core::execution::ExecutionLaneKey::ThreadWork {
                thread_id: tid,
                agent_id: actor_agent_id.clone(),
            },
            None => opensecond_core::execution::ExecutionLaneKey::Channel {
                scope_id,
                agent_id: actor_agent_id.clone(),
            },
        };
        let identity = opensecond_core::execution::ExecutionIdentity {
            actor_agent_id: actor_agent_id.clone(),
            space_id,
            scope_id,
            thread_id,
            run_id: None,
            session_id: None,
            runtime_kind: opensecond_core::execution::RuntimeKind::CodingRunner,
            policy: opensecond_core::execution::ExecutionPolicy::Coding,
            lane,
            fence_token,
            delegation: None,
        };
        match tokens
            .issue(
                identity,
                opensecond_core::execution::EndpointKind::Runner,
                task_id,
                Some(machine.to_owned()),
                None,
            )
            .await
        {
            Ok(tok) => {
                self.insert_runner_mcp_entry(meta, tok.as_str(), thread_id);
                Some((tok, actor_agent_id, fence_token))
            }
            Err(error) => {
                tracing::warn!(machine = %machine, %error, "failed to issue durable runner lease");
                None
            }
        }
    }

    /// Resolves the thread or task handle appended to a direct session's opening prompt.
    async fn direct_thread_handle(&self, task: Option<TaskId>) -> Option<String> {
        let task = task?;
        match self.threads.get() {
            Some(rt) => match rt.rooms.of_task(task).await {
                Ok(Some(room)) => Some(format!("thread-{}", room.id.get())),
                _ => Some(task.key()),
            },
            None => Some(task.key()),
        }
    }

    /// Inserts the scoped `/mcp/runner` entry into `meta.mcp`.
    fn insert_runner_mcp_entry(
        &self,
        meta: &mut Map<String, Value>,
        token: &str,
        thread_id: Option<RoomId>,
    ) {
        let mut headers = Map::new();
        headers.insert(
            "Authorization".to_owned(),
            Value::String(format!("Bearer {token}")),
        );
        headers.insert(
            opensecond_api::wire::mcp::SESSION_HEADER.to_owned(),
            Value::String(opensecond_api::wire::mcp::SESSION_HEADER_VALUE.to_owned()),
        );
        if let Some(tid) = thread_id {
            headers.insert(
                opensecond_api::wire::mcp::THREAD_HEADER.to_owned(),
                Value::String(format!("thread-{}", tid.get())),
            );
        }
        let mut entry = Map::new();
        entry.insert("type".to_owned(), Value::String("http".to_owned()));
        let base = self
            .mcp_base_url
            .get()
            .map_or("http://127.0.0.1", String::as_str);
        entry.insert(
            "url".to_owned(),
            Value::String(format!(
                "{}{}",
                base.trim_end_matches('/'),
                opensecond_api::paths::MCP_RUNNER
            )),
        );
        entry.insert("headers".to_owned(), Value::Object(headers));
        let mut mcp_map = meta
            .get("mcp")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        mcp_map.insert(
            opensecond_api::wire::mcp::SERVER_NAME.to_owned(),
            Value::Object(entry),
        );
        meta.insert("mcp".to_owned(), Value::Object(mcp_map));
    }

    /// Binds the opened runner `session_id` onto the lease and stamps thread attribution.
    async fn finalize_runner_mcp_lease(
        &self,
        machine: &str,
        session_id: &str,
        lease: Option<(
            opensecond_core::Token,
            opensecond_core::agents::AgentId,
            u64,
        )>,
    ) {
        let (Some(tokens), Some((tok, actor_agent_id, fence_token))) =
            (self.execution_tokens.get(), lease)
        else {
            return;
        };
        if let Err(error) = tokens.bind_session(tok.as_str(), session_id).await {
            tracing::warn!(session = %session_id, %error, "failed to bind session to runner lease");
        }
        if let Err(error) = self
            .parts
            .threads
            .set_attribution(machine, session_id, &actor_agent_id, fence_token)
            .await
        {
            tracing::warn!(session = %session_id, %error, "failed to stamp thread attribution");
        }
    }

    /// Revokes an issued lease when opening the runner session fails.
    async fn revoke_runner_mcp_lease(
        &self,
        lease: Option<(
            opensecond_core::Token,
            opensecond_core::agents::AgentId,
            u64,
        )>,
    ) {
        if let (Some(tokens), Some((tok, _, _))) = (self.execution_tokens.get(), lease) {
            tokens.revoke_token(tok.as_str()).await;
        }
    }

    /// Puts away `task`, made for a session the runner didn't open (`error`); its own failure
    /// is logged.
    pub(crate) async fn not_started(&self, task: TaskId, error: &SessionError) {
        if let Err(failed) = self
            .parts
            .tasks
            .session_not_started(task, &error.to_string())
            .await
        {
            tracing::warn!(task = %task.key(), error = %failed, "a session's task could not be put away");
        }
    }

    /// Moves the session `id` to the task `to`, as `by` asked ([`TaskService::move_session`]),
    /// on a server that keeps plans: the tasks it moved from.
    ///
    /// # Errors
    ///
    /// [`SessionMoveError::NotKept`] on a server that keeps no plans,
    /// [`SessionMoveError::NoSession`] for a session no runner reported, and
    /// [`TaskService::move_session`]'s.
    pub async fn move_session(
        &self,
        id: &SessionId,
        to: TaskId,
        by: Who,
    ) -> Result<Vec<TaskId>, SessionMoveError> {
        if !self.parts.tasks.keeps_plans() {
            return Err(SessionMoveError::NotKept);
        }
        let Some(thread) = self.session(id.as_str()).await? else {
            return Err(SessionMoveError::NoSession(id.to_string()));
        };
        // Not while an event links it or makes it a task, nor during another move of it.
        let _one = self.tasking.lock().await;
        let from = self
            .parts
            .tasks
            .move_session(SessionMove {
                session: thread.id.clone(),
                machine: thread.machine.clone(),
                title: thread.title.clone(),
                to,
                by,
            })
            .await?;
        if !from.is_empty() {
            let keys: Vec<String> = from.iter().map(|task| task.key()).collect();
            self.note(format!(
                "Moved runner session {} from {} to {}",
                session_label(&thread.id, &thread.title),
                keys.join(", "),
                to.key()
            ))
            .await;
        }
        Ok(from)
    }

    /// A session the assistant starts for a piece of work, followed for `why`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Database`].
    #[expect(
        clippy::too_many_lines,
        reason = "provisions durable CodingRunner lease, injects MCP config, opens session, and binds attribution"
    )]
    pub async fn start_work(&self, ask: WorkSession, why: &str) -> Result<Opened, SessionError> {
        let mut body = Map::new();
        body.insert("title".to_owned(), Value::String(ask.title.clone()));
        body.insert("cwd".to_owned(), Value::String(ask.cwd.clone()));
        body.insert("prompt".to_owned(), Value::String(ask.message.clone()));
        body.insert(
            "project".to_owned(),
            ask.project.clone().map_or(Value::Null, Value::String),
        );
        if let Some(account) = &ask.account {
            body.insert("account".to_owned(), Value::String(account.clone()));
        }
        if let Some(model) = self.model_on(&ask.machine, ask.model.as_deref()).await? {
            body.insert("model".to_owned(), Value::String(model));
        }
        body.insert(
            "effort".to_owned(),
            Value::String(ask.effort.clone().unwrap_or_else(|| "high".to_owned())),
        );
        if let Some(worktree) = &ask.worktree {
            body.insert("worktree".to_owned(), worktree.clone());
        }
        if let Some(directive) = &ask.compute_directive
            && let Ok(val) = serde_json::to_value(directive)
        {
            body.insert("computeDirective".to_owned(), val);
        }
        let mut meta = ask.meta.clone();
        if let Some(parent) = ask.parent.as_ref().filter(|parent| !parent.is_empty()) {
            meta.insert(
                session_meta::PARENT.to_owned(),
                Value::String(parent.clone()),
            );
        }
        let task_id = meta.get(session_meta::TASK).and_then(|value| match value {
            Value::Number(n) => n.as_i64().filter(|id| *id > 0).map(TaskId::new),
            Value::String(raw) => {
                let s = raw.trim();
                let digits = s
                    .strip_prefix(opensecond_core::task::wire::KEY_PREFIX)
                    .unwrap_or(s);
                digits
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .map(TaskId::new)
            }
            _ => None,
        });
        let issued_lease = self
            .issue_runner_mcp_lease(&ask.machine, task_id, &mut meta)
            .await;
        body.insert("meta".to_owned(), Value::Object(meta));
        let opened = match self.open(&ask.machine, body).await {
            Ok(opened) => opened,
            Err(error) => {
                self.revoke_runner_mcp_lease(issued_lease).await;
                return Err(error);
            }
        };
        let id = opened
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if id.is_empty() {
            self.revoke_runner_mcp_lease(issued_lease).await;
            return Err(SessionError::Malformed(
                "the runner opened no session".to_owned(),
            ));
        }
        self.finalize_runner_mcp_lease(&ask.machine, &id, issued_lease)
            .await;
        self.parts
            .threads
            .follow(&ask.machine, &id, why)
            .await
            .map_err(|error| SessionError::Malformed(error.to_string()))?;
        let field = |key: &str| opened.get(key).and_then(Value::as_str).map(str::to_owned);
        let now = self.parts.clock.now();
        let mut initial = CodingThread::new(
            &ask.machine,
            id.clone(),
            ask.title.clone(),
            ThreadStatus::Running,
            now,
        );
        initial.project = ask.project.clone().unwrap_or_default();
        initial.doing = Some("Starting".to_owned());
        initial.since = Some(now);
        let ask_preview = asked(&ask.message);
        if !ask_preview.is_empty() {
            initial.ask = Some(ask_preview.clone());
            initial.last_ask = Some(ask_preview);
        }
        initial.account = field("account").or_else(|| ask.account.clone());
        initial.cwd = field("cwd").or_else(|| Some(ask.cwd.clone()));
        initial.branch = field("branch");
        initial.model = field("model").or_else(|| ask.model.clone());
        initial.effort = ask.effort.clone();
        if let Err(error) = self.parts.threads.record(&initial).await {
            tracing::warn!(
                machine = %ask.machine,
                session = %id,
                %error,
                "could not record initial runner session state"
            );
        }
        Ok(Opened {
            turn: field("turn"),
            account: field("account"),
            cwd: field("cwd"),
            branch: field("branch"),
            model: field("model"),
            id,
        })
    }

    /// The model a session on `machine` opens on: `asked` (the session's or its task's), else
    /// the tasks' default. An ACP agent's model (Gemini's) needs a runner that has one: asked
    /// for, one that hasn't is refused; as the default, the session runs on the runner's own.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] for an ACP model asked of a runner with no ACP agent;
    /// [`SessionError::Database`].
    pub async fn model_on(
        &self,
        machine: &str,
        asked: Option<&str>,
    ) -> Result<Option<String>, SessionError> {
        let asked = asked.filter(|asked| !asked.is_empty());
        let default_model = match asked {
            Some(explicit) => Some(explicit.to_owned()),
            None => match self.compute.get() {
                Some(compute) => compute
                    .personal_coding_primary()
                    .await
                    .ok()
                    .flatten()
                    .map(|t| t.model)
                    .filter(|m| !m.is_empty()),
                None => None,
            },
        };
        let Some(model) = default_model else {
            return Ok(None);
        };
        if !is_acp_model(&model, &self.engines(machine).acp_models) || self.runs_acp(machine).await
        {
            return Ok(Some(model));
        }
        if asked.is_some() {
            return Err(SessionError::Refused(format!(
                "{model} runs on an ACP agent, and the runner on {machine} has none (or is too \
                 old to run one)"
            )));
        }
        tracing::info!(%machine, %model, "the tasks' default needs an ACP agent this runner hasn't: its own default instead");
        Ok(None)
    }

    /// Sends a turn to `session` on `machine`, optionally attaching a new authoritative
    /// `ComputeDirective` for cross-provider or account re-pinning.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`] if the runner call fails or rejects the directive.
    pub async fn send_turn_with_directive(
        &self,
        machine: &str,
        id: &str,
        prompt: &str,
        by: &str,
        directive: Option<&api::compute::ComputeDirectiveDto>,
    ) -> Result<Value, SessionError> {
        let mut body = Map::new();
        body.insert("prompt".to_owned(), Value::String(prompt.to_owned()));
        if !by.is_empty() {
            body.insert("by".to_owned(), Value::String(by.to_owned()));
        }
        if let Some(dir) = directive
            && let Ok(val) = serde_json::to_value(dir)
        {
            body.insert("computeDirective".to_owned(), val);
        }
        Ok(self
            .parts
            .api
            .call(
                machine,
                Verb::Post,
                &format!("/sessions/{id}/turns"),
                Some(Value::Object(body)),
            )
            .await?)
    }

    /// One request to `machine`'s runner, for guided engine setup.
    ///
    /// # Errors
    ///
    /// [`RunnerError`].
    pub async fn runner_call(
        &self,
        machine: &str,
        verb: Verb,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, RunnerError> {
        self.parts.api.call(machine, verb, path, body).await
    }

    /// Whether the runner on `machine` says it has an ACP agent (`GET /info`'s `engines`).
    pub(crate) async fn runs_acp(&self, machine: &str) -> bool {
        let Ok(info) = self.parts.api.call(machine, Verb::Get, "/info", None).await else {
            return false;
        };
        info.get("engines")
            .and_then(Value::as_array)
            .is_some_and(|engines| {
                engines.iter().any(|e| {
                    e.get("kind").and_then(Value::as_str) == Some("acp")
                        && e.get("available") == Some(&Value::Bool(true))
                })
            })
    }

    async fn open(
        &self,
        machine: &str,
        body: Map<String, Value>,
    ) -> Result<Map<String, Value>, SessionError> {
        let answer = self
            .parts
            .api
            .call(machine, Verb::Post, "/sessions", Some(Value::Object(body)))
            .await?;
        Ok(object(answer))
    }

    /// The folders on `machine` for the new-session sheet: where to start (no `path`, with the
    /// projects' folders there), or `path`'s folders.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn folders(
        &self,
        machine: &str,
        path: Option<&str>,
    ) -> Result<Map<String, Value>, SessionError> {
        let at = path.filter(|path| !path.is_empty());
        let query = at.map_or_default(|path| format!("?{}", form(&[("path", path)])));
        let mut answer = object(
            self.parts
                .api
                .call(machine, Verb::Get, &format!("/folders{query}"), None)
                .await?,
        );
        if at.is_none() {
            // Projects don't carry runner folders yet: none to put first.
            answer.insert("projects".to_owned(), Value::Array(Vec::new()));
        }
        Ok(answer)
    }

    /// The branches of the repository `cwd` is in, on `machine`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn branches(
        &self,
        machine: &str,
        cwd: &str,
    ) -> Result<Map<String, Value>, SessionError> {
        let query = form(&[("cwd", cwd)]);
        Ok(object(
            self.parts
                .api
                .call(machine, Verb::Get, &format!("/branches?{query}"), None)
                .await?,
        ))
    }

    /// `machine`'s accounts as its runner lists them now, kept (logins left out).
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Database`].
    pub async fn refresh_accounts(&self, machine: &str) -> Result<(), SessionError> {
        let answer = self
            .parts
            .api
            .call(machine, Verb::Get, "/accounts", None)
            .await?;
        let accounts: Vec<AccountUse> = answer
            .get("accounts")
            .and_then(Value::as_array)
            .map_or_default(|list| {
                list.iter()
                    .filter_map(|item| account_of(machine, item))
                    .collect()
            });
        let parsed_engines = parse_engines(&answer, &accounts);
        self.engines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(machine.to_owned(), parsed_engines);
        self.parts
            .usage
            .replace(machine, &accounts, self.parts.clock.now())
            .await?;
        Ok(())
    }

    /// Looks at every runner once: its health, and when it answers, its accounts.
    pub async fn tick(&self) {
        for machine in self.machines() {
            self.tick_one(&machine).await;
        }
    }

    /// Looks at `machine`'s runner once: its health, and when it answers, its accounts.
    pub async fn tick_one(&self, machine: &str) {
        let error = self.parts.api.health(machine).await.err();
        let changed = {
            let mut looks = self.looks.lock().unwrap_or_else(PoisonError::into_inner);
            let look = looks.entry(machine.to_owned()).or_default();
            let error_changed = look.error != error;
            look.error.clone_from(&error);
            let mut at_changed = false;
            if error.is_none() {
                let now = self.parts.clock.now();
                at_changed = look.at != Some(now);
                look.at = Some(now);
            }
            error_changed || at_changed
        };
        if changed && let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
        if error.is_none()
            && let Err(error) = self.refresh_accounts(machine).await
        {
            tracing::debug!(%machine, %error, "a runner's accounts could not be read");
        }
    }

    /// Looks at every runner every `every` until `stop`. It runs with no runner known too: a
    /// runner paired later is looked at from the next tick.
    pub async fn keep_looking(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            self.tick().await;
        }
    }

    /// The `session_read` tool: the session `id`'s last `limit` steps, plainly, after a line
    /// about it.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Malformed`] when the transcript has no steps.
    pub async fn read(&self, id: &SessionId, limit: usize) -> Result<String, SessionError> {
        let machine = self.machine_of(id).await?;
        let answer = self
            .parts
            .api
            .call(
                &machine,
                Verb::Get,
                &format!("/sessions/{id}/transcript?limit={}", limit.min(400)),
                None,
            )
            .await?;
        let Some(events) = answer.get("events").and_then(Value::as_array) else {
            return Err(SessionError::Malformed(
                "the runner's transcript has no steps".to_owned(),
            ));
        };
        let lines: Vec<String> = events.iter().filter_map(step_line).collect();
        let head = answer.get("session").unwrap_or(&Value::Null);
        let account = self
            .account_name(&machine, head.get("account").and_then(Value::as_str))
            .await?
            .unwrap_or_else(|| "null".to_owned());
        let running = if truthy(head.get("running")) {
            ", running"
        } else {
            ""
        };
        let direct = if truthy(head.pointer("/meta/direct")) {
            " (the person's own session)"
        } else {
            ""
        };
        let branch = text(head, "branch")
            .filter(|branch| !branch.is_empty())
            .map_or_default(|branch| format!(" (branch {branch})"));
        Ok(format!(
            "{} [{}{running}]{direct} on the {}'s runner, account {account}, in {}{branch}\n{}",
            js(head.get("title")),
            js(head.get("status")),
            self.place(&machine),
            js(head.get("cwd")),
            lines.join("\n")
        ))
    }
}

/// A transcript step as one plain line (`None` for one that says nothing).
fn step_line(step: &Value) -> Option<String> {
    let field = |key: &str| text(step, key).unwrap_or_default();
    Some(match field("kind").as_str() {
        "user" => format!(
            "[{}] {}",
            text(step, "by").unwrap_or_else(|| by::ASSISTANT.to_owned()),
            clip(&field("text"), 1500)
        ),
        "text" => format!("[agent] {}", clip(&field("text"), 2000)),
        "tool" => {
            let summary = text(step, "summary")
                .filter(|summary| !summary.is_empty())
                .map_or_default(|summary| format!(": {}", clip(&summary, 160)));
            format!("  · {}{summary}", js(step.get("doing")))
        }
        "result" => {
            if !truthy(step.get("error")) {
                return None;
            }
            format!("    ! {}", clip(&field("text"), 300))
        }
        "end" => format!("— turn {} {}", js(step.get("n")), js(step.get("outcome"))),
        "question" => {
            let questions = step
                .get("questions")
                .and_then(Value::as_array)
                .map_or_default(|questions| {
                    questions
                        .iter()
                        .map(|question| {
                            let options = question
                                .get("options")
                                .and_then(Value::as_array)
                                .map_or_default(|options| {
                                    options
                                        .iter()
                                        .map(|option| text(option, "label").unwrap_or_default())
                                        .collect::<Vec<_>>()
                                        .join(" / ")
                                });
                            format!("{} ({options})", js(question.get("question")))
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                });
            format!("[the agent asks the person] {questions}")
        }
        _ => format!("({})", clip(&field("text"), 200)),
    })
}

/// A value as a JavaScript template prints it: `undefined` when it isn't there.
fn js(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

/// A runner's account as it listed it (`{ id, name, scope, order, enabled, loggedIn, email,
/// plan, used5h, used7d, resets5h, resets7d, limitedUntil, limitedWhy, checked, error }`); its
/// login is never kept.
fn account_of(machine: &str, item: &Value) -> Option<AccountUse> {
    let id = text(item, "id").filter(|id| !id.is_empty())?;
    let mut account = AccountUse::new(machine, id.clone(), text(item, "name").unwrap_or(id));
    if let Some(provider) = text(item, "provider").filter(|provider| !provider.is_empty()) {
        account.provider = provider;
    }
    if let Some(scope) = text(item, "scope") {
        account.scope = scope;
    }
    account.opt_in = item.get("optIn").and_then(Value::as_bool) == Some(true);
    account.enabled = item.get("enabled").and_then(Value::as_bool) != Some(false);
    account.logged_in = item.get("loggedIn").and_then(Value::as_bool) == Some(true);
    account.rank = item.get("order").and_then(Value::as_i64);
    account.email = text(item, "email");
    account.plan = text(item, "plan");
    account.used5h = item.get("used5h").and_then(Value::as_f64);
    account.used7d = item.get("used7d").and_then(Value::as_f64);
    let when = |key: &str| text(item, key).and_then(|at| at.parse::<Timestamp>().ok());
    account.resets5h = when("resets5h");
    account.resets7d = when("resets7d");
    account.limited_until = when("limitedUntil");
    account.limited_why = text(item, "limitedWhy");
    account.checked = when("checked");
    account.error = text(item, "error");
    Some(account)
}

fn parse_engines(answer: &Value, accounts: &[AccountUse]) -> RunnerEngines {
    let advert = engine_infos(answer);
    let acp = advert
        .iter()
        .rfind(|engine| engine.kind == api::providers::ProviderDriver::Acp);
    let claude_installed = advert
        .iter()
        .rfind(|engine| engine.kind == api::providers::ProviderDriver::Claude)
        .and_then(|engine| engine.installed);
    let has_claude = accounts.iter().any(|a| a.enabled && a.logged_in);
    RunnerEngines {
        acp: acp.is_some_and(|engine| engine.available),
        acp_models: acp.map_or_default(|engine| engine.models.clone()),
        claude_accounts: Some(has_claude),
        claude_installed,
        advert,
    }
}

/// The engines a runner's info or accounts answer says it has (its `engines`), read leniently:
/// today's [`api::providers::EngineInfo`] rows, and an older runner's, whose ACP agent lists
/// its configured models apart (`extra`, read as more `models`). A row with no `kind` is
/// left out.
#[must_use]
pub fn engine_infos(answer: &Value) -> Vec<api::providers::EngineInfo> {
    answer
        .get("engines")
        .and_then(Value::as_array)
        .map_or_default(|engines| engines.iter().filter_map(engine_info).collect())
}

/// One row of a runner's `engines`, read leniently ([`engine_infos`]).
fn engine_info(engine: &Value) -> Option<api::providers::EngineInfo> {
    let kind = engine
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|kind| !kind.is_empty())?;
    let word = |key: &str| {
        engine
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
    };
    let mut models: Vec<String> = Vec::new();
    for key in ["models", "extra"] {
        let listed = engine.get(key).and_then(Value::as_array);
        for model in listed.into_iter().flatten().filter_map(Value::as_str) {
            if !model.is_empty() && !models.iter().any(|known| known == model) {
                models.push(model.to_owned());
            }
        }
    }
    Some(api::providers::EngineInfo {
        kind: api::providers::ProviderDriver::from(kind),
        available: engine.get("available").and_then(Value::as_bool) == Some(true),
        installed: engine.get("installed").and_then(Value::as_bool),
        version: word("version"),
        command: word("command"),
        models,
    })
}

/// The account `id`'s name: `machine`'s runner's, else another runner's, else the id.
pub(crate) fn name_in(accounts: &[AccountUse], machine: &str, id: &str) -> String {
    accounts
        .iter()
        .find(|account| account.machine == machine && account.id == id)
        .or_else(|| accounts.iter().find(|account| account.id == id))
        .map_or_else(|| id.to_owned(), |account| account.name.clone())
}

/// The room a session belongs to. Rooms don't carry projects yet, so every session is Main's.
fn room_of(_thread: &CodingThread) -> RoomId {
    RoomId::MAIN
}

/// `key`'s text in `value` (a string, or another value as JSON writes it; `None` for null or
/// missing).
pub(crate) fn text(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// The task a session's meta names (`meta.task`: its number, as a number or as text, or its
/// key), if any.
fn task_in(session: &Value) -> Option<TaskId> {
    let named = session.pointer(&format!("/meta/{}", session_meta::TASK))?;
    let number = match named {
        Value::Number(n) => n.as_i64(),
        Value::String(text) => {
            let text = text.trim();
            text.strip_prefix(opensecond_core::task::wire::KEY_PREFIX)
                .unwrap_or(text)
                .parse()
                .ok()
        }
        _ => None,
    }?;
    (number > 0).then(|| TaskId::new(number))
}

/// Whether a JSON value is truthy, as JavaScript reads it.
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

/// The runner's body for the person's new session `ask`, before its title, meta and first
/// message: its folder, account, model, effort and worktree.
fn direct_body(ask: &DirectSession) -> Map<String, Value> {
    let mut body = Map::new();
    body.insert("cwd".to_owned(), Value::String(ask.cwd.clone()));
    // Projects don't carry runner folders yet: a folder belongs to no project.
    body.insert("project".to_owned(), Value::Null);
    for (key, value) in [
        ("account", &ask.account),
        ("model", &ask.model),
        ("effort", &ask.effort),
    ] {
        if let Some(value) = value.as_ref().filter(|value| !value.is_empty()) {
            body.insert(key.to_owned(), Value::String(value.clone()));
        }
    }
    if ask
        .worktree
        .as_ref()
        .is_some_and(|worktree| truthy(Some(worktree)))
    {
        body.insert(
            "worktree".to_owned(),
            ask.worktree.clone().unwrap_or(Value::Null),
        );
    }
    body
}

/// Whether `model` runs on an ACP agent, not Claude Code, when `acp_models` are the models
/// the ACP agent in question lists: one of them, or one of the ACP driver's families
/// ([`opensecond_core::providers::driver_for_model`]).
#[must_use]
pub fn is_acp_model(model: &str, acp_models: &[String]) -> bool {
    crate::services::providers::runs_on_acp(model, acp_models)
}

/// A task call's failure as a session operation's.
fn task_error(error: TaskError) -> SessionError {
    match error {
        TaskError::Db(error) => SessionError::Database(error),
        other => SessionError::Refused(other.to_string()),
    }
}

/// An answer as an object (anything else is `{}`).
fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// `pairs` as a form-encoded query.
pub(crate) fn form(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

/// Whether `id` is a runner session's id as the runners make them: `r-` and 8 hex digits.
#[must_use]
pub fn is_session_id(id: &str) -> bool {
    id.strip_prefix("r-")
        .is_some_and(|hex| hex.len() == 8 && hex.bytes().all(is_lower_hex))
}

/// Whether `b` is a hex digit, lowercase.
fn is_lower_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_reads_as_one_plain_line() {
        assert_eq!(
            step_line(&json!({ "kind": "user", "by": "owner", "text": "Fix  it" })).as_deref(),
            Some("[owner] Fix it")
        );
        assert_eq!(
            step_line(&json!({ "kind": "tool", "doing": "Reading", "summary": "a.rs" })).as_deref(),
            Some("  · Reading: a.rs")
        );
        assert_eq!(step_line(&json!({ "kind": "result", "text": "ok" })), None);
        assert_eq!(
            step_line(&json!({ "kind": "end", "n": 2, "outcome": "completed" })).as_deref(),
            Some("— turn 2 completed")
        );
        assert_eq!(
            step_line(&json!({ "kind": "question", "questions": [
                { "question": "Which?", "options": [{ "label": "A" }, { "label": "B" }] }
            ] }))
            .as_deref(),
            Some("[the agent asks the person] Which? (A / B)")
        );
    }

    #[test]
    fn an_account_drops_its_login() {
        let account = account_of(
            "build",
            &json!({ "id": "a", "name": "A", "loggedIn": true, "login": "secret", "used5h": 12.5,
                     "resets5h": "2026-11-25T10:00:00Z", "enabled": false }),
        )
        .unwrap();
        assert_eq!(account.machine, "build");
        assert!(account.logged_in);
        assert!(!account.enabled);
        assert_eq!(account.used5h, Some(12.5));
        assert!(account.resets5h.is_some());
        assert_eq!(account_of("build", &json!({ "name": "no id" })), None);
    }

    #[test]
    fn a_session_id_is_r_and_8_hex_digits() {
        assert!(is_session_id("r-1a2b3c4d"));
        assert!(!is_session_id("r-1a2b"));
        assert!(!is_session_id("r-1A2B3C4D"));
        assert!(!is_session_id("t-1a2b3c4d"));
    }

    #[test]
    fn only_r_and_lowercase_hex_digits_go_into_a_runner_s_path() {
        for id in ["r-1", "r-1a2b3c4d", "r-0123456789abcdef0123456789abcdef"] {
            assert_eq!(SessionId::parse(id).unwrap().as_str(), id);
        }
        for id in [
            "",
            "r-",
            "1a2b",
            "r-1A2B",
            "r-../jobs/stop?",
            "r-1a/../off#",
            "../files?path=x&",
            "r-1a%2f",
            "r-0123456789abcdef0123456789abcdef0",
        ] {
            assert!(
                matches!(SessionId::parse(id), Err(SessionError::Refused(_))),
                "{id}"
            );
        }
    }
}
