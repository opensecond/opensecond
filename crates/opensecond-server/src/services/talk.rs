//! Saying something in a room, and the assistant's turn that answers it.
//!
//! A message is stored at once and the request answers straight away; the turn runs on its own
//! task, one turn at a time per room, at most [`MAX_WAITING`] per room at once (the one running
//! included). While it runs, the room's live value says what the assistant is doing
//! ([`LiveSink`]); at its end the reply (if any) is stored and the live value goes back to
//! `None`, which the live stream sends as `data: null`. A turn whose assistant fails or panics
//! ends the same way, with a short note in the chat instead of a reply.
//!
//! A restart never loses a turn of the person's. Each of their messages is marked in the
//! database while its turn has not ended ([`TurnMark`]). On shutdown the service first drains
//! ([`TalkService::drain`]): no new turn starts, a turn still waiting gives up its place, and a
//! message said meanwhile is stored without one; both are marked interrupted. The running turns
//! get to finish ([`TalkService::drained`], up to a cap); a turn the shutdown cuts off anyway
//! (the cap reached, or its CLI stopped along with the server) is marked interrupted too, never
//! failed. At the next start [`TalkService::replay`] answers every message so marked, or left
//! waiting by a crash, as if it had just been said: once, and a replay cut off again ends with
//! the failure note. Then the server's own grace ([`TalkService::finish`]) is for what is left.
//!
//! What answers is behind the [`Assistant`] trait: the agent runtime
//! ([`crate::services::claude`], a CLI session per room) when one is configured, [`Silent`]
//! (which answers nothing) otherwise.
//!
//! Besides the person's messages, the server's own events become turns ([`TalkService::post`]):
//! they show in the chat as event lines and reach the assistant as `Event: ...`. A turn can be
//! stopped ([`TalkService::interrupt`], the app's stop button) and every turn stopped at once
//! (pausing). Files the assistant sends during a turn ([`TalkService::send_file`]) go out with
//! its reply; a reply that is exactly `NO_REPLY` puts nothing in the chat (only a line in the
//! activity log). A reply to an event turn reaches the phones only outside quiet hours.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::error::Error;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_api::chat::{ChatMessage, MessageBlock, MessageRef, SuggestedReply};
use opensecond_api::live::{
    LiveActivityGroup, LivePlanItem, LiveStep, LiveStepKind, LiveSubagent, TurnEndReason,
};
use opensecond_api::talk::{BusySendMode, MAX_REPLY_QUOTES, QueuedMessage, QuoteInput};
use opensecond_api::time::Timestamp;
use opensecond_api::trace::TraceSummary;
use opensecond_core::agents::VerifiedIdentity;
use opensecond_core::event::Event;
use opensecond_core::message::{Author, HistoryQuery, Message, NewMessage, ReplyQuote};
use opensecond_core::upload::{FileKind, StoredFile};
use opensecond_core::wake::{PER_WAKE, event_line};
use opensecond_core::{Clock, EventId, FileId, MessageId, QueuedId, RoomId, Token};
use opensecond_db::{
    AgentStore, DbError, EventStore, FileStore, HeldMessage, MessageBlockStore,
    MessageProposalStore, MessageRefStore, MessageStore, MessageTraceStore, QueuedMessageStore,
    RoomStore, SettingKey, SettingStore, SuggestedReplyStore, TaskStore, TurnMark,
};
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::convert::message_from_api;
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::activity::ActivityLog;
use crate::services::learning::LearningService;
use crate::services::live::LiveHub;
use crate::services::live_steps::RecordedTrace;
use crate::services::notes::NoteService;
use crate::services::private::PrivatePaths;
use crate::services::push::PushService;
use crate::services::routines::RoutineService;
use crate::services::uploads::{Attachment, UploadService, describe};

/// Turns a room may have at once, the running one included; one more message is refused.
pub const MAX_WAITING: usize = 8;

/// What the assistant is doing at the start of a turn, before it says otherwise.
const READING: &str = "Reading your new messages";

/// The event line stored when the assistant fails; the cause goes to the log only.
const FAILED: &str = "Something went wrong while answering. Try again.";

/// The event line stored when the owner stops a turn.
const STOPPED: &str = "Stopped.";

/// Setting key storing the persisted busy-send behavior (`"queue"` or `"interrupt"`).
const BUSY_SEND_MODE: SettingKey<BusySendMode> = SettingKey::new("busySendMode");

/// Maximum characters of a queued message shown in the queued messages tray.
const QUEUED_PREVIEW_LENGTH: usize = 140;

/// How long a turn whose assistant was stopped from outside ([`AssistantError::cut_off`]) waits
/// for the shutdown that may have stopped it: a service manager signals the server and its
/// processes at once, and the server may hear of it a moment after the CLI's end.
const CUT_OFF_WAIT: Duration = Duration::from_secs(3);

/// A reply that is only this says the assistant looked and has nothing to say.
pub use opensecond_core::agents::turn_taking::NO_REPLY;

/// The activity line a turn answered with [`NO_REPLY`] leaves (the Lab counts them).
pub const QUIET_TURN_LINE: &str = "Checked · nothing for the owner";

/// Characters of a quoted message the assistant is shown with a reply to it.
const QUOTED_LENGTH: usize = 600;

/// One turn: the message to answer, in its room, with the conversation before it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent turn flags for owner origin, silent NO_REPLY gating, event framing, and fresh session"
)]
#[derive(Clone, Debug)]
pub struct Turn {
    /// The room.
    pub room: RoomId,
    /// The message to answer.
    pub said: Message,
    /// The room's latest page of messages, oldest first, `said` last.
    pub history: Vec<Message>,
    /// The files the person attached to `said`, in the uploads folder (pictures to look at;
    /// [`crate::services::uploads::describe`] words them for a prompt).
    pub files: Vec<Attachment>,
    /// Cancelled when the server starts shutting down: a long turn can save what it has and
    /// end, within the shutdown's grace period, instead of being cut off at its end.
    pub stopping: CancellationToken,
    /// What the assistant is sent: the message (with the one it replies to and its files
    /// described), or `Event: ...` for the server's events.
    pub prompt: String,
    /// The owner's own message started this turn (an event otherwise).
    pub from_owner: bool,
    /// Whether this turn may end silently with [`NO_REPLY`] (true on peer lanes and multi-agent
    /// shared channels, even when triggered by the owner's message).
    pub allow_no_reply: bool,
    /// A server-generated `Event:` turn (watch, check-in, routine), not a person or external channel message.
    pub is_event: bool,
    /// Cancelled when the owner stops this turn or pauses the assistant: the assistant stops
    /// what it is doing and ends the turn.
    pub interrupt: CancellationToken,
    /// The room's token for the MCP endpoint (`Authorization: Bearer ...`); none when it could
    /// not be made.
    pub agent_token: Option<Token>,
    /// Start a fresh agent session instead of resuming the kept one (used by active compaction).
    pub fresh_session: bool,
    /// The session lane it runs on: the room's own, or another Agent's in the room
    /// (ADR 0045).
    pub lane: opensecond_core::execution::ExecutionLaneKey,
}

impl Turn {
    /// Whether streaming output should hold back a leading [`NO_REPLY`] prefix until it diverges.
    #[must_use]
    pub const fn suppress_no_reply(&self) -> bool {
        !self.from_owner || self.allow_no_reply
    }
}

/// Where a turn actually executed, recorded so reply-time file attachment uses the right host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExecutedTarget {
    /// Ran on the server itself (including `serverOnce` turns on a hut-pinned room).
    Local,
    /// Ran on a remote runner hut.
    Hut {
        /// Runner machine name.
        machine: String,
        /// Runner session id, when known.
        session: Option<String>,
    },
}

/// Where an assistant says what it is doing while it works: the room's live value.
#[derive(Clone, Debug)]
pub struct LiveSink {
    hub: LiveHub,
    room: RoomId,
    /// The Agent whose lane this turn runs on, when it is not the room's own.
    lane: Option<String>,
    private: PrivatePaths,
    trace: Arc<Mutex<Option<RecordedTrace>>>,
    executed_target: Arc<Mutex<Option<ExecutedTarget>>>,
}

impl LiveSink {
    /// The sink of `room`'s live value in `hub`.
    #[must_use]
    pub fn new(hub: LiveHub, room: RoomId) -> Self {
        Self {
            hub,
            room,
            lane: None,
            private: PrivatePaths::default(),
            trace: Arc::new(Mutex::new(None)),
            executed_target: Arc::new(Mutex::new(None)),
        }
    }

    /// Sends the turn's steps to `agent`'s own lane in the room, beside the room's own turn,
    /// rather than to the room's own live value.
    #[must_use]
    pub fn on_lane(mut self, agent: impl Into<String>) -> Self {
        self.lane = Some(agent.into());
        self
    }

    /// Attaches the server's private paths so steps touching them drop their detail.
    #[must_use]
    pub fn with_private(mut self, private: PrivatePaths) -> Self {
        self.private = private;
        self
    }

    /// The server's private paths for filtering trace details.
    #[must_use]
    pub(crate) const fn private(&self) -> &PrivatePaths {
        &self.private
    }

    /// Stores the turn's recorded trace for persistence once the answer is saved.
    pub(crate) fn set_trace(&self, trace: RecordedTrace) {
        let mut slot = self.trace.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = Some(trace);
    }

    /// Clears any recorded trace from an earlier retry in the same turn.
    pub(crate) fn clear_trace(&self) {
        let mut slot = self.trace.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = None;
    }

    /// Takes the turn's recorded trace once it finishes.
    #[must_use]
    pub(crate) fn take_trace(&self) -> Option<RecordedTrace> {
        self.trace
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Records where the turn actually executed so `Files:` auto-attach uses the right host.
    pub(crate) fn set_executed_target(&self, target: ExecutedTarget) {
        let mut slot = self
            .executed_target
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = Some(target);
    }

    /// Takes the recorded execution target for this turn, if set.
    #[must_use]
    pub(crate) fn take_executed_target(&self) -> Option<ExecutedTarget> {
        self.executed_target
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Says what the assistant is doing now, in one plain line.
    pub fn doing(&self, step: impl Into<String>) {
        self.hub
            .push_doing_in(self.room, self.lane.as_deref(), step.into());
    }

    /// Shows the turn's trail of steps, grouped summaries, and `doing` as one change, so a
    /// watcher never sees one without the others.
    pub fn activity(
        &self,
        doing: Option<String>,
        steps: &[LiveStep],
        groups: &[LiveActivityGroup],
    ) {
        self.hub
            .push_activity_in(self.room, self.lane.as_deref(), doing, steps, groups);
    }

    /// Updates the turn's live checklist on the room's stream.
    pub fn plan(&self, source: Option<String>, items: &[LivePlanItem]) {
        self.hub
            .push_plan_in(self.room, self.lane.as_deref(), source, items);
    }

    /// Updates active and finished helper subagents on the room's stream.
    pub fn subagents(&self, subagents: &[LiveSubagent]) {
        self.hub
            .push_subagents_in(self.room, self.lane.as_deref(), subagents);
    }

    /// Shows the answer as it is written so far.
    pub fn writing(&self, text: impl Into<String>) {
        self.hub
            .push_delta_in(self.room, self.lane.as_deref(), true, &text.into());
    }

    /// Starts a fresh answer text block on the live stream.
    pub fn text_start(&self) {
        self.hub
            .push_delta_in(self.room, self.lane.as_deref(), true, "");
    }

    /// Appends an incremental reply text delta to the live stream.
    pub fn text_delta(&self, delta: &str) {
        self.hub
            .push_delta_in(self.room, self.lane.as_deref(), false, delta);
    }

    /// Starts a fresh thinking summary block on the live stream.
    pub fn think_start(&self) {
        self.hub
            .push_think_in(self.room, self.lane.as_deref(), true, "", None);
    }

    /// Appends an incremental thinking summary delta to the live stream.
    pub fn think_delta(&self, delta: &str, heading: Option<String>) {
        self.hub
            .push_think_in(self.room, self.lane.as_deref(), false, delta, heading);
    }

    /// Replaces the live thinking summary buffer on the live stream (for cross-chunk secret
    /// redaction or tail capping).
    pub fn think_replace(&self, text: &str, heading: Option<String>) {
        self.hub
            .push_think_in(self.room, self.lane.as_deref(), true, text, heading);
    }
}

/// Why an assistant could not answer.
#[derive(Debug, thiserror::Error)]
#[error("the assistant could not answer")]
pub struct AssistantError {
    #[source]
    cause: Box<dyn Error + Send + Sync>,
    cut_off: bool,
}

impl AssistantError {
    /// The error for an assistant that failed with `cause`.
    pub fn new(cause: impl Error + Send + Sync + 'static) -> Self {
        Self {
            cause: Box::new(cause),
            cut_off: false,
        }
    }

    /// The error for an assistant stopped from outside before it could answer (its CLI was
    /// ended by a signal, as a service manager sends when it stops the server): when the server
    /// is shutting down, the turn is answered again at the next start rather than failed.
    pub fn cut_off(cause: impl Error + Send + Sync + 'static) -> Self {
        Self {
            cause: Box::new(cause),
            cut_off: true,
        }
    }

    /// Whether the assistant was stopped from outside ([`Self::cut_off`]).
    #[must_use]
    pub const fn is_cut_off(&self) -> bool {
        self.cut_off
    }
}

/// What hears each of the owner's messages in a room as soon as it is stored, before the
/// assistant's turn on it starts. Never fails the message.
pub trait OwnerHeard: fmt::Debug + Send + Sync {
    /// The owner just said something in `room` (their latest message there).
    fn heard(&self, room: RoomId) -> BoxFuture<'_, ()>;
}

/// What answers the person: given a turn, the reply's text, or `None` for no reply.
pub trait Assistant: fmt::Debug + Send + Sync {
    /// Answers `turn`, saying on `live` what it is doing meanwhile.
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>>;

    /// Takes `room`'s next answer as its account running out (the `testLimit` setting: a test
    /// of moving to another account). An assistant without accounts ignores it.
    fn test_limit(&self, room: RoomId) {
        let _ = room;
    }

    /// Closes whatever it keeps running between turns (the agent CLI's sessions), and resolves
    /// once it has all ended: the server is stopping, its turns are over. Nothing by default.
    fn close_all(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    /// Closes what has sat idle too long (the agent CLI's room sessions): the server calls it
    /// at every wake tick. Nothing by default.
    fn close_idle(&self) {}

    /// Whether it has something to think with now, so a turn nobody asked for (a routine, a
    /// check-in, the wake rule's) may start; a person's own message is answered either way.
    /// Yes by default.
    fn can_think(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { true })
    }

    /// The accounts its sessions run on, in the order they are tried, each with why it is out
    /// now if it is. None by default (no accounts).
    fn accounts(&self) -> Vec<(String, Option<opensecond_core::failover::Limit>)> {
        Vec::new()
    }

    /// Takes account `id` out of [`Self::accounts`] for as long as it runs: `false` when it
    /// wasn't one of them (and by default, with no accounts).
    fn remove_account(&self, id: &str) -> bool {
        let _ = id;
        false
    }

    /// Open rooms and the accounts their active sessions run on. Empty by default.
    fn open_room_accounts(&self) -> Vec<(RoomId, String)> {
        Vec::new()
    }

    /// Binds [`PoolService`](crate::services::pools::PoolService) for live failover pools and
    /// failover event recording.
    fn use_pools(&self, _pools: crate::services::pools::PoolService) {}

    /// Binds [`ComputeService`](crate::services::compute::ComputeService) for Team Lead target,
    /// option, mode, and active-instance resolution.
    fn use_compute(&self, _compute: crate::services::compute::ComputeService) {}

    /// Drops any cached in-memory runtime session for `room` on manual "Start afresh".
    fn reset_room_session(&self, _room: RoomId) {}

    /// Binds hut turn execution onto an assistant that routes by room target.
    fn use_huts(
        &self,
        _huts: Arc<crate::services::hut_turns::HutAssistant>,
        _targets: crate::services::room_target::RoomTargetService,
    ) {
    }

    /// Reads the default system prompt for `room` so a hut turn gets the same instructions.
    fn room_prompt(&self, _room: RoomId) -> BoxFuture<'_, Result<Option<String>, DbError>> {
        Box::pin(async { Ok(None) })
    }

    /// Binds [`NodeService`](crate::services::nodes::NodeService) for start/compaction context.
    fn use_nodes(&self, _nodes: crate::services::nodes::NodeService) {}

    /// Binds [`RoomContextService`](crate::services::room_context::RoomContextService) so
    /// engines persist and broadcast real per-room context window usage.
    fn use_room_context(&self, _context: crate::services::room_context::RoomContextService) {}
}

/// The assistant until the agent runtime lands: it answers nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Silent;

impl Assistant for Silent {
    fn respond(
        &self,
        _turn: Turn,
        _live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async { Ok(None) })
    }

    /// Nothing: no agent is configured, so nothing wakes it.
    fn can_think(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { false })
    }
}

/// Why a message could not be said, or a room marked seen.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TalkError {
    /// The message is blank once trimmed, and has no files.
    #[error("a blank message")]
    Blank,
    /// The room has [`MAX_WAITING`] turns already.
    #[error("too many messages are waiting in the room")]
    Busy,
    /// The server is shutting down and takes no new turns.
    #[error("the server is shutting down")]
    ShuttingDown,
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
    /// The routine service failed.
    #[error("routines failed: {0}")]
    Routines(#[from] crate::services::routines::RoutineStorageError),
}

/// What became of a message the person sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// It is in the chat: its turn started (or it waits for an offline hut, or the restart).
    Posted(Message),
    /// An earlier turn still runs in its room: it waits in the room's queue, out of the chat,
    /// and joins the chat, as a message of its own, when its turn starts.
    Queued(QueuedId),
}

impl Said {
    /// The message, when it is in the chat already.
    #[must_use]
    pub fn message(&self) -> Option<&Message> {
        match self {
            Self::Posted(message) => Some(message),
            Self::Queued(_) => None,
        }
    }
}

/// How a message the server tells a room is put to its assistant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Framing {
    /// The server's own word: `Event: ...`.
    Event,
    /// A message from an agent's channel, framed already: never the server's word.
    Channel,
}

/// Stores what the person says, runs the assistant's turns, and marks rooms seen.
#[derive(Clone, Debug)]
pub struct TalkService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    messages: MessageStore,
    rooms: RoomStore,
    live: LiveHub,
    clock: Arc<dyn Clock>,
    assistant: Arc<dyn Assistant>,
    stopping: CancellationToken,
    /// Cancelled when the server starts to drain (and with `stopping`): no new turn starts.
    draining: CancellationToken,
    push: PushService,
    tokens: ExecutionTokenRegistry,
    routines: RoutineService,
    activity: ActivityLog,
    refs: MessageRefStore,
    traces: MessageTraceStore,
    proposals: MessageProposalStore,
    suggested_replies: SuggestedReplyStore,
    blocks: MessageBlockStore,
    settings: SettingStore,
    notes: NoteService,
    /// The rooms' events: those waiting ride along with the owner's next turn in their room.
    events: EventStore,
    learning: LearningService,
    /// The Agents: their names, for the slices of other Agents' turns.
    agents: AgentStore,
    /// Task store used to resolve authoritative persisted `thread_work.fence_token`.
    tasks: TaskStore,
    files: FileStore,
    /// The person's messages held back behind a running turn.
    held: QueuedMessageStore,
    uploads: UploadService,
    private: PrivatePaths,
    /// Room target resolver (for holding messages on offline huts).
    targets: OnceLock<crate::services::room_target::RoomTargetService>,
    /// Runner file transfer service (for pulling remote `Files:` and expanding `~/` locally).
    transfer: OnceLock<crate::services::transfer::TransferService>,
    /// Microkernel plugin hook bus bound after construction.
    hooks: OnceLock<crate::plugins::HookBus>,
    /// Where the engine leaves each finished turn's token counts for the after-turn hook.
    turn_usage: OnceLock<crate::services::room_context::RoomContextService>,
    /// What hears each of the owner's messages as soon as it is stored (the guard rails).
    heard: OnceLock<Arc<dyn OwnerHeard>>,
    /// Routes turns between the Agents of a Scope (ADR 0045); without it every room is its own
    /// Agent's alone.
    agent_turns: OnceLock<crate::services::agent_turns::AgentTurns>,
    /// Browser service, used to release a room's browser leases when its turn completes.
    browser: OnceLock<crate::services::browser::BrowserService>,
    /// The owner's messages sent again after they went unanswered, never twice.
    redelivered: Mutex<std::collections::HashSet<MessageId>>,
    tracker: TaskTracker,
    /// Each room's turns: their lock (one runs at a time, in order) and how many there are.
    turns: Mutex<HashMap<RoomId, RoomTurns>>,
    /// Turns not yet ended, every room's: zero when the service is idle.
    in_flight: watch::Sender<usize>,
    /// Replies whose push to the phones has not gone out yet.
    pushing: watch::Sender<usize>,
}

/// A held message of the person's, as its room's queue shows it.
#[derive(Debug)]
struct QueuedUserMeta {
    id: QueuedId,
    /// The tray's one-line preview.
    preview: String,
    /// What it says, whole.
    text: String,
    at: Timestamp,
    /// Its files, for the preview after an edit.
    files: Vec<Attachment>,
}

#[derive(Debug)]
struct QueuedEntry {
    seq: u64,
    user: Option<QueuedUserMeta>,
    cancel: CancellationToken,
}

#[derive(Debug)]
struct RoomTurns {
    active: bool,
    queue: VecDeque<QueuedEntry>,
    next_seq: u64,
    notify: Arc<Notify>,
    count: usize,
    /// The running turn's stop.
    running: Option<CancellationToken>,
    /// Files the assistant sent during the turn, for its reply.
    outbox: Vec<crate::services::reply_files::AttachedFile>,
    /// Tasks the assistant proposed during the turn, for its reply.
    proposals: Vec<crate::services::proposals::ProposalDraft>,
    /// The one-tap answers the assistant offered during the turn, for its reply.
    replies: Vec<SuggestedReply>,
    /// Structured interactive cards attached during the turn, for its reply.
    blocks: Vec<MessageBlock>,
    /// What started the running turn.
    started: Option<TurnStart>,
    /// Server-verified external sender identity for the active inbound channel turn, if any.
    verified_sender: Option<VerifiedIdentity>,
}

impl Default for RoomTurns {
    fn default() -> Self {
        Self {
            active: false,
            queue: VecDeque::new(),
            next_seq: 0,
            notify: Arc::new(Notify::new()),
            count: 0,
            running: None,
            outbox: Vec::new(),
            proposals: Vec::new(),
            replies: Vec::new(),
            blocks: Vec::new(),
            started: None,
            verified_sender: None,
        }
    }
}

enum TurnTicket {
    Active(ActiveTurn),
    Queued { seq: u64, cancel: CancellationToken },
}

/// What waiting on a [`TurnTicket`] came to.
enum Taken {
    /// The room's turn is this one's now.
    Turn(ActiveTurn),
    /// It was cancelled before it started.
    Cancelled,
    /// The server began to stop first.
    Draining,
}

struct ActiveTurn {
    service: TalkService,
    room: RoomId,
    interrupt: CancellationToken,
}

impl Drop for ActiveTurn {
    fn drop(&mut self) {
        if let Some(entry) = self.service.turns().get_mut(&self.room) {
            entry.active = false;
            entry.running = None;
            entry.started = None;
            entry.verified_sender = None;
            entry.notify.notify_waiters();
        }
    }
}

struct QueueGuard {
    service: TalkService,
    room: RoomId,
    seq: u64,
    armed: bool,
}

impl QueueGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for QueueGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Some(entry) = self.service.turns().get_mut(&self.room)
            && let Some(pos) = entry.queue.iter().position(|item| item.seq == self.seq)
        {
            entry.queue.remove(pos);
            entry.notify.notify_waiters();
            self.service.inner.live.notify_room_changed(self.room);
        }
    }
}

/// What started a turn, as the memory tools ask (ADR 0034): what the assistant keeps from a
/// turn the owner didn't start waits for the owner to confirm it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnStart {
    /// The owner's own message (an event otherwise: someone else's message, mail, a voice
    /// note, a scheduled wake).
    pub by_owner: bool,
    /// The message the turn answers.
    pub message: MessageId,
}

/// What the service is built from.
#[derive(Debug)]
pub struct TalkParts {
    /// The messages.
    pub messages: MessageStore,
    /// The rooms.
    pub rooms: RoomStore,
    /// The rooms' live values.
    pub live: LiveHub,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// What answers.
    pub assistant: Arc<dyn Assistant>,
    /// Cancelled when the server starts shutting down.
    pub stopping: CancellationToken,
    /// Where replies are pushed to the phones.
    pub push: PushService,
    /// Scoped execution token registry issuing per-agent MCP tokens.
    pub tokens: ExecutionTokenRegistry,
    /// The quiet hours.
    pub routines: RoutineService,
    /// The activity log.
    pub activity: ActivityLog,
    /// The answers' chips.
    pub refs: MessageRefStore,
    /// The answers' tool traces.
    pub traces: MessageTraceStore,
    /// The tasks the assistant proposed with its answers.
    pub proposals: MessageProposalStore,
    /// The one-tap answers offered with the latest answers.
    pub suggested_replies: SuggestedReplyStore,
    /// Structured interactive cards kept with the assistant's answers.
    pub blocks: MessageBlockStore,
    /// The settings, where each room's last stopped message is kept.
    pub settings: SettingStore,
    /// The owner's quick notes: the new ones ride along with Main's next turn.
    pub notes: NoteService,
    /// The rooms' events: those waiting when the owner's turn starts in their room ride along
    /// with it, so the owner talking never holds the room's news back.
    pub events: EventStore,
    /// The corrections: an owner's message that sounds like one is logged.
    pub learning: LearningService,
    /// The configured agents: no other room's words are put in an agent's room's turns.
    pub agents: AgentStore,
    /// Task store used to resolve authoritative persisted `thread_work.fence_token`.
    pub tasks: TaskStore,
    /// Which files each message came with, for a turn answered again after a restart.
    pub files: FileStore,
    /// The person's messages held back behind a running turn.
    pub held: QueuedMessageStore,
    /// The uploads folder those files are in.
    pub uploads: UploadService,
    /// Paths that never carry tool trace details.
    pub private: PrivatePaths,
}

impl TalkService {
    /// A service from its parts.
    #[must_use]
    pub fn new(parts: TalkParts) -> Self {
        let TalkParts {
            messages,
            rooms,
            live,
            clock,
            assistant,
            stopping,
            push,
            tokens,
            routines,
            activity,
            refs,
            traces,
            proposals,
            suggested_replies,
            blocks,
            settings,
            notes,
            events,
            learning,
            agents,
            tasks,
            files,
            held,
            uploads,
            private,
        } = parts;
        Self {
            inner: Arc::new(Inner {
                messages,
                rooms,
                live,
                clock,
                assistant,
                draining: stopping.child_token(),
                stopping,
                push,
                tokens,
                routines,
                activity,
                refs,
                traces,
                proposals,
                suggested_replies,
                blocks,
                settings,
                notes,
                events,
                learning,
                agents,
                tasks,
                files,
                held,
                uploads,
                private,
                targets: OnceLock::new(),
                transfer: OnceLock::new(),
                hooks: OnceLock::new(),
                turn_usage: OnceLock::new(),
                heard: OnceLock::new(),
                agent_turns: OnceLock::new(),
                browser: OnceLock::new(),
                redelivered: Mutex::default(),
                tracker: TaskTracker::new(),
                turns: Mutex::default(),
                in_flight: watch::Sender::new(0),
                pushing: watch::Sender::new(0),
            }),
        }
    }

    /// `prompt`, with the owner's new quick notes after it when it goes to Main: they ride
    /// along with whatever reaches Main next.
    async fn with_notes(&self, room: RoomId, mut prompt: String) -> String {
        if room == RoomId::MAIN {
            match self.inner.notes.take_new().await {
                Ok(news) => prompt.push_str(&news),
                Err(error) => tracing::warn!(%error, "the new quick notes weren't read"),
            }
        }
        prompt
    }

    /// `prompt` with `room`'s waiting events after it (at most [`PER_WAKE`], oldest first) as
    /// `Event:` lines, for an owner's turn now starting: taken (marked read) in one step, so a
    /// wake never reads them too, and shown in the chat as a wake's are, after the owner's
    /// message. Without it a busy room's news waits until no turn runs or waits there, however
    /// long the owner keeps talking. The events taken, to put back if the assistant never reads
    /// them.
    async fn with_events(&self, room: RoomId, prompt: String) -> (String, Vec<EventId>) {
        let taken: Vec<Event> = match self.inner.events.take_waiting(room, PER_WAKE).await {
            Ok(taken) => taken,
            Err(error) => {
                tracing::warn!(%room, %error, "the room's waiting events weren't read");
                return (prompt, Vec::new());
            }
        };
        if taken.is_empty() {
            return (prompt, Vec::new());
        }
        let lines = taken
            .iter()
            .map(|event| event_line(&event.kind, &event.text))
            .collect::<Vec<_>>()
            .join("\n");
        let shown = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: lines.clone(),
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await;
        match shown {
            Ok(shown) => {
                self.push_chat_message(room, None, &shown, &[], &[], Vec::new(), None)
                    .await;
            }
            Err(error) => {
                tracing::warn!(%room, %error, "the events read with a turn weren't shown");
            }
        }
        tracing::info!(%room, events = taken.len(), "the owner's turn reads the room's waiting events");
        (
            format!("{prompt}\n\nEvent: {lines}"),
            taken.iter().map(|event| event.id).collect(),
        )
    }

    /// Puts the events `taken` for `room`'s turn back to wait, when the assistant never read
    /// them (its turn failed before answering).
    async fn put_back(&self, room: RoomId, taken: &[EventId]) {
        if taken.is_empty() {
            return;
        }
        if let Err(error) = self.inner.events.unhandle(room, taken).await {
            tracing::warn!(%room, %error, "events a failed turn took weren't put back");
        }
    }

    /// Logs what the owner says in `room` as a candidate correction when it sounds like one,
    /// with the assistant's answer before it. Never fails the message.
    async fn notice(&self, room: RoomId, said: &str) {
        let last = match self.inner.messages.last_said(room).await {
            Ok(last) => last
                .filter(|m| m.author == Author::Assistant)
                .map(|m| m.text),
            Err(error) => {
                tracing::warn!(%room, %error, "the last answer wasn't read");
                None
            }
        };
        if let Err(error) = self.inner.learning.notice(said, last.as_deref()).await {
            tracing::warn!(%room, %error, "a correction wasn't logged");
        }
    }

    /// Stores what the person said in `room` and starts the assistant's turn on it. A reply to
    /// a message that doesn't exist is stored as a plain message.
    ///
    /// The room's live value says the assistant is reading as soon as this returns. While a turn
    /// already runs (or waits) in the room, the message waits in the room's queue, out of the
    /// chat ([`Said::Queued`]): it joins the chat when its own turn starts, after whatever the
    /// earlier turns said. Once the server is stopping, the message is stored without a turn and
    /// answered at the next start.
    ///
    /// # Errors
    ///
    /// [`TalkError::Blank`] for a blank message, [`TalkError::Busy`] when the room has
    /// [`MAX_WAITING`] turns, and [`TalkError::Database`].
    pub async fn talk(
        &self,
        room: RoomId,
        text: String,
        reply_to: Option<MessageId>,
    ) -> Result<Said, TalkError> {
        self.talk_with_files(room, text, Vec::new(), reply_to).await
    }

    /// Configured behavior when sending a message while a room is already busy.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn busy_send_mode(&self) -> Result<BusySendMode, TalkError> {
        Ok(self
            .inner
            .settings
            .get(&BUSY_SEND_MODE)
            .await?
            .unwrap_or_default())
    }

    /// Persists the busy-send behavior (`"queue"` or `"interrupt"`).
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn set_busy_send_mode(&self, mode: BusySendMode) -> Result<(), TalkError> {
        self.inner.settings.set(&BUSY_SEND_MODE, &mode).await?;
        Ok(())
    }

    /// User messages currently waiting in `room`'s queue behind an active turn, in execution
    /// order. None of them is in the chat yet.
    #[must_use]
    pub fn queued(&self, room: RoomId) -> Vec<QueuedMessage> {
        self.turns().get(&room).map_or_default(|turns| {
            turns
                .queue
                .iter()
                .filter_map(|item| {
                    item.user.as_ref().map(|meta| QueuedMessage {
                        id: crate::convert::queued_to_api(meta.id),
                        text: meta.preview.clone(),
                        full_text: meta.text.clone(),
                        at: meta.at.clone(),
                    })
                })
                .collect()
        })
    }

    /// Tells `room`'s live stream what its queue is now.
    fn broadcast_queue(&self, room: RoomId) {
        self.inner.live.push_queue(room, self.queued(room));
    }

    /// Drops a waiting message from `room`'s queue before its turn starts: it never reaches the
    /// chat, and a restart does not bring it back. Returns whether it was still waiting.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn cancel_queued(&self, room: RoomId, message: QueuedId) -> Result<bool, TalkError> {
        {
            let mut turns = self.turns();
            let Some(entry) = turns.get_mut(&room) else {
                return Ok(false);
            };
            let Some(pos) = entry
                .queue
                .iter()
                .position(|item| item.user.as_ref().is_some_and(|meta| meta.id == message))
            else {
                return Ok(false);
            };
            if let Some(item) = entry.queue.remove(pos) {
                item.cancel.cancel();
            }
            entry.notify.notify_waiters();
        }
        self.broadcast_queue(room);
        self.inner.held.remove(message).await?;
        Ok(true)
    }

    /// Promotes a queued message to run next in `room` and cleanly interrupts any currently
    /// running turn without appending a `Stopped.` event line. Returns whether the message was
    /// found in the queue.
    #[must_use]
    pub fn run_queued_now(&self, room: RoomId, message: QueuedId) -> bool {
        let (running, started) = {
            let mut turns = self.turns();
            let Some(entry) = turns.get_mut(&room) else {
                return false;
            };
            let Some(pos) = entry
                .queue
                .iter()
                .position(|item| item.user.as_ref().is_some_and(|meta| meta.id == message))
            else {
                return false;
            };
            if pos > 0
                && let Some(item) = entry.queue.remove(pos)
            {
                entry.queue.push_front(item);
            }
            let running = entry.running.clone();
            let started = entry.started;
            entry.notify.notify_waiters();
            (running, started)
        };
        self.broadcast_queue(room);
        if let Some(started) = started
            && started.by_owner
        {
            self.inner
                .redelivered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(started.message);
        }
        if let Some(running) = running {
            running.cancel();
        }
        true
    }

    /// Puts `text` in place of what a waiting message in `room` says, before its turn starts;
    /// its quotes and files stay. Returns whether it was still waiting.
    ///
    /// # Errors
    ///
    /// [`TalkError::Blank`] when `text` is blank and the message has no files or quote comments
    /// to go on, and [`TalkError::Database`].
    pub async fn edit_queued(
        &self,
        room: RoomId,
        message: QueuedId,
        text: String,
    ) -> Result<bool, TalkError> {
        let files = {
            let turns = self.turns();
            let Some(meta) = turns.get(&room).and_then(|entry| {
                entry
                    .queue
                    .iter()
                    .find_map(|item| item.user.as_ref().filter(|meta| meta.id == message))
            }) else {
                return Ok(false);
            };
            meta.files.clone()
        };
        let Some(held) = self.inner.held.get(message).await? else {
            return Ok(false);
        };
        if text.trim().is_empty() && held.files.is_empty() && !any_comment(&held.quotes) {
            return Err(TalkError::Blank);
        }
        // Its turn may start meanwhile: then the edit finds nothing to change, or lands first and
        // the message goes as edited. Either way the chat and the queue agree.
        let Some(held) = self.inner.held.edit(message, text).await? else {
            return Ok(false);
        };
        let quotes = resolve_quotes(&self.inner.messages, held.quotes).await?;
        let preview = queued_preview(&held.text, &quotes, &files);
        let edited = {
            let mut turns = self.turns();
            turns
                .get_mut(&room)
                .and_then(|entry| {
                    entry
                        .queue
                        .iter_mut()
                        .find_map(|item| item.user.as_mut().filter(|meta| meta.id == message))
                })
                .map(|meta| {
                    meta.preview = preview;
                    meta.text = held.text;
                })
                .is_some()
        };
        if edited {
            self.broadcast_queue(room);
        }
        Ok(edited)
    }

    /// [`Self::talk`], with `files` (stored already, and checked: see
    /// [`crate::services::uploads::UploadService::known`]) attached in this order. Text may be
    /// blank when files come with it.
    ///
    /// # Errors
    ///
    /// As [`Self::talk`]; blank is a blank text with no files.
    pub async fn talk_with_files(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        reply_to: Option<MessageId>,
    ) -> Result<Said, TalkError> {
        self.talk_with_files_and_mode(room, text, files, reply_to, None, None)
            .await
    }

    /// [`Self::talk_with_files`], also attaching an optional selected `reply_quote` excerpt
    /// from the replied-to message.
    ///
    /// # Errors
    ///
    /// As [`Self::talk_with_files`].
    pub async fn talk_with_files_and_quote(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        reply_to: Option<MessageId>,
        reply_quote: Option<String>,
    ) -> Result<Said, TalkError> {
        self.talk_with_files_and_mode(room, text, files, reply_to, reply_quote, None)
            .await
    }

    /// [`Self::talk_with_files`] with an optional selected `reply_quote` excerpt and per-message
    /// `mode` override for how sending in a busy room behaves.
    ///
    /// # Errors
    ///
    /// As [`Self::talk`]; blank is a blank text with no files.
    pub async fn talk_with_files_and_mode(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        reply_to: Option<MessageId>,
        reply_quote: Option<String>,
        mode: Option<BusySendMode>,
    ) -> Result<Said, TalkError> {
        let quotes = normalize_quotes(reply_to, reply_quote, Vec::new());
        self.talk_with_files_and_quotes(room, text, files, quotes, mode)
            .await
    }

    /// [`Self::talk_with_files`] with an ordered list of normalized quotes and per-message `mode`
    /// override for how sending in a busy room behaves.
    ///
    /// # Errors
    ///
    /// As [`Self::talk`]; blank is a blank text with no files.
    pub async fn talk_with_files_and_quotes(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        quotes: Vec<ReplyQuote>,
        mode: Option<BusySendMode>,
    ) -> Result<Said, TalkError> {
        if text.trim().is_empty() && files.is_empty() && !any_comment(&quotes) {
            return Err(TalkError::Blank);
        }
        let slot = if self.is_draining() {
            None
        } else {
            Some(self.reserve(room)?)
        };
        let messages = &self.inner.messages;
        self.notice(room, &text).await;
        // Read before the message is stored: once it is marked waiting, nothing may fail
        // before its turn starts, or the mark would outlive it and be replayed at a restart.
        let resolved_quotes = resolve_quotes(messages, quotes).await?;
        let persisted_quotes: Vec<ReplyQuote> = resolved_quotes
            .iter()
            .map(|(_, quote)| quote.clone())
            .collect();
        let mode = match mode {
            Some(mode) => mode,
            None => self.busy_send_mode().await?,
        };
        let offline = self.offline_hut(room).await?;
        let ids: Vec<FileId> = files.iter().map(|file| file.file.id).collect();
        let slot = match slot {
            Some(slot) if !offline && self.waits(room) => {
                let held = self
                    .inner
                    .held
                    .hold(room, text, &persisted_quotes, &ids, self.inner.clock.now())
                    .await?;
                // The person answered: any one-tap answers offered before are stale.
                crate::services::suggested_replies::clear(&self.inner.suggested_replies, room)
                    .await;
                self.hold_turn(room, &held, &resolved_quotes, files, slot, mode);
                return Ok(Said::Queued(held.id));
            }
            slot => slot,
        };
        let said = messages
            .append_with_files_and_quotes(
                NewMessage {
                    room,
                    author: Author::User,
                    text,
                    reply_to: persisted_quotes.first().map(|q| q.target),
                },
                &ids,
                &persisted_quotes,
                self.inner.clock.now(),
            )
            .await?;
        // The person answered: any one-tap answers offered before are stale.
        crate::services::suggested_replies::clear(&self.inner.suggested_replies, room).await;
        if let Some(heard) = self.inner.heard.get() {
            heard.heard(room).await;
        }
        let stored_files: Vec<StoredFile> = files.iter().map(|file| file.file.clone()).collect();
        let Some(slot) = slot else {
            tracing::info!(
                %room,
                message = %said.id,
                "the server is stopping: the message is answered after the restart"
            );
            self.mark(&[said.id], Some(TurnMark::Interrupted)).await;
            self.push_chat_message(
                room,
                None,
                &said,
                &resolved_quotes,
                &stored_files,
                Vec::new(),
                None,
            )
            .await;
            return Ok(Said::Posted(said));
        };
        self.mark(&[said.id], Some(TurnMark::Waiting)).await;
        if offline {
            self.push_chat_message(
                room,
                None,
                &said,
                &resolved_quotes,
                &stored_files,
                Vec::new(),
                None,
            )
            .await;
            return Ok(Said::Posted(said));
        }
        self.route_and_start(
            room,
            said,
            &resolved_quotes,
            files,
            &stored_files,
            slot,
            mode,
        )
        .await
    }

    /// Routes `said` between the room's Agents (ADR 0045), then starts the room's own turn when
    /// its own Agent answers it, and the other Agents' turns.
    #[expect(
        clippy::too_many_arguments,
        reason = "the stored message with its quotes, files and turn ticket, as the turn needs"
    )]
    async fn route_and_start(
        &self,
        room: RoomId,
        said: Message,
        resolved_quotes: &[(Message, ReplyQuote)],
        files: Vec<Attachment>,
        stored_files: &[StoredFile],
        slot: Slot,
        mode: BusySendMode,
    ) -> Result<Said, TalkError> {
        let mut routed = self.route(room, &said).await;
        if !routed.own_answers {
            drop(slot);
            self.post_for_others(room, &said, resolved_quotes, stored_files, routed)
                .await;
            return Ok(Said::Posted(said));
        }
        let own_slice = routed.own_slice.take();
        self.start_user_turn(
            room,
            &said,
            resolved_quotes,
            files,
            stored_files,
            slot,
            mode,
            own_slice,
        )
        .await;
        self.after_routing(room, &said, routed);
        Ok(Said::Posted(said))
    }

    /// Whether the Space's memory (the owner's profile, facts and recall) may go into a turn in
    /// `room`: not when someone outside the Space can read it (ADR 0045). Yes without a router.
    async fn space_memory_allowed(&self, room: RoomId) -> bool {
        let Some(turns) = self.inner.agent_turns.get() else {
            return true;
        };
        match turns.scopes().space_memory_allowed(room).await {
            Ok(allowed) => allowed,
            Err(error) => {
                tracing::warn!(%room, %error, "the Scope's audience wasn't read: no Space memory");
                false
            }
        }
    }

    /// `said` only other Agents answer (it mentions them, or the room's own Agent waits to be
    /// mentioned): it is in the chat, and the room's own turn doesn't run.
    async fn post_for_others(
        &self,
        room: RoomId,
        said: &Message,
        resolved_quotes: &[(Message, ReplyQuote)],
        stored_files: &[StoredFile],
        routed: crate::services::agent_turns::Routed,
    ) {
        self.mark(&[said.id], None).await;
        self.push_chat_message(
            room,
            None,
            said,
            resolved_quotes,
            stored_files,
            Vec::new(),
            None,
        )
        .await;
        self.after_routing(room, said, routed);
    }

    /// Pushes an agent-posted room message to live clients and runs multi-agent turn routing
    /// (including same-Space `@mention` resolution), returning whether the room's own agent
    /// should answer it.
    pub async fn dispatch_agent_post(&self, room: RoomId, said: &Message) -> bool {
        self.push_chat_message(room, None, said, &[], &[], Vec::new(), None)
            .await;
        let routed = self.route(room, said).await;
        let own = routed.own_answers;
        self.after_routing(room, said, routed);
        own
    }

    /// Routes `said`, just written in `room`, between the room's Agents; the room's own Agent
    /// alone when there is no router or it fails.
    async fn route(&self, room: RoomId, said: &Message) -> crate::services::agent_turns::Routed {
        let Some(turns) = self.inner.agent_turns.get() else {
            return crate::services::agent_turns::Routed::own_only();
        };
        match turns.route(room, said).await {
            Ok(routed) => routed,
            Err(error) => {
                tracing::warn!(%room, message = %said.id, %error, "the Agents' turns weren't routed");
                crate::services::agent_turns::Routed::own_only()
            }
        }
    }

    /// Acts on what routing `said` decided besides the room's own turn: the lines for the person
    /// (an Agent to add, the agents paused), other Agents' turns, and `listen` Agents' gate.
    fn after_routing(
        &self,
        room: RoomId,
        said: &Message,
        routed: crate::services::agent_turns::Routed,
    ) {
        let lines: Vec<String> = routed
            .asks
            .iter()
            .cloned()
            .chain(
                routed
                    .pause_line
                    .then(|| opensecond_agent_turn::AGENTS_PAUSED_LINE.to_owned()),
            )
            .collect();
        if lines.is_empty() && routed.starts.is_empty() && routed.listening.is_empty() {
            return;
        }
        let had_own = routed.own_answers;
        let had_starts = !routed.starts.is_empty();
        let service = self.clone();
        let said = said.clone();
        self.inner.tracker.spawn(async move {
            for line in lines {
                service.note_line(room, line).await;
            }
            for (idx, start) in routed.starts.into_iter().enumerate() {
                service.spawn_lane_turn(start, !had_own && idx == 0);
            }
            if routed.listening.is_empty() {
                return;
            }
            let Some(turns) = service.inner.agent_turns.get() else {
                return;
            };
            match turns.listen(room, &said, &routed.listening).await {
                Ok(starts) => {
                    for (idx, start) in starts.into_iter().enumerate() {
                        service.spawn_lane_turn(start, !had_own && !had_starts && idx == 0);
                    }
                }
                Err(error) => tracing::warn!(%room, %error, "the listening Agents weren't routed"),
            }
        });
    }

    /// A line from the server in `room`'s chat, with no turn.
    async fn note_line(&self, room: RoomId, text: String) {
        match self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text,
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await
        {
            Ok(line) => {
                self.push_chat_message(room, None, &line, &[], &[], Vec::new(), None)
                    .await;
            }
            Err(error) => tracing::warn!(%room, %error, "a line for the Agents wasn't written"),
        }
    }

    /// Runs another Agent's turn on its own lane, then the turns it leads to.
    fn spawn_lane_turn(
        &self,
        start: crate::services::agent_turns::LaneStart,
        run_plugin_context: bool,
    ) {
        let service = self.clone();
        self.inner
            .tracker
            .spawn(async move { service.lane_turn(start, run_plugin_context).await });
    }

    /// One turn of another Agent than the room's own, on its own lane (ADR 0045): it reads its
    /// unread slice, its reply (if it has one) goes in the chat at its hop, and its cursor moves
    /// only when it replied or said `NO_REPLY` (a failed or cut-off turn is read again).
    #[expect(
        clippy::too_many_lines,
        reason = "executes one multi-agent lane turn with scoped identity token and attribution"
    )]
    async fn lane_turn(
        &self,
        start: crate::services::agent_turns::LaneStart,
        run_plugin_context: bool,
    ) {
        use opensecond_agent_turn::TurnOutcome;

        let Some(turns) = self.inner.agent_turns.get().cloned() else {
            return;
        };
        let room = start.room;
        let prompt = self.lane_prompt(&turns, &start).await;
        let prompt = if run_plugin_context {
            self.with_plugin_context(room, start.trigger.id, start.trigger.text.clone(), prompt)
                .await
        } else {
            prompt
        };
        let (space_id, thread_id, fence_token) = self.execution_scope_for(room).await;
        let lane_identity = ExecutionTokenRegistry::chat_identity(
            start.agent.clone(),
            space_id,
            room,
            thread_id,
            fence_token,
            start.lane.clone(),
        );
        let agent_token = self
            .inner
            .tokens
            .issue_or_reuse_chat(
                lane_identity,
                opensecond_core::execution::EndpointKind::Room,
                None,
                None,
            )
            .ok();
        let turn = Turn {
            room,
            said: start.trigger.clone(),
            history: Vec::new(),
            files: Vec::new(),
            stopping: self.inner.stopping.child_token(),
            prompt,
            from_owner: start.trigger.author == Author::User,
            allow_no_reply: true,
            is_event: false,
            interrupt: CancellationToken::new(),
            agent_token,
            fresh_session: false,
            lane: start.lane.clone(),
        };
        // Its steps go to its own lane of the room's stream, beside the room's own turn (only
        // streams that keep a live turn per Agent hear of them).
        let agent = self.live_agent(room, Some(&start.agent)).await;
        let lane_turn = self.inner.live.begin_lane_turn(
            room,
            &agent,
            crate::convert::timestamp_to_api(self.inner.clock.now()),
            Some(READING.to_owned()),
        );
        let sink = LiveSink::new(self.inner.live.clone(), room)
            .on_lane(agent.id.clone())
            .with_private(self.inner.private.clone());
        let assistant = Arc::clone(&self.inner.assistant);
        let answered = self
            .inner
            .tracker
            .spawn(async move { assistant.respond(turn, sink).await })
            .await;
        let mut replied = None;
        let mut reply_meta = None;
        let outcome = match answered {
            Ok(Ok(Some(text)))
                if !text.trim().is_empty()
                    && !opensecond_core::agents::turn_taking::is_no_reply(&text) =>
            {
                match self
                    .commit_lane_reply(&turns, &start, lane_turn, text.trim())
                    .await
                {
                    Ok(reply) => {
                        reply_meta =
                            Some((reply, opensecond_core::message::preview(text.trim(), 240)));
                        replied = Some(crate::convert::message_to_api(reply));
                        TurnOutcome::Replied
                    }
                    Err(error) => {
                        tracing::warn!(%room, agent = %start.agent, %error, "an Agent's reply wasn't kept");
                        TurnOutcome::Failed
                    }
                }
            }
            Ok(Ok(_)) => TurnOutcome::NoReply,
            Ok(Err(error)) if error.is_cut_off() => TurnOutcome::Interrupted,
            Ok(Err(error)) => {
                tracing::warn!(%room, agent = %start.agent, error = %error_chain(&error), "an Agent's turn failed");
                TurnOutcome::Failed
            }
            Err(_) => TurnOutcome::Failed,
        };
        let reason = match outcome {
            TurnOutcome::Replied => TurnEndReason::Replied,
            TurnOutcome::NoReply => TurnEndReason::NoReply,
            TurnOutcome::Interrupted => TurnEndReason::Stopped,
            TurnOutcome::Failed => TurnEndReason::Failed,
        };
        self.inner
            .live
            .end_lane_turn(room, &agent.id, lane_turn, reason, replied);
        if run_plugin_context {
            self.emit_lane_after_turn(room, start.trigger.id, reply_meta, outcome);
        }
        match turns.finish(&start.key, outcome).await {
            Ok(next) => next
                .into_iter()
                .for_each(|next| self.spawn_lane_turn(next, false)),
            Err(error) => tracing::warn!(%room, %error, "an Agent's lane wasn't freed"),
        }
    }

    fn emit_lane_after_turn(
        &self,
        room: RoomId,
        prompt_message_id: MessageId,
        reply: Option<(MessageId, String)>,
        outcome: opensecond_agent_turn::TurnOutcome,
    ) {
        let plugin_outcome = match outcome {
            opensecond_agent_turn::TurnOutcome::Replied => {
                opensecond_plugin_sdk::TurnOutcome::Replied
            }
            opensecond_agent_turn::TurnOutcome::NoReply => {
                opensecond_plugin_sdk::TurnOutcome::NoReply
            }
            opensecond_agent_turn::TurnOutcome::Interrupted => {
                opensecond_plugin_sdk::TurnOutcome::Stopped
            }
            opensecond_agent_turn::TurnOutcome::Failed => {
                opensecond_plugin_sdk::TurnOutcome::Failed
            }
        };
        let (reply_id, reply_preview) = match reply {
            Some((id, preview)) => (Some(id), (!preview.is_empty()).then_some(preview)),
            None => (None, None),
        };
        self.emit_after_turn(
            room,
            prompt_message_id,
            reply_id,
            plugin_outcome,
            reply_preview,
            0,
        );
    }

    /// The prompt of a lane turn: shared-channel roster context (when multi-agent) followed by
    /// its unread slice, each line with who wrote it.
    async fn lane_prompt(
        &self,
        turns: &crate::services::agent_turns::AgentTurns,
        start: &crate::services::agent_turns::LaneStart,
    ) -> String {
        let names: BTreeMap<_, _> = self
            .inner
            .agents
            .list()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|agent| (agent.id, agent.name))
            .collect();
        let ids: Vec<MessageId> = start.slice.iter().map(|m| m.id).collect();
        let hops = turns.scopes().store().hops(&ids).await.unwrap_or_default();
        let name = match self.inner.rooms.get(start.room).await {
            Ok(Some(room)) => room.name,
            _ => String::from("this conversation"),
        };
        let slice = crate::services::agent_turns::slice_prompt(start, &name, &names, &hops);
        match turns
            .channel_context(start.room, &start.agent, &name)
            .await
            .ok()
            .flatten()
        {
            Some(ctx) => format!("{ctx}\n\n{slice}"),
            None => slice,
        }
    }

    /// Keeps a lane turn's reply: in the chat, at its hop, then routed (it may mention another
    /// Agent).
    async fn commit_lane_reply(
        &self,
        turns: &crate::services::agent_turns::AgentTurns,
        start: &crate::services::agent_turns::LaneStart,
        lane_turn: u64,
        text: &str,
    ) -> Result<MessageId, TalkError> {
        let room = start.room;
        let masked = opensecond_core::guard::key_mask::mask(text, &[], None);
        let reply = self
            .inner
            .messages
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: masked,
                    reply_to: None,
                },
                Some(&start.agent),
                start.reply_hop,
                None,
                self.inner.clock.now(),
            )
            .await?;
        turns
            .record_hop(reply.id, &start.agent, start.reply_hop)
            .await?;
        self.push_chat_message(room, Some(lane_turn), &reply, &[], &[], Vec::new(), None)
            .await;
        let mut routed = self.route(room, &reply).await;
        if routed.own_answers {
            let own_slice = routed.own_slice.take();
            self.wake_own(room, &reply, own_slice);
        }
        self.after_routing(room, &reply, routed);
        Ok(reply.id)
    }

    /// The Agent a live turn in `room` belongs to, for the live stream: `lane`'s Agent, else the
    /// room's own; named as the Agents list names it.
    async fn live_agent(
        &self,
        room: RoomId,
        lane: Option<&opensecond_core::agents::AgentId>,
    ) -> crate::services::live::LiveAgent {
        let id = match lane {
            Some(agent) => agent.clone(),
            None => match self.inner.agent_turns.get() {
                Some(turns) => turns.scopes().snapshot().await.map_or(
                    opensecond_core::agents::AgentId::MAIN,
                    |snapshot| {
                        snapshot
                            .dm_agent(room)
                            .unwrap_or(opensecond_core::agents::AgentId::MAIN)
                    },
                ),
                None => opensecond_core::agents::AgentId::MAIN,
            },
        };
        let name = match self.inner.agents.get(&id).await {
            Ok(Some(agent)) => Some(agent.name),
            _ => None,
        };
        crate::services::live::LiveAgent::new(id.as_str(), name)
    }

    /// The room's own Agent takes a turn on another Agent's `message` that mentions it, on the
    /// room's own turns (after any running one).
    fn wake_own(
        &self,
        room: RoomId,
        message: &Message,
        own_slice: Option<crate::services::agent_turns::OwnSlice>,
    ) {
        if self.is_draining() {
            return;
        }
        let Ok(slot) = self.reserve(room) else {
            return;
        };
        let start = Start {
            prompt: format!(
                "Another agent in this conversation mentioned you:\n{}\n\nAnswer it here if it \
                 needs you; otherwise answer NO_REPLY.",
                message.text
            ),
            from_owner: false,
            is_event: false,
            doing: READING.to_owned(),
            marks: Vec::new(),
            replay: false,
            verified_sender: None,
            own_routing: OwnRouting::Routed(own_slice),
        };
        let ticket = self.enqueue_system(room);
        let turn = self.clone();
        let message = message.clone();
        self.inner
            .tracker
            .spawn(async move { turn.run(message, Vec::new(), slot, start, ticket).await });
    }

    /// Completes the room's own Agent's router lane and updates its cursor before the next queued
    /// turn on the room begins.
    async fn finish_own_lane(
        &self,
        room: RoomId,
        trigger: MessageId,
        outcome: opensecond_agent_turn::TurnOutcome,
    ) {
        let Some(turns) = self.inner.agent_turns.get() else {
            return;
        };
        if let Err(error) = turns.finish_own(room, trigger, outcome).await {
            tracing::warn!(%room, %error, "the room's own lane wasn't freed");
        }
    }

    /// Records the hop for an own-lane reply and routes it to any mentioned peers.
    fn route_own_reply(&self, room: RoomId, trigger: MessageId, reply: MessageId) {
        let Some(turns) = self.inner.agent_turns.get().cloned() else {
            return;
        };
        let service = self.clone();
        self.inner.tracker.spawn(async move {
            let hop = turns.reply_hop(trigger).await.unwrap_or(1);
            if hop > 1 {
                let own = turns.scopes().snapshot().await.map_or(
                    opensecond_core::agents::AgentId::MAIN,
                    |snapshot| {
                        snapshot
                            .dm_agent(room)
                            .unwrap_or(opensecond_core::agents::AgentId::MAIN)
                    },
                );
                if let Err(error) = turns.record_hop(reply, &own, hop).await {
                    tracing::warn!(%room, %error, "a reply's hop wasn't kept");
                }
            }
            let Ok(Some(message)) = service.inner.messages.get(reply).await else {
                return;
            };
            let routed = service.route(room, &message).await;
            service.after_routing(room, &message, routed);
        });
    }

    /// Builds the own-lane turn prompt with shared-channel roster context and any unseen
    /// intermediate messages when the room has more than one enabled agent. Single-agent rooms
    /// keep `start.prompt` untouched.
    async fn own_prompt(
        &self,
        room: RoomId,
        said: &Message,
        actor_agent_id: &opensecond_core::agents::AgentId,
        start: &Start,
    ) -> (String, bool) {
        let Some(turns) = self.inner.agent_turns.get() else {
            return (start.prompt.clone(), false);
        };
        let room_name = match self.inner.rooms.get(room).await {
            Ok(Some(found)) => found.name,
            _ => String::from("this conversation"),
        };
        let Some(channel_ctx) = turns
            .channel_context(room, actor_agent_id, &room_name)
            .await
            .ok()
            .flatten()
        else {
            return (start.prompt.clone(), false);
        };
        let own_slice = match &start.own_routing {
            OwnRouting::Routed(Some(slice)) => Some(slice.clone()),
            OwnRouting::Routed(None) => turns.resume_own(room, said).await.ok().flatten(),
            OwnRouting::Unrouted => None,
        };
        let mut parts = vec![channel_ctx];
        if start.from_owner {
            if let Some(slice) = own_slice.as_ref()
                && (slice.elided.is_some() || slice.slice.iter().any(|m| m.id != said.id))
            {
                let (names, hops) = self.slice_meta(turns, &slice.slice).await;
                if let Some(earlier) = crate::services::agent_turns::earlier_slice_prompt(
                    slice, said.id, &room_name, &names, &hops,
                ) {
                    parts.push(earlier);
                }
            }
            parts.push(start.prompt.clone());
        } else if matches!(start.own_routing, OwnRouting::Routed(_)) {
            if let Some(slice) = own_slice.as_ref() {
                let (names, hops) = self.slice_meta(turns, &slice.slice).await;
                parts.push(crate::services::agent_turns::own_unread_slice_prompt(
                    slice, &room_name, &names, &hops,
                ));
            } else {
                parts.push(start.prompt.clone());
            }
        } else {
            parts.push(start.prompt.clone());
        }
        (parts.join("\n\n"), true)
    }

    async fn slice_meta(
        &self,
        turns: &crate::services::agent_turns::AgentTurns,
        slice: &[Message],
    ) -> (
        BTreeMap<opensecond_core::agents::AgentId, String>,
        BTreeMap<MessageId, (opensecond_core::agents::AgentId, u32)>,
    ) {
        let names: BTreeMap<_, _> = self
            .inner
            .agents
            .list()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|agent| (agent.id, agent.name))
            .collect();
        let ids: Vec<MessageId> = slice.iter().map(|m| m.id).collect();
        let hops = turns.scopes().store().hops(&ids).await.unwrap_or_default();
        (names, hops)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "packages the persisted user message, resolved reply quotes, attachments, and turn ticket together"
    )]
    async fn start_user_turn(
        &self,
        room: RoomId,
        said: &Message,
        resolved_quotes: &[(Message, ReplyQuote)],
        files: Vec<Attachment>,
        stored_files: &[StoredFile],
        slot: Slot,
        mode: BusySendMode,
        own_slice: Option<crate::services::agent_turns::OwnSlice>,
    ) {
        let ticket = self.enqueue_turn(room, None, mode);
        self.push_chat_message(
            room,
            None,
            said,
            resolved_quotes,
            stored_files,
            Vec::new(),
            None,
        )
        .await;
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(READING);
        }
        let prompt = format!(
            "{}{}{}",
            replying_to_quotes(resolved_quotes),
            said.text,
            describe(&files)
        );
        let turn = self.clone();
        let message = said.clone();
        let start = Start {
            prompt,
            from_owner: true,
            is_event: false,
            doing: READING.to_owned(),
            marks: vec![said.id],
            replay: false,
            verified_sender: None,
            own_routing: OwnRouting::Routed(own_slice),
        };
        self.inner
            .tracker
            .spawn(async move { turn.run(message, files, slot, start, ticket).await });
    }

    /// Whether a turn runs or waits in `room` already: a message of the person's sent now
    /// waits for it, held out of the chat.
    fn waits(&self, room: RoomId) -> bool {
        self.turns()
            .get(&room)
            .is_some_and(|entry| entry.active || !entry.queue.is_empty())
    }

    /// Puts the held message `held` in `room`'s queue (where `mode` says) and starts the task
    /// that writes it to the chat and answers it once its turn starts.
    fn hold_turn(
        &self,
        room: RoomId,
        held: &HeldMessage,
        resolved_quotes: &[(Message, ReplyQuote)],
        files: Vec<Attachment>,
        slot: Slot,
        mode: BusySendMode,
    ) {
        let meta = QueuedUserMeta {
            id: held.id,
            preview: queued_preview(&held.text, resolved_quotes, &files),
            text: held.text.clone(),
            at: crate::convert::timestamp_to_api(held.created_at),
            files,
        };
        let ticket = self.enqueue_turn(room, Some(meta), mode);
        self.broadcast_queue(room);
        let turn = self.clone();
        let id = held.id;
        self.inner
            .tracker
            .spawn(async move { turn.run_held(room, id, slot, ticket).await });
    }

    /// The held message `id`'s turn: once it starts, the message is written to the chat (after
    /// whatever the turns before it said) and answered. Cancelled first, it leaves nothing; cut
    /// off by a shutdown first, it stays held, and the next start answers it.
    async fn run_held(self, room: RoomId, id: QueuedId, _slot: Slot, ticket: TurnTicket) {
        let active = match self.take_turn(room, ticket).await {
            Taken::Turn(active) if !self.is_draining() => active,
            Taken::Turn(_) | Taken::Draining => {
                tracing::info!(
                    %room,
                    queued = %id,
                    "shutting down: a held message is answered after the restart"
                );
                return;
            }
            Taken::Cancelled => {
                tracing::info!(%room, queued = %id, "cancelled a held message before its turn");
                return;
            }
        };
        let said = match self
            .inner
            .held
            .promote(id, self.inner.clock.now(), Some(TurnMark::Waiting))
            .await
        {
            Ok(Some(said)) => said,
            Ok(None) => {
                tracing::info!(%room, queued = %id, "a held message was gone when its turn came");
                return;
            }
            Err(error) => {
                tracing::warn!(%room, queued = %id, %error, "a held message wasn't written to the chat");
                return;
            }
        };
        self.broadcast_queue(room);
        // The person's message comes after the earlier answer: one-tap answers it offered are stale.
        crate::services::suggested_replies::clear(&self.inner.suggested_replies, room).await;
        let (resolved_quotes, files) = match self.loaded(&said).await {
            Ok(loaded) => loaded,
            Err(error) => {
                tracing::warn!(%room, message = %said.id, %error, "a held message's quotes or files weren't read");
                (Vec::new(), Vec::new())
            }
        };
        let stored_files: Vec<StoredFile> = files.iter().map(|file| file.file.clone()).collect();
        self.push_chat_message(
            room,
            None,
            &said,
            &resolved_quotes,
            &stored_files,
            Vec::new(),
            None,
        )
        .await;
        let own_routing = if self.inner.agent_turns.get().is_some() {
            let mut routed = self.route(room, &said).await;
            if !routed.own_answers {
                drop(active);
                self.mark(&[said.id], None).await;
                self.after_routing(room, &said, routed);
                return;
            }
            let own_slice = routed.own_slice.take();
            self.after_routing(room, &said, routed);
            OwnRouting::Routed(own_slice)
        } else {
            OwnRouting::Unrouted
        };
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(READING);
        }
        let start = Start {
            prompt: format!(
                "{}{}{}",
                replying_to_quotes(&resolved_quotes),
                said.text,
                describe(&files)
            ),
            from_owner: true,
            is_event: false,
            doing: READING.to_owned(),
            marks: vec![said.id],
            replay: false,
            verified_sender: None,
            own_routing,
        };
        self.answer_turn(said, files, start, active).await;
    }

    /// The quotes and files `said` was written with.
    async fn loaded(
        &self,
        said: &Message,
    ) -> Result<(Vec<(Message, ReplyQuote)>, Vec<Attachment>), DbError> {
        let quotes = load_resolved_quotes(&self.inner.messages, std::slice::from_ref(said))
            .await?
            .remove(&said.id)
            .unwrap_or_default();
        let files = self
            .inner
            .files
            .of_messages(&[said.id])
            .await?
            .remove(&said.id)
            .unwrap_or_default()
            .into_iter()
            .map(|file| Attachment {
                path: self.inner.uploads.path_of(&file),
                file,
            })
            .collect();
        Ok((quotes, files))
    }

    /// At start, after [`Self::replay`]: puts every message still held when the server last
    /// stopped back in its room's queue, oldest first, to be answered in turn. One held longer
    /// than an hour (`REPLAY_WITHIN`) goes to the chat unanswered, as an old turn mark is settled;
    /// one in a room whose hut is offline goes to the chat to wait for it. How many were put
    /// back in a queue.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`]; [`TalkError::Busy`] when a room's queue is full.
    pub async fn resume_held(&self) -> Result<usize, TalkError> {
        let now = self.inner.clock.now();
        let mut resumed = 0;
        for held in self.inner.held.all().await? {
            let room = held.room;
            if now.duration_since(held.created_at) > REPLAY_WITHIN {
                tracing::info!(%room, queued = %held.id, "an old held message goes to the chat unanswered");
                self.post_held(&held, None).await?;
                continue;
            }
            if self.offline_hut(room).await? {
                self.post_held(&held, Some(TurnMark::Waiting)).await?;
                continue;
            }
            let quotes = resolve_quotes(&self.inner.messages, held.quotes.clone()).await?;
            let files = self
                .inner
                .files
                .by_ids(&held.files)
                .await?
                .into_iter()
                .map(|file| Attachment {
                    path: self.inner.uploads.path_of(&file),
                    file,
                })
                .collect();
            let slot = self.reserve(room)?;
            self.hold_turn(room, &held, &quotes, files, slot, BusySendMode::Queue);
            resumed += 1;
        }
        Ok(resumed)
    }

    /// Writes the held message `held` to the chat now, its turn marked `mark`, without a turn.
    async fn post_held(&self, held: &HeldMessage, mark: Option<TurnMark>) -> Result<(), TalkError> {
        let Some(said) = self
            .inner
            .held
            .promote(held.id, self.inner.clock.now(), mark)
            .await?
        else {
            return Ok(());
        };
        let (quotes, files) = self.loaded(&said).await?;
        let stored: Vec<StoredFile> = files.into_iter().map(|file| file.file).collect();
        self.push_chat_message(held.room, None, &said, &quotes, &stored, Vec::new(), None)
            .await;
        Ok(())
    }

    /// The server tells `room`'s assistant something (`text`: an event batch's lines, a
    /// check-in): an event line in the chat, and a turn that reads it as `Event: ...`.
    ///
    /// # Errors
    ///
    /// [`TalkError::Blank`] for a blank text, [`TalkError::Busy`],
    /// [`TalkError::ShuttingDown`] and [`TalkError::Database`].
    pub async fn post(&self, room: RoomId, text: String) -> Result<Message, TalkError> {
        self.post_as(room, text, Framing::Event, None).await
    }

    /// A message from one of a configured agent's channels, as its bridge passed it on (`text`,
    /// framed already: the server's header line, then the person's words, quoted): a line in
    /// the chat, and a turn that reads it as it is, never as `Event: ...` (the server's word).
    ///
    /// # Errors
    ///
    /// As [`Self::post`].
    pub async fn channel_message(&self, room: RoomId, text: String) -> Result<Message, TalkError> {
        self.channel_message_from(room, text, None).await
    }

    /// [`Self::channel_message`] carrying an optional server-verified external sender identity
    /// for the duration of the turn.
    ///
    /// # Errors
    ///
    /// As [`Self::post`].
    pub async fn channel_message_from(
        &self,
        room: RoomId,
        text: String,
        verified_sender: Option<VerifiedIdentity>,
    ) -> Result<Message, TalkError> {
        self.post_as(room, text, Framing::Channel, verified_sender)
            .await
    }

    async fn post_as(
        &self,
        room: RoomId,
        text: String,
        framing: Framing,
        verified_sender: Option<VerifiedIdentity>,
    ) -> Result<Message, TalkError> {
        if text.trim().is_empty() {
            return Err(TalkError::Blank);
        }
        if self.is_draining() {
            return Err(TalkError::ShuttingDown);
        }
        let slot = self.reserve(room)?;
        let said = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text,
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await?;
        self.push_chat_message(room, None, &said, &[], &[], Vec::new(), None)
            .await;
        let about = opensecond_core::wake::about(&said.text);
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(about.clone());
        }
        let prompt = match framing {
            Framing::Event => format!("Event: {}", said.text),
            Framing::Channel => said.text.clone(),
        };
        let start = Start {
            prompt,
            from_owner: false,
            is_event: matches!(framing, Framing::Event),
            doing: about,
            marks: Vec::new(),
            replay: false,
            verified_sender,
            own_routing: OwnRouting::Unrouted,
        };
        let ticket = self.enqueue_system(room);
        let turn = self.clone();
        let message = said.clone();
        self.inner
            .tracker
            .spawn(async move { turn.run(message, Vec::new(), slot, start, ticket).await });
        Ok(said)
    }

    /// Whether `room` has a turn running or waiting.
    #[must_use]
    pub fn busy(&self, room: RoomId) -> bool {
        self.turns().get(&room).is_some_and(|turns| turns.count > 0)
    }

    /// Whether a turn runs or waits in any room.
    #[must_use]
    pub fn busy_anywhere(&self) -> bool {
        *self.inner.in_flight.borrow() > 0
    }

    /// The owner's stop button in `room`: the turn running there stops now (the ones waiting
    /// still run), and the chat says `Stopped.`.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn interrupt(&self, room: RoomId) -> Result<(), TalkError> {
        let running = self
            .turns()
            .get(&room)
            .and_then(|turns| turns.running.clone());
        if let Some(running) = running {
            running.cancel();
        }
        // What the owner sent so far is settled: it is not sent again as unanswered.
        if let Some(last) = self
            .inner
            .messages
            .page(room, HistoryQuery::default())
            .await?
            .last()
        {
            self.inner
                .settings
                .set(&stopped_through(room), &last.id.get())
                .await?;
        }
        let stopped_msg = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: STOPPED.to_owned(),
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await?;
        self.push_chat_message(room, None, &stopped_msg, &[], &[], Vec::new(), None)
            .await;
        self.inner.activity.note("Stopped by the owner").await?;
        Ok(())
    }

    /// Sends `room`'s assistant again the owner's messages that never got an answer (a restart
    /// dropped their turn, or it failed): those after the room's last answer and its last
    /// stop, a minute old, while the room has no turn. Each is sent again once, and none whose
    /// turn is marked (those are [`Self::replay`]'s). Whether any was.
    ///
    /// # Errors
    ///
    /// [`TalkError::Busy`], [`TalkError::ShuttingDown`] and [`TalkError::Database`].
    pub async fn redeliver(&self, room: RoomId) -> Result<bool, TalkError> {
        if self.busy(room) || self.is_draining() || self.offline_hut(room).await? {
            return Ok(false);
        }
        let page = self
            .inner
            .messages
            .page(room, HistoryQuery::default())
            .await?;
        let stopped = self
            .inner
            .settings
            .get(&stopped_through(room))
            .await?
            .unwrap_or(0);
        let answered = page
            .iter()
            .rposition(|message| message.author == Author::Assistant)
            .map_or(0, |at| at + 1);
        let now = self.inner.clock.now();
        let unanswered: Vec<&Message> = page[answered..]
            .iter()
            .filter(|message| message.author == Author::User)
            .filter(|message| message.id.get() > stopped)
            .filter(|message| now.duration_since(message.created_at) > REDELIVER_AFTER)
            .collect();
        let ids: Vec<MessageId> = unanswered.iter().map(|message| message.id).collect();
        let marked = self.inner.messages.turn_marks(&ids).await?;
        let lost: Vec<Message> = {
            let mut redelivered = self
                .inner
                .redelivered
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            unanswered
                .into_iter()
                .filter(|message| !marked.contains_key(&message.id))
                .filter(|message| redelivered.insert(message.id))
                .cloned()
                .collect()
        };
        let Some(said) = lost.last().cloned() else {
            return Ok(false);
        };
        let quotes_by_message = load_resolved_quotes(&self.inner.messages, &lost).await?;
        let mut parts = Vec::with_capacity(lost.len());
        for message in &lost {
            let resolved = quotes_by_message
                .get(&message.id)
                .map_or(&[][..], Vec::as_slice);
            parts.push(format!("{}{}", replying_to_quotes(resolved), message.text));
        }
        let slot = self.reserve(room)?;
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(READING);
        }
        let start = Start {
            prompt: parts.join("\n\n"),
            from_owner: true,
            is_event: false,
            doing: READING.to_owned(),
            marks: Vec::new(),
            replay: false,
            verified_sender: None,
            own_routing: OwnRouting::Unrouted,
        };
        let ticket = self.enqueue_system(room);
        let turn = self.clone();
        self.inner
            .tracker
            .spawn(async move { turn.run(said, Vec::new(), slot, start, ticket).await });
        Ok(true)
    }

    /// At start: answers again every message of the person's whose turn a shutdown cut off or
    /// a crash left unended ([`TurnMark::Interrupted`], [`TurnMark::Waiting`]), as if it had
    /// just been said: one turn per room, its messages in order. Each is marked
    /// [`TurnMark::Replaying`] first, so it is never sent again by itself; one whose replay was
    /// itself cut off gets the failure note instead. A mark older than an hour (`REPLAY_WITHIN`) is
    /// settled without a replay. How many rooms got a turn.
    ///
    /// # Errors
    ///
    /// [`TalkError::Busy`] and [`TalkError::Database`].
    pub async fn replay(&self) -> Result<usize, TalkError> {
        let marked = self
            .inner
            .messages
            .marked_turns(&[
                TurnMark::Waiting,
                TurnMark::Interrupted,
                TurnMark::Replaying,
            ])
            .await?;
        let now = self.inner.clock.now();
        let mut rooms: BTreeMap<RoomId, (Vec<Message>, Vec<MessageId>)> = BTreeMap::new();
        let mut too_old = Vec::new();
        for (message, mark) in marked {
            if mark != TurnMark::Replaying && now.duration_since(message.created_at) > REPLAY_WITHIN
            {
                too_old.push(message.id);
                continue;
            }
            let (again, failed) = rooms.entry(message.room).or_default();
            if mark == TurnMark::Replaying {
                failed.push(message.id);
            } else {
                again.push(message);
            }
        }
        if !too_old.is_empty() {
            // A mark this old outlived its turn some other way (a failed write as the turn
            // ended): answering it now would answer a message long since moved past.
            tracing::info!(
                messages = too_old.len(),
                "old turn marks settled without a replay"
            );
            self.inner
                .messages
                .mark_turns(&too_old, Some(TurnMark::Replayed))
                .await?;
        }
        let mut started = 0;
        for (room, (again, failed)) in rooms {
            if !failed.is_empty() {
                tracing::warn!(%room, messages = failed.len(), "a replayed turn was cut off again");
                self.note_failure(room).await?;
                self.inner
                    .messages
                    .mark_turns(&failed, Some(TurnMark::Replayed))
                    .await?;
            }
            if !again.is_empty() && !self.offline_hut(room).await? {
                self.replay_room(room, again).await?;
                started += 1;
            }
        }
        Ok(started)
    }

    /// One turn in `room` answering `lost` (oldest first) again, as [`Self::replay`] says.
    async fn replay_room(&self, room: RoomId, lost: Vec<Message>) -> Result<(), TalkError> {
        self.enqueue_batch(room, lost, true).await
    }

    async fn enqueue_batch(
        &self,
        room: RoomId,
        lost: Vec<Message>,
        replay: bool,
    ) -> Result<(), TalkError> {
        let messages = &self.inner.messages;
        let ids: Vec<MessageId> = lost.iter().map(|message| message.id).collect();
        let mut stored = self.inner.files.of_messages(&ids).await?;
        let quotes_by_message = load_resolved_quotes(messages, &lost).await?;
        let mut parts = Vec::with_capacity(lost.len());
        let mut files = Vec::new();
        for message in &lost {
            let resolved = quotes_by_message
                .get(&message.id)
                .map_or(&[][..], Vec::as_slice);
            let theirs: Vec<Attachment> = stored
                .remove(&message.id)
                .unwrap_or_default()
                .into_iter()
                .map(|file| Attachment {
                    path: self.inner.uploads.path_of(&file),
                    file,
                })
                .collect();
            parts.push(format!(
                "{}{}{}",
                replying_to_quotes(resolved),
                message.text,
                describe(&theirs)
            ));
            files.extend(theirs);
        }
        let Some(said) = lost.last().cloned() else {
            return Ok(());
        };
        let slot = self.reserve(room)?;
        if replay {
            // Before the turn: whatever becomes of it, these are never replayed again.
            messages.mark_turns(&ids, Some(TurnMark::Replaying)).await?;
            tracing::info!(%room, messages = ids.len(), "answering what a restart cut off");
        }
        self.inner
            .redelivered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(ids.iter().copied());
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(READING);
        }
        let start = Start {
            prompt: parts.join("\n\n"),
            from_owner: true,
            is_event: false,
            doing: READING.to_owned(),
            marks: ids,
            replay,
            verified_sender: None,
            own_routing: OwnRouting::Unrouted,
        };
        let ticket = self.enqueue_system(room);
        let turn = self.clone();
        self.inner
            .tracker
            .spawn(async move { turn.run(said, files, slot, start, ticket).await });
        Ok(())
    }

    /// Starts draining, as the server begins to stop: no new turn starts; turns waiting for
    /// their room give up their place, and messages said from now on are stored without a
    /// turn, all marked to be answered at the next start. Running turns go on.
    pub fn drain(&self) {
        self.inner.draining.cancel();
    }

    /// Whether the service drains, or has stopped: no new turn starts.
    #[must_use]
    pub fn is_draining(&self) -> bool {
        self.inner.draining.is_cancelled()
    }

    /// Once draining ([`Self::drain`]): resolves when no turn runs any more, or after `cap`;
    /// `false` when some still ran then.
    pub async fn drained(&self, cap: Duration) -> bool {
        let done = tokio::time::timeout(cap, self.idle()).await.is_ok();
        if !done {
            tracing::warn!(
                ?cap,
                "turns still running at the drain's cap: they are answered again after the restart"
            );
        }
        done
    }

    /// Pausing: the turn running in every room stops now.
    pub fn stop_all(&self) {
        for turns in self.turns().values() {
            if let Some(running) = &turns.running {
                running.cancel();
            }
        }
    }

    /// Stops any active or queued turn on `room` and clears its in-memory turn, live, session,
    /// router, and browser lease state before channel deletion.
    pub async fn stop_room(&self, room: RoomId) {
        let (drained_queue, active_notify) = {
            let mut all = self.turns();
            all.get_mut(&room).map_or((false, None), |entry| {
                if let Some(running) = &entry.running {
                    running.cancel();
                }
                let drained = !entry.queue.is_empty();
                for queued in entry.queue.drain(..) {
                    queued.cancel.cancel();
                }
                entry.outbox.clear();
                entry.proposals.clear();
                entry.replies.clear();
                entry.blocks.clear();
                entry.notify.notify_waiters();
                (drained, entry.active.then(|| Arc::clone(&entry.notify)))
            })
        };
        if drained_queue {
            self.inner.live.notify_room_changed(room);
        }
        if let Some(notify) = active_notify {
            let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
            loop {
                let notified = notify.notified();
                let still_active = { self.turns().get(&room).is_some_and(|e| e.active) };
                if !still_active {
                    break;
                }
                if tokio::time::timeout_at(deadline, notified).await.is_err() {
                    break;
                }
            }
        }
        self.turns().remove(&room);
        self.inner.live.forget_room(room);
        self.inner.assistant.reset_room_session(room);
        if let Some(agent_turns) = self.inner.agent_turns.get() {
            agent_turns.forget_room(room).await;
        }
        if let Some(browser) = self.inner.browser.get() {
            browser.release_room(room);
        }
    }

    /// A file the assistant sends in `room`: it goes out with the reply of the turn running
    /// there (or the next one).
    pub fn send_file(&self, room: RoomId, file: Attachment) {
        self.send_file_with_sources(room, file, Vec::new());
    }

    /// Queues an attached file along with its canonicalized source keys for same-turn
    /// deduplication against `Files:` lines.
    pub(crate) fn send_file_with_sources(
        &self,
        room: RoomId,
        file: Attachment,
        sources: Vec<String>,
    ) {
        self.turns().entry(room).or_default().outbox.push(
            crate::services::reply_files::AttachedFile {
                attachment: file,
                sources,
            },
        );
    }

    /// A task the assistant proposes in `room`: it goes out with the reply of the turn running
    /// there (or the next one), as a card the owner starts or sets aside. False, and nothing
    /// queued, when that reply already carries `most`.
    pub(crate) fn propose(
        &self,
        room: RoomId,
        draft: crate::services::proposals::ProposalDraft,
        most: usize,
    ) -> bool {
        let mut turns = self.turns();
        let queued = &mut turns.entry(room).or_default().proposals;
        if queued.len() >= most {
            return false;
        }
        queued.push(draft);
        true
    }

    /// One-tap answers the assistant offers in `room`: they go out with the reply of the turn
    /// running there (or the next one), in place of any offered before in that turn.
    pub(crate) fn suggest_replies(&self, room: RoomId, replies: Vec<SuggestedReply>) {
        self.turns().entry(room).or_default().replies = replies;
    }

    /// The assistant itself.
    #[must_use]
    pub fn assistant(&self) -> &dyn Assistant {
        self.inner.assistant.as_ref()
    }

    /// Weak reference to the underlying assistant, used to inspect live pool limits without
    /// creating a retain cycle.
    #[must_use]
    pub(crate) fn assistant_weak(&self) -> std::sync::Weak<dyn Assistant> {
        Arc::downgrade(&self.inner.assistant)
    }

    /// Marks `room`'s messages up to now seen.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn seen(&self, room: RoomId) -> Result<(), TalkError> {
        self.inner
            .rooms
            .mark_seen(room, self.inner.clock.now())
            .await?;
        Ok(())
    }

    /// Resolves once no turn is running or queued, in any room.
    pub async fn idle(&self) {
        let mut in_flight = self.inner.in_flight.subscribe();
        // The sender lives as long as the service, so this can only end with the count at
        // zero; were it ever dropped, nothing would be running either.
        if let Err(closed) = in_flight.wait_for(|count| *count == 0).await {
            tracing::debug!(%closed, "the turn counter is gone: nothing runs");
        }
    }

    /// Resolves once every reply's push to the phones has gone out (or failed).
    ///
    /// A hook for tests, which wait on it before they look at what was pushed; the server
    /// itself waits for pushes through [`Self::finish`]. Hidden from the docs, as it is not
    /// part of the service's API.
    #[doc(hidden)]
    pub async fn pushed(&self) {
        let mut pushing = self.inner.pushing.subscribe();
        if let Err(closed) = pushing.wait_for(|count| *count == 0).await {
            tracing::debug!(%closed, "the push counter is gone: nothing is pushed");
        }
    }

    /// Lets the running turns finish, for up to `grace`, once shutdown has begun (queued
    /// turns have been dropped by then); `false` when some were still running at the end.
    pub async fn finish(&self, grace: Duration) -> bool {
        self.inner.tracker.close();
        let done = tokio::time::timeout(grace, self.inner.tracker.wait())
            .await
            .is_ok();
        if !done {
            tracing::warn!(
                ?grace,
                "turns still running after the grace period; stopping anyway"
            );
        }
        done
    }

    /// Hands each of the owner's messages, as soon as it is stored, to `heard` (the guard
    /// rails: their clear go answers the Go ahead card it's about).
    pub fn use_heard(&self, heard: Arc<dyn OwnerHeard>) {
        if self.inner.heard.set(heard).is_err() {
            tracing::warn!("the owner's messages are heard already");
        }
    }

    /// Routes each message between the Agents of its Scope (ADR 0045): the room's own Agent
    /// answers on the room's turns as before, every other Agent on its own lane.
    pub fn use_agent_turns(&self, turns: crate::services::agent_turns::AgentTurns) {
        if self.inner.agent_turns.set(turns).is_err() {
            tracing::warn!("the Agents' turns are routed already");
        }
    }

    /// Binds [`crate::services::room_target::RoomTargetService`] so offline hut pins hold messages
    /// in waiting instead of falling back to the server.
    pub fn use_targets(&self, targets: crate::services::room_target::RoomTargetService) {
        drop(self.inner.targets.set(targets));
    }

    /// Binds [`crate::services::transfer::TransferService`] so reply `Files:` lines can pull
    /// files from remote huts and expand `~/` locally.
    pub fn use_transfer(&self, transfer: crate::services::transfer::TransferService) {
        drop(self.inner.transfer.set(transfer));
    }

    /// Binds [`crate::plugins::HookBus`] so turns invoke `before_turn_context` and `after_turn`.
    pub fn use_hooks(&self, hooks: crate::plugins::HookBus) {
        drop(self.inner.hooks.set(hooks));
    }

    /// Binds where the engine leaves each finished turn's token counts, so the after-turn
    /// hook carries them.
    pub fn use_turn_usage(&self, context: crate::services::room_context::RoomContextService) {
        drop(self.inner.turn_usage.set(context));
    }

    /// Binds [`BrowserService`](crate::services::browser::BrowserService) so finished room turns
    /// release their browser leases.
    pub fn use_browser(&self, browser: crate::services::browser::BrowserService) {
        drop(self.inner.browser.set(browser));
    }

    async fn turn_hut_target(&self, room: RoomId) -> Option<String> {
        let targets = self.inner.targets.get()?;
        if targets.is_server_once(room) {
            return None;
        }
        match targets.resolve_for(room).await {
            Ok(opensecond_core::room_target::ResolvedTarget::Hut { pinned, .. }) => {
                Some(pinned.machine)
            }
            Ok(opensecond_core::room_target::ResolvedTarget::Server) => None,
            Err(error) => {
                tracing::warn!(%room, %error, "could not resolve room target for reply files");
                None
            }
        }
    }

    async fn offline_hut(&self, room: RoomId) -> Result<bool, DbError> {
        let Some(targets) = self.inner.targets.get() else {
            return Ok(false);
        };
        if targets.is_server_once(room) {
            return Ok(false);
        }
        Ok(targets.resolve_for(room).await?.is_offline_hut())
    }

    /// Re-enqueues messages waiting on an offline hut once the target becomes online or when
    /// asked to answer from the server once.
    pub async fn drain_waiting(&self, room: RoomId) {
        if self.busy(room) || self.is_draining() {
            return;
        }
        if self.offline_hut(room).await.unwrap_or(false) {
            return;
        }
        let Ok(waiting) = self
            .inner
            .messages
            .marked_in_room(room, TurnMark::Waiting)
            .await
        else {
            return;
        };
        if waiting.is_empty() {
            return;
        }
        if let Err(error) = self.enqueue_batch(room, waiting, false).await {
            tracing::warn!(%room, %error, "could not drain waiting hut messages");
        }
    }

    /// Takes one of `room`'s turn places.
    fn reserve(&self, room: RoomId) -> Result<Slot, TalkError> {
        let mut turns = self.turns();
        let entry = turns.entry(room).or_default();
        if entry.count >= MAX_WAITING {
            return Err(TalkError::Busy);
        }
        entry.count += 1;
        self.inner.in_flight.send_modify(|count| *count += 1);
        Ok(Slot {
            service: self.clone(),
            room,
        })
    }

    /// What started `room`'s running turn; none when no turn runs there.
    #[must_use]
    pub fn started(&self, room: RoomId) -> Option<TurnStart> {
        self.turns().get(&room).and_then(|turns| turns.started)
    }

    /// Server-verified external sender identity of `room`'s currently running inbound turn.
    #[must_use]
    pub fn verified_sender(&self, room: RoomId) -> Option<VerifiedIdentity> {
        self.turns()
            .get(&room)
            .and_then(|turns| turns.verified_sender.clone())
    }

    fn turns(&self) -> MutexGuard<'_, HashMap<RoomId, RoomTurns>> {
        // Counters and locks: a panic elsewhere cannot leave the map half-written.
        self.inner
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn sink(&self, room: RoomId) -> LiveSink {
        LiveSink::new(self.inner.live.clone(), room).with_private(self.inner.private.clone())
    }

    fn enqueue_system(&self, room: RoomId) -> TurnTicket {
        self.enqueue_turn(room, None, BusySendMode::Queue)
    }

    fn enqueue_turn(
        &self,
        room: RoomId,
        user: Option<QueuedUserMeta>,
        mode: BusySendMode,
    ) -> TurnTicket {
        let (ticket, interrupt_active, interrupted_started) = {
            let mut turns = self.turns();
            let entry = turns.entry(room).or_default();
            if !entry.active && entry.queue.is_empty() {
                let interrupt = CancellationToken::new();
                entry.active = true;
                entry.running = Some(interrupt.clone());
                (
                    TurnTicket::Active(ActiveTurn {
                        service: self.clone(),
                        room,
                        interrupt,
                    }),
                    None,
                    None,
                )
            } else {
                let seq = entry.next_seq;
                entry.next_seq = entry.next_seq.wrapping_add(1);
                let cancel = CancellationToken::new();
                let queued = QueuedEntry {
                    seq,
                    user,
                    cancel: cancel.clone(),
                };
                let (interrupt_active, interrupted_started) = if mode == BusySendMode::Interrupt {
                    entry.queue.push_front(queued);
                    entry.notify.notify_waiters();
                    (entry.running.clone(), entry.started)
                } else {
                    entry.queue.push_back(queued);
                    (None, None)
                };
                (
                    TurnTicket::Queued { seq, cancel },
                    interrupt_active,
                    interrupted_started,
                )
            }
        };
        if let Some(started) = interrupted_started
            && started.by_owner
        {
            self.inner
                .redelivered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(started.message);
        }
        if let Some(running) = interrupt_active {
            running.cancel();
        }
        ticket
    }

    async fn wait_for_turn(
        &self,
        room: RoomId,
        seq: u64,
        cancel: CancellationToken,
    ) -> Option<ActiveTurn> {
        let mut guard = QueueGuard {
            service: self.clone(),
            room,
            seq,
            armed: true,
        };
        loop {
            let notified = {
                let mut turns = self.turns();
                let entry = turns.entry(room).or_default();
                if self.is_draining() || cancel.is_cancelled() {
                    if let Some(pos) = entry.queue.iter().position(|item| item.seq == seq) {
                        entry.queue.remove(pos);
                        entry.notify.notify_waiters();
                    }
                    guard.disarm();
                    return None;
                }
                if !entry.active && entry.queue.front().is_some_and(|head| head.seq == seq) {
                    entry.queue.pop_front();
                    let interrupt = CancellationToken::new();
                    entry.active = true;
                    entry.running = Some(interrupt.clone());
                    entry.notify.notify_waiters();
                    guard.disarm();
                    return Some(ActiveTurn {
                        service: self.clone(),
                        room,
                        interrupt,
                    });
                }
                let mut notified = Box::pin(Arc::clone(&entry.notify).notified_owned());
                notified.as_mut().enable();
                notified
            };
            tokio::select! {
                biased;
                () = self.inner.draining.cancelled() => {}
                () = cancel.cancelled() => {}
                () = notified => {}
            }
        }
    }

    /// `room`'s turn for `ticket`, once the turns before it have ended.
    async fn take_turn(&self, room: RoomId, ticket: TurnTicket) -> Taken {
        match ticket {
            TurnTicket::Active(turn) => {
                if self.is_draining() {
                    Taken::Draining
                } else {
                    Taken::Turn(turn)
                }
            }
            TurnTicket::Queued { seq, cancel } => {
                match self.wait_for_turn(room, seq, cancel.clone()).await {
                    Some(turn) => Taken::Turn(turn),
                    None if !self.is_draining() && cancel.is_cancelled() => Taken::Cancelled,
                    None => Taken::Draining,
                }
            }
        }
    }

    /// One turn, after the room's turns before it; given up if draining begins first. Its
    /// messages' marks say how it ended.
    async fn run(
        self,
        said: Message,
        files: Vec<Attachment>,
        _slot: Slot,
        start: Start,
        ticket: TurnTicket,
    ) {
        let room = said.room;
        let active_turn = match self.take_turn(room, ticket).await {
            Taken::Turn(turn) if !self.is_draining() => turn,
            Taken::Cancelled => {
                tracing::info!(
                    %room,
                    message = %said.id,
                    "cancelled a queued turn before it started"
                );
                self.mark(&start.marks, None).await;
                return;
            }
            Taken::Turn(_) | Taken::Draining => {
                if start.marks.is_empty() {
                    tracing::warn!(
                        %room,
                        message = %said.id,
                        "shutting down: dropped a turn that had not started"
                    );
                } else {
                    tracing::info!(
                        %room,
                        message = %said.id,
                        "shutting down: a turn that had not started is answered after the restart"
                    );
                }
                self.settle(&start, Ended::CutOff).await;
                return;
            }
        };
        self.answer_turn(said, files, start, active_turn).await;
    }

    /// The assistant answers `said` in the turn `active_turn` holds; its messages' marks say how
    /// it ended.
    async fn answer_turn(
        &self,
        said: Message,
        files: Vec<Attachment>,
        start: Start,
        active_turn: ActiveTurn,
    ) {
        let room = said.room;
        let interrupt = active_turn.interrupt.clone();
        let agent = self.live_agent(room, None).await;
        let turn_id = self.inner.live.begin_turn_as(
            room,
            crate::convert::timestamp_to_api(self.inner.clock.now()),
            Some(start.doing.clone()),
            Some(&agent),
        );
        // Whatever happens below, the room's live value ends with the turn before `_active`
        // releases the room lock and wakes the next queued turn.
        let _active = active_turn;
        let _end = EndOfTurn {
            service: self.clone(),
            room,
            turn_id,
        };
        let said_id = said.id;
        let ended = match self.answer(said, files, &start, turn_id, interrupt).await {
            Ok(ended) => ended,
            Err(error) => {
                tracing::error!(%room, error = %error_chain(&error), "a turn failed");
                self.finish_own_lane(room, said_id, opensecond_agent_turn::TurnOutcome::Failed)
                    .await;
                self.inner
                    .live
                    .end_turn(room, Some(turn_id), TurnEndReason::Failed, None);
                Ended::Settled
            }
        };
        self.settle(&start, ended).await;
    }

    /// Marks the messages of `start` as its turn `ended`: settled, or (cut off) to be answered
    /// at the next start; a replay cut off again keeps its mark, which gets the failure note
    /// then.
    async fn settle(&self, start: &Start, ended: Ended) {
        let mark = match (ended, start.replay) {
            (Ended::Settled, false) => None,
            (Ended::Settled, true) => Some(TurnMark::Replayed),
            (Ended::CutOff, false) => Some(TurnMark::Interrupted),
            (Ended::CutOff, true) => return,
        };
        self.mark(&start.marks, mark).await;
    }

    /// Marks the turns of `ids` as `mark`; a failure is logged (the turn goes on: at worst a
    /// message is answered again, or not, after a restart).
    async fn mark(&self, ids: &[MessageId], mark: Option<TurnMark>) {
        if let Err(error) = self.inner.messages.mark_turns(ids, mark).await {
            tracing::warn!(%error, ?mark, "a turn's mark wasn't kept");
        }
    }

    /// Whether the assistant's `error` came from the shutdown: the server is stopping, or the
    /// assistant was stopped from outside and the shutdown begins within [`CUT_OFF_WAIT`].
    async fn shut_down_by(&self, error: &AssistantError) -> bool {
        if self.is_draining() {
            return true;
        }
        if !error.is_cut_off() {
            return false;
        }
        tokio::time::timeout(CUT_OFF_WAIT, self.inner.draining.cancelled())
            .await
            .is_ok()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "prepares turn context, execution token identity, and streams reply"
    )]
    async fn answer(
        &self,
        said: Message,
        files: Vec<Attachment>,
        start: &Start,
        turn_id: u64,
        interrupt: CancellationToken,
    ) -> Result<Ended, TalkError> {
        let messages = &self.inner.messages;
        let room = said.room;
        let history = messages
            .page(
                room,
                HistoryQuery {
                    before: Some(MessageId::new(said.id.get() + 1)),
                    after: None,
                },
            )
            .await?;
        {
            let mut turns = self.turns();
            let turn = turns.entry(room).or_default();
            turn.started = Some(TurnStart {
                by_owner: start.from_owner,
                message: said.id,
            });
            turn.verified_sender.clone_from(&start.verified_sender);
        }
        let prompt_message_id = said.id;
        let prompt_preview = opensecond_core::message::preview(&start.prompt, 240);
        if interrupt.is_cancelled() {
            self.inner
                .live
                .end_turn(room, Some(turn_id), TurnEndReason::Stopped, None);
            self.emit_after_turn(
                room,
                prompt_message_id,
                None,
                opensecond_plugin_sdk::TurnOutcome::Stopped,
                None,
                0,
            );
            return Ok(Ended::Settled);
        }
        let (space_id, thread_id, fence_token) = self.execution_scope_for(room).await;
        let actor_agent_id = match self.inner.agent_turns.get() {
            Some(turns) => turns.scopes().snapshot().await.map_or(
                opensecond_core::agents::AgentId::MAIN,
                |snapshot| {
                    snapshot
                        .dm_agent(room)
                        .unwrap_or(opensecond_core::agents::AgentId::MAIN)
                },
            ),
            None => opensecond_core::agents::AgentId::MAIN,
        };
        let lane = if thread_id.is_some() {
            opensecond_core::execution::ExecutionLaneKey::ThreadWork {
                thread_id: room,
                agent_id: actor_agent_id.clone(),
            }
        } else {
            crate::services::agent_turns::direct_dm_lane(room, actor_agent_id.clone())
        };
        let (base_prompt, is_multi_agent) =
            self.own_prompt(room, &said, &actor_agent_id, start).await;
        let identity = ExecutionTokenRegistry::chat_identity(
            actor_agent_id,
            space_id,
            room,
            thread_id,
            fence_token,
            lane.clone(),
        );
        let agent_token = match self.inner.tokens.issue_or_reuse_chat(
            identity,
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        ) {
            Ok(token) => Some(token),
            Err(error) => {
                tracing::error!(%room, %error, "no agent token for the turn");
                None
            }
        };
        let prompt = self.with_notes(room, base_prompt).await;
        let (prompt, taken) = if start.from_owner {
            self.with_events(room, prompt).await
        } else {
            (prompt, Vec::new())
        };
        let (prompt, fresh_session) = self
            .with_compact_gate(room, prompt_message_id, prompt_preview.clone(), prompt)
            .await;
        let prompt = self
            .with_plugin_context(room, prompt_message_id, prompt_preview, prompt)
            .await;
        let turn = Turn {
            room,
            said,
            history,
            files,
            stopping: self.inner.stopping.child_token(),
            prompt,
            from_owner: start.from_owner,
            allow_no_reply: !start.from_owner || is_multi_agent,
            is_event: start.is_event,
            interrupt,
            agent_token,
            fresh_session,
            lane,
        };
        let interrupt_token = turn.interrupt.clone();
        // On a task of its own, so a panicking assistant ends its turn rather than the server's
        // bookkeeping of it.
        let assistant = Arc::clone(&self.inner.assistant);
        let sink = self.sink(room);
        let turn_sink = sink.clone();
        let pre_turn_hut = self.turn_hut_target(room).await;
        let answered = self
            .inner
            .tracker
            .spawn(async move { assistant.respond(turn, turn_sink).await })
            .await;
        if !matches!(answered, Ok(Ok(_))) {
            self.put_back(room, &taken).await;
        }
        self.finish_answer(
            room,
            turn_id,
            start,
            &sink,
            pre_turn_hut,
            prompt_message_id,
            interrupt_token.is_cancelled(),
            answered,
        )
        .await
    }

    /// Resolves `(space_id, thread_id, fence_token)` for a room turn token.
    async fn execution_scope_for(
        &self,
        room: RoomId,
    ) -> (opensecond_core::SpaceId, Option<RoomId>, u64) {
        let space_id = self
            .inner
            .tasks
            .space_of_room(room)
            .await
            .ok()
            .flatten()
            .unwrap_or(opensecond_core::SpaceId::PERSONAL);
        let fence_opt = self.inner.tasks.fence_token_of(room).await.ok().flatten();
        let thread_id = fence_opt.map(|_| room);
        let fence_token = fence_opt.unwrap_or(1);
        (space_id, thread_id, fence_token)
    }

    async fn turn_context_input(
        &self,
        room: RoomId,
        message_id: MessageId,
        prompt_preview: String,
    ) -> opensecond_plugin_sdk::TurnContextInput {
        let room_row = self.inner.rooms.get(room).await.ok().flatten();
        opensecond_plugin_sdk::TurnContextInput {
            room,
            message_id,
            prompt_preview,
            active_task_id: room_row.as_ref().and_then(|room_row| room_row.task),
            project: room_row.and_then(|room_row| room_row.project),
            remaining_token_budget: 2_000,
        }
    }

    async fn with_compact_gate(
        &self,
        room: RoomId,
        message_id: MessageId,
        prompt_preview: String,
        prompt: String,
    ) -> (String, bool) {
        let Some(hooks) = self.inner.hooks.get() else {
            return (prompt, false);
        };
        if !hooks.has_before_turn_compact_hooks() {
            return (prompt, false);
        }
        let input = self
            .turn_context_input(room, message_id, prompt_preview)
            .await;
        match hooks.before_turn_compact(&input).await {
            opensecond_plugin_sdk::SessionCompactAction::FreshSession { checkpoint }
                if !checkpoint.trim().is_empty() =>
            {
                let seeded = format!(
                    "(Fresh session started from a compiled context checkpoint:)\n{checkpoint}\n\n{prompt}"
                );
                (seeded, true)
            }
            opensecond_plugin_sdk::SessionCompactAction::Keep
            | opensecond_plugin_sdk::SessionCompactAction::FreshSession { .. } => (prompt, false),
        }
    }

    async fn with_plugin_context(
        &self,
        room: RoomId,
        message_id: MessageId,
        prompt_preview: String,
        prompt: String,
    ) -> String {
        let Some(hooks) = self.inner.hooks.get() else {
            return prompt;
        };
        if !hooks.has_before_turn_context_hooks() {
            return prompt;
        }
        let input = self
            .turn_context_input(room, message_id, prompt_preview)
            .await;
        let mut frames = hooks.before_turn_context(&input).await;
        if !self.space_memory_allowed(room).await {
            // The owner's memory is the Space's: never in a Scope someone outside it can read.
            frames
                .retain(|frame| frame.source_plugin != opensecond_plugin_memory::MEMORY_PLUGIN_ID);
        }
        let plugin_context = crate::plugins::format_context_frames(&frames);
        if plugin_context.is_empty() {
            prompt
        } else if prompt.starts_with("Event:") {
            format!("{prompt}\n\n{plugin_context}")
        } else {
            format!("{plugin_context}\n\n{prompt}")
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "settles reply, trace, live turn end state, and post-turn plugin hook across all outcomes"
    )]
    async fn finish_answer(
        &self,
        room: RoomId,
        turn_id: u64,
        start: &Start,
        sink: &LiveSink,
        pre_turn_hut: Option<String>,
        prompt_message_id: MessageId,
        interrupted: bool,
        answered: Result<Result<Option<String>, AssistantError>, tokio::task::JoinError>,
    ) -> Result<Ended, TalkError> {
        let reply = match self.reply_of(room, turn_id, interrupted, answered).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(ended)) => {
                let (outcome, turn_outcome) = if interrupted || matches!(ended, Ended::CutOff) {
                    (
                        opensecond_plugin_sdk::TurnOutcome::Stopped,
                        opensecond_agent_turn::TurnOutcome::Interrupted,
                    )
                } else {
                    (
                        opensecond_plugin_sdk::TurnOutcome::Failed,
                        opensecond_agent_turn::TurnOutcome::Failed,
                    )
                };
                self.emit_after_turn(
                    room,
                    prompt_message_id,
                    None,
                    outcome,
                    None,
                    count_trace_tools(sink.take_trace().as_ref()),
                );
                self.finish_own_lane(room, prompt_message_id, turn_outcome)
                    .await;
                return Ok(ended);
            }
            Err(error) => {
                self.emit_after_turn(
                    room,
                    prompt_message_id,
                    None,
                    opensecond_plugin_sdk::TurnOutcome::Failed,
                    None,
                    count_trace_tools(sink.take_trace().as_ref()),
                );
                self.finish_own_lane(
                    room,
                    prompt_message_id,
                    opensecond_agent_turn::TurnOutcome::Failed,
                )
                .await;
                return Err(error);
            }
        };
        let (sent, proposed, mut replies, blocks) = {
            let mut turns = self.turns();
            let entry = turns.entry(room).or_default();
            (
                std::mem::take(&mut entry.outbox),
                std::mem::take(&mut entry.proposals),
                std::mem::take(&mut entry.replies),
                std::mem::take(&mut entry.blocks),
            )
        };
        let quiet = opensecond_core::agents::turn_taking::is_no_reply(&reply);
        if quiet {
            replies.clear();
        }
        self.settle_reply_or_silence(
            room,
            turn_id,
            start,
            sink,
            pre_turn_hut,
            prompt_message_id,
            interrupted,
            if quiet { String::new() } else { reply },
            quiet,
            Outgoing {
                sent,
                proposed,
                replies,
                blocks,
            },
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "commits reply or records empty/stopped turn completion and notifies after_turn"
    )]
    async fn settle_reply_or_silence(
        &self,
        room: RoomId,
        turn_id: u64,
        start: &Start,
        sink: &LiveSink,
        pre_turn_hut: Option<String>,
        prompt_message_id: MessageId,
        interrupted: bool,
        text: String,
        quiet: bool,
        outgoing: Outgoing,
    ) -> Result<Ended, TalkError> {
        if quiet && outgoing.is_empty() {
            self.inner
                .live
                .end_turn(room, Some(turn_id), TurnEndReason::NoReply, None);
            let tools = count_trace_tools(sink.take_trace().as_ref());
            self.emit_after_turn(
                room,
                prompt_message_id,
                None,
                opensecond_plugin_sdk::TurnOutcome::NoReply,
                None,
                tools,
            );
            self.inner.activity.note(QUIET_TURN_LINE).await?;
            self.finish_own_lane(
                room,
                prompt_message_id,
                opensecond_agent_turn::TurnOutcome::NoReply,
            )
            .await;
            return Ok(Ended::Settled);
        }
        if text.is_empty() && outgoing.is_empty() {
            let (reason, outcome, turn_outcome) = if interrupted {
                (
                    TurnEndReason::Stopped,
                    opensecond_plugin_sdk::TurnOutcome::Stopped,
                    opensecond_agent_turn::TurnOutcome::Interrupted,
                )
            } else {
                (
                    TurnEndReason::NoReply,
                    opensecond_plugin_sdk::TurnOutcome::NoReply,
                    opensecond_agent_turn::TurnOutcome::NoReply,
                )
            };
            self.inner.live.end_turn(room, Some(turn_id), reason, None);
            let tools = count_trace_tools(sink.take_trace().as_ref());
            self.emit_after_turn(room, prompt_message_id, None, outcome, None, tools);
            self.inner
                .activity
                .note("Turn ended without a reply")
                .await?;
            self.finish_own_lane(room, prompt_message_id, turn_outcome)
                .await;
            return Ok(Ended::Settled);
        }
        let reply_preview =
            (!text.is_empty()).then(|| opensecond_core::message::preview(&text, 240));
        match self
            .commit_reply(
                room,
                turn_id,
                prompt_message_id,
                start,
                sink,
                pre_turn_hut,
                text,
                outgoing,
            )
            .await
        {
            Ok((reply_message_id, tool_count)) => {
                self.emit_after_turn(
                    room,
                    prompt_message_id,
                    Some(reply_message_id),
                    opensecond_plugin_sdk::TurnOutcome::Replied,
                    reply_preview,
                    tool_count,
                );
                self.finish_own_lane(
                    room,
                    prompt_message_id,
                    opensecond_agent_turn::TurnOutcome::Replied,
                )
                .await;
                self.route_own_reply(room, prompt_message_id, reply_message_id);
                Ok(Ended::Settled)
            }
            Err(error) => {
                self.emit_after_turn(
                    room,
                    prompt_message_id,
                    None,
                    opensecond_plugin_sdk::TurnOutcome::Failed,
                    None,
                    0,
                );
                self.finish_own_lane(
                    room,
                    prompt_message_id,
                    opensecond_agent_turn::TurnOutcome::Failed,
                )
                .await;
                Err(error)
            }
        }
    }

    fn emit_after_turn(
        &self,
        room: RoomId,
        prompt_message_id: MessageId,
        reply_message_id: Option<MessageId>,
        outcome: opensecond_plugin_sdk::TurnOutcome,
        reply_preview: Option<String>,
        tool_count: u32,
    ) {
        if let Some(browser) = self.inner.browser.get() {
            browser.release_room(room);
        }
        let usage = self
            .inner
            .turn_usage
            .get()
            .and_then(|context| context.take_turn(room));
        let Some(hooks) = self.inner.hooks.get() else {
            return;
        };
        hooks.after_turn(opensecond_plugin_sdk::TurnCompletedEvent {
            room,
            prompt_message_id,
            reply_message_id,
            outcome,
            reply_preview,
            tool_count,
            completed_at: self.inner.clock.now(),
            usage,
        });
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "packages reply context, resolved hut fallback, text, and outbox attachments"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "commits assistant reply with attribution, files, traces, and follow-up hooks"
    )]
    async fn commit_reply(
        &self,
        room: RoomId,
        turn_id: u64,
        prompt_message_id: MessageId,
        start: &Start,
        sink: &LiveSink,
        pre_turn_hut: Option<String>,
        text: String,
        outgoing: Outgoing,
    ) -> Result<(MessageId, u32), TalkError> {
        let Outgoing {
            sent,
            proposed,
            replies,
            blocks,
        } = outgoing;
        // One-tap answers go only with words to answer: never on a silent turn's files.
        let replies = if text.trim().is_empty() {
            Vec::new()
        } else {
            replies
        };
        let (hut_machine, hut_session) = match sink.take_executed_target() {
            Some(ExecutedTarget::Local) => (None, None),
            Some(ExecutedTarget::Hut { machine, session }) => (Some(machine), session),
            None => (pre_turn_hut, None),
        };
        let source = match hut_machine.as_deref() {
            Some(machine) => crate::services::reply_files::FileSource::Hut {
                machine,
                session: hut_session.as_deref(),
            },
            None => crate::services::reply_files::FileSource::Local,
        };
        let (text, sent) = crate::services::reply_files::attach_reply_files(
            &self.inner.uploads,
            self.inner.transfer.get(),
            source,
            text,
            sent,
        )
        .await;
        let ids: Vec<FileId> = sent.iter().map(|file| file.file.id).collect();
        let reply_agent_id = self.resolve_room_agent(room).await;
        let reply_hop = match self.inner.agent_turns.get() {
            Some(turns) => turns.reply_hop(prompt_message_id).await.unwrap_or(1),
            None => 1,
        };
        let answer = self
            .inner
            .messages
            .append_attributed_with_files(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: text.clone(),
                    reply_to: None,
                },
                &ids,
                Some(&reply_agent_id),
                reply_hop,
                None,
                self.inner.clock.now(),
            )
            .await?;
        let refs = crate::services::refs::refs_of(&text);
        crate::services::refs::keep(&self.inner.refs, answer.id, &text).await?;
        crate::services::proposals::keep(&self.inner.proposals, answer.id, &proposed).await?;
        crate::services::suggested_replies::keep(
            &self.inner.suggested_replies,
            answer.id,
            &replies,
        )
        .await?;
        crate::services::message_blocks::keep(
            &self.inner.blocks,
            answer.id,
            &blocks,
            self.inner.clock.now(),
        )
        .await?;
        let trace = sink.take_trace();
        let tool_count = count_trace_tools(trace.as_ref());
        let trace_summary = if let Some(trace) = trace {
            crate::services::traces::keep(&self.inner.traces, answer.id, trace).await?
        } else {
            None
        };
        let sent_files_stored: Vec<StoredFile> = sent.iter().map(|f| f.file.clone()).collect();
        self.push_chat_message(
            room,
            Some(turn_id),
            &answer,
            &[],
            &sent_files_stored,
            refs,
            trace_summary,
        )
        .await;
        // The reply is in the chat: the room is no longer busy, and the phones are told off
        // the turn, so the room's next turn doesn't wait for APNs or FCM. The assistant's own
        // news (an event's turn) stays off the phones in quiet hours.
        self.inner.live.end_turn(
            room,
            Some(turn_id),
            TurnEndReason::Replied,
            Some(crate::convert::message_to_api(answer.id)),
        );
        if start.from_owner || !self.inner.routines.is_quiet().await? {
            let body = if text.is_empty() {
                sent_files(&sent)
            } else {
                text
            };
            self.notify_reply(room, body);
        }
        Ok((answer.id, tool_count))
    }

    fn notify_reply(&self, room: RoomId, body: String) {
        let push = self.inner.push.clone();
        let pushing = Pushing::start(&self.inner.pushing);
        self.inner.tracker.spawn(async move {
            push.reply(room, &body).await;
            drop(pushing);
        });
    }

    /// The reply of `room`'s turn as its assistant `answered`, or how the turn ended without
    /// one: cut off by the shutdown (told to stop, it said nothing; or it failed because the
    /// shutdown stopped it), or failed, with the note in the chat.
    async fn reply_of(
        &self,
        room: RoomId,
        turn_id: u64,
        interrupted: bool,
        answered: Result<Result<Option<String>, AssistantError>, tokio::task::JoinError>,
    ) -> Result<Result<String, Ended>, TalkError> {
        match answered {
            Ok(Ok(None)) if self.inner.stopping.is_cancelled() => {
                tracing::info!(%room, "a turn was cut off by the shutdown");
                self.inner
                    .live
                    .end_turn(room, Some(turn_id), TurnEndReason::Stopped, None);
                Ok(Err(Ended::CutOff))
            }
            Ok(Ok(reply)) => Ok(Ok(reply.unwrap_or_default())),
            Ok(Err(error)) if self.shut_down_by(&error).await => {
                tracing::info!(
                    %room,
                    error = %error_chain(&error),
                    "a turn was cut off by the shutdown"
                );
                self.inner
                    .live
                    .end_turn(room, Some(turn_id), TurnEndReason::Stopped, None);
                Ok(Err(Ended::CutOff))
            }
            Ok(Err(error)) if interrupted => {
                tracing::info!(
                    %room,
                    error = %error_chain(&error),
                    "a turn was interrupted cleanly"
                );
                self.inner
                    .live
                    .end_turn(room, Some(turn_id), TurnEndReason::Stopped, None);
                Ok(Err(Ended::Settled))
            }
            Ok(Err(error)) => {
                tracing::error!(%room, error = %error_chain(&error), "the assistant failed");
                self.inner.live.end_turn(
                    room,
                    Some(turn_id),
                    if interrupted {
                        TurnEndReason::Stopped
                    } else {
                        TurnEndReason::Failed
                    },
                    None,
                );
                self.note_failure(room).await?;
                Ok(Err(Ended::Settled))
            }
            Err(join) => {
                tracing::error!(%room, error = %join, "the assistant panicked");
                self.inner
                    .live
                    .end_turn(room, Some(turn_id), TurnEndReason::Failed, None);
                self.note_failure(room).await?;
                Ok(Err(Ended::Settled))
            }
        }
    }

    /// A turn whose assistant failed: a note in the chat in place of a reply.
    async fn note_failure(&self, room: RoomId) -> Result<(), TalkError> {
        let note = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: FAILED.to_owned(),
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await?;
        self.push_chat_message(room, None, &note, &[], &[], Vec::new(), None)
            .await;
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "builds a wire ChatMessage for live push with its committed attachments, quotes, refs, and trace"
    )]
    async fn push_chat_message(
        &self,
        room: RoomId,
        turn: Option<u64>,
        message: &Message,
        resolved_quotes: &[(Message, ReplyQuote)],
        files: &[StoredFile],
        refs: Vec<MessageRef>,
        trace: Option<TraceSummary>,
    ) {
        let mut files_map: BTreeMap<MessageId, Vec<StoredFile>> = BTreeMap::new();
        if !files.is_empty() {
            files_map.insert(message.id, files.to_vec());
        }
        let mut quoted_slice: Vec<Message> = Vec::new();
        let mut message_quotes: BTreeMap<MessageId, Vec<ReplyQuote>> = BTreeMap::new();
        if !resolved_quotes.is_empty() {
            let unique_ids: Vec<MessageId> = resolved_quotes
                .iter()
                .map(|(q, _)| q.id)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            if let Ok(q_files) = self.inner.files.of_messages(&unique_ids).await {
                files_map.extend(q_files);
            }
            let mut entries = Vec::with_capacity(resolved_quotes.len());
            for (q, quote) in resolved_quotes {
                quoted_slice.push(q.clone());
                entries.push(quote.clone());
            }
            message_quotes.insert(message.id, entries);
        }
        let mut lines = crate::services::chat::chat_lines(
            std::slice::from_ref(message),
            &quoted_slice,
            &message_quotes,
            &BTreeMap::new(),
            &files_map,
            &BTreeSet::new(),
            self.inner.clock.now(),
        );
        if message.author == Author::Assistant
            && let Err(error) =
                crate::services::proposals::fill(&self.inner.proposals, &mut lines).await
        {
            tracing::warn!(%error, "an answer's proposals could not be read");
        }
        if message.author == Author::Assistant
            && let Err(error) =
                crate::services::suggested_replies::fill(&self.inner.suggested_replies, &mut lines)
                    .await
        {
            tracing::warn!(%error, "an answer's suggested replies could not be read");
        }
        if message.author == Author::Assistant
            && let Err(error) =
                crate::services::message_blocks::fill(&self.inner.blocks, &mut lines).await
        {
            tracing::warn!(%error, "an answer's message blocks could not be read");
        }
        if let Some(mut chat_msg) = lines.pop() {
            chat_msg.refs = refs;
            chat_msg.trace = trace;
            self.inner.live.push_message(room, turn, chat_msg);
        }
    }

    /// Pushes `title` and `detail` to the phones as an alert from `room`, whatever the quiet
    /// hours (the assistant's `tell_owner`); whether any phone could be told.
    pub async fn alert(&self, room: RoomId, title: &str, detail: &str) -> bool {
        self.inner.push.alert(room, title, detail).await;
        self.inner.push.ready().await
    }

    /// Attaches `block` to the currently running turn in `room`; returns `false` when no turn is
    /// active in `room`.
    #[must_use]
    pub fn attach_block(&self, room: RoomId, block: MessageBlock) -> bool {
        let mut turns = self.turns();
        let Some(entry) = turns.get_mut(&room) else {
            return false;
        };
        if !entry.active {
            return false;
        }
        entry.blocks.push(block);
        true
    }

    /// Appends a user chat message directly to `room` and pushes it via `LiveHub` without
    /// starting an assistant turn.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`] when storing the message fails.
    pub async fn post_user_message(
        &self,
        room: RoomId,
        text: String,
    ) -> Result<ChatMessage, TalkError> {
        let now = self.inner.clock.now();
        let stored = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text,
                    reply_to: None,
                },
                now,
            )
            .await?;
        let mut lines = crate::services::chat::chat_lines(
            std::slice::from_ref(&stored),
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeSet::new(),
            now,
        );
        let msg = lines.pop().unwrap_or_else(|| ChatMessage {
            id: crate::convert::message_to_api(stored.id),
            mine: true,
            event: false,
            text: stored.text,
            time: opensecond_core::message::age_label(stored.created_at, now),
            at: crate::convert::timestamp_to_api(stored.created_at),
            files: Vec::new(),
            reply: None,
            quotes: Vec::new(),
            refs: Vec::new(),
            trace: None,
            threads: Vec::new(),
            rollup: None,
            pinned: false,
            proposals: Vec::new(),
            author_agent_id: None,
            suggested_replies: Vec::new(),
            blocks: Vec::new(),
        });
        self.inner.live.push_message(room, None, msg.clone());
        Ok(msg)
    }

    async fn resolve_room_agent(&self, room: RoomId) -> opensecond_core::agents::AgentId {
        if let Some(turns) = self.inner.agent_turns.get()
            && let Ok(snapshot) = turns.scopes().snapshot().await
            && let Some(agent) = snapshot.dm_agent(room)
        {
            return agent;
        }
        if let Ok(Some(assignee)) = self.inner.tasks.assignee_of_room(room).await
            && let Some(agent) = assignee.agent_id()
        {
            return agent.clone();
        }
        opensecond_core::agents::AgentId::MAIN
    }

    /// Appends an assistant chat message carrying structured `blocks` and `suggested_replies` to
    /// `room` and pushes it via `LiveHub` without running an LLM turn.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`] when storing the message or attachments fails.
    pub async fn post_assistant_message(
        &self,
        room: RoomId,
        text: String,
        blocks: &[MessageBlock],
        suggested_replies: &[SuggestedReply],
    ) -> Result<ChatMessage, TalkError> {
        let now = self.inner.clock.now();
        let reply_agent_id = self.resolve_room_agent(room).await;
        let stored = self
            .inner
            .messages
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text,
                    reply_to: None,
                },
                Some(&reply_agent_id),
                0,
                None,
                now,
            )
            .await?;
        crate::services::message_blocks::keep(&self.inner.blocks, stored.id, blocks, now).await?;
        crate::services::suggested_replies::keep(
            &self.inner.suggested_replies,
            stored.id,
            suggested_replies,
        )
        .await?;
        let mut lines = crate::services::chat::chat_lines(
            std::slice::from_ref(&stored),
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeSet::new(),
            now,
        );
        let mut msg = lines.pop().unwrap_or_else(|| ChatMessage {
            id: crate::convert::message_to_api(stored.id),
            mine: false,
            event: false,
            text: stored.text,
            time: opensecond_core::message::age_label(stored.created_at, now),
            at: crate::convert::timestamp_to_api(stored.created_at),
            files: Vec::new(),
            reply: None,
            quotes: Vec::new(),
            refs: Vec::new(),
            trace: None,
            threads: Vec::new(),
            rollup: None,
            pinned: false,
            proposals: Vec::new(),
            author_agent_id: Some(opensecond_api::ids::ConfiguredAgentId::new(
                reply_agent_id.as_str(),
            )),
            suggested_replies: Vec::new(),
            blocks: Vec::new(),
        });
        msg.blocks = blocks.to_vec();
        msg.suggested_replies = suggested_replies.to_vec();
        self.inner.live.push_message(room, None, msg.clone());
        Ok(msg)
    }
}

/// What a turn's reply carries besides its text: the files the assistant sent, the tasks it
/// proposed and the one-tap answers it offered during the turn.
struct Outgoing {
    sent: Vec<crate::services::reply_files::AttachedFile>,
    proposed: Vec<crate::services::proposals::ProposalDraft>,
    /// Kept only with a reply that has something to answer: alone, they post nothing.
    replies: Vec<SuggestedReply>,
    /// Structured interactive cards attached during the turn.
    blocks: Vec<MessageBlock>,
}

impl Outgoing {
    /// Neither files, proposals, nor structured blocks (one-tap answers alone don't make a reply).
    fn is_empty(&self) -> bool {
        self.sent.is_empty() && self.proposed.is_empty() && self.blocks.is_empty()
    }
}

/// How old a cut-off message may be and still be answered at start: a mark older than this
/// outlived its turn some other way, and is settled without an answer.
const REPLAY_WITHIN: jiff::SignedDuration = jiff::SignedDuration::from_hours(1);

/// How old an unanswered message is before it is sent again.
const REDELIVER_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_mins(1);

/// Where `room`'s last stopped message is kept.
fn stopped_through(room: RoomId) -> SettingKey<i64> {
    if room == RoomId::MAIN {
        SettingKey::new("stoppedThrough")
    } else {
        SettingKey::named(format!("stoppedThrough:{room}"))
    }
}

/// How a turn starts: what the assistant is sent, who started it, the room's first status
/// How the room's own turn interacts with [`crate::services::agent_turns::AgentTurns`].
#[derive(Debug)]
enum OwnRouting {
    /// Not routed through the multi-agent router (events, redeliveries, replays).
    Unrouted,
    /// Routed through the multi-agent router; carries its unread slice when started immediately.
    Routed(Option<crate::services::agent_turns::OwnSlice>),
}

/// line, and the person's messages whose marks its end settles (a replay's, once).
#[derive(Debug)]
struct Start {
    prompt: String,
    from_owner: bool,
    is_event: bool,
    doing: String,
    marks: Vec<MessageId>,
    replay: bool,
    verified_sender: Option<VerifiedIdentity>,
    own_routing: OwnRouting,
}

/// How a turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// Answered, failed with the note, stopped by the owner, or with nothing to say.
    Settled,
    /// Cut off by the shutdown before it could answer.
    CutOff,
}

/// Trims `reply_quote`, drops blanks, and bounds it to [`opensecond_api::talk::REPLY_QUOTE_MAX`].
pub(crate) fn normalize_reply_quote(reply_quote: Option<String>) -> Option<String> {
    let trimmed = reply_quote?.trim().to_owned();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        trimmed
            .chars()
            .take(opensecond_api::talk::REPLY_QUOTE_MAX)
            .collect(),
    )
}

/// Trims `comment`, drops blanks, and bounds it to [`opensecond_api::talk::QUOTE_COMMENT_MAX`].
pub(crate) fn normalize_quote_comment(comment: Option<String>) -> Option<String> {
    let trimmed = comment?.trim().to_owned();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        trimmed
            .chars()
            .take(opensecond_api::talk::QUOTE_COMMENT_MAX)
            .collect(),
    )
}

/// Whether any of `quotes` carries a comment: then a reply says something even with no text.
pub(crate) fn any_comment(quotes: &[ReplyQuote]) -> bool {
    quotes.iter().any(|quote| {
        quote
            .comment
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty())
    })
}

/// Builds an ordered list of normalized [`ReplyQuote`] entries from incoming wire fields.
///
/// When `quotes` is non-empty it takes precedence (capped at [`MAX_REPLY_QUOTES`]); otherwise
/// legacy `reply_to` / `reply_quote` forms a 1-item list.
pub(crate) fn normalize_quotes(
    reply_to: Option<MessageId>,
    reply_quote: Option<String>,
    quotes: Vec<QuoteInput>,
) -> Vec<ReplyQuote> {
    if !quotes.is_empty() {
        return quotes
            .into_iter()
            .take(MAX_REPLY_QUOTES)
            .map(|q| ReplyQuote {
                target: message_from_api(q.message_id),
                excerpt: normalize_reply_quote(q.excerpt),
                comment: normalize_quote_comment(q.comment),
            })
            .collect();
    }
    match reply_to {
        Some(target) => vec![ReplyQuote {
            target,
            excerpt: normalize_reply_quote(reply_quote),
            comment: None,
        }],
        None => Vec::new(),
    }
}

/// Resolves `raw` quotes against `messages`, preserving order and dropping targets that do not exist.
pub(crate) async fn resolve_quotes(
    messages: &MessageStore,
    raw: Vec<ReplyQuote>,
) -> Result<Vec<(Message, ReplyQuote)>, DbError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<MessageId> = raw
        .iter()
        .map(|q| q.target)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let fetched = messages.get_many(&ids).await?;
    let by_id: HashMap<MessageId, Message> = fetched.into_iter().map(|m| (m.id, m)).collect();
    Ok(raw
        .into_iter()
        .filter_map(|q| by_id.get(&q.target).map(|quoted| (quoted.clone(), q)))
        .collect())
}

/// Batch-loads persisted quotes (with legacy fallback) for `lost` messages during replay/redelivery.
async fn load_resolved_quotes(
    messages: &MessageStore,
    lost: &[Message],
) -> Result<BTreeMap<MessageId, Vec<(Message, ReplyQuote)>>, DbError> {
    let ids: Vec<MessageId> = lost.iter().map(|m| m.id).collect();
    let mut stored_quotes = messages.quotes(&ids).await?;
    let mut legacy_excerpts = messages.reply_quotes(&ids).await?;
    let mut per_message: Vec<(MessageId, Vec<ReplyQuote>)> = Vec::with_capacity(lost.len());
    let mut target_ids: BTreeSet<MessageId> = BTreeSet::new();
    for msg in lost {
        let entries = match stored_quotes.remove(&msg.id) {
            Some(found) if !found.is_empty() => found,
            _ => match msg.reply_to {
                Some(target) => vec![ReplyQuote {
                    target,
                    excerpt: legacy_excerpts.remove(&msg.id),
                    comment: None,
                }],
                None => Vec::new(),
            },
        };
        for q in &entries {
            target_ids.insert(q.target);
        }
        per_message.push((msg.id, entries));
    }
    let ids_vec: Vec<MessageId> = target_ids.into_iter().collect();
    let fetched = messages.get_many(&ids_vec).await?;
    let by_id: HashMap<MessageId, Message> = fetched.into_iter().map(|m| (m.id, m)).collect();
    let mut out = BTreeMap::new();
    for (msg_id, entries) in per_message {
        let resolved: Vec<(Message, ReplyQuote)> = entries
            .into_iter()
            .filter_map(|q| by_id.get(&q.target).map(|m| (m.clone(), q)))
            .collect();
        if !resolved.is_empty() {
            out.insert(msg_id, resolved);
        }
    }
    Ok(out)
}

/// [`quote_clause`] with the person's `comment` on that quote, when there is one, after it:
/// `quoting from your message, 2026-11-26 10:41 UTC: "...": the comment`.
fn commented_clause(quoted: &Message, quote: &ReplyQuote) -> String {
    let clause = quote_clause(quoted, quote.excerpt.as_deref());
    match quote
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        Some(comment) => format!("{clause}: {comment}"),
        None => clause,
    }
}

fn quote_clause(quoted: &Message, excerpt: Option<&str>) -> String {
    let who = match quoted.author {
        Author::User => "their own message",
        Author::Assistant => "your message",
        Author::Event => "an event line",
    };
    let when = quoted.created_at.strftime("%Y-%m-%d %H:%M UTC");
    if let Some(excerpt) = excerpt.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("quoting from {who}, {when}: \u{201c}{excerpt}\u{201d}");
    }
    let text = opensecond_core::message::preview(&quoted.text, QUOTED_LENGTH);
    let text = if text.is_empty() {
        "(no text)".to_owned()
    } else {
        text
    };
    format!("replying to {who}, {when}: \u{201c}{text}\u{201d}")
}

/// The line in front of a reply's text that says which message it answers:
/// `(replying to your message, 2026-11-26 10:41 UTC: "...")`, or
/// `(quoting from your message, 2026-11-26 10:41 UTC: "...")` when an exact excerpt was selected,
/// followed by a blank line.
#[cfg(test)]
fn replying_to(quoted: Option<&Message>, excerpt: Option<&str>) -> String {
    let Some(quoted) = quoted else {
        return String::new();
    };
    format!("({})\n\n", quote_clause(quoted, excerpt))
}

/// Formats zero, one, or multiple resolved quotes as prompt context ahead of the reply text.
/// A quote the person commented on carries its own comment after it, so each comment is read
/// against the quote it is about.
pub(crate) fn replying_to_quotes(quotes: &[(Message, ReplyQuote)]) -> String {
    match quotes {
        [] => String::new(),
        [(parent, quote)] => format!("({})\n\n", commented_clause(parent, quote)),
        many => {
            let lines: Vec<String> = many
                .iter()
                .enumerate()
                .map(|(idx, (parent, quote))| {
                    format!("{}. {}", idx + 1, commented_clause(parent, quote))
                })
                .collect();
            format!(
                "(referencing {} quotes:\n{})\n\n",
                many.len(),
                lines.join("\n")
            )
        }
    }
}

/// A push's words for a reply that is files alone.
fn sent_files(files: &[Attachment]) -> String {
    match files {
        [one] if one.file.kind == FileKind::Image => "Sent a picture".to_owned(),
        [_] => "Sent a file".to_owned(),
        many => format!("Sent {} files", many.len()),
    }
}

/// Short single-line snippet of a user message for the queued messages tray: its text; with
/// none, what it says on its quotes; else what it quotes; else its files. Never blank for a
/// message that could be sent.
fn queued_preview(text: &str, quotes: &[(Message, ReplyQuote)], files: &[Attachment]) -> String {
    let single_line = crate::services::chat::one_line(text);
    let comments = one_lines(
        quotes
            .iter()
            .filter_map(|(_, quote)| quote.comment.as_deref()),
    );
    let excerpts = one_lines(
        quotes
            .iter()
            .map(|(quoted, quote)| quote.excerpt.as_deref().unwrap_or(&quoted.text)),
    );
    let line = if !single_line.is_empty() {
        single_line
    } else if !comments.is_empty() {
        comments.join(" \u{b7} ")
    } else if !excerpts.is_empty() {
        excerpts
            .iter()
            .map(|excerpt| format!("\u{201c}{excerpt}\u{201d}"))
            .collect::<Vec<_>>()
            .join(" ")
    } else if !files.is_empty() {
        sent_files(files)
    } else {
        String::new()
    };
    opensecond_core::message::preview(&line, QUEUED_PREVIEW_LENGTH)
}

/// The non-blank `parts`, each made one line.
fn one_lines<'a>(parts: impl Iterator<Item = &'a str>) -> Vec<String> {
    parts
        .map(crate::services::chat::one_line)
        .filter(|line| !line.is_empty())
        .collect()
}

/// A turn's place in its room, given back when the turn ends (or is dropped).
#[derive(Debug)]
struct Slot {
    service: TalkService,
    room: RoomId,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(entry) = self.service.turns().get_mut(&self.room) {
            entry.count = entry.count.saturating_sub(1);
        }
        self.service
            .inner
            .in_flight
            .send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// One reply's push on its way: counted from its start until it is dropped, however it ends.
struct Pushing(watch::Sender<usize>);

impl Pushing {
    fn start(count: &watch::Sender<usize>) -> Self {
        count.send_modify(|count| *count += 1);
        Self(count.clone())
    }
}

impl Drop for Pushing {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// Sets the room's live value back to none when a turn ends, however it ends, and forgets
/// its stop.
struct EndOfTurn {
    service: TalkService,
    room: RoomId,
    turn_id: u64,
}

impl Drop for EndOfTurn {
    fn drop(&mut self) {
        self.service
            .inner
            .live
            .end_turn(self.room, Some(self.turn_id), TurnEndReason::Idle, None);
        if let Some(turns) = self.service.turns().get_mut(&self.room) {
            turns.running = None;
            turns.started = None;
            turns.verified_sender = None;
        }
    }
}

/// Counts recorded tool calls from a finished turn trace without truncating.
fn count_trace_tools(trace: Option<&RecordedTrace>) -> u32 {
    trace.map_or(0, |trace| {
        u32::try_from(
            trace
                .steps
                .iter()
                .filter(|step| step.kind == LiveStepKind::Tool)
                .count(),
        )
        .unwrap_or(u32::MAX)
    })
}

/// An error and its sources, joined with ": ", for a log line.
fn error_chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;
    use opensecond_core::RoomId;

    fn msg(id: i64, author: Author, text: &str) -> Message {
        Message {
            id: MessageId::new(id),
            room: RoomId::MAIN,
            author,
            text: text.to_owned(),
            created_at: Timestamp::from_second(1_800_000_000).unwrap(),
            reply_to: None,
            author_agent_id: None,
            hop: 0,
            run_id: None,
        }
    }

    #[test]
    fn normalize_reply_quote_trims_drops_blanks_and_bounds_length() {
        assert_eq!(normalize_reply_quote(None), None);
        assert_eq!(normalize_reply_quote(Some("  \n\t ".to_owned())), None);
        assert_eq!(
            normalize_reply_quote(Some("  exact clause  ".to_owned())).as_deref(),
            Some("exact clause")
        );
        let over = "é".repeat(opensecond_api::talk::REPLY_QUOTE_MAX + 25);
        let bounded = normalize_reply_quote(Some(over)).unwrap();
        assert_eq!(
            bounded.chars().count(),
            opensecond_api::talk::REPLY_QUOTE_MAX
        );
    }

    #[test]
    fn replying_to_formats_custom_excerpt_distinctly_from_full_reply() {
        let quoted = msg(1, Author::Assistant, "Long opening sentence in a message.");
        let custom = replying_to(Some(&quoted), Some("  exact clause  "));
        assert!(custom.starts_with("(quoting from your message, "));
        assert!(custom.contains(": \u{201c}exact clause\u{201d})\n\n"));

        let full = replying_to(Some(&quoted), None);
        assert!(full.starts_with("(replying to your message, "));
        assert!(full.contains("Long opening sentence"));
    }

    #[test]
    fn normalize_quotes_prefers_array_falls_back_to_legacy_and_bounds_count() {
        use opensecond_api::ids::MessageId as ApiMessageId;

        let empty = normalize_quotes(None, Some("ignored".to_owned()), Vec::new());
        assert_eq!(empty, Vec::<ReplyQuote>::new());

        let legacy = normalize_quotes(
            Some(MessageId::new(7)),
            Some("  legacy excerpt ".to_owned()),
            Vec::new(),
        );
        assert_eq!(
            legacy,
            vec![ReplyQuote {
                target: MessageId::new(7),
                excerpt: Some("legacy excerpt".to_owned()),
                comment: None,
            }]
        );

        let many: Vec<QuoteInput> = (1..=10)
            .map(|i| QuoteInput::excerpt(ApiMessageId::new(i), format!("  item {i}  ")))
            .collect();
        let normalized = normalize_quotes(Some(MessageId::new(99)), None, many);
        assert_eq!(normalized.len(), MAX_REPLY_QUOTES);
        assert_eq!(normalized[0].target, MessageId::new(1));
        assert_eq!(normalized[0].excerpt.as_deref(), Some("item 1"));
        assert_eq!(normalized[7].target, MessageId::new(8));
    }

    #[test]
    fn replying_to_quotes_formats_empty_single_and_numbered_multi() {
        assert_eq!(replying_to_quotes(&[]), "");

        let first = msg(1, Author::Assistant, "First full text.");
        let second = msg(2, Author::User, "Second user message.");

        let single = replying_to_quotes(&[(first.clone(), excerpt(&first, Some("First")))]);
        assert_eq!(single, replying_to(Some(&first), Some("First")));

        let multi = replying_to_quotes(&[
            (first.clone(), excerpt(&first, Some("  First  "))),
            (second.clone(), excerpt(&second, None)),
        ]);
        assert!(multi.starts_with("(referencing 2 quotes:\n"));
        assert!(multi.contains("\n1. quoting from your message, "));
        assert!(multi.contains(": \u{201c}First\u{201d}\n"));
        assert!(multi.contains("\n2. replying to their own message, "));
        assert!(multi.contains(": \u{201c}Second user message.\u{201d})\n\n"));
    }

    fn excerpt(quoted: &Message, excerpt: Option<&str>) -> ReplyQuote {
        ReplyQuote {
            target: quoted.id,
            excerpt: excerpt.map(str::to_owned),
            comment: None,
        }
    }

    fn commented(quoted: &Message, excerpt: Option<&str>, comment: &str) -> ReplyQuote {
        ReplyQuote {
            comment: Some(comment.to_owned()),
            ..self::excerpt(quoted, excerpt)
        }
    }

    #[test]
    fn replying_to_quotes_pairs_each_quote_with_its_own_comment() {
        let first = msg(
            1,
            Author::Assistant,
            "Plan: ship on Friday. Then write the docs.",
        );
        let second = msg(2, Author::Assistant, "Second whole answer.");

        let single = replying_to_quotes(&[(
            first.clone(),
            commented(&first, Some("ship on Friday"), "  why not Thursday?  "),
        )]);
        assert!(single.starts_with("(quoting from your message, "));
        assert!(single.ends_with(": \u{201c}ship on Friday\u{201d}: why not Thursday?)\n\n"));

        let multi = replying_to_quotes(&[
            (
                first.clone(),
                commented(&first, Some("ship on Friday"), "why not Thursday?"),
            ),
            (first.clone(), excerpt(&first, Some("write the docs"))),
            (second.clone(), commented(&second, None, "summarise this")),
        ]);
        assert!(multi.starts_with("(referencing 3 quotes:\n"));
        assert!(multi.contains("\n1. quoting from your message, "));
        assert!(multi.contains(": \u{201c}ship on Friday\u{201d}: why not Thursday?\n2. "));
        assert!(multi.contains(": \u{201c}write the docs\u{201d}\n3. replying to your message, "));
        assert!(multi.ends_with(": \u{201c}Second whole answer.\u{201d}: summarise this)\n\n"));

        // A blank comment leaves the quote's line as it was.
        let blank = replying_to_quotes(&[(first.clone(), commented(&first, Some("Plan"), "  "))]);
        assert_eq!(blank, replying_to(Some(&first), Some("Plan")));
    }

    #[test]
    fn normalize_quotes_keeps_trimmed_bounded_comments() {
        use opensecond_api::ids::MessageId as ApiMessageId;

        let over = "x".repeat(opensecond_api::talk::QUOTE_COMMENT_MAX + 5);
        let quotes = normalize_quotes(
            None,
            None,
            vec![
                QuoteInput::excerpt(ApiMessageId::new(1), "a").with_comment(" first "),
                QuoteInput::message(ApiMessageId::new(2)),
                QuoteInput {
                    comment: Some("   ".to_owned()),
                    ..QuoteInput::message(ApiMessageId::new(3))
                },
                QuoteInput {
                    comment: Some(over),
                    ..QuoteInput::message(ApiMessageId::new(4))
                },
            ],
        );
        assert_eq!(quotes[0].comment.as_deref(), Some("first"));
        assert_eq!(quotes[1].comment, None);
        assert_eq!(quotes[2].comment, None);
        assert_eq!(
            quotes[3].comment.as_ref().map(|c| c.chars().count()),
            Some(opensecond_api::talk::QUOTE_COMMENT_MAX)
        );
        assert!(any_comment(&quotes));
        assert!(!any_comment(&quotes[1..3]));
    }

    fn picture() -> Attachment {
        Attachment {
            file: StoredFile {
                id: FileId::new(1),
                stored_name: "1.png".to_owned(),
                name: "shot.png".to_owned(),
                kind: FileKind::Image,
                size: 10,
                created_at: Timestamp::from_second(1_800_000_000).unwrap(),
            },
            path: std::path::PathBuf::from("1.png"),
        }
    }

    #[test]
    fn queued_preview_shows_a_lone_quote_comment_when_the_text_is_blank() {
        let plan = msg(1, Author::Assistant, "Plan: ship on Friday.");
        let quotes = [(
            plan.clone(),
            commented(&plan, Some("ship on Friday"), "  why not\n Thursday?  "),
        )];
        assert_eq!(queued_preview("  \n ", &quotes, &[]), "why not Thursday?");
    }

    #[test]
    fn queued_preview_joins_every_quote_comment_and_skips_blank_ones() {
        let first = msg(
            1,
            Author::Assistant,
            "Plan: ship on Friday. Then write the docs.",
        );
        let second = msg(2, Author::Assistant, "Second whole answer.");
        let quotes = [
            (
                first.clone(),
                commented(&first, Some("ship on Friday"), "why not Thursday?"),
            ),
            (
                first.clone(),
                commented(&first, Some("write the docs"), "   "),
            ),
            (second.clone(), commented(&second, None, "summarise this")),
        ];
        assert_eq!(
            queued_preview("", &quotes, &[picture()]),
            "why not Thursday? \u{b7} summarise this"
        );

        let long = "word ".repeat(60);
        let quotes = [
            (first.clone(), commented(&first, None, &long)),
            (second.clone(), commented(&second, None, &long)),
        ];
        let shown = queued_preview("", &quotes, &[]);
        assert!(shown.ends_with('\u{2026}'));
        assert!(shown.chars().count() <= QUEUED_PREVIEW_LENGTH + 1);
    }

    #[test]
    fn queued_preview_falls_back_to_what_is_quoted_then_to_the_files() {
        let first = msg(1, Author::Assistant, "Plan: ship on Friday.");
        let second = msg(2, Author::User, "  Whole\nmessage  ");
        let quotes = [
            (first.clone(), excerpt(&first, Some("ship on Friday"))),
            (second.clone(), excerpt(&second, None)),
        ];
        assert_eq!(
            queued_preview("", &quotes, &[picture()]),
            "\u{201c}ship on Friday\u{201d} \u{201c}Whole message\u{201d}"
        );

        let silent = msg(3, Author::Assistant, "  ");
        let quotes = [(silent.clone(), excerpt(&silent, None))];
        assert_eq!(queued_preview("", &quotes, &[picture()]), "Sent a picture");
        assert_eq!(
            queued_preview("", &[], &[picture(), picture()]),
            "Sent 2 files"
        );
    }

    #[test]
    fn queued_preview_keeps_the_message_text_when_there_is_some() {
        let plan = msg(1, Author::Assistant, "Plan: ship on Friday.");
        let quotes = [(
            plan.clone(),
            commented(&plan, Some("ship on Friday"), "why not Thursday?"),
        )];
        assert_eq!(
            queued_preview(" Also\n check the docs ", &quotes, &[picture()]),
            "Also check the docs"
        );
    }
}
