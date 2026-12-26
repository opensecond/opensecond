//! Shared constants, error types, session identifiers, and DTOs for runner sessions.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use opensecond_api as api;
use opensecond_api::chat::ChatFile;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    DbError, MessageBlockStore, MessageStore, MessageTraceStore, RoomStore, SettingStore,
    ThreadStore, UsageStore,
};
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

use super::parse::is_lower_hex;
use crate::services::activity::ActivityLog;
use crate::services::live::LiveHub;
use crate::services::private::PrivatePaths;
use crate::services::runner_api::{RunnerApi, RunnerError};
use crate::services::tasks::TaskService;
use crate::services::threads::ThreadService;
use crate::services::transfer::{TransferError, TransferService};

/// The runner a request names when it names none.
pub const DEFAULT_RUNNER: &str = "runner";

/// How many times a followed session's end is tried to be told before it is logged as lost.
pub(super) const TELL_TRIES: u32 = 3;

/// How long a followed session's end waits before it is tried to be told again.
pub(super) const TELL_AGAIN: Duration = Duration::from_secs(1);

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

/// The person's own new session ([`super::RunnerService::start_direct`]).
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
    /// ([`opensecond_api::wire::session_meta::PARENT`]), whose tasks a session with none of its
    /// own works for.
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

/// The parts [`super::RunnerService`] is built from.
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
    pub(crate) db: opensecond_db::Database,
    pub(crate) rooms: RoomStore,
    pub(crate) messages: MessageStore,
    pub(crate) blocks: MessageBlockStore,
    pub(crate) traces: MessageTraceStore,
    pub(crate) settings: SettingStore,
    pub(crate) live: LiveHub,
    pub(crate) private: PrivatePaths,
    pub(crate) scopes: opensecond_db::ScopeStore,
}

#[derive(Clone, Debug)]
pub(super) struct LiveRelay {
    pub(super) runner_turn: String,
    pub(super) live_turn: u64,
    pub(super) cancel: CancellationToken,
}
