//! Core types, traits, constants, and dependency structs for room conversations and turns.

use std::error::Error;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_api::live::{LiveActivityGroup, LivePlanItem, LiveStep, LiveSubagent};
use opensecond_api::talk::BusySendMode;
use opensecond_core::message::Message;
use opensecond_core::{Clock, MessageId, QueuedId, RoomId, Token};
use opensecond_db::{
    AgentStore, DbError, EventStore, FileStore, MessageBlockStore, MessageProposalStore,
    MessageRefStore, MessageStore, MessageTraceStore, QueuedMessageStore, RoomStore, SettingKey,
    SettingStore, SuggestedReplyStore, TaskStore,
};
use tokio_util::sync::CancellationToken;

use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::activity::ActivityLog;
use crate::services::learning::LearningService;
use crate::services::live::LiveHub;
use crate::services::live_steps::RecordedTrace;
use crate::services::notes::NoteService;
use crate::services::private::PrivatePaths;
use crate::services::push::PushService;
use crate::services::routines::RoutineService;
use crate::services::turn_timing::TurnTiming;
use crate::services::uploads::{Attachment, UploadService};

/// Turns a room may have at once, the running one included; one more message is refused.
pub const MAX_WAITING: usize = 8;

/// What the assistant is doing at the start of a turn, before it says otherwise.
pub(super) const READING: &str = "Reading your new messages";

/// The event line stored when the assistant fails; the cause goes to the log only.
pub(super) const FAILED: &str = "Something went wrong while answering. Try again.";

/// The event line stored when the owner stops a turn.
pub(super) const STOPPED: &str = "Stopped.";

/// Setting key storing the persisted busy-send behavior (`"queue"` or `"interrupt"`).
pub(super) const BUSY_SEND_MODE: SettingKey<BusySendMode> = SettingKey::new("busySendMode");

/// Maximum characters of a queued message shown in the queued messages tray.
pub(super) const QUEUED_PREVIEW_LENGTH: usize = 140;

/// How long a turn whose assistant was stopped from outside waits for shutdown.
pub(super) const CUT_OFF_WAIT: Duration = Duration::from_secs(3);

/// A reply that is only this says the assistant looked and has nothing to say.
pub use opensecond_core::agents::turn_taking::NO_REPLY;

/// The activity line a turn answered with [`NO_REPLY`] leaves (the Lab counts them).
pub const QUIET_TURN_LINE: &str = "Checked · nothing for the owner";

/// Characters of a quoted message the assistant is shown with a reply to it.
pub(super) const QUOTED_LENGTH: usize = 600;

/// How old a cut-off message may be and still be answered at start.
pub(super) const REPLAY_WITHIN: jiff::SignedDuration = jiff::SignedDuration::from_hours(1);

/// How old an unanswered message is before it is sent again.
pub(super) const REDELIVER_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_mins(1);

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
    /// The files the person attached to `said`, in the uploads folder.
    pub files: Vec<Attachment>,
    /// Cancelled when the server starts shutting down.
    pub stopping: CancellationToken,
    /// What the assistant is sent.
    pub prompt: String,
    /// The owner's own message started this turn (an event otherwise).
    pub from_owner: bool,
    /// Whether this turn may end silently with [`NO_REPLY`].
    pub allow_no_reply: bool,
    /// A server-generated `Event:` turn.
    pub is_event: bool,
    /// Cancelled when the owner stops this turn or pauses the assistant.
    pub interrupt: CancellationToken,
    /// The room's token for the MCP endpoint (`Authorization: Bearer ...`).
    pub agent_token: Option<Token>,
    /// Start a fresh agent session instead of resuming the kept one.
    pub fresh_session: bool,
    /// `true` when executed by a cross-Space or bounded-thread Guest.
    pub is_guest: bool,
    /// The session lane it runs on (ADR 0045).
    pub lane: opensecond_core::execution::ExecutionLaneKey,
    /// Cached scope snapshot carried from routing/turn start to avoid redundant DB snapshots.
    pub scope_snapshot: Option<Arc<crate::services::scopes::ScopeSnapshot>>,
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
    lane: Option<String>,
    private: PrivatePaths,
    trace: Arc<Mutex<Option<RecordedTrace>>>,
    executed_target: Arc<Mutex<Option<ExecutedTarget>>>,
    timing: Arc<TurnTiming>,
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
            timing: Arc::new(TurnTiming::new(room, false)),
        }
    }

    /// Attaches a turn timing tracker so streaming events automatically capture TTFT and activity.
    #[must_use]
    pub fn with_timing(mut self, timing: Arc<TurnTiming>) -> Self {
        self.timing = timing;
        self
    }

    /// The turn timing tracker attached to this sink.
    #[must_use]
    pub const fn timing(&self) -> &Arc<TurnTiming> {
        &self.timing
    }

    /// Sends the turn's steps to `agent`'s own lane in the room.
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

    #[must_use]
    pub(crate) const fn private(&self) -> &PrivatePaths {
        &self.private
    }

    pub(crate) fn set_trace(&self, trace: RecordedTrace) {
        let mut slot = self.trace.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = Some(trace);
    }

    pub(crate) fn clear_trace(&self) {
        let mut slot = self.trace.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = None;
    }

    #[must_use]
    pub(crate) fn take_trace(&self) -> Option<RecordedTrace> {
        self.trace
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    pub(crate) fn set_executed_target(&self, target: ExecutedTarget) {
        let mut slot = self
            .executed_target
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = Some(target);
    }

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

    /// Shows the turn's trail of steps, grouped summaries, and `doing` as one change.
    pub fn activity(
        &self,
        doing: Option<String>,
        steps: &[LiveStep],
        groups: &[LiveActivityGroup],
    ) {
        if doing.is_some() || !steps.is_empty() {
            self.timing.mark_first_activity();
        }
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
        let text = text.into();
        if !text.is_empty() {
            self.timing.mark_first_token();
        }
        self.hub
            .push_delta_in(self.room, self.lane.as_deref(), true, &text);
    }

    /// Starts a fresh answer text block on the live stream.
    pub fn text_start(&self) {
        self.hub
            .push_delta_in(self.room, self.lane.as_deref(), true, "");
    }

    /// Appends an incremental reply text delta to the live stream.
    pub fn text_delta(&self, delta: &str) {
        if !delta.is_empty() {
            self.timing.mark_first_token();
        }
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
        if !delta.is_empty() {
            self.timing.mark_first_activity();
        }
        self.hub
            .push_think_in(self.room, self.lane.as_deref(), false, delta, heading);
    }

    /// Replaces the live thinking summary buffer on the live stream.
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

    /// The error for an assistant stopped from outside before it could answer.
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

/// What hears each of the owner's messages in a room as soon as it is stored.
pub trait OwnerHeard: fmt::Debug + Send + Sync {
    /// The owner just said something in `room`.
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

    /// Takes `room`'s next answer as its account running out.
    fn test_limit(&self, room: RoomId) {
        let _ = room;
    }

    /// Closes whatever it keeps running between turns.
    fn close_all(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    /// Closes what has sat idle too long.
    fn close_idle(&self) {}

    /// Whether it has something to think with now.
    fn can_think(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { true })
    }

    /// The accounts its sessions run on, in the order they are tried.
    fn accounts(&self) -> Vec<(String, Option<opensecond_core::failover::Limit>)> {
        Vec::new()
    }

    /// Takes account `id` out of [`Self::accounts`] for as long as it runs.
    fn remove_account(&self, id: &str) -> bool {
        let _ = id;
        false
    }

    /// Open rooms and the accounts their active sessions run on.
    fn open_room_accounts(&self) -> Vec<(RoomId, String)> {
        Vec::new()
    }

    /// Binds [`crate::services::pools::PoolService`].
    fn use_pools(&self, _pools: crate::services::pools::PoolService) {}

    /// Binds [`crate::services::compute::ComputeService`].
    fn use_compute(&self, _compute: crate::services::compute::ComputeService) {}

    /// Drops any cached in-memory runtime session for `room` on manual "Start afresh".
    fn reset_room_session(&self, _room: RoomId) {}

    /// Drops any cached in-memory runtime session for `(room, agent)` when `agent` is removed.
    fn reset_agent_lane_session(&self, _room: RoomId, _agent: &opensecond_core::agents::AgentId) {}

    /// Binds hut turn execution onto an assistant that routes by room target.
    fn use_runner_turns(
        &self,
        _runner_turns: Arc<crate::services::runner_turns::RunnerAssistant>,
        _targets: crate::services::room_target::RoomTargetService,
    ) {
    }

    /// Reads the default system prompt for `room` so a hut turn gets the same instructions.
    fn room_prompt(&self, _room: RoomId) -> BoxFuture<'_, Result<Option<String>, DbError>> {
        Box::pin(async { Ok(None) })
    }

    /// Reads the system prompt for `agent` in `room` so a hut turn gets the right instructions.
    fn room_prompt_for<'a>(
        &'a self,
        room: RoomId,
        _agent: &'a opensecond_core::agents::AgentId,
        is_guest: bool,
    ) -> BoxFuture<'a, Result<Option<String>, DbError>> {
        if is_guest {
            Box::pin(async { Ok(None) })
        } else {
            self.room_prompt(room)
        }
    }

    /// SHA-256 hex fingerprint of the static base system prompt for `agent` (excluding dynamic
    /// room context such as active thread lists). Returning `Some(hash)` lets hut turns reopen
    /// warm sessions with handover history when kernel prompts or agent config change.
    fn room_prompt_fingerprint<'a>(
        &'a self,
        _room: RoomId,
        _agent: &'a opensecond_core::agents::AgentId,
        _is_guest: bool,
    ) -> BoxFuture<'a, Result<Option<String>, DbError>> {
        Box::pin(async { Ok(None) })
    }

    /// Binds [`crate::services::nodes::NodeService`].
    fn use_nodes(&self, _nodes: crate::services::nodes::NodeService) {}

    /// Binds [`crate::services::room_context::RoomContextService`].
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
    /// A retry presented a `client_id` already committed in this room; no new row or turn ran.
    Duplicate(Message),
    /// An earlier turn still runs in its room: it waits in the room's queue, out of the chat.
    Queued(QueuedId),
}

impl Said {
    /// The message, when it is in the chat already.
    #[must_use]
    pub fn message(&self) -> Option<&Message> {
        match self {
            Self::Posted(message) | Self::Duplicate(message) => Some(message),
            Self::Queued(_) => None,
        }
    }
}

/// How a message the server tells a room is put to its assistant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Framing {
    Event,
    Channel,
}

/// What started a turn, as the memory tools ask (ADR 0034).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnStart {
    /// The owner's own message (an event otherwise).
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
    /// The owner's quick notes.
    pub notes: NoteService,
    /// The rooms' events.
    pub events: EventStore,
    /// The corrections.
    pub learning: LearningService,
    /// The configured agents.
    pub agents: AgentStore,
    /// Task store used to resolve authoritative persisted `thread_work.fence_token`.
    pub tasks: TaskStore,
    /// Which files each message came with.
    pub files: FileStore,
    /// The person's messages held back behind a running turn.
    pub held: QueuedMessageStore,
    /// The uploads folder those files are in.
    pub uploads: UploadService,
    /// Paths that never carry tool trace details.
    pub private: PrivatePaths,
}
