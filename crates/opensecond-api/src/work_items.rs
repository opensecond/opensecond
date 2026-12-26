// License: PolyForm-Noncommercial-1.0.0

//! Canonical work-item lifecycle DTOs, board projections, and `/api/threads/{id}/work/*` wire
//! contracts shared across clients and server.

use serde::{Deserialize, Serialize};

use crate::ids::{ConfiguredAgentId, RoomId};
use crate::task_plan::PlanSummary;
use crate::time::Timestamp;

/// Canonical 6-state lifecycle stage of a work item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum WorkStatus {
    /// Untriaged intake item held off the default 4-column board.
    Backlog,
    /// Triaged and ready to start.
    Todo,
    /// Actively being worked on.
    Working,
    /// Work submitted or awaiting review, CI, PR merge, or acceptance.
    InReview,
    /// Completed via satisfied Definition-of-Done checks or an authorized manual close.
    Done,
    /// Dropped, duplicate, or explicitly stopped item.
    Canceled,
}

/// Classification separating top-level board issues from internal work items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum WorkKind {
    /// Top-level issue rendered on the board.
    Issue,
    /// Child deliverable rendered inside its parent's finish line.
    Subtask,
    /// Personal checklist item kept off the issues board.
    PersonalTodo,
    /// Review or scan finding rendered inside its parent's finish line.
    Finding,
    /// Runner or system session task kept off the issues board.
    SessionTask,
}

/// How a completed work item reached `done`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ClosureKind {
    /// All required checks and children were satisfied (green tick).
    Verified,
    /// Closed manually with zero required checks by lead or human owner (grey tick).
    Manual,
}

/// Role held by an assigned principal on a work item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AssignmentRole {
    /// Single directly responsible lead (at most one per item).
    Lead,
    /// Additional contributor helping finish the item.
    Contributor,
    /// Reviewer inspecting work or proof.
    Reviewer,
    /// Approver authorized to review sign-off.
    Approver,
}

/// Kind of Definition-of-Done check gating completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CheckKind {
    /// Required child deliverables reached terminal states with at least one done.
    ChildrenDone,
    /// Linked pull request merged (verified external evidence required).
    PrMerged,
    /// CI suite green on the latest head SHA (verified external evidence required).
    CiGreen,
    /// Human owner explicitly accepted the work (verified human evidence required).
    OwnerAccepted,
    /// Required artifact or link exists (kernel-observed evidence).
    ArtifactAttached,
    /// Custom check label.
    Custom,
}

/// Evaluation state of a single Definition-of-Done check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CheckStatus {
    /// Not yet satisfied or failed.
    Pending,
    /// Satisfied by acceptable evidence.
    Passed,
    /// Failed against latest evidence.
    Failed,
    /// Explicitly waived by the human owner with a mandatory reason.
    Waived,
}

/// Type of proof or provenance record attached to a work item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum EvidenceKind {
    /// Pull request binding or verified PR state.
    Pr,
    /// CI suite run counts for a commit SHA.
    CiSuite,
    /// Commit reference.
    Commit,
    /// Release build containing the merge commit.
    InBuild,
    /// Deployment containing the merge commit.
    Deployed,
    /// Human acceptance or approval record.
    Approval,
    /// Attached artifact or posted deliverable.
    Artifact,
}

/// Observed state of an evidence record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum EvidenceState {
    /// Open or draft.
    Open,
    /// In progress or awaiting completion.
    Pending,
    /// Passed or confirmed.
    Passed,
    /// Failed.
    Failed,
    /// Merged into target branch.
    Merged,
    /// Closed without merge.
    Closed,
    /// Previously merged change was reverted.
    Reverted,
}

/// Trust provenance attached to an evidence record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum EvidenceTrustLevel {
    /// Verified inbound signal from an external connector (for example GitHub).
    VerifiedExternal,
    /// Direct authenticated action by the human owner.
    VerifiedHuman,
    /// Observed directly by the server kernel.
    KernelObserved,
    /// Unverified placeholder claim that cannot satisfy required checks.
    UnverifiedClaim,
}

/// Semantics of a directed edge between two work items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum RelationKind {
    /// Source blocks target (`from blocks to`).
    Blocks,
    /// Source starts after target (`from depends_on to`).
    DependsOn,
    /// Source is a post-done regression of target (`from regression_of to`).
    RegressionOf,
    /// Source duplicates target.
    Duplicates,
    /// Informational relation.
    RelatesTo,
}

/// Kind of immutable audit event recorded in `work_item_events`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum WorkEventKind {
    /// Initial creation event.
    Created,
    /// Stage transition event.
    StatusChanged,
    /// Authorized 0-check manual close.
    ManualClose,
    /// Pre-ship revert (`done -> in_review`).
    RevertedBeforeShip,
    /// Regression edge linked.
    RegressionLinked,
    /// Lead or helper assignment changed.
    AssigneeChanged,
    /// Check row updated.
    CheckUpdated,
    /// Required check waived by human owner.
    CheckWaived,
    /// Human owner accepted the item.
    OwnerAccepted,
    /// Evidence record inserted or updated.
    EvidenceRecorded,
}

/// Kind of actor performing a work-item action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ActorKind {
    /// Human owner.
    Human,
    /// Configured agent or worker.
    Agent,
    /// Verified inbound plugin.
    Plugin,
    /// Internal system reconciliation.
    System,
}

/// Pull request merge state reported in PR evidence metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum MergeState {
    /// Draft pull request.
    Draft,
    /// Open and ready for review.
    Open,
    /// Checks currently running.
    ChecksRunning,
    /// One or more checks failed.
    ChecksFailed,
    /// Approved by reviewers.
    Approved,
    /// Auto-merge enabled.
    AutoMergeEnabled,
    /// Queued in a merge queue.
    InMergeQueue,
    /// Merged.
    Merged,
    /// Closed without merge.
    Closed,
    /// Reverted after merge.
    Reverted,
}

/// Principal identity displayed on checks and audit events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkPrincipal {
    /// Principal kind.
    pub kind: ActorKind,
    /// Optional identifier (`agent_id`, device label, plugin id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Human-readable display name.
    pub display_name: String,
}

/// Role assignment view for a work item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkAssignment {
    /// Row identifier.
    pub id: i64,
    /// Principal kind (`human` or `agent`).
    pub principal_kind: ActorKind,
    /// Agent identifier when `principalKind == "agent"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<ConfiguredAgentId>,
    /// Display name.
    pub display_name: String,
    /// Assigned role.
    pub role: AssignmentRole,
    /// Assignment timestamp.
    pub assigned_at: Timestamp,
}

/// Pull request metadata embedded in a [`WorkEvidenceView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PrEvidenceMeta {
    /// Repository slug (`owner/repo`).
    pub repo: String,
    /// Pull request number.
    pub number: u64,
    /// Latest observed head commit SHA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    /// Merge commit SHA once merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit_sha: Option<String>,
    /// Current merge state.
    pub merge_state: MergeState,
    /// Position inside the merge queue, only when reported by the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_queue_position: Option<u32>,
    /// Timestamp when merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_at: Option<Timestamp>,
    /// Provider or source confirming this state.
    pub confirmed_by: String,
}

/// Aggregated CI suite counts embedded in a [`WorkEvidenceView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CiSuiteEvidenceMeta {
    /// Repository slug (`owner/repo`).
    pub repo: String,
    /// Commit SHA evaluated.
    pub head_sha: String,
    /// Passed check runs.
    pub passed_count: u32,
    /// Failed check runs.
    pub failed_count: u32,
    /// Pending check runs.
    pub pending_count: u32,
    /// Total check runs.
    pub total_count: u32,
}

/// Build or deployment provenance embedded in a [`WorkEvidenceView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BuildEvidenceMeta {
    /// Platform (`ios`, `mac`, or `server`).
    pub platform: String,
    /// Build number or identifier.
    pub build_number: String,
    /// Optional marketing version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Built commit SHA.
    pub commit_sha: String,
    /// Optional release tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_tag: Option<String>,
    /// Build publication timestamp.
    pub published_at: Timestamp,
}

/// Serialized evidence row attached to a work item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkEvidenceView {
    /// Row identifier.
    pub id: i64,
    /// Evidence kind.
    pub kind: EvidenceKind,
    /// Canonical URI identifying the proof object.
    pub external_uri: String,
    /// Optional external reference key (`github:owner/repo#42`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// Optional commit SHA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    /// Observed state.
    pub state: EvidenceState,
    /// Trust provenance stamped by the server or connector.
    pub trust_level: EvidenceTrustLevel,
    /// Source plugin or subsystem identifier.
    pub source_plugin: String,
    /// Observation timestamp.
    pub observed_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
    /// Structured PR metadata, when `kind == "pr"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<PrEvidenceMeta>,
    /// Structured CI counts, when `kind == "ci_suite"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<CiSuiteEvidenceMeta>,
    /// Structured build metadata, when `kind` is `in_build` or `deployed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildEvidenceMeta>,
}

/// Serialized Definition-of-Done check row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProofCheckView {
    /// Row identifier.
    pub id: i64,
    /// Check kind.
    pub kind: CheckKind,
    /// Human-readable label.
    pub label: String,
    /// Optional target reference (`github:owner/repo#42`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_ref: Option<String>,
    /// Whether this check gates `done`.
    pub required: bool,
    /// Current evaluation status.
    pub status: CheckStatus,
    /// Linked evidence row id, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub satisfied_by_evidence_id: Option<i64>,
    /// Actor that satisfied or waived this check, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub satisfied_by: Option<WorkPrincipal>,
    /// Timestamp when satisfied or waived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub satisfied_at: Option<Timestamp>,
    /// Mandatory reason when waived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waive_reason: Option<String>,
    /// Hydrated evidence view linked to this check, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<WorkEvidenceView>,
}

/// Rollup summary of required checks and required children.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProofSummary {
    /// Total required checks.
    pub required_total: u32,
    /// Passed required checks.
    pub required_passed: u32,
    /// Failed required checks.
    pub required_failed: u32,
    /// Waived required checks.
    pub required_waived: u32,
    /// Total required children.
    pub children_required_total: u32,
    /// Required children in `done`.
    pub children_done: u32,
    /// Required children in `canceled`.
    pub children_canceled: u32,
    /// Deterministic description of the next missing proof, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_missing_proof: Option<String>,
}

/// Enriched reference to a related work item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkRelationRef {
    /// Relation row identifier.
    pub id: i64,
    /// Relation kind.
    pub kind: RelationKind,
    /// Related thread room identifier.
    pub thread_id: RoomId,
    /// Display key (for example `T-42`).
    pub key: String,
    /// Related item title.
    pub title: String,
    /// Related item lifecycle stage.
    pub stage: WorkStatus,
    /// Optional handoff or context note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Creation timestamp.
    pub created_at: Timestamp,
}

/// Immutable audit event view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkEventView {
    /// Event row identifier.
    pub id: i64,
    /// Event kind.
    pub kind: WorkEventKind,
    /// Prior stage, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_status: Option<WorkStatus>,
    /// Resulting stage, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_status: Option<WorkStatus>,
    /// Actor performing the event.
    pub actor: WorkPrincipal,
    /// Optional reason text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Optional linked evidence row identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_id: Option<i64>,
    /// Event timestamp.
    pub at: Timestamp,
}

/// Finish-line child projection inside [`WorkItemDetail`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkItemChildView {
    /// Child thread room identifier.
    pub thread_id: RoomId,
    /// Display key.
    pub key: String,
    /// Child title.
    pub title: String,
    /// Child lifecycle stage.
    pub stage: WorkStatus,
    /// Whether this child gates its parent's completion.
    pub child_required: bool,
    /// Lead assignment for this child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<WorkAssignment>,
    /// Plan step summary for this child, when plans exist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanSummary>,
    /// Optional handoff note from a sibling dependency edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_note: Option<String>,
    /// Direct sibling thread identifiers this child depends on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on_child_ids: Vec<RoomId>,
    /// Checks attached to this child.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proof_checks: Vec<ProofCheckView>,
    /// Evidence records attached directly to this child deliverable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<WorkEvidenceView>,
}

/// Compact projection attached as `ThreadSummary.workItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "wire projection mirrors canonical contract boolean flags"
)]
pub struct WorkItemSummary {
    /// Backing thread room identifier.
    pub thread_id: RoomId,
    /// Display key.
    pub key: String,
    /// Work-item classification.
    pub work_kind: WorkKind,
    /// Canonical lifecycle stage.
    pub stage: WorkStatus,
    /// Whether this item gates its parent when nested.
    pub child_required: bool,
    /// Closure classification when `stage == "done"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_kind: Option<ClosureKind>,
    /// Immutable timestamp when the item first reached `done`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_done_at: Option<Timestamp>,
    /// Derived attention flag.
    pub needs_you: bool,
    /// Derived decision flag (for example all required children canceled).
    pub needs_decision: bool,
    /// Optional machine-readable reason when `needsDecision` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_decision_reason: Option<String>,
    /// Derived blocked flag.
    pub blocked: bool,
    /// Optional deterministic reason when `blocked` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    /// Timestamp when the block began, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_since: Option<Timestamp>,
    /// Whether release-build provenance tracking is enabled for this item.
    pub build_tracking_enabled: bool,
    /// Optional derived build label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_label: Option<String>,
    /// Optional derived shipped label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shipped_label: Option<String>,
    /// Derived flag set when at least one `regression_of` item targets this item.
    pub regression_found: bool,
    /// Incoming regression items targeting this item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regressions: Vec<WorkRelationRef>,
    /// Target item this item regressed from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regression_of: Option<WorkRelationRef>,
    /// Single lead assignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<WorkAssignment>,
    /// Helper assignments (`contributor`, `reviewer`, `approver`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helpers: Vec<WorkAssignment>,
    /// Rollup proof summary counts.
    pub proof_summary: ProofSummary,
    /// Related items this item starts after.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts_after: Vec<WorkRelationRef>,
    /// Related items blocked by this item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<WorkRelationRef>,
    /// Latest status-changing audit event, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_status_event: Option<WorkEventView>,
    /// Deterministic single-line status summary composed on the server.
    pub status_line: String,
}

/// Full finish-line payload attached as `ThreadDetail.workItemDetail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkItemDetail {
    /// Summary projection flattened at the top level.
    #[serde(flatten)]
    pub summary: WorkItemSummary,
    /// Direct child deliverables topologically sorted by dependency edges.
    pub children: Vec<WorkItemChildView>,
    /// All checks attached to this item.
    pub proof_checks: Vec<ProofCheckView>,
    /// All evidence records attached to this item.
    pub evidence: Vec<WorkEvidenceView>,
    /// All regression relations touching this item.
    pub regression_links: Vec<WorkRelationRef>,
    /// Immutable chronological status and audit history.
    pub status_history: Vec<WorkEventView>,
}

/// Board columns returned by `GET /api/issues/board`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IssuesBoardColumns {
    /// Untriaged intake column (empty unless `includeBacklog=true`).
    pub backlog: Vec<WorkItemSummary>,
    /// `To do` column.
    pub todo: Vec<WorkItemSummary>,
    /// `Working` column.
    pub working: Vec<WorkItemSummary>,
    /// `In review` column.
    pub in_review: Vec<WorkItemSummary>,
    /// Recent `Done` column bounded by `doneWindowDays`.
    pub done: Vec<WorkItemSummary>,
}

/// Response body for `GET /api/issues/board`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IssuesBoardResponse {
    /// Requested Space identifier.
    pub space_id: i64,
    /// Effective recency window applied to the `Done` column.
    pub done_window_days: u32,
    /// Active items pinned to the attention banner.
    pub needs_you: Vec<WorkItemSummary>,
    /// Stage columns for top-level `work_kind == "issue"` items.
    pub columns: IssuesBoardColumns,
    /// Count of top-level issues in `canceled`.
    pub canceled_count: u32,
    /// Count of top-level issues in `done` older than `doneWindowDays`.
    pub older_done_count: u32,
    /// Current monotonic `sync_changes` sequence watermark.
    pub sync_seq: u64,
}

/// Query parameters for `GET /api/issues/board`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
pub struct IssuesBoardQuery {
    /// Space identifier (defaults to the personal Space `1`).
    #[serde(default)]
    pub space_id: Option<i64>,
    /// Whether to populate `columns.backlog` (defaults to `false`).
    #[serde(default)]
    pub include_backlog: Option<bool>,
    /// Number of trailing days shown in `columns.done` (defaults to `14`).
    #[serde(default)]
    pub done_window_days: Option<u32>,
}

/// Request body for `POST /api/threads/{id}/work/stage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct TransitionWorkStageRequest {
    /// Target canonical lifecycle stage.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub stage: WorkStatus,
    /// Optional reason recorded in the audit event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 4_000)))]
    pub reason: Option<String>,
    /// Explicit opt-in for 0-check manual close by lead or human owner.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub manual_close: bool,
}

/// Response body for `POST /api/threads/{id}/work/stage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TransitionWorkStageResponse {
    /// Updated work-item detail projection.
    pub work_item: WorkItemDetail,
    /// Audit event appended for the transition, when created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<WorkEventView>,
}

/// Request body for `POST /api/threads/{id}/work/accept`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AcceptWorkItemRequest {
    /// Optional acceptance note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 4_000)))]
    pub note: Option<String>,
}

/// Response body for `POST /api/threads/{id}/work/accept`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AcceptWorkItemResponse {
    /// Recorded `verified_human` approval evidence.
    pub evidence: WorkEvidenceView,
    /// Satisfied `owner_accepted` check row.
    pub check: ProofCheckView,
    /// Updated work-item detail projection.
    pub work_item: WorkItemDetail,
    /// Appended `owner_accepted` audit event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<WorkEventView>,
}

/// Request body for `POST /api/threads/{id}/work/checks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AddWorkCheckRequest {
    /// Check kind.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: CheckKind,
    /// Short human-readable label.
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 240)))]
    pub label: String,
    /// Optional target reference (for example `github:owner/repo#42`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 500)))]
    pub target_ref: Option<String>,
    /// Whether this check gates `done` (defaults to `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub required: Option<bool>,
}

/// Request body for `PATCH /api/threads/{id}/work/checks/{check_id}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UpdateWorkCheckRequest {
    /// Optional new check status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub status: Option<CheckStatus>,
    /// Optional updated `required` flag (human owner only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub required: Option<bool>,
    /// Mandatory non-blank reason when setting `status = "waived"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 4_000)))]
    pub waive_reason: Option<String>,
}

/// Response body for check create and update routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkCheckResponse {
    /// Created or updated check row.
    pub check: ProofCheckView,
    /// Updated work-item detail projection.
    pub work_item: WorkItemDetail,
}

/// Request body for `POST /api/threads/{id}/work/assignments`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UpsertWorkAssignmentRequest {
    /// Principal kind (`human` or `agent`).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub principal_kind: ActorKind,
    /// Agent identifier (required for `agent`, omitted for `human`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub agent_id: Option<ConfiguredAgentId>,
    /// Role held on the work item.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub role: AssignmentRole,
}

/// Response body for `POST /api/threads/{id}/work/assignments`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkAssignmentResponse {
    /// Created or updated role assignment.
    pub assignment: WorkAssignment,
    /// Updated work-item detail projection.
    pub work_item: WorkItemDetail,
}

/// Request body for `POST /api/threads/{id}/work/relations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AddWorkRelationRequest {
    /// Target work item thread room identifier.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub to_thread_id: RoomId,
    /// Relation semantics.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: RelationKind,
    /// Optional handoff or context note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 4_000)))]
    pub note: Option<String>,
}

/// Response body for `POST /api/threads/{id}/work/relations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkRelationResponse {
    /// Created or updated relation reference.
    pub relation: WorkRelationRef,
    /// Updated work-item detail projection.
    pub work_item: WorkItemDetail,
}

/// Request body for `POST /api/threads/{id}/work/revert-before-ship`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct RevertBeforeShipRequest {
    /// Optional revert reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 4_000)))]
    pub reason: Option<String>,
    /// Optional PR evidence URI to mark `reverted` and fail its matching `pr_merged` check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 2_000)))]
    pub reverted_pr_uri: Option<String>,
}

/// Response body for `POST /api/threads/{id}/work/revert-before-ship`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RevertBeforeShipResponse {
    /// Updated work-item detail projection now in `in_review`.
    pub work_item: WorkItemDetail,
    /// Appended `reverted_before_ship` audit event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<WorkEventView>,
    /// Evidence row marked `reverted`, when matched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverted_evidence_id: Option<i64>,
}

/// Request body for `POST /api/threads/{id}/work/evidence/link-pr`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct LinkPrEvidenceRequest {
    /// Repository slug (`owner/repo`).
    #[cfg_attr(feature = "validate", garde(length(chars, min = 3, max = 240)))]
    pub repo: String,
    /// Pull request number.
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub number: u64,
    /// Optional canonical PR URI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 2_000)))]
    pub external_uri: Option<String>,
}

/// Response body for `POST /api/threads/{id}/work/evidence/link-pr`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LinkPrEvidenceResponse {
    /// Unverified placeholder (or pre-existing verified) PR evidence row.
    pub evidence: WorkEvidenceView,
    /// Pending (or pre-existing) `pr_merged` check.
    pub pr_merged_check: ProofCheckView,
    /// Pending (or pre-existing) `ci_green` check.
    pub ci_green_check: ProofCheckView,
    /// Updated work-item detail projection.
    pub work_item: WorkItemDetail,
}
