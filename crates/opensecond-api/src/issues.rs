//! Space `# issues` tracker wire contract: channel ensure, duplicate check, tracking,
//! duplicate resolution, and structured chat message blocks.

use serde::{Deserialize, Serialize};

use crate::ids::{MessageId, RoomId, TaskId};
use crate::tasks::{Decision, TaskStatus};

/// Request body for `POST /api/issues/channel`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct EnsureIssuesChannelRequest {
    /// Target Space id (defaults to Personal Space `1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub space_id: Option<i64>,
}

/// Response body for `POST /api/issues/channel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EnsureIssuesChannelResponse {
    /// The `# issues` channel room id.
    pub room: RoomId,
    /// The channel's display name (`"issues"`).
    pub name: String,
    /// Owning Space id.
    pub space_id: i64,
    /// `true` when this call created the channel; `false` when reused or restored.
    pub created: bool,
}

/// Request body for `POST /api/issues/check-duplicate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CheckDuplicateRequest {
    /// Candidate issue text to match against open issues.
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::not_blank)))]
    pub text: String,
    /// Optional Space scope (defaults to all visible open issues when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub space_id: Option<i64>,
    /// Optional task id to exclude from matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub exclude_task_id: Option<TaskId>,
}

/// One likely duplicate open issue match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DuplicateIssueMatch {
    /// Existing task id.
    pub id: TaskId,
    /// Display key (`T-<n>`).
    pub key: String,
    /// Existing issue title.
    pub title: String,
    /// Current status.
    pub status: TaskStatus,
    /// Accountable agent id, when assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_agent_id: Option<String>,
    /// Accountable agent display name, when assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    /// Backing thread room id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_room: Option<RoomId>,
    /// Host channel room id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<RoomId>,
    /// Whether the issue currently has an active live run, worker, watch, or detached unit
    /// (hydrated live on read; never inferred from stale DB `status == "working"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_running: Option<bool>,
    /// Match strength in basis points (`0..=10_000`).
    pub score_bps: u32,
}

/// Response body for `POST /api/issues/check-duplicate`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CheckDuplicateResponse {
    /// Ranked likely duplicate open issues (up to 3).
    #[serde(default)]
    pub duplicates: Vec<DuplicateIssueMatch>,
}

/// Request body for `POST /api/issues/track`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct TrackIssueRequest {
    /// Issue description text (optional when `messageId` is provided).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 20_000)))]
    pub text: Option<String>,
    /// Source message id when tracking from an existing chat message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub message_id: Option<MessageId>,
    /// Target Space id (inferred from message/channel when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub space_id: Option<i64>,
    /// Source or host channel room id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub channel_id: Option<RoomId>,
    /// Explicit accountable agent id (`"main"` or configured agent slug).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 120)))]
    pub assignee_agent_id: Option<String>,
    /// Existing task id to merge this report into as a note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub merge_into_task_id: Option<TaskId>,
    /// When `true`, skips duplicate detection and creates a new issue immediately.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub force_new: bool,
    /// When `true`, requests starting a worker on the newly tracked issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub start: Option<bool>,
}

/// Response body for `POST /api/issues/track` and `POST /api/issues/resolve-duplicate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TrackIssueReply {
    /// Always `true` on success.
    pub ok: bool,
    /// `true` when appended to an existing issue.
    #[serde(default)]
    pub merged: bool,
    /// `true` when creation paused because a likely duplicate was found.
    #[serde(default)]
    pub duplicate_found: bool,
    /// The top duplicate candidate when `duplicateFound` is `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate: Option<DuplicateIssueMatch>,
    /// Created or merged task id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    /// Created or merged task display key (`T-<n>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Backing thread room id for the created or merged issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<RoomId>,
    /// The Space's `# issues` channel room id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues_room: Option<RoomId>,
}

/// Resolution choice for an inline duplicate-check card in `# issues`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum DuplicateResolutionAction {
    /// Merge the report into the existing matched issue.
    Merge,
    /// Create a brand-new issue anyway.
    CreateNew,
}

/// Request body for `POST /api/issues/resolve-duplicate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ResolveDuplicateRequest {
    /// Message id carrying the `issue_duplicate` block.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub message_id: MessageId,
    /// Chosen resolution (`merge` or `create_new`).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub action: DuplicateResolutionAction,
}

/// Inline issue card rendered in `# issues` and source chats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IssueCardBlock {
    /// Backing task id.
    pub task_id: TaskId,
    /// Display key (`T-<n>`).
    pub key: String,
    /// Issue title.
    pub title: String,
    /// Optional concise description or status line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Current status (hydrated live on read).
    pub status: TaskStatus,
    /// Accountable agent id, when assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_agent_id: Option<String>,
    /// Accountable agent display name, when assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    /// Backing thread room id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_room: Option<RoomId>,
    /// Host channel room id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<RoomId>,
    /// Whether the issue currently has an active live run, worker, watch, or detached unit
    /// (hydrated live on read; never inferred from stale DB `status == "working"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_running: Option<bool>,
    /// Open decision prompt hydrated live when `status == waiting`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
}

/// Compact issue row inside an [`IssueListBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IssueListItem {
    /// Backing task id.
    pub task_id: TaskId,
    /// Display key (`T-<n>`).
    pub key: String,
    /// Issue title.
    pub title: String,
    /// Current status (hydrated live on read).
    pub status: TaskStatus,
    /// Accountable agent id, when assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_agent_id: Option<String>,
    /// Accountable agent display name, when assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    /// Backing thread room id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_room: Option<RoomId>,
    /// Host channel room id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<RoomId>,
    /// Whether the issue currently has an active live run, worker, watch, or detached unit
    /// (hydrated live on read; never inferred from stale DB `status == "working"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_running: Option<bool>,
}

/// Inline list of issues rendered in `# issues`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IssueListBlock {
    /// Optional heading for the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Issues in display order.
    #[serde(default)]
    pub items: Vec<IssueListItem>,
}

/// Inline duplicate check prompt rendered in `# issues` when a report resembles an open issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IssueDuplicateBlock {
    /// Raw report text held until the owner picks "Same thing" or "It is new".
    pub candidate_text: String,
    /// Existing open task id that matched.
    pub existing_task_id: TaskId,
    /// Existing task display key (`T-<n>`).
    pub existing_key: String,
    /// Existing task title.
    pub existing_title: String,
    /// Existing task status.
    pub existing_status: TaskStatus,
    /// Existing task's accountable agent id, when assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_assignee_agent_id: Option<String>,
    /// Existing task's accountable agent display name, when assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_agent_name: Option<String>,
    /// Existing task's backing thread room id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_thread_room: Option<RoomId>,
    /// Optional source room id where the report originated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_room_id: Option<RoomId>,
    /// Optional source message id where the report originated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_message_id: Option<MessageId>,
    /// Settled action (`"merged"` or `"created_new"`) once resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_action: Option<String>,
    /// Task id created when resolved as `"created_new"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_task_id: Option<TaskId>,
    /// Task display key created when resolved as `"created_new"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_key: Option<String>,
}
