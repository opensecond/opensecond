//! Thin server adapter around zero-I/O [`opensecond_core::execution_gate::evaluate_execution_gate`].
//!
//! Fetches only the current agent enable flag, authoritative persisted `thread_work.fence_token`,
//! configured tool names, and USD budget snapshot from SQLite, then enforces the pure gate verdict.
//! Also coordinates token revocation and [`LeaseRevoker`] hooks when an Agent is disabled or a
//! Thread's fence token advances.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::future::BoxFuture;
use opensecond_core::RoomId;
use opensecond_core::agents::{Agent, AgentId, AgentTool};
use opensecond_core::approvals::ActionKind;
use opensecond_core::execution_gate::{
    BudgetSnapshot, GateInput, GateRefusal, GateVerdict, evaluate_execution_gate, policy_tools,
};
use opensecond_db::{AgentStore, BudgetLedgerStore, DbError, RoomStore, TaskStore};

use crate::execution_tokens::{ExecutionTokenRegistry, RegisteredGrant};

fn empty_agent_base_tools() -> &'static [String] {
    &[]
}

/// Hook notified when active execution leases must be terminated or slept (for example, Cloud VMs)
/// because an Agent was disabled or a Thread's fence token advanced.
pub trait LeaseRevoker: Send + Sync + std::fmt::Debug {
    /// Revokes or sleeps leases bound to `agent_id`.
    fn revoke_for_agent(&self, agent_id: &AgentId) -> BoxFuture<'_, ()>;
    /// Revokes or sleeps leases bound to `thread_id`.
    fn revoke_for_thread(&self, thread_id: RoomId) -> BoxFuture<'_, ()>;
    /// Revokes or sleeps leases bound to `agent_id` inside `scope_id`.
    fn revoke_for_agent_in_scope(
        &self,
        _scope_id: RoomId,
        _agent_id: &AgentId,
    ) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// Errors returned by [`ExecutionGateService::check_request`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecutionGateError {
    /// Agent has been disabled (HTTP 403 `agent_disabled`).
    #[error("{0}")]
    AgentDisabled(String),
    /// Token fence does not match persisted `thread_work.fence_token` (HTTP 409 `stale_fence`).
    #[error("{0}")]
    StaleFence(String),
    /// Tool denied by monotonic policy narrowing (HTTP 403 `tool_denied`).
    #[error("{0}")]
    ToolDenied(String),
    /// Estimated turn spend exceeds budget ceiling (HTTP 429 `budget_exceeded`).
    #[error("{0}")]
    BudgetExceeded(String),
    /// Database error reading gate inputs.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl ExecutionGateError {
    /// Stable wire error code (`ErrorBody.code`).
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::AgentDisabled(_) => "agent_disabled",
            Self::StaleFence(_) => "stale_fence",
            Self::ToolDenied(_) => "tool_denied",
            Self::BudgetExceeded(_) => "budget_exceeded",
            Self::Db(_) => "internal_error",
        }
    }
}

/// Thin microkernel execution gate wiring pure policy evaluation to SQLite and revokers.
#[derive(Clone, Debug)]
pub struct ExecutionGateService {
    agents: AgentStore,
    rooms: Option<RoomStore>,
    tasks: TaskStore,
    budget_ledger: Option<BudgetLedgerStore>,
    tokens: ExecutionTokenRegistry,
    revokers: Arc<Mutex<Vec<Arc<dyn LeaseRevoker>>>>,
    agent_base_tools: fn() -> &'static [String],
}

impl ExecutionGateService {
    /// Constructs a new execution gate adapter.
    #[must_use]
    pub fn new(agents: AgentStore, tasks: TaskStore, tokens: ExecutionTokenRegistry) -> Self {
        Self {
            agents,
            rooms: None,
            tasks,
            budget_ledger: None,
            tokens,
            revokers: Arc::default(),
            agent_base_tools: empty_agent_base_tools,
        }
    }

    /// Attaches the Core [`RoomStore`] so fence tokens are read and bumped directly on Core
    /// `room_threads` without requiring `thread_work`.
    #[must_use]
    pub fn with_rooms(mut self, rooms: RoomStore) -> Self {
        self.rooms = Some(rooms);
        self
    }

    /// Attaches the USD [`BudgetLedgerStore`] so gate checks include Thread budget snapshots.
    #[must_use]
    pub fn with_budget_ledger(mut self, ledger: BudgetLedgerStore) -> Self {
        self.budget_ledger = Some(ledger);
        self
    }

    /// Attaches the provider returning baseline tool names granted to every configured agent
    /// room.
    #[must_use]
    pub fn with_agent_base_tools(mut self, provider: fn() -> &'static [String]) -> Self {
        self.agent_base_tools = provider;
        self
    }

    /// Registers a [`LeaseRevoker`] hook invoked on agent disable and thread fence bumps.
    pub fn add_revoker(&self, revoker: Arc<dyn LeaseRevoker>) {
        self.revokers().push(revoker);
    }

    fn revokers(&self) -> MutexGuard<'_, Vec<Arc<dyn LeaseRevoker>>> {
        self.revokers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Evaluates kill-switch, mandatory server-bound fence, monotonic tool narrowing, and budget
    /// constraints for `registered` via pure `opensecond_core::execution_gate`.
    ///
    /// # Errors
    ///
    /// [`ExecutionGateError`] when the call is refused or SQLite fails.
    #[expect(
        clippy::too_many_lines,
        reason = "evaluates agent status, persisted fence, budget, and tool narrowing in one pass"
    )]
    pub async fn check_request(
        &self,
        registered: &RegisteredGrant,
        requested_tool: &str,
        approval_kind: Option<ActionKind>,
    ) -> Result<GateVerdict, ExecutionGateError> {
        let identity = &registered.grant.identity;
        let agent = if identity.actor_agent_id.is_main() {
            Some(Agent::main())
        } else {
            self.agents.get(&identity.actor_agent_id).await?
        };
        let agent_enabled = agent.as_ref().is_some_and(|a| a.enabled);

        let persisted_fence_token = if let Some(task_id) = registered.task_id {
            self.tasks.fence_token_of_task(task_id).await?
        } else if let Some(thread_room) = identity.thread_id {
            let core_fence = match &self.rooms {
                Some(rooms) => rooms.fence_token_of(thread_room).await?,
                None => None,
            };
            if let Some(fence) = core_fence {
                Some(fence)
            } else {
                match self.tasks.fence_token_of(thread_room).await? {
                    Some(fence) => Some(fence),
                    None => Some(identity.fence_token),
                }
            }
        } else {
            Some(identity.fence_token)
        };

        let mut agent_tools: BTreeSet<String> = if identity.actor_agent_id.is_main() {
            let mut set = policy_tools(identity.policy, identity.runtime_kind);
            if !requested_tool.is_empty() {
                set.insert(requested_tool.to_owned());
            }
            set
        } else {
            let mut set: BTreeSet<String> = (self.agent_base_tools)().iter().cloned().collect();
            for baseline in policy_tools(identity.policy, identity.runtime_kind) {
                set.insert(baseline);
            }
            if let Some(a) = agent.as_ref() {
                for entry in self.agents.tools(&a.id).await? {
                    if let AgentTool::Server { name } = entry {
                        set.insert(name);
                    }
                }
            }
            set
        };
        if !requested_tool.is_empty() && identity.actor_agent_id.is_main() {
            agent_tools.insert(requested_tool.to_owned());
        }

        let (thread_limit_cents, thread_spent_cents) =
            if let (Some(ledger), Some(thread_id)) = (&self.budget_ledger, identity.thread_id) {
                match ledger
                    .snapshot(
                        &identity.actor_agent_id,
                        Some(thread_id),
                        jiff::Timestamp::now(),
                    )
                    .await
                {
                    Ok(snap) => (snap.thread_allocated_cents, snap.thread_spent_cents),
                    Err(_) => (None, 0),
                }
            } else {
                (None, 0)
            };

        let budget_snapshot = match agent.as_ref() {
            Some(a) => BudgetSnapshot {
                agent_limit_cents: a.budget_limit_cents,
                agent_spent_cents: a.budget_spent_cents,
                thread_limit_cents,
                thread_spent_cents,
                escalation_policy: a.escalation_policy,
                manager_unavailable: false,
            },
            None => BudgetSnapshot::default(),
        };
        let is_guest_thread = identity.is_guest();
        let input = GateInput {
            identity,
            agent_enabled,
            persisted_fence_token,
            agent_tools: &agent_tools,
            requested_tool,
            approval_kind,
            configured_approver: None,
            is_guest_thread,
            estimated_max_cents: 0,
            budget_snapshot,
        };
        evaluate_execution_gate(&input).map_err(|refusal| match refusal {
            GateRefusal::AgentDisabled { .. } => {
                ExecutionGateError::AgentDisabled(refusal.to_string())
            }
            GateRefusal::StaleFence { .. } => ExecutionGateError::StaleFence(refusal.to_string()),
            GateRefusal::ToolDenied { .. } => ExecutionGateError::ToolDenied(refusal.to_string()),
            GateRefusal::BudgetExceeded { .. } => {
                ExecutionGateError::BudgetExceeded(refusal.to_string())
            }
            other => ExecutionGateError::ToolDenied(other.to_string()),
        })
    }

    /// Revokes all active tokens for `agent_id` and signals all registered [`LeaseRevoker`]s.
    pub async fn on_agent_disabled(&self, agent_id: &AgentId) {
        self.tokens.revoke_agent(agent_id).await;
        let revokers = self.revokers().clone();
        for revoker in revokers {
            revoker.revoke_for_agent(agent_id).await;
        }
    }

    /// Revokes all active tokens for `thread_id` with `fence_token <= old_fence` and signals
    /// all registered [`LeaseRevoker`]s.
    pub async fn on_fence_bumped(&self, thread_id: RoomId, old_fence: u64) {
        self.tokens.revoke_thread_fence(thread_id, old_fence).await;
        let revokers = self.revokers().clone();
        for revoker in revokers {
            revoker.revoke_for_thread(thread_id).await;
        }
    }

    /// Immediately fences a member removed from `room`: revokes all tokens bound to
    /// `(room, agent_id)` (including reusable chat tokens and durable leases), bumps the room's
    /// fence token when persisted, and notifies all registered [`LeaseRevoker`]s.
    pub async fn on_member_removed(&self, room: RoomId, agent_id: &AgentId) {
        self.tokens.revoke_agent_in_scope(room, agent_id).await;
        let bumped = if let Some(rooms) = &self.rooms {
            match rooms.bump_fence_token(room).await {
                Ok(Some(new_fence)) => {
                    drop(self.tasks.mirror_fence_token(room, new_fence).await);
                    Some(new_fence)
                }
                _ => self.tasks.bump_fence_token(room).await.ok().flatten(),
            }
        } else {
            self.tasks.bump_fence_token(room).await.ok().flatten()
        };
        if let Some(new_fence) = bumped {
            self.tokens
                .revoke_thread_fence(room, new_fence.saturating_sub(1))
                .await;
        }
        let revokers = self.revokers().clone();
        for revoker in revokers {
            revoker.revoke_for_agent_in_scope(room, agent_id).await;
        }
    }
}
