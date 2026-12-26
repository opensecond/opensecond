//! Task threads, "Branch as task", "Track as task", and thread composer steering (ADR 0038 Phase 2).

use serde::{Deserialize, Serialize};

use crate::chat::ChatFile;
use crate::ids::{MessageId, RoomId, SessionId, TaskId};
use crate::room_target::RoomTarget;
use crate::serde_util::is_zero;
use crate::task_live::LiveState;
use crate::task_message::MessageTo;
use crate::tasks::TaskStatus;
use crate::time::Timestamp;

fn default_true() -> bool {
    true
}

/// Summary of an anchored task thread displayed under its parent message and on the Sessions list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AnchorThread {
    /// The task thread's room id.
    pub room: RoomId,
    /// Its task id.
    pub task: TaskId,
    /// Its task key (`T-42`).
    pub key: String,
    /// Its title.
    pub title: String,
    /// The task's status.
    pub status: TaskStatus,
    /// What is actually happening on the task now, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<LiveState>,
    /// Done plan steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_done: Option<u32>,
    /// Total non-skipped plan steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_total: Option<u32>,
    /// Number of non-event replies in the thread.
    pub replies: u32,
    /// Unread assistant replies inside the thread.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unread: u32,
    /// When the thread last moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<Timestamp>,
    /// Canonical room-threads group (`working`, `waiting`, `idle`, `resolved`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_group: Option<crate::execution::ThreadGroup>,
    /// Canonical attention surface (`needs_you`, `home_direct`, `team_drawer`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<crate::execution::AttentionSurface>,
    /// Canonical single-line status summary. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_summary: Option<String>,
    /// Canonical Thread lifecycle status. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_status: Option<crate::execution::ThreadStatus>,
    /// Canonical live execution activity indicator. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_activity: Option<crate::execution::ExecutionActivity>,
    /// Extended quiet thread phase metadata (`Running`, `Waiting for you`, `In CI · n/m`, `Merging…`, `Blocked`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<crate::execution::ThreadPhase>,
}

impl AnchorThread {
    /// Formats the one-line anchor summary (`↳ <Title> · <state> · <done>/<total> · <N replies>`).
    #[must_use]
    pub fn summary_line(&self) -> String {
        let state = self
            .live
            .as_ref()
            .map_or_else(|| self.status.as_str(), LiveState::as_str);
        let mut parts = vec![self.title.clone(), state.to_owned()];
        if let (Some(done), Some(total)) = (self.plan_done, self.plan_total)
            && total > 0
        {
            parts.push(format!("{done}/{total}"));
        }
        let replies = if self.replies == 1 {
            "1 reply".to_owned()
        } else {
            format!("{} replies", self.replies)
        };
        parts.push(replies);
        format!("↳ {}", parts.join(" · "))
    }
}

/// The original message that started a thread, kept intact with its attachments and source room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadAnchor {
    /// Source message id in [`Self::room`].
    pub id: MessageId,
    /// Source room or parent thread id.
    pub room: RoomId,
    /// Display name of the source room or parent thread.
    pub room_name: String,
    /// Whether the owner wrote the source message.
    pub mine: bool,
    /// Configured agent that authored the source message, when not the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Full original message text (never truncated to a preview).
    pub text: String,
    /// When the source message was sent.
    pub at: Timestamp,
    /// Files attached to the source message (e.g., screenshots).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ChatFile>,
}

/// Metadata carried when viewing a task thread room or task page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadMeta {
    /// This thread's room id.
    pub room: RoomId,
    /// Its parent room or parent task thread.
    pub parent: RoomId,
    /// Display name of the parent room or parent thread.
    pub parent_name: String,
    /// Its task id.
    pub task: TaskId,
    /// The message in `parent` this thread branched from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<MessageId>,
    /// Short preview of the anchor message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_preview: Option<String>,
    /// Full original anchor message and attachments, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_message: Option<ThreadAnchor>,
    /// Whether the task's worker or linked runner session is running a turn right now.
    #[serde(default)]
    pub running: bool,
}

/// `POST /api/messages/{id}/branch`: branch a room message into a task and its anchored thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct BranchTaskRequest {
    /// Custom title; defaults to the first line of the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 500)))]
    pub title: Option<String>,
    /// Extra instructions appended to the generated brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 20_000)))]
    pub brief: Option<String>,
    /// Optional model override; unset inherits the parent room's model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub model: Option<String>,
    /// Optional execution target override; unset inherits the parent room's target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub target: Option<RoomTarget>,
    /// Whether to start the worker immediately (default `true`).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub start: bool,
}

impl Default for BranchTaskRequest {
    fn default() -> Self {
        Self {
            title: None,
            brief: None,
            model: None,
            target: None,
            start: true,
        }
    }
}

/// `POST /api/messages/{id}/branch`'s reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BranchTaskReply {
    /// Always `true`; refusals return [`crate::error::ErrorBody`].
    pub ok: bool,
    /// The newly created task's id.
    pub task: TaskId,
    /// Its task key (`T-42`).
    pub key: String,
    /// The newly created task thread's room id.
    pub room: RoomId,
    /// The parent room or parent task thread id.
    pub parent: RoomId,
    /// The anchor message id.
    pub anchor: MessageId,
    /// Summary of the new thread.
    pub thread: AnchorThread,
}

/// `POST /api/runner/sessions/{id}/track`: promote an untracked direct session into a task
/// thread anchored inside a chosen room without restarting the session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct TrackSessionRequest {
    /// Room where the anchor line (`Started from a session on <hut>`) is posted; defaults to Main.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub room: RoomId,
    /// Optional title for the promoted task; defaults to the session's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 500)))]
    pub title: Option<String>,
}

/// `POST /api/runner/sessions/{id}/track`'s reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TrackSessionReply {
    /// Always `true`; refusals return [`crate::error::ErrorBody`].
    pub ok: bool,
    /// The linked task id.
    pub task: TaskId,
    /// Its task key.
    pub key: String,
    /// The task thread room id.
    pub room: RoomId,
    /// The room containing the anchor message.
    pub parent: RoomId,
    /// The anchor event message id in `parent`.
    pub anchor: MessageId,
    /// The promoted runner session id (unchanged, never restarted).
    pub session: SessionId,
    /// Summary of the task thread.
    pub thread: AnchorThread,
}

/// `POST /api/rooms/{id}/steer`: send a steering message from a task thread's composer straight
/// to its worker or linked runner session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ThreadSteerRequest {
    /// Message text (not blank unless files are attached or a quote carries a comment).
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::text_files_or_comments(&self.files, &self.quotes))))]
    pub text: String,
    /// Attached files stored with `POST /api/uploads`.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub files: Vec<ChatFile>,
    /// Optional message inside the thread this message replies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub reply_to: Option<MessageId>,
    /// Exact excerpt quoted from the replied-to message (trimmed; at most 1 000 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(length(chars, max = crate::talk::REPLY_QUOTE_MAX))
    )]
    pub reply_quote: Option<String>,
    /// Quoted messages and excerpts attached to this reply (at most 8, in order).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(
        feature = "validate",
        garde(length(max = crate::talk::MAX_REPLY_QUOTES), dive)
    )]
    pub quotes: Vec<crate::talk::QuoteInput>,
}

/// `POST /api/rooms/{id}/steer`'s reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadSteerReply {
    /// Always `true`; refusals return [`crate::error::ErrorBody`].
    pub ok: bool,
    /// The task thread room id.
    pub room: RoomId,
    /// The task id.
    pub task: TaskId,
    /// Stored user message id inside `room`.
    pub message: MessageId,
    /// Where the message was routed (`worker`, `session`, or `assistant`).
    pub to: MessageTo,
    /// Runner session id when routed to a runner session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionId>,
    /// `true` if queued behind an active turn, `false` if starting/resuming now.
    #[serde(default)]
    pub queued: bool,
}
