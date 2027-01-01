//! Transactional delegation engine persistence (`thread_delegation_groups`, `thread_work`,
//! `rooms`, `room_links(kind='depends_on')`, `messages`, `message_blocks`, and
//! `execution_budget_reservations`).
//!
//! Every mutating operation executes inside `begin_write(&self.conn)` (`BEGIN IMMEDIATE`):
//! - Acyclicity over BOTH `parent_thread_id` and `room_links(kind='depends_on')`.
//! - Direct active child cap (`<= 12`) and subtree active Thread cap (`<= 24`) by `root_thread_id`.
//! - Bijective `thread_work` assignee writes via [`crate::tasks::apply_assignee_to_active_model`].
//! - Two-phase outbox rollup fan-in (`rollup_claimed_at` -> `rollup_message_id` -> `rollup_wake_acked_at`).
//! - Per-child `OnEachTerminal` idempotency (`child_rollup_notified_at`).
//! - Dependency failure propagation (`cancel_dependents` / `block_dependents`) and reverse-topological
//!   `CancelMode::Cascade` withdrawing open approvals on `(thread_id, old_fence)` and refunding holds.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::agents::AgentId;
use opensecond_core::delegation::{
    CancelMode, DelegationGraphNode, DelegationRefusal, DelegationState, DependencyFailurePolicy,
    DependsOnEdge, ReservationState, RollupPolicy, check_acyclicity, check_budget_headroom,
    check_fanout_limits, check_thread_assign_acyclicity, check_transition,
    collect_transitive_dependents, reverse_topological_descendants,
};
use opensecond_core::scope::{AgentMode, LanePolicy, ScopeLifetime, ScopeRole};
use opensecond_core::task::{Status, ThreadAssignee};
use opensecond_core::work_item::{
    ActorKind, ClosureKind, DodOutcome, RelationKind, WorkActor, WorkEventKind, WorkKind,
    WorkStatus, evaluate_dod, resolve_first_done_at,
};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    DatabaseTransaction, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, QuerySelect,
};
use serde_json::json;

use crate::budget_ledger::{
    ReservationKind, period_month, release_for_threads_in_txn, sum_active_child_delegation_holds,
};
use crate::entity::{
    approval_request, configured_agent, execution_budget_reservation, message, message_block, room,
    room_link, room_thread, scope_agent, thread_delegation_group, thread_work,
};
use crate::tasks::{apply_assignee_to_active_model, next_task_id};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// Link kind stored in `room_links` for delegation dependencies.
pub const DEPENDS_ON_LINK_KIND: &str = "depends_on";
/// Message block discriminator stored in `message_blocks.kind` for delegation rollups.
pub const DELEGATION_GROUP_BLOCK_KIND: &str = "delegation_group";
/// Approval withdrawal reason written on failure/cancel fence bumps.
const WITHDRAWN_REASON: &str = "thread_reassigned_or_canceled";

/// One child specification inside [`CreateDelegationBatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDelegationChild {
    /// Child Thread title.
    pub title: String,
    /// Brief instructions for the child Thread.
    pub brief: String,
    /// Assigned Agent id.
    pub assignee_agent_id: AgentId,
    /// Zero-based sibling indices in this batch that this child depends on.
    pub depends_on_indices: Vec<usize>,
    /// Optional allocated USD execution budget in cents.
    pub budget_allocated_cents: Option<u64>,
    /// Whether this child joins as an isolated `thread_guest`.
    pub guest: bool,
    /// Optional runtime kind (`"chat_turn"`, `"guarded_worker"`, `"coding_runner"`, etc.).
    pub runtime_kind: Option<String>,
}

/// Parameters for [`DelegationStore::create_delegation_batch`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors independent persisted delegation options (fail_fast, suspend_parent, allow_reentry, is_human_caller)"
)]
pub struct CreateDelegationBatch {
    /// Unique delegation group identifier.
    pub group_id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: RoomId,
    /// Agent initiating the delegation.
    pub delegated_by_agent_id: AgentId,
    /// Rollup delivery policy.
    pub rollup_policy: RollupPolicy,
    /// Policy for transitive dependents when an upstream sibling fails or cancels.
    pub dependency_failure_policy: DependencyFailurePolicy,
    /// Whether first sibling failure cancels remaining non-terminal siblings.
    pub fail_fast: bool,
    /// Optional concise group title.
    pub summary_title: Option<String>,
    /// Whether to transition parent from current active state into `WaitingChildren`.
    pub suspend_parent: bool,
    /// Human-only flag bypassing non-reentry checks.
    pub allow_reentry: bool,
    /// Whether the caller is a human owner HTTP request (never an Agent MCP call).
    pub is_human_caller: bool,
    /// Child specifications (`1..=6`).
    pub children: Vec<NewDelegationChild>,
    /// Pre-generated unique reservation ids (one per child; used when child allocates budget).
    pub hold_ids: Vec<String>,
}

/// Persisted child row returned after batch creation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedDelegationChild {
    /// Zero-based batch index.
    pub index: usize,
    /// Created bounded Thread room id.
    pub thread_id: RoomId,
    /// Paired legacy task id.
    pub task_id: i64,
    /// Child title.
    pub title: String,
    /// Assigned Agent id.
    pub assignee_agent_id: AgentId,
    /// Initial state (`Queued`).
    pub state: DelegationState,
    /// Delegation nesting depth.
    pub depth: u8,
    /// Root bounded Thread room id.
    pub root_thread_id: RoomId,
    /// Fence token (`1`).
    pub fence_token: u64,
    /// Optional allocated USD budget cents.
    pub budget_allocated_cents: Option<u64>,
    /// Resolved upstream `depends_on` Thread room ids.
    pub depends_on_thread_ids: Vec<RoomId>,
    /// Optional runtime kind.
    pub runtime_kind: Option<String>,
}

/// Result of [`DelegationStore::create_delegation_batch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedDelegationBatch {
    /// Group id.
    pub group_id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: RoomId,
    /// Root bounded Thread room id.
    pub root_thread_id: RoomId,
    /// Parent delegation state after batch creation.
    pub parent_state: DelegationState,
    /// Total reserved delegation holds in USD cents.
    pub total_reserved_cents: u64,
    /// Created children in batch index order.
    pub children: Vec<CreatedDelegationChild>,
}

/// Stored metadata for one delegation group header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredDelegationGroup {
    /// Group id.
    pub id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: RoomId,
    /// Delegating Agent id.
    pub delegated_by_agent_id: AgentId,
    /// Rollup policy.
    pub rollup_policy: RollupPolicy,
    /// Dependency failure policy.
    pub dependency_failure_policy: DependencyFailurePolicy,
    /// Fail-fast toggle.
    pub fail_fast: bool,
    /// Expected child count.
    pub expected_count: usize,
    /// Optional title.
    pub summary_title: Option<String>,
    /// Total reserved budget hold cents.
    pub total_reserved_cents: u64,
    /// Phase-1 CAS claim timestamp.
    pub rollup_claimed_at: Option<Timestamp>,
    /// Inserted rollup message id.
    pub rollup_message_id: Option<i64>,
    /// Phase-2 wake acknowledgement timestamp.
    pub rollup_wake_acked_at: Option<Timestamp>,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Closure timestamp.
    pub closed_at: Option<Timestamp>,
}

/// Terminal child breakdown counts stored in rollup payloads/events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupTerminalCounts {
    /// Total children in group.
    pub total: usize,
    /// Completed count.
    pub completed: usize,
    /// Failed count.
    pub failed: usize,
    /// Canceled count.
    pub canceled: usize,
}

/// A Phase-1 rollup claim ready for Phase-2 parent wake dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimedRollupWake {
    /// Group id.
    pub group_id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: RoomId,
    /// Inserted rollup `messages.id`.
    pub rollup_message_id: i64,
    /// Terminal counts at rollup time.
    pub terminal_counts: GroupTerminalCounts,
    /// Whether this wake belongs to an `on_all_siblings_terminal` group claim (vs. `on_each_terminal`).
    pub is_group_rollup: bool,
}

/// Details for one Thread transitioned into `Canceled` or `Failed` (requiring async revocation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevokedThreadRecord {
    /// Affected Thread room id.
    pub thread_id: RoomId,
    /// Prior fence token before bump.
    pub old_fence: u64,
    /// New fence token after bump.
    pub new_fence: u64,
    /// Open approval requests withdrawn atomically.
    pub withdrawn_approvals: u64,
    /// Reserved USD cents refunded atomically.
    pub refunded_cents: u64,
    /// Assigned Agent id, when assigned to an Agent.
    pub assignee_agent_id: Option<AgentId>,
}

/// Outcome of [`DelegationStore::transition_state`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransitionResult {
    /// Target Thread room id.
    pub thread_id: RoomId,
    /// Previous state.
    pub previous_state: DelegationState,
    /// New state.
    pub new_state: DelegationState,
    /// Parent Thread room id, when present.
    pub parent_thread_id: Option<RoomId>,
    /// Revoked record for `thread_id` itself when it moved to `Failed` or `Canceled`.
    pub self_revoked: Option<RevokedThreadRecord>,
    /// Refunded cents on `thread_id` when it reached `Completed`.
    pub refunded_cents: u64,
    /// Dependents or fail-fast siblings automatically canceled inside the same transaction.
    pub propagated_canceled: Vec<RevokedThreadRecord>,
    /// Dependents moved to `Blocked` under `block_dependents`.
    pub propagated_blocked: Vec<RoomId>,
    /// Optional Phase-1 group rollup claimed by this transition.
    pub rollup_claimed: Option<ClaimedRollupWake>,
    /// Optional `on_each_terminal` single-child notification emitted by this transition.
    pub each_terminal_notified: Option<ClaimedRollupWake>,
}

/// Outcome of [`DelegationStore::claim_thread_slot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaimSlotOutcome {
    /// Slot claimed; Thread transitioned to `Running`.
    Claimed {
        /// Thread room id.
        thread_id: RoomId,
        /// Assigned Agent id.
        agent_id: AgentId,
        /// Parent Thread wakeup acked by claiming this slot.
        acked_groups: Vec<String>,
    },
    /// Thread is not runnable right now (wrong state, unmet dependency, disabled, or at cap).
    Deferred {
        /// Short machine-readable reason.
        reason: &'static str,
    },
}

/// Claimed runnable Thread returned by [`DelegationStore::try_claim_next_queued`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimedThread {
    /// Thread room id.
    pub thread_id: RoomId,
    /// Assigned Agent id.
    pub agent_id: AgentId,
    /// Parent Thread wakeup group ids acked when transitioning to `Running`.
    pub acked_groups: Vec<String>,
}

/// Result of [`DelegationStore::cancel_delegation`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CancelDelegationDbResult {
    /// Every canceled Thread (ordered leaves/dependents first, target last).
    pub canceled: Vec<RevokedThreadRecord>,
    /// External `Queued` dependents moved to `Blocked` under `block_dependents`.
    pub blocked_dependents: Vec<RoomId>,
    /// Any parent group rollups newly claimed by this cancellation.
    pub rollups_claimed: Vec<ClaimedRollupWake>,
}

/// Result of [`DelegationStore::sweep_recovery`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoverySweepData {
    /// Unclaimed terminal groups newly claimed in Phase 1.
    pub newly_claimed_rollups: Vec<ClaimedRollupWake>,
    /// `on_each_terminal` children newly notified.
    pub newly_notified_children: Vec<ClaimedRollupWake>,
    /// All groups with `rollup_message_id IS NOT NULL AND rollup_wake_acked_at IS NULL` needing wake.
    pub unacked_wakes: Vec<ClaimedRollupWake>,
}

/// Persisted delegation metadata attached to a bounded Thread (`thread_read`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadDelegationMeta {
    /// Thread room id.
    pub thread_id: RoomId,
    /// Root bounded Thread room id.
    pub root_thread_id: Option<RoomId>,
    /// Parent bounded Thread room id.
    pub parent_thread_id: Option<RoomId>,
    /// Assigned Agent id, if any.
    pub assignee_agent_id: Option<AgentId>,
    /// Delegating Agent id, if any.
    pub delegated_by_agent_id: Option<AgentId>,
    /// Nesting depth (`0..=4`).
    pub delegation_depth: u8,
    /// Explicit 8-state delegation state, if set.
    pub delegation_state: Option<DelegationState>,
    /// Fan-out group id, if created by `thread_delegate`.
    pub fanout_group_id: Option<String>,
    /// Rollup policy.
    pub rollup_policy: RollupPolicy,
    /// Optional allocated USD cents.
    pub budget_allocated_cents: Option<u64>,
    /// Accumulated USD cents spent.
    pub budget_spent_cents: u64,
    /// Monotonic fence token.
    pub fence_token: u64,
}

/// Stored child summary row for a delegation group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredGroupChild {
    /// Thread room id.
    pub thread_id: RoomId,
    /// Title.
    pub title: String,
    /// Assigned Agent id.
    pub assignee_agent_id: Option<AgentId>,
    /// Current state.
    pub state: DelegationState,
    /// Delegation depth.
    pub depth: u8,
    /// Fence token.
    pub fence_token: u64,
    /// Optional budget allocation.
    pub budget_allocated_cents: Option<u64>,
    /// Accumulated spend.
    pub budget_spent_cents: u64,
}

/// Errors returned by [`DelegationStore`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DelegationDbError {
    /// Target room does not exist.
    #[error("thread-{0} not found")]
    NotFound(i64),
    /// Target room is not a bounded Thread with `thread_work`.
    #[error("room {0} is not a bounded work thread")]
    NotBounded(i64),
    /// Referenced Agent does not exist.
    #[error("agent '{0}' not found")]
    AgentNotFound(String),
    /// Pure delegation rule refusal.
    #[error(transparent)]
    Refused(#[from] DelegationRefusal),
    /// Underlying database error.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sea_orm::DbErr> for DelegationDbError {
    fn from(err: sea_orm::DbErr) -> Self {
        Self::Db(DbError::Query(err))
    }
}

/// Transactional store for the 8-state delegation engine.
#[derive(Clone, Debug)]
pub struct DelegationStore {
    conn: DatabaseConnection,
}

impl DelegationStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Creates a delegation group, child Threads, `room_links(kind='depends_on')`, optional
    /// `delegation_hold` rows, and optional parent `WaitingChildren` transition in one atomic
    /// `BEGIN IMMEDIATE` transaction.
    ///
    /// # Errors
    ///
    /// [`DelegationDbError`] when limits, acyclicity, budget headroom, or DB constraints fail.
    #[expect(
        clippy::too_many_lines,
        reason = "single atomic BEGIN IMMEDIATE transaction guaranteeing all delegation invariants"
    )]
    pub async fn create_delegation_batch(
        &self,
        params: CreateDelegationBatch,
        now: Timestamp,
    ) -> Result<CreatedDelegationBatch, DelegationDbError> {
        let txn = begin_write(&self.conn).await?;

        let parent_room = room::Entity::find_by_id(params.parent_thread_id.get())
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .ok_or(DelegationDbError::NotFound(params.parent_thread_id.get()))?;
        if parent_room.kind != ScopeLifetime::Bounded.as_str() {
            return Err(DelegationDbError::NotBounded(parent_room.id));
        }
        let parent_tw = thread_work::Entity::find_by_id(parent_room.id)
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .ok_or(DelegationDbError::NotBounded(parent_room.id))?;

        let root_thread_id = RoomId::new(parent_tw.root_thread_id.unwrap_or(parent_room.id));
        let parent_depth = u8::try_from(parent_tw.delegation_depth).unwrap_or(0);

        let all_work = thread_work::Entity::find()
            .all(&txn)
            .await
            .map_err(DbError::Query)?;
        let all_depends = load_depends_on_edges(&txn).await?;

        let existing_direct_active = all_work
            .iter()
            .filter(|tw| tw.parent_thread_id == Some(parent_room.id) && is_row_active(tw))
            .count();
        let existing_subtree_active = all_work
            .iter()
            .filter(|tw| {
                let tw_root = tw.root_thread_id.unwrap_or(tw.room_id);
                (tw_root == root_thread_id.get() || tw.room_id == root_thread_id.get())
                    && is_row_active(tw)
            })
            .count();

        let child_depth = check_fanout_limits(
            parent_depth,
            existing_direct_active,
            existing_subtree_active,
            params.children.len(),
        )?;

        let graph_nodes = build_graph_nodes(&all_work);
        let child_assignees: Vec<AgentId> = params
            .children
            .iter()
            .map(|c| c.assignee_agent_id.clone())
            .collect();
        let child_depends_on: Vec<Vec<usize>> = params
            .children
            .iter()
            .map(|c| c.depends_on_indices.clone())
            .collect();
        check_acyclicity(
            params.parent_thread_id,
            &child_assignees,
            &child_depends_on,
            &graph_nodes,
            &all_depends,
            params.allow_reentry,
            params.is_human_caller,
        )?;

        // Check parent budget headroom against requested child allocations.
        let total_reserved_cents = params
            .children
            .iter()
            .filter_map(|c| c.budget_allocated_cents)
            .fold(0u64, u64::saturating_add);
        if total_reserved_cents > 0 {
            let parent_alloc = parent_tw
                .budget_allocated_cents
                .and_then(|v| u64::try_from(v).ok());
            let parent_spent = u64::try_from(parent_tw.budget_spent_cents).unwrap_or(0);
            let sibling_holds =
                sum_active_child_delegation_holds(&txn, params.parent_thread_id).await?;
            check_budget_headroom(
                parent_alloc,
                parent_spent,
                sibling_holds,
                total_reserved_cents,
                "parent_thread",
            )?;
        }

        // Validate every target agent exists.
        for child in &params.children {
            let exists = configured_agent::Entity::find_by_id(child.assignee_agent_id.as_str())
                .one(&txn)
                .await
                .map_err(DbError::Query)?
                .is_some();
            if !exists {
                return Err(DelegationDbError::AgentNotFound(
                    child.assignee_agent_id.as_str().to_owned(),
                ));
            }
        }

        // Validate parent transition if suspending.
        let current_parent_state = parent_tw
            .delegation_state
            .as_deref()
            .and_then(DelegationState::parse)
            .unwrap_or(DelegationState::Running);
        let next_parent_state = if params.suspend_parent {
            if current_parent_state != DelegationState::WaitingChildren {
                check_transition(current_parent_state, DelegationState::WaitingChildren)?;
            }
            DelegationState::WaitingChildren
        } else {
            current_parent_state
        };

        let ts = millis(now);
        let month = period_month(now);

        // Insert delegation group header.
        thread_delegation_group::ActiveModel {
            id: Set(params.group_id.clone()),
            parent_thread_id: Set(parent_room.id),
            delegated_by_agent_id: Set(params.delegated_by_agent_id.as_str().to_owned()),
            rollup_policy: Set(params.rollup_policy.as_str().to_owned()),
            dependency_failure_policy: Set(params.dependency_failure_policy.as_str().to_owned()),
            fail_fast: Set(params.fail_fast),
            expected_count: Set(i32::try_from(params.children.len()).unwrap_or(i32::MAX)),
            summary_title: Set(params.summary_title),
            total_reserved_cents: Set(to_i64_saturating(total_reserved_cents)),
            rollup_claimed_at: Set(None),
            rollup_message_id: Set(None),
            rollup_wake_acked_at: Set(None),
            created_at: Set(ts),
            closed_at: Set(None),
        }
        .insert(&txn)
        .await
        .map_err(DbError::Query)?;

        // Create child rooms, thread_work rows, scope_agents rows, and delegation_hold rows.
        let mut child_room_ids: Vec<RoomId> = Vec::with_capacity(params.children.len());
        let mut child_task_ids: Vec<i64> = Vec::with_capacity(params.children.len());
        for (idx, child) in params.children.iter().enumerate() {
            let task_id = next_task_id(&txn).await?;
            let inserted_room = room::ActiveModel {
                name: Set(child.title.trim().to_owned()),
                created_at: Set(ts),
                project_id: Set(parent_room.project_id),
                parent: Set(Some(parent_room.id)),
                task: Set(Some(task_id.get())),
                anchor: Set(None),
                archived_at: Set(None),
                space_id: Set(parent_room.space_id),
                visibility: Set(parent_room.visibility.clone()),
                kind: Set(ScopeLifetime::Bounded.as_str().to_owned()),
                ..Default::default()
            }
            .insert(&txn)
            .await
            .map_err(DbError::Query)?;
            let child_room_id = RoomId::new(inserted_room.id);

            let assignee = ThreadAssignee::Agent(child.assignee_agent_id.clone());
            let mut work = thread_work::ActiveModel {
                room_id: Set(child_room_id.get()),
                task_id: Set(task_id.get()),
                body: Set((!child.brief.trim().is_empty()).then(|| child.brief.clone())),
                status: Set(Status::Todo.as_str().to_owned()),
                priority: Set(3),
                updated: Set(ts),
                parent_thread_id: Set(Some(parent_room.id)),
                origin_room: Set(Some(parent_room.id)),
                delegated_by_agent_id: Set(Some(params.delegated_by_agent_id.as_str().to_owned())),
                root_thread_id: Set(Some(root_thread_id.get())),
                delegation_depth: Set(i32::from(child_depth)),
                delegation_state: Set(Some(DelegationState::Queued.as_str().to_owned())),
                fanout_group_id: Set(Some(params.group_id.clone())),
                rollup_policy: Set(params.rollup_policy.as_str().to_owned()),
                budget_allocated_cents: Set(child.budget_allocated_cents.map(to_i64_saturating)),
                budget_spent_cents: Set(0),
                fence_token: Set(1),
                work_status: Set(Some(WorkStatus::Todo.as_str().to_owned())),
                first_done_at: Set(None),
                child_required: Set(true),
                work_kind: Set(WorkKind::Subtask.as_str().to_owned()),
                closure_kind: Set(None),
                ..Default::default()
            };
            apply_assignee_to_active_model(&mut work, &assignee);
            work.insert(&txn).await.map_err(DbError::Query)?;
            room_thread::ActiveModel {
                room_id: Set(child_room_id.get()),
                assignee_kind: Set(assignee.kind_str().to_owned()),
                assignee_agent_id: Set(assignee.agent_id().map(|a| a.as_str().to_owned())),
                fence_token: Set(1),
                settled_at: Set(None),
                delegated_by_agent_id: Set(Some(params.delegated_by_agent_id.as_str().to_owned())),
                root_thread_id: Set(Some(root_thread_id.get())),
                delegation_depth: Set(i32::from(child_depth)),
                delegation_state: Set(Some(DelegationState::Queued.as_str().to_owned())),
                fanout_group_id: Set(Some(params.group_id.clone())),
                rollup_policy: Set(params.rollup_policy.as_str().to_owned()),
                child_rollup_notified_at: Set(None),
                budget_allocated_cents: Set(child.budget_allocated_cents.map(to_i64_saturating)),
                budget_spent_cents: Set(0),
                updated_at: Set(ts),
            }
            .insert(&txn)
            .await
            .map_err(DbError::Query)?;
            let _ = Box::pin(crate::work_items::sync_lead_assignment_in_tx(
                &txn,
                child_room_id,
                &assignee,
                Some("assistant"),
                now,
            ))
            .await?;
            let _ = Box::pin(crate::work_items::append_event_in_tx(
                &txn,
                &crate::work_items::NewWorkEvent {
                    thread_id: child_room_id,
                    kind: WorkEventKind::Created,
                    from_status: None,
                    to_status: Some(WorkStatus::Todo),
                    actor_kind: ActorKind::Agent,
                    actor_id: Some(params.delegated_by_agent_id.as_str().to_owned()),
                    reason: None,
                    evidence_id: None,
                    payload_json: "{}".to_owned(),
                    idempotency_key: None,
                    at: now,
                },
            ))
            .await?;

            let role = if child.guest {
                ScopeRole::ThreadGuest
            } else {
                ScopeRole::Member
            };
            upsert_scope_agent(&txn, child_room_id, &child.assignee_agent_id, role, ts).await?;

            if let Some(alloc) = child.budget_allocated_cents.filter(|&a| a > 0) {
                let hold_id = params
                    .hold_ids
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| format!("hold-{}-{}", params.group_id, idx));
                execution_budget_reservation::ActiveModel {
                    id: Set(hold_id),
                    agent_id: Set(child.assignee_agent_id.as_str().to_owned()),
                    thread_id: Set(Some(child_room_id.get())),
                    run_id: Set(None),
                    kind: Set(ReservationKind::DelegationHold.as_str().to_owned()),
                    period_month: Set(month.clone()),
                    reserved_cents: Set(to_i64_saturating(alloc)),
                    settled_cents: Set(0),
                    state: Set(ReservationState::Reserved.as_str().to_owned()),
                    fence_token: Set(1),
                    created_at: Set(ts),
                    updated_at: Set(ts),
                }
                .insert(&txn)
                .await
                .map_err(DbError::Query)?;
            }

            child_room_ids.push(child_room_id);
            child_task_ids.push(task_id.get());
        }

        // Insert dependency edges strictly into existing room_links (kind = 'depends_on').
        let mut created_children = Vec::with_capacity(params.children.len());
        for (idx, child) in params.children.iter().enumerate() {
            let from_room = child_room_ids[idx];
            let mut dep_rooms = Vec::with_capacity(child.depends_on_indices.len());
            for &dep_idx in &child.depends_on_indices {
                let to_room = child_room_ids[dep_idx];
                room_link::ActiveModel {
                    from_room_id: Set(from_room.get()),
                    to_room_id: Set(to_room.get()),
                    kind: Set(DEPENDS_ON_LINK_KIND.to_owned()),
                    note: Set(Some(format!("delegation group {}", params.group_id))),
                    created_at: Set(ts),
                    created_by: Set("assistant".to_owned()),
                    ..Default::default()
                }
                .insert(&txn)
                .await
                .map_err(DbError::Query)?;
                crate::entity::work_item_relation::ActiveModel {
                    from_thread_id: Set(from_room.get()),
                    to_thread_id: Set(to_room.get()),
                    kind: Set(RelationKind::DependsOn.as_str().to_owned()),
                    note: Set(Some(format!("delegation group {}", params.group_id))),
                    created_by: Set("assistant".to_owned()),
                    created_at_ms: Set(ts),
                    ..Default::default()
                }
                .insert(&txn)
                .await
                .map_err(DbError::Query)?;
                dep_rooms.push(to_room);
            }
            created_children.push(CreatedDelegationChild {
                index: idx,
                thread_id: from_room,
                task_id: child_task_ids[idx],
                title: child.title.trim().to_owned(),
                assignee_agent_id: child.assignee_agent_id.clone(),
                state: DelegationState::Queued,
                depth: child_depth,
                root_thread_id,
                fence_token: 1,
                budget_allocated_cents: child.budget_allocated_cents,
                depends_on_thread_ids: dep_rooms,
                runtime_kind: child.runtime_kind.clone(),
            });
        }

        // Update parent root_thread_id and optionally transition into WaitingChildren.
        let mut parent_active = parent_tw.into_active_model();
        parent_active.root_thread_id = Set(Some(root_thread_id.get()));
        if params.suspend_parent {
            parent_active.delegation_state =
                Set(Some(DelegationState::WaitingChildren.as_str().to_owned()));
        }
        parent_active.updated = Set(ts);
        parent_active.update(&txn).await.map_err(DbError::Query)?;

        txn.commit().await.map_err(DbError::Query)?;
        Ok(CreatedDelegationBatch {
            group_id: params.group_id,
            parent_thread_id: params.parent_thread_id,
            root_thread_id,
            parent_state: next_parent_state,
            total_reserved_cents,
            children: created_children,
        })
    }

    /// Enforces DAG acyclicity over BOTH `parent_thread_id` and `room_links(kind='depends_on')`
    /// when reassigning `thread_id` to `target_agent_id`.
    ///
    /// # Errors
    ///
    /// [`DelegationDbError::Refused`] with `DelegationCycle` when reassignment creates a cycle.
    pub async fn check_assign_acyclicity(
        &self,
        thread_id: RoomId,
        target_agent_id: &AgentId,
    ) -> Result<(), DelegationDbError> {
        let all_rt = room_thread::Entity::find()
            .all(&self.conn)
            .await
            .map_err(DbError::Query)?;
        let bounded_rooms: BTreeMap<i64, Option<i64>> = room::Entity::find()
            .select_only()
            .columns([room::Column::Id, room::Column::Parent])
            .filter(
                sea_orm::Condition::any()
                    .add(room::Column::Kind.eq(ScopeLifetime::Bounded.as_str()))
                    .add(room::Column::Task.is_not_null()),
            )
            .into_tuple::<(i64, Option<i64>)>()
            .all(&self.conn)
            .await
            .map_err(DbError::Query)?
            .into_iter()
            .collect();
        let all_depends = load_depends_on_edges(&self.conn).await?;
        let nodes: Vec<DelegationGraphNode> = all_rt
            .iter()
            .map(|rt| {
                let parent_thread_id = bounded_rooms
                    .get(&rt.room_id)
                    .copied()
                    .flatten()
                    .filter(|pid| bounded_rooms.contains_key(pid))
                    .map(RoomId::new);
                DelegationGraphNode {
                    thread_id: RoomId::new(rt.room_id),
                    parent_thread_id,
                    assignee_agent_id: rt
                        .assignee_agent_id
                        .as_deref()
                        .and_then(|s| AgentId::parse(s).ok()),
                    state: rt
                        .delegation_state
                        .as_deref()
                        .and_then(DelegationState::parse)
                        .unwrap_or(DelegationState::Queued),
                }
            })
            .collect();
        check_thread_assign_acyclicity(thread_id, target_agent_id, &nodes, &all_depends)?;
        Ok(())
    }

    /// Counts how many bounded Threads currently hold a concurrency slot for `agent_id`.
    ///
    /// Under the Slot Release Law, ONLY `delegation_state = 'running'` counts.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn running_count_for_agent(&self, agent_id: &AgentId) -> Result<usize, DbError> {
        let rows: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::RoomId)
            .filter(thread_work::Column::AssigneeAgentId.eq(agent_id.as_str()))
            .filter(thread_work::Column::DelegationState.eq(DelegationState::Running.as_str()))
            .into_tuple()
            .all(&self.conn)
            .await?;
        Ok(rows.len())
    }

    /// Attempts to claim a `Running` concurrency slot for `thread_id`.
    ///
    /// Defers cleanly if the Agent is disabled, already at `max_concurrent_threads`, or any
    /// upstream `room_links(kind='depends_on')` target has not yet reached `Completed`.
    /// Automatically stamps `rollup_wake_acked_at` on any unacked rollup groups owned by `thread_id`.
    ///
    /// # Errors
    ///
    /// [`DelegationDbError`].
    pub async fn claim_thread_slot(
        &self,
        thread_id: RoomId,
        now: Timestamp,
    ) -> Result<ClaimSlotOutcome, DelegationDbError> {
        let txn = begin_write(&self.conn).await?;
        let outcome = try_claim_slot_in_txn(&txn, thread_id, now).await?;
        txn.commit().await.map_err(DbError::Query)?;
        Ok(outcome)
    }

    /// Claims a `Running` slot for the oldest runnable `Queued` Thread assigned to `agent_id`.
    ///
    /// # Errors
    ///
    /// [`DelegationDbError`].
    pub async fn try_claim_next_queued(
        &self,
        agent_id: &AgentId,
        now: Timestamp,
    ) -> Result<Option<ClaimedThread>, DelegationDbError> {
        let txn = begin_write(&self.conn).await?;
        let candidates: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::RoomId)
            .filter(thread_work::Column::AssigneeAgentId.eq(agent_id.as_str()))
            .filter(thread_work::Column::DelegationState.eq(DelegationState::Queued.as_str()))
            .order_by_asc(thread_work::Column::Updated)
            .order_by_asc(thread_work::Column::RoomId)
            .into_tuple()
            .all(&txn)
            .await
            .map_err(DbError::Query)?;

        for rid in candidates {
            if let ClaimSlotOutcome::Claimed {
                thread_id,
                agent_id,
                acked_groups,
            } = try_claim_slot_in_txn(&txn, RoomId::new(rid), now).await?
            {
                txn.commit().await.map_err(DbError::Query)?;
                return Ok(Some(ClaimedThread {
                    thread_id,
                    agent_id,
                    acked_groups,
                }));
            }
        }
        txn.commit().await.map_err(DbError::Query)?;
        Ok(None)
    }

    /// Transitions `thread_id` to `next` inside `BEGIN IMMEDIATE`, executing:
    /// - budget hold release on terminal states,
    /// - fence bump + approval withdrawal + `I-DEL-6b` dependency failure propagation on `Failed | Canceled`,
    /// - `fail_fast` sibling cancellation when enabled on `Failed`,
    /// - idempotent `OnEachTerminal` child notification, and
    /// - atomic Phase-1 outbox claim (`rollup_claimed_at` + `rollup_message_id` + parent `WaitingChildren -> Queued`).
    ///
    /// # Errors
    ///
    /// [`DelegationDbError`].
    #[expect(
        clippy::too_many_lines,
        reason = "all terminal state side-effects execute atomically inside one BEGIN IMMEDIATE txn"
    )]
    pub async fn transition_state(
        &self,
        thread_id: RoomId,
        next: DelegationState,
        reason: Option<&str>,
        now: Timestamp,
    ) -> Result<TransitionResult, DelegationDbError> {
        let txn = begin_write(&self.conn).await?;
        let tw = thread_work::Entity::find_by_id(thread_id.get())
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .ok_or(DelegationDbError::NotFound(thread_id.get()))?;

        let previous = tw
            .delegation_state
            .as_deref()
            .and_then(DelegationState::parse)
            .unwrap_or(DelegationState::Queued);
        check_transition(previous, next)?;

        let ts = millis(now);
        let parent_thread_id = tw.parent_thread_id.map(RoomId::new);
        let fanout_group_id = tw.fanout_group_id.clone();

        let mut self_revoked = None;
        let mut refunded_cents = 0u64;
        let mut propagated_canceled = Vec::new();
        let mut propagated_blocked = Vec::new();

        let previous_work_status = tw
            .work_status
            .as_deref()
            .and_then(WorkStatus::parse)
            .unwrap_or_else(|| {
                let legacy = Status::parse(&tw.status).unwrap_or(Status::Todo);
                WorkStatus::from_legacy_status(legacy, false)
            });
        let previous_first_done = tw.first_done_at;
        let previous_done_at = tw.done_at;
        let mut active = tw.clone().into_active_model();
        active.delegation_state = Set(Some(next.as_str().to_owned()));
        active.updated = Set(ts);
        let mut logged_work_status = None;
        match next {
            DelegationState::Running => {
                active.status = Set(Status::Working.as_str().to_owned());
                active.work_status = Set(Some(WorkStatus::Working.as_str().to_owned()));
                if previous_work_status != WorkStatus::Working {
                    logged_work_status = Some((previous_work_status, WorkStatus::Working));
                }
            }
            DelegationState::WaitingApproval => {
                active.status = Set(Status::Waiting.as_str().to_owned());
                let keep = if previous_work_status == WorkStatus::InReview {
                    WorkStatus::InReview
                } else {
                    WorkStatus::Working
                };
                active.work_status = Set(Some(keep.as_str().to_owned()));
            }
            DelegationState::Completed => {
                let dod = Box::pin(evaluate_completed_child_dod_in_txn(&txn, thread_id)).await?;
                if matches!(dod, DodOutcome::SatisfiedVerified) {
                    active.work_status = Set(Some(WorkStatus::Done.as_str().to_owned()));
                    active.status = Set(Status::Done.as_str().to_owned());
                    active.closure_kind = Set(Some(ClosureKind::Verified.as_str().to_owned()));
                    active.first_done_at = Set(resolve_first_done_at(
                        previous_first_done,
                        WorkStatus::Done,
                        ts,
                    ));
                    active.done_at = Set(previous_done_at.or(Some(ts)));
                    if previous_work_status != WorkStatus::Done {
                        logged_work_status = Some((previous_work_status, WorkStatus::Done));
                    }
                } else {
                    active.work_status = Set(Some(WorkStatus::InReview.as_str().to_owned()));
                    active.status = Set(WorkStatus::InReview
                        .legacy_status_for_dual_write(false, false)
                        .as_str()
                        .to_owned());
                    active.first_done_at = Set(previous_first_done);
                    active.done_at = Set(previous_done_at);
                    if previous_work_status != WorkStatus::InReview {
                        logged_work_status = Some((previous_work_status, WorkStatus::InReview));
                    }
                }
                if let Some(note) = reason.filter(|s| !s.trim().is_empty()) {
                    active.last_note = Set(Some(note.trim().to_owned()));
                }
            }
            DelegationState::Failed | DelegationState::Canceled => {
                active.status = Set(Status::Canceled.as_str().to_owned());
                active.work_status = Set(Some(WorkStatus::Canceled.as_str().to_owned()));
                active.first_done_at = Set(previous_first_done);
                active.done_at = Set(previous_done_at.or(Some(ts)));
                if previous_work_status != WorkStatus::Canceled {
                    logged_work_status = Some((previous_work_status, WorkStatus::Canceled));
                }
                if let Some(note) = reason.filter(|s| !s.trim().is_empty()) {
                    active.last_note = Set(Some(note.trim().to_owned()));
                }
            }
            DelegationState::Queued
            | DelegationState::WaitingChildren
            | DelegationState::Blocked => {}
        }
        active.update(&txn).await.map_err(DbError::Query)?;
        if let Some((from_ws, to_ws)) = logged_work_status {
            let _ = Box::pin(crate::work_items::append_event_in_tx(
                &txn,
                &crate::work_items::NewWorkEvent {
                    thread_id,
                    kind: WorkEventKind::StatusChanged,
                    from_status: Some(from_ws),
                    to_status: Some(to_ws),
                    actor_kind: ActorKind::Agent,
                    actor_id: tw.assignee_agent_id.clone(),
                    reason: reason
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    evidence_id: None,
                    payload_json: "{}".to_owned(),
                    idempotency_key: None,
                    at: now,
                },
            ))
            .await?;
        }
        if matches!(
            next,
            DelegationState::Completed | DelegationState::Failed | DelegationState::Canceled
        ) && let Some(parent_id) = parent_thread_id
        {
            Box::pin(crate::work_items::reconcile_parent_in_tx(
                &txn, parent_id, now, 0,
            ))
            .await
            .map_err(|e| DbError::Query(sea_orm::DbErr::Custom(e.to_string())))?;
        }

        if next == DelegationState::Completed {
            refunded_cents = release_for_threads_in_txn(&txn, &[thread_id], now).await?;
        } else if matches!(next, DelegationState::Failed | DelegationState::Canceled) {
            let rec = revoke_thread_in_txn(&txn, thread_id, now).await?;
            refunded_cents = rec.refunded_cents;
            self_revoked = Some(rec);

            let group_policy = match fanout_group_id.as_deref() {
                Some(gid) => thread_delegation_group::Entity::find_by_id(gid)
                    .one(&txn)
                    .await
                    .map_err(DbError::Query)?
                    .map_or_default(|g| {
                        (
                            DependencyFailurePolicy::parse(&g.dependency_failure_policy)
                                .unwrap_or_default(),
                            g.fail_fast,
                        )
                    }),
                None => (DependencyFailurePolicy::CancelDependents, false),
            };
            let (dep_canceled, dep_blocked) =
                propagate_dependency_failure_in_txn(&txn, thread_id, group_policy.0, now).await?;
            propagated_canceled.extend(dep_canceled);
            propagated_blocked.extend(dep_blocked);

            if group_policy.1
                && next == DelegationState::Failed
                && let Some(ref gid) = fanout_group_id
            {
                let siblings = thread_work::Entity::find()
                    .filter(thread_work::Column::FanoutGroupId.eq(gid.as_str()))
                    .all(&txn)
                    .await
                    .map_err(DbError::Query)?;
                for sib in siblings {
                    let sib_id = RoomId::new(sib.room_id);
                    if sib_id == thread_id {
                        continue;
                    }
                    let sib_state = sib
                        .delegation_state
                        .as_deref()
                        .and_then(DelegationState::parse)
                        .unwrap_or(DelegationState::Queued);
                    if sib_state.is_active() {
                        let rec =
                            cancel_single_in_txn(&txn, sib, "canceled by group fail_fast", now)
                                .await?;
                        propagated_canceled.push(rec);
                    }
                }
            }
        }

        // Check OnEachTerminal and OnAllSiblingsTerminal rollups atomically.
        let mut rollup_claimed = None;
        let mut each_terminal_notified = None;
        if next.is_terminal()
            && let Some(ref gid) = fanout_group_id
            && let Some(group) = thread_delegation_group::Entity::find_by_id(gid.as_str())
                .one(&txn)
                .await
                .map_err(DbError::Query)?
        {
            match RollupPolicy::parse(&group.rollup_policy).unwrap_or_default() {
                RollupPolicy::OnEachTerminal => {
                    each_terminal_notified =
                        maybe_notify_child_terminal_in_txn(&txn, &group, thread_id, now).await?;
                    // Also notify any newly auto-canceled dependents in the same group.
                    for rec in &propagated_canceled {
                        drop(
                            maybe_notify_child_terminal_in_txn(&txn, &group, rec.thread_id, now)
                                .await?,
                        );
                    }
                }
                RollupPolicy::OnAllSiblingsTerminal => {
                    rollup_claimed = maybe_claim_group_rollup_in_txn(&txn, &group, now).await?;
                }
                RollupPolicy::Manual => {}
            }
        }

        txn.commit().await.map_err(DbError::Query)?;
        Ok(TransitionResult {
            thread_id,
            previous_state: previous,
            new_state: next,
            parent_thread_id,
            self_revoked,
            refunded_cents,
            propagated_canceled,
            propagated_blocked,
            rollup_claimed,
            each_terminal_notified,
        })
    }

    /// Posts a structured escalation event message into `parent_thread_id` (used for
    /// `block_dependents`).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn post_event_message(
        &self,
        room_id: RoomId,
        author_agent_id: Option<&AgentId>,
        text: &str,
        now: Timestamp,
    ) -> Result<i64, DbError> {
        let inserted = message::ActiveModel {
            room_id: Set(room_id.get()),
            author: Set(message::Author::Event),
            text: Set(text.to_owned()),
            created_at: Set(millis(now)),
            author_agent_id: Set(author_agent_id.map(|a| a.as_str().to_owned())),
            hop: Set(0),
            ..Default::default()
        }
        .insert(&self.conn)
        .await?;
        Ok(inserted.id)
    }

    /// Phase-2 acknowledgement: stamps `rollup_wake_acked_at` once the parent turn is dispatched
    /// or claims its slot.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn ack_rollup_wake(&self, group_id: &str, now: Timestamp) -> Result<bool, DbError> {
        let res = thread_delegation_group::Entity::update_many()
            .col_expr(
                thread_delegation_group::Column::RollupWakeAckedAt,
                Expr::value(millis(now)),
            )
            .filter(thread_delegation_group::Column::Id.eq(group_id))
            .filter(thread_delegation_group::Column::RollupMessageId.is_not_null())
            .filter(thread_delegation_group::Column::RollupWakeAckedAt.is_null())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected == 1)
    }

    /// Crash-recovery sweep handling BOTH:
    /// - unclaimed terminal `on_all_siblings_terminal` groups (`rollup_claimed_at IS NULL`),
    /// - unnotified terminal `on_each_terminal` children (`child_rollup_notified_at IS NULL`), and
    /// - unacked Phase-2 wakes (`rollup_message_id IS NOT NULL AND rollup_wake_acked_at IS NULL`).
    ///
    /// # Errors
    ///
    /// [`DelegationDbError`].
    pub async fn sweep_recovery(
        &self,
        now: Timestamp,
    ) -> Result<RecoverySweepData, DelegationDbError> {
        let txn = begin_write(&self.conn).await?;
        let mut out = RecoverySweepData::default();

        // Phase A: unclaimed on_all_siblings_terminal groups with 0 active children.
        let unclaimed = thread_delegation_group::Entity::find()
            .filter(thread_delegation_group::Column::RollupClaimedAt.is_null())
            .filter(
                thread_delegation_group::Column::RollupPolicy
                    .eq(RollupPolicy::OnAllSiblingsTerminal.as_str()),
            )
            .order_by_asc(thread_delegation_group::Column::CreatedAt)
            .all(&txn)
            .await
            .map_err(DbError::Query)?;
        for group in unclaimed {
            if let Some(wake) = maybe_claim_group_rollup_in_txn(&txn, &group, now).await? {
                out.newly_claimed_rollups.push(wake);
            }
        }

        // Phase B: unnotified terminal children in on_each_terminal groups.
        let each_groups = thread_delegation_group::Entity::find()
            .filter(
                thread_delegation_group::Column::RollupPolicy
                    .eq(RollupPolicy::OnEachTerminal.as_str()),
            )
            .order_by_asc(thread_delegation_group::Column::CreatedAt)
            .all(&txn)
            .await
            .map_err(DbError::Query)?;
        for group in each_groups {
            let children = thread_work::Entity::find()
                .filter(thread_work::Column::FanoutGroupId.eq(group.id.as_str()))
                .filter(thread_work::Column::ChildRollupNotifiedAt.is_null())
                .order_by_asc(thread_work::Column::RoomId)
                .all(&txn)
                .await
                .map_err(DbError::Query)?;
            for child in children {
                let state = child
                    .delegation_state
                    .as_deref()
                    .and_then(DelegationState::parse)
                    .unwrap_or(DelegationState::Queued);
                if state.is_terminal()
                    && let Some(wake) = maybe_notify_child_terminal_in_txn(
                        &txn,
                        &group,
                        RoomId::new(child.room_id),
                        now,
                    )
                    .await?
                {
                    out.newly_notified_children.push(wake);
                }
            }
        }

        // Phase C: all groups with rollup_message_id IS NOT NULL AND rollup_wake_acked_at IS NULL.
        let unacked = thread_delegation_group::Entity::find()
            .filter(thread_delegation_group::Column::RollupMessageId.is_not_null())
            .filter(thread_delegation_group::Column::RollupWakeAckedAt.is_null())
            .order_by_asc(thread_delegation_group::Column::CreatedAt)
            .all(&txn)
            .await
            .map_err(DbError::Query)?;
        for group in unacked {
            let parent_id = RoomId::new(group.parent_thread_id);
            ensure_parent_queued_if_waiting(&txn, parent_id, now).await?;
            let counts = group_terminal_counts(&txn, &group.id).await?;
            if let Some(msg_id) = group.rollup_message_id {
                out.unacked_wakes.push(ClaimedRollupWake {
                    group_id: group.id,
                    parent_thread_id: parent_id,
                    rollup_message_id: msg_id,
                    terminal_counts: counts,
                    is_group_rollup: true,
                });
            }
        }

        txn.commit().await.map_err(DbError::Query)?;
        Ok(out)
    }

    /// Cancels `target_thread_id` (`Single` or reverse-topological `Cascade`), bumping fences,
    /// withdrawing open approvals on `(thread_id, old_fence)`, releasing budget holds, and
    /// propagating `I-DEL-6b` to any external `Queued` dependents.
    ///
    /// # Errors
    ///
    /// [`DelegationDbError`].
    pub async fn cancel_delegation(
        &self,
        target_thread_id: RoomId,
        mode: CancelMode,
        now: Timestamp,
    ) -> Result<CancelDelegationDbResult, DelegationDbError> {
        let txn = begin_write(&self.conn).await?;
        let target_exists = thread_work::Entity::find_by_id(target_thread_id.get())
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .is_some();
        if !target_exists {
            return Err(DelegationDbError::NotFound(target_thread_id.get()));
        }

        let all_work = thread_work::Entity::find()
            .all(&txn)
            .await
            .map_err(DbError::Query)?;
        let all_depends = load_depends_on_edges(&txn).await?;

        let order = match mode {
            CancelMode::Single => vec![target_thread_id],
            CancelMode::Cascade => {
                let parent_edges: Vec<(RoomId, RoomId)> = all_work
                    .iter()
                    .filter_map(|tw| {
                        tw.parent_thread_id
                            .map(|p| (RoomId::new(p), RoomId::new(tw.room_id)))
                    })
                    .collect();
                reverse_topological_descendants(target_thread_id, &parent_edges, &all_depends)
            }
        };

        let mut canceled = Vec::new();
        let mut touched_groups = BTreeSet::new();
        for rid in &order {
            let Some(tw) = thread_work::Entity::find_by_id(rid.get())
                .one(&txn)
                .await
                .map_err(DbError::Query)?
            else {
                continue;
            };
            let state = tw
                .delegation_state
                .as_deref()
                .and_then(DelegationState::parse)
                .unwrap_or(DelegationState::Queued);
            if state.is_terminal() {
                continue;
            }
            if let Some(ref gid) = tw.fanout_group_id {
                touched_groups.insert(gid.clone());
            }
            let rec = cancel_single_in_txn(&txn, tw, "delegation canceled", now).await?;
            canceled.push(rec);
        }

        let mut blocked_dependents = Vec::new();
        if mode == CancelMode::Single && !canceled.is_empty() {
            let policy = match thread_work::Entity::find_by_id(target_thread_id.get())
                .one(&txn)
                .await
                .map_err(DbError::Query)?
                .and_then(|tw| tw.fanout_group_id)
            {
                Some(gid) => thread_delegation_group::Entity::find_by_id(&gid)
                    .one(&txn)
                    .await
                    .map_err(DbError::Query)?
                    .and_then(|g| DependencyFailurePolicy::parse(&g.dependency_failure_policy))
                    .unwrap_or_default(),
                None => DependencyFailurePolicy::CancelDependents,
            };
            let (dep_canceled, dep_blocked) =
                propagate_dependency_failure_in_txn(&txn, target_thread_id, policy, now).await?;
            canceled.extend(dep_canceled);
            blocked_dependents.extend(dep_blocked);
        }

        let mut rollups_claimed = Vec::new();
        for gid in touched_groups {
            if let Some(group) = thread_delegation_group::Entity::find_by_id(&gid)
                .one(&txn)
                .await
                .map_err(DbError::Query)?
                && RollupPolicy::parse(&group.rollup_policy).unwrap_or_default()
                    == RollupPolicy::OnAllSiblingsTerminal
                && let Some(wake) = maybe_claim_group_rollup_in_txn(&txn, &group, now).await?
            {
                rollups_claimed.push(wake);
            }
        }

        txn.commit().await.map_err(DbError::Query)?;
        Ok(CancelDelegationDbResult {
            canceled,
            blocked_dependents,
            rollups_claimed,
        })
    }

    /// Reads one delegation group header and its child summary rows.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn get_group(
        &self,
        group_id: &str,
    ) -> Result<Option<(StoredDelegationGroup, Vec<StoredGroupChild>)>, DbError> {
        let Some(row) = thread_delegation_group::Entity::find_by_id(group_id)
            .one(&self.conn)
            .await?
        else {
            return Ok(None);
        };
        let group = group_from_row(row)?;
        let children = load_group_children(&self.conn, &group.id).await?;
        Ok(Some((group, children)))
    }

    /// Lists all delegation groups created under `parent_thread_id` with their children.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn list_groups_for_parent(
        &self,
        parent_thread_id: RoomId,
    ) -> Result<Vec<(StoredDelegationGroup, Vec<StoredGroupChild>)>, DbError> {
        let rows = thread_delegation_group::Entity::find()
            .filter(thread_delegation_group::Column::ParentThreadId.eq(parent_thread_id.get()))
            .order_by_asc(thread_delegation_group::Column::CreatedAt)
            .all(&self.conn)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let group = group_from_row(row)?;
            let children = load_group_children(&self.conn, &group.id).await?;
            out.push((group, children));
        }
        Ok(out)
    }

    /// Persists optional budget allocation and rollup policy overrides on a newly opened Thread.
    ///
    /// # Errors
    ///
    /// [`DbError`] when updating fails.
    pub async fn configure_thread_delegation(
        &self,
        room_id: RoomId,
        budget_allocated_cents: Option<u64>,
        rollup_policy: Option<RollupPolicy>,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let Some(tw) = thread_work::Entity::find_by_id(room_id.get())
            .one(&self.conn)
            .await?
        else {
            return Ok(());
        };
        let mut active = tw.into_active_model();
        if let Some(budget) = budget_allocated_cents {
            active.budget_allocated_cents = Set(Some(to_i64_saturating(budget)));
        }
        if let Some(policy) = rollup_policy {
            active.rollup_policy = Set(policy.as_str().to_owned());
        }
        active.updated = Set(millis(now));
        active.update(&self.conn).await?;
        Ok(())
    }

    /// Reads delegation metadata for a single bounded Thread room.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn get_thread_delegation_meta(
        &self,
        thread_id: RoomId,
    ) -> Result<Option<ThreadDelegationMeta>, DbError> {
        let Some(tw) = thread_work::Entity::find_by_id(thread_id.get())
            .one(&self.conn)
            .await?
        else {
            return Ok(None);
        };
        let assignee_agent_id = tw
            .assignee_agent_id
            .as_deref()
            .and_then(|s| AgentId::parse(s).ok());
        let delegated_by_agent_id = tw
            .delegated_by_agent_id
            .as_deref()
            .and_then(|s| AgentId::parse(s).ok());
        Ok(Some(ThreadDelegationMeta {
            thread_id: RoomId::new(tw.room_id),
            root_thread_id: tw.root_thread_id.map(RoomId::new),
            parent_thread_id: tw.parent_thread_id.map(RoomId::new),
            assignee_agent_id,
            delegated_by_agent_id,
            delegation_depth: u8::try_from(tw.delegation_depth).unwrap_or(0),
            delegation_state: tw
                .delegation_state
                .as_deref()
                .and_then(DelegationState::parse),
            fanout_group_id: tw.fanout_group_id,
            rollup_policy: RollupPolicy::parse(&tw.rollup_policy).unwrap_or_default(),
            budget_allocated_cents: tw
                .budget_allocated_cents
                .and_then(|v| u64::try_from(v).ok()),
            budget_spent_cents: u64::try_from(tw.budget_spent_cents).unwrap_or(0),
            fence_token: u64::try_from(tw.fence_token).unwrap_or(1),
        }))
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "atomic slot cap check, depends_on completion check, state transition, and rollup wake ack"
)]
async fn try_claim_slot_in_txn(
    txn: &DatabaseTransaction,
    thread_id: RoomId,
    now: Timestamp,
) -> Result<ClaimSlotOutcome, DelegationDbError> {
    let Some(tw) = thread_work::Entity::find_by_id(thread_id.get())
        .one(txn)
        .await
        .map_err(DbError::Query)?
    else {
        return Err(DelegationDbError::NotFound(thread_id.get()));
    };
    let state = tw
        .delegation_state
        .as_deref()
        .and_then(DelegationState::parse)
        .unwrap_or(DelegationState::Queued);
    if state != DelegationState::Queued {
        return Ok(ClaimSlotOutcome::Deferred {
            reason: "not_queued",
        });
    }
    let Some(agent_str) = tw.assignee_agent_id.clone() else {
        return Ok(ClaimSlotOutcome::Deferred {
            reason: "no_agent_assignee",
        });
    };
    let agent = configured_agent::Entity::find_by_id(&agent_str)
        .one(txn)
        .await
        .map_err(DbError::Query)?
        .ok_or_else(|| DelegationDbError::AgentNotFound(agent_str.clone()))?;
    if !agent.enabled {
        return Ok(ClaimSlotOutcome::Deferred {
            reason: "agent_disabled",
        });
    }

    // Slot Release Law: ONLY delegation_state = 'running' consumes a slot.
    let running_count = thread_work::Entity::find()
        .select_only()
        .column(thread_work::Column::RoomId)
        .filter(thread_work::Column::AssigneeAgentId.eq(&agent_str))
        .filter(thread_work::Column::DelegationState.eq(DelegationState::Running.as_str()))
        .into_tuple::<i64>()
        .all(txn)
        .await
        .map_err(DbError::Query)?
        .len();
    let cap = usize::try_from(agent.max_concurrent_threads.max(1)).unwrap_or(1);
    if running_count >= cap {
        return Ok(ClaimSlotOutcome::Deferred {
            reason: "agent_at_concurrency_cap",
        });
    }

    // Verify all upstream room_links(kind='depends_on') targets have Completed.
    let deps: Vec<i64> = room_link::Entity::find()
        .select_only()
        .column(room_link::Column::ToRoomId)
        .filter(room_link::Column::FromRoomId.eq(thread_id.get()))
        .filter(room_link::Column::Kind.eq(DEPENDS_ON_LINK_KIND))
        .into_tuple()
        .all(txn)
        .await
        .map_err(DbError::Query)?;
    if !deps.is_empty() {
        let dep_rows = thread_work::Entity::find()
            .filter(thread_work::Column::RoomId.is_in(deps.clone()))
            .all(txn)
            .await
            .map_err(DbError::Query)?;
        let all_done = dep_rows.len() == deps.len()
            && dep_rows.iter().all(|row| {
                row.delegation_state.as_deref() == Some(DelegationState::Completed.as_str())
            });
        if !all_done {
            return Ok(ClaimSlotOutcome::Deferred {
                reason: "upstream_dependency_incomplete",
            });
        }
    }

    check_transition(state, DelegationState::Running)?;
    let ts = millis(now);
    let mut active = tw.into_active_model();
    active.delegation_state = Set(Some(DelegationState::Running.as_str().to_owned()));
    active.status = Set(Status::Working.as_str().to_owned());
    active.updated = Set(ts);
    active.update(txn).await.map_err(DbError::Query)?;

    // Phase-2 ack: parent claiming its slot acknowledges any unacked rollup wakes targeting it.
    let unacked_ids: Vec<String> = thread_delegation_group::Entity::find()
        .select_only()
        .column(thread_delegation_group::Column::Id)
        .filter(thread_delegation_group::Column::ParentThreadId.eq(thread_id.get()))
        .filter(thread_delegation_group::Column::RollupMessageId.is_not_null())
        .filter(thread_delegation_group::Column::RollupWakeAckedAt.is_null())
        .into_tuple()
        .all(txn)
        .await
        .map_err(DbError::Query)?;
    if !unacked_ids.is_empty() {
        thread_delegation_group::Entity::update_many()
            .col_expr(
                thread_delegation_group::Column::RollupWakeAckedAt,
                Expr::value(ts),
            )
            .filter(thread_delegation_group::Column::Id.is_in(unacked_ids.clone()))
            .exec(txn)
            .await
            .map_err(DbError::Query)?;
    }

    let agent_id = AgentId::parse(&agent_str).map_err(|_| DbError::CorruptValue {
        column: "thread_work.assignee_agent_id",
        value: agent_str,
    })?;
    Ok(ClaimSlotOutcome::Claimed {
        thread_id,
        agent_id,
        acked_groups: unacked_ids,
    })
}

async fn cancel_single_in_txn(
    txn: &DatabaseTransaction,
    tw: thread_work::Model,
    reason: &str,
    now: Timestamp,
) -> Result<RevokedThreadRecord, DbError> {
    let tid = RoomId::new(tw.room_id);
    let ts = millis(now);
    let preserved_first_done = tw.first_done_at;
    let preserved_done_at = tw.done_at;
    let from_ws = tw
        .work_status
        .as_deref()
        .and_then(WorkStatus::parse)
        .unwrap_or_else(|| {
            let legacy = Status::parse(&tw.status).unwrap_or(Status::Todo);
            WorkStatus::from_legacy_status(legacy, false)
        });
    let mut active = tw.into_active_model();
    active.delegation_state = Set(Some(DelegationState::Canceled.as_str().to_owned()));
    active.status = Set(Status::Canceled.as_str().to_owned());
    active.work_status = Set(Some(WorkStatus::Canceled.as_str().to_owned()));
    active.first_done_at = Set(preserved_first_done);
    active.done_at = Set(preserved_done_at.or(Some(ts)));
    active.last_note = Set(Some(reason.to_owned()));
    active.updated = Set(ts);
    active.update(txn).await?;
    if from_ws != WorkStatus::Canceled {
        let _ = Box::pin(crate::work_items::append_event_in_tx(
            txn,
            &crate::work_items::NewWorkEvent {
                thread_id: tid,
                kind: WorkEventKind::StatusChanged,
                from_status: Some(from_ws),
                to_status: Some(WorkStatus::Canceled),
                actor_kind: ActorKind::System,
                actor_id: Some("delegation".to_owned()),
                reason: Some(reason.to_owned()),
                evidence_id: None,
                payload_json: "{}".to_owned(),
                idempotency_key: None,
                at: now,
            },
        ))
        .await?;
    }
    revoke_thread_in_txn(txn, tid, now).await
}

async fn evaluate_completed_child_dod_in_txn(
    txn: &DatabaseTransaction,
    thread_id: RoomId,
) -> Result<DodOutcome, DbError> {
    let checks_rows = crate::entity::work_item_check::Entity::find()
        .filter(crate::entity::work_item_check::Column::ThreadId.eq(thread_id.get()))
        .all(txn)
        .await?;
    let ev_rows = crate::entity::work_item_evidence::Entity::find()
        .filter(crate::entity::work_item_evidence::Column::ThreadId.eq(thread_id.get()))
        .all(txn)
        .await?;
    let trust_map: std::collections::HashMap<i64, opensecond_core::work_item::EvidenceTrustLevel> =
        ev_rows
            .iter()
            .filter_map(|e| {
                opensecond_core::work_item::EvidenceTrustLevel::parse(&e.trust_level)
                    .map(|t| (e.id, t))
            })
            .collect();
    let domain_checks: Vec<opensecond_core::work_item::WorkCheck> = checks_rows
        .into_iter()
        .filter_map(|c| {
            Some(opensecond_core::work_item::WorkCheck {
                id: c.id,
                kind: opensecond_core::work_item::CheckKind::parse(&c.kind)?,
                label: c.label,
                target_ref: c.target_ref,
                required: c.required,
                status: opensecond_core::work_item::CheckStatus::parse(&c.status)?,
                satisfied_by_evidence_id: c.satisfied_by_evidence_id,
                satisfied_trust_level: c
                    .satisfied_by_evidence_id
                    .and_then(|id| trust_map.get(&id).copied()),
                satisfied_by_actor_kind: c
                    .satisfied_by_actor_kind
                    .as_deref()
                    .and_then(ActorKind::parse),
                waive_reason: c.waive_reason,
            })
        })
        .collect();
    let child_rows = thread_work::Entity::find()
        .filter(thread_work::Column::ParentThreadId.eq(thread_id.get()))
        .filter(thread_work::Column::Kind.is_null())
        .all(txn)
        .await?;
    let domain_children: Vec<opensecond_core::work_item::ChildWorkItem> = child_rows
        .into_iter()
        .map(|c| {
            let stage = c
                .work_status
                .as_deref()
                .and_then(WorkStatus::parse)
                .unwrap_or_else(|| {
                    let legacy = Status::parse(&c.status).unwrap_or(Status::Todo);
                    WorkStatus::from_legacy_status(legacy, false)
                });
            opensecond_core::work_item::ChildWorkItem {
                thread_id: c.room_id,
                key: format!("{}{}", opensecond_core::task::wire::KEY_PREFIX, c.task_id),
                title: String::new(),
                stage,
                required: c.child_required,
                depends_on_child_ids: Vec::new(),
            }
        })
        .collect();
    Ok(evaluate_dod(
        &domain_checks,
        &domain_children,
        &WorkActor::system(),
        false,
    ))
}

async fn revoke_thread_in_txn(
    txn: &DatabaseTransaction,
    thread_id: RoomId,
    now: Timestamp,
) -> Result<RevokedThreadRecord, DbError> {
    let tw = thread_work::Entity::find_by_id(thread_id.get())
        .one(txn)
        .await?
        .ok_or_else(|| DbError::CorruptValue {
            column: "thread_work.room_id",
            value: thread_id.get().to_string(),
        })?;
    let old_fence = u64::try_from(tw.fence_token).unwrap_or(1);
    let new_fence_i64 = tw.fence_token.saturating_add(1);
    let new_fence = u64::try_from(new_fence_i64).unwrap_or(old_fence.saturating_add(1));
    let assignee_agent_id = tw
        .assignee_agent_id
        .as_deref()
        .and_then(|s| AgentId::parse(s).ok());
    let ts = millis(now);

    let mut active = tw.into_active_model();
    active.fence_token = Set(new_fence_i64);
    active.updated = Set(ts);
    active.update(txn).await?;
    drop(
        txn.execute_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Sqlite,
            "UPDATE room_threads SET fence_token = ?, updated_at = ? WHERE room_id = ?",
            vec![new_fence_i64.into(), ts.into(), thread_id.get().into()],
        ))
        .await,
    );

    let withdrawn = approval_request::Entity::update_many()
        .col_expr(approval_request::Column::State, Expr::value("withdrawn"))
        .col_expr(
            approval_request::Column::StateReason,
            Expr::value(WITHDRAWN_REASON),
        )
        .col_expr(approval_request::Column::ClosedAt, Expr::value(ts))
        .filter(approval_request::Column::ThreadId.eq(thread_id.get()))
        .filter(
            approval_request::Column::FenceToken.eq(i64::try_from(old_fence).unwrap_or(i64::MAX)),
        )
        .filter(approval_request::Column::State.is_in(["pending", "approved"]))
        .exec(txn)
        .await?;

    let refunded_cents = release_for_threads_in_txn(txn, &[thread_id], now).await?;
    Ok(RevokedThreadRecord {
        thread_id,
        old_fence,
        new_fence,
        withdrawn_approvals: withdrawn.rows_affected,
        refunded_cents,
        assignee_agent_id,
    })
}

async fn propagate_dependency_failure_in_txn(
    txn: &DatabaseTransaction,
    failed_root: RoomId,
    policy: DependencyFailurePolicy,
    now: Timestamp,
) -> Result<(Vec<RevokedThreadRecord>, Vec<RoomId>), DbError> {
    let all_depends = load_depends_on_edges(txn).await?;
    let dependents = collect_transitive_dependents(failed_root, &all_depends);
    let mut canceled = Vec::new();
    let mut blocked = Vec::new();
    let ts = millis(now);

    for dep_id in dependents {
        let Some(dep_tw) = thread_work::Entity::find_by_id(dep_id.get())
            .one(txn)
            .await?
        else {
            continue;
        };
        let state = dep_tw
            .delegation_state
            .as_deref()
            .and_then(DelegationState::parse)
            .unwrap_or(DelegationState::Queued);
        if state != DelegationState::Queued {
            continue;
        }
        match policy {
            DependencyFailurePolicy::CancelDependents => {
                let rec =
                    cancel_single_in_txn(txn, dep_tw, "upstream_dependency_failed", now).await?;
                canceled.push(rec);
            }
            DependencyFailurePolicy::BlockDependents => {
                let mut active = dep_tw.into_active_model();
                active.delegation_state = Set(Some(DelegationState::Blocked.as_str().to_owned()));
                active.last_note = Set(Some("upstream_dependency_failed".to_owned()));
                active.updated = Set(ts);
                active.update(txn).await?;
                blocked.push(dep_id);
            }
        }
    }
    Ok((canceled, blocked))
}

async fn maybe_notify_child_terminal_in_txn(
    txn: &DatabaseTransaction,
    group: &thread_delegation_group::Model,
    child_id: RoomId,
    now: Timestamp,
) -> Result<Option<ClaimedRollupWake>, DbError> {
    let ts = millis(now);
    let cas = thread_work::Entity::update_many()
        .col_expr(thread_work::Column::ChildRollupNotifiedAt, Expr::value(ts))
        .filter(thread_work::Column::RoomId.eq(child_id.get()))
        .filter(thread_work::Column::ChildRollupNotifiedAt.is_null())
        .exec(txn)
        .await?;
    if cas.rows_affected != 1 {
        return Ok(None);
    }
    let child_room = room::Entity::find_by_id(child_id.get()).one(txn).await?;
    let child_tw = thread_work::Entity::find_by_id(child_id.get())
        .one(txn)
        .await?;
    let title = child_room.as_ref().map_or("child", |r| r.name.as_str());
    let state = child_tw
        .as_ref()
        .and_then(|t| t.delegation_state.as_deref())
        .unwrap_or("completed");
    let parent_id = RoomId::new(group.parent_thread_id);
    let msg = message::ActiveModel {
        room_id: Set(parent_id.get()),
        author: Set(message::Author::Event),
        text: Set(format!(
            "Delegated child thread-{} ({title}) finished with state `{state}`.",
            child_id.get()
        )),
        created_at: Set(ts),
        author_agent_id: Set(Some(group.delegated_by_agent_id.clone())),
        hop: Set(0),
        ..Default::default()
    }
    .insert(txn)
    .await?;

    let counts = group_terminal_counts(txn, &group.id).await?;
    ensure_parent_queued_if_waiting(txn, parent_id, now).await?;
    Ok(Some(ClaimedRollupWake {
        group_id: group.id.clone(),
        parent_thread_id: parent_id,
        rollup_message_id: msg.id,
        terminal_counts: counts,
        is_group_rollup: false,
    }))
}

async fn maybe_claim_group_rollup_in_txn(
    txn: &DatabaseTransaction,
    group: &thread_delegation_group::Model,
    now: Timestamp,
) -> Result<Option<ClaimedRollupWake>, DbError> {
    if group.rollup_claimed_at.is_some() {
        return Ok(None);
    }
    let children = load_group_children(txn, &group.id).await?;
    if children.is_empty() || children.iter().any(|c| c.state.is_active()) {
        return Ok(None);
    }

    let ts = millis(now);
    let cas = thread_delegation_group::Entity::update_many()
        .col_expr(
            thread_delegation_group::Column::RollupClaimedAt,
            Expr::value(ts),
        )
        .filter(thread_delegation_group::Column::Id.eq(group.id.as_str()))
        .filter(thread_delegation_group::Column::RollupClaimedAt.is_null())
        .exec(txn)
        .await?;
    if cas.rows_affected != 1 {
        return Ok(None);
    }

    let mut counts = GroupTerminalCounts {
        total: children.len(),
        ..GroupTerminalCounts::default()
    };
    for c in &children {
        match c.state {
            DelegationState::Completed => counts.completed += 1,
            DelegationState::Failed => counts.failed += 1,
            DelegationState::Canceled => counts.canceled += 1,
            _ => {}
        }
    }

    let parent_id = RoomId::new(group.parent_thread_id);
    let summary_label = group.summary_title.as_deref().unwrap_or("Delegation group");
    let text = format!(
        "{summary_label} finished ({}/{} completed, {} failed, {} canceled).",
        counts.completed, counts.total, counts.failed, counts.canceled
    );
    let msg = message::ActiveModel {
        room_id: Set(parent_id.get()),
        author: Set(message::Author::Event),
        text: Set(text),
        created_at: Set(ts),
        author_agent_id: Set(Some(group.delegated_by_agent_id.clone())),
        hop: Set(0),
        ..Default::default()
    }
    .insert(txn)
    .await?;

    let block_payload = json!({
        "groupId": group.id,
        "parentThreadId": parent_id.get(),
        "summaryTitle": group.summary_title,
        "rollupPolicy": group.rollup_policy,
        "completed": counts.completed,
        "failed": counts.failed,
        "canceled": counts.canceled,
        "total": counts.total,
        "children": children.iter().map(|c| json!({
            "threadId": c.thread_id.get(),
            "title": c.title,
            "assigneeAgentId": c.assignee_agent_id.as_ref().map(AgentId::as_str),
            "state": c.state.as_str(),
            "depth": c.depth,
            "fenceToken": c.fence_token,
            "budgetAllocatedCents": c.budget_allocated_cents,
            "budgetSpentCents": c.budget_spent_cents,
        })).collect::<Vec<_>>(),
    });
    message_block::ActiveModel {
        message_id: Set(msg.id),
        position: Set(0),
        kind: Set(DELEGATION_GROUP_BLOCK_KIND.to_owned()),
        payload_json: Set(block_payload.to_string()),
        created_at: Set(ts),
        ..Default::default()
    }
    .insert(txn)
    .await?;

    // Leave rollup_wake_acked_at NULL for Phase-2 confirmation after dispatch!
    thread_delegation_group::Entity::update_many()
        .col_expr(
            thread_delegation_group::Column::RollupMessageId,
            Expr::value(msg.id),
        )
        .col_expr(thread_delegation_group::Column::ClosedAt, Expr::value(ts))
        .filter(thread_delegation_group::Column::Id.eq(group.id.as_str()))
        .exec(txn)
        .await?;

    ensure_parent_queued_if_waiting(txn, parent_id, now).await?;
    Ok(Some(ClaimedRollupWake {
        group_id: group.id.clone(),
        parent_thread_id: parent_id,
        rollup_message_id: msg.id,
        terminal_counts: counts,
        is_group_rollup: true,
    }))
}

async fn ensure_parent_queued_if_waiting(
    txn: &DatabaseTransaction,
    parent_id: RoomId,
    now: Timestamp,
) -> Result<(), DbError> {
    let Some(parent_tw) = thread_work::Entity::find_by_id(parent_id.get())
        .one(txn)
        .await?
    else {
        return Ok(());
    };
    if parent_tw.delegation_state.as_deref() == Some(DelegationState::WaitingChildren.as_str()) {
        let mut active = parent_tw.into_active_model();
        active.delegation_state = Set(Some(DelegationState::Queued.as_str().to_owned()));
        active.updated = Set(millis(now));
        active.update(txn).await?;
    }
    Ok(())
}

async fn group_terminal_counts(
    conn: &impl ConnectionTrait,
    group_id: &str,
) -> Result<GroupTerminalCounts, DbError> {
    let children = load_group_children(conn, group_id).await?;
    let mut counts = GroupTerminalCounts {
        total: children.len(),
        ..GroupTerminalCounts::default()
    };
    for c in children {
        match c.state {
            DelegationState::Completed => counts.completed += 1,
            DelegationState::Failed => counts.failed += 1,
            DelegationState::Canceled => counts.canceled += 1,
            _ => {}
        }
    }
    Ok(counts)
}

async fn load_group_children(
    conn: &impl ConnectionTrait,
    group_id: &str,
) -> Result<Vec<StoredGroupChild>, DbError> {
    let rows = thread_work::Entity::find()
        .filter(thread_work::Column::FanoutGroupId.eq(group_id))
        .order_by_asc(thread_work::Column::RoomId)
        .all(conn)
        .await?;
    let room_ids: Vec<i64> = rows.iter().map(|r| r.room_id).collect();
    let rooms: BTreeMap<i64, String> = if room_ids.is_empty() {
        BTreeMap::new()
    } else {
        room::Entity::find()
            .filter(room::Column::Id.is_in(room_ids))
            .all(conn)
            .await?
            .into_iter()
            .map(|r| (r.id, r.name))
            .collect()
    };
    Ok(rows
        .into_iter()
        .map(|tw| StoredGroupChild {
            thread_id: RoomId::new(tw.room_id),
            title: rooms.get(&tw.room_id).cloned().unwrap_or_default(),
            assignee_agent_id: tw
                .assignee_agent_id
                .as_deref()
                .and_then(|s| AgentId::parse(s).ok()),
            state: tw
                .delegation_state
                .as_deref()
                .and_then(DelegationState::parse)
                .unwrap_or(DelegationState::Queued),
            depth: u8::try_from(tw.delegation_depth).unwrap_or(0),
            fence_token: u64::try_from(tw.fence_token).unwrap_or(1),
            budget_allocated_cents: tw
                .budget_allocated_cents
                .and_then(|v| u64::try_from(v).ok()),
            budget_spent_cents: u64::try_from(tw.budget_spent_cents).unwrap_or(0),
        })
        .collect())
}

async fn load_depends_on_edges(conn: &impl ConnectionTrait) -> Result<Vec<DependsOnEdge>, DbError> {
    let rows = room_link::Entity::find()
        .filter(room_link::Column::Kind.eq(DEPENDS_ON_LINK_KIND))
        .all(conn)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| DependsOnEdge {
            dependent: RoomId::new(r.from_room_id),
            dependency: RoomId::new(r.to_room_id),
        })
        .collect())
}

async fn upsert_scope_agent(
    txn: &DatabaseTransaction,
    scope_id: RoomId,
    agent_id: &AgentId,
    role: ScopeRole,
    ts: i64,
) -> Result<(), DbError> {
    let existing = scope_agent::Entity::find_by_id((scope_id.get(), agent_id.as_str().to_owned()))
        .one(txn)
        .await?;
    if existing.is_none() {
        let cutoff = if role.is_guest() {
            message::Entity::find()
                .select_only()
                .column(message::Column::Id)
                .filter(message::Column::RoomId.eq(scope_id.get()))
                .order_by_desc(message::Column::Id)
                .into_tuple::<i64>()
                .one(txn)
                .await?
        } else {
            None
        };
        scope_agent::ActiveModel {
            scope_id: Set(scope_id.get()),
            agent: Set(agent_id.as_str().to_owned()),
            mode: Set(AgentMode::Mention.as_str().to_owned()),
            lane_policy: Set(LanePolicy::PerChannel.as_str().to_owned()),
            role: Set(role.as_str().to_owned()),
            added_by: Set(Some("assistant".to_owned())),
            added_at: Set(ts),
            share_past_messages: Set(!role.is_guest()),
            history_cutoff_message_id: Set(cutoff),
        }
        .insert(txn)
        .await?;
    }
    Ok(())
}

fn build_graph_nodes(rows: &[thread_work::Model]) -> Vec<DelegationGraphNode> {
    rows.iter()
        .map(|tw| DelegationGraphNode {
            thread_id: RoomId::new(tw.room_id),
            parent_thread_id: tw.parent_thread_id.map(RoomId::new),
            assignee_agent_id: tw
                .assignee_agent_id
                .as_deref()
                .and_then(|s| AgentId::parse(s).ok()),
            state: tw
                .delegation_state
                .as_deref()
                .and_then(DelegationState::parse)
                .unwrap_or(DelegationState::Queued),
        })
        .collect()
}

fn is_row_active(tw: &thread_work::Model) -> bool {
    if matches!(tw.status.as_str(), "done" | "canceled") {
        return false;
    }
    match tw
        .delegation_state
        .as_deref()
        .and_then(DelegationState::parse)
    {
        Some(state) => state.is_active(),
        None => true,
    }
}

fn group_from_row(row: thread_delegation_group::Model) -> Result<StoredDelegationGroup, DbError> {
    let delegated_by_agent_id =
        AgentId::parse(&row.delegated_by_agent_id).map_err(|_| DbError::CorruptValue {
            column: "thread_delegation_groups.delegated_by_agent_id",
            value: row.delegated_by_agent_id.clone(),
        })?;
    Ok(StoredDelegationGroup {
        id: row.id,
        parent_thread_id: RoomId::new(row.parent_thread_id),
        delegated_by_agent_id,
        rollup_policy: RollupPolicy::parse(&row.rollup_policy).unwrap_or_default(),
        dependency_failure_policy: DependencyFailurePolicy::parse(&row.dependency_failure_policy)
            .unwrap_or_default(),
        fail_fast: row.fail_fast,
        expected_count: usize::try_from(row.expected_count).unwrap_or(0),
        summary_title: row.summary_title,
        total_reserved_cents: u64::try_from(row.total_reserved_cents).unwrap_or(0),
        rollup_claimed_at: row.rollup_claimed_at.map(instant).transpose()?,
        rollup_message_id: row.rollup_message_id,
        rollup_wake_acked_at: row.rollup_wake_acked_at.map(instant).transpose()?,
        created_at: instant(row.created_at)?,
        closed_at: row.closed_at.map(instant).transpose()?,
    })
}

fn to_i64_saturating(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
