//! The reply as it is being written: `GET /api/live?room=`, a stream of server-sent events.
//!
//! The stream is `text/event-stream`. Each event is one line, `data: <json>`, then a blank line,
//! and its JSON is a [`LiveEvent`]: a [`Live`] object while the assistant works
//! ([`LiveEvent::Working`]), and `null` when nothing is being written ([`LiveEvent::Idle`]: its
//! turn has ended and the answer is in the chat now, so fetch the state). The first event, sent
//! at once, is the room as it is. A comment line `: ping` comes every [`PING_INTERVAL_SECS`]
//! seconds so proxies keep a quiet stream open. The events carry no `event:` or `id:` field.

use serde::{Deserialize, Serialize};

use crate::chat::ChatMessage;
use crate::ids::{MessageId, RoomId};
use crate::open_enum::open_enum;
use crate::serde_util::is_false;
use crate::time::Timestamp;

/// How often the server writes a `: ping` comment on a quiet stream, in seconds.
pub const PING_INTERVAL_SECS: u64 = 15;

/// The most steps a [`Live`] carries: the latest ones of its turn.
pub const MAX_STEPS: usize = 20;

/// Query parameter version (`?v=2`) for the sequenced v2 room live stream.
pub const LIVE_STREAM_V2: u8 = 2;
/// Query parameter version (`?v=3`) for the sequenced v3 room live stream (with checklists,
/// grouped activity summaries, and live subagents).
pub const LIVE_STREAM_V3: u8 = 3;
/// Query parameter version (`?v=4`) for the sequenced v4 room live stream: v3 plus the live
/// turns of every other Agent working in the room at the same time ([`LiveSnapshot::lanes`] and
/// events whose [`LiveDelta::agent_id`] names that Agent). Older versions see only the room's own
/// Agent, so a client that keeps one live turn per room is never overwritten by another's.
pub const LIVE_STREAM_V4: u8 = 4;
/// Query parameter version (`?v=5`) for the sequenced v5 room live stream: v4 semantics with
/// server-buffered reply delivery (`typing` heartbeats and debounced steps) enabled by default.
pub const LIVE_STREAM_V5: u8 = 5;

/// SSE `event:` name for a v2 full live snapshot (sent on connect and after lag).
pub const SNAPSHOT_EVENT: &str = "snapshot";
/// SSE `event:` name for a v2 incremental assistant text delta.
pub const DELTA_EVENT: &str = "delta";
/// SSE `event:` name for a v2 incremental thinking summary delta.
pub const THINK_EVENT: &str = "think";
/// SSE `event:` name for a v2 step / status update.
pub const STEP_EVENT: &str = "step";
/// SSE `event:` name for a v3 structured live checklist update.
pub const PLAN_EVENT: &str = "plan";
/// SSE `event:` name for a v3 live subagents status update.
pub const SUBAGENT_EVENT: &str = "subagent";
/// SSE `event:` name for a buffered-delivery typing heartbeat / phase transition (`?v=5` or
/// `?delivery=buffered`).
pub const TYPING_EVENT: &str = "typing";
/// SSE `event:` name for a committed room chat message.
///
/// Named `"chat_message"` (never `"message"`) so it never collides with unnamed SSE frames,
/// which default to event type `"message"`.
pub const MESSAGE_EVENT: &str = "chat_message";
/// SSE `event:` name for the end of a turn on the v2 stream.
pub const TURN_END_EVENT: &str = "turn_end";
/// SSE `event:` name for a change to the room's queued messages (one queued, edited, cancelled,
/// moved up, or started).
pub const QUEUE_EVENT: &str = "queue";
/// SSE `event:` name for a compressed SSE frame emitted when `?sseCompress=zstd` is active.
pub const ZSTD_FRAME_EVENT: &str = "zstd";
/// Minimum serialized `chat_message` payload length (strictly exceeded) eligible for per-frame
/// Zstd compression when `?sseCompress=zstd` is negotiated.
pub const SSE_COMPRESS_MIN_BYTES: usize = 2_048;

/// What the assistant is doing while it works in a room.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Live {
    /// The answer so far. May stay empty until the final answer reaches the chat.
    pub text: String,
    /// Its current step, one plain line; none at the very start.
    pub doing: Option<String>,
    /// The turn's steps so far, oldest first, at most [`MAX_STEPS`] (the latest): its thinking,
    /// tool calls, helper agents and the agent's own work (compaction). Left out when there are
    /// none, so a client that only reads `doing` sees the same object as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<LiveStep>,
    /// Masked live thinking summary tail while reasoning, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    /// Masked short heading for the active thinking block, when extracted.
    #[serde(
        rename = "thinkingHeading",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub thinking_heading: Option<String>,
    /// Live turn checklist (`update_steps`, ACP `plan`, or `TodoWrite`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<LivePlanItem>,
    /// Plain human-readable step lines derived strictly from explicit plan steps for the
    /// Tap-to-Peek Thinking sheet (never raw tool calls, filenames, or JSON).
    #[serde(
        rename = "thinkingSteps",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub thinking_steps: Vec<ThinkingStep>,
    /// Purposeful grouped work summaries folded from [`Self::steps`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<LiveActivityGroup>,
    /// Active and completed helper subagents in this turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<LiveSubagent>,
    /// When the running turn started, for elapsed timers.
    #[serde(rename = "startedAt", default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    /// Monotonic server turn id for correlating deltas and committed messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    /// Latest conversation context window usage while this turn is running, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<crate::room_context::RoomContextUsage>,
    /// The Agent whose turn this is (`main` for the owner's assistant), when the server knows.
    #[serde(rename = "agentId", default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// That Agent's name, as the apps show it.
    #[serde(rename = "agentName", default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// One step of a turn, as the assistant's activity trail shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveStep {
    /// Its id, unique within the turn: a tool call's own id, or one the server gives.
    pub id: String,
    /// What kind of step it is.
    pub kind: LiveStepKind,
    /// What it does, one plain line (`Reading main.rs`, `Thinking…`).
    pub label: String,
    /// Where it is.
    pub status: LiveStepStatus,
    /// What it did, when the server knows: the files it touched, its command and exit code, an
    /// edit's diff. The live stream leaves out diffs and outputs (a trace keeps them,
    /// [`crate::trace`]); a step on a private path has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<StepDetail>,
}

impl LiveStep {
    /// The step as the live stream sends it: its detail without diff or output.
    #[must_use]
    pub fn light(&self) -> Self {
        Self {
            detail: self.detail.as_ref().map(StepDetail::light),
            ..self.clone()
        }
    }
}

/// What a step did: the files it touched, its command and how it ended, an edit's diff.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StepDetail {
    /// The files it read or changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<TouchedFile>,
    /// The command it ran, masked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The command's exit code, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// The last of the command's output ([`crate::trace::OUTPUT_TAIL`] bytes), masked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// An edit's diff, unified (`-` old lines, `+` new ones), masked; at most
    /// [`crate::trace::MAX_DIFF`] bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    /// Its diff or output was cut to fit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

impl StepDetail {
    /// Without its diff and output, as the live stream sends it.
    #[must_use]
    pub fn light(&self) -> Self {
        Self {
            files: self.files.clone(),
            command: self.command.clone(),
            exit: self.exit,
            output: None,
            diff: None,
            cut: self.cut,
        }
    }

    /// Whether it says nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.command.is_none()
            && self.exit.is_none()
            && self.output.is_none()
            && self.diff.is_none()
    }
}

/// A file a step touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TouchedFile {
    /// Its path, as the agent named it.
    pub path: String,
    /// The step changed it (otherwise it read it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
    /// Lines added.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub added: u32,
    /// Lines removed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub removed: u32,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if takes a reference"
)]
const fn is_zero(n: &u32) -> bool {
    *n == 0
}

open_enum! {
    /// What kind of step a [`LiveStep`] is.
    pub enum LiveStepKind {
        /// The model reasoning between other steps.
        Thinking = "thinking",
        /// A tool call.
        Tool = "tool",
        /// A helper agent the assistant started.
        Subagent = "subagent",
        /// The agent's own work, such as compacting its conversation.
        System = "system",
    }
}

open_enum! {
    /// Where a [`LiveStep`] is.
    pub enum LiveStepStatus {
        /// Still going.
        Running = "running",
        /// Finished.
        Done = "done",
        /// Ended with an error.
        Failed = "failed",
    }
}

open_enum! {
    /// Where a [`LivePlanItem`] is in the turn's live checklist.
    pub enum LivePlanStatus {
        /// Not started yet.
        Pending = "pending",
        /// Currently being carried out.
        InProgress = "in_progress",
        /// Completed successfully.
        Done = "done",
        /// Explicitly skipped.
        Skipped = "skipped",
        /// Stopped or failed.
        Failed = "failed",
    }
}

/// One checklist item in the assistant's live turn plan (`update_steps`, ACP `plan`, or `TodoWrite`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LivePlanItem {
    /// Stable identifier within the live plan.
    pub id: String,
    /// Short imperative title.
    pub title: String,
    /// Current status (`pending`, `in_progress`, `done`, `skipped`, `failed`).
    pub status: LivePlanStatus,
    /// Optional progressive-tense wording while running (`activeForm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_label: Option<String>,
}

open_enum! {
    /// Normalized work category for a [`LiveActivityGroup`].
    pub enum LiveGroupKind {
        /// File read / inspect operations.
        Read = "read",
        /// Codebase search / glob / grep operations.
        Search = "search",
        /// File edits / writes.
        Edit = "edit",
        /// Shell command execution.
        Run = "run",
        /// Helper agent delegation.
        Subagent = "subagent",
        /// MCP tool calls.
        Mcp = "mcp",
        /// Web search / fetch operations.
        Web = "web",
        /// Runtime system actions such as context compaction.
        System = "system",
        /// Other tool calls.
        Tool = "tool",
    }
}

/// Purposeful grouped summary folding consecutive related [`LiveStep`] records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveActivityGroup {
    /// Stable identifier within the turn.
    pub id: String,
    /// Normalized activity kind (`read`, `search`, `edit`, `run`, `subagent`, `mcp`, `web`, `system`, `tool`).
    pub kind: LiveGroupKind,
    /// Calm grouped summary (`Read 3 files`, `Edited 2 files`, `Running tests`).
    pub summary: String,
    /// Aggregate execution status (`running`, `done`, `failed`).
    pub status: LiveStepStatus,
    /// Number of raw steps combined into this group.
    pub count: u32,
    /// Underlying [`LiveStep::id`] entries in this group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_ids: Vec<String>,
    /// Deduplicated touched files across steps in this group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<TouchedFile>,
}

open_enum! {
    /// Lifecycle state of a live helper [`LiveSubagent`].
    pub enum LiveSubagentStatus {
        /// Actively working.
        Running = "running",
        /// Finished cleanly.
        Done = "done",
        /// Ended with an error.
        Failed = "failed",
    }
}

/// Live telemetry for a helper subagent spawned during a turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveSubagent {
    /// Call id that spawned this subagent (`toolCallId` or `tool_use` id).
    pub id: String,
    /// Child conversation id when discovered (e.g. from local ACP transcripts).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    /// Short role or task description.
    pub role: String,
    /// Model name when specified by the caller or runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Current lifecycle state (`running`, `done`, `failed`).
    pub status: LiveSubagentStatus,
    /// Latest plain-language action reported inside the subagent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_step: Option<String>,
    /// Number of child tool calls observed so far.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tool_count: u32,
    /// Recent short child step lines (capped).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_steps: Vec<String>,
    /// When the subagent started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    /// When the subagent finished, if done or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<Timestamp>,
}

/// One event of the live stream: the JSON of its `data:` line.
///
/// | `data:`                          | event                       |
/// |----------------------------------|-----------------------------|
/// | `{"text":"","doing":"Reading"}`  | `Working(Live { .. })`      |
/// | `{"text":"","doing":null}`       | `Working(Live { doing: None, .. })`: started, no step yet |
/// | `null`                           | `Idle`                      |
///
/// ```
/// use opensecond_api::live::LiveEvent;
///
/// let idle: LiveEvent = serde_json::from_str("null").unwrap();
/// assert_eq!(idle, LiveEvent::Idle);
/// let working: LiveEvent = serde_json::from_str(r#"{"text":"","doing":"Reading"}"#).unwrap();
/// assert_eq!(working.doing(), Some("Reading"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Option<Live>", into = "Option<Live>")]
#[expect(
    clippy::large_enum_variant,
    reason = "Working carries Live inline to preserve public API compatibility"
)]
pub enum LiveEvent {
    /// The assistant is working: what it is doing.
    Working(Live),
    /// Nothing is being written: the turn has ended (the answer is in the chat) or none runs.
    Idle,
}

impl LiveEvent {
    /// What the assistant is doing, while it works.
    #[must_use]
    pub fn live(&self) -> Option<&Live> {
        match self {
            Self::Working(live) => Some(live),
            Self::Idle => None,
        }
    }

    /// Its current step, while it works and has one.
    #[must_use]
    pub fn doing(&self) -> Option<&str> {
        self.live().and_then(|live| live.doing.as_deref())
    }
}

impl From<Option<Live>> for LiveEvent {
    fn from(live: Option<Live>) -> Self {
        live.map_or(Self::Idle, Self::Working)
    }
}

impl From<LiveEvent> for Option<Live> {
    fn from(event: LiveEvent) -> Self {
        match event {
            LiveEvent::Working(live) => Some(live),
            LiveEvent::Idle => None,
        }
    }
}

#[cfg(feature = "openapi")]
impl utoipa::PartialSchema for LiveEvent {
    /// A [`Live`] object, or `null`.
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        <Option<Live> as utoipa::PartialSchema>::schema()
    }
}

#[cfg(feature = "openapi")]
impl utoipa::ToSchema for LiveEvent {
    fn schemas(
        schemas: &mut Vec<(
            String,
            utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
        )>,
    ) {
        schemas.push((
            <Live as utoipa::ToSchema>::name().into_owned(),
            <Live as utoipa::PartialSchema>::schema(),
        ));
        <Live as utoipa::ToSchema>::schemas(schemas);
    }
}

/// Sequenced snapshot of a room's live state, sent on v2 connect and lag recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveSnapshot {
    /// Monotonic event sequence at the time of the snapshot.
    pub seq: u64,
    /// Current live turn state, or `None` when idle.
    pub live: Option<Live>,
    /// The live turns of the room's other Agents running beside its own (`?v=4` only), each
    /// naming its Agent in [`Live::agent_id`]; left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<Live>,
}

/// Incremental assistant text delta on the v2 stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveDelta {
    /// Server turn id.
    pub turn: u64,
    /// Monotonic sequence id.
    pub seq: u64,
    /// Whether this begins a fresh text block (clearing any prior narration text).
    #[serde(default, skip_serializing_if = "is_false")]
    pub start: bool,
    /// Text chunk to append.
    pub text: String,
    /// The Agent whose turn this is (`main` for the owner's assistant), when the server knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// That Agent's name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// Incremental thinking summary delta on the v2 stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveThink {
    /// Server turn id.
    pub turn: u64,
    /// Monotonic sequence id.
    pub seq: u64,
    /// Whether this begins a fresh thinking block.
    #[serde(default, skip_serializing_if = "is_false")]
    pub start: bool,
    /// Masked thinking summary chunk to append.
    pub text: String,
    /// Optional short heading extracted from the thinking block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    /// The Agent whose turn this is (`main` for the owner's assistant), when the server knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// That Agent's name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// Step trail and status line update on the v2/v3 stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveStepEvent {
    /// Server turn id.
    pub turn: u64,
    /// Monotonic sequence id.
    pub seq: u64,
    /// Current status line, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// Current step trail, oldest first (at most [`MAX_STEPS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<LiveStep>,
    /// Purposeful grouped work summaries folded from [`Self::steps`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<LiveActivityGroup>,
    /// The Agent whose turn this is (`main` for the owner's assistant), when the server knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// That Agent's name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// Structured live checklist update on the v3 stream (`event: plan`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LivePlanEvent {
    /// Server turn id.
    pub turn: u64,
    /// Monotonic sequence id.
    pub seq: u64,
    /// Checklist source (`acp_steps`, `acp_plan`, `todo_write`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Current ordered checklist items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<LivePlanItem>,
    /// Plain human-readable step lines derived strictly from explicit plan steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thinking_steps: Vec<ThinkingStep>,
    /// The Agent whose turn this is (`main` for the owner's assistant), when the server knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// That Agent's name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// Live helper subagents update on the v3 stream (`event: subagent`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveSubagentEvent {
    /// Server turn id.
    pub turn: u64,
    /// Monotonic sequence id.
    pub seq: u64,
    /// Active and completed subagents in this turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<LiveSubagent>,
    /// The Agent whose turn this is (`main` for the owner's assistant), when the server knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// That Agent's name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// Committed room chat message pushed over the v2/v3/v5 stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveMessageEvent {
    /// Monotonic `sync_changes.seq` emitted as SSE `id: <seq>` on `v=5` streams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// Room id owning this message (always populated on global `scope=home` streams).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<RoomId>,
    /// Server turn id that produced this message, when it ends/answers a turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    /// The persisted chat message.
    pub message: ChatMessage,
    /// The Agent whose turn this is (`main` for the owner's assistant), when the server knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// That Agent's name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    /// Optional client-supplied idempotency key echoed for optimistic reconciliation.
    #[serde(default, alias = "client_id", skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Whether the authoring Agent was acting as a guest in this room.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_guest_authored: bool,
}

open_enum! {
    /// Why a turn ended on the v2 live stream.
    pub enum TurnEndReason {
        /// Assistant posted a reply in chat.
        Replied = "replied",
        /// Assistant intentionally stayed silent (`NO_REPLY` or empty).
        NoReply = "no_reply",
        /// Owner interrupted the turn.
        Stopped = "stopped",
        /// Assistant failed before answering.
        Failed = "failed",
        /// Turn settled / became idle.
        Idle = "idle",
    }
}

/// The room's queued messages, whole, after any change to them (`event: queue`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveQueueEvent {
    /// The messages waiting behind the running turn, in the order they will run.
    #[serde(default)]
    pub queued: Vec<crate::talk::QueuedMessage>,
}

/// Turn completion event on the v2 live stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveTurnEnd {
    /// Server turn id.
    pub turn: u64,
    /// Monotonic sequence id.
    pub seq: u64,
    /// How the turn ended.
    pub reason: TurnEndReason,
    /// Committed reply message id when `reason` is [`TurnEndReason::Replied`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageId>,
    /// The Agent whose turn this is (`main` for the owner's assistant), when the server knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// That Agent's name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// Opt-in per-frame SSE compression mode selected via `?sseCompress=` on `GET /api/live`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum SseCompressMode {
    /// Compress large `chat_message` frames (`> 2,048` bytes) as `event: zstd`.
    Zstd,
}

impl SseCompressMode {
    /// Canonical lowercase wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zstd => "zstd",
        }
    }

    /// Parses a `?sseCompress=` query parameter value (case-insensitive).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zstd" => Some(Self::Zstd),
            _ => None,
        }
    }
}

/// Envelope emitted as `event: zstd` on `GET /api/live?sseCompress=zstd` when a large
/// `chat_message` payload compresses smaller than its raw JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CompressedSseFrame {
    /// Original SSE event name (`"chat_message"`).
    pub event: String,
    /// Compression algorithm (`"zstd"`).
    pub encoding: String,
    /// Standard Base64-encoded Zstd-compressed UTF-8 JSON bytes of the original payload.
    pub data: String,
}

/// Reply delivery mode selected via `?delivery=` on `GET /api/live`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum LiveDeliveryMode {
    /// Legacy incremental `delta`/`think` streaming mode.
    Streaming,
    /// Server-buffered single-message delivery with `typing` heartbeats and debounced steps.
    Buffered,
}

impl LiveDeliveryMode {
    /// Canonical lowercase wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::Buffered => "buffered",
        }
    }

    /// Parses a `?delivery=` query parameter value (case-insensitive).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "streaming" => Some(Self::Streaming),
            "buffered" => Some(Self::Buffered),
            _ => None,
        }
    }
}

open_enum! {
    /// High-level typing phase emitted by `event: typing` in buffered delivery mode.
    pub enum LiveTypingState {
        /// Reasoning or awaiting the next step.
        Thinking = "thinking",
        /// Executing a tool, check, or subagent.
        Tooling = "tooling",
        /// Composing a reply buffered server-side until complete.
        Composing = "composing",
        /// Turn ended or became idle.
        Idle = "idle",
    }
}

open_enum! {
    /// State of a plain human-readable [`ThinkingStep`] shown in the Tap-to-Peek Thinking sheet.
    pub enum ThinkingStepState {
        /// Completed step.
        Done = "done",
        /// Active step in progress.
        Doing = "doing",
        /// Pending step not yet started.
        Todo = "todo",
    }
}

/// One plain human-readable step derived strictly from explicit task or turn plan steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThinkingStep {
    /// Stable identifier within the thinking feed.
    pub id: String,
    /// Plain human-readable step line (never raw tool calls, filenames, or JSON).
    pub label: String,
    /// Step progress state (`done`, `doing`, `todo`).
    pub state: ThinkingStepState,
}

/// Compact checklist progress attached to a [`LiveTypingEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveTypingPlan {
    /// Completed items.
    pub done: u32,
    /// Total non-skipped items.
    pub total: u32,
}

/// Lightweight typing heartbeat / phase transition event (`event: typing`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveTypingEvent {
    /// Server turn id.
    pub turn: u64,
    /// Monotonic sequence id.
    pub seq: u64,
    /// Agent identifier (`"main"` for the default assistant).
    pub agent_id: String,
    /// Agent display name shown in chat bubbles.
    pub agent_name: String,
    /// Current typing phase.
    pub state: LiveTypingState,
    /// Optional calm single-line hint (sanitized, no raw tool args or secrets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// ISO-8601 timestamp when the turn began (drives `>20s` cues and reconnects).
    pub started_at: Timestamp,
    /// Optional compact plan checklist progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<LiveTypingPlan>,
    /// Plain human-readable step lines derived strictly from explicit plan steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thinking_steps: Vec<ThinkingStep>,
}

/// One typed event of the sequenced room live stream (`GET /api/live?v=2..=5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomStreamEvent {
    /// Full live snapshot (`event: snapshot`).
    Snapshot(Box<LiveSnapshot>),
    /// Incremental reply text delta (`event: delta`).
    Delta(LiveDelta),
    /// Incremental thinking summary delta (`event: think`).
    Think(LiveThink),
    /// Step trail, grouped summaries, and `doing` status update (`event: step`).
    Step(LiveStepEvent),
    /// Structured live checklist update (`event: plan`, `?v=3`).
    Plan(LivePlanEvent),
    /// Live helper subagents telemetry update (`event: subagent`, `?v=3`).
    Subagent(LiveSubagentEvent),
    /// Lightweight typing heartbeat / phase transition (`event: typing`, `?v=5` / `?delivery=buffered`).
    Typing(LiveTypingEvent),
    /// Committed room chat message (`event: chat_message`).
    Message(Box<LiveMessageEvent>),
    /// End of a turn (`event: turn_end`).
    TurnEnd(LiveTurnEnd),
    /// The room's queued messages changed (`event: queue`).
    Queue(LiveQueueEvent),
}

/// The query of `GET /api/state` and `GET /api/live`: the room or home stream scope.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams), into_params(parameter_in = Query))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct RoomQuery {
    /// The room; none, or one the server doesn't know: Main.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub room: Option<RoomId>,
    /// Live stream protocol version (`2..=4` streaming, `5` buffered by default; none for v1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub v: Option<u8>,
    /// Optional reply delivery mode override (`streaming` or `buffered`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub delivery: Option<LiveDeliveryMode>,
    /// Optional live stream scope (`"home"` for global typed entity updates on `v=5`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub scope: Option<String>,
    /// Optional monotonic `sync_changes.seq` replay cursor (alternative to `Last-Event-ID`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub since: Option<u64>,
    /// Optional narrowing agent id used to apply fail-closed `ReadableScope` filtering.
    #[serde(default, alias = "as_agent", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub as_agent: Option<String>,
    /// Optional per-frame SSE compression mode (`zstd` for `chat_message` frames over 2 KiB).
    #[serde(
        default,
        alias = "sse_compress",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub sse_compress: Option<SseCompressMode>,
}

impl RoomQuery {
    /// The query for a room.
    #[must_use]
    pub fn new(room: RoomId) -> Self {
        Self {
            room: Some(room),
            v: None,
            delivery: None,
            scope: None,
            since: None,
            as_agent: None,
            sse_compress: None,
        }
    }

    /// Sets the live stream protocol version (`v`).
    #[must_use]
    pub const fn with_version(mut self, v: u8) -> Self {
        self.v = Some(v);
        self
    }

    /// Sets the live stream reply delivery mode (`delivery`).
    #[must_use]
    pub const fn with_delivery(mut self, delivery: LiveDeliveryMode) -> Self {
        self.delivery = Some(delivery);
        self
    }

    /// Sets the opt-in per-frame SSE compression mode (`sseCompress`).
    #[must_use]
    pub const fn with_sse_compress(mut self, mode: SseCompressMode) -> Self {
        self.sse_compress = Some(mode);
        self
    }

    /// Sets the live stream scope (`"home"` for workspace-wide entity updates).
    #[must_use]
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }

    /// Sets the replay cursor (`since`).
    #[must_use]
    pub const fn with_since(mut self, since: u64) -> Self {
        self.since = Some(since);
        self
    }

    /// The query string, without the `?`: `room=2`, `room=2&v=5&delivery=buffered`, or empty for Main by default.
    #[must_use]
    pub fn to_query(&self) -> String {
        let mut parts = Vec::new();
        if let Some(room) = self.room {
            parts.push(format!("room={room}"));
        }
        if let Some(v) = self.v {
            parts.push(format!("v={v}"));
        }
        if let Some(delivery) = self.delivery {
            parts.push(format!("delivery={}", delivery.as_str()));
        }
        if let Some(scope) = self.scope.as_deref() {
            parts.push(format!("scope={scope}"));
        }
        if let Some(since) = self.since {
            parts.push(format!("since={since}"));
        }
        if let Some(sse_compress) = self.sse_compress {
            parts.push(format!("sseCompress={}", sse_compress.as_str()));
        }
        parts.join("&")
    }
}

/// Request body for `PUT /api/live/focus` updating the focused room on a multiplexed Home SSE stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveFocusRequest {
    /// Active Home SSE stream identifier supplied as `?streamId=` when opening `/api/live`.
    pub stream_id: String,
    /// Room id to subscribe to ephemeral typing/step events (`None` clears focus).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<RoomId>,
}

/// Response body for `PUT /api/live/focus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveFocusReply {
    /// Always `true`.
    pub ok: bool,
    /// Effective focused room id on the stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<RoomId>,
    /// Whether the multiplexed Home SSE stream forwards the full set of focused-room ephemeral
    /// events (`snapshot`, `delta`, `think`, `step`, `plan`, `subagent`, `typing`, `queue`,
    /// `turn_end`) and workspace-level live broadcasts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub full_ephemeral: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::MessageId;

    #[test]
    fn events_convert_to_and_from_options() {
        let live = Live {
            text: String::new(),
            doing: Some("Reading".to_owned()),
            steps: Vec::new(),
            ..Live::default()
        };
        assert_eq!(
            LiveEvent::from(Some(live.clone())),
            LiveEvent::Working(live.clone())
        );
        assert_eq!(
            Option::<Live>::from(LiveEvent::Working(live.clone())),
            Some(live)
        );
        assert_eq!(Option::<Live>::from(LiveEvent::Idle), None);
        assert_eq!(LiveEvent::Idle.doing(), None);
        assert_eq!(LiveEvent::Idle.live(), None);
    }

    #[test]
    fn room_queries() {
        assert_eq!(RoomQuery::new(RoomId::new(3)).to_query(), "room=3");
        assert_eq!(
            RoomQuery::new(RoomId::new(3))
                .with_version(LIVE_STREAM_V2)
                .to_query(),
            "room=3&v=2"
        );
        assert_eq!(
            RoomQuery::default().with_version(LIVE_STREAM_V2).to_query(),
            "v=2"
        );
        assert_eq!(RoomQuery::default().to_query(), "");
    }

    #[test]
    fn v2_events_round_trip_with_camel_case_wire_names() {
        let snap = LiveSnapshot {
            seq: 4,
            live: Some(Live {
                text: "hi".to_owned(),
                doing: Some("Thinking…".to_owned()),
                thinking: Some("Checking".to_owned()),
                started_at: Some(Timestamp::from("2026-11-30T22:00:00Z".to_owned())),
                turn: Some(7),
                ..Live::default()
            }),
            lanes: Vec::new(),
        };
        let snap_json = serde_json::to_string(&snap).unwrap();
        assert!(snap_json.contains("startedAt"), "{snap_json}");
        assert_eq!(
            serde_json::from_str::<LiveSnapshot>(&snap_json).unwrap(),
            snap
        );

        let delta = LiveDelta {
            turn: 7,
            seq: 5,
            start: true,
            text: "Hello".to_owned(),
            agent_id: None,
            agent_name: None,
        };
        assert_eq!(
            serde_json::from_str::<LiveDelta>(&serde_json::to_string(&delta).unwrap()).unwrap(),
            delta
        );

        let think = LiveThink {
            turn: 7,
            seq: 6,
            start: false,
            text: "Checking".to_owned(),
            heading: Some("Checking".to_owned()),
            agent_id: None,
            agent_name: None,
        };
        assert_eq!(
            serde_json::from_str::<LiveThink>(&serde_json::to_string(&think).unwrap()).unwrap(),
            think
        );

        let step = LiveStepEvent {
            turn: 7,
            seq: 7,
            doing: Some("Reading".to_owned()),
            steps: Vec::new(),
            groups: Vec::new(),
            agent_id: None,
            agent_name: None,
        };
        assert_eq!(
            serde_json::from_str::<LiveStepEvent>(&serde_json::to_string(&step).unwrap()).unwrap(),
            step
        );

        let end = LiveTurnEnd {
            turn: 7,
            seq: 10,
            reason: TurnEndReason::Replied,
            message_id: Some(MessageId::new(42)),
            agent_id: None,
            agent_name: None,
        };
        let end_json = serde_json::to_string(&end).unwrap();
        assert!(end_json.contains("messageId"), "{end_json}");
        assert_eq!(serde_json::from_str::<LiveTurnEnd>(&end_json).unwrap(), end);
    }

    #[test]
    fn v3_events_round_trip_with_camel_case_wire_names() {
        let step = LiveStepEvent {
            turn: 7,
            seq: 7,
            doing: Some("Reading".to_owned()),
            steps: Vec::new(),
            groups: vec![LiveActivityGroup {
                id: "grp-1".to_owned(),
                kind: LiveGroupKind::Read,
                summary: "Read 2 files".to_owned(),
                status: LiveStepStatus::Done,
                count: 2,
                step_ids: vec!["s-1".to_owned(), "s-2".to_owned()],
                files: vec![TouchedFile {
                    path: "src/lib.rs".to_owned(),
                    edited: false,
                    added: 0,
                    removed: 0,
                }],
            }],
            agent_id: None,
            agent_name: None,
        };
        let step_json = serde_json::to_string(&step).unwrap();
        assert!(step_json.contains("stepIds"), "{step_json}");
        assert_eq!(
            serde_json::from_str::<LiveStepEvent>(&step_json).unwrap(),
            step
        );

        let plan = LivePlanEvent {
            turn: 7,
            seq: 8,
            source: Some("acp_steps".to_owned()),
            items: vec![LivePlanItem {
                id: "1".to_owned(),
                title: "Inspect live handler".to_owned(),
                status: LivePlanStatus::InProgress,
                active_label: Some("Inspecting live handler".to_owned()),
            }],
            thinking_steps: vec![ThinkingStep {
                id: "1".to_owned(),
                label: "Inspecting live handler".to_owned(),
                state: ThinkingStepState::Doing,
            }],
            agent_id: None,
            agent_name: None,
        };
        let plan_json = serde_json::to_string(&plan).unwrap();
        assert!(plan_json.contains("activeLabel"), "{plan_json}");
        assert!(plan_json.contains("thinkingSteps"), "{plan_json}");
        assert_eq!(
            serde_json::from_str::<LivePlanEvent>(&plan_json).unwrap(),
            plan
        );

        let subagent = LiveSubagentEvent {
            turn: 7,
            seq: 9,
            subagents: vec![LiveSubagent {
                id: "call-1".to_owned(),
                conversation_id: Some("conv-1".to_owned()),
                role: "Researcher".to_owned(),
                model: Some("flash".to_owned()),
                status: LiveSubagentStatus::Running,
                current_step: Some("Reading live.rs".to_owned()),
                tool_count: 1,
                recent_steps: vec!["Read live.rs".to_owned()],
                started_at: Some(Timestamp::from("2026-11-30T22:00:05Z".to_owned())),
                finished_at: None,
            }],
            agent_id: None,
            agent_name: None,
        };
        let subagent_json = serde_json::to_string(&subagent).unwrap();
        assert!(subagent_json.contains("conversationId"), "{subagent_json}");
        assert!(subagent_json.contains("currentStep"), "{subagent_json}");
        assert!(subagent_json.contains("toolCount"), "{subagent_json}");
        assert_eq!(
            serde_json::from_str::<LiveSubagentEvent>(&subagent_json).unwrap(),
            subagent
        );
    }

    #[test]
    fn room_query_supports_v3() {
        assert_eq!(
            RoomQuery::new(RoomId::new(2))
                .with_version(LIVE_STREAM_V3)
                .to_query(),
            "room=2&v=3"
        );
    }

    #[test]
    fn agent_attribution_is_optional_and_camel_cased_on_the_wire() {
        // An older server's frames (no Agent) still read.
        let old: LiveDelta = serde_json::from_str(r#"{"turn":3,"seq":4,"text":"Hi"}"#).unwrap();
        assert_eq!(old.agent_id, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("agent"));

        let think = LiveThink {
            turn: 3,
            seq: 5,
            start: true,
            text: "Weighing".to_owned(),
            heading: None,
            agent_id: Some("analyst".to_owned()),
            agent_name: Some("Research Analyst".to_owned()),
        };
        let json = serde_json::to_string(&think).unwrap();
        assert!(
            json.contains(r#""agentId":"analyst""#)
                && json.contains(r#""agentName":"Research Analyst""#),
            "{json}"
        );

        let snap = LiveSnapshot {
            seq: 9,
            live: Some(Live {
                agent_id: Some("main".to_owned()),
                ..Live::default()
            }),
            lanes: vec![Live {
                doing: Some("Verifying build".to_owned()),
                turn: Some(4),
                agent_id: Some("release-ops".to_owned()),
                agent_name: Some("Release Ops".to_owned()),
                ..Live::default()
            }],
        };
        let json = serde_json::to_string(&snap).unwrap();
        assert!(json.contains(r#""lanes":[{"#), "{json}");
        assert!(json.contains(r#""agentId":"release-ops""#), "{json}");
        assert_eq!(serde_json::from_str::<LiveSnapshot>(&json).unwrap(), snap);
        // No lanes: the snapshot reads as before.
        let bare: LiveSnapshot = serde_json::from_str(r#"{"seq":1,"live":null}"#).unwrap();
        assert_eq!(bare.lanes, Vec::new());
        assert!(!serde_json::to_string(&bare).unwrap().contains("lanes"));
    }

    #[test]
    fn typing_event_and_v5_delivery_query_round_trip() {
        assert_eq!(
            RoomQuery::new(RoomId::new(2))
                .with_version(LIVE_STREAM_V5)
                .with_delivery(LiveDeliveryMode::Buffered)
                .to_query(),
            "room=2&v=5&delivery=buffered"
        );
        assert_eq!(
            LiveDeliveryMode::parse("BUFFERED"),
            Some(LiveDeliveryMode::Buffered)
        );
        assert_eq!(
            LiveDeliveryMode::parse("streaming"),
            Some(LiveDeliveryMode::Streaming)
        );
        assert_eq!(LiveDeliveryMode::parse("bogus"), None);

        let typing = LiveTypingEvent {
            turn: 11,
            seq: 24,
            agent_id: "designer".to_owned(),
            agent_name: "Designer".to_owned(),
            state: LiveTypingState::Composing,
            hint: Some("Checking layout".to_owned()),
            started_at: Timestamp::from("2026-12-23T12:00:00Z".to_owned()),
            plan: Some(LiveTypingPlan { done: 2, total: 4 }),
            thinking_steps: vec![
                ThinkingStep {
                    id: "s1".to_owned(),
                    label: "Reviewed launch brief".to_owned(),
                    state: ThinkingStepState::Done,
                },
                ThinkingStep {
                    id: "s2".to_owned(),
                    label: "Comparing venue options".to_owned(),
                    state: ThinkingStepState::Doing,
                },
            ],
        };
        let json = serde_json::to_string(&typing).unwrap();
        assert!(json.contains(r#""agentId":"designer""#), "{json}");
        assert!(json.contains(r#""agentName":"Designer""#), "{json}");
        assert!(
            json.contains(r#""startedAt":"2026-12-23T12:00:00Z""#),
            "{json}"
        );
        assert!(json.contains(r#""plan":{"done":2,"total":4}"#), "{json}");
        assert!(json.contains(r#""thinkingSteps":[{"#), "{json}");
        assert_eq!(
            serde_json::from_str::<LiveTypingEvent>(&json).unwrap(),
            typing
        );

        let empty_live = Live::default();
        assert!(
            !serde_json::to_string(&empty_live)
                .unwrap()
                .contains("thinkingSteps")
        );
        let empty_typing = LiveTypingEvent {
            thinking_steps: Vec::new(),
            ..typing
        };
        assert!(
            !serde_json::to_string(&empty_typing)
                .unwrap()
                .contains("thinkingSteps")
        );
    }

    #[test]
    fn focus_reply_round_trips_full_ephemeral_flag() {
        let enabled = LiveFocusReply {
            ok: true,
            room: Some(RoomId::new(2)),
            full_ephemeral: true,
        };
        let enabled_json = serde_json::to_string(&enabled).unwrap();
        assert!(
            enabled_json.contains(r#""fullEphemeral":true"#),
            "{enabled_json}"
        );
        assert_eq!(
            serde_json::from_str::<LiveFocusReply>(&enabled_json).unwrap(),
            enabled
        );

        let disabled = LiveFocusReply {
            ok: true,
            room: None,
            full_ephemeral: false,
        };
        let disabled_json = serde_json::to_string(&disabled).unwrap();
        assert!(!disabled_json.contains("fullEphemeral"), "{disabled_json}");

        let legacy: LiveFocusReply = serde_json::from_str(r#"{"ok":true}"#).unwrap();
        assert!(!legacy.full_ephemeral);
    }

    #[test]
    fn sse_compress_mode_query_and_frame_round_trip() {
        assert_eq!(SseCompressMode::parse("zstd"), Some(SseCompressMode::Zstd));
        assert_eq!(
            SseCompressMode::parse(" ZSTD "),
            Some(SseCompressMode::Zstd)
        );
        assert_eq!(SseCompressMode::parse("gzip"), None);
        assert_eq!(
            RoomQuery::new(RoomId::new(4))
                .with_version(LIVE_STREAM_V5)
                .with_sse_compress(SseCompressMode::Zstd)
                .to_query(),
            "room=4&v=5&sseCompress=zstd"
        );
        let frame = CompressedSseFrame {
            event: MESSAGE_EVENT.to_owned(),
            encoding: SseCompressMode::Zstd.as_str().to_owned(),
            data: "KLUv/QAA".to_owned(),
        };
        let wire = serde_json::to_value(&frame).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({
                "event": "chat_message",
                "encoding": "zstd",
                "data": "KLUv/QAA"
            })
        );
        assert_eq!(
            serde_json::from_value::<CompressedSseFrame>(wire).unwrap(),
            frame
        );
    }
}
