//! Pure zero-I/O execution gate policy evaluator.
//!
//! Enforces kill-switch, mandatory monotonic fence token verification, monotonic tool narrowing
//! (including guest-thread stripping of Space/owner-global reads), `FIXED_CORE` approval
//! attribution floors, and pre-turn USD budget ceiling / brake evaluation without performing any
//! database, clock, or network I/O.

use std::collections::BTreeSet;

use crate::agents::EscalationPolicy;
use crate::approvals::fixed_core::effective_approver;
use crate::approvals::{ActionKind, Approver};
use crate::execution::{ExecutionIdentity, ExecutionPolicy, RuntimeKind};
use crate::supervise::{BrakeDecision, BrakeThresholds, BudgetLimits, WorkBudget};

/// Owner/Space-global read tools stripped whenever an Agent executes as a guest
/// (`thread_guest` or cross-Space `channel_guest`).
pub const GUEST_STRIPPED_TOOLS: &[&str] = &[
    "rooms",
    "room_send",
    "room_create",
    "room_update",
    "room_archive",
    "facts",
    "fact_set",
    "fact_drop",
    "fact_confirm",
    "person_set",
    "context",
    "recall",
    "memory_recall_search",
    "memory_profile_preview",
    "memory_summary",
    "memory_concept_graph",
    "memory_decaying",
    "memory_grounding_receipts",
    "memory_revision_history",
    "memory_cue_action",
    "memory_configure",
    "memory_retention_review",
    "chat_log",
    "corrections",
    "correction_log",
    "correction_triage",
    "lesson_set",
    "lesson_drop",
    "trial_drop",
    "tasks",
    "task",
    "task_create",
    "task_send",
    "task_stop",
    "task_cancel",
    "task_note",
    "task_ask",
    "task_done",
    "projects",
    "plan",
    "plan_read",
    "plan_set",
    "plan_step",
    "tell_owner",
    "agent_dm",
    "agent_send",
    "agent_reply",
    "agent_thread",
    "thread_delegate",
    "thread_assign",
    "thread_ask",
    "thread_read",
    "thread_reply",
    "thread_update",
    "thread_link_pr",
    "thread_add_check",
    "thread_link_relation",
    "thread_assign_helper",
    "node_read",
    "card_set",
    "link_set",
    "link_drop",
];

/// Baseline tools permitted by `(ExecutionPolicy, RuntimeKind)`.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "declarative tool allowlist table per policy and runtime kind"
)]
pub fn policy_tools(policy: ExecutionPolicy, runtime_kind: RuntimeKind) -> BTreeSet<String> {
    let list: &[&str] = match (policy, runtime_kind) {
        (ExecutionPolicy::Guarded, _) => &[
            "task_note",
            "task_ask",
            "task_done",
            "task_progress",
            "plan_set",
            "plan_step",
            "plan_read",
            "card_set",
            "link_set",
            "link_drop",
            "node_read",
            "thread_reply",
            "thread_read",
            "thread_assign",
            "thread_link_pr",
            "thread_add_check",
            "thread_link_relation",
            "thread_assign_helper",
            "thread_delegate",
            "approval_request",
            "approval_status",
            "approval_withdraw",
            "approval_use",
            "send_file",
            "facts",
            "fact_set",
            "fact_drop",
        ],
        (ExecutionPolicy::Coding, RuntimeKind::CodingRunner | RuntimeKind::CloudVm) => &[
            "task_note",
            "task_ask",
            "task_done",
            "plan_set",
            "plan_step",
            "plan_read",
            "card_set",
            "link_set",
            "link_drop",
            "node_read",
            "thread_reply",
            "thread_read",
            "thread_assign",
            "thread_link_pr",
            "thread_delegate",
            "approval_request",
            "approval_status",
            "approval_withdraw",
            "approval_use",
            "send_file",
            "facts",
        ],
        (ExecutionPolicy::Direct, _) => &[],
        (ExecutionPolicy::Interactive, RuntimeKind::ChatTurn) => &[
            "approval_request",
            "approval_status",
            "approval_withdraw",
            "approval_use",
            "agent_reply",
            "agent_thread",
            "facts",
            "fact_set",
            "fact_drop",
            "wake_me_at",
            "list_checkins",
            "cancel_checkin",
            "watch",
            "watch_note",
            "list_watches",
            "stop_watch",
            "send_file",
            "room_send",
            "agent_send",
            "tasks",
            "task_create",
            "task_send",
            "task_stop",
            "task_cancel",
            "thread_open",
            "thread_reply",
            "thread_ask",
            "thread_update",
            "thread_read",
            "thread_list",
            "thread_propose",
            "thread_assign",
            "thread_link_pr",
            "thread_add_check",
            "thread_link_relation",
            "thread_assign_helper",
            "thread_delegate",
            "plan_set",
            "plan_step",
            "plan_read",
        ],
        (ExecutionPolicy::Interactive | ExecutionPolicy::Coding, _) => &[
            "approval_request",
            "approval_status",
            "approval_withdraw",
            "approval_use",
            "agent_reply",
            "agent_thread",
            "facts",
            "fact_set",
            "fact_drop",
            "wake_me_at",
            "list_checkins",
            "cancel_checkin",
            "watch",
            "watch_note",
            "list_watches",
            "stop_watch",
            "send_file",
            "agent_send",
            "tasks",
            "task_create",
            "task_send",
            "task_stop",
            "task_cancel",
            "thread_open",
            "thread_reply",
            "thread_ask",
            "thread_update",
            "thread_read",
            "thread_list",
            "thread_propose",
            "thread_assign",
            "thread_link_pr",
            "thread_add_check",
            "thread_link_relation",
            "thread_assign_helper",
            "thread_delegate",
            "plan_set",
            "plan_step",
            "plan_read",
        ],
    };
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// Set of Space/owner-global tools stripped for `thread_guest` executions.
#[must_use]
pub fn guest_stripped_tools() -> BTreeSet<String> {
    GUEST_STRIPPED_TOOLS
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// Computes the monotonic effective tool set:
/// `agent_tools ∩ policy_tools(policy, runtime_kind)`, minus [`GUEST_STRIPPED_TOOLS`] when
/// `is_guest_thread` is true.
#[must_use]
pub fn narrow_tools(
    agent_tools: &BTreeSet<String>,
    policy: ExecutionPolicy,
    runtime_kind: RuntimeKind,
    is_guest_thread: bool,
) -> BTreeSet<String> {
    let allowed = policy_tools(policy, runtime_kind);
    let stripped = is_guest_thread.then(guest_stripped_tools);
    agent_tools
        .iter()
        .filter(|tool| allowed.contains(*tool))
        .filter(|tool| stripped.as_ref().is_none_or(|s| !s.contains(*tool)))
        .cloned()
        .collect()
}

/// Snapshot of USD LLM execution budget limits and accumulated spend passed into the pure gate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BudgetSnapshot {
    /// Optional agent execution budget limit in USD cents (`None` = uncapped).
    pub agent_limit_cents: Option<u64>,
    /// Agent accumulated execution spend in USD cents.
    pub agent_spent_cents: u64,
    /// Optional Thread allocated execution budget limit in USD cents (`None` = uncapped).
    pub thread_limit_cents: Option<u64>,
    /// Thread accumulated execution spend in USD cents.
    pub thread_spent_cents: u64,
    /// Escalation policy configured on the executing Agent.
    pub escalation_policy: EscalationPolicy,
    /// Whether the Agent's direct manager is currently blocked or disabled.
    pub manager_unavailable: bool,
}

/// Pure input bundle for [`evaluate_execution_gate`].
#[derive(Clone, Debug)]
pub struct GateInput<'a> {
    /// Verified identity resolved strictly from the token registry.
    pub identity: &'a ExecutionIdentity,
    /// Whether `configured_agents.enabled` is currently `true`.
    pub agent_enabled: bool,
    /// Current persisted `thread_work.fence_token` for `identity.thread_id` (required whenever a
    /// Thread is bound, or passed as `Some(identity.fence_token)` for Thread-less turns).
    pub persisted_fence_token: Option<u64>,
    /// Tools explicitly granted to `identity.actor_agent_id`.
    pub agent_tools: &'a BTreeSet<String>,
    /// Optional requested tool name (`""` skips single-tool check and only evaluates policy).
    pub requested_tool: &'a str,
    /// Optional outward approval kind requested during this call.
    pub approval_kind: Option<ActionKind>,
    /// Configured policy approver for `approval_kind`, when any.
    pub configured_approver: Option<&'a Approver>,
    /// Whether this execution entered the Thread as a `thread_guest`.
    pub is_guest_thread: bool,
    /// Pre-turn estimated upper-bound cost in USD cents.
    pub estimated_max_cents: u64,
    /// Current USD budget snapshot for Agent and Thread.
    pub budget_snapshot: BudgetSnapshot,
}

/// Escalation target chosen by [`evaluate_execution_gate`] when a budget warning or brake fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GateEscalationTarget {
    /// Notify the Agent's direct manager first.
    ToManager,
    /// Wake the human owner directly.
    DirectToOwner,
}

/// Successful evaluation verdict returned by [`evaluate_execution_gate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateVerdict {
    /// Narrowed tool allow-list for this execution call.
    pub effective_tools: BTreeSet<String>,
    /// Effective approver after applying `FIXED_CORE` floor rules, when `approval_kind` was set.
    pub effective_approver: Option<Approver>,
    /// Whether the `FIXED_CORE` floor overrides any looser configured policy.
    pub fixed_core_required: bool,
    /// Budget brake decision from `opensecond-supervise`.
    pub brake: BrakeDecision,
    /// Escalation target implied by `escalation_policy` when a soft warning or brake fires.
    pub escalation_route: Option<GateEscalationTarget>,
}

/// Fail-closed refusal produced by [`evaluate_execution_gate`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GateRefusal {
    /// Executing Agent has been disabled (kill-switch).
    #[error("agent '{agent}' is disabled")]
    AgentDisabled {
        /// Disabled Agent id.
        agent: String,
    },
    /// Token's bound fence token does not match the persisted authoritative fence token.
    #[error("stale fence token {token} (persisted {persisted:?})")]
    StaleFence {
        /// Fence token bound inside the token grant.
        token: u64,
        /// Authoritative fence token currently persisted (`None` if missing).
        persisted: Option<u64>,
    },
    /// Requested tool falls outside the monotonic narrowed tool set.
    #[error("tool '{tool}' is denied by execution policy")]
    ToolDenied {
        /// Denied tool name.
        tool: String,
    },
    /// Pre-turn estimated spend would exceed Agent or Thread USD budget ceiling.
    #[error(
        "estimated spend {estimated_cents}c exceeds remaining {scope} budget ({spent_cents}c / {limit_cents}c)"
    )]
    BudgetExceeded {
        /// `"agent"` or `"thread"`.
        scope: &'static str,
        /// Accumulated spend before this turn.
        spent_cents: u64,
        /// Configured ceiling.
        limit_cents: u64,
        /// Estimated upper-bound cost for this turn.
        estimated_cents: u64,
    },
    /// Hard brake tripped by `opensecond-supervise` budget thresholds.
    #[error("hard budget brake active ({spent_cents}c / {limit_cents}c)")]
    HardBrake {
        /// Accumulated spend.
        spent_cents: u64,
        /// Configured ceiling.
        limit_cents: u64,
    },
}

impl GateRefusal {
    /// Stable machine-readable wire error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::AgentDisabled { .. } => "agent_disabled",
            Self::StaleFence { .. } => "stale_fence",
            Self::ToolDenied { .. } => "tool_denied",
            Self::BudgetExceeded { .. } => "budget_exceeded",
            Self::HardBrake { .. } => "hard_brake",
        }
    }

    /// Suggested HTTP status code for adapter layers.
    #[must_use]
    pub const fn http_status(&self) -> u16 {
        match self {
            Self::AgentDisabled { .. } | Self::ToolDenied { .. } => 403,
            Self::StaleFence { .. } => 409,
            Self::BudgetExceeded { .. } | Self::HardBrake { .. } => 422,
        }
    }
}

fn evaluate_budget_brake(limit_cents: Option<u64>, projected_spent: u64) -> BrakeDecision {
    let Some(limit) = limit_cents else {
        return BrakeDecision::Ok;
    };
    let mut budget = WorkBudget::new(BudgetLimits {
        max_tokens: u64::MAX,
        max_cost_cents: limit,
        max_turns: u64::MAX,
        max_duration_secs: u64::MAX,
    });
    budget.own_spent.cost_cents = projected_spent;
    budget
        .evaluate(&BrakeThresholds::default())
        .unwrap_or(BrakeDecision::Ok)
}

fn escalation_route_for(
    policy: EscalationPolicy,
    manager_unavailable: bool,
) -> GateEscalationTarget {
    match policy {
        EscalationPolicy::DirectOwner => GateEscalationTarget::DirectToOwner,
        EscalationPolicy::OneHop if manager_unavailable => GateEscalationTarget::DirectToOwner,
        EscalationPolicy::OneHop | EscalationPolicy::ManagerOnly => GateEscalationTarget::ToManager,
    }
}

/// Evaluates all pure execution gate rules in strict fail-closed order:
/// 1. Kill-switch (`agent_enabled`) and mandatory monotonic fencing (`persisted_fence_token`).
/// 2. Monotonic tool narrowing (`agent_tools ∩ policy_tools`, stripping guest-forbidden reads).
/// 3. `FIXED_CORE` approval attribution floor.
/// 4. Pre-turn USD budget ceiling check and `opensecond-supervise` brake/escalation evaluation.
///
/// # Errors
///
/// Returns the first failing [`GateRefusal`].
pub fn evaluate_execution_gate(input: &GateInput<'_>) -> Result<GateVerdict, GateRefusal> {
    // Stage 1: Kill-switch & mandatory fence check.
    if !input.agent_enabled {
        return Err(GateRefusal::AgentDisabled {
            agent: input.identity.actor_agent_id.to_string(),
        });
    }
    if input.persisted_fence_token != Some(input.identity.fence_token) {
        return Err(GateRefusal::StaleFence {
            token: input.identity.fence_token,
            persisted: input.persisted_fence_token,
        });
    }

    // Stage 2: Monotonic tool narrowing.
    let effective_tools = narrow_tools(
        input.agent_tools,
        input.identity.policy,
        input.identity.runtime_kind,
        input.is_guest_thread,
    );
    if !input.requested_tool.is_empty() && !effective_tools.contains(input.requested_tool) {
        return Err(GateRefusal::ToolDenied {
            tool: input.requested_tool.to_owned(),
        });
    }

    // Stage 3: FIXED_CORE approval floor.
    let (approver, fixed_core_required) = match input.approval_kind {
        Some(kind) => (
            Some(effective_approver(
                &input.identity.actor_agent_id,
                kind,
                input.configured_approver,
            )),
            kind.is_fixed_core() || input.identity.actor_agent_id.is_main(),
        ),
        None => (None, false),
    };

    // Stage 4: Pre-turn USD budget ceiling & supervise brake.
    let snap = input.budget_snapshot;
    let agent_projected = snap
        .agent_spent_cents
        .saturating_add(input.estimated_max_cents);
    if let Some(limit) = snap.agent_limit_cents {
        if snap.agent_spent_cents >= limit {
            return Err(GateRefusal::HardBrake {
                spent_cents: snap.agent_spent_cents,
                limit_cents: limit,
            });
        }
        if agent_projected > limit {
            return Err(GateRefusal::BudgetExceeded {
                scope: "agent",
                spent_cents: snap.agent_spent_cents,
                limit_cents: limit,
                estimated_cents: input.estimated_max_cents,
            });
        }
    }
    let thread_projected = snap
        .thread_spent_cents
        .saturating_add(input.estimated_max_cents);
    if let Some(limit) = snap.thread_limit_cents {
        if snap.thread_spent_cents >= limit {
            return Err(GateRefusal::HardBrake {
                spent_cents: snap.thread_spent_cents,
                limit_cents: limit,
            });
        }
        if thread_projected > limit {
            return Err(GateRefusal::BudgetExceeded {
                scope: "thread",
                spent_cents: snap.thread_spent_cents,
                limit_cents: limit,
                estimated_cents: input.estimated_max_cents,
            });
        }
    }

    let agent_brake = evaluate_budget_brake(snap.agent_limit_cents, agent_projected);
    let thread_brake = evaluate_budget_brake(snap.thread_limit_cents, thread_projected);
    let brake = match (&agent_brake, &thread_brake) {
        (BrakeDecision::HardBrake { .. }, _) => agent_brake,
        (_, BrakeDecision::HardBrake { .. }) => thread_brake,
        (BrakeDecision::SoftWarn { .. }, _) => agent_brake,
        (_, BrakeDecision::SoftWarn { .. }) => thread_brake,
        _ => BrakeDecision::Ok,
    };
    let escalation_route = match brake {
        BrakeDecision::Ok => None,
        BrakeDecision::SoftWarn { .. } | BrakeDecision::HardBrake { .. } => Some(
            escalation_route_for(snap.escalation_policy, snap.manager_unavailable),
        ),
    };

    Ok(GateVerdict {
        effective_tools,
        effective_approver: approver,
        fixed_core_required,
        brake,
        escalation_route,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::AgentId;
    use crate::execution::ExecutionLaneKey;
    use crate::{RoomId, SpaceId};

    fn identity(
        actor: &str,
        policy: ExecutionPolicy,
        runtime_kind: RuntimeKind,
        fence: u64,
    ) -> ExecutionIdentity {
        let agent_id = AgentId::parse(actor).unwrap();
        ExecutionIdentity {
            actor_agent_id: agent_id.clone(),
            space_id: SpaceId::PERSONAL,
            scope_id: RoomId::new(10),
            thread_id: Some(RoomId::new(42)),
            run_id: Some(7),
            session_id: Some("r-abc1".to_owned()),
            runtime_kind,
            policy,
            lane: ExecutionLaneKey::ThreadWork {
                thread_id: RoomId::new(42),
                agent_id,
            },
            fence_token: fence,
            delegation: None,
            is_guest: false,
        }
    }

    fn tools(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn kill_switch_and_mandatory_fence_fail_closed() {
        let id = identity(
            "coder",
            ExecutionPolicy::Coding,
            RuntimeKind::CodingRunner,
            3,
        );
        let agent_tools = tools(&["task_note", "facts"]);
        let disabled = GateInput {
            identity: &id,
            agent_enabled: false,
            persisted_fence_token: Some(3),
            agent_tools: &agent_tools,
            requested_tool: "task_note",
            approval_kind: None,
            configured_approver: None,
            is_guest_thread: false,
            estimated_max_cents: 0,
            budget_snapshot: BudgetSnapshot::default(),
        };
        assert_eq!(
            evaluate_execution_gate(&disabled).unwrap_err().code(),
            "agent_disabled"
        );

        let missing_fence = GateInput {
            agent_enabled: true,
            persisted_fence_token: None,
            ..disabled.clone()
        };
        assert_eq!(
            evaluate_execution_gate(&missing_fence).unwrap_err().code(),
            "stale_fence"
        );

        let stale_fence = GateInput {
            agent_enabled: true,
            persisted_fence_token: Some(4),
            ..disabled
        };
        assert_eq!(
            evaluate_execution_gate(&stale_fence).unwrap_err().code(),
            "stale_fence"
        );
    }

    #[test]
    fn monotonic_tool_narrowing_property_matrix() {
        let universe = tools(&[
            "task_note",
            "task_ask",
            "task_done",
            "plan_read",
            "thread_reply",
            "thread_read",
            "thread_assign",
            "thread_link_pr",
            "thread_add_check",
            "thread_link_relation",
            "thread_assign_helper",
            "thread_delegate",
            "approval_request",
            "facts",
            "fact_set",
            "rooms",
            "room_send",
            "agent_dm",
            "agent_send",
            "tell_owner",
            "recall",
            "unlisted_owner_tool",
        ]);
        let policies = [
            ExecutionPolicy::Interactive,
            ExecutionPolicy::Guarded,
            ExecutionPolicy::Coding,
            ExecutionPolicy::Direct,
        ];
        let runtimes = [
            RuntimeKind::ChatTurn,
            RuntimeKind::GuardedWorker,
            RuntimeKind::CodingRunner,
            RuntimeKind::CloudVm,
        ];
        let stripped = guest_stripped_tools();

        // Exhaustive cross-product across policies, runtimes, guest flag, and tool subsets.
        for policy in policies {
            for runtime in runtimes {
                let p_tools = policy_tools(policy, runtime);
                let full_non_guest = narrow_tools(&universe, policy, runtime, false);
                let full_guest = narrow_tools(&universe, policy, runtime, true);
                assert!(full_non_guest.is_subset(&universe));
                assert!(full_non_guest.is_subset(&p_tools));
                assert!(full_guest.is_subset(&full_non_guest));
                assert!(full_guest.is_disjoint(&stripped));

                for mask in 0_u32..32 {
                    let mut subset = BTreeSet::new();
                    for (bit, name) in ["task_note", "facts", "rooms", "thread_reply", "agent_dm"]
                        .iter()
                        .enumerate()
                    {
                        if (mask & (1 << bit)) != 0 {
                            subset.insert((*name).to_owned());
                        }
                    }
                    let eff = narrow_tools(&subset, policy, runtime, true);
                    assert!(eff.is_subset(&subset));
                    assert!(eff.is_subset(&p_tools));
                    assert!(eff.is_disjoint(&stripped));
                }
            }
        }
    }

    #[test]
    fn fixed_core_cannot_be_loosened_and_budget_ceiling_enforced() {
        let id = identity(
            "coder",
            ExecutionPolicy::Coding,
            RuntimeKind::CodingRunner,
            1,
        );
        let agent_tools = tools(&["approval_request", "task_note", "facts"]);
        let input = GateInput {
            identity: &id,
            agent_enabled: true,
            persisted_fence_token: Some(1),
            agent_tools: &agent_tools,
            requested_tool: "approval_request",
            approval_kind: Some(ActionKind::Payment),
            configured_approver: Some(&Approver::Nobody),
            is_guest_thread: true,
            estimated_max_cents: 40,
            budget_snapshot: BudgetSnapshot {
                agent_limit_cents: Some(100),
                agent_spent_cents: 50,
                thread_limit_cents: Some(80),
                thread_spent_cents: 10,
                escalation_policy: EscalationPolicy::OneHop,
                manager_unavailable: false,
            },
        };
        let verdict = evaluate_execution_gate(&input).unwrap();
        assert_eq!(verdict.effective_approver, Some(Approver::Owner));
        assert!(verdict.fixed_core_required);
        assert!(matches!(verdict.brake, BrakeDecision::SoftWarn { .. }));
        assert_eq!(
            verdict.escalation_route,
            Some(GateEscalationTarget::ToManager)
        );
        assert!(!verdict.effective_tools.contains("facts"));
        assert!(!verdict.effective_tools.contains("task_note"));

        let over = GateInput {
            estimated_max_cents: 51,
            ..input
        };
        assert_eq!(
            evaluate_execution_gate(&over).unwrap_err().code(),
            "budget_exceeded"
        );
    }

    #[test]
    fn deterministic_budget_ceiling_sweep() {
        let id = identity(
            "worker",
            ExecutionPolicy::Guarded,
            RuntimeKind::GuardedWorker,
            2,
        );
        let agent_tools = tools(&["task_note"]);
        let mut seed = 0x5eed_1234_u64;
        for _ in 0..256 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let limit = 10 + (seed % 500);
            let spent = (seed >> 16) % (limit + 50);
            let est = (seed >> 32) % 200;
            let input = GateInput {
                identity: &id,
                agent_enabled: true,
                persisted_fence_token: Some(2),
                agent_tools: &agent_tools,
                requested_tool: "task_note",
                approval_kind: None,
                configured_approver: None,
                is_guest_thread: false,
                estimated_max_cents: est,
                budget_snapshot: BudgetSnapshot {
                    agent_limit_cents: Some(limit),
                    agent_spent_cents: spent,
                    thread_limit_cents: None,
                    thread_spent_cents: 0,
                    escalation_policy: EscalationPolicy::DirectOwner,
                    manager_unavailable: false,
                },
            };
            match evaluate_execution_gate(&input) {
                Ok(_) => assert!(spent < limit && spent.saturating_add(est) <= limit),
                Err(GateRefusal::HardBrake { .. }) => assert!(spent >= limit),
                Err(GateRefusal::BudgetExceeded { .. }) => {
                    assert!(spent < limit && spent.saturating_add(est) > limit);
                }
                Err(other) => panic!("unexpected refusal: {other:?}"),
            }
        }
    }

    #[test]
    fn work_item_tools_policy_and_guest_matrix() {
        let all_four = [
            "thread_link_pr",
            "thread_add_check",
            "thread_link_relation",
            "thread_assign_helper",
        ];
        let universe = tools(&all_four);

        for (policy, runtime) in [
            (ExecutionPolicy::Guarded, RuntimeKind::GuardedWorker),
            (ExecutionPolicy::Guarded, RuntimeKind::ChatTurn),
            (ExecutionPolicy::Interactive, RuntimeKind::ChatTurn),
            (ExecutionPolicy::Interactive, RuntimeKind::GuardedWorker),
            (ExecutionPolicy::Coding, RuntimeKind::GuardedWorker),
        ] {
            let eff = narrow_tools(&universe, policy, runtime, false);
            for tool in all_four {
                assert!(
                    eff.contains(tool),
                    "expected {tool} allowed for ({policy:?}, {runtime:?})"
                );
            }
        }

        for runtime in [RuntimeKind::CodingRunner, RuntimeKind::CloudVm] {
            let eff = narrow_tools(&universe, ExecutionPolicy::Coding, runtime, false);
            assert!(
                eff.contains("thread_link_pr"),
                "expected thread_link_pr allowed for (Coding, {runtime:?})"
            );
            for denied in [
                "thread_add_check",
                "thread_link_relation",
                "thread_assign_helper",
            ] {
                assert!(
                    !eff.contains(denied),
                    "expected {denied} denied for (Coding, {runtime:?})"
                );
            }
        }

        for runtime in [
            RuntimeKind::ChatTurn,
            RuntimeKind::GuardedWorker,
            RuntimeKind::CodingRunner,
            RuntimeKind::CloudVm,
        ] {
            assert!(
                narrow_tools(&universe, ExecutionPolicy::Direct, runtime, false).is_empty(),
                "expected Direct policy to deny all work-item tools for {runtime:?}"
            );
        }

        for policy in [
            ExecutionPolicy::Interactive,
            ExecutionPolicy::Guarded,
            ExecutionPolicy::Coding,
            ExecutionPolicy::Direct,
        ] {
            for runtime in [
                RuntimeKind::ChatTurn,
                RuntimeKind::GuardedWorker,
                RuntimeKind::CodingRunner,
                RuntimeKind::CloudVm,
            ] {
                assert!(
                    narrow_tools(&universe, policy, runtime, true).is_empty(),
                    "expected guest stripping for ({policy:?}, {runtime:?})"
                );
            }
        }
    }
}
