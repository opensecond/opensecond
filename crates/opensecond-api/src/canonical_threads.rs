//! Canonical unified Thread HTTP API contract (`/api/threads/*`).
//!
//! Every conversation thread, delegated worker job, and linked runner session is modeled through
//! one primary primitive ([`ThreadSummary`] / [`ThreadDetail`]) keyed by its bounded Thread room
//! id. Scheduling, priority, goals, plan, and decision fields attach as an optional
//! [`ThreadWorkFacet`]; runtime runner/worker details attach as an optional
//! [`ThreadExecutionLease`].
//!
//! Legacy `/api/tasks/*` and `/api/runner/sessions/*` routes remain available as thin
//! compatibility adapters during the transition window.

use serde::{Deserialize, Serialize};

use crate::approvals::Approval;
use crate::chat::{ChatFile, ChatMessage};
use crate::execution::{
    AttentionSurface, ExecutionActivity, ExecutionPolicy, SuperviseWorkState, ThreadGroup,
    ThreadState, ThreadStatus,
};
use crate::ids::{GoalId, MachineId, MessageId, ProjectId, RoomId, SessionId, TaskId};
use crate::live::Live;
use crate::patch::Patch;
use crate::query::push_encoded;
use crate::room_target::RoomTarget;
use crate::serde_util::is_false;
use crate::talk::QuoteInput;
use crate::task_page::{Moment, Run, TaskLink};
use crate::task_plan::{Plan, PlanSummary};
use crate::tasks::{Artifact, Decision, TaskStatus};
use crate::time::{Day, Timestamp};

/// Optional Work facet attached 1:1 to a unified Thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors independent persisted task boolean facets (hard, today, tracked, ultra)"
)]
pub struct ThreadWorkFacet {
    /// Backing task identifier.
    pub task_id: TaskId,
    /// Legacy key preserved during the compatibility window.
    pub key: String,
    /// Optional brief describing what done looks like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// Responsible owner (`assistant` or the person's id).
    pub owner: String,
    /// Priority (`0` none, `1` urgent .. `4` low).
    #[serde(default)]
    pub priority: i32,
    /// Rough effort size (`S`, `M`, `L`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// Own due date, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Day>,
    /// Whether the deadline is an external hard constraint.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hard: bool,
    /// Effective deadline (own or inherited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Day>,
    /// Linked goal id, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<GoalId>,
    /// Linked legacy project id, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// Whether pinned to Today.
    #[serde(default, skip_serializing_if = "is_false")]
    pub today: bool,
    /// Parked/snoozed date or timestamp, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_until: Option<String>,
    /// Estimated completion in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta: Option<String>,
    /// Model override for this thread's work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Whether tracked outside OpenSecond without launching a worker.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tracked: bool,
    /// Whether runs may split work across helper sub-agents.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ultra: bool,
    /// Numeric progress counter so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u32>,
    /// Numeric progress target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u32>,
    /// Progress unit label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Underlying task status word preserved for legacy compatibility.
    pub task_status: TaskStatus,
    /// Required action text when waiting on the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// Pending decision card, when asking the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// Plan progress summary, when plans are enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanSummary>,
}

/// Optional active execution lease attached to a unified Thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadExecutionLease {
    /// Active runner or worker session id (`r-...` or `w-...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// Execution policy governing tools and gating.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<ExecutionPolicy>,
    /// Machine hosting the active lease.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineId>,
    /// Human-readable machine label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// Whether the active lease is a server-managed guarded worker.
    #[serde(default, skip_serializing_if = "is_false")]
    pub worker: bool,
    /// Short live activity line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// Non-turn runner marker (`unit:<name>`, `watch:<id>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// Timestamp when the active execution started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    /// Optional active Live Screen target label (`browser` or `cloud_vm:<id>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_screen: Option<String>,
}

/// Accountable assignee kind of a bounded Work Thread (`human` or `agent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ThreadAssigneeKind {
    /// Human owner.
    Human,
    /// Configured Agent principal.
    Agent,
}

/// Request body for `POST /api/threads/{id}/assign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AssignThreadRequest {
    /// Target assignee kind (`human` or `agent`).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub assignee_kind: ThreadAssigneeKind,
    /// Target Agent id (required when `assigneeKind == "agent"`, must be absent for `"human"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub assignee_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Invite a cross-Space Agent as an isolated `thread_guest` when `true`.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub guest: bool,
    /// Optional concise handoff note recorded on the Thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 4_000)))]
    pub handoff_note: Option<String>,
    /// Optional worktree transfer hint for coding sessions.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub transfer_worktree: bool,
}

/// Response body for `POST /api/threads/{id}/assign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AssignThreadResponse {
    /// Bounded Thread room id.
    pub thread_id: RoomId,
    /// Resulting assignee kind (`human` or `agent`).
    pub assignee_kind: ThreadAssigneeKind,
    /// Resulting assigned Agent id, when `assigneeKind == "agent"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Previous assigned Agent id, when one existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Newly minted monotonic fence token after reassignment.
    pub fence_token: u64,
    /// Number of open approvals bound to the superseded fence token that were withdrawn.
    pub withdrawn_approvals: u64,
}

/// Canonical summary row returned by `GET /api/threads` and flattened into [`ThreadDetail`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadSummary {
    /// Canonical Thread identifier (bounded room id).
    pub id: RoomId,
    /// Canonical human/tool handle (`thread-<id>`).
    pub handle: String,
    /// Thread title.
    pub title: String,
    /// Owning Space id.
    pub space_id: i64,
    /// Host Channel room id.
    pub channel_id: RoomId,
    /// Parent Thread room id for nested sub-threads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_thread_id: Option<RoomId>,
    /// Anchor message id in the host Channel or parent Thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_message_id: Option<MessageId>,
    /// Short preview of the anchor message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_preview: Option<String>,
    /// Canonical Thread lifecycle status.
    pub status: ThreadStatus,
    /// Canonical live execution activity indicator.
    pub activity: ExecutionActivity,
    /// Canonical `opensecond-supervise` contract state, when projected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_state: Option<SuperviseWorkState>,
    /// Canonical room-threads list group.
    pub thread_group: ThreadGroup,
    /// Canonical thread badge state.
    pub thread_state: ThreadState,
    /// Canonical attention surface computed from the supervision tree.
    pub surface: AttentionSurface,
    /// Branch lead whose team drawer hosts this thread when tucked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawer_lead: Option<String>,
    /// Short canonical status badge label.
    pub status_label: String,
    /// Single-line canonical status summary.
    pub status_summary: String,
    /// Extended quiet thread phase metadata (`Running`, `Waiting for you`, `In CI · n/m`, `Merging…`, `Blocked`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<crate::execution::ThreadPhase>,
    /// Owning configured agent id, when not the default coordinator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// Explicit assignee kind (`human` or `agent`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_kind: Option<ThreadAssigneeKind>,
    /// Explicit assigned Agent id, when `assigneeKind == "agent"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Current monotonic lease fence token on this Thread's work facet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fence_token: Option<u64>,
    /// Whether the owner starred/pinned this thread.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// Unread assistant replies inside the thread.
    #[serde(default)]
    pub unread: u32,
    /// Non-event reply count inside the thread.
    #[serde(default)]
    pub replies: u32,
    /// Preview of the newest message in the thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<String>,
    /// Timestamp of the newest message in the thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<Timestamp>,
    /// When the thread was created.
    pub created_at: Timestamp,
    /// When the thread or its work facet last changed.
    pub updated_at: Timestamp,
    /// Optional Work facet attached 1:1 to this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<ThreadWorkFacet>,
    /// Optional active execution lease.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<ThreadExecutionLease>,
    /// Canonical work-item lifecycle summary projection, when backed by `thread_work`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item: Option<crate::work_items::WorkItemSummary>,
}

/// Full canonical detail returned by `GET /api/threads/{id}`, `POST /api/threads`,
/// `PATCH /api/threads/{id}`, and `PATCH /api/threads/{id}/work`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadDetail {
    /// Canonical thread summary fields flattened at the top level.
    #[serde(flatten)]
    pub summary: ThreadSummary,
    /// Recent messages in the thread's unified timeline (oldest first).
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
    /// Whether earlier messages exist before `messages`.
    #[serde(default)]
    pub earlier: bool,
    /// Active streaming state of the room turn or relayed runner turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<Live>,
    /// Full live plan checklist, when plans are enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    /// Approval requests attached to this thread's work.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals: Vec<Approval>,
    /// Artifacts produced by this thread's work.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<Artifact>,
    /// External links (PRs, tickets, linked runner threads).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<TaskLink>,
    /// Execution run history, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Run>,
    /// Child sub-threads under this thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sub_threads: Vec<ThreadSummary>,
    /// Legacy work event history retained during the transition window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Moment>,
    /// Whether messages in this thread can be reported to `#ops`.
    #[serde(default)]
    pub can_report: bool,
    /// Full canonical work-item detail projection (finish line, checks, evidence, relations, audit history).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item_detail: Option<crate::work_items::WorkItemDetail>,
    /// Full original anchor message and attachments that started this thread, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_message: Option<crate::task_thread::ThreadAnchor>,
}

/// Query parameters for `GET /api/threads`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
pub struct ThreadListQuery {
    /// Filter to threads belonging to this Space id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
    /// Filter to threads anchored under this Channel room id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<i64>,
    /// Comma-separated canonical statuses (`active`, `needs_you`, `done`, `parked`, `archived`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Comma-separated canonical execution activities (`idle`, `thinking`, `running_tools`, `waiting_input`, `error`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// Case-insensitive substring search across title, handle, key, brief, and summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    /// Include archived threads (default `false` unless explicitly filtered via `status=archived`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_archived: Option<bool>,
    /// Maximum rows to return (default 100, clamped to 1..=200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl ThreadListQuery {
    /// Encodes the populated filters into a URL query string without a leading `?`.
    #[must_use]
    pub fn to_query(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(space_id) = self.space_id {
            parts.push(format!("spaceId={space_id}"));
        }
        if let Some(channel_id) = self.channel_id {
            parts.push(format!("channelId={channel_id}"));
        }
        if let Some(status) = self.status.as_deref().filter(|s| !s.is_empty()) {
            let mut out = String::from("status=");
            push_encoded(&mut out, status);
            parts.push(out);
        }
        if let Some(activity) = self.activity.as_deref().filter(|s| !s.is_empty()) {
            let mut out = String::from("activity=");
            push_encoded(&mut out, activity);
            parts.push(out);
        }
        if let Some(q) = self.q.as_deref().filter(|s| !s.is_empty()) {
            let mut out = String::from("q=");
            push_encoded(&mut out, q);
            parts.push(out);
        }
        if let Some(include_archived) = self.include_archived {
            parts.push(format!("includeArchived={include_archived}"));
        }
        if let Some(limit) = self.limit {
            parts.push(format!("limit={limit}"));
        }
        parts.join("&")
    }
}

/// Response body for `GET /api/threads`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadListResponse {
    /// Matching threads in canonical priority order.
    pub threads: Vec<ThreadSummary>,
    /// Total matching count before `limit` truncation.
    pub total: usize,
}

/// Request body for `POST /api/threads`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CreateThreadRequest {
    /// Thread title (1 to 500 characters).
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 500)))]
    pub title: String,
    /// Host Channel room id (defaults to Main).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub channel_id: Option<RoomId>,
    /// Expected Space id; must match `channelId`'s Space when both are supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub space_id: Option<i64>,
    /// Optional parent Thread room id for nested sub-threads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub parent_thread_id: Option<RoomId>,
    /// Optional anchor message id to branch from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub anchor_message_id: Option<MessageId>,
    /// Optional work brief describing what done looks like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 20_000)))]
    pub brief: Option<String>,
    /// Optional opening message posted into the new thread right after creation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 100_000)))]
    pub initial_message: Option<String>,
    /// Files attached to `initialMessage`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub files: Vec<ChatFile>,
    /// Owner (`assistant` by default, or the owner's id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub owner: Option<String>,
    /// Optional model override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 128)))]
    pub model: Option<String>,
    /// Optional execution target override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub target: Option<RoomTarget>,
    /// Optional priority (`0` none, `1` urgent .. `4` low).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 0, max = 4)))]
    pub priority: Option<i32>,
    /// Optional deadline day (`YYYY-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub deadline: Option<Day>,
    /// Whether `deadline` is a hard external deadline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub hard: Option<bool>,
    /// Optional linked goal id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub goal: Option<GoalId>,
    /// Optional rough size (`S`, `M`, `L`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 16)))]
    pub size: Option<String>,
    /// Whether to pin to Today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub today: Option<bool>,
    /// Optional parked/snoozed date (`YYYY-MM-DD` or RFC 3339 timestamp).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub parked_until: Option<String>,
    /// Whether to dispatch a background worker immediately when a brief is provided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub start: Option<bool>,
    /// Optional configured agent id to validate and assign to the thread's roster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub agent_id: Option<String>,
    /// Optional target device id for a per-room compute override (for example `"server"` or a
    /// runner machine name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 128)))]
    pub device: Option<String>,
    /// Optional provider instance id for a per-room compute override (for example `"claude-main"`
    /// or `"ollama"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 128)))]
    pub instance_id: Option<String>,
    /// Optional provider driver slug for a per-room compute override (for example `"claude"`,
    /// `"http"`, `"codex"`, `"acp"`, or `"opencode"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub driver: Option<String>,
    /// Optional reasoning effort level for a per-room compute override (`"low"`, `"medium"`,
    /// `"high"`, `"xhigh"`, or `"max"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 32)))]
    pub effort: Option<String>,
    /// Optional runtime access mode for a per-room compute override (`"auto"`, `"ask"`, `"full"`,
    /// etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 32)))]
    pub mode: Option<String>,
}

/// Request body for `PATCH /api/threads/{id}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UpdateThreadRequest {
    /// Updated title (1 to 500 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 500)))]
    pub title: Option<String>,
    /// Updated canonical lifecycle status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub status: Option<ThreadStatus>,
    /// Star/pin state on the owner's workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub pinned: Option<bool>,
    /// Keep, clear (`null`), or set the parked-until date/timestamp.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub parked_until: Patch<String>,
    /// Keep, clear (`null`), or set the work brief.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub brief: Patch<String>,
    /// When `true`, stops any active worker or runner session attached to this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub stop: Option<bool>,
    /// When `true`, starts or resumes the thread's background worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub start: Option<bool>,
}

/// Request body for `PATCH /api/threads/{id}/work`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UpdateThreadWorkRequest {
    /// Keep, clear (`null`), or set the work brief.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub brief: Patch<String>,
    /// Updated priority (`0` none, `1` urgent .. `4` low).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 0, max = 4)))]
    pub priority: Option<i32>,
    /// Keep, clear (`null`), or set the deadline day.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<Day>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub deadline: Patch<Day>,
    /// Whether the deadline is hard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub hard: Option<bool>,
    /// Keep, clear (`null`), or set the linked goal id.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<i64>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub goal: Patch<GoalId>,
    /// Keep, clear (`null`), or set the rough size.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub size: Patch<String>,
    /// Pin or unpin from Today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub today: Option<bool>,
    /// Keep, clear (`null`), or set the parked-until date/timestamp.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub parked_until: Patch<String>,
    /// Keep, clear (`null`), or set ETA words.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub eta: Patch<String>,
    /// Keep, clear (`null`), or set the model override.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub model: Patch<String>,
    /// Reassign owner (`assistant` or the person's id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub owner: Option<String>,
    /// Canonical lifecycle status transition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub status: Option<ThreadStatus>,
    /// Fine-grained task status transition (legacy compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub task_status: Option<TaskStatus>,
    /// Whether tracked outside OpenSecond without launching a worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub tracked: Option<bool>,
    /// Whether runs split across sub-agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub ultra: Option<bool>,
    /// Updated progress count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub progress: Option<u32>,
    /// Updated target count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub total: Option<u32>,
    /// Updated progress unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub unit: Option<String>,
    /// Keep, clear (`null`), or set waiting action text.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub action: Patch<String>,
    /// Answer an open decision card inline with the selected option label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 500)))]
    pub decide_choice: Option<String>,
}

/// Request body for `POST /api/threads/{id}/messages`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct SendThreadMessageRequest {
    /// Message text (not blank unless files are attached or a quote carries a comment).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::text_files_or_comments(&self.files, &self.quotes)), length(utf16, max = 100_000)))]
    pub text: String,
    /// Uploaded files attached to this message.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub files: Vec<ChatFile>,
    /// Optional message id this reply references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub reply_to: Option<MessageId>,
    /// Optional quoted excerpt from `replyTo`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(length(chars, max = crate::talk::REPLY_QUOTE_MAX))
    )]
    pub reply_quote: Option<String>,
    /// Multiple quoted excerpts/comments (at most 8).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(
        feature = "validate",
        garde(length(max = crate::talk::MAX_REPLY_QUOTES), dive)
    )]
    pub quotes: Vec<QuoteInput>,
    /// When `true`, interrupt any running room turn instead of queueing behind it.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub send_now: bool,
    /// Optional client-supplied idempotency key (`clientId` / `client_id`) for retry
    /// deduplication and optimistic outbox reconciliation.
    #[serde(default, alias = "client_id", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 128)))]
    pub client_id: Option<String>,
}

/// Response body for `POST /api/threads/{id}/messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SendThreadMessageReply {
    /// Always `true`; refusals return [`crate::error::ErrorBody`].
    pub ok: bool,
    /// Canonical thread room id, when backed by a room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<RoomId>,
    /// Canonical thread handle (`thread-<id>`), when backed by a room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    /// Stored chat message id, when persisted in a room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageId>,
    /// Echoed client-supplied idempotency key when provided on the request.
    #[serde(default, alias = "client_id", skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Backing task id, when the thread carries a Work facet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// Runner or worker session id that received the message, when steered directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// Server-selected delivery path (`room_turn`, `queued`, `worker`, or `runner_session`).
    pub delivery: String,
    /// Whether the message was queued behind an active turn.
    #[serde(default)]
    pub queued: bool,
    /// Whether execution started or resumed immediately.
    #[serde(default)]
    pub started: bool,
    /// Updated canonical thread lifecycle status after dispatch.
    pub status: ThreadStatus,
    /// Updated canonical execution activity after dispatch.
    pub activity: ExecutionActivity,
}

/// Request body for `POST /api/threads/{id}/send-now`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct SendNowThreadRequest {
    /// Specific queued message id to deliver immediately. When omitted, delivers waiting
    /// messages in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub message_id: Option<MessageId>,
}

/// Response body for `POST /api/threads/{id}/send-now`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SendNowThreadReply {
    /// Always `true`; refusals return [`crate::error::ErrorBody`].
    pub ok: bool,
    /// Canonical thread room id.
    pub thread_id: RoomId,
    /// Canonical thread handle (`thread-<id>`).
    pub handle: String,
    /// Whether an active turn was interrupted to deliver waiting messages.
    #[serde(default)]
    pub interrupted: bool,
    /// Whether queued message delivery was triggered (false when already read).
    #[serde(default)]
    pub delivered: bool,
    /// Updated canonical thread lifecycle status after dispatch.
    pub status: ThreadStatus,
    /// Updated canonical execution activity after dispatch.
    pub activity: ExecutionActivity,
}

/// Request body for `POST /api/threads/{id}/move-device`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct MoveThreadDeviceRequest {
    /// Target device identifier (`"server"` for Cloud or a paired runner machine name).
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 128)))]
    pub device: String,
    /// Optional working directory path on the target device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 1_024)))]
    pub cwd: Option<String>,
    /// Optional git branch to check out or target on the new device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 256)))]
    pub branch: Option<String>,
    /// Optional flag requesting a fresh isolated git worktree on the target device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub worktree: Option<bool>,
    /// Optional handover note preserved durably on the thread room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 2_000)))]
    pub note: Option<String>,
}

/// Response body for `POST /api/threads/{id}/move-device`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MoveThreadDeviceResponse {
    /// Canonical thread room id.
    pub thread_id: RoomId,
    /// Previously bound device identifier, when one was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_device: Option<String>,
    /// Target device identifier after the move request.
    pub target_device: String,
    /// Whether an active turn on the previous device was quiesced.
    pub quiesced_turn: bool,
    /// Whether a durable handover remains pending until the next turn completes on `targetDevice`.
    pub handover_pending: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_summary_and_patch_round_trip_in_camel_case() {
        let json = r#"{
            "id": 42,
            "handle": "thread-42",
            "title": "Converge API",
            "spaceId": 1,
            "channelId": 2,
            "status": "active",
            "activity": "running_tools",
            "threadGroup": "working",
            "threadState": "running",
            "surface": "home_direct",
            "statusLabel": "Working",
            "statusSummary": "Running tests",
            "createdAt": "2026-12-22T10:00:00Z",
            "updatedAt": "2026-12-22T10:05:00Z",
            "work": {
                "taskId": 9,
                "key": "T-9",
                "owner": "assistant",
                "taskStatus": "working"
            }
        }"#;
        let summary: ThreadSummary = serde_json::from_str(json).unwrap();
        assert_eq!(summary.id.get(), 42);
        assert_eq!(summary.status, ThreadStatus::Active);
        assert_eq!(summary.activity, ExecutionActivity::RunningTools);
        assert_eq!(summary.work.as_ref().map(|w| w.task_id.get()), Some(9));

        let patch_req: UpdateThreadWorkRequest =
            serde_json::from_str(r#"{"brief":null,"priority":2}"#).unwrap();
        assert_eq!(patch_req.brief, Patch::Clear);
        assert_eq!(patch_req.deadline, Patch::Keep);
        assert_eq!(patch_req.priority, Some(2));
        let back = serde_json::to_value(&patch_req).unwrap();
        assert_eq!(back, serde_json::json!({"brief": null, "priority": 2}));

        let query = ThreadListQuery {
            space_id: Some(1),
            channel_id: Some(2),
            status: Some("active,needs_you".to_owned()),
            activity: Some("running_tools".to_owned()),
            q: Some("api sync".to_owned()),
            include_archived: Some(false),
            limit: Some(25),
        };
        assert_eq!(
            query.to_query(),
            "spaceId=1&channelId=2&status=active%2Cneeds_you&activity=running_tools&q=api%20sync&includeArchived=false&limit=25"
        );
    }

    #[test]
    fn thread_detail_flattens_summary_and_tolerates_future_words() {
        let json = r#"{
            "id": 7,
            "handle": "thread-7",
            "title": "Plan rollout",
            "spaceId": 1,
            "channelId": 1,
            "status": "scheduled_future",
            "activity": "streaming_future",
            "threadGroup": "working",
            "threadState": "running",
            "surface": "home_direct",
            "statusLabel": "Working",
            "statusSummary": "Rolling out",
            "createdAt": "2026-12-22T10:00:00Z",
            "updatedAt": "2026-12-22T10:05:00Z",
            "messages": [],
            "earlier": false
        }"#;
        let detail: ThreadDetail = serde_json::from_str(json).unwrap();
        assert_eq!(detail.summary.id.get(), 7);
        assert_eq!(
            detail.summary.status,
            ThreadStatus::Other("scheduled_future".to_owned())
        );
        assert_eq!(
            detail.summary.activity,
            ExecutionActivity::Other("streaming_future".to_owned())
        );
        let back = serde_json::to_value(&detail).unwrap();
        assert_eq!(back["handle"], "thread-7");
        assert!(back.get("summary").is_none());
    }

    #[test]
    fn create_thread_request_compute_fields_are_backward_compatible_and_round_trip() {
        let minimal: CreateThreadRequest = serde_json::from_str(r#"{"title":"Legacy"}"#).unwrap();
        assert_eq!(minimal.device, None);
        assert_eq!(minimal.instance_id, None);
        assert_eq!(minimal.driver, None);
        assert_eq!(minimal.effort, None);
        assert_eq!(minimal.mode, None);
        let minimal_json = serde_json::to_value(&minimal).unwrap();
        assert_eq!(minimal_json, serde_json::json!({"title": "Legacy"}));

        let full_json = r#"{
            "title": "Direct compute thread",
            "model": "claude-opus-4-6",
            "device": "server",
            "instanceId": "claude-main",
            "driver": "claude",
            "effort": "high",
            "mode": "auto"
        }"#;
        let full: CreateThreadRequest = serde_json::from_str(full_json).unwrap();
        assert_eq!(full.device.as_deref(), Some("server"));
        assert_eq!(full.instance_id.as_deref(), Some("claude-main"));
        assert_eq!(full.driver.as_deref(), Some("claude"));
        assert_eq!(full.effort.as_deref(), Some("high"));
        assert_eq!(full.mode.as_deref(), Some("auto"));
        let back = serde_json::to_value(&full).unwrap();
        assert_eq!(back["device"], "server");
        assert_eq!(back["instanceId"], "claude-main");
        assert_eq!(back["driver"], "claude");
        assert_eq!(back["effort"], "high");
        assert_eq!(back["mode"], "auto");
    }

    #[test]
    fn move_thread_device_request_and_response_round_trip() {
        let req: MoveThreadDeviceRequest = serde_json::from_value(serde_json::json!({
            "device": "macbook-pro",
            "cwd": "/workspace/app",
            "branch": "feat/handover",
            "worktree": true,
            "note": "Finish tests locally"
        }))
        .unwrap();
        assert_eq!(req.device, "macbook-pro");
        assert_eq!(req.cwd.as_deref(), Some("/workspace/app"));
        assert_eq!(req.branch.as_deref(), Some("feat/handover"));
        assert_eq!(req.worktree, Some(true));
        assert_eq!(req.note.as_deref(), Some("Finish tests locally"));
        assert_eq!(
            serde_json::from_value::<MoveThreadDeviceRequest>(serde_json::to_value(&req).unwrap())
                .unwrap(),
            req
        );

        let resp = MoveThreadDeviceResponse {
            thread_id: RoomId::new(42),
            previous_device: Some("server".to_owned()),
            target_device: "macbook-pro".to_owned(),
            quiesced_turn: true,
            handover_pending: true,
        };
        let encoded = serde_json::to_value(&resp).unwrap();
        assert_eq!(encoded["threadId"], 42);
        assert_eq!(encoded["previousDevice"], "server");
        assert_eq!(encoded["targetDevice"], "macbook-pro");
        assert_eq!(encoded["quiescedTurn"], true);
        assert_eq!(encoded["handoverPending"], true);
        assert_eq!(
            serde_json::from_value::<MoveThreadDeviceResponse>(encoded).unwrap(),
            resp
        );
    }

    #[cfg(feature = "validate")]
    #[test]
    fn move_thread_device_request_validates_bounds() {
        use garde::Validate as _;

        let ok = MoveThreadDeviceRequest {
            device: "server".to_owned(),
            cwd: Some("/srv/app".to_owned()),
            branch: Some("main".to_owned()),
            worktree: Some(false),
            note: Some("Resume on cloud".to_owned()),
        };
        assert!(ok.validate().is_ok());

        let empty_device = MoveThreadDeviceRequest {
            device: String::new(),
            cwd: None,
            branch: None,
            worktree: None,
            note: None,
        };
        assert!(empty_device.validate().is_err());

        let long_device = MoveThreadDeviceRequest {
            device: "d".repeat(129),
            cwd: None,
            branch: None,
            worktree: None,
            note: None,
        };
        assert!(long_device.validate().is_err());

        let long_cwd = MoveThreadDeviceRequest {
            device: "server".to_owned(),
            cwd: Some("/".repeat(1_025)),
            branch: None,
            worktree: None,
            note: None,
        };
        assert!(long_cwd.validate().is_err());

        let long_branch = MoveThreadDeviceRequest {
            device: "server".to_owned(),
            cwd: None,
            branch: Some("b".repeat(257)),
            worktree: None,
            note: None,
        };
        assert!(long_branch.validate().is_err());

        let long_note = MoveThreadDeviceRequest {
            device: "server".to_owned(),
            cwd: None,
            branch: None,
            worktree: None,
            note: Some("n".repeat(2_001)),
        };
        assert!(long_note.validate().is_err());
    }
}
