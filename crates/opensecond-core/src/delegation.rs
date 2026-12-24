//! Pure zero-I/O formal 8-state delegation machine, DAG acyclicity rules, fan-out/subtree caps,
//! deterministic worktree paths, and USD budget hold conservation helpers.
//!
//! Enforces the hardened delegation invariants without database, clock, or network I/O:
//! - **8-state machine + Slot Release Law:** only [`DelegationState::Running`] holds an Agent
//!   concurrency slot. `WaitingChildren`, `WaitingApproval`, `Queued`, `Blocked`, and terminal
//!   states hold zero slots, eliminating circular-wait deadlocks on finite concurrency caps.
//! - **Acyclicity & non-reentry:** checked over BOTH `parent_thread_id` edges and
//!   `room_links (kind = 'depends_on')` edges, for both delegation batches and thread reassignment.
//!   `allow_reentry = true` is forbidden for Agent callers (`403 human_owner_required`).
//! - **Depth, fan-out, and subtree caps:** bounds nesting depth, per-call batch size, direct
//!   active children, and total active Threads per root subtree.
//! - **USD budget conservation:** reserve/settle/refund math ensuring zero negative drift.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use crate::agents::{Agent, AgentId};
use crate::compute::PrincipalKind;
use crate::ids::RoomId;
use crate::rebac::SpaceAccess;
use crate::scope::{ScopeMeta, ScopeRefusal, ScopeRole};
use crate::space::SpaceKind;

/// Maximum allowed nesting depth for delegated Threads (hard SQLite CHECK allows `0..=4`).
pub const MAX_DELEGATION_DEPTH: u8 = 3;
/// Maximum number of child Threads created in a single `thread_delegate` call.
pub const MAX_FANOUT_PER_CALL: usize = 6;
/// Maximum number of active direct children under any single parent Thread.
pub const MAX_DIRECT_ACTIVE_CHILDREN: usize = 12;
/// Maximum number of active Threads across an entire root Thread subtree.
pub const MAX_ACTIVE_SUBTREE_THREADS: usize = 24;

/// Formal 8-state lifecycle for a delegated bounded Thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DelegationState {
    /// Waiting for upstream `depends_on` siblings or a free Agent concurrency slot.
    Queued,
    /// Actively executing (the **only** state that holds a concurrency slot).
    Running,
    /// Paused awaiting owner/approver action (holds zero slots).
    WaitingApproval,
    /// Suspended awaiting delegated children to roll up (holds zero slots).
    WaitingChildren,
    /// Halted due to dependency failure (`block_dependents`) or external intervention (zero slots).
    Blocked,
    /// Finished successfully (terminal).
    Completed,
    /// Ended in error (terminal).
    Failed,
    /// Explicitly canceled or auto-canceled by upstream failure / fail-fast (terminal).
    Canceled,
}

impl DelegationState {
    /// All 8 states in canonical order.
    pub const ALL: [Self; 8] = [
        Self::Queued,
        Self::Running,
        Self::WaitingApproval,
        Self::WaitingChildren,
        Self::Blocked,
        Self::Completed,
        Self::Failed,
        Self::Canceled,
    ];

    /// Canonical snake-case storage and wire identifier.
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

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "waiting_approval" => Some(Self::WaitingApproval),
            "waiting_children" => Some(Self::WaitingChildren),
            "blocked" => Some(Self::Blocked),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "canceled" => Some(Self::Canceled),
            _ => None,
        }
    }

    /// Slot Release Law: ONLY [`Self::Running`] holds an Agent concurrency slot.
    #[must_use]
    pub const fn holds_concurrency_slot(self) -> bool {
        matches!(self, Self::Running)
    }

    /// Whether this state is terminal (`Completed`, `Failed`, or `Canceled`).
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Canceled)
    }

    /// Whether this state is non-terminal (active).
    #[must_use]
    pub const fn is_active(self) -> bool {
        !self.is_terminal()
    }
}

impl fmt::Display for DelegationState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Exact 8×8 legal transition predicate for [`DelegationState`].
///
/// Terminal states (`Completed`, `Failed`, `Canceled`) have zero outgoing edges.
#[must_use]
pub const fn is_valid_transition(from: DelegationState, to: DelegationState) -> bool {
    use DelegationState::{
        Blocked, Canceled, Completed, Failed, Queued, Running, WaitingApproval, WaitingChildren,
    };
    matches!(
        (from, to),
        (Queued, Running | Blocked | Failed | Canceled)
            | (
                Running,
                Queued
                    | WaitingApproval
                    | WaitingChildren
                    | Blocked
                    | Completed
                    | Failed
                    | Canceled
            )
            | (
                WaitingApproval | WaitingChildren,
                Queued | Running | Blocked | Failed | Canceled
            )
            | (Blocked, Queued | Running | Failed | Canceled)
    )
}

/// Validates a transition from `from` to `to`.
///
/// # Errors
///
/// [`DelegationRefusal::InvalidTransition`] when `(from, to)` is illegal.
pub const fn check_transition(
    from: DelegationState,
    to: DelegationState,
) -> Result<(), DelegationRefusal> {
    if is_valid_transition(from, to) {
        Ok(())
    } else {
        Err(DelegationRefusal::InvalidTransition { from, to })
    }
}

/// When a fan-out group wakes its parent Thread with child outcome summaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RollupPolicy {
    /// Post one combined rollup message once every sibling reaches a terminal state.
    #[default]
    OnAllSiblingsTerminal,
    /// Post an idempotent rollup message as each individual child reaches a terminal state.
    OnEachTerminal,
    /// Do not automatically wake the parent Thread; the caller inspects child results manually.
    Manual,
}

impl RollupPolicy {
    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OnAllSiblingsTerminal => "on_all_siblings_terminal",
            Self::OnEachTerminal => "on_each_terminal",
            Self::Manual => "manual",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "on_all_siblings_terminal" => Some(Self::OnAllSiblingsTerminal),
            "on_each_terminal" => Some(Self::OnEachTerminal),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

impl fmt::Display for RollupPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How transitive `Queued` dependents react when an upstream `depends_on` sibling fails or cancels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DependencyFailurePolicy {
    /// Automatically cancel dependents, bump fences, withdraw approvals, and refund holds.
    #[default]
    CancelDependents,
    /// Move dependents into `Blocked` and escalate to the parent without closing the group.
    BlockDependents,
}

impl DependencyFailurePolicy {
    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CancelDependents => "cancel_dependents",
            Self::BlockDependents => "block_dependents",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "cancel_dependents" => Some(Self::CancelDependents),
            "block_dependents" => Some(Self::BlockDependents),
            _ => None,
        }
    }
}

impl fmt::Display for DependencyFailurePolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Cancellation scope when stopping delegated work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CancelMode {
    /// Cancel only the named Thread (propagating failure policy to external dependents).
    Single,
    /// Cancel the named Thread and all descendants in reverse topological order.
    #[default]
    Cascade,
}

impl CancelMode {
    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Cascade => "cascade",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "single" => Some(Self::Single),
            "cascade" => Some(Self::Cascade),
            _ => None,
        }
    }
}

impl fmt::Display for CancelMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Deterministic relative worktree path for a parallel `CodingRunner` child Thread.
#[must_use]
pub fn deterministic_worktree_path(child_id: RoomId) -> String {
    format!(".worktrees/thread-{}", child_id.get())
}

/// Deterministic git branch name for a parallel `CodingRunner` child Thread.
#[must_use]
pub fn deterministic_worktree_branch(child_id: RoomId) -> String {
    format!("os/thread-{}", child_id.get())
}

/// Zero-I/O refusal returned by delegation validation and transition helpers.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DelegationRefusal {
    /// Attempted an illegal transition in the 8×8 state table.
    #[error("illegal delegation transition from '{from}' to '{to}'")]
    InvalidTransition {
        /// Current state.
        from: DelegationState,
        /// Requested target state.
        to: DelegationState,
    },
    /// Agent MCP call attempted `allow_reentry = true`, which requires a human owner HTTP call.
    #[error("allow_reentry is forbidden for agent callers; human owner required")]
    HumanOwnerRequired,
    /// Proposed delegation or reassignment introduces a cycle or disallowed reentry.
    #[error("delegation cycle rejected: {reason}")]
    DelegationCycle {
        /// Concise diagnostic explanation.
        reason: String,
    },
    /// Delegation request contained zero children.
    #[error("delegation batch must contain at least one child")]
    EmptyBatch,
    /// Single call exceeded [`MAX_FANOUT_PER_CALL`].
    #[error("requested {requested} children in one call, max is {max}")]
    FanoutPerCallExceeded {
        /// Requested child count.
        requested: usize,
        /// Hard limit.
        max: usize,
    },
    /// Nesting depth would exceed [`MAX_DELEGATION_DEPTH`].
    #[error("delegation depth {depth} exceeds max {max}")]
    DepthLimitExceeded {
        /// Proposed child depth.
        depth: u8,
        /// Hard limit.
        max: u8,
    },
    /// Direct active children under parent would exceed [`MAX_DIRECT_ACTIVE_CHILDREN`].
    #[error("parent already has {existing} active children; adding {requested} exceeds max {max}")]
    DirectActiveChildrenExceeded {
        /// Existing active direct children.
        existing: usize,
        /// Proposed new children.
        requested: usize,
        /// Hard limit.
        max: usize,
    },
    /// Total active Threads in the root subtree would exceed [`MAX_ACTIVE_SUBTREE_THREADS`].
    #[error("subtree already has {active} active threads; adding {requested} exceeds max {max}")]
    SubtreeActiveThreadsExceeded {
        /// Existing active Threads in the subtree.
        active: usize,
        /// Proposed new children.
        requested: usize,
        /// Hard limit.
        max: usize,
    },
    /// Intra-batch dependency index was out of range or referenced itself.
    #[error("invalid dependsOn index {depends_on_index} for child {child_index}")]
    InvalidDependencyIndex {
        /// Child index declaring the dependency.
        child_index: usize,
        /// Referenced index.
        depends_on_index: usize,
    },
    /// An `ExternalPrincipal` attempted to delegate to an `InternalSpecialist`.
    #[error("external principal '{delegator}' cannot delegate to internal specialist '{target}'")]
    ExternalToInternalForbidden {
        /// Delegating external Agent id.
        delegator: String,
        /// Target internal Agent id.
        target: String,
    },
    /// Target Agent is disabled (kill-switch active).
    #[error("target agent '{agent_id}' is disabled")]
    AgentDisabled {
        /// Disabled Agent id.
        agent_id: String,
    },
    /// Target Agent failed Space/role roster containment.
    #[error("agent '{agent_id}' denied by roster containment: {reason}")]
    RosterMembershipDenied {
        /// Rejected Agent id.
        agent_id: String,
        /// Reason from scope containment.
        reason: String,
    },
    /// Requested USD budget allocation or turn estimate exceeds available headroom.
    #[error("{scope} budget exceeded: need {needed_cents}c, available {available_cents}c")]
    BudgetExceeded {
        /// `"agent"`, `"thread"`, or `"parent_thread"`.
        scope: &'static str,
        /// Needed amount in USD cents.
        needed_cents: u64,
        /// Remaining available headroom in USD cents.
        available_cents: u64,
    },
}

impl DelegationRefusal {
    /// Stable machine-readable wire error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidTransition { .. } => "invalid_delegation_transition",
            Self::HumanOwnerRequired => "human_owner_required",
            Self::DelegationCycle { .. } => "delegation_cycle",
            Self::EmptyBatch => "empty_delegation_batch",
            Self::FanoutPerCallExceeded { .. } => "fanout_limit_exceeded",
            Self::DepthLimitExceeded { .. } => "delegation_depth_exceeded",
            Self::DirectActiveChildrenExceeded { .. } => "direct_children_limit_exceeded",
            Self::SubtreeActiveThreadsExceeded { .. } => "subtree_limit_exceeded",
            Self::InvalidDependencyIndex { .. } => "invalid_dependency_index",
            Self::ExternalToInternalForbidden { .. } => "external_delegation_forbidden",
            Self::AgentDisabled { .. } => "agent_disabled",
            Self::RosterMembershipDenied { .. } => "roster_membership_denied",
            Self::BudgetExceeded { .. } => "budget_exceeded",
        }
    }

    /// Suggested HTTP status code for API adapters.
    #[must_use]
    pub const fn http_status(&self) -> u16 {
        match self {
            Self::EmptyBatch | Self::InvalidDependencyIndex { .. } => 400,
            Self::HumanOwnerRequired
            | Self::ExternalToInternalForbidden { .. }
            | Self::AgentDisabled { .. }
            | Self::RosterMembershipDenied { .. } => 403,
            Self::InvalidTransition { .. } | Self::DelegationCycle { .. } => 409,
            Self::FanoutPerCallExceeded { .. }
            | Self::DepthLimitExceeded { .. }
            | Self::DirectActiveChildrenExceeded { .. }
            | Self::SubtreeActiveThreadsExceeded { .. }
            | Self::BudgetExceeded { .. } => 422,
        }
    }
}

/// Snapshot node used for pure graph acyclicity and reentry validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DelegationGraphNode {
    /// Bounded Thread room id.
    pub thread_id: RoomId,
    /// Optional parent bounded Thread room id.
    pub parent_thread_id: Option<RoomId>,
    /// Currently assigned Agent principal, when assigned to an Agent.
    pub assignee_agent_id: Option<AgentId>,
    /// Current lifecycle state.
    pub state: DelegationState,
}

/// Directed dependency edge matching `room_links (kind = 'depends_on')`.
///
/// `dependent` (`from_room_id`) waits on `dependency` (`to_room_id`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DependsOnEdge {
    /// Downstream Thread that waits.
    pub dependent: RoomId,
    /// Upstream Thread that must complete first.
    pub dependency: RoomId,
}

/// Validates batch size, nesting depth, direct active children, and subtree active Threads.
///
/// Returns the resulting child `delegation_depth` (`parent_depth + 1`).
///
/// # Errors
///
/// [`DelegationRefusal`] when any limit is exceeded.
pub fn check_fanout_limits(
    parent_depth: u8,
    existing_direct_active: usize,
    existing_subtree_active: usize,
    batch_len: usize,
) -> Result<u8, DelegationRefusal> {
    if batch_len == 0 {
        return Err(DelegationRefusal::EmptyBatch);
    }
    if batch_len > MAX_FANOUT_PER_CALL {
        return Err(DelegationRefusal::FanoutPerCallExceeded {
            requested: batch_len,
            max: MAX_FANOUT_PER_CALL,
        });
    }
    let child_depth = parent_depth.saturating_add(1);
    if child_depth > MAX_DELEGATION_DEPTH {
        return Err(DelegationRefusal::DepthLimitExceeded {
            depth: child_depth,
            max: MAX_DELEGATION_DEPTH,
        });
    }
    if existing_direct_active.saturating_add(batch_len) > MAX_DIRECT_ACTIVE_CHILDREN {
        return Err(DelegationRefusal::DirectActiveChildrenExceeded {
            existing: existing_direct_active,
            requested: batch_len,
            max: MAX_DIRECT_ACTIVE_CHILDREN,
        });
    }
    if existing_subtree_active.saturating_add(batch_len) > MAX_ACTIVE_SUBTREE_THREADS {
        return Err(DelegationRefusal::SubtreeActiveThreadsExceeded {
            active: existing_subtree_active,
            requested: batch_len,
            max: MAX_ACTIVE_SUBTREE_THREADS,
        });
    }
    Ok(child_depth)
}

/// Validates intra-batch `depends_on_indices` and returns a valid topological execution order
/// (dependencies before dependents).
///
/// # Errors
///
/// [`DelegationRefusal::InvalidDependencyIndex`] for self-edges or out-of-range indices, or
/// [`DelegationRefusal::DelegationCycle`] when the intra-batch dependency graph contains a cycle.
pub fn check_batch_dependencies(
    batch_len: usize,
    depends_on_indices: &[Vec<usize>],
) -> Result<Vec<usize>, DelegationRefusal> {
    if depends_on_indices.len() > batch_len {
        return Err(DelegationRefusal::InvalidDependencyIndex {
            child_index: batch_len,
            depends_on_index: batch_len,
        });
    }
    let mut in_degree = vec![0usize; batch_len];
    let mut dependents: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); batch_len];
    for (child_idx, deps) in depends_on_indices.iter().enumerate() {
        for &dep in deps {
            if dep >= batch_len || dep == child_idx {
                return Err(DelegationRefusal::InvalidDependencyIndex {
                    child_index: child_idx,
                    depends_on_index: dep,
                });
            }
            if dependents[dep].insert(child_idx) {
                in_degree[child_idx] += 1;
            }
        }
    }

    let mut queue = VecDeque::new();
    for (idx, &deg) in in_degree.iter().enumerate() {
        if deg == 0 {
            queue.push_back(idx);
        }
    }
    let mut order = Vec::with_capacity(batch_len);
    while let Some(u) = queue.pop_front() {
        order.push(u);
        for &v in &dependents[u] {
            in_degree[v] -= 1;
            if in_degree[v] == 0 {
                queue.push_back(v);
            }
        }
    }
    if order.len() != batch_len {
        return Err(DelegationRefusal::DelegationCycle {
            reason: "intra-batch dependsOn indices contain a cycle".to_owned(),
        });
    }
    Ok(order)
}

type AdjacencyMap = BTreeMap<RoomId, BTreeSet<RoomId>>;
type CombinedGraph = (
    BTreeMap<RoomId, Option<AgentId>>,
    AdjacencyMap,
    AdjacencyMap,
);

/// Builds adjacency maps for the combined directed graph `G_T` (`parent -> child` UNION
/// `dependency -> dependent`).
fn build_combined_graph(
    nodes: &[DelegationGraphNode],
    depends_on_edges: &[DependsOnEdge],
) -> CombinedGraph {
    let mut assignees: BTreeMap<RoomId, Option<AgentId>> = BTreeMap::new();
    let mut forward: BTreeMap<RoomId, BTreeSet<RoomId>> = BTreeMap::new();
    let mut reverse: BTreeMap<RoomId, BTreeSet<RoomId>> = BTreeMap::new();

    for node in nodes {
        assignees.insert(node.thread_id, node.assignee_agent_id.clone());
        forward.entry(node.thread_id).or_default();
        reverse.entry(node.thread_id).or_default();
        if let Some(parent) = node.parent_thread_id {
            forward.entry(parent).or_default().insert(node.thread_id);
            reverse.entry(node.thread_id).or_default().insert(parent);
            forward.entry(node.thread_id).or_default();
            reverse.entry(parent).or_default();
        }
    }
    for edge in depends_on_edges {
        forward
            .entry(edge.dependency)
            .or_default()
            .insert(edge.dependent);
        reverse
            .entry(edge.dependent)
            .or_default()
            .insert(edge.dependency);
        forward.entry(edge.dependent).or_default();
        reverse.entry(edge.dependency).or_default();
    }
    (assignees, forward, reverse)
}

/// Verifies `forward` is acyclic via Kahn's algorithm.
fn assert_graph_acyclic(
    forward: &BTreeMap<RoomId, BTreeSet<RoomId>>,
) -> Result<(), DelegationRefusal> {
    let mut in_degree: BTreeMap<RoomId, usize> = forward.keys().map(|id| (*id, 0)).collect();
    for targets in forward.values() {
        for &target in targets {
            *in_degree.entry(target).or_default() += 1;
        }
    }
    let mut queue: VecDeque<RoomId> = in_degree
        .iter()
        .filter_map(|(&id, &deg)| (deg == 0).then_some(id))
        .collect();
    let mut visited = 0usize;
    while let Some(u) = queue.pop_front() {
        visited += 1;
        if let Some(targets) = forward.get(&u) {
            for &v in targets {
                if let Some(deg) = in_degree.get_mut(&v) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
    }
    if visited != in_degree.len() {
        return Err(DelegationRefusal::DelegationCycle {
            reason: "combined parent/depends_on graph contains a directed cycle".to_owned(),
        });
    }
    Ok(())
}

/// Collects all nodes reachable from `start` following `adj` (excluding `start` unless reachable
/// via a cycle).
fn collect_reachable(start: RoomId, adj: &BTreeMap<RoomId, BTreeSet<RoomId>>) -> BTreeSet<RoomId> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    if let Some(neighbors) = adj.get(&start) {
        for &n in neighbors {
            if seen.insert(n) {
                queue.push_back(n);
            }
        }
    }
    while let Some(cur) = queue.pop_front() {
        if let Some(neighbors) = adj.get(&cur) {
            for &n in neighbors {
                if seen.insert(n) {
                    queue.push_back(n);
                }
            }
        }
    }
    seen
}

/// Checks acyclicity and non-reentry for a proposed `thread_delegate` batch.
///
/// 1. `allow_reentry = true` is forbidden for non-human callers ([`DelegationRefusal::HumanOwnerRequired`]).
/// 2. Intra-batch `depends_on_indices` must be valid indices forming a DAG.
/// 3. Existing combined graph `G_T` (`parent_thread_id` UNION `depends_on`) must be acyclic.
/// 4. Unless `allow_reentry` is true (human-only), no child may target an Agent that already owns
///    `parent_thread_id` or any ancestor/upstream node reaching `parent_thread_id` in `G_T`, and
///    no intra-batch `dep -> dependent` pair may assign the same Agent to both ends.
///
/// # Errors
///
/// [`DelegationRefusal`] when reentry or any cycle is detected.
pub fn check_acyclicity(
    parent_thread_id: RoomId,
    child_assignees: &[AgentId],
    child_depends_on: &[Vec<usize>],
    nodes: &[DelegationGraphNode],
    depends_on_edges: &[DependsOnEdge],
    allow_reentry: bool,
    is_human_caller: bool,
) -> Result<(), DelegationRefusal> {
    if allow_reentry && !is_human_caller {
        return Err(DelegationRefusal::HumanOwnerRequired);
    }
    let _topo = check_batch_dependencies(child_assignees.len(), child_depends_on)?;
    let (assignees, forward, reverse) = build_combined_graph(nodes, depends_on_edges);
    assert_graph_acyclic(&forward)?;

    if allow_reentry {
        return Ok(());
    }

    let mut ancestor_agents: BTreeSet<AgentId> = BTreeSet::new();
    if let Some(Some(parent_agent)) = assignees.get(&parent_thread_id) {
        ancestor_agents.insert(parent_agent.clone());
    }
    for anc_id in collect_reachable(parent_thread_id, &reverse) {
        if let Some(Some(agent)) = assignees.get(&anc_id) {
            ancestor_agents.insert(agent.clone());
        }
    }
    for (idx, child_agent) in child_assignees.iter().enumerate() {
        if ancestor_agents.contains(child_agent) {
            return Err(DelegationRefusal::DelegationCycle {
                reason: format!(
                    "child {idx} assigned to '{child_agent}' re-enters an ancestor or upstream thread"
                ),
            });
        }
    }
    for (child_idx, deps) in child_depends_on.iter().enumerate() {
        if let Some(child_agent) = child_assignees.get(child_idx) {
            for &dep_idx in deps {
                if child_assignees.get(dep_idx) == Some(child_agent) {
                    return Err(DelegationRefusal::DelegationCycle {
                        reason: format!(
                            "intra-batch dependency {dep_idx} -> {child_idx} re-enters agent '{child_agent}'"
                        ),
                    });
                }
            }
        }
    }
    Ok(())
}

/// Checks acyclicity and non-reentry when reassigning `thread_id` to `target_agent`.
///
/// Inspects BOTH `parent_thread_id` edges and `room_links (kind = 'depends_on')` edges so that
/// reassignment cannot create an Agent cycle along either hierarchy or dependency paths.
///
/// # Errors
///
/// [`DelegationRefusal::DelegationCycle`] when `G_T` has a cycle or any ancestor/upstream or
/// descendant/downstream node already belongs to `target_agent`.
pub fn check_thread_assign_acyclicity(
    thread_id: RoomId,
    target_agent: &AgentId,
    nodes: &[DelegationGraphNode],
    depends_on_edges: &[DependsOnEdge],
) -> Result<(), DelegationRefusal> {
    let (assignees, forward, reverse) = build_combined_graph(nodes, depends_on_edges);
    assert_graph_acyclic(&forward)?;

    for anc_id in collect_reachable(thread_id, &reverse) {
        if assignees.get(&anc_id).and_then(Option::as_ref) == Some(target_agent) {
            return Err(DelegationRefusal::DelegationCycle {
                reason: format!(
                    "assigning thread-{} to '{target_agent}' collides with ancestor/upstream thread-{}",
                    thread_id.get(),
                    anc_id.get()
                ),
            });
        }
    }
    for desc_id in collect_reachable(thread_id, &forward) {
        if assignees.get(&desc_id).and_then(Option::as_ref) == Some(target_agent) {
            return Err(DelegationRefusal::DelegationCycle {
                reason: format!(
                    "assigning thread-{} to '{target_agent}' collides with descendant/downstream thread-{}",
                    thread_id.get(),
                    desc_id.get()
                ),
            });
        }
    }
    Ok(())
}

/// Validates principal boundary, enabled flag, and Space/role roster membership for delegation.
///
/// An [`PrincipalKind::ExternalPrincipal`] may NEVER delegate to an
/// [`PrincipalKind::InternalSpecialist`].
///
/// # Errors
///
/// [`DelegationRefusal`] describing why delegation is forbidden.
pub fn check_agent_roster_membership(
    space_access: &SpaceAccess,
    delegator: &Agent,
    target: &Agent,
    scope: &ScopeMeta,
    space_kind: SpaceKind,
    guest: bool,
) -> Result<(), DelegationRefusal> {
    if delegator.principal_kind == PrincipalKind::ExternalPrincipal
        && target.principal_kind == PrincipalKind::InternalSpecialist
    {
        return Err(DelegationRefusal::ExternalToInternalForbidden {
            delegator: delegator.id.as_str().to_owned(),
            target: target.id.as_str().to_owned(),
        });
    }
    if !target.enabled {
        return Err(DelegationRefusal::AgentDisabled {
            agent_id: target.id.as_str().to_owned(),
        });
    }
    let role = if guest {
        ScopeRole::ThreadGuest
    } else {
        ScopeRole::Member
    };
    crate::scope::check_agent_roster_membership(space_access, target, scope, space_kind, role)
        .map_err(
            |err: ScopeRefusal| DelegationRefusal::RosterMembershipDenied {
                agent_id: target.id.as_str().to_owned(),
                reason: err.to_string(),
            },
        )
}

/// Collects all transitive downstream dependents waiting on `failed_root` along `depends_on`
/// edges (`dependency -> dependent`), excluding `failed_root` itself.
#[must_use]
pub fn collect_transitive_dependents(
    failed_root: RoomId,
    depends_on_edges: &[DependsOnEdge],
) -> Vec<RoomId> {
    let mut adj: BTreeMap<RoomId, BTreeSet<RoomId>> = BTreeMap::new();
    for edge in depends_on_edges {
        adj.entry(edge.dependency)
            .or_default()
            .insert(edge.dependent);
    }
    let mut seen = BTreeSet::from([failed_root]);
    let mut queue = VecDeque::from([failed_root]);
    let mut out = Vec::new();
    while let Some(u) = queue.pop_front() {
        if let Some(nexts) = adj.get(&u) {
            for &v in nexts {
                if seen.insert(v) {
                    out.push(v);
                    queue.push_back(v);
                }
            }
        }
    }
    out
}

/// Returns `root` and all descendants reachable along `parent_edges` (`(parent, child)`) and
/// `depends_on_edges` (`dependency -> dependent`), ordered leaves/dependents FIRST and `root`
/// LAST for `CancelMode::Cascade`.
#[must_use]
pub fn reverse_topological_descendants(
    root: RoomId,
    parent_edges: &[(RoomId, RoomId)],
    depends_on_edges: &[DependsOnEdge],
) -> Vec<RoomId> {
    let mut adj: BTreeMap<RoomId, BTreeSet<RoomId>> = BTreeMap::new();
    for &(parent, child) in parent_edges {
        adj.entry(parent).or_default().insert(child);
    }
    for edge in depends_on_edges {
        adj.entry(edge.dependency)
            .or_default()
            .insert(edge.dependent);
    }

    // Collect reachable subset first (BFS).
    let mut subset = BTreeSet::from([root]);
    let mut queue = VecDeque::from([root]);
    while let Some(u) = queue.pop_front() {
        if let Some(nexts) = adj.get(&u) {
            for &v in nexts {
                if subset.insert(v) {
                    queue.push_back(v);
                }
            }
        }
    }

    // Iterative post-order DFS over the reachable subset guarantees dependents/children emit
    // before their parents/dependencies, even if a legacy graph contains a cycle.
    let mut visited = BTreeSet::new();
    let mut post_order = Vec::with_capacity(subset.len());
    let mut stack: Vec<(RoomId, bool)> = vec![(root, false)];
    while let Some((node, expanded)) = stack.pop() {
        if expanded {
            post_order.push(node);
            continue;
        }
        if !visited.insert(node) {
            continue;
        }
        stack.push((node, true));
        if let Some(nexts) = adj.get(&node) {
            for &v in nexts.iter().rev() {
                if subset.contains(&v) && !visited.contains(&v) {
                    stack.push((v, false));
                }
            }
        }
    }
    post_order
}

/// Lifecycle state of a USD execution budget reservation (`execution_budget_reservations`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReservationState {
    /// Active hold reserving budget headroom.
    Reserved,
    /// Settled against actual turn spend.
    Settled,
    /// Released with zero spend (refunded in full).
    Released,
}

impl ReservationState {
    /// Canonical snake-case storage word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Settled => "settled",
            Self::Released => "released",
        }
    }

    /// Parses a canonical snake-case storage word.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "reserved" => Some(Self::Reserved),
            "settled" => Some(Self::Settled),
            "released" => Some(Self::Released),
            _ => None,
        }
    }
}

/// Exact accounting breakdown produced when settling or refunding a USD budget hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldSettlement {
    /// Originally reserved hold in USD cents.
    pub reserved_cents: u64,
    /// Actual spend settled in USD cents.
    pub settled_cents: u64,
    /// Unused hold refunded in USD cents (`reserved - actual` when `actual <= reserved`, else `0`).
    pub refunded_cents: u64,
    /// Spend exceeding the original reservation (`actual - reserved` when `actual > reserved`).
    pub overage_cents: u64,
}

/// Checks whether `requested_cents` fits inside remaining headroom for `scope`.
///
/// # Errors
///
/// [`DelegationRefusal::BudgetExceeded`] when `spent + active_reserved + requested > limit`.
pub const fn check_budget_headroom(
    limit_cents: Option<u64>,
    spent_cents: u64,
    active_reserved_cents: u64,
    requested_cents: u64,
    scope: &'static str,
) -> Result<(), DelegationRefusal> {
    let Some(limit) = limit_cents else {
        return Ok(());
    };
    let committed = spent_cents.saturating_add(active_reserved_cents);
    let available = limit.saturating_sub(committed);
    if requested_cents > available {
        return Err(DelegationRefusal::BudgetExceeded {
            scope,
            needed_cents: requested_cents,
            available_cents: available,
        });
    }
    Ok(())
}

/// Settles a hold of `reserved_cents` against `actual_cents`.
///
/// Guarantees `settled_cents + refunded_cents == reserved_cents` whenever `actual_cents <= reserved_cents`,
/// and never underflows.
#[must_use]
pub const fn settle_hold(reserved_cents: u64, actual_cents: u64) -> HoldSettlement {
    if actual_cents <= reserved_cents {
        HoldSettlement {
            reserved_cents,
            settled_cents: actual_cents,
            refunded_cents: reserved_cents - actual_cents,
            overage_cents: 0,
        }
    } else {
        HoldSettlement {
            reserved_cents,
            settled_cents: actual_cents,
            refunded_cents: 0,
            overage_cents: actual_cents - reserved_cents,
        }
    }
}

/// Refunds a hold in full (`settled = 0`, `refunded = reserved`).
#[must_use]
pub const fn refund_hold(reserved_cents: u64) -> HoldSettlement {
    HoldSettlement {
        reserved_cents,
        settled_cents: 0,
        refunded_cents: reserved_cents,
        overage_cents: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::{ExecutionIdentity, ExecutionPolicy, RuntimeKind};
    use crate::execution_gate::narrow_tools;
    use crate::ids::SpaceId;
    use crate::supervise::{
        AgentBudgetInput, AgentNode, SupervisionTree, compute_budget_summaries,
    };

    /// Deterministic zero-dependency `SplitMix64` PRNG for seeded property suites.
    struct Rng(u64);

    impl Rng {
        const fn new(seed: u64) -> Self {
            Self(seed)
        }

        const fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn range(&mut self, upper: usize) -> usize {
            usize::try_from(self.next_u64() % (upper as u64)).unwrap_or(0)
        }

        const fn bool(&mut self) -> bool {
            self.next_u64() & 1 == 1
        }
    }

    fn aid(name: &str) -> AgentId {
        AgentId::parse(name).unwrap()
    }

    #[test]
    fn exhaustive_64_pair_transition_table_and_slot_release_law() {
        use DelegationState::{
            Blocked, Canceled, Completed, Failed, Queued, Running, WaitingApproval, WaitingChildren,
        };
        let mut checked = 0usize;
        for from in DelegationState::ALL {
            assert_eq!(from.holds_concurrency_slot(), from == Running);
            assert_eq!(
                from.is_terminal(),
                matches!(from, Completed | Failed | Canceled)
            );
            assert_eq!(from.is_active(), !from.is_terminal());
            assert_eq!(DelegationState::parse(from.as_str()), Some(from));

            for to in DelegationState::ALL {
                let expected = match from {
                    Queued => matches!(to, Running | Blocked | Failed | Canceled),
                    Running => matches!(
                        to,
                        Queued
                            | WaitingApproval
                            | WaitingChildren
                            | Blocked
                            | Completed
                            | Failed
                            | Canceled
                    ),
                    WaitingApproval => matches!(to, Queued | Running | Blocked | Failed | Canceled),
                    WaitingChildren => matches!(to, Queued | Running | Blocked | Failed | Canceled),
                    Blocked => matches!(to, Queued | Running | Failed | Canceled),
                    Completed | Failed | Canceled => false,
                };
                assert_eq!(
                    is_valid_transition(from, to),
                    expected,
                    "mismatch for {from} -> {to}"
                );
                assert_eq!(check_transition(from, to).is_ok(), expected);
                checked += 1;
            }
        }
        assert_eq!(checked, 64);
        assert_eq!(
            deterministic_worktree_path(RoomId::new(42)),
            ".worktrees/thread-42"
        );
        assert_eq!(
            deterministic_worktree_branch(RoomId::new(42)),
            "os/thread-42"
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "seeded property suite verifies reentry, cycle checks, and thread_assign together"
    )]
    fn property_dag_acyclicity_reentry_and_assign_checks() {
        let mut rng = Rng::new(0xD31E_6A71_0001);
        let roster = [aid("a"), aid("b"), aid("c"), aid("d"), aid("e")];

        for _ in 0..1_000 {
            let n = 2 + rng.range(6);
            let mut nodes = Vec::with_capacity(n);
            let mut depends = Vec::new();
            for i in 0..n {
                let parent = if i == 0 || rng.range(4) == 0 {
                    None
                } else {
                    Some(RoomId::new(1 + i64::try_from(rng.range(i)).unwrap()))
                };
                let agent = roster[rng.range(roster.len())].clone();
                nodes.push(DelegationGraphNode {
                    thread_id: RoomId::new(1 + i64::try_from(i).unwrap()),
                    parent_thread_id: parent,
                    assignee_agent_id: Some(agent),
                    state: DelegationState::Queued,
                });
                // Forward DAG edges only (dependency < dependent).
                if i > 0 && rng.bool() {
                    let dep = rng.range(i);
                    depends.push(DependsOnEdge {
                        dependent: RoomId::new(1 + i64::try_from(i).unwrap()),
                        dependency: RoomId::new(1 + i64::try_from(dep).unwrap()),
                    });
                }
            }

            let parent_id = RoomId::new(1 + i64::try_from(rng.range(n)).unwrap());
            let batch_len = 1 + rng.range(4);
            let children: Vec<AgentId> = (0..batch_len)
                .map(|_| roster[rng.range(roster.len())].clone())
                .collect();
            let batch_deps: Vec<Vec<usize>> = (0..batch_len)
                .map(|i| {
                    if i > 0 && rng.bool() {
                        vec![rng.range(i)]
                    } else {
                        Vec::new()
                    }
                })
                .collect();

            // Agent caller with allow_reentry=true MUST always fail with HumanOwnerRequired.
            assert_eq!(
                check_acyclicity(
                    parent_id,
                    &children,
                    &batch_deps,
                    &nodes,
                    &depends,
                    true,
                    false
                ),
                Err(DelegationRefusal::HumanOwnerRequired)
            );
            // Human caller with allow_reentry=true succeeds on acyclic graphs.
            assert!(
                check_acyclicity(
                    parent_id,
                    &children,
                    &batch_deps,
                    &nodes,
                    &depends,
                    true,
                    true
                )
                .is_ok()
            );

            // Non-reentry must match brute-force ancestor agent set check.
            let (_, forward, reverse) = build_combined_graph(&nodes, &depends);
            let mut forbidden = BTreeSet::new();
            if let Some(p) = nodes.iter().find(|x| x.thread_id == parent_id)
                && let Some(ref a) = p.assignee_agent_id
            {
                forbidden.insert(a.clone());
            }
            for anc in collect_reachable(parent_id, &reverse) {
                if let Some(x) = nodes.iter().find(|x| x.thread_id == anc)
                    && let Some(ref a) = x.assignee_agent_id
                {
                    forbidden.insert(a.clone());
                }
            }
            let expected_ok = children.iter().all(|c| !forbidden.contains(c))
                && batch_deps
                    .iter()
                    .enumerate()
                    .all(|(i, ds)| ds.iter().all(|&d| children[d] != children[i]));
            let actual_ok = check_acyclicity(
                parent_id,
                &children,
                &batch_deps,
                &nodes,
                &depends,
                false,
                false,
            )
            .is_ok();
            assert_eq!(actual_ok, expected_ok);

            // thread_assign check must reject any target owning an ancestor or descendant.
            let target_thread = RoomId::new(1 + i64::try_from(rng.range(n)).unwrap());
            let candidate = roster[rng.range(roster.len())].clone();
            let collides = collect_reachable(target_thread, &reverse)
                .into_iter()
                .chain(collect_reachable(target_thread, &forward))
                .any(|id| {
                    nodes
                        .iter()
                        .find(|x| x.thread_id == id)
                        .and_then(|x| x.assignee_agent_id.as_ref())
                        == Some(&candidate)
                });
            assert_eq!(
                check_thread_assign_acyclicity(target_thread, &candidate, &nodes, &depends).is_ok(),
                !collides
            );
        }

        // Explicit cyclic depends_on graph must be refused.
        let cyclic_nodes = vec![
            DelegationGraphNode {
                thread_id: RoomId::new(10),
                parent_thread_id: None,
                assignee_agent_id: Some(aid("a")),
                state: DelegationState::Running,
            },
            DelegationGraphNode {
                thread_id: RoomId::new(11),
                parent_thread_id: None,
                assignee_agent_id: Some(aid("b")),
                state: DelegationState::Queued,
            },
        ];
        let cyclic_edges = vec![
            DependsOnEdge {
                dependent: RoomId::new(11),
                dependency: RoomId::new(10),
            },
            DependsOnEdge {
                dependent: RoomId::new(10),
                dependency: RoomId::new(11),
            },
        ];
        assert!(matches!(
            check_thread_assign_acyclicity(
                RoomId::new(10),
                &aid("c"),
                &cyclic_nodes,
                &cyclic_edges
            ),
            Err(DelegationRefusal::DelegationCycle { .. })
        ));
    }

    #[derive(Clone)]
    struct SimNode {
        agent: usize,
        parent: Option<usize>,
        children: Vec<usize>,
        state: DelegationState,
        spawned: bool,
        depth: u8,
    }

    #[test]
    fn property_slot_release_law_deadlock_freedom() {
        let mut rng = Rng::new(0x5107_F3EE_0002);
        let agents = ["a", "b", "c"];

        for trial in 0..250 {
            let cap = if trial % 2 == 0 { 1usize } else { 2usize };
            // Create two independent trees (including cross-tree and same-agent reentry shapes).
            let mut nodes = vec![
                SimNode {
                    agent: 0,
                    parent: None,
                    children: Vec::new(),
                    state: DelegationState::Queued,
                    spawned: false,
                    depth: 0,
                },
                SimNode {
                    agent: 1,
                    parent: None,
                    children: Vec::new(),
                    state: DelegationState::Queued,
                    spawned: false,
                    depth: 0,
                },
            ];

            let mut steps = 0usize;
            while nodes.iter().any(|n| n.state.is_active()) {
                steps += 1;
                assert!(steps < 500, "deadlock detected in trial {trial}");

                // Count running slots per agent (ONLY Running holds a slot).
                let mut running_slots = [0usize; 3];
                for n in &nodes {
                    if n.state.holds_concurrency_slot() {
                        running_slots[n.agent] += 1;
                    }
                }
                for &used in &running_slots {
                    assert!(used <= cap, "slot cap violated: {used} > {cap}");
                }

                // Admit queued nodes when slot free.
                for n in &mut nodes {
                    if n.state == DelegationState::Queued && running_slots[n.agent] < cap {
                        assert!(is_valid_transition(n.state, DelegationState::Running));
                        n.state = DelegationState::Running;
                        running_slots[n.agent] += 1;
                    }
                }

                // Advance one running node deterministically.
                let running_indices: Vec<usize> = nodes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| (n.state == DelegationState::Running).then_some(i))
                    .collect();
                assert!(
                    !running_indices.is_empty(),
                    "livelock/deadlock in trial {trial}"
                );
                let idx = running_indices[rng.range(running_indices.len())];
                if !nodes[idx].spawned && nodes[idx].depth < MAX_DELEGATION_DEPTH && rng.bool() {
                    let child_agent = if trial % 5 == 0 {
                        nodes[idx].agent // Same-agent reentry (allowed by human owner)
                    } else {
                        (nodes[idx].agent + 1 + rng.range(agents.len() - 1)) % agents.len()
                    };
                    let child_idx = nodes.len();
                    let child_depth = nodes[idx].depth + 1;
                    nodes.push(SimNode {
                        agent: child_agent,
                        parent: Some(idx),
                        children: Vec::new(),
                        state: DelegationState::Queued,
                        spawned: false,
                        depth: child_depth,
                    });
                    nodes[idx].children.push(child_idx);
                    nodes[idx].spawned = true;
                    assert!(is_valid_transition(
                        nodes[idx].state,
                        DelegationState::WaitingChildren
                    ));
                    nodes[idx].state = DelegationState::WaitingChildren;
                } else {
                    assert!(is_valid_transition(
                        nodes[idx].state,
                        DelegationState::Completed
                    ));
                    nodes[idx].state = DelegationState::Completed;
                    if let Some(p) = nodes[idx].parent
                        && nodes[p].state == DelegationState::WaitingChildren
                        && nodes[p]
                            .children
                            .iter()
                            .all(|&c| nodes[c].state.is_terminal())
                    {
                        assert!(is_valid_transition(nodes[p].state, DelegationState::Queued));
                        nodes[p].state = DelegationState::Queued;
                    }
                }
            }
        }
    }

    #[test]
    fn property_budget_conservation_and_leaf_only_rollup() {
        let mut rng = Rng::new(0xB0D6_E7C0_0003);
        let mut total_reserved = 0u64;
        let mut total_settled = 0u64;
        let mut total_refunded = 0u64;
        let mut active_holds: Vec<u64> = Vec::new();
        let mut mgr_own = 0u64;
        let mut leaf_own = 0u64;

        for _ in 0..1_000 {
            match rng.range(3) {
                0 => {
                    let amt = 1 + (rng.next_u64() % 500);
                    total_reserved += amt;
                    active_holds.push(amt);
                }
                1 if !active_holds.is_empty() => {
                    let idx = rng.range(active_holds.len());
                    let hold = active_holds.swap_remove(idx);
                    let actual = rng.next_u64() % (hold + 1);
                    let s = settle_hold(hold, actual);
                    assert_eq!(s.settled_cents + s.refunded_cents, s.reserved_cents);
                    assert_eq!(s.overage_cents, 0);
                    total_settled += s.settled_cents;
                    total_refunded += s.refunded_cents;
                    if rng.bool() {
                        leaf_own += s.settled_cents;
                    } else {
                        mgr_own += s.settled_cents;
                    }
                }
                _ if !active_holds.is_empty() => {
                    let idx = rng.range(active_holds.len());
                    let hold = active_holds.swap_remove(idx);
                    let r = refund_hold(hold);
                    assert_eq!(r.settled_cents, 0);
                    assert_eq!(r.refunded_cents, hold);
                    total_refunded += r.refunded_cents;
                }
                _ => {}
            }
            let active_sum: u64 = active_holds.iter().sum();
            assert_eq!(total_reserved, total_settled + total_refunded + active_sum);
        }

        // Verify leaf-only accounting matches supervise::compute_budget_summaries with zero 2x count.
        let mut tree = SupervisionTree::new();
        let mgr_id = crate::supervise::SuperviseAgentId::new("mgr").unwrap();
        let leaf_id = crate::supervise::SuperviseAgentId::new("leaf").unwrap();
        tree.add_agent(AgentNode::new(
            mgr_id.clone(),
            crate::supervise::owner_principal(),
            crate::supervise::RoleTier::Lead,
        ))
        .unwrap();
        tree.add_agent(AgentNode::new(
            leaf_id,
            crate::supervise::Principal::Agent(mgr_id),
            crate::supervise::RoleTier::Specialist,
        ))
        .unwrap();
        let summaries = compute_budget_summaries(
            &tree,
            [
                AgentBudgetInput {
                    id: "mgr",
                    limit_cents: Some(100_000),
                    own_spent_cents: mgr_own,
                },
                AgentBudgetInput {
                    id: "leaf",
                    limit_cents: Some(100_000),
                    own_spent_cents: leaf_own,
                },
            ],
        );
        assert_eq!(summaries["leaf"].own_spent_cents, leaf_own);
        assert_eq!(summaries["mgr"].own_spent_cents, mgr_own);
        assert_eq!(summaries["mgr"].subtree_spent_cents, mgr_own + leaf_own);
        assert!(check_budget_headroom(Some(500), 200, 150, 150, "thread").is_ok());
        assert!(matches!(
            check_budget_headroom(Some(500), 200, 150, 151, "thread"),
            Err(DelegationRefusal::BudgetExceeded {
                available_cents: 150,
                ..
            })
        ));
    }

    #[test]
    fn property_tool_narrowing_lattice_and_fanout_caps() {
        let mut rng = Rng::new(0x7001_1A77_0004);
        let universe = [
            "thread_delegate",
            "thread_read",
            "thread_reply",
            "thread_assign",
            "facts",
            "fact_set",
            "rooms",
            "room_send",
            "agent_send",
            "recall",
            "agent_dm",
            "approval_request",
            "plan_set",
        ];
        let policies = [
            ExecutionPolicy::Interactive,
            ExecutionPolicy::Coding,
            ExecutionPolicy::Guarded,
            ExecutionPolicy::Direct,
        ];
        let runtimes = [
            RuntimeKind::ChatTurn,
            RuntimeKind::GuardedWorker,
            RuntimeKind::CodingRunner,
            RuntimeKind::CloudVm,
        ];
        for _ in 0..500 {
            let mut set_a = BTreeSet::new();
            let mut set_b = BTreeSet::new();
            for tool in universe {
                if rng.bool() {
                    set_a.insert(tool.to_owned());
                }
                if rng.bool() {
                    set_b.insert(tool.to_owned());
                }
            }
            let p = policies[rng.range(policies.len())];
            let r = runtimes[rng.range(runtimes.len())];
            let union: BTreeSet<String> = set_a.union(&set_b).cloned().collect();
            let na = narrow_tools(&set_a, p, r, false);
            let nu = narrow_tools(&union, p, r, false);
            let guest = narrow_tools(&set_a, p, r, true);
            // Monotonicity: A ⊆ A∪B => narrow(A) ⊆ narrow(A∪B).
            assert!(na.is_subset(&nu));
            // Guest containment: narrow_guest(A) ⊆ narrow(A).
            assert!(guest.is_subset(&na));
            // Idempotency: narrow(narrow(A)) == narrow(A).
            assert_eq!(narrow_tools(&na, p, r, false), na);
            assert_eq!(narrow_tools(&guest, p, r, true), guest);
            // Unused import guard for execution identity sanity.
            let _ = ExecutionIdentity {
                actor_agent_id: aid("main"),
                space_id: SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: r,
                policy: p,
                lane: crate::execution::ExecutionLaneKey::DirectDm {
                    room_id: RoomId::MAIN,
                    agent_id: aid("main"),
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            };
        }

        // Fan-out & subtree caps.
        assert_eq!(check_fanout_limits(0, 0, 1, 6), Ok(1));
        assert!(matches!(
            check_fanout_limits(0, 0, 1, 7),
            Err(DelegationRefusal::FanoutPerCallExceeded { .. })
        ));
        assert!(matches!(
            check_fanout_limits(3, 0, 4, 1),
            Err(DelegationRefusal::DepthLimitExceeded { .. })
        ));
        assert!(matches!(
            check_fanout_limits(0, 10, 11, 3),
            Err(DelegationRefusal::DirectActiveChildrenExceeded { .. })
        ));
        assert!(matches!(
            check_fanout_limits(0, 0, 24, 1),
            Err(DelegationRefusal::SubtreeActiveThreadsExceeded { .. })
        ));
    }

    #[test]
    fn transitive_dependents_and_reverse_topological_cascade() {
        let parent_edges = vec![
            (RoomId::new(1), RoomId::new(2)),
            (RoomId::new(1), RoomId::new(3)),
            (RoomId::new(2), RoomId::new(4)),
        ];
        let dep_edges = vec![DependsOnEdge {
            dependent: RoomId::new(5),
            dependency: RoomId::new(2),
        }];
        let deps = collect_transitive_dependents(RoomId::new(2), &dep_edges);
        assert_eq!(deps, vec![RoomId::new(5)]);

        let order = reverse_topological_descendants(RoomId::new(1), &parent_edges, &dep_edges);
        let pos = |id: i64| order.iter().position(|r| r.get() == id).unwrap();
        assert!(pos(4) < pos(2));
        assert!(pos(5) < pos(2));
        assert!(pos(2) < pos(1));
        assert!(pos(3) < pos(1));
        assert_eq!(order.last().copied(), Some(RoomId::new(1)));
    }
}
