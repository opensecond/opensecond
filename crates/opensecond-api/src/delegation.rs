//! Formal 8-state Thread delegation HTTP/MCP wire contracts and `DelegationGroup` message block.

use serde::{Deserialize, Serialize};

use crate::ids::{ConfiguredAgentId, RoomId, TaskId};

/// Wire representation of the formal 8-state delegation lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum DelegationState {
    /// Waiting for upstream dependencies or a free Agent concurrency slot.
    Queued,
    /// Actively executing (the only state consuming a concurrency slot).
    Running,
    /// Paused awaiting owner/approver decision (zero slots).
    WaitingApproval,
    /// Suspended awaiting delegated children to roll up (zero slots).
    WaitingChildren,
    /// Blocked due to upstream dependency failure (`block_dependents`) or manual hold (zero slots).
    Blocked,
    /// Completed successfully (terminal).
    Completed,
    /// Ended in failure (terminal).
    Failed,
    /// Canceled (terminal).
    Canceled,
}

impl DelegationState {
    /// Canonical snake-case wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::WaitingApproval => "waiting_approval",
            Self::WaitingChildren => "waiting_children",
            Self::Blocked => "blocked",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        }
    }
}

/// When a delegation group wakes its parent Thread.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum RollupPolicy {
    /// Emit one combined rollup message once every sibling reaches a terminal state.
    #[default]
    OnAllSiblingsTerminal,
    /// Emit an idempotent rollup message as each individual child reaches a terminal state.
    OnEachTerminal,
    /// No automatic parent wake.
    Manual,
}

/// Reaction of transitive `Queued` dependents when an upstream sibling fails or cancels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum DependencyFailurePolicy {
    /// Cancel dependents, bump fences, withdraw approvals, and refund holds.
    #[default]
    CancelDependents,
    /// Transition dependents to `blocked` and escalate without closing the group.
    BlockDependents,
}

/// Cancellation scope for `POST /api/threads/{id}/delegation/cancel`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CancelMode {
    /// Cancel only the named Thread.
    Single,
    /// Cancel the named Thread and all descendants in reverse topological order.
    #[default]
    Cascade,
}

/// One child Thread specification inside [`DelegateThreadRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct DelegateChildSpec {
    /// Concise child Thread title.
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 500)))]
    pub title: String,
    /// Brief instructions describing what done looks like.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 20_000)))]
    pub brief: String,
    /// Target Agent id responsible for executing this child Thread.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub assignee_agent_id: ConfiguredAgentId,
    /// Zero-based sibling indices in this request that must complete before this child runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub depends_on_indices: Vec<usize>,
    /// Optional allocated USD execution budget in cents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub budget_allocated_cents: Option<u64>,
    /// Whether the target Agent joins as an isolated `thread_guest`.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub guest: bool,
    /// Optional runtime kind (`"chat_turn"`, `"guarded_worker"`, `"coding_runner"`, `"cloud_vm"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(max = 32)))]
    pub runtime_kind: Option<String>,
}

/// Request body for `POST /api/threads/{id}/delegate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct DelegateThreadRequest {
    /// Child Threads to create in this fan-out batch (`1..=6`).
    #[cfg_attr(feature = "validate", garde(dive))]
    pub children: Vec<DelegateChildSpec>,
    /// Optional concise group title shown in rollup cards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 200)))]
    pub summary_title: Option<String>,
    /// Rollup delivery policy.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub rollup_policy: RollupPolicy,
    /// Dependency failure propagation policy.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub dependency_failure_policy: DependencyFailurePolicy,
    /// Whether first child failure cancels remaining non-terminal siblings.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub fail_fast: bool,
    /// Whether to transition the parent Thread into `waiting_children` (releases its slot).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub suspend_parent: bool,
    /// Human-owner-only override permitting delegation back to an Agent already in the chain.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub allow_reentry: bool,
}

const fn default_true() -> bool {
    true
}

/// Created child Thread summary returned in [`DelegateThreadResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DelegatedChildSummary {
    /// Zero-based index inside the request batch.
    pub index: usize,
    /// Created bounded Thread room id.
    pub thread_id: RoomId,
    /// Canonical handle (`thread-<id>`).
    pub handle: String,
    /// Paired legacy task id.
    pub task_id: TaskId,
    /// Child title.
    pub title: String,
    /// Assigned Agent id.
    pub assignee_agent_id: ConfiguredAgentId,
    /// Current lifecycle state.
    pub state: DelegationState,
    /// Delegation nesting depth.
    pub depth: u8,
    /// Root bounded Thread room id.
    pub root_thread_id: RoomId,
    /// Bound fence token.
    pub fence_token: u64,
    /// Optional allocated USD execution budget in cents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_allocated_cents: Option<u64>,
    /// Resolved upstream `depends_on` Thread room ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on_thread_ids: Vec<RoomId>,
    /// Deterministic relative worktree path when `runtime_kind == "coding_runner"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    /// Deterministic git branch when `runtime_kind == "coding_runner"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_branch: Option<String>,
}

/// Response body for `POST /api/threads/{id}/delegate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DelegateThreadResponse {
    /// Created delegation group id.
    pub group_id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: RoomId,
    /// Root bounded Thread room id.
    pub root_thread_id: RoomId,
    /// Parent Thread's delegation state after batch creation.
    pub parent_state: DelegationState,
    /// Total reserved USD cents across child delegation holds.
    pub total_reserved_cents: u64,
    /// Created child Thread summaries.
    pub children: Vec<DelegatedChildSummary>,
}

/// Request body for `POST /api/threads/{id}/delegation/cancel`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CancelDelegationRequest {
    /// Cancellation mode (`single` or `cascade`, default `cascade`).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: CancelMode,
}

/// Response body for `POST /api/threads/{id}/delegation/cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CancelDelegationResponse {
    /// Target Thread room id.
    pub thread_id: RoomId,
    /// Mode executed.
    pub mode: CancelMode,
    /// Every canceled Thread room id in execution order (leaves/dependents first).
    pub canceled_thread_ids: Vec<RoomId>,
    /// Total open approval requests withdrawn atomically.
    pub withdrawn_approvals: u64,
    /// Total reserved USD cents refunded atomically.
    pub refunded_cents: u64,
}

/// One child entry inside [`DelegationGroupBlock`] and [`DelegationGroupSummary`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DelegationGroupBlockChild {
    /// Child Thread room id.
    pub thread_id: RoomId,
    /// Child title.
    pub title: String,
    /// Assigned Agent id, when assigned to an Agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_agent_id: Option<ConfiguredAgentId>,
    /// Child lifecycle state.
    pub state: DelegationState,
    /// Delegation nesting depth.
    pub depth: u8,
    /// Current fence token.
    pub fence_token: u64,
    /// Optional allocated USD cents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_allocated_cents: Option<u64>,
    /// Accumulated USD cents spent.
    #[serde(default)]
    pub budget_spent_cents: u64,
}

/// Inline structured rollup card payload for [`crate::chat::MessageBlock::DelegationGroup`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DelegationGroupBlock {
    /// Delegation group id.
    pub group_id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: RoomId,
    /// Optional group summary title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_title: Option<String>,
    /// Rollup policy configured for this group.
    pub rollup_policy: RollupPolicy,
    /// Number of completed children.
    pub completed: usize,
    /// Number of failed children.
    pub failed: usize,
    /// Number of canceled children.
    pub canceled: usize,
    /// Total children in group.
    pub total: usize,
    /// Per-child summaries.
    pub children: Vec<DelegationGroupBlockChild>,
}

/// Full delegation group view returned by `GET /api/threads/{id}/delegations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DelegationGroupSummary {
    /// Group id.
    pub group_id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: RoomId,
    /// Initiating Agent id.
    pub delegated_by_agent_id: ConfiguredAgentId,
    /// Rollup policy.
    pub rollup_policy: RollupPolicy,
    /// Dependency failure policy.
    pub dependency_failure_policy: DependencyFailurePolicy,
    /// Fail-fast setting.
    pub fail_fast: bool,
    /// Expected child count.
    pub expected_count: usize,
    /// Optional group title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_title: Option<String>,
    /// Total reserved budget hold cents.
    pub total_reserved_cents: u64,
    /// Rollup message id once Phase 1 claimed delivery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollup_message_id: Option<i64>,
    /// Whether Phase-2 parent wake was acknowledged.
    pub wake_acked: bool,
    /// Child Thread summaries.
    pub children: Vec<DelegationGroupBlockChild>,
}

/// Response body for `GET /api/threads/{id}/delegations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DelegationGroupListResponse {
    /// Parent bounded Thread room id.
    pub thread_id: RoomId,
    /// Delegation groups under this Thread.
    pub groups: Vec<DelegationGroupSummary>,
}
