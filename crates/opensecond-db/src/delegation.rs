//! Transactional delegation engine persistence (`thread_delegation_groups`, `room_threads`,
//! `rooms`, `room_links(kind='depends_on')`, `messages`, `message_blocks`, and
//! `execution_budget_reservations`).
//!
//! Every mutating operation executes inside `begin_write(&self.conn)` (`BEGIN IMMEDIATE`):
//! - Acyclicity over BOTH bounded `rooms.parent` and `room_links(kind='depends_on')`.
//! - Direct active child cap (`<= 12`) and subtree active Thread cap (`<= 24`) by `root_thread_id`.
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
use opensecond_core::task::ThreadAssignee;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait,
    DatabaseConnection, DatabaseTransaction, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder,
    QuerySelect,
};
use serde_json::json;

use crate::budget_ledger::{
    ReservationKind, period_month, release_for_threads_in_txn, sum_active_child_delegation_holds,
};
use crate::entity::{
    approval_request, configured_agent, execution_budget_reservation, message, message_block, room,
    room_link, room_thread, scope_agent, thread_delegation_group,
};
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
    /// Paired legacy task id (`0` for Core task-free bounded threads).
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
    /// Target room is not a bounded Thread with `room_threads`.
    #[error("room {0} is not a bounded thread")]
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
        let parent_rt = room_thread::Entity::find_by_id(parent_room.id)
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .ok_or(DelegationDbError::NotBounded(parent_room.id))?;

        let root_thread_id = RoomId::new(parent_rt.root_thread_id.unwrap_or(parent_room.id));
        let parent_depth = u8::try_from(parent_rt.delegation_depth).unwrap_or(0);

        let all_rt = room_thread::Entity::find()
            .all(&txn)
            .await
            .map_err(DbError::Query)?;
        let bounded_rooms = load_bounded_parents(&txn).await?;
        let all_depends = load_depends_on_edges(&txn).await?;

        let existing_direct_active = all_rt
            .iter()
            .filter(|rt| {
                parent_bounded_thread_of(rt.room_id, &bounded_rooms)
                    == Some(params.parent_thread_id)
                    && is_row_active(rt)
            })
            .count();
        let existing_subtree_active = all_rt
            .iter()
            .filter(|rt| {
                let rt_root = rt.root_thread_id.unwrap_or(rt.room_id);
                (rt_root == root_thread_id.get() || rt.room_id == root_thread_id.get())
                    && is_row_active(rt)
            })
            .count();

        let child_depth = check_fanout_limits(
            parent_depth,
            existing_direct_active,
            existing_subtree_active,
            params.children.len(),
        )?;

        let graph_nodes = build_graph_nodes(&all_rt, &bounded_rooms);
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
            let parent_alloc = parent_rt
                .budget_allocated_cents
                .and_then(|v| u64::try_from(v).ok());
            let parent_spent = u64::try_from(parent_rt.budget_spent_cents).unwrap_or(0);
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
        let current_parent_state = parent_rt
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

        // Create child rooms, room_threads rows, scope_agents rows, and delegation_hold rows.
        let mut child_room_ids: Vec<RoomId> = Vec::with_capacity(params.children.len());
        for (idx, child) in params.children.iter().enumerate() {
            let inserted_room = room::ActiveModel {
                name: Set(child.title.trim().to_owned()),
                created_at: Set(ts),
                project_id: Set(parent_room.project_id),
                parent: Set(Some(parent_room.id)),
                task: Set(None),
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
                dep_rooms.push(to_room);
            }
            created_children.push(CreatedDelegationChild {
                index: idx,
                thread_id: from_room,
                task_id: 0,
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
        let mut parent_active = parent_rt.into_active_model();
        parent_active.root_thread_id = Set(Some(root_thread_id.get()));
        if params.suspend_parent {
            parent_active.delegation_state =
                Set(Some(DelegationState::WaitingChildren.as_str().to_owned()));
        }
        parent_active.updated_at = Set(ts);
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

    /// Enforces DAG acyclicity over BOTH bounded `rooms.parent` and `room_links(kind='depends_on')`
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
        let bounded_rooms = load_bounded_parents(&self.conn).await?;
        let all_depends = load_depends_on_edges(&self.conn).await?;
        let nodes = build_graph_nodes(&all_rt, &bounded_rooms);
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
        let rows: Vec<i64> = room_thread::Entity::find()
            .select_only()
            .column(room_thread::Column::RoomId)
            .filter(room_thread::Column::AssigneeAgentId.eq(agent_id.as_str()))
            .filter(room_thread::Column::DelegationState.eq(DelegationState::Running.as_str()))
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
        let candidates: Vec<i64> = room_thread::Entity::find()
            .select_only()
            .column(room_thread::Column::RoomId)
            .filter(room_thread::Column::AssigneeAgentId.eq(agent_id.as_str()))
            .filter(room_thread::Column::DelegationState.eq(DelegationState::Queued.as_str()))
            .order_by_asc(room_thread::Column::UpdatedAt)
            .order_by_asc(room_thread::Column::RoomId)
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
        _reason: Option<&str>,
        now: Timestamp,
    ) -> Result<TransitionResult, DelegationDbError> {
        let txn = begin_write(&self.conn).await?;
        let rt = room_thread::Entity::find_by_id(thread_id.get())
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .ok_or(DelegationDbError::NotFound(thread_id.get()))?;

        let previous = rt
            .delegation_state
            .as_deref()
            .and_then(DelegationState::parse)
            .unwrap_or(DelegationState::Queued);
        check_transition(previous, next)?;

        let ts = millis(now);
        let parent_thread_id = parent_bounded_thread_in_tx(&txn, thread_id).await?;
        let fanout_group_id = rt.fanout_group_id.clone();

        let mut self_revoked = None;
        let mut refunded_cents = 0u64;
        let mut propagated_canceled = Vec::new();
        let mut propagated_blocked = Vec::new();

        let previous_settled_at = rt.settled_at;
        let mut active = rt.into_active_model();
        active.delegation_state = Set(Some(next.as_str().to_owned()));
        active.updated_at = Set(ts);
        if matches!(
            next,
            DelegationState::Completed | DelegationState::Failed | DelegationState::Canceled
        ) {
            active.settled_at = Set(previous_settled_at.or(Some(ts)));
        }
        active.update(&txn).await.map_err(DbError::Query)?;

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
                let siblings = room_thread::Entity::find()
                    .filter(room_thread::Column::FanoutGroupId.eq(gid.as_str()))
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
                        let rec = cancel_single_in_txn(&txn, sib, now).await?;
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
            let children = room_thread::Entity::find()
                .filter(room_thread::Column::FanoutGroupId.eq(group.id.as_str()))
                .filter(room_thread::Column::ChildRollupNotifiedAt.is_null())
                .order_by_asc(room_thread::Column::RoomId)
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
        let target_exists = room_thread::Entity::find_by_id(target_thread_id.get())
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .is_some();
        if !target_exists {
            return Err(DelegationDbError::NotFound(target_thread_id.get()));
        }

        let all_rt = room_thread::Entity::find()
            .all(&txn)
            .await
            .map_err(DbError::Query)?;
        let bounded_rooms = load_bounded_parents(&txn).await?;
        let all_depends = load_depends_on_edges(&txn).await?;

        let order = match mode {
            CancelMode::Single => vec![target_thread_id],
            CancelMode::Cascade => {
                let parent_edges: Vec<(RoomId, RoomId)> = all_rt
                    .iter()
                    .filter_map(|rt| {
                        parent_bounded_thread_of(rt.room_id, &bounded_rooms)
                            .map(|p| (p, RoomId::new(rt.room_id)))
                    })
                    .collect();
                reverse_topological_descendants(target_thread_id, &parent_edges, &all_depends)
            }
        };

        let mut canceled = Vec::new();
        let mut touched_groups = BTreeSet::new();
        for rid in &order {
            let Some(rt) = room_thread::Entity::find_by_id(rid.get())
                .one(&txn)
                .await
                .map_err(DbError::Query)?
            else {
                continue;
            };
            let state = rt
                .delegation_state
                .as_deref()
                .and_then(DelegationState::parse)
                .unwrap_or(DelegationState::Queued);
            if state.is_terminal() {
                continue;
            }
            if let Some(ref gid) = rt.fanout_group_id {
                touched_groups.insert(gid.clone());
            }
            let rec = cancel_single_in_txn(&txn, rt, now).await?;
            canceled.push(rec);
        }

        let mut blocked_dependents = Vec::new();
        if mode == CancelMode::Single && !canceled.is_empty() {
            let policy = match room_thread::Entity::find_by_id(target_thread_id.get())
                .one(&txn)
                .await
                .map_err(DbError::Query)?
                .and_then(|rt| rt.fanout_group_id)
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
        let Some(rt) = room_thread::Entity::find_by_id(room_id.get())
            .one(&self.conn)
            .await?
        else {
            return Ok(());
        };
        let mut active = rt.into_active_model();
        if let Some(budget) = budget_allocated_cents {
            active.budget_allocated_cents = Set(Some(to_i64_saturating(budget)));
        }
        if let Some(policy) = rollup_policy {
            active.rollup_policy = Set(policy.as_str().to_owned());
        }
        active.updated_at = Set(millis(now));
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
        let Some(rt) = room_thread::Entity::find_by_id(thread_id.get())
            .one(&self.conn)
            .await?
        else {
            return Ok(None);
        };
        let parent_thread_id = parent_bounded_thread_in_tx(&self.conn, thread_id).await?;
        let assignee_agent_id = rt
            .assignee_agent_id
            .as_deref()
            .and_then(|s| AgentId::parse(s).ok());
        let delegated_by_agent_id = rt
            .delegated_by_agent_id
            .as_deref()
            .and_then(|s| AgentId::parse(s).ok());
        Ok(Some(ThreadDelegationMeta {
            thread_id: RoomId::new(rt.room_id),
            root_thread_id: rt.root_thread_id.map(RoomId::new),
            parent_thread_id,
            assignee_agent_id,
            delegated_by_agent_id,
            delegation_depth: u8::try_from(rt.delegation_depth).unwrap_or(0),
            delegation_state: rt
                .delegation_state
                .as_deref()
                .and_then(DelegationState::parse),
            fanout_group_id: rt.fanout_group_id,
            rollup_policy: RollupPolicy::parse(&rt.rollup_policy).unwrap_or_default(),
            budget_allocated_cents: rt
                .budget_allocated_cents
                .and_then(|v| u64::try_from(v).ok()),
            budget_spent_cents: u64::try_from(rt.budget_spent_cents).unwrap_or(0),
            fence_token: u64::try_from(rt.fence_token).unwrap_or(1),
        }))
    }
}

async fn load_bounded_parents(
    conn: &impl ConnectionTrait,
) -> Result<BTreeMap<i64, Option<i64>>, DbError> {
    let rows = room::Entity::find()
        .select_only()
        .columns([room::Column::Id, room::Column::Parent])
        .filter(
            Condition::any()
                .add(room::Column::Kind.eq(ScopeLifetime::Bounded.as_str()))
                .add(room::Column::Task.is_not_null()),
        )
        .into_tuple::<(i64, Option<i64>)>()
        .all(conn)
        .await?;
    Ok(rows.into_iter().collect())
}

fn parent_bounded_thread_of(
    room_id: i64,
    bounded_rooms: &BTreeMap<i64, Option<i64>>,
) -> Option<RoomId> {
    bounded_rooms
        .get(&room_id)
        .copied()
        .flatten()
        .filter(|pid| bounded_rooms.contains_key(pid))
        .map(RoomId::new)
}

async fn parent_bounded_thread_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<Option<RoomId>, DbError> {
    let parent_id: Option<i64> = room::Entity::find_by_id(thread_id.get())
        .select_only()
        .column(room::Column::Parent)
        .into_tuple::<Option<i64>>()
        .one(conn)
        .await?
        .flatten();
    let Some(pid) = parent_id else {
        return Ok(None);
    };
    let parent_is_bounded = room::Entity::find_by_id(pid)
        .select_only()
        .columns([room::Column::Kind, room::Column::Task])
        .into_tuple::<(String, Option<i64>)>()
        .one(conn)
        .await?
        .is_some_and(|(kind, task)| kind == ScopeLifetime::Bounded.as_str() || task.is_some());
    Ok(parent_is_bounded.then_some(RoomId::new(pid)))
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
    let Some(rt) = room_thread::Entity::find_by_id(thread_id.get())
        .one(txn)
        .await
        .map_err(DbError::Query)?
    else {
        return Err(DelegationDbError::NotFound(thread_id.get()));
    };
    let state = rt
        .delegation_state
        .as_deref()
        .and_then(DelegationState::parse)
        .unwrap_or(DelegationState::Queued);
    if state != DelegationState::Queued {
        return Ok(ClaimSlotOutcome::Deferred {
            reason: "not_queued",
        });
    }
    let Some(agent_str) = rt.assignee_agent_id.clone() else {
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
    let running_count = room_thread::Entity::find()
        .select_only()
        .column(room_thread::Column::RoomId)
        .filter(room_thread::Column::AssigneeAgentId.eq(&agent_str))
        .filter(room_thread::Column::DelegationState.eq(DelegationState::Running.as_str()))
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
        let dep_rows = room_thread::Entity::find()
            .filter(room_thread::Column::RoomId.is_in(deps.clone()))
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
    let mut active = rt.into_active_model();
    active.delegation_state = Set(Some(DelegationState::Running.as_str().to_owned()));
    active.updated_at = Set(ts);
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
        column: "room_threads.assignee_agent_id",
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
    rt: room_thread::Model,
    now: Timestamp,
) -> Result<RevokedThreadRecord, DbError> {
    let tid = RoomId::new(rt.room_id);
    let ts = millis(now);
    let preserved_settled_at = rt.settled_at;
    let mut active = rt.into_active_model();
    active.delegation_state = Set(Some(DelegationState::Canceled.as_str().to_owned()));
    active.settled_at = Set(preserved_settled_at.or(Some(ts)));
    active.updated_at = Set(ts);
    active.update(txn).await?;
    revoke_thread_in_txn(txn, tid, now).await
}

async fn revoke_thread_in_txn(
    txn: &DatabaseTransaction,
    thread_id: RoomId,
    now: Timestamp,
) -> Result<RevokedThreadRecord, DbError> {
    let rt = room_thread::Entity::find_by_id(thread_id.get())
        .one(txn)
        .await?
        .ok_or_else(|| DbError::CorruptValue {
            column: "room_threads.room_id",
            value: thread_id.get().to_string(),
        })?;
    let old_fence = u64::try_from(rt.fence_token).unwrap_or(1);
    let new_fence_i64 = rt.fence_token.saturating_add(1);
    let new_fence = u64::try_from(new_fence_i64).unwrap_or(old_fence.saturating_add(1));
    let assignee_agent_id = rt
        .assignee_agent_id
        .as_deref()
        .and_then(|s| AgentId::parse(s).ok());
    let ts = millis(now);

    let mut active = rt.into_active_model();
    active.fence_token = Set(new_fence_i64);
    active.updated_at = Set(ts);
    active.update(txn).await?;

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
        let Some(dep_rt) = room_thread::Entity::find_by_id(dep_id.get())
            .one(txn)
            .await?
        else {
            continue;
        };
        let state = dep_rt
            .delegation_state
            .as_deref()
            .and_then(DelegationState::parse)
            .unwrap_or(DelegationState::Queued);
        if state != DelegationState::Queued {
            continue;
        }
        match policy {
            DependencyFailurePolicy::CancelDependents => {
                let rec = cancel_single_in_txn(txn, dep_rt, now).await?;
                canceled.push(rec);
            }
            DependencyFailurePolicy::BlockDependents => {
                let mut active = dep_rt.into_active_model();
                active.delegation_state = Set(Some(DelegationState::Blocked.as_str().to_owned()));
                active.updated_at = Set(ts);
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
    let cas = room_thread::Entity::update_many()
        .col_expr(room_thread::Column::ChildRollupNotifiedAt, Expr::value(ts))
        .filter(room_thread::Column::RoomId.eq(child_id.get()))
        .filter(room_thread::Column::ChildRollupNotifiedAt.is_null())
        .exec(txn)
        .await?;
    if cas.rows_affected != 1 {
        return Ok(None);
    }
    let child_room = room::Entity::find_by_id(child_id.get()).one(txn).await?;
    let child_rt = room_thread::Entity::find_by_id(child_id.get())
        .one(txn)
        .await?;
    let title = child_room.as_ref().map_or("child", |r| r.name.as_str());
    let state = child_rt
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
    let Some(parent_rt) = room_thread::Entity::find_by_id(parent_id.get())
        .one(txn)
        .await?
    else {
        return Ok(());
    };
    if parent_rt.delegation_state.as_deref() == Some(DelegationState::WaitingChildren.as_str()) {
        let mut active = parent_rt.into_active_model();
        active.delegation_state = Set(Some(DelegationState::Queued.as_str().to_owned()));
        active.updated_at = Set(millis(now));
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
    let rows = room_thread::Entity::find()
        .filter(room_thread::Column::FanoutGroupId.eq(group_id))
        .order_by_asc(room_thread::Column::RoomId)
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
        .map(|rt| StoredGroupChild {
            thread_id: RoomId::new(rt.room_id),
            title: rooms.get(&rt.room_id).cloned().unwrap_or_default(),
            assignee_agent_id: rt
                .assignee_agent_id
                .as_deref()
                .and_then(|s| AgentId::parse(s).ok()),
            state: rt
                .delegation_state
                .as_deref()
                .and_then(DelegationState::parse)
                .unwrap_or(DelegationState::Queued),
            depth: u8::try_from(rt.delegation_depth).unwrap_or(0),
            fence_token: u64::try_from(rt.fence_token).unwrap_or(1),
            budget_allocated_cents: rt
                .budget_allocated_cents
                .and_then(|v| u64::try_from(v).ok()),
            budget_spent_cents: u64::try_from(rt.budget_spent_cents).unwrap_or(0),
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

fn build_graph_nodes(
    rows: &[room_thread::Model],
    bounded_rooms: &BTreeMap<i64, Option<i64>>,
) -> Vec<DelegationGraphNode> {
    rows.iter()
        .map(|rt| DelegationGraphNode {
            thread_id: RoomId::new(rt.room_id),
            parent_thread_id: parent_bounded_thread_of(rt.room_id, bounded_rooms),
            assignee_agent_id: rt
                .assignee_agent_id
                .as_deref()
                .and_then(|s| AgentId::parse(s).ok()),
            state: rt
                .delegation_state
                .as_deref()
                .and_then(DelegationState::parse)
                .unwrap_or(DelegationState::Queued),
        })
        .collect()
}

fn is_row_active(rt: &room_thread::Model) -> bool {
    if rt.settled_at.is_some() {
        return false;
    }
    match rt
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
