//! Canonical zero-I/O live-work and attention projection backed by [`opensecond_supervise`].
//!
//! This module maps OpenSecond's tasks, runs, sessions, and agent hierarchy onto
//! [`opensecond_supervise`] primitives ([`WorkContract`], [`WorkState`], [`SupervisionTree`],
//! [`Surface`], [`agent_surface`], and [`contract_surface`]) so every client reads one pure,
//! server-computed projection for:
//! - thread state (`running`, `waiting`, `ready`, `done`, `failed`),
//! - thread group (`working`, `waiting`, `idle`, `resolved`),
//! - attention surface (`needs_you`, `home_direct`, `team_drawer`),
//! - concise status badge label and single-line status summary.
//!
//! All evaluation is pure, deterministic, and parameterized by an explicit `now: Timestamp`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::LazyLock;

use jiff::Timestamp;
pub use opensecond_supervise::{
    AgentId as SuperviseAgentId, AgentNode, BrakeDecision, BrakeThresholds, BudgetDimension,
    BudgetError, BudgetLimits, BudgetUsage, ContractError, DEFAULT_HARD_BRAKE_PCT,
    DEFAULT_MAX_DEPTH, DEFAULT_PENDING_STALL_SECS, DEFAULT_SOFT_WARN_PCT,
    DEFAULT_WAITING_CHILD_GRACE_SECS, DimensionBreach, EscalationRoute, EscalationTrigger,
    FenceToken, HumanId, ID_MAX_LEN, IdError, Principal, RoleTier, SuperviseError, SupervisionTree,
    Surface, TreeError, VisibilityDecision, VisibilityOverride, VisibilityReason, WatchdogConfig,
    WatchdogFinding, WatchdogReport, WorkBudget, WorkContract, WorkId, WorkLease, WorkState,
    agent_surface, can_transition, check_transition, contract_surface, route_escalation,
    scan_subtrees,
};
use regex::Regex;
use sha2::{Digest as _, Sha256};

use crate::RoomId;
use crate::agents::{Agent, EscalationPolicy, VisibilityMode};
use crate::execution::{Execution, ExecutionPolicy, ExecutionState, FINISHED_SHOWN};
use crate::task::TaskId;
use crate::task::wire::RUNNER_SESSION_PREFIX;

/// Default human root principal identifier for single-owner workspaces.
pub const DEFAULT_OWNER_HUMAN: &str = "owner";

/// Default coordinator agent identifier reporting directly to the human owner.
pub const DEFAULT_AGENT_ID: &str = "main";

/// Default lease duration in seconds used when constructing projected [`WorkContract`]s.
pub const DEFAULT_LEASE_TTL_SECS: u64 = 1_800;

/// Canonical top-level lifecycle status of a unified Thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadStatus {
    /// Open and active (running or ready for the next turn).
    Active,
    /// Waiting on a human decision, approval, or reply.
    NeedsYou,
    /// Completed successfully.
    Done,
    /// Snoozed or deferred until a future date.
    Parked,
    /// Closed, canceled, or archived out of the active workspace.
    Archived,
}

impl ThreadStatus {
    /// Its canonical snake-case wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::NeedsYou => "needs_you",
            Self::Done => "done",
            Self::Parked => "parked",
            Self::Archived => "archived",
        }
    }

    /// Parses a canonical wire word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "active" => Some(Self::Active),
            "needs_you" => Some(Self::NeedsYou),
            "done" => Some(Self::Done),
            "parked" => Some(Self::Parked),
            "archived" => Some(Self::Archived),
            _ => None,
        }
    }
}

impl fmt::Display for ThreadStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Canonical live execution activity indicator for a unified Thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExecutionActivity {
    /// No active turn, runner, or pending prompt.
    Idle,
    /// Active turn or model generation without an explicit tool step.
    Thinking,
    /// Actively executing tool calls, shell commands, watches, or detached runners.
    RunningTools,
    /// Blocked waiting for user input, decision, or approval.
    WaitingInput,
    /// Most recent live execution attempt failed or crashed.
    Error,
}

impl ExecutionActivity {
    /// Its canonical snake-case wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Thinking => "thinking",
            Self::RunningTools => "running_tools",
            Self::WaitingInput => "waiting_input",
            Self::Error => "error",
        }
    }

    /// Parses a canonical wire word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "idle" => Some(Self::Idle),
            "thinking" => Some(Self::Thinking),
            "running_tools" => Some(Self::RunningTools),
            "waiting_input" => Some(Self::WaitingInput),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

impl fmt::Display for ExecutionActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

const TOOL_DOING_PREFIXES: &[&str] = &[
    "running:",
    "tool:",
    "unit:",
    "watching:",
    "reading ",
    "editing ",
    "writing ",
    "searching ",
    "fetching ",
    "browsing ",
    "calling ",
    "executing ",
    "shell:",
    "bash:",
    "command:",
];

fn is_tool_doing_line(doing: Option<&str>) -> bool {
    let Some(trimmed) = doing.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = trimmed.to_ascii_lowercase();
    TOOL_DOING_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// Derives the canonical [`ThreadStatus`] from task/thread/work-contract facts.
#[must_use]
pub fn derive_thread_status(
    status: &str,
    live_state: Option<&str>,
    archived: bool,
    parked: bool,
    has_decision_or_approval: bool,
    work_state: &WorkState,
    surface: AttentionSurface,
) -> ThreadStatus {
    if archived || status == "canceled" {
        return ThreadStatus::Archived;
    }
    if status == "done" || matches!(work_state, WorkState::Done { .. }) {
        return ThreadStatus::Done;
    }
    if status == "waiting"
        || live_state == Some("waiting")
        || has_decision_or_approval
        || matches!(work_state, WorkState::Escalated { .. })
        || surface == AttentionSurface::NeedsYou
    {
        return ThreadStatus::NeedsYou;
    }
    if parked {
        return ThreadStatus::Parked;
    }
    ThreadStatus::Active
}

/// Derives the canonical [`ExecutionActivity`] from status, state, contract, and live clues.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "pure projection over independent status, contract, and live-step facts"
)]
pub fn derive_execution_activity(
    thread_status: ThreadStatus,
    thread_state: ThreadState,
    work_state: &WorkState,
    live_state: Option<&str>,
    has_active_turn: bool,
    active_runner: bool,
    has_tool_step: bool,
    doing: Option<&str>,
) -> ExecutionActivity {
    if thread_status == ThreadStatus::NeedsYou
        || live_state == Some("waiting")
        || matches!(work_state, WorkState::Escalated { .. })
    {
        return ExecutionActivity::WaitingInput;
    }
    if thread_state == ThreadState::Failed
        || matches!(live_state, Some("failed" | "error"))
        || matches!(work_state, WorkState::Failed { .. })
    {
        return ExecutionActivity::Error;
    }
    if thread_state == ThreadState::Running
        || has_active_turn
        || active_runner
        || matches!(
            work_state,
            WorkState::Working { .. } | WorkState::Leased { .. } | WorkState::WaitingChild { .. }
        )
    {
        if has_tool_step || active_runner || is_tool_doing_line(doing) {
            return ExecutionActivity::RunningTools;
        }
        return ExecutionActivity::Thinking;
    }
    ExecutionActivity::Idle
}

/// Canonical section of a room's Threads list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadGroup {
    /// Actively executing or queued work.
    Working,
    /// Waiting on a person's reply or decision.
    Waiting,
    /// Open and at rest (ready for review, stalled, failed, or not started).
    Idle,
    /// Completed, canceled, archived, or finished standalone session.
    Resolved,
}

impl ThreadGroup {
    /// Its canonical snake-case wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Idle => "idle",
            Self::Resolved => "resolved",
        }
    }

    /// Parses a canonical wire word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "working" => Some(Self::Working),
            "waiting" => Some(Self::Waiting),
            "idle" => Some(Self::Idle),
            "resolved" => Some(Self::Resolved),
            _ => None,
        }
    }
}

/// Canonical honest state of a task thread badge and primary action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadState {
    /// Actively running, queued, or carried by an active runner.
    Running,
    /// Waiting on a reply or decision.
    Waiting,
    /// Open and not currently running (idle, stalled, or ready for review).
    Ready,
    /// Done, canceled, or archived.
    Done,
    /// Most recent live attempt failed or crashed.
    Failed,
}

impl ThreadState {
    /// Its canonical snake-case wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Ready => "ready",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    /// Parses a canonical wire word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "running" => Some(Self::Running),
            "waiting" => Some(Self::Waiting),
            "ready" => Some(Self::Ready),
            "done" => Some(Self::Done),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    /// Short badge label corresponding to this state.
    #[must_use]
    pub const fn label(self, plan_complete: bool, archived: bool) -> &'static str {
        match self {
            Self::Running => "Working",
            Self::Waiting => "Needs you",
            Self::Done => {
                if archived {
                    "Archived"
                } else {
                    "Done"
                }
            }
            Self::Failed => "Failed",
            Self::Ready => {
                if plan_complete {
                    "Ready for review"
                } else {
                    "Not running"
                }
            }
        }
    }
}

/// Calm-by-default UI attention surface derived from [`Surface`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AttentionSurface {
    /// Interrupts the Needs-You surface (human escalations only).
    NeedsYou,
    /// Shown directly on the calm home list.
    HomeDirect,
    /// Tucked inside the owning branch lead's team drawer.
    TeamDrawer,
}

impl AttentionSurface {
    /// Its canonical snake-case wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::HomeDirect => "home_direct",
            Self::TeamDrawer => "team_drawer",
        }
    }

    /// Parses a canonical wire word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "needs_you" => Some(Self::NeedsYou),
            "home_direct" => Some(Self::HomeDirect),
            "team_drawer" => Some(Self::TeamDrawer),
            _ => None,
        }
    }

    /// Converts back to [`opensecond_supervise::Surface`].
    #[must_use]
    pub const fn into_surface(self) -> Surface {
        match self {
            Self::NeedsYou => Surface::NeedsYou,
            Self::HomeDirect => Surface::HomeDirect,
            Self::TeamDrawer => Surface::TeamDrawer,
        }
    }
}

impl From<Surface> for AttentionSurface {
    fn from(surface: Surface) -> Self {
        match surface {
            Surface::NeedsYou => Self::NeedsYou,
            Surface::HomeDirect => Self::HomeDirect,
            Surface::TeamDrawer => Self::TeamDrawer,
        }
    }
}

/// Converts a [`Timestamp`] to non-negative Unix seconds, clamped to leave headroom for a lease TTL.
#[must_use]
pub fn timestamp_secs(ts: Timestamp) -> u64 {
    let raw = u64::try_from(ts.as_second()).unwrap_or(0);
    raw.min(u64::MAX - DEFAULT_LEASE_TTL_SECS)
}

/// Sanitizes an arbitrary identifier string into a valid [`opensecond_supervise`] identifier.
fn sanitize_id_segment(raw: &str, max_len: usize, fallback_prefix: &str) -> String {
    if max_len == 0 {
        return String::new();
    }
    let mut cleaned = String::with_capacity(raw.len().min(max_len));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ':' | '/' | '-') {
            cleaned.push(ch);
        } else {
            cleaned.push('-');
        }
    }
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "--");
    }
    let trimmed = cleaned.trim_start_matches(|ch: char| !ch.is_ascii_alphanumeric());
    let mut out = if trimmed.is_empty() {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let digest = Sha256::digest(raw.as_bytes());
        let mut hex = String::with_capacity(16);
        for &byte in digest.iter().take(8) {
            hex.push(char::from(HEX[usize::from(byte >> 4)]));
            hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        format!("{fallback_prefix}-{hex}")
    } else {
        trimmed.to_owned()
    };
    if out.len() > max_len {
        out.truncate(max_len);
    }
    out
}

/// Maps an agent id string into a validated [`SuperviseAgentId`], sanitizing non-conforming labels.
///
/// # Errors
///
/// Returns [`IdError`] if the sanitized identifier still fails validation.
pub fn supervise_agent_id(raw: &str) -> Result<SuperviseAgentId, IdError> {
    if let Ok(direct) = SuperviseAgentId::new(raw) {
        return Ok(direct);
    }
    SuperviseAgentId::new(sanitize_id_segment(raw.trim(), ID_MAX_LEN, "agent"))
}

/// Maps a human owner id string into a validated [`HumanId`], sanitizing non-conforming labels.
///
/// # Errors
///
/// Returns [`IdError`] if the sanitized identifier still fails validation.
pub fn supervise_human_id(raw: &str) -> Result<HumanId, IdError> {
    if let Ok(direct) = HumanId::new(raw) {
        return Ok(direct);
    }
    HumanId::new(sanitize_id_segment(raw.trim(), ID_MAX_LEN, "human"))
}

/// Maps a work id string into a validated [`WorkId`], sanitizing non-conforming labels.
///
/// # Errors
///
/// Returns [`IdError`] if the sanitized identifier still fails validation.
pub fn supervise_work_id(raw: &str) -> Result<WorkId, IdError> {
    if let Ok(direct) = WorkId::new(raw) {
        return Ok(direct);
    }
    WorkId::new(sanitize_id_segment(raw.trim(), ID_MAX_LEN, "work"))
}

/// Default human root principal (`human:owner`).
///
/// # Panics
///
/// Never panics; [`DEFAULT_OWNER_HUMAN`] is a valid compile-time constant identifier.
#[must_use]
pub fn owner_principal() -> Principal {
    #[expect(
        clippy::expect_used,
        reason = "DEFAULT_OWNER_HUMAN is a valid compile-time constant identifier"
    )]
    let id = HumanId::new(DEFAULT_OWNER_HUMAN).expect("valid constant human id");
    Principal::Human(id)
}

/// Default coordinator agent identifier (`main`).
///
/// # Panics
///
/// Never panics; [`DEFAULT_AGENT_ID`] is a valid compile-time constant identifier.
#[must_use]
pub fn default_agent_id() -> SuperviseAgentId {
    #[expect(
        clippy::expect_used,
        reason = "DEFAULT_AGENT_ID is a valid compile-time constant identifier"
    )]
    SuperviseAgentId::new(DEFAULT_AGENT_ID).expect("valid constant agent id")
}

/// Input describing one configured agent when constructing a [`SupervisionTree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SupervisedAgentInput<'a> {
    /// Agent identifier (e.g., `"main"`, `"eng-lead"`, `"qa-bot"`).
    pub id: &'a str,
    /// Optional supervisor agent id; `None` means the agent reports directly to the human owner.
    pub reports_to: Option<&'a str>,
    /// Optional explicit organizational tier; inferred from `id` and `reports_to` when `None`.
    pub role_tier: Option<RoleTier>,
    /// Optional visibility override applied before human-escalation bubbling.
    pub visibility_override: VisibilityOverride,
}

fn default_role_tier(id: &SuperviseAgentId, reports_to: &Principal) -> RoleTier {
    if id.as_str() == DEFAULT_AGENT_ID {
        RoleTier::Chief
    } else if reports_to.is_human() {
        RoleTier::Lead
    } else {
        RoleTier::Specialist
    }
}

/// Builds and strictly validates a [`SupervisionTree`] from OpenSecond agent descriptors.
///
/// The default `"main"` coordinator is always present as a direct report of [`owner_principal`]
/// unless explicitly supplied.
///
/// # Errors
///
/// Returns [`SuperviseError`] on invalid identifiers, duplicate agents, self-reports, unknown
/// supervisors, cycles, or depth overflow beyond [`DEFAULT_MAX_DEPTH`].
pub fn build_supervision_tree<'a>(
    agents: impl IntoIterator<Item = SupervisedAgentInput<'a>>,
) -> Result<SupervisionTree, SuperviseError> {
    let owner = owner_principal();
    let main_id = default_agent_id();
    let mut nodes = Vec::new();
    let mut has_main = false;

    for input in agents {
        let id = supervise_agent_id(input.id)?;
        let reports_to = match input.reports_to.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sup) => Principal::Agent(supervise_agent_id(sup)?),
            None => owner.clone(),
        };
        if id == main_id {
            has_main = true;
        }
        let role_tier = input
            .role_tier
            .unwrap_or_else(|| default_role_tier(&id, &reports_to));
        nodes.push(
            AgentNode::new(id, reports_to, role_tier).with_visibility(input.visibility_override),
        );
    }

    if !has_main {
        nodes.insert(0, AgentNode::new(main_id, owner, RoleTier::Chief));
    }

    Ok(SupervisionTree::from_nodes(DEFAULT_MAX_DEPTH, nodes)?)
}

/// Builds a [`SupervisionTree`] for state projection, gracefully degrading any broken or cyclic
/// edge to a direct report under [`owner_principal`] so read endpoints never fail.
#[must_use]
pub fn build_supervision_tree_for_state<'a>(
    agents: impl IntoIterator<Item = SupervisedAgentInput<'a>>,
) -> SupervisionTree {
    let collected: Vec<SupervisedAgentInput<'a>> = agents.into_iter().collect();
    if let Ok(strict) = build_supervision_tree(collected.iter().copied()) {
        return strict;
    }

    let owner = owner_principal();
    let main_id = default_agent_id();
    let mut tree = SupervisionTree::new();
    let mut seen = BTreeSet::new();
    let mut pending: Vec<AgentNode> = Vec::new();

    for input in collected {
        let Ok(id) = supervise_agent_id(input.id) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let reports_to = match input.reports_to.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sup) => supervise_agent_id(sup).map_or_else(|_| owner.clone(), Principal::Agent),
            None => owner.clone(),
        };
        let role_tier = input
            .role_tier
            .unwrap_or_else(|| default_role_tier(&id, &reports_to));
        pending.push(
            AgentNode::new(id, reports_to, role_tier).with_visibility(input.visibility_override),
        );
    }

    if !seen.contains(&main_id) {
        drop(tree.add_agent(AgentNode::new(main_id, owner.clone(), RoleTier::Chief)));
    }

    // First insert direct reports to the human owner.
    let mut remaining = Vec::new();
    for node in pending {
        if node.reports_to.is_human() {
            drop(tree.add_agent(node));
        } else {
            remaining.push(node);
        }
    }

    // Iteratively attach valid descendants until a fixed point is reached.
    loop {
        let mut next = Vec::new();
        let mut progressed = false;
        for node in remaining {
            if tree.add_agent(node.clone()).is_ok() {
                progressed = true;
            } else {
                next.push(node);
            }
        }
        if !progressed {
            for mut node in next {
                node.reports_to = owner.clone();
                node.role_tier = default_role_tier(&node.id, &node.reports_to);
                drop(tree.add_agent(node));
            }
            break;
        }
        remaining = next;
    }

    tree
}

/// Converts a domain [`Agent`] into a [`SupervisedAgentInput`].
#[must_use]
pub fn agent_to_supervise_input(agent: &Agent) -> SupervisedAgentInput<'_> {
    SupervisedAgentInput {
        id: agent.id.as_str(),
        reports_to: agent
            .reports_to
            .as_ref()
            .map(crate::agents::AgentId::as_str),
        role_tier: None,
        visibility_override: agent.visibility_mode.to_supervise(),
    }
}

/// Strictly validates an agent hierarchy (acyclic, known supervisors, bounded depth).
///
/// # Errors
///
/// Returns [`SuperviseError`] on invalid identifiers, duplicates, self-reports, unknown
/// supervisors, cycles, or depth overflow beyond [`DEFAULT_MAX_DEPTH`].
pub fn validate_agent_hierarchy<'a>(
    agents: impl IntoIterator<Item = SupervisedAgentInput<'a>>,
) -> Result<SupervisionTree, SuperviseError> {
    build_supervision_tree(agents)
}

/// Validates reparenting `agent_id` under `new_reports_to` (`None` = human owner) using
/// [`SupervisionTree::reparent`], rejecting cycles, self-reports, unknown supervisors, and depth
/// overflow.
///
/// Falls back to strict full-graph validation when the existing stored graph already had a
/// degraded edge.
///
/// # Errors
///
/// Returns [`SuperviseError`] if the resulting hierarchy violates any tree invariant.
pub fn validate_reparent<'a>(
    agents: impl IntoIterator<Item = SupervisedAgentInput<'a>>,
    agent_id: &str,
    new_reports_to: Option<&str>,
) -> Result<SupervisionTree, SuperviseError> {
    let collected: Vec<SupervisedAgentInput<'a>> = agents.into_iter().collect();
    let target = supervise_agent_id(agent_id)?;
    let supervisor = match new_reports_to.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sup) => Principal::Agent(supervise_agent_id(sup)?),
        None => owner_principal(),
    };
    if let Ok(mut tree) = build_supervision_tree(collected.iter().copied()) {
        tree.reparent(&target, supervisor)?;
        return Ok(tree);
    }
    let proposed: Vec<SupervisedAgentInput<'_>> = collected
        .into_iter()
        .map(|mut input| {
            if input.id == agent_id {
                input.reports_to = new_reports_to;
            }
            input
        })
        .collect();
    build_supervision_tree(proposed)
}

/// Deterministic budget brake state for an agent or subtree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BudgetStatus {
    /// Rolled-up spend is strictly below 80% of the cap (or uncapped).
    #[default]
    Ok,
    /// Rolled-up spend reached at least 80% and remains below 100%.
    SoftWarn,
    /// Rolled-up spend reached or exceeded 100% of the cap.
    HardBrake,
}

impl BudgetStatus {
    /// Its canonical snake-case wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::SoftWarn => "soft_warn",
            Self::HardBrake => "hard_brake",
        }
    }

    /// Parses a canonical snake-case wire word.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "ok" => Some(Self::Ok),
            "soft_warn" => Some(Self::SoftWarn),
            "hard_brake" => Some(Self::HardBrake),
            _ => None,
        }
    }
}

/// Per-agent cost input for [`compute_budget_summaries`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentBudgetInput<'a> {
    /// Agent identifier.
    pub id: &'a str,
    /// Optional execution budget limit in USD cents (`None` = uncapped).
    pub limit_cents: Option<u64>,
    /// Own accumulated spend in USD cents.
    pub own_spent_cents: u64,
}

/// Computed parent-to-child rolled-up spend and brake state for one agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentBudgetSummary {
    /// Configured budget limit in USD cents (`None` = uncapped).
    pub limit_cents: Option<u64>,
    /// Direct spend recorded on this agent in USD cents.
    pub own_spent_cents: u64,
    /// Rolled-up spend including this agent and every descendant in `tree`.
    pub subtree_spent_cents: u64,
    /// Integer utilization percentage (`0..=999`), or `None` when uncapped.
    pub utilization_pct: Option<u32>,
    /// Brake state derived via [`WorkBudget::evaluate`] with [`BrakeThresholds::default`].
    pub brake: BudgetStatus,
}

/// Evaluates cost utilization and brake status against [`BrakeThresholds::default`].
#[must_use]
pub fn evaluate_cost_budget(
    limit_cents: Option<u64>,
    spent_cents: u64,
) -> (Option<u32>, BudgetStatus) {
    let Some(limit) = limit_cents else {
        return (None, BudgetStatus::Ok);
    };
    let mut budget = WorkBudget::new(BudgetLimits {
        max_tokens: u64::MAX,
        max_cost_cents: limit,
        max_turns: u64::MAX,
        max_duration_secs: u64::MAX,
    });
    budget.own_spent.cost_cents = spent_cents;
    let decision = budget
        .evaluate(&BrakeThresholds::default())
        .unwrap_or(BrakeDecision::Ok);
    let brake = match decision {
        BrakeDecision::Ok => BudgetStatus::Ok,
        BrakeDecision::SoftWarn { .. } => BudgetStatus::SoftWarn,
        BrakeDecision::HardBrake { .. } => BudgetStatus::HardBrake,
    };
    let pct = if limit == 0 {
        if spent_cents > 0 { 100 } else { 0 }
    } else {
        u32::try_from((u128::from(spent_cents) * 100) / u128::from(limit))
            .unwrap_or(u32::MAX)
            .min(999)
    };
    (Some(pct), brake)
}

/// Computes parent-to-child rolled-up spend and brake states for every agent in `inputs`.
#[must_use]
pub fn compute_budget_summaries<'a>(
    tree: &SupervisionTree,
    inputs: impl IntoIterator<Item = AgentBudgetInput<'a>>,
) -> BTreeMap<String, AgentBudgetSummary> {
    let items: Vec<AgentBudgetInput<'a>> = inputs.into_iter().collect();
    let own_by_id: BTreeMap<String, u64> = items
        .iter()
        .map(|item| (item.id.to_owned(), item.own_spent_cents))
        .collect();
    let mut out = BTreeMap::new();
    for item in items {
        let mut subtree = item.own_spent_cents;
        if let Ok(sup_id) = supervise_agent_id(item.id)
            && let Ok(descendants) = tree.subtree_agents(&sup_id)
        {
            for child in descendants {
                if let Some(&child_spent) = own_by_id.get(child.as_str()) {
                    subtree = subtree.saturating_add(child_spent);
                }
            }
        }
        let (utilization_pct, brake) = evaluate_cost_budget(item.limit_cents, subtree);
        out.insert(
            item.id.to_owned(),
            AgentBudgetSummary {
                limit_cents: item.limit_cents,
                own_spent_cents: item.own_spent_cents,
                subtree_spent_cents: subtree,
                utilization_pct,
                brake,
            },
        );
    }
    out
}

/// One live-work fact attributed to a configured agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentWorkFact<'a> {
    /// Agent identifier this item belongs to.
    pub agent_id: &'a str,
    /// Canonical attention surface computed for the item.
    pub surface: AttentionSurface,
    /// Whether the item is currently running or queued.
    pub is_active: bool,
    /// Whether the item is escalated awaiting attention.
    pub is_escalated: bool,
}

/// Per-agent live work rollup and hierarchy counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentWorkSummary {
    /// Count of items requiring the owner's attention (`needs_you`).
    pub needs_you: u32,
    /// Count of items visible on Home (`home_direct`).
    pub home_direct: u32,
    /// Count of items tucked in a team drawer (`team_drawer`).
    pub team_drawer: u32,
    /// Count of escalated items or active escalation flags.
    pub escalated: u32,
    /// Count of actively running or queued items.
    pub active: u32,
    /// Number of immediate direct reports beneath this agent.
    pub direct_reports: u32,
    /// Total number of descendants beneath this agent.
    pub descendants: u32,
}

/// Aggregates per-agent live work summaries from facts, pending owner approvals, and active
/// escalation flags.
#[must_use]
pub fn compute_agent_work_summaries<'a>(
    tree: &SupervisionTree,
    agent_ids: impl IntoIterator<Item = &'a str>,
    facts: impl IntoIterator<Item = AgentWorkFact<'a>>,
    pending_owner_approvals: &BTreeMap<String, u32>,
    escalated_agents: &BTreeSet<String>,
) -> BTreeMap<String, AgentWorkSummary> {
    let mut out = BTreeMap::new();
    for raw_id in agent_ids {
        let (direct_reports, descendants) = if let Ok(id) = supervise_agent_id(raw_id) {
            let direct = u32::try_from(tree.direct_reports_of(&Principal::Agent(id.clone())).len())
                .unwrap_or(u32::MAX);
            let total = tree
                .subtree_agents(&id)
                .map_or(0, |d| u32::try_from(d.len()).unwrap_or(u32::MAX));
            (direct, total)
        } else {
            (0, 0)
        };
        let mut summary = AgentWorkSummary {
            direct_reports,
            descendants,
            ..AgentWorkSummary::default()
        };
        if let Some(&approvals) = pending_owner_approvals.get(raw_id) {
            summary.needs_you = summary.needs_you.saturating_add(approvals);
        }
        if escalated_agents.contains(raw_id) {
            summary.needs_you = summary.needs_you.max(1);
            summary.escalated = summary.escalated.max(1);
        }
        out.insert(raw_id.to_owned(), summary);
    }

    for fact in facts {
        let Some(summary) = out.get_mut(fact.agent_id) else {
            continue;
        };
        match fact.surface {
            AttentionSurface::NeedsYou => summary.needs_you = summary.needs_you.saturating_add(1),
            AttentionSurface::HomeDirect => {
                summary.home_direct = summary.home_direct.saturating_add(1);
            }
            AttentionSurface::TeamDrawer => {
                summary.team_drawer = summary.team_drawer.saturating_add(1);
            }
        }
        if fact.is_active {
            summary.active = summary.active.saturating_add(1);
        }
        if fact.is_escalated {
            summary.escalated = summary.escalated.saturating_add(1);
        }
    }

    out
}

/// Evaluates where an agent-level escalation routes according to `policy`, `manager_blocked`, and
/// `trigger`.
///
/// Hard budget brakes, safety-floor rules, and [`EscalationPolicy::DirectOwner`] always wake the
/// human owner. Under [`EscalationPolicy::OneHop`], a healthy direct manager absorbs the
/// escalation first; if the manager is blocked, it escalates one hop further upward.
///
/// # Errors
///
/// Returns [`SuperviseError`] if `agent_id` is invalid or absent from `tree`.
pub fn evaluate_agent_escalation(
    tree: &SupervisionTree,
    agent_id: &str,
    policy: EscalationPolicy,
    manager_blocked: bool,
    trigger: EscalationTrigger,
) -> Result<EscalationRoute, SuperviseError> {
    let id = supervise_agent_id(agent_id)?;
    let supervisor = tree
        .supervisor_of(&id)
        .cloned()
        .ok_or(TreeError::AgentNotFound { agent: id.clone() })?;
    let work_id = supervise_work_id(&format!("agent:{id}"))?;
    let contract = WorkContract::new(work_id, Principal::Agent(id), supervisor, 0);

    let must_wake_owner = matches!(
        trigger,
        EscalationTrigger::BudgetHardBrake { .. } | EscalationTrigger::SafetyFloor { .. }
    ) || policy == EscalationPolicy::DirectOwner;

    let mut route = if must_wake_owner {
        let policy_rule = match &trigger {
            EscalationTrigger::BudgetHardBrake { .. } => "budget_hard_brake".to_owned(),
            EscalationTrigger::SafetyFloor { policy_rule } => policy_rule.clone(),
            _ => "direct_owner".to_owned(),
        };
        route_escalation(
            tree,
            &contract,
            EscalationTrigger::SafetyFloor { policy_rule },
        )?
    } else if policy == EscalationPolicy::OneHop && manager_blocked {
        let summary = match &trigger {
            EscalationTrigger::Blocked { summary }
            | EscalationTrigger::WatchdogStall { summary }
            | EscalationTrigger::LeadEscalated { summary } => summary.clone(),
            EscalationTrigger::BudgetSoftWarn { .. } => "budget warning escalated".to_owned(),
            EscalationTrigger::BudgetHardBrake { .. } => "budget hard brake".to_owned(),
            EscalationTrigger::SafetyFloor { policy_rule } => policy_rule.clone(),
        };
        route_escalation(
            tree,
            &contract,
            EscalationTrigger::LeadEscalated { summary },
        )?
    } else {
        route_escalation(tree, &contract, trigger.clone())?
    };

    route.trigger = trigger;
    Ok(route)
}

/// Converts a domain [`VisibilityMode`] to [`VisibilityOverride`].
#[must_use]
pub const fn visibility_mode_to_override(mode: VisibilityMode) -> VisibilityOverride {
    mode.to_supervise()
}

/// Canonical placement projection for a single agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProjection {
    /// Target UI attention surface.
    pub surface: AttentionSurface,
    /// Rule from [`opensecond_supervise`] that selected `surface`.
    pub reason: VisibilityReason,
    /// Top-level branch lead hosting the drawer, when applicable.
    pub drawer_lead: Option<String>,
    /// Principal lineage from the agent up to its human root.
    pub lineage: Vec<String>,
}

/// Projects an agent's calm-by-default [`AttentionSurface`] via [`agent_surface`].
///
/// # Errors
///
/// Returns [`SuperviseError`] if the agent identifier is invalid, absent from `tree`, or ancestor
/// resolution fails.
pub fn project_agent(
    tree: &SupervisionTree,
    agent_id: &str,
    has_human_escalation: bool,
) -> Result<AgentProjection, SuperviseError> {
    let id = supervise_agent_id(agent_id)?;
    let decision = agent_surface(tree, &id, has_human_escalation)?;
    Ok(AgentProjection {
        surface: AttentionSurface::from(decision.surface),
        reason: decision.reason,
        drawer_lead: decision.drawer_lead.map(|lead| lead.as_str().to_owned()),
        lineage: decision
            .lineage
            .into_iter()
            .map(|p| p.to_string())
            .collect(),
    })
}

/// Canonical live-work and attention projection computed once in pure Rust.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveWorkProjection {
    /// Underlying [`opensecond_supervise::WorkState`].
    pub work_state: WorkState,
    /// Unified execution list state, or `None` when not shown as live/recent work.
    pub execution_state: Option<ExecutionState>,
    /// Canonical Thread lifecycle status.
    pub thread_status: ThreadStatus,
    /// Canonical live execution activity indicator.
    pub execution_activity: ExecutionActivity,
    /// Canonical task-thread badge state.
    pub thread_state: ThreadState,
    /// Canonical room-threads list group.
    pub thread_group: ThreadGroup,
    /// Canonical calm-by-default attention surface.
    pub surface: AttentionSurface,
    /// Rule that selected `surface`.
    pub visibility_reason: VisibilityReason,
    /// Top-level branch lead hosting the team drawer, when applicable.
    pub drawer_lead: Option<String>,
    /// Concise badge label (e.g., `"Working"`, `"Needs you"`, `"Ready for review"`).
    pub status_label: String,
    /// Concise single-line status summary for lists and rows.
    pub status_summary: String,
    /// Extended quiet thread phase metadata (`Running`, `Waiting for you`, `In CI · n/m`,
    /// `Merging…`, `Blocked`, etc.).
    pub phase: crate::thread_phase::ThreadPhaseMeta,
}

/// Inputs describing a task when calling [`project_task`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent fact projected from the task snapshot"
)]
pub struct TaskProjectionInput<'a> {
    /// Task identifier.
    pub task_id: TaskId,
    /// Optional parent task identifier (marks delegated internal subtasks).
    pub parent_task_id: Option<TaskId>,
    /// Task status word (`todo`, `working`, `waiting`, `done`, `canceled`).
    pub status: &'a str,
    /// Optional live state word (`running`, `queued`, `waiting`, `scheduled`, `failed`, ...).
    pub live_state: Option<&'a str>,
    /// Whether the task is archived.
    pub archived: bool,
    /// Whether the task is parked/snoozed until a future day.
    pub parked: bool,
    /// Whether a pending owner approval is attached to this task/thread.
    pub has_pending_approval: bool,
    /// Whether the backing thread room currently has an active turn running.
    pub room_busy: bool,
    /// Whether an active tool step is currently running in the live stream.
    pub has_tool_step: bool,
    /// Whether the task belongs to the assistant rather than the human owner.
    pub assistant: bool,
    /// Configured agent identifier owning this task (`None` for default `"main"` or owner tasks).
    pub agent_id: Option<&'a str>,
    /// Plan counts `(done, total)`, when a plan exists.
    pub plan: Option<(u32, u32)>,
    /// Current plan step title, when known.
    pub plan_step: Option<&'a str>,
    /// Live activity line, when known.
    pub doing: Option<&'a str>,
    /// Non-turn runner marker (`unit:<name>`, `watch:<id>`), when present.
    pub runner: Option<&'a str>,
    /// Whether an active watch object is attached to the task.
    pub has_watch: bool,
    /// Whether an active session or worker run is attached (`live.run.is_some()`).
    pub has_run: bool,
    /// Whether the task is already known to be carried by an active watch or detached unit runner.
    pub active_runner: bool,
    /// Execution policy, when known.
    pub policy: Option<ExecutionPolicy>,
    /// Human-readable machine label, when known.
    pub place: Option<&'a str>,
    /// Required action text for a waiting task.
    pub action: Option<&'a str>,
    /// Decision question text for a waiting task.
    pub decision_question: Option<&'a str>,
    /// Newest history line on the task.
    pub last: Option<&'a str>,
    /// Reply count on the task's thread room, when known.
    pub replies: Option<u32>,
    /// Child task ids currently blocking this parent task.
    pub waiting_children: Vec<TaskId>,
    /// When the task was closed as done.
    pub done_at: Option<Timestamp>,
    /// When the current live state started.
    pub since: Option<Timestamp>,
    /// Last modification timestamp.
    pub updated: Timestamp,
    /// Whether the task is explicitly blocked (e.g. failed last turn or active plan blocker).
    pub blocked: bool,
    /// What the latest turn status line says it waits on (e.g. `"CI 5/7"`, `"the merge queue"`).
    pub waiting_on: Option<&'a str>,
}

/// Inputs describing a bounded Thread room (with optional Work facet and/or execution lease)
/// when calling [`project_thread`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag represents an independent bounded-thread fact for pure projection"
)]
pub struct ThreadProjectionInput<'a> {
    /// Bounded thread room identifier.
    pub room_id: RoomId,
    /// Optional attached Work facet input.
    pub task: Option<TaskProjectionInput<'a>>,
    /// Optional active execution lease (runner or direct session).
    pub session: Option<SessionProjectionInput<'a>>,
    /// Configured agent identifier owning this thread (`None` for `"main"`).
    pub agent_id: Option<&'a str>,
    /// Whether the bounded room or attached work is archived.
    pub archived: bool,
    /// Whether the thread is parked/snoozed until a future day.
    pub parked: bool,
    /// Whether a pending owner approval targets this thread.
    pub has_pending_approval: bool,
    /// Whether the bounded room currently has an active conversation turn.
    pub room_busy: bool,
    /// Whether an active tool step is currently running in the live stream.
    pub has_tool_step: bool,
    /// Live activity line for the room or turn, when known.
    pub doing: Option<&'a str>,
    /// Preview of the newest message in the thread room, when known.
    pub last_message: Option<&'a str>,
    /// Number of replies in the thread room.
    pub replies: u32,
    /// Last modification timestamp.
    pub updated: Timestamp,
}

/// Inputs describing a standalone runner session when calling [`project_session`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionProjectionInput<'a> {
    /// Session identifier (`r-...`).
    pub session_id: &'a str,
    /// Session status word (`running`, `working`, `busy`, `queued`, `waiting`, `completed`, ...).
    pub status: &'a str,
    /// Pending question text for the person, if any.
    pub question: Option<&'a str>,
    /// Whether the session is the person's own direct session.
    pub direct: bool,
    /// Live activity or status line, when known.
    pub doing: Option<&'a str>,
    /// Human-readable machine label, when known.
    pub place: Option<&'a str>,
    /// When the active turn started.
    pub since: Option<Timestamp>,
    /// When the session last changed.
    pub updated: Timestamp,
}

/// Returns `true` when `runner` names an active detached unit or running/scheduled watch.
#[must_use]
pub fn is_active_runner_marker(runner: Option<&str>, live_state: Option<&str>) -> bool {
    let Some(marker) = runner.map(str::trim) else {
        return false;
    };
    if let Some(unit) = marker.strip_prefix("unit:") {
        return !unit.trim().is_empty();
    }
    if let Some(watch) = marker.strip_prefix("watch:") {
        return !watch.trim().is_empty() && matches!(live_state, Some("running" | "scheduled"));
    }
    false
}

fn minimal_tree() -> SupervisionTree {
    let mut tree = SupervisionTree::new();
    drop(tree.add_agent(AgentNode::new(
        default_agent_id(),
        owner_principal(),
        RoleTier::Chief,
    )));
    tree
}

fn evaluate_contract_surface(
    tree: &SupervisionTree,
    contract: &WorkContract,
) -> VisibilityDecision {
    if let Ok(decision) = contract_surface(tree, contract) {
        return decision;
    }
    let fallback = minimal_tree();
    let owner = match &contract.owner {
        Principal::Human(h) => Principal::Human(h.clone()),
        Principal::Agent(a) if fallback.get(a).is_some() => Principal::Agent(a.clone()),
        Principal::Agent(_) => Principal::Agent(default_agent_id()),
    };
    let supervisor = match &contract.supervisor {
        Principal::Human(h) => Principal::Human(h.clone()),
        Principal::Agent(a) if fallback.get(a).is_some() => Principal::Agent(a.clone()),
        Principal::Agent(_) => owner_principal(),
    };
    let mut normalized = contract.clone();
    normalized.owner = owner;
    normalized.supervisor = supervisor;
    contract_surface(&fallback, &normalized).unwrap_or(VisibilityDecision {
        surface: Surface::HomeDirect,
        reason: VisibilityReason::DirectContract,
        lineage: vec![owner_principal()],
        drawer_lead: None,
    })
}

fn clean_line(raw: Option<&str>) -> Option<String> {
    let collapsed = raw?.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, '#' | '-' | '*' | '>'))
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    // Strip leading numbered list marker like `1. `.
    let stripped = if let Some(dot) = trimmed.find(". ") {
        let prefix = &trimmed[..dot];
        if !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_digit()) {
            trimmed[dot + 2..].trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    (!stripped.is_empty()).then(|| stripped.to_owned())
}

static TRACE_OPENINGS: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(
        clippy::expect_used,
        reason = "compile-time constant regular expression"
    )]
    Regex::new(
        r"(?i)^(created\b|plan\b|ticked\b|step\b|started\b|stopped\b|run\b|moved\b|linked\b|branched\b|parked\b|archived\b|reopened\b|renamed\b|changed the description\b|turned ultra mode\b|note on\b|runner session\b|replied in runner session\b|requested by\b|an? (worker|run)\b.*\b(started|finished|stopped|ended)\b|re-?checked\b|now (to do|todo|working|waiting|done|canceled|cancelled|archived|landed|blocked|ready|in review|in progress|running on|answering with|in)\b|all its subtasks are done\b|filed as a finding\b|looked at\b)",
    )
    .expect("valid trace opening regex")
});

const SYSTEM_WORDS: &[&str] = &[
    "Started",
    "Back to to do",
    "Waiting on the owner",
    "Done",
    "Canceled",
    "Archived by the owner",
    "Unarchived by the owner",
    "Created",
    "Created by OpenSecond",
    "Created by the assistant",
    "A worker started on it",
];

const SYSTEM_PREFIXES: &[&str] = &[
    "Plan set",
    "Plan updated",
    "Ticked",
    "Step ",
    "Created by",
    "Moved to",
    "Run ",
    "Worker ",
    "Session ",
    "Requested by ",
    "Re-checked",
    "Rechecked",
];

fn is_system_moment_text(text: &str) -> bool {
    let trimmed = text.trim();
    SYSTEM_WORDS.contains(&trimmed)
        || SYSTEM_PREFIXES
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
        || TRACE_OPENINGS.is_match(trimmed)
}

fn non_system_last(last: Option<&str>) -> Option<String> {
    let text = last?.trim();
    if text.is_empty() || is_system_moment_text(text) {
        return None;
    }
    clean_line(Some(text))
}

fn resolve_task_principals(
    tree: &SupervisionTree,
    input: &TaskProjectionInput<'_>,
) -> (Principal, Principal, SuperviseAgentId) {
    if !input.assistant {
        return (owner_principal(), owner_principal(), default_agent_id());
    }
    let agent = input
        .agent_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| supervise_agent_id(raw).ok())
        .filter(|id| tree.get(id).is_some())
        .unwrap_or_else(default_agent_id);
    let supervisor = tree
        .supervisor_of(&agent)
        .cloned()
        .unwrap_or_else(owner_principal);
    (Principal::Agent(agent.clone()), supervisor, agent)
}

fn build_task_contract(
    input: &TaskProjectionInput<'_>,
    owner: Principal,
    supervisor: Principal,
    base_secs: u64,
) -> WorkContract {
    let work_id =
        supervise_work_id(&format!("task:{}", input.task_id.get())).unwrap_or_else(|_| {
            #[expect(
                clippy::expect_used,
                reason = "fallback constant work id is always valid"
            )]
            WorkId::new("task:0").expect("valid fallback work id")
        });
    if input.assistant
        && let Some(parent_id) = input.parent_task_id
        && let Ok(parent_work_id) = supervise_work_id(&format!("task:{}", parent_id.get()))
    {
        WorkContract::new_child(work_id, parent_work_id, owner, supervisor, base_secs)
    } else {
        WorkContract::new(work_id, owner, supervisor, base_secs)
    }
}

fn format_task_summary(
    input: &TaskProjectionInput<'_>,
    group: ThreadGroup,
    active_runner: bool,
    plan_complete: bool,
    failed_live: bool,
) -> String {
    match group {
        ThreadGroup::Waiting => clean_line(input.action)
            .or_else(|| clean_line(input.decision_question))
            .or_else(|| clean_line(input.plan_step))
            .or_else(|| clean_line(input.doing))
            .unwrap_or_else(|| "Waiting for your reply".to_owned()),
        ThreadGroup::Working => {
            if active_runner && !input.has_run {
                return clean_line(input.doing)
                    .or_else(|| clean_line(input.plan_step))
                    .unwrap_or_else(|| "Working".to_owned());
            }
            let words = if plan_complete {
                clean_line(input.doing).or_else(|| clean_line(input.plan_step))
            } else {
                clean_line(input.plan_step).or_else(|| clean_line(input.doing))
            }
            .unwrap_or_else(|| "Working".to_owned());
            let progress = input
                .plan
                .filter(|(done, total)| *total > 0 && *done > 0)
                .map(|(done, total)| format!("{done}/{total}"));
            let where_part = if input.policy == Some(ExecutionPolicy::Guarded) {
                None
            } else {
                clean_line(input.place)
            };
            let mut parts = vec![words];
            if let Some(p) = progress {
                parts.push(p);
            }
            if let Some(w) = where_part {
                parts.push(w);
            }
            parts.join(" · ")
        }
        ThreadGroup::Resolved => non_system_last(input.last).unwrap_or_else(|| {
            if input.status == "canceled" {
                "Canceled".to_owned()
            } else if input.archived {
                "Archived".to_owned()
            } else {
                "Done".to_owned()
            }
        }),
        ThreadGroup::Idle => {
            if let Some(said) = non_system_last(input.last) {
                return said;
            }
            if plan_complete {
                return "Ready for review".to_owned();
            }
            if failed_live {
                return "Failed".to_owned();
            }
            if let Some(step) = clean_line(input.plan_step) {
                return format!("Next: {step}");
            }
            if let Some(replies) = input.replies.filter(|&n| n > 0) {
                return if replies == 1 {
                    "1 reply".to_owned()
                } else {
                    format!("{replies} replies")
                };
            }
            "Not started".to_owned()
        }
    }
}

fn apply_waiting_children(
    contract: &mut WorkContract,
    input: &TaskProjectionInput<'_>,
    holder: &SuperviseAgentId,
    base_secs: u64,
    since_secs: u64,
) {
    let children: BTreeSet<WorkId> = input
        .waiting_children
        .iter()
        .filter_map(|id| supervise_work_id(&format!("task:{}", id.get())).ok())
        .collect();
    if !children.is_empty()
        && let Ok(lease) = contract.acquire_lease(holder.clone(), DEFAULT_LEASE_TTL_SECS, base_secs)
    {
        drop(contract.start_work(holder, lease.fence, base_secs));
        drop(contract.wait_for_children(holder, lease.fence, children, since_secs.max(base_secs)));
    }
}

fn apply_task_transition(
    contract: &mut WorkContract,
    input: &TaskProjectionInput<'_>,
    holder: &SuperviseAgentId,
    now: Timestamp,
    flags: (bool, bool, bool, bool),
    times: (u64, u64, u64),
) -> (
    Option<ExecutionState>,
    ThreadState,
    ThreadGroup,
    &'static str,
) {
    let (plan_complete, live_running, live_queued, failed_live) = flags;
    let (base_secs, since_secs, updated_secs) = times;
    if input.status == "canceled" || input.archived {
        drop(contract.cancel_unleased("canceled", updated_secs.max(base_secs)));
        return (
            None,
            ThreadState::Done,
            ThreadGroup::Resolved,
            ThreadState::Done.label(plan_complete, true),
        );
    }
    if input.status == "done" {
        let done_secs = input
            .done_at
            .map_or(updated_secs, timestamp_secs)
            .max(base_secs);
        if let Ok(lease) = contract.acquire_lease(holder.clone(), DEFAULT_LEASE_TTL_SECS, done_secs)
        {
            drop(contract.start_work(holder, lease.fence, done_secs));
            drop(contract.complete(holder, lease.fence, true, done_secs));
        }
        let recent = input
            .done_at
            .is_some_and(|at| now.duration_since(at) < FINISHED_SHOWN);
        return (
            (input.assistant && recent).then_some(ExecutionState::Finished),
            ThreadState::Done,
            ThreadGroup::Resolved,
            ThreadState::Done.label(plan_complete, false),
        );
    }
    if input.status == "waiting" || input.live_state == Some("waiting") {
        return apply_waiting_transition(contract, input, plan_complete, base_secs, since_secs);
    }
    if live_running {
        if let Ok(lease) = contract.acquire_lease(holder.clone(), DEFAULT_LEASE_TTL_SECS, base_secs)
        {
            drop(contract.start_work(holder, lease.fence, since_secs.max(base_secs)));
        }
        return (
            Some(ExecutionState::Running),
            ThreadState::Running,
            ThreadGroup::Working,
            ThreadState::Running.label(plan_complete, false),
        );
    }
    if live_queued {
        drop(contract.acquire_lease(
            holder.clone(),
            DEFAULT_LEASE_TTL_SECS,
            since_secs.max(base_secs),
        ));
        return (
            Some(ExecutionState::Queued),
            ThreadState::Running,
            ThreadGroup::Working,
            ThreadState::Running.label(plan_complete, false),
        );
    }
    if failed_live {
        let reason = clean_line(input.doing)
            .or_else(|| clean_line(input.last))
            .unwrap_or_else(|| "task run failed".to_owned());
        let fail_secs = updated_secs.max(base_secs);
        if let Ok(lease) = contract.acquire_lease(holder.clone(), DEFAULT_LEASE_TTL_SECS, fail_secs)
        {
            drop(contract.fail(holder, lease.fence, reason, fail_secs));
        }
        return (
            (plan_complete && input.assistant).then_some(ExecutionState::Finished),
            ThreadState::Failed,
            ThreadGroup::Idle,
            ThreadState::Failed.label(plan_complete, false),
        );
    }
    if !input.waiting_children.is_empty() {
        apply_waiting_children(contract, input, holder, base_secs, since_secs);
    }
    (
        (plan_complete && input.assistant).then_some(ExecutionState::Finished),
        ThreadState::Ready,
        ThreadGroup::Idle,
        ThreadState::Ready.label(plan_complete, false),
    )
}

fn apply_waiting_transition(
    contract: &mut WorkContract,
    input: &TaskProjectionInput<'_>,
    plan_complete: bool,
    base_secs: u64,
    since_secs: u64,
) -> (
    Option<ExecutionState>,
    ThreadState,
    ThreadGroup,
    &'static str,
) {
    if input.assistant {
        let target = match input.agent_id.map(str::trim).filter(|s| !s.is_empty()) {
            None => owner_principal(),
            Some(raw) => {
                Principal::Agent(supervise_agent_id(raw).unwrap_or_else(|_| default_agent_id()))
            }
        };
        let reason = clean_line(input.action)
            .or_else(|| clean_line(input.decision_question))
            .unwrap_or_else(|| "waiting for reply".to_owned());
        drop(contract.escalate_unleased(target, reason, since_secs.max(base_secs)));
        (
            Some(ExecutionState::Waiting),
            ThreadState::Waiting,
            ThreadGroup::Waiting,
            ThreadState::Waiting.label(plan_complete, false),
        )
    } else {
        let state = if input.status == "waiting" {
            ThreadState::Waiting
        } else {
            ThreadState::Ready
        };
        (
            None,
            state,
            ThreadGroup::Idle,
            state.label(plan_complete, false),
        )
    }
}

/// Projects a task's canonical live-work state, thread group, attention surface, and status
/// summary by driving an [`opensecond_supervise::WorkContract`] and evaluating
/// [`contract_surface`] against `tree`.
#[must_use]
pub fn project_task(
    tree: &SupervisionTree,
    input: &TaskProjectionInput<'_>,
    now: Timestamp,
) -> LiveWorkProjection {
    let plan_complete = input
        .plan
        .is_some_and(|(done, total)| total > 0 && done >= total);
    let active_runner = input.status == "working"
        && (input.active_runner
            || input.has_watch
            || is_active_runner_marker(input.runner, input.live_state));
    let failed_live = matches!(input.live_state, Some("failed" | "error" | "crashed"));
    let open = matches!(input.status, "todo" | "working");
    let live_running = active_runner
        || (open && input.live_state == Some("running") && (!plan_complete || input.has_run));
    let live_queued = !live_running
        && open
        && input.live_state == Some("queued")
        && (!plan_complete || input.has_run);

    let updated_secs = timestamp_secs(input.updated);
    let since_secs = input.since.map_or(updated_secs, timestamp_secs);
    let base_secs = updated_secs.min(since_secs);
    let (owner, supervisor, holder) = resolve_task_principals(tree, input);
    let mut contract = build_task_contract(input, owner, supervisor, base_secs);
    let (execution_state, thread_state, thread_group, status_label) = apply_task_transition(
        &mut contract,
        input,
        &holder,
        now,
        (plan_complete, live_running, live_queued, failed_live),
        (base_secs, since_secs, updated_secs),
    );
    let visibility = evaluate_contract_surface(tree, &contract);
    let surface = AttentionSurface::from(visibility.surface);
    let has_decision_or_approval = input.has_pending_approval || input.decision_question.is_some();
    let thread_status = derive_thread_status(
        input.status,
        input.live_state,
        input.archived,
        input.parked,
        has_decision_or_approval,
        &contract.state,
        surface,
    );
    let has_active_turn = input.room_busy || live_running || live_queued;
    let execution_activity = derive_execution_activity(
        thread_status,
        thread_state,
        &contract.state,
        input.live_state,
        has_active_turn,
        active_runner,
        input.has_tool_step,
        input.doing,
    );
    let status_summary = format_task_summary(
        input,
        thread_group,
        active_runner,
        plan_complete,
        failed_live,
    );
    let phase =
        crate::thread_phase::classify_thread_phase(&crate::thread_phase::ThreadPhaseInput {
            thread_state,
            thread_status,
            live_state: input.live_state,
            archived: input.archived,
            plan_complete,
            blocked: input.blocked,
            waiting_on: input.waiting_on,
            doing: input.doing,
            plan_step: input.plan_step,
        });

    LiveWorkProjection {
        work_state: contract.state,
        execution_state,
        thread_status,
        execution_activity,
        thread_state,
        thread_group,
        surface,
        visibility_reason: visibility.reason,
        drawer_lead: visibility.drawer_lead.map(|lead| lead.as_str().to_owned()),
        status_label: status_label.to_owned(),
        status_summary,
        phase,
    }
}

fn apply_session_transition(
    contract: &mut WorkContract,
    input: &SessionProjectionInput<'_>,
    status: &str,
    holder: &SuperviseAgentId,
    times: (u64, u64, u64),
) -> (
    Option<ExecutionState>,
    ThreadState,
    ThreadGroup,
    &'static str,
    String,
) {
    let (base_secs, since_secs, updated_secs) = times;
    if status == "waiting" || input.question.is_some() {
        let reason = clean_line(input.question)
            .or_else(|| clean_line(input.doing))
            .unwrap_or_else(|| "Waiting for your reply".to_owned());
        drop(contract.escalate_unleased(
            owner_principal(),
            reason.clone(),
            since_secs.max(base_secs),
        ));
        return (
            Some(ExecutionState::Waiting),
            ThreadState::Waiting,
            ThreadGroup::Waiting,
            ThreadState::Waiting.label(false, false),
            reason,
        );
    }
    if matches!(status, "running" | "working" | "busy") {
        if let Ok(lease) = contract.acquire_lease(holder.clone(), DEFAULT_LEASE_TTL_SECS, base_secs)
        {
            drop(contract.start_work(holder, lease.fence, since_secs.max(base_secs)));
        }
        return (
            Some(ExecutionState::Running),
            ThreadState::Running,
            ThreadGroup::Working,
            ThreadState::Running.label(false, false),
            join_two(
                clean_line(input.doing).unwrap_or_else(|| "Working".to_owned()),
                clean_line(input.place),
            ),
        );
    }
    if status == "queued" {
        drop(contract.acquire_lease(
            holder.clone(),
            DEFAULT_LEASE_TTL_SECS,
            since_secs.max(base_secs),
        ));
        return (
            Some(ExecutionState::Queued),
            ThreadState::Running,
            ThreadGroup::Working,
            ThreadState::Running.label(false, false),
            join_two(
                clean_line(input.doing).unwrap_or_else(|| "Queued".to_owned()),
                clean_line(input.place),
            ),
        );
    }
    if matches!(status, "done" | "completed" | "stopped" | "finished") {
        let done_secs = updated_secs.max(base_secs);
        if let Ok(lease) = contract.acquire_lease(holder.clone(), DEFAULT_LEASE_TTL_SECS, done_secs)
        {
            drop(contract.start_work(holder, lease.fence, done_secs));
            drop(contract.complete(holder, lease.fence, true, done_secs));
        }
        return (
            None,
            ThreadState::Done,
            ThreadGroup::Resolved,
            ThreadState::Done.label(false, false),
            "Done".to_owned(),
        );
    }
    if matches!(status, "failed" | "error") {
        let reason = clean_line(input.doing).unwrap_or_else(|| "Failed".to_owned());
        let fail_secs = updated_secs.max(base_secs);
        if let Ok(lease) = contract.acquire_lease(holder.clone(), DEFAULT_LEASE_TTL_SECS, fail_secs)
        {
            drop(contract.fail(holder, lease.fence, reason, fail_secs));
        }
        return (
            None,
            ThreadState::Failed,
            ThreadGroup::Resolved,
            ThreadState::Failed.label(false, false),
            "Failed".to_owned(),
        );
    }
    (
        None,
        ThreadState::Ready,
        ThreadGroup::Idle,
        ThreadState::Ready.label(false, false),
        "Not running".to_owned(),
    )
}

/// Projects a standalone runner session's canonical live-work state, attention surface, and
/// status summary via [`WorkContract`] and [`contract_surface`].
///
/// # Panics
///
/// Never panics; the fallback constant work identifier is always valid.
#[must_use]
pub fn project_session(
    tree: &SupervisionTree,
    input: &SessionProjectionInput<'_>,
    _now: Timestamp,
) -> LiveWorkProjection {
    let status = input.status.to_ascii_lowercase();
    let updated_secs = timestamp_secs(input.updated);
    let since_secs = input.since.map_or(updated_secs, timestamp_secs);
    let base_secs = updated_secs.min(since_secs);
    let owner = if input.direct {
        owner_principal()
    } else {
        Principal::Agent(default_agent_id())
    };
    let supervisor = owner_principal();
    let holder = default_agent_id();
    let work_id =
        supervise_work_id(&format!("session:{}", input.session_id)).unwrap_or_else(|_| {
            supervise_work_id("session:unknown").unwrap_or_else(|_| {
                #[expect(
                    clippy::expect_used,
                    reason = "fallback constant work id is always valid"
                )]
                WorkId::new("session-0").expect("valid fallback session work id")
            })
        });
    let mut contract = WorkContract::new(work_id, owner, supervisor, base_secs);
    let (execution_state, thread_state, thread_group, status_label, status_summary) =
        apply_session_transition(
            &mut contract,
            input,
            &status,
            &holder,
            (base_secs, since_secs, updated_secs),
        );
    let visibility = evaluate_contract_surface(tree, &contract);
    let surface = AttentionSurface::from(visibility.surface);
    let has_question = input.question.is_some();
    let thread_status = derive_thread_status(
        &status,
        Some(&status),
        false,
        false,
        has_question,
        &contract.state,
        surface,
    );
    let has_active_turn = matches!(status.as_str(), "running" | "working" | "busy" | "queued");
    let execution_activity = derive_execution_activity(
        thread_status,
        thread_state,
        &contract.state,
        Some(&status),
        has_active_turn,
        false,
        false,
        input.doing,
    );

    let phase =
        crate::thread_phase::classify_thread_phase(&crate::thread_phase::ThreadPhaseInput {
            thread_state,
            thread_status,
            live_state: Some(&status),
            archived: false,
            plan_complete: false,
            blocked: false,
            waiting_on: None,
            doing: input.doing,
            plan_step: None,
        });

    LiveWorkProjection {
        work_state: contract.state,
        execution_state,
        thread_status,
        execution_activity,
        thread_state,
        thread_group,
        surface,
        visibility_reason: visibility.reason,
        drawer_lead: visibility.drawer_lead.map(|lead| lead.as_str().to_owned()),
        status_label: status_label.to_owned(),
        status_summary,
        phase,
    }
}

fn resolve_thread_principals(
    tree: &SupervisionTree,
    agent_id: Option<&str>,
) -> (Principal, Principal, SuperviseAgentId) {
    let owner_agent = match agent_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => supervise_agent_id(raw).unwrap_or_else(|_| default_agent_id()),
        None => default_agent_id(),
    };
    let supervisor = tree
        .get(&owner_agent)
        .map_or_else(owner_principal, |node| node.reports_to.clone());
    (
        Principal::Agent(owner_agent.clone()),
        supervisor,
        owner_agent,
    )
}

fn merge_thread_with_session(
    base: LiveWorkProjection,
    session_proj: LiveWorkProjection,
    input: &ThreadProjectionInput<'_>,
) -> LiveWorkProjection {
    let session_live = session_proj
        .execution_state
        .is_some_and(ExecutionState::is_live);
    let session_waiting = session_proj.thread_status == ThreadStatus::NeedsYou;
    if base.thread_status == ThreadStatus::Archived || base.thread_status == ThreadStatus::Done {
        return base;
    }
    if base.thread_status == ThreadStatus::NeedsYou {
        return base;
    }
    if session_waiting {
        return LiveWorkProjection {
            work_state: session_proj.work_state,
            execution_state: Some(ExecutionState::Waiting),
            thread_status: ThreadStatus::NeedsYou,
            execution_activity: ExecutionActivity::WaitingInput,
            thread_state: ThreadState::Waiting,
            thread_group: ThreadGroup::Waiting,
            surface: session_proj.surface,
            visibility_reason: session_proj.visibility_reason,
            drawer_lead: session_proj.drawer_lead.or(base.drawer_lead),
            status_label: session_proj.status_label,
            status_summary: session_proj.status_summary,
            phase: session_proj.phase,
        };
    }
    if session_live && base.thread_state != ThreadState::Running {
        let doing = input.session.as_ref().and_then(|s| s.doing).or(input.doing);
        let execution_activity = derive_execution_activity(
            ThreadStatus::Active,
            ThreadState::Running,
            &session_proj.work_state,
            Some("running"),
            true,
            false,
            input.has_tool_step,
            doing,
        );
        return LiveWorkProjection {
            work_state: session_proj.work_state,
            execution_state: session_proj.execution_state,
            thread_status: ThreadStatus::Active,
            execution_activity,
            thread_state: ThreadState::Running,
            thread_group: ThreadGroup::Working,
            surface: base.surface,
            visibility_reason: base.visibility_reason,
            drawer_lead: base.drawer_lead,
            status_label: session_proj.status_label,
            status_summary: session_proj.status_summary,
            phase: session_proj.phase,
        };
    }
    if base.thread_state == ThreadState::Running
        && session_proj.execution_activity == ExecutionActivity::RunningTools
    {
        return LiveWorkProjection {
            execution_activity: ExecutionActivity::RunningTools,
            ..base
        };
    }
    base
}

/// Projects a bounded Thread room (work-backed, session-leased, or discussion-only) onto one
/// canonical [`LiveWorkProjection`] using [`WorkContract`] and [`contract_surface`] against `tree`.
///
/// # Panics
///
/// Never in practice; uses a constant fallback [`WorkId`] if the formatted room id is rejected.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "single cohesive projection dispatch across task, session, and discussion threads"
)]
pub fn project_thread(
    tree: &SupervisionTree,
    input: &ThreadProjectionInput<'_>,
    now: Timestamp,
) -> LiveWorkProjection {
    if let Some(mut task_input) = input.task.clone() {
        task_input.archived = task_input.archived || input.archived;
        task_input.parked = task_input.parked || input.parked;
        task_input.has_pending_approval =
            task_input.has_pending_approval || input.has_pending_approval;
        task_input.room_busy = task_input.room_busy || input.room_busy;
        task_input.has_tool_step = task_input.has_tool_step || input.has_tool_step;
        if task_input.doing.is_none() {
            task_input.doing = input.doing;
        }
        if task_input.agent_id.is_none() {
            task_input.agent_id = input.agent_id;
        }
        if task_input.replies.is_none() {
            task_input.replies = Some(input.replies);
        }
        let base = project_task(tree, &task_input, now);
        if let Some(session_input) = input.session.as_ref() {
            let sess_proj = project_session(tree, session_input, now);
            return merge_thread_with_session(base, sess_proj, input);
        }
        return base;
    }

    if let Some(session_input) = input.session.as_ref() {
        let mut sess_proj = project_session(tree, session_input, now);
        if input.archived {
            sess_proj.thread_status = ThreadStatus::Archived;
            sess_proj.thread_state = ThreadState::Done;
            sess_proj.thread_group = ThreadGroup::Resolved;
            sess_proj.execution_activity = ExecutionActivity::Idle;
            ThreadState::Done
                .label(false, true)
                .clone_into(&mut sess_proj.status_label);
        } else if input.has_pending_approval {
            sess_proj.thread_status = ThreadStatus::NeedsYou;
            sess_proj.thread_state = ThreadState::Waiting;
            sess_proj.thread_group = ThreadGroup::Waiting;
            sess_proj.execution_activity = ExecutionActivity::WaitingInput;
            sess_proj.surface = AttentionSurface::NeedsYou;
            ThreadState::Waiting
                .label(false, false)
                .clone_into(&mut sess_proj.status_label);
        } else if input.parked && sess_proj.thread_status == ThreadStatus::Active {
            sess_proj.thread_status = ThreadStatus::Parked;
            sess_proj.execution_activity = ExecutionActivity::Idle;
        } else if input.room_busy && sess_proj.thread_status == ThreadStatus::Active {
            sess_proj.thread_state = ThreadState::Running;
            sess_proj.thread_group = ThreadGroup::Working;
            sess_proj.execution_activity = derive_execution_activity(
                ThreadStatus::Active,
                ThreadState::Running,
                &sess_proj.work_state,
                Some("running"),
                true,
                false,
                input.has_tool_step,
                input.doing.or(session_input.doing),
            );
            ThreadState::Running
                .label(false, false)
                .clone_into(&mut sess_proj.status_label);
        } else if input.has_tool_step && sess_proj.thread_state == ThreadState::Running {
            sess_proj.execution_activity = ExecutionActivity::RunningTools;
        }
        sess_proj.phase =
            crate::thread_phase::classify_thread_phase(&crate::thread_phase::ThreadPhaseInput {
                thread_state: sess_proj.thread_state,
                thread_status: sess_proj.thread_status,
                live_state: input
                    .room_busy
                    .then_some("running")
                    .or(Some(session_input.status)),
                archived: input.archived,
                plan_complete: false,
                blocked: false,
                waiting_on: None,
                doing: input.doing.or(session_input.doing),
                plan_step: None,
            });
        return sess_proj;
    }

    let updated_secs = timestamp_secs(input.updated);
    let (owner, supervisor, holder) = resolve_thread_principals(tree, input.agent_id);
    let work_id =
        supervise_work_id(&format!("thread:{}", input.room_id.get())).unwrap_or_else(|_| {
            #[expect(
                clippy::expect_used,
                reason = "fallback constant work id is always valid"
            )]
            WorkId::new("thread:0").expect("valid fallback thread work id")
        });
    let mut contract = WorkContract::new(work_id, owner, supervisor, updated_secs);
    let (execution_state, thread_state, thread_group, status_label, status_summary) = if input
        .archived
    {
        drop(contract.cancel_unleased("archived", updated_secs));
        (
            None,
            ThreadState::Done,
            ThreadGroup::Resolved,
            ThreadState::Done.label(false, true),
            "Archived".to_owned(),
        )
    } else if input.has_pending_approval {
        drop(contract.escalate_unleased(owner_principal(), "waiting for approval", updated_secs));
        (
            Some(ExecutionState::Waiting),
            ThreadState::Waiting,
            ThreadGroup::Waiting,
            ThreadState::Waiting.label(false, false),
            "Waiting for approval".to_owned(),
        )
    } else if input.room_busy {
        if let Ok(lease) =
            contract.acquire_lease(holder.clone(), DEFAULT_LEASE_TTL_SECS, updated_secs)
        {
            drop(contract.start_work(&holder, lease.fence, updated_secs));
        }
        (
            Some(ExecutionState::Running),
            ThreadState::Running,
            ThreadGroup::Working,
            ThreadState::Running.label(false, false),
            clean_line(input.doing).unwrap_or_else(|| "Working".to_owned()),
        )
    } else {
        let summary = clean_line(input.last_message).unwrap_or_else(|| {
            if input.replies == 0 {
                "New thread".to_owned()
            } else if input.replies == 1 {
                "1 reply".to_owned()
            } else {
                format!("{} replies", input.replies)
            }
        });
        (
            None,
            ThreadState::Ready,
            ThreadGroup::Idle,
            ThreadState::Ready.label(false, false),
            summary,
        )
    };
    let visibility = evaluate_contract_surface(tree, &contract);
    let surface = AttentionSurface::from(visibility.surface);
    let thread_status = derive_thread_status(
        if input.archived { "canceled" } else { "todo" },
        input.room_busy.then_some("running"),
        input.archived,
        input.parked,
        input.has_pending_approval,
        &contract.state,
        surface,
    );
    let execution_activity = derive_execution_activity(
        thread_status,
        thread_state,
        &contract.state,
        input.room_busy.then_some("running"),
        input.room_busy,
        false,
        input.has_tool_step,
        input.doing,
    );

    let phase =
        crate::thread_phase::classify_thread_phase(&crate::thread_phase::ThreadPhaseInput {
            thread_state,
            thread_status,
            live_state: input.room_busy.then_some("running"),
            archived: input.archived,
            plan_complete: false,
            blocked: false,
            waiting_on: None,
            doing: input.doing,
            plan_step: None,
        });

    LiveWorkProjection {
        work_state: contract.state,
        execution_state,
        thread_status,
        execution_activity,
        thread_state,
        thread_group,
        surface,
        visibility_reason: visibility.reason,
        drawer_lead: visibility.drawer_lead.map(|lead| lead.as_str().to_owned()),
        status_label: status_label.to_owned(),
        status_summary,
        phase,
    }
}

fn join_two(head: String, tail: Option<String>) -> String {
    match tail {
        Some(extra) => format!("{head} · {extra}"),
        None => head,
    }
}

/// Optional task context attached when projecting a post-fold [`Execution`].
#[derive(Clone, Copy, Debug, Default)]
pub struct ExecutionProjectionContext<'a> {
    /// Parent task id for delegated subtasks.
    pub parent_task_id: Option<TaskId>,
    /// Configured agent id owning the task, if any.
    pub agent_id: Option<&'a str>,
    /// Whether the task is actively carried by a watch or detached unit runner.
    pub active_runner: bool,
    /// Whether the task has an active attached session or worker run.
    pub has_run: bool,
    /// Whether the task belongs to the assistant rather than the human owner.
    pub assistant: Option<bool>,
    /// Action text for waiting tasks.
    pub action: Option<&'a str>,
    /// Decision question text for waiting tasks.
    pub decision_question: Option<&'a str>,
    /// Completion timestamp for closed tasks.
    pub done_at: Option<Timestamp>,
    /// Newest history line on the task.
    pub last: Option<&'a str>,
}

/// Projects a finalized (post-session-fold) [`Execution`] through [`project_task`] or
/// [`project_session`] so unified execution rows always reflect the folded state, policy, step,
/// and device.
#[must_use]
pub fn project_execution(
    tree: &SupervisionTree,
    exec: &Execution,
    ctx: &ExecutionProjectionContext<'_>,
    now: Timestamp,
) -> LiveWorkProjection {
    if let Some(task_id) = exec.task
        && exec.id.starts_with("task:")
    {
        let (status, live_state) = match exec.state {
            ExecutionState::Running => ("working", Some("running")),
            ExecutionState::Queued => ("todo", Some("queued")),
            ExecutionState::Waiting => ("waiting", Some("waiting")),
            ExecutionState::Finished => {
                if ctx.done_at.is_some() {
                    ("done", Some("done"))
                } else {
                    ("working", None)
                }
            }
        };
        let assistant = ctx.assistant.unwrap_or_else(|| {
            exec.policy == ExecutionPolicy::Guarded
                || exec
                    .session
                    .as_deref()
                    .is_some_and(|s| s.starts_with(RUNNER_SESSION_PREFIX))
        });
        let has_run = ctx.has_run || (exec.session.is_some() && exec.state.is_live());
        let plan_complete = exec.plan.is_some_and(|(d, t)| t > 0 && d >= t);
        let input = TaskProjectionInput {
            task_id,
            parent_task_id: ctx.parent_task_id,
            status,
            live_state,
            archived: false,
            parked: false,
            has_pending_approval: false,
            room_busy: false,
            has_tool_step: false,
            assistant,
            agent_id: ctx.agent_id,
            plan: exec.plan,
            plan_step: if plan_complete {
                None
            } else {
                exec.step.as_deref()
            },
            doing: exec.step.as_deref(),
            runner: None,
            has_watch: false,
            has_run,
            active_runner: ctx.active_runner,
            policy: Some(exec.policy),
            place: exec.place.as_deref(),
            action: ctx.action,
            decision_question: ctx.decision_question,
            last: ctx.last,
            replies: None,
            waiting_children: Vec::new(),
            done_at: ctx.done_at,
            since: exec.since,
            updated: exec.updated,
            blocked: false,
            waiting_on: None,
        };
        return project_task(tree, &input, now);
    }

    let session_id = exec
        .session
        .as_deref()
        .or_else(|| exec.id.strip_prefix("session:"))
        .unwrap_or(exec.id.as_str());
    let status = match exec.state {
        ExecutionState::Running => "running",
        ExecutionState::Queued => "queued",
        ExecutionState::Waiting => "waiting",
        ExecutionState::Finished => "completed",
    };
    project_session(
        tree,
        &SessionProjectionInput {
            session_id,
            status,
            question: (exec.state == ExecutionState::Waiting).then_some("Waiting for your reply"),
            direct: exec.policy == ExecutionPolicy::Direct,
            doing: exec.step.as_deref(),
            place: exec.place.as_deref(),
            since: exec.since,
            updated: exec.updated,
        },
        now,
    )
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;

    fn at(minutes: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH
            .checked_add(SignedDuration::from_mins(minutes))
            .unwrap_or(Timestamp::UNIX_EPOCH)
    }

    fn base_task_input(
        status: &'static str,
        live_state: Option<&'static str>,
    ) -> TaskProjectionInput<'static> {
        TaskProjectionInput {
            task_id: TaskId::new(12),
            parent_task_id: None,
            status,
            live_state,
            archived: false,
            parked: false,
            has_pending_approval: false,
            room_busy: false,
            has_tool_step: false,
            assistant: true,
            agent_id: None,
            plan: None,
            plan_step: None,
            doing: None,
            runner: None,
            has_watch: false,
            has_run: false,
            active_runner: false,
            policy: Some(ExecutionPolicy::Guarded),
            place: None,
            action: None,
            decision_question: None,
            last: None,
            replies: None,
            waiting_children: Vec::new(),
            done_at: None,
            since: None,
            updated: at(60),
            blocked: false,
            waiting_on: None,
        }
    }

    fn sample_tree() -> SupervisionTree {
        build_supervision_tree([
            SupervisedAgentInput {
                id: "eng-lead",
                reports_to: None,
                role_tier: Some(RoleTier::Lead),
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "qa-bot",
                reports_to: Some("eng-lead"),
                role_tier: Some(RoleTier::Specialist),
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "lint-bot",
                reports_to: Some("qa-bot"),
                role_tier: Some(RoleTier::Specialist),
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "fmt-bot",
                reports_to: Some("lint-bot"),
                role_tier: Some(RoleTier::Specialist),
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "pinned-bot",
                reports_to: Some("eng-lead"),
                role_tier: Some(RoleTier::Specialist),
                visibility_override: VisibilityOverride::Pinned,
            },
            SupervisedAgentInput {
                id: "hidden-lead",
                reports_to: None,
                role_tier: Some(RoleTier::Lead),
                visibility_override: VisibilityOverride::Hidden,
            },
        ])
        .unwrap()
    }

    #[test]
    fn supervision_tree_enforces_hierarchy_overrides_and_escalation_bubbling() {
        let tree = sample_tree();

        assert_eq!(
            project_agent(&tree, "main", false).unwrap().surface,
            AttentionSurface::HomeDirect
        );
        assert_eq!(
            project_agent(&tree, "eng-lead", false).unwrap().surface,
            AttentionSurface::HomeDirect
        );
        for specialist in ["qa-bot", "lint-bot", "fmt-bot"] {
            let proj = project_agent(&tree, specialist, false).unwrap();
            assert_eq!(proj.surface, AttentionSurface::TeamDrawer, "{specialist}");
            assert_eq!(proj.drawer_lead.as_deref(), Some("eng-lead"));
            let escalated = project_agent(&tree, specialist, true).unwrap();
            assert_eq!(escalated.surface, AttentionSurface::NeedsYou);
            assert_eq!(escalated.reason, VisibilityReason::HumanEscalation);
        }
        assert_eq!(
            project_agent(&tree, "pinned-bot", false).unwrap().surface,
            AttentionSurface::HomeDirect
        );
        let hidden = project_agent(&tree, "hidden-lead", false).unwrap();
        assert_eq!(hidden.surface, AttentionSurface::TeamDrawer);
        assert_eq!(hidden.reason, VisibilityReason::HiddenOverride);
        assert_eq!(
            project_agent(&tree, "hidden-lead", true).unwrap().surface,
            AttentionSurface::NeedsYou
        );
    }

    #[test]
    fn strict_tree_builder_rejects_cycles_self_reports_unknown_and_depth_overflow() {
        assert!(
            build_supervision_tree([SupervisedAgentInput {
                id: "self-bot",
                reports_to: Some("self-bot"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            }])
            .is_err()
        );

        assert!(
            build_supervision_tree([
                SupervisedAgentInput {
                    id: "a",
                    reports_to: Some("b"),
                    role_tier: None,
                    visibility_override: VisibilityOverride::Auto,
                },
                SupervisedAgentInput {
                    id: "b",
                    reports_to: Some("a"),
                    role_tier: None,
                    visibility_override: VisibilityOverride::Auto,
                },
            ])
            .is_err()
        );

        assert!(
            build_supervision_tree([SupervisedAgentInput {
                id: "orphan",
                reports_to: Some("missing-lead"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            }])
            .is_err()
        );

        assert!(
            build_supervision_tree([
                SupervisedAgentInput {
                    id: "d1",
                    reports_to: None,
                    role_tier: None,
                    visibility_override: VisibilityOverride::Auto
                },
                SupervisedAgentInput {
                    id: "d2",
                    reports_to: Some("d1"),
                    role_tier: None,
                    visibility_override: VisibilityOverride::Auto
                },
                SupervisedAgentInput {
                    id: "d3",
                    reports_to: Some("d2"),
                    role_tier: None,
                    visibility_override: VisibilityOverride::Auto
                },
                SupervisedAgentInput {
                    id: "d4",
                    reports_to: Some("d3"),
                    role_tier: None,
                    visibility_override: VisibilityOverride::Auto
                },
                SupervisedAgentInput {
                    id: "d5",
                    reports_to: Some("d4"),
                    role_tier: None,
                    visibility_override: VisibilityOverride::Auto
                },
            ])
            .is_err()
        );
    }

    #[test]
    fn tolerant_tree_builder_degrades_cycles_and_orphans_to_home_direct() {
        // Tolerant builder keeps /api/state healthy even with cyclic/orphaned rows.
        let degraded = build_supervision_tree_for_state([
            SupervisedAgentInput {
                id: "a",
                reports_to: Some("b"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "b",
                reports_to: Some("a"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "orphan",
                reports_to: Some("missing"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
        ]);
        assert_eq!(
            project_agent(&degraded, "main", false).unwrap().surface,
            AttentionSurface::HomeDirect
        );
        assert_eq!(
            project_agent(&degraded, "a", false).unwrap().surface,
            AttentionSurface::HomeDirect
        );
        assert_eq!(
            project_agent(&degraded, "b", false).unwrap().surface,
            AttentionSurface::HomeDirect
        );
        assert_eq!(
            project_agent(&degraded, "orphan", false).unwrap().surface,
            AttentionSurface::HomeDirect
        );
    }

    #[test]
    fn task_scenarios_map_cleanly_through_work_contract_and_surface() {
        let tree = sample_tree();
        let now = at(100);

        // Active run past plan completion stays Working.
        let mut active_complete = base_task_input("working", Some("running"));
        active_complete.plan = Some((6, 6));
        active_complete.has_run = true;
        active_complete.doing = Some("Verifying final checks");
        let p = project_task(&tree, &active_complete, now);
        assert_eq!(p.work_state.name(), "working");
        assert_eq!(p.execution_state, Some(ExecutionState::Running));
        assert_eq!(p.thread_state, ThreadState::Running);
        assert_eq!(p.thread_group, ThreadGroup::Working);
        assert_eq!(p.surface, AttentionSurface::HomeDirect);
        assert_eq!(p.status_label, "Working");
        assert_eq!(p.status_summary, "Verifying final checks · 6/6");

        // Stale overlay over a complete plan drops to Pending / Ready for review / Idle.
        let mut stale = base_task_input("working", Some("running"));
        stale.plan = Some((5, 5));
        let p = project_task(&tree, &stale, now);
        assert_eq!(p.work_state.name(), "pending");
        assert_eq!(p.execution_state, Some(ExecutionState::Finished));
        assert_eq!(p.thread_state, ThreadState::Ready);
        assert_eq!(p.thread_group, ThreadGroup::Idle);
        assert_eq!(p.status_label, "Ready for review");
        assert_eq!(p.status_summary, "Ready for review");

        // Active watch and unit runners stay Working.
        let mut watched = base_task_input("working", Some("scheduled"));
        watched.runner = Some("watch:7");
        watched.doing = Some("Watching: CI pipeline");
        watched.plan = Some((4, 4));
        let p = project_task(&tree, &watched, now);
        assert_eq!(p.work_state.name(), "working");
        assert_eq!(p.thread_group, ThreadGroup::Working);
        assert_eq!(p.status_summary, "Watching: CI pipeline");

        // Queued task maps to Leased / Working.
        let queued = base_task_input("todo", Some("queued"));
        let p = project_task(&tree, &queued, now);
        assert_eq!(p.work_state.name(), "leased");
        assert_eq!(p.execution_state, Some(ExecutionState::Queued));
        assert_eq!(p.thread_group, ThreadGroup::Working);

        // Assistant waiting escalates to Human -> NeedsYou.
        let mut waiting = base_task_input("waiting", None);
        waiting.decision_question = Some("Approve release notes?");
        let p = project_task(&tree, &waiting, now);
        assert_eq!(p.work_state.name(), "escalated");
        assert_eq!(p.surface, AttentionSurface::NeedsYou);
        assert_eq!(p.thread_group, ThreadGroup::Waiting);
        assert_eq!(p.status_summary, "Approve release notes?");

        // Delegated internal subtask runs in TeamDrawer, escalates to NeedsYou on human wait.
        let mut child_running = base_task_input("working", Some("running"));
        child_running.parent_task_id = Some(TaskId::new(1));
        child_running.agent_id = Some("qa-bot");
        let p = project_task(&tree, &child_running, now);
        assert_eq!(p.surface, AttentionSurface::TeamDrawer);
        assert_eq!(p.drawer_lead.as_deref(), Some("eng-lead"));

        let mut child_human_wait = child_running.clone();
        child_human_wait.status = "waiting";
        child_human_wait.agent_id = None;
        let p = project_task(&tree, &child_human_wait, now);
        assert_eq!(p.surface, AttentionSurface::NeedsYou);

        // Configured agent waiting on its own agent stays off NeedsYou.
        let mut agent_wait = base_task_input("waiting", None);
        agent_wait.agent_id = Some("eng-lead");
        let p = project_task(&tree, &agent_wait, now);
        assert_eq!(p.work_state.name(), "escalated");
        assert_eq!(p.surface, AttentionSurface::HomeDirect);

        // Owner's own waiting task stays Pending / Idle / HomeDirect.
        let mut owner_wait = base_task_input("waiting", None);
        owner_wait.assistant = false;
        let p = project_task(&tree, &owner_wait, now);
        assert_eq!(p.work_state.name(), "pending");
        assert_eq!(p.execution_state, None);
        assert_eq!(p.thread_group, ThreadGroup::Idle);
        assert_eq!(p.surface, AttentionSurface::HomeDirect);

        // WaitingChild state when blocked on children.
        let mut waiting_child = base_task_input("working", Some("between"));
        waiting_child.waiting_children = vec![TaskId::new(15), TaskId::new(16)];
        let p = project_task(&tree, &waiting_child, now);
        assert_eq!(p.work_state.name(), "waiting_child");
        assert_eq!(p.thread_group, ThreadGroup::Idle);

        // Failed state.
        let failed = base_task_input("working", Some("crashed"));
        let p = project_task(&tree, &failed, now);
        assert_eq!(p.work_state.name(), "failed");
        assert_eq!(p.thread_state, ThreadState::Failed);
        assert_eq!(p.thread_group, ThreadGroup::Idle);
        assert_eq!(p.status_label, "Failed");

        // Done recent vs old.
        let mut done_recent = base_task_input("done", Some("done"));
        done_recent.done_at = Some(at(85));
        let p = project_task(&tree, &done_recent, now);
        assert_eq!(p.work_state.name(), "done");
        assert_eq!(p.execution_state, Some(ExecutionState::Finished));
        assert_eq!(p.thread_group, ThreadGroup::Resolved);

        let mut done_old = base_task_input("done", Some("done"));
        done_old.done_at = Some(at(10));
        let p = project_task(&tree, &done_old, now);
        assert_eq!(p.work_state.name(), "done");
        assert_eq!(p.execution_state, None);
        assert_eq!(p.thread_group, ThreadGroup::Resolved);

        // Canceled / archived.
        let archived = base_task_input("canceled", None);
        let p = project_task(&tree, &archived, now);
        assert_eq!(p.work_state.name(), "canceled");
        assert_eq!(p.execution_state, None);
        assert_eq!(p.thread_group, ThreadGroup::Resolved);
        assert_eq!(p.status_label, "Archived");
    }

    fn assert_projection_invariants(
        tree: &SupervisionTree,
        input: &TaskProjectionInput<'_>,
        now: Timestamp,
    ) {
        use crate::execution::{TaskFacts, task_state};

        let proj = project_task(tree, input, now);
        let facts = TaskFacts {
            status: input.status,
            live: input.live_state,
            archived: input.archived,
            assistant: input.assistant,
            plan: input.plan,
            done_at: input.done_at,
            has_run: input.has_run,
            active_runner: input.active_runner,
        };
        assert_eq!(proj.execution_state, task_state(&facts, now), "{input:?}");
        let human_escalated = matches!(
            &proj.work_state,
            WorkState::Escalated {
                escalated_to: Principal::Human(_),
                ..
            }
        );
        assert_eq!(
            proj.surface == AttentionSurface::NeedsYou,
            human_escalated,
            "{proj:?}"
        );
        assert_eq!(
            proj.thread_group == ThreadGroup::Working,
            matches!(
                proj.work_state,
                WorkState::Working { .. } | WorkState::Leased { .. }
            ),
            "{proj:?}"
        );
        assert_eq!(
            proj.thread_group == ThreadGroup::Resolved,
            matches!(
                proj.work_state,
                WorkState::Done { .. } | WorkState::Canceled { .. }
            ),
            "{proj:?}"
        );
        assert_ne!(proj.status_label.trim(), "");
        assert!(!proj.status_label.contains('\n'));
        assert_ne!(proj.status_summary.trim(), "");
        assert!(!proj.status_summary.contains('\n'));
    }

    #[test]
    fn exhaustive_matrix_preserves_supervise_and_execution_invariants() {
        let tree = sample_tree();
        let now = at(100);
        let statuses = ["todo", "working", "waiting", "done", "canceled"];
        let lives = [
            None,
            Some("running"),
            Some("queued"),
            Some("waiting"),
            Some("scheduled"),
            Some("between"),
            Some("stalled"),
            Some("failed"),
            Some("crashed"),
        ];
        let plans = [None, Some((0, 4)), Some((2, 4)), Some((4, 4))];
        let agents = [None, Some("eng-lead"), Some("qa-bot")];
        let parents = [None, Some(TaskId::new(1))];

        for status in statuses {
            for live_state in lives {
                for plan in plans {
                    for has_run in [false, true] {
                        for active_runner in [false, true] {
                            for assistant in [false, true] {
                                for agent_id in agents {
                                    for parent_task_id in parents {
                                        let done_at = (status == "done").then_some(at(85));
                                        let input = TaskProjectionInput {
                                            task_id: TaskId::new(42),
                                            parent_task_id,
                                            status,
                                            live_state,
                                            archived: false,
                                            parked: false,
                                            has_pending_approval: false,
                                            room_busy: false,
                                            has_tool_step: false,
                                            assistant,
                                            agent_id,
                                            plan,
                                            plan_step: Some("Check output"),
                                            doing: Some("Working on check"),
                                            runner: None,
                                            has_watch: false,
                                            has_run,
                                            active_runner,
                                            policy: Some(ExecutionPolicy::Coding),
                                            place: Some("Workstation"),
                                            action: None,
                                            decision_question: None,
                                            last: None,
                                            replies: Some(2),
                                            waiting_children: Vec::new(),
                                            done_at,
                                            since: Some(at(90)),
                                            updated: at(95),
                                            blocked: false,
                                            waiting_on: None,
                                        };
                                        assert_projection_invariants(&tree, &input, now);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn standalone_sessions_project_cleanly() {
        let tree = sample_tree();
        let now = at(100);

        let running = project_session(
            &tree,
            &SessionProjectionInput {
                session_id: "r-1",
                status: "running",
                question: None,
                direct: true,
                doing: Some("Editing"),
                place: Some("Workstation"),
                since: Some(at(95)),
                updated: at(99),
            },
            now,
        );
        assert_eq!(running.work_state.name(), "working");
        assert_eq!(running.thread_group, ThreadGroup::Working);
        assert_eq!(running.surface, AttentionSurface::HomeDirect);
        assert_eq!(running.status_summary, "Editing · Workstation");

        let waiting = project_session(
            &tree,
            &SessionProjectionInput {
                session_id: "r-2",
                status: "completed",
                question: Some("Which branch?"),
                direct: false,
                doing: None,
                place: Some("Laptop"),
                since: None,
                updated: at(99),
            },
            now,
        );
        assert_eq!(waiting.work_state.name(), "escalated");
        assert_eq!(waiting.thread_group, ThreadGroup::Waiting);
        assert_eq!(waiting.surface, AttentionSurface::NeedsYou);
        assert_eq!(waiting.status_summary, "Which branch?");

        let done = project_session(
            &tree,
            &SessionProjectionInput {
                session_id: "r-3",
                status: "completed",
                question: None,
                direct: true,
                doing: None,
                place: None,
                since: None,
                updated: at(99),
            },
            now,
        );
        assert_eq!(done.work_state.name(), "done");
        assert_eq!(done.thread_group, ThreadGroup::Resolved);
    }

    #[test]
    fn validate_reparent_rejects_cycles_self_reports_unknown_and_depth_overflow() {
        let agents = [
            SupervisedAgentInput {
                id: "lead",
                reports_to: None,
                role_tier: Some(RoleTier::Lead),
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "mid",
                reports_to: Some("lead"),
                role_tier: Some(RoleTier::Lead),
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "leaf",
                reports_to: Some("mid"),
                role_tier: Some(RoleTier::Specialist),
                visibility_override: VisibilityOverride::Auto,
            },
        ];
        // Valid reparent to owner (promotes leaf to direct report).
        let promoted = validate_reparent(agents, "leaf", None).unwrap();
        assert_eq!(
            promoted.depth_of(&supervise_agent_id("leaf").unwrap()),
            Some(1)
        );
        // Self-report rejected.
        assert!(matches!(
            validate_reparent(agents, "lead", Some("lead")),
            Err(SuperviseError::Tree(TreeError::SelfReport { .. }))
        ));
        // Direct cycle (lead -> mid -> lead) and transitive cycle (lead -> leaf -> mid -> lead).
        assert!(matches!(
            validate_reparent(agents, "lead", Some("mid")),
            Err(SuperviseError::Tree(TreeError::CycleDetected { .. }))
        ));
        assert!(matches!(
            validate_reparent(agents, "lead", Some("leaf")),
            Err(SuperviseError::Tree(TreeError::CycleDetected { .. }))
        ));
        // Unknown supervisor rejected.
        assert!(matches!(
            validate_reparent(agents, "leaf", Some("ghost")),
            Err(SuperviseError::Tree(TreeError::UnknownSupervisor { .. }))
        ));
        // Depth overflow: 5 levels exceeds DEFAULT_MAX_DEPTH (4).
        let deep = [
            SupervisedAgentInput {
                id: "d1",
                reports_to: None,
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "d2",
                reports_to: Some("d1"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "d3",
                reports_to: Some("d2"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "d4",
                reports_to: Some("d3"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "extra",
                reports_to: None,
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
        ];
        assert!(matches!(
            validate_reparent(deep, "extra", Some("d4")),
            Err(SuperviseError::Tree(TreeError::MaxDepthExceeded { .. }))
        ));
    }

    #[test]
    fn budget_summaries_roll_up_descendants_and_evaluate_thresholds() {
        let tree = sample_tree();
        let summaries = compute_budget_summaries(
            &tree,
            [
                AgentBudgetInput {
                    id: "eng-lead",
                    limit_cents: Some(1_000),
                    own_spent_cents: 100,
                },
                AgentBudgetInput {
                    id: "qa-bot",
                    limit_cents: Some(500),
                    own_spent_cents: 200,
                },
                AgentBudgetInput {
                    id: "lint-bot",
                    limit_cents: Some(250),
                    own_spent_cents: 200,
                },
                AgentBudgetInput {
                    id: "fmt-bot",
                    limit_cents: None,
                    own_spent_cents: 300,
                },
            ],
        );
        // eng-lead subtree: 100 + 200 + 200 + 300 = 800 / 1000 => 80% SoftWarn.
        let lead = summaries["eng-lead"];
        assert_eq!(lead.own_spent_cents, 100);
        assert_eq!(lead.subtree_spent_cents, 800);
        assert_eq!(lead.utilization_pct, Some(80));
        assert_eq!(lead.brake, BudgetStatus::SoftWarn);
        // qa-bot subtree: 200 + 200 + 300 = 700 / 500 => HardBrake.
        let qa = summaries["qa-bot"];
        assert_eq!(qa.subtree_spent_cents, 700);
        assert_eq!(qa.utilization_pct, Some(140));
        assert_eq!(qa.brake, BudgetStatus::HardBrake);
        // fmt-bot uncapped => Ok.
        assert_eq!(summaries["fmt-bot"].utilization_pct, None);
        assert_eq!(summaries["fmt-bot"].brake, BudgetStatus::Ok);

        assert_eq!(
            evaluate_cost_budget(Some(100), 79),
            (Some(79), BudgetStatus::Ok)
        );
        assert_eq!(
            evaluate_cost_budget(Some(100), 80),
            (Some(80), BudgetStatus::SoftWarn)
        );
        assert_eq!(
            evaluate_cost_budget(Some(100), 99),
            (Some(99), BudgetStatus::SoftWarn)
        );
        assert_eq!(
            evaluate_cost_budget(Some(100), 100),
            (Some(100), BudgetStatus::HardBrake)
        );
        assert_eq!(
            evaluate_cost_budget(Some(0), 1),
            (Some(100), BudgetStatus::HardBrake)
        );
    }

    #[test]
    fn escalation_routing_respects_policy_blocked_manager_and_hard_brake() {
        let tree = sample_tree();
        // Healthy manager absorbs a 1-hop blocked escalation calmly.
        let one_hop = evaluate_agent_escalation(
            &tree,
            "qa-bot",
            EscalationPolicy::OneHop,
            false,
            EscalationTrigger::Blocked {
                summary: "needs fixture".to_owned(),
            },
        )
        .unwrap();
        assert!(!one_hop.wakes_human);
        assert_eq!(one_hop.target.to_string(), "agent:eng-lead");

        // Blocked manager bubbles 1-hop further to the human owner.
        let blocked_mgr = evaluate_agent_escalation(
            &tree,
            "qa-bot",
            EscalationPolicy::OneHop,
            true,
            EscalationTrigger::Blocked {
                summary: "manager unavailable".to_owned(),
            },
        )
        .unwrap();
        assert!(blocked_mgr.wakes_human);
        assert_eq!(blocked_mgr.target.to_string(), "human:owner");

        // DirectOwner wakes owner immediately.
        let direct = evaluate_agent_escalation(
            &tree,
            "qa-bot",
            EscalationPolicy::DirectOwner,
            false,
            EscalationTrigger::Blocked {
                summary: "urgent decision".to_owned(),
            },
        )
        .unwrap();
        assert!(direct.wakes_human);

        // Hard budget brake always wakes owner even under ManagerOnly.
        let hard_brake = evaluate_agent_escalation(
            &tree,
            "qa-bot",
            EscalationPolicy::ManagerOnly,
            false,
            EscalationTrigger::BudgetHardBrake {
                dimension: BudgetDimension::CostCents,
                used: 500,
                limit: 500,
            },
        )
        .unwrap();
        assert!(hard_brake.wakes_human);
        assert!(matches!(
            hard_brake.trigger,
            EscalationTrigger::BudgetHardBrake { .. }
        ));
    }

    #[test]
    fn work_summaries_tally_surfaces_approvals_escalations_and_subtree_counts() {
        let tree = sample_tree();
        let mut approvals = BTreeMap::new();
        approvals.insert("eng-lead".to_owned(), 2);
        let mut escalated = BTreeSet::new();
        escalated.insert("qa-bot".to_owned());

        let summaries = compute_agent_work_summaries(
            &tree,
            ["eng-lead", "qa-bot", "fmt-bot"],
            [
                AgentWorkFact {
                    agent_id: "eng-lead",
                    surface: AttentionSurface::HomeDirect,
                    is_active: true,
                    is_escalated: false,
                },
                AgentWorkFact {
                    agent_id: "qa-bot",
                    surface: AttentionSurface::TeamDrawer,
                    is_active: true,
                    is_escalated: false,
                },
                AgentWorkFact {
                    agent_id: "fmt-bot",
                    surface: AttentionSurface::NeedsYou,
                    is_active: false,
                    is_escalated: true,
                },
            ],
            &approvals,
            &escalated,
        );
        assert_eq!(
            summaries["eng-lead"],
            AgentWorkSummary {
                needs_you: 2,
                home_direct: 1,
                team_drawer: 0,
                escalated: 0,
                active: 1,
                direct_reports: 2, // qa-bot, pinned-bot
                descendants: 4,    // qa-bot, lint-bot, fmt-bot, pinned-bot
            }
        );
        assert_eq!(
            summaries["qa-bot"],
            AgentWorkSummary {
                needs_you: 1,
                home_direct: 0,
                team_drawer: 1,
                escalated: 1,
                active: 1,
                direct_reports: 1,
                descendants: 2,
            }
        );
        assert_eq!(
            summaries["fmt-bot"],
            AgentWorkSummary {
                needs_you: 1,
                home_direct: 0,
                team_drawer: 0,
                escalated: 1,
                active: 0,
                direct_reports: 0,
                descendants: 0,
            }
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "exercises all canonical ThreadStatus and ExecutionActivity projection branches"
    )]
    fn thread_status_and_execution_activity_cover_all_canonical_variants() {
        for status in [
            ThreadStatus::Active,
            ThreadStatus::NeedsYou,
            ThreadStatus::Done,
            ThreadStatus::Parked,
            ThreadStatus::Archived,
        ] {
            assert_eq!(ThreadStatus::parse(status.as_str()), Some(status));
            assert_eq!(status.to_string(), status.as_str());
        }
        assert_eq!(ThreadStatus::parse("unknown"), None);

        for activity in [
            ExecutionActivity::Idle,
            ExecutionActivity::Thinking,
            ExecutionActivity::RunningTools,
            ExecutionActivity::WaitingInput,
            ExecutionActivity::Error,
        ] {
            assert_eq!(ExecutionActivity::parse(activity.as_str()), Some(activity));
            assert_eq!(activity.to_string(), activity.as_str());
        }
        assert_eq!(ExecutionActivity::parse("unknown"), None);

        let tree = sample_tree();
        let now = at(120);

        // Discussion thread: idle, parked, busy thinking, busy running tools, waiting approval, archived.
        let discussion = |room_busy: bool,
                          has_tool_step: bool,
                          parked: bool,
                          archived: bool,
                          has_pending_approval: bool,
                          doing: Option<&'static str>,
                          agent_id: Option<&'static str>| {
            project_thread(
                &tree,
                &ThreadProjectionInput {
                    room_id: RoomId::new(77),
                    task: None,
                    session: None,
                    agent_id,
                    archived,
                    parked,
                    has_pending_approval,
                    room_busy,
                    has_tool_step,
                    doing,
                    last_message: Some("Checking status"),
                    replies: 2,
                    updated: at(115),
                },
                now,
            )
        };

        let idle = discussion(false, false, false, false, false, None, None);
        assert_eq!(idle.thread_status, ThreadStatus::Active);
        assert_eq!(idle.execution_activity, ExecutionActivity::Idle);
        assert_eq!(idle.surface, AttentionSurface::HomeDirect);

        let parked = discussion(false, false, true, false, false, None, None);
        assert_eq!(parked.thread_status, ThreadStatus::Parked);
        assert_eq!(parked.execution_activity, ExecutionActivity::Idle);

        let thinking = discussion(
            true,
            false,
            false,
            false,
            false,
            Some("Drafting reply"),
            None,
        );
        assert_eq!(thinking.thread_status, ThreadStatus::Active);
        assert_eq!(thinking.execution_activity, ExecutionActivity::Thinking);

        let running_tools = discussion(
            true,
            false,
            false,
            false,
            false,
            Some("Running: cargo nextest"),
            Some("qa-bot"),
        );
        assert_eq!(running_tools.thread_status, ThreadStatus::Active);
        assert_eq!(
            running_tools.execution_activity,
            ExecutionActivity::RunningTools
        );
        assert_eq!(running_tools.surface, AttentionSurface::TeamDrawer);
        assert_eq!(running_tools.drawer_lead.as_deref(), Some("eng-lead"));

        let waiting = discussion(false, false, false, false, true, None, Some("qa-bot"));
        assert_eq!(waiting.thread_status, ThreadStatus::NeedsYou);
        assert_eq!(waiting.execution_activity, ExecutionActivity::WaitingInput);
        assert_eq!(waiting.surface, AttentionSurface::NeedsYou);

        let archived = discussion(false, false, true, true, true, None, None);
        assert_eq!(archived.thread_status, ThreadStatus::Archived);
        assert_eq!(archived.execution_activity, ExecutionActivity::Idle);

        // Work-backed thread: failed, done, waiting approval, and active runner session folding.
        let mut failed_task = base_task_input("working", Some("crashed"));
        failed_task.doing = Some("Process exited");
        let failed = project_thread(
            &tree,
            &ThreadProjectionInput {
                room_id: RoomId::new(88),
                task: Some(failed_task),
                session: None,
                agent_id: None,
                archived: false,
                parked: false,
                has_pending_approval: false,
                room_busy: false,
                has_tool_step: false,
                doing: None,
                last_message: None,
                replies: 0,
                updated: at(115),
            },
            now,
        );
        assert_eq!(failed.thread_status, ThreadStatus::Active);
        assert_eq!(failed.execution_activity, ExecutionActivity::Error);

        let mut done_task = base_task_input("done", Some("done"));
        done_task.done_at = Some(at(110));
        let done = project_thread(
            &tree,
            &ThreadProjectionInput {
                room_id: RoomId::new(89),
                task: Some(done_task),
                session: None,
                agent_id: None,
                archived: false,
                parked: false,
                has_pending_approval: false,
                room_busy: false,
                has_tool_step: false,
                doing: None,
                last_message: None,
                replies: 1,
                updated: at(115),
            },
            now,
        );
        assert_eq!(done.thread_status, ThreadStatus::Done);
        assert_eq!(done.execution_activity, ExecutionActivity::Idle);

        let active_session = SessionProjectionInput {
            session_id: "r-abc123",
            status: "running",
            question: None,
            direct: false,
            doing: Some("Reading lib.rs"),
            place: Some("Linux PC"),
            since: Some(at(112)),
            updated: at(118),
        };
        let folded = project_thread(
            &tree,
            &ThreadProjectionInput {
                room_id: RoomId::new(90),
                task: Some(base_task_input("todo", None)),
                session: Some(active_session),
                agent_id: None,
                archived: false,
                parked: false,
                has_pending_approval: false,
                room_busy: false,
                has_tool_step: false,
                doing: None,
                last_message: None,
                replies: 0,
                updated: at(118),
            },
            now,
        );
        assert_eq!(folded.thread_status, ThreadStatus::Active);
        assert_eq!(folded.execution_activity, ExecutionActivity::RunningTools);
        assert_eq!(folded.thread_state, ThreadState::Running);
    }
}
