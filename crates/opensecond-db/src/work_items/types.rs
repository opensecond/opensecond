// License: PolyForm-Noncommercial-1.0.0

//! Public DTOs, inputs, outcomes, and error types for [`super::WorkItemStore`].

use jiff::Timestamp;
use opensecond_core::agents::AgentId;
use opensecond_core::work_item::{
    ActorKind, AssignmentRole, CheckKind, CheckStatus, ClosureKind, DerivedFlags, EvidenceDetail,
    EvidenceKind, EvidenceState, EvidenceTrustLevel, PrincipalKind, ProofSummary, RelationKind,
    RelationTarget, WorkActor, WorkAssignment, WorkCheck, WorkEventKind, WorkEvidence, WorkKind,
    WorkRefusal, WorkStatus,
};
use opensecond_core::{RoomId, SpaceId};
use serde_json::Value;

use crate::DbError;

/// Errors returned by [`super::WorkItemStore`] operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WorkItemStoreError {
    /// A pure domain rule refused the requested operation.
    #[error(transparent)]
    Refused(#[from] WorkRefusal),
    /// The referenced work item thread does not exist in `thread_work`.
    #[error("work item thread {0} not found")]
    NotFound(RoomId),
    /// A referenced child record (assignment, check, evidence, or relation) does not exist.
    #[error("{kind} {id} not found")]
    RecordNotFound {
        /// Record table label (`assignment`, `check`, `evidence`, `relation`).
        kind: &'static str,
        /// Missing row identifier.
        id: i64,
    },
    /// The referenced configured agent does not exist.
    #[error("agent {0:?} not found")]
    AgentNotFound(String),
    /// Attempted to remove the current `lead` assignment without replacing it.
    #[error("cannot remove the lead assignment of thread {0} without replacing it")]
    CannotRemoveLead(RoomId),
    /// A database uniqueness or state conflict prevented the mutation.
    #[error("work item conflict: {0}")]
    Conflict(String),
    /// Input parameters failed validation.
    #[error("invalid work item input: {0}")]
    InvalidInput(String),
    /// Underlying database error.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sea_orm::DbErr> for WorkItemStoreError {
    fn from(err: sea_orm::DbErr) -> Self {
        Self::Db(DbError::Query(err))
    }
}

/// Core stored representation of one work item backed by `rooms` + `thread_work`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredWorkItem {
    /// Thread room identifier (`rooms.id` / `thread_work.room_id`).
    pub thread_id: RoomId,
    /// Monotonic legacy task identifier (`thread_work.task_id`).
    pub task_id: i64,
    /// Display key (for example `OS-42`).
    pub key: String,
    /// Owning Space identifier (`rooms.space_id`).
    pub space_id: SpaceId,
    /// Display title (`rooms.name`).
    pub title: String,
    /// Classification separating board issues from internal items.
    pub work_kind: WorkKind,
    /// Canonical 6-state lifecycle stage.
    pub stage: WorkStatus,
    /// Legacy 5-state `thread_work.status` value dual-written during cutover.
    pub legacy_status: String,
    /// Parent work item thread identifier, if nested.
    pub parent_thread_id: Option<RoomId>,
    /// Whether this item gates its parent's completion when nested.
    pub child_required: bool,
    /// How the item closed when `stage == WorkStatus::Done`.
    pub closure_kind: Option<ClosureKind>,
    /// Immutable timestamp when the item first reached `Done`.
    pub first_done_at: Option<Timestamp>,
    /// Legacy `done_at` timestamp (preserved across reverts/reopens).
    pub done_at: Option<Timestamp>,
    /// Last update timestamp.
    pub updated_at: Timestamp,
    /// Creation timestamp (`rooms.created_at`).
    pub created_at: Timestamp,
    /// Legacy assignee kind (`human` or `agent`).
    pub assignee_kind: PrincipalKind,
    /// Assigned agent identifier when `assignee_kind == PrincipalKind::Agent`.
    pub assignee_agent_id: Option<AgentId>,
    /// Whether an open decision or action request is stored on the row.
    pub has_open_decision_or_action: bool,
}

/// Persisted role assignment row from `work_item_assignments`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredWorkAssignment {
    /// Row identifier.
    pub id: i64,
    /// Owning work item thread identifier.
    pub thread_id: RoomId,
    /// Principal kind (`human` or `agent`).
    pub principal_kind: PrincipalKind,
    /// Configured agent identifier when `principal_kind == PrincipalKind::Agent`.
    pub agent_id: Option<AgentId>,
    /// Role held on the item.
    pub role: AssignmentRole,
    /// Optional actor label that created the assignment.
    pub assigned_by: Option<String>,
    /// Assignment timestamp.
    pub assigned_at: Timestamp,
}

impl StoredWorkAssignment {
    /// Converts this row to the pure domain [`WorkAssignment`].
    #[must_use]
    pub fn as_domain(&self) -> WorkAssignment {
        WorkAssignment {
            thread_id: self.thread_id.get(),
            principal_kind: self.principal_kind,
            agent_id: self.agent_id.as_ref().map(|a| a.as_str().to_owned()),
            role: self.role,
            display_name: None,
        }
    }
}

/// Persisted proof or provenance record from `work_item_evidence`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredWorkEvidence {
    /// Row identifier.
    pub id: i64,
    /// Owning work item thread identifier.
    pub thread_id: RoomId,
    /// Evidence kind.
    pub kind: EvidenceKind,
    /// Canonical URI identifying the proof object.
    pub external_uri: String,
    /// Optional external reference key (`github:owner/repo#42`).
    pub external_id: Option<String>,
    /// Optional commit SHA.
    pub commit_sha: Option<String>,
    /// Observed state.
    pub state: EvidenceState,
    /// Trust provenance stamped by the kernel or connector.
    pub trust_level: EvidenceTrustLevel,
    /// Source plugin or subsystem identifier.
    pub source_plugin: String,
    /// Raw JSON metadata payload.
    pub payload_json: String,
    /// Parsed structured metadata detail when present.
    pub detail: EvidenceDetail,
    /// Observation timestamp.
    pub observed_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
}

impl StoredWorkEvidence {
    /// Converts this row to the pure domain [`WorkEvidence`].
    #[must_use]
    pub fn as_domain(&self) -> WorkEvidence {
        WorkEvidence {
            id: self.id,
            thread_id: self.thread_id.get(),
            kind: self.kind,
            external_uri: self.external_uri.clone(),
            external_id: self.external_id.clone(),
            commit_sha: self.commit_sha.clone(),
            state: self.state,
            trust_level: self.trust_level,
            source_plugin: self.source_plugin.clone(),
            observed_at_ms: self.observed_at.as_millisecond(),
            detail: self.detail.clone(),
        }
    }
}

/// Persisted Definition-of-Done check row from `work_item_checks`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredWorkCheck {
    /// Row identifier.
    pub id: i64,
    /// Owning work item thread identifier.
    pub thread_id: RoomId,
    /// Check kind.
    pub kind: CheckKind,
    /// Short human-readable label.
    pub label: String,
    /// Optional external target reference (`github:owner/repo#42`).
    pub target_ref: Option<String>,
    /// Whether this check gates `Done`.
    pub required: bool,
    /// Current evaluation status.
    pub status: CheckStatus,
    /// Linked evidence row that satisfied this check, if any.
    pub satisfied_by_evidence_id: Option<i64>,
    /// Trust level of the linked evidence row when hydrated.
    pub satisfied_trust_level: Option<EvidenceTrustLevel>,
    /// Actor kind that satisfied or waived this check.
    pub satisfied_by_actor_kind: Option<ActorKind>,
    /// Optional actor identifier that satisfied or waived this check.
    pub satisfied_by_actor_id: Option<String>,
    /// Satisfaction or waiver timestamp.
    pub satisfied_at: Option<Timestamp>,
    /// Mandatory reason when waived.
    pub waive_reason: Option<String>,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
}

impl StoredWorkCheck {
    /// Converts this row to the pure domain [`WorkCheck`].
    #[must_use]
    pub fn as_domain(&self) -> WorkCheck {
        WorkCheck {
            id: self.id,
            kind: self.kind,
            label: self.label.clone(),
            target_ref: self.target_ref.clone(),
            required: self.required,
            status: self.status,
            satisfied_by_evidence_id: self.satisfied_by_evidence_id,
            satisfied_trust_level: self.satisfied_trust_level,
            satisfied_by_actor_kind: self.satisfied_by_actor_kind,
            waive_reason: self.waive_reason.clone(),
        }
    }
}

/// Persisted directed edge row from `work_item_relations`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredWorkRelation {
    /// Row identifier.
    pub id: i64,
    /// Source work item thread identifier.
    pub from_thread_id: RoomId,
    /// Target work item thread identifier.
    pub to_thread_id: RoomId,
    /// Relation semantics.
    pub kind: RelationKind,
    /// Optional handoff or context note.
    pub note: Option<String>,
    /// Actor label that created the edge.
    pub created_by: String,
    /// Creation timestamp.
    pub created_at: Timestamp,
}

/// Immutable audit event row from `work_item_events`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredWorkEvent {
    /// Row identifier.
    pub id: i64,
    /// Owning work item thread identifier.
    pub thread_id: RoomId,
    /// Structured event kind.
    pub kind: WorkEventKind,
    /// Prior lifecycle stage, if applicable.
    pub from_status: Option<WorkStatus>,
    /// Resulting lifecycle stage, if applicable.
    pub to_status: Option<WorkStatus>,
    /// Actor kind.
    pub actor_kind: ActorKind,
    /// Optional actor identifier.
    pub actor_id: Option<String>,
    /// Optional human-readable reason.
    pub reason: Option<String>,
    /// Optional linked evidence row identifier.
    pub evidence_id: Option<i64>,
    /// Structured JSON payload.
    pub payload_json: String,
    /// Optional deduplication key.
    pub idempotency_key: Option<String>,
    /// Event timestamp.
    pub at: Timestamp,
}

/// Hydrated card-level snapshot of one work item with derived flags and proof summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkItemSnapshot {
    /// Core stored work item fields.
    pub item: StoredWorkItem,
    /// Derived non-stored flags (`needs_you`, `needs_decision`, `blocked`, `shipped_label`, `regression_found`).
    pub flags: DerivedFlags,
    /// Rollup proof summary counts.
    pub proof_summary: ProofSummary,
    /// Single `lead` assignment, if present.
    pub lead: Option<StoredWorkAssignment>,
    /// Helper assignments (`contributor`, `reviewer`, `approver`).
    pub helpers: Vec<StoredWorkAssignment>,
    /// Enriched incoming/outgoing relations.
    pub relations: Vec<RelationTarget>,
    /// Most recent status-changing event, if any.
    pub latest_status_event: Option<StoredWorkEvent>,
    /// Deterministic single-line status summary composed by `opensecond-core`.
    pub status_line: String,
    /// Whether release-build provenance tracking is enabled for this item's target repo(s).
    pub build_tracking_enabled: bool,
}

/// Finish-line child projection with topological dependencies and checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkItemChildSnapshot {
    /// Core stored child fields.
    pub item: StoredWorkItem,
    /// Lead assignment for this child.
    pub lead: Option<StoredWorkAssignment>,
    /// Optional handoff note from a sibling `depends_on` edge.
    pub handoff_note: Option<String>,
    /// Direct sibling thread identifiers this child depends on.
    pub depends_on_child_ids: Vec<RoomId>,
    /// Checks attached to this child.
    pub checks: Vec<StoredWorkCheck>,
    /// Evidence rows attached directly to this child.
    pub evidence: Vec<StoredWorkEvidence>,
}

/// Full detail projection for one work item including finish-line children, checks, evidence,
/// relations, and audit history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkItemDetailRecord {
    /// Card-level snapshot and derived flags.
    pub snapshot: WorkItemSnapshot,
    /// Direct children topologically ordered by sibling `depends_on` / `blocks` edges.
    pub children: Vec<WorkItemChildSnapshot>,
    /// All checks attached to this item.
    pub checks: Vec<StoredWorkCheck>,
    /// All evidence records attached to this item.
    pub evidence: Vec<StoredWorkEvidence>,
    /// Raw relation rows touching this item.
    pub relations: Vec<StoredWorkRelation>,
    /// Append-only audit events ordered chronologically.
    pub events: Vec<StoredWorkEvent>,
}

/// Query parameters for loading the board projection of a Space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkItemBoardQuery {
    /// Target Space identifier.
    pub space_id: SpaceId,
    /// Whether to include `Backlog` items in the response.
    pub include_backlog: bool,
    /// Lower timestamp bound for the `Done` column (older `Done` items increment `older_done_count`).
    pub done_since: Timestamp,
    /// Whether release-build tracking is enabled for items in this query.
    pub build_tracking_enabled: bool,
}

/// Grouped board query result containing strictly top-level `work_kind = 'issue'` rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkItemBoardData {
    /// Target Space identifier.
    pub space_id: SpaceId,
    /// Items pinned to the attention banner (`flags.needs_you == true`).
    pub needs_you: Vec<WorkItemSnapshot>,
    /// Untriaged backlog items (populated when `include_backlog` is true).
    pub backlog: Vec<WorkItemSnapshot>,
    /// `To do` column items.
    pub todo: Vec<WorkItemSnapshot>,
    /// `Working` column items.
    pub working: Vec<WorkItemSnapshot>,
    /// `In review` column items.
    pub in_review: Vec<WorkItemSnapshot>,
    /// Recent `Done` column items (`first_done_at >= done_since`).
    pub done: Vec<WorkItemSnapshot>,
    /// Count of top-level `issue` items in `Canceled`.
    pub canceled_count: u32,
    /// Count of top-level `issue` items in `Done` older than `done_since`.
    pub older_done_count: u32,
}

/// Input to create or insert a Definition-of-Done check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWorkCheck {
    /// Target work item thread identifier.
    pub thread_id: RoomId,
    /// Check kind.
    pub kind: CheckKind,
    /// Short human-readable label.
    pub label: String,
    /// Optional external target reference (for example `github:owner/repo#42`).
    pub target_ref: Option<String>,
    /// Whether this check gates `Done`.
    pub required: bool,
}

/// Patch input to update a check row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateWorkCheck {
    /// Optional new check status.
    pub status: Option<CheckStatus>,
    /// Optional updated `required` flag.
    pub required: Option<bool>,
    /// Optional evidence row supporting `CheckStatus::Passed`.
    pub evidence_id: Option<i64>,
    /// Mandatory non-blank reason when setting `CheckStatus::Waived`.
    pub waive_reason: Option<String>,
}

/// Input to insert or replace a role assignment on a work item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpsertAssignmentInput {
    /// Target work item thread identifier.
    pub thread_id: RoomId,
    /// Principal kind (`human` or `agent`).
    pub principal_kind: PrincipalKind,
    /// Agent identifier (required for `Agent`, forbidden for `Human`).
    pub agent_id: Option<AgentId>,
    /// Role held on the work item.
    pub role: AssignmentRole,
    /// Optional actor label recording who changed the assignment.
    pub assigned_by: Option<String>,
}

/// Input to record or update typed evidence for a work item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordEvidenceInput {
    /// Target work item thread identifier.
    pub thread_id: RoomId,
    /// Evidence kind.
    pub kind: EvidenceKind,
    /// Canonical URI identifying the external or internal proof object.
    pub external_uri: String,
    /// Optional external reference key (`github:owner/repo#42`).
    pub external_id: Option<String>,
    /// Optional commit SHA linked to the evidence.
    pub commit_sha: Option<String>,
    /// Observed state.
    pub state: EvidenceState,
    /// Trust provenance stamped by the caller (kernel/connector).
    pub trust_level: EvidenceTrustLevel,
    /// Source plugin or subsystem identifier.
    pub source_plugin: String,
    /// Structured JSON payload.
    pub payload_json: Value,
    /// Observation timestamp.
    pub observed_at: Timestamp,
    /// Optional idempotency key for the `evidence_recorded` audit event.
    pub idempotency_key: Option<String>,
    /// Whether verified evidence may automatically update checks and advance lifecycle stage.
    pub auto_advance: bool,
}

/// Outcome returned from [`super::WorkItemStore::record_evidence`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordEvidenceOutcome {
    /// Stored or existing evidence row.
    pub evidence: StoredWorkEvidence,
    /// True when the incoming observation was older than the existing record and ignored.
    pub stale_ignored: bool,
    /// True when a `CiSuite` head SHA move reset one or more `ci_green` checks back to `Pending`.
    pub ci_reset_on_sha_advance: bool,
    /// New lifecycle stage when the evidence triggered an automatic transition.
    pub transitioned_to: Option<WorkStatus>,
    /// Parent thread identifiers reconciled in the same transaction.
    pub reconciled_parents: Vec<RoomId>,
}

/// Input to create an unverified placeholder PR binding with pending `pr_merged` and `ci_green`
/// checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPrBindingInput {
    /// Target work item thread identifier.
    pub thread_id: RoomId,
    /// Repository slug (`owner/repo`).
    pub repo: String,
    /// Pull request number.
    pub number: u64,
    /// Optional canonical PR URI (defaults to `https://github.com/<repo>/pull/<number>`).
    pub external_uri: Option<String>,
    /// Actor recording the binding.
    pub actor: WorkActor,
}

/// Outcome returned from [`super::WorkItemStore::link_pr_binding`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPrBindingOutcome {
    /// Placeholder (or pre-existing verified) PR evidence row.
    pub evidence: StoredWorkEvidence,
    /// Pending (or pre-existing) `pr_merged` check row.
    pub pr_merged_check: StoredWorkCheck,
    /// Pending (or pre-existing) `ci_green` check row.
    pub ci_green_check: StoredWorkCheck,
}

/// Active PR binding returned for external reconciliation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivePrBinding {
    /// Bound work item thread identifier.
    pub thread_id: RoomId,
    /// Repository slug (`owner/repo`).
    pub repo: String,
    /// Pull request number.
    pub pr_number: u64,
    /// Last observed head commit SHA, if any.
    pub last_head_sha: Option<String>,
}

/// Input to insert a directed edge into `work_item_relations`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddRelationInput {
    /// Source work item thread identifier.
    pub from_thread_id: RoomId,
    /// Target work item thread identifier.
    pub to_thread_id: RoomId,
    /// Relation semantics.
    pub kind: RelationKind,
    /// Optional handoff or context note.
    pub note: Option<String>,
    /// Actor label creating the edge.
    pub created_by: String,
    /// Optional actor kind for `regression_linked` audit events.
    pub actor_kind: ActorKind,
    /// Optional actor identifier for `regression_linked` audit events.
    pub actor_id: Option<String>,
}

/// Input to append an immutable event to `work_item_events`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWorkEvent {
    /// Owning work item thread identifier.
    pub thread_id: RoomId,
    /// Event kind.
    pub kind: WorkEventKind,
    /// Prior stage, if applicable.
    pub from_status: Option<WorkStatus>,
    /// Resulting stage, if applicable.
    pub to_status: Option<WorkStatus>,
    /// Actor kind.
    pub actor_kind: ActorKind,
    /// Optional actor identifier.
    pub actor_id: Option<String>,
    /// Optional human-readable reason.
    pub reason: Option<String>,
    /// Optional linked evidence row identifier.
    pub evidence_id: Option<i64>,
    /// Structured JSON payload string (defaults to `"{}"`).
    pub payload_json: String,
    /// Optional deduplication key.
    pub idempotency_key: Option<String>,
    /// Event timestamp.
    pub at: Timestamp,
}

/// Input to transition a work item's canonical lifecycle stage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransitionStageInput {
    /// Target work item thread identifier.
    pub thread_id: RoomId,
    /// Requested target lifecycle stage.
    pub to: WorkStatus,
    /// Actor performing the transition.
    pub actor: WorkActor,
    /// Optional reason recorded in the audit event.
    pub reason: Option<String>,
    /// Whether the caller explicitly requests a 0-check manual close.
    pub manual_close: bool,
    /// Optional idempotency key for the audit event.
    pub idempotency_key: Option<String>,
}

/// Outcome returned from [`super::WorkItemStore::transition_stage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransitionStageOutcome {
    /// Updated stored work item.
    pub item: StoredWorkItem,
    /// Audit event appended for the transition.
    pub event: Option<StoredWorkEvent>,
    /// Parent thread identifiers reconciled in the same transaction.
    pub reconciled_parents: Vec<RoomId>,
}

/// Input to resolve a `task_done` or `status=done` request through the `DoD` gate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolveDoneInput {
    /// Target work item thread identifier.
    pub thread_id: RoomId,
    /// Actor requesting completion.
    pub actor: WorkActor,
    /// Whether the caller explicitly requested a 0-check manual close.
    pub manual_close: bool,
    /// Optional reason (required for agent-lead 0-check manual close).
    pub reason: Option<String>,
    /// Optional idempotency key for the audit event.
    pub idempotency_key: Option<String>,
}

/// Outcome returned from [`super::WorkItemStore::resolve_done`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveDoneOutcome {
    /// Item passed `DoD` (or authorized 0-check manual close) and transitioned to `Done`.
    Closed {
        /// Updated work item in `Done`.
        item: StoredWorkItem,
        /// Closure classification (`Verified` or `Manual`).
        closure_kind: ClosureKind,
        /// Audit event appended.
        event: Option<StoredWorkEvent>,
    },
    /// Required checks or children remain unmet; item landed in `InReview`.
    DemotedToInReview {
        /// Updated work item in `InReview`.
        item: StoredWorkItem,
        /// Whether the item was already in `InReview`.
        already_in_review: bool,
        /// Pending required check identifiers.
        pending_check_ids: Vec<i64>,
        /// Failed required check identifiers.
        failed_check_ids: Vec<i64>,
        /// Open required child thread identifiers.
        open_child_ids: Vec<i64>,
    },
}

/// Input to revert an unshipped `Done` work item back to `InReview`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertBeforeShipInput {
    /// Target work item thread identifier.
    pub thread_id: RoomId,
    /// Actor requesting the revert.
    pub actor: WorkActor,
    /// Optional revert reason.
    pub reason: Option<String>,
    /// Optional PR evidence URI to mark `Reverted` and flip its matching `pr_merged` check to `Failed`.
    pub reverted_pr_uri: Option<String>,
    /// Optional idempotency key for the audit event.
    pub idempotency_key: Option<String>,
}

/// Outcome returned from [`super::WorkItemStore::revert_before_ship`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertBeforeShipOutcome {
    /// Updated work item now in `InReview` with `first_done_at` intact.
    pub item: StoredWorkItem,
    /// Appended `reverted_before_ship` audit event.
    pub event: Option<StoredWorkEvent>,
    /// Evidence row marked `Reverted`, when one matched.
    pub reverted_evidence_id: Option<i64>,
}

/// Input for explicit human-owner acceptance of a work item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerAcceptInput {
    /// Target work item thread identifier.
    pub thread_id: RoomId,
    /// Authenticated actor (must be a verified human owner).
    pub actor: WorkActor,
    /// Optional acceptance note.
    pub note: Option<String>,
}

/// Outcome returned from [`super::WorkItemStore::owner_accept`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerAcceptOutcome {
    /// Inserted or updated `VerifiedHuman` approval evidence.
    pub evidence: StoredWorkEvidence,
    /// Satisfied `owner_accepted` check row.
    pub check: StoredWorkCheck,
    /// Updated work item (auto-advanced to `Done` if `DoD` became satisfied).
    pub item: StoredWorkItem,
    /// Appended `owner_accepted` audit event.
    pub event: Option<StoredWorkEvent>,
}
