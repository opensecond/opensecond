//! Server coordination service for the formal 8-state delegation engine.
//!
//! Enforces:
//! - Human-only `allow_reentry: true` (`403 human_owner_required` on Agent MCP calls).
//! - Principal boundary containment (`ExternalPrincipal` -> `InternalSpecialist` returns `403`)
//!   and Space/role roster membership checks.
//! - Deterministic `CodingRunner` child worktree path/branch (`.worktrees/thread-<id>`,
//!   `os/thread-<id>`).
//! - Slot Release Law: ONLY `Running` holds a concurrency slot.
//! - Two-phase outbox fan-in + startup/periodic crash recovery sweep for both unclaimed and
//!   unacked groups.
//! - Atomic DB commit BEFORE async kill / `ExecutionTokenRegistry` revocation / `LeaseRevoker`
//!   signals on failure and `CancelMode::Cascade`.
//! - `kernel.*` [`opensecond_plugin_sdk::PluginEvent`] publication via [`KernelEventPublisher`].

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use opensecond_api::delegation::{
    CancelDelegationRequest, CancelDelegationResponse, CancelMode as ApiCancelMode,
    DelegateThreadRequest, DelegateThreadResponse, DelegatedChildSummary,
    DelegationGroupBlockChild, DelegationGroupListResponse, DelegationGroupSummary,
    DelegationState as ApiDelegationState, DependencyFailurePolicy as ApiDependencyFailurePolicy,
    RollupPolicy as ApiRollupPolicy,
};
use opensecond_api::ids::{ConfiguredAgentId, RoomId as ApiRoomId, TaskId as ApiTaskId};
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::delegation::{
    CancelMode, DelegationRefusal, DelegationState, DependencyFailurePolicy, RollupPolicy,
    check_agent_roster_membership, deterministic_worktree_branch, deterministic_worktree_path,
};
use opensecond_core::space::SpaceKind;
use opensecond_core::{Clock, RandomSource, RoomId};
use opensecond_db::{
    AgentStore, ClaimSlotOutcome, ClaimedRollupWake, ClaimedThread, CreateDelegationBatch, DbError,
    DelegationDbError, DelegationStore, NewDelegationChild, RoomStore, ScopeStore, SpaceStore,
    StoredDelegationGroup, StoredGroupChild, TransitionResult,
};
use opensecond_plugin_sdk::{
    DelegationRolledUpEvent, DelegationTerminalCounts, KernelEventPublisher,
    TOPIC_DELEGATION_ROLLED_UP, TOPIC_THREAD_DELEGATED, ThreadDelegatedEvent,
};
use tokio_util::sync::CancellationToken;

use crate::services::execution_gate::ExecutionGateService;

/// Distinguishes human HTTP delegation calls from Agent MCP calls (`allow_reentry` guard).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DelegateCaller {
    /// Owner/device authenticated HTTP call (`POST /api/threads/{id}/delegate`).
    HumanHttp,
    /// Agent-authenticated MCP call (`thread_delegate`).
    AgentMcp {
        /// Verified calling Agent id from `ExecutionTokenRegistry`.
        actor_agent_id: AgentId,
    },
}

impl DelegateCaller {
    /// Whether the caller is a human owner HTTP request.
    #[must_use]
    pub const fn is_human(&self) -> bool {
        matches!(self, Self::HumanHttp)
    }
}

/// Summary returned by [`DelegationService::sweep_recovery`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoverySweepReport {
    /// Unclaimed terminal groups newly claimed in Phase 1.
    pub claimed_rollups: usize,
    /// `on_each_terminal` children newly notified.
    pub notified_children: usize,
    /// Unacked Phase-2 wakes processed.
    pub woken_groups: usize,
    /// Groups whose `rollup_wake_acked_at` was stamped during this sweep.
    pub acked_groups: usize,
}

/// Errors returned by [`DelegationService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DelegationServiceError {
    /// Invalid Thread handle or id (`400`).
    #[error("{0}")]
    InvalidRef(String),
    /// Thread or Agent not found (`404`).
    #[error("{0}")]
    NotFound(String),
    /// Human-owner-only override attempted by an Agent caller (`403 human_owner_required`).
    #[error("allow_reentry requires a human owner HTTP request")]
    HumanOwnerRequired,
    /// Policy refusal carrying a stable error code and HTTP status.
    #[error("{0}")]
    Refused(#[from] DelegationRefusal),
    /// Underlying database error.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl DelegationServiceError {
    /// Stable machine-readable wire error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidRef(_) => "invalid_thread_ref",
            Self::NotFound(_) => "not_found",
            Self::HumanOwnerRequired => "human_owner_required",
            Self::Refused(r) => r.code(),
            Self::Db(_) => "internal_error",
        }
    }

    /// Canonical HTTP status code.
    #[must_use]
    pub const fn http_status(&self) -> u16 {
        match self {
            Self::InvalidRef(_) => 400,
            Self::NotFound(_) => 404,
            Self::HumanOwnerRequired => 403,
            Self::Refused(r) => r.http_status(),
            Self::Db(_) => 500,
        }
    }
}

/// Orchestrates formal delegation lifecycle, scheduling, outbox recovery, and cancellation.
#[derive(Clone, Debug)]
pub struct DelegationService {
    store: DelegationStore,
    agents: AgentStore,
    rooms: RoomStore,
    scopes: ScopeStore,
    spaces: SpaceStore,
    execution_gate: ExecutionGateService,
    events: KernelEventPublisher,
    clock: Arc<dyn Clock>,
    random: Arc<dyn RandomSource>,
    tasks: std::sync::OnceLock<crate::services::tasks::TaskService>,
    wake: std::sync::OnceLock<crate::services::wake::WakeService>,
}

impl DelegationService {
    /// Constructs a new delegation service.
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "wires focused stores, gate, event publisher, clock, and RNG once"
    )]
    pub fn new(
        store: DelegationStore,
        agents: AgentStore,
        rooms: RoomStore,
        scopes: ScopeStore,
        spaces: SpaceStore,
        execution_gate: ExecutionGateService,
        events: KernelEventPublisher,
        clock: Arc<dyn Clock>,
        random: Arc<dyn RandomSource>,
    ) -> Self {
        Self {
            store,
            agents,
            rooms,
            scopes,
            spaces,
            execution_gate,
            events,
            clock,
            random,
            tasks: std::sync::OnceLock::new(),
            wake: std::sync::OnceLock::new(),
        }
    }

    /// Binds [`TaskService`](crate::services::tasks::TaskService) after construction so delegated
    /// children running in a claimed slot kick off cleanly.
    pub fn use_tasks(&self, tasks: crate::services::tasks::TaskService) {
        drop(self.tasks.set(tasks));
    }

    /// Binds [`WakeService`](crate::services::wake::WakeService) after construction so delegated
    /// child rooms wake their assignees immediately.
    pub fn use_wake(&self, wake: crate::services::wake::WakeService) {
        drop(self.wake.set(wake));
    }

    async fn wake_claimed_child(&self, thread_id: RoomId, task_id: Option<i64>) {
        if let Some(tid) = task_id.filter(|&id| id > 0)
            && let Some(tasks) = self.tasks.get()
        {
            let _ = tasks
                .workers()
                .kickoff(opensecond_core::task::TaskId::new(tid))
                .await;
        }
        if let Some(wake) = self.wake.get()
            && let Err(err) = wake.nudge(thread_id).await
        {
            tracing::warn!(%err, room = %thread_id, "failed waking delegated child room");
        }
    }

    /// Underlying database store.
    #[must_use]
    pub const fn store(&self) -> &DelegationStore {
        &self.store
    }

    fn next_id(&self, prefix: &str) -> String {
        let mut bytes = [0u8; 8];
        if self.random.fill(&mut bytes).is_err() {
            let nanos = self.clock.now().as_nanosecond().to_le_bytes();
            bytes.copy_from_slice(&nanos[..8]);
        }
        format!("{prefix}-{:016x}", u64::from_le_bytes(bytes))
    }

    /// Resolves a canonical Thread reference (`"42"`, `"thread-42"`, or `"T-9"`) to its room id.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`] when invalid or missing.
    pub async fn resolve_thread_room(&self, raw: &str) -> Result<RoomId, DelegationServiceError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(DelegationServiceError::InvalidRef(
                "thread id cannot be empty".to_owned(),
            ));
        }
        let lower = trimmed.to_ascii_lowercase();
        let room_num = if let Some(rest) = lower.strip_prefix("thread-") {
            rest.parse::<i64>().ok().filter(|&n| n > 0).ok_or_else(|| {
                DelegationServiceError::InvalidRef(format!("invalid thread ref '{trimmed}'"))
            })?
        } else if let Some(rest) = lower.strip_prefix("t-") {
            let tid = rest.parse::<i64>().ok().filter(|&n| n > 0).ok_or_else(|| {
                DelegationServiceError::InvalidRef(format!("invalid task ref '{trimmed}'"))
            })?;
            let found = self
                .rooms
                .of_task(opensecond_core::task::TaskId::new(tid))
                .await?;
            return found.map(|r| r.id).ok_or_else(|| {
                DelegationServiceError::NotFound(format!("thread '{trimmed}' not found"))
            });
        } else {
            trimmed
                .parse::<i64>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| {
                    DelegationServiceError::InvalidRef(format!("invalid thread ref '{trimmed}'"))
                })?
        };
        let room_id = RoomId::new(room_num);
        if self.rooms.get(room_id).await?.is_none() {
            return Err(DelegationServiceError::NotFound(format!(
                "thread-{} not found",
                room_id.get()
            )));
        }
        Ok(room_id)
    }

    /// Fans out child Threads under `parent_ref`, enforcing all hardened delegation invariants.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    #[expect(
        clippy::too_many_lines,
        reason = "orchestrates caller auth, roster checks, atomic creation, event publish, and slot scheduling"
    )]
    pub async fn delegate(
        &self,
        parent_ref: &str,
        req: DelegateThreadRequest,
        caller: DelegateCaller,
    ) -> Result<DelegateThreadResponse, DelegationServiceError> {
        if req.allow_reentry && !caller.is_human() {
            return Err(DelegationServiceError::HumanOwnerRequired);
        }
        let parent_room_id = self.resolve_thread_room(parent_ref).await?;
        let parent_meta = self.scopes.meta(parent_room_id).await?.ok_or_else(|| {
            DelegationServiceError::NotFound(format!("thread-{} not found", parent_room_id.get()))
        })?;
        if parent_meta.lifetime != opensecond_core::scope::ScopeLifetime::Bounded {
            return Err(DelegationServiceError::InvalidRef(format!(
                "room {} is not a bounded work thread",
                parent_room_id.get()
            )));
        }

        let parent_delegation_meta = self
            .store
            .get_thread_delegation_meta(parent_room_id)
            .await?
            .ok_or_else(|| {
                DelegationServiceError::InvalidRef(format!(
                    "thread-{} has no work facet to delegate",
                    parent_room_id.get()
                ))
            })?;

        let delegator_id = match &caller {
            DelegateCaller::AgentMcp { actor_agent_id } => actor_agent_id.clone(),
            DelegateCaller::HumanHttp => parent_delegation_meta
                .assignee_agent_id
                .clone()
                .unwrap_or(AgentId::MAIN),
        };
        let delegator_agent = self.load_agent(&delegator_id).await?;
        let space_kind = self
            .spaces
            .get(parent_meta.space)
            .await?
            .map_or(SpaceKind::Personal, |s| s.kind);
        let space_access = self.build_space_access().await?;

        let mut children = Vec::with_capacity(req.children.len());
        let mut hold_ids = Vec::with_capacity(req.children.len());
        let mut affected_agents = BTreeSet::new();
        for (idx, spec) in req.children.iter().enumerate() {
            let target_id = AgentId::parse(spec.assignee_agent_id.as_str()).map_err(|e| {
                DelegationServiceError::InvalidRef(format!(
                    "invalid assignee_agent_id for child {idx}: {e}"
                ))
            })?;
            let target_agent = self.load_agent(&target_id).await?;
            check_agent_roster_membership(
                &space_access,
                &delegator_agent,
                &target_agent,
                &parent_meta,
                space_kind,
                spec.guest,
            )?;
            affected_agents.insert(target_id.clone());
            children.push(NewDelegationChild {
                title: spec.title.clone(),
                brief: spec.brief.clone(),
                assignee_agent_id: target_id,
                depends_on_indices: spec.depends_on_indices.clone(),
                budget_allocated_cents: spec.budget_allocated_cents,
                guest: spec.guest,
                runtime_kind: spec.runtime_kind.clone(),
            });
            hold_ids.push(self.next_id("hold"));
        }

        let group_id = self.next_id("grp");
        let created = self
            .store
            .create_delegation_batch(
                CreateDelegationBatch {
                    group_id: group_id.clone(),
                    parent_thread_id: parent_room_id,
                    delegated_by_agent_id: delegator_id.clone(),
                    rollup_policy: api_to_core_rollup(req.rollup_policy),
                    dependency_failure_policy: api_to_core_dep_policy(
                        req.dependency_failure_policy,
                    ),
                    fail_fast: req.fail_fast,
                    summary_title: req.summary_title,
                    suspend_parent: req.suspend_parent,
                    allow_reentry: req.allow_reentry,
                    is_human_caller: caller.is_human(),
                    children,
                    hold_ids,
                },
                self.clock.now(),
            )
            .await
            .map_err(map_db_error)?;

        let event = ThreadDelegatedEvent {
            group_id: created.group_id.clone(),
            parent_thread_id: created.parent_thread_id.get(),
            child_thread_ids: created.children.iter().map(|c| c.thread_id.get()).collect(),
            delegated_by_agent_id: delegator_id.as_str().to_owned(),
            total_reserved_cents: created.total_reserved_cents,
        };
        if let Err(err) = self.events.publish_typed(TOPIC_THREAD_DELEGATED, &event) {
            tracing::warn!(%err, group = %created.group_id, "failed to publish kernel.thread.delegated");
        }

        // Post ONE quiet handoff line per created child in the parent room.
        let now = self.clock.now();
        for c in &created.children {
            let to_name = self
                .load_agent(&c.assignee_agent_id)
                .await
                .map_or_else(|_| c.assignee_agent_id.as_str().to_owned(), |a| a.name);
            let handoff_line = opensecond_core::room_post::format_delegation_handoff_line(
                &delegator_agent.name,
                &to_name,
                &c.title,
                c.thread_id,
            );
            if let Err(err) = self
                .store
                .post_event_message(parent_room_id, Some(&delegator_id), &handoff_line, now)
                .await
            {
                tracing::warn!(%err, parent = %parent_room_id, child = %c.thread_id, "failed to post quiet delegation handoff line");
            }
        }

        // If suspending the parent released its concurrency slot, kick that agent's queue too
        // so cross-tree waiters wake immediately (Slot Release Law).
        if req.suspend_parent
            && let Some(ref parent_agent) = parent_delegation_meta.assignee_agent_id
        {
            affected_agents.insert(parent_agent.clone());
        }
        // Kick slot scheduling for newly queued children (respecting Slot Release Law).
        for agent_id in affected_agents {
            while let Ok(Some(_)) = self.claim_next_slot(&agent_id).await {}
        }

        let mut child_summaries = Vec::with_capacity(created.children.len());
        for c in created.children {
            let meta = self.store.get_thread_delegation_meta(c.thread_id).await?;
            let current_state = meta.and_then(|m| m.delegation_state).unwrap_or(c.state);
            let (worktree_path, worktree_branch) =
                if c.runtime_kind.as_deref() == Some("coding_runner") {
                    (
                        Some(deterministic_worktree_path(c.thread_id)),
                        Some(deterministic_worktree_branch(c.thread_id)),
                    )
                } else {
                    (None, None)
                };
            child_summaries.push(DelegatedChildSummary {
                index: c.index,
                thread_id: ApiRoomId::new(c.thread_id.get()),
                handle: format!("thread-{}", c.thread_id.get()),
                task_id: ApiTaskId::new(c.task_id),
                title: c.title,
                assignee_agent_id: ConfiguredAgentId::new(c.assignee_agent_id.as_str()),
                state: core_to_api_state(current_state),
                depth: c.depth,
                root_thread_id: ApiRoomId::new(c.root_thread_id.get()),
                fence_token: c.fence_token,
                budget_allocated_cents: c.budget_allocated_cents,
                depends_on_thread_ids: c
                    .depends_on_thread_ids
                    .into_iter()
                    .map(|r| ApiRoomId::new(r.get()))
                    .collect(),
                worktree_path,
                worktree_branch,
            });
        }

        Ok(DelegateThreadResponse {
            group_id: created.group_id,
            parent_thread_id: ApiRoomId::new(created.parent_thread_id.get()),
            root_thread_id: ApiRoomId::new(created.root_thread_id.get()),
            parent_state: core_to_api_state(created.parent_state),
            total_reserved_cents: created.total_reserved_cents,
            children: child_summaries,
        })
    }

    /// Checks combined `parent_thread_id` + `room_links(kind='depends_on')` acyclicity for
    /// `thread_assign`.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn check_assign_acyclicity(
        &self,
        thread_id: RoomId,
        target_agent_id: &AgentId,
    ) -> Result<(), DelegationServiceError> {
        self.store
            .check_assign_acyclicity(thread_id, target_agent_id)
            .await
            .map_err(map_db_error)
    }

    /// Attempts to claim a `Running` concurrency slot for `thread_id`.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn claim_thread_slot(
        &self,
        thread_id: RoomId,
    ) -> Result<ClaimSlotOutcome, DelegationServiceError> {
        self.store
            .claim_thread_slot(thread_id, self.clock.now())
            .await
            .map_err(map_db_error)
    }

    /// Claims a `Running` concurrency slot for the oldest runnable `Queued` Thread assigned to
    /// `agent_id`.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn claim_next_slot(
        &self,
        agent_id: &AgentId,
    ) -> Result<Option<ClaimedThread>, DelegationServiceError> {
        let claimed = self
            .store
            .try_claim_next_queued(agent_id, self.clock.now())
            .await
            .map_err(map_db_error)?;
        if let Some(ref c) = claimed {
            let task_id = self
                .rooms
                .get(c.thread_id)
                .await
                .ok()
                .flatten()
                .and_then(|r| r.task.map(opensecond_core::task::TaskId::get));
            self.wake_claimed_child(c.thread_id, task_id).await;
        }
        Ok(claimed)
    }

    /// Transitions `thread_id` to `next`, performing post-commit token/lease revocation,
    /// escalation notes for `block_dependents`, `kernel.delegation.rolled_up` emission, Phase-2
    /// parent wake acknowledgement, and slot scheduling.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn transition_state(
        &self,
        thread_id: RoomId,
        next: DelegationState,
        reason: Option<&str>,
    ) -> Result<TransitionResult, DelegationServiceError> {
        let res = self
            .store
            .transition_state(thread_id, next, reason, self.clock.now())
            .await
            .map_err(map_db_error)?;
        self.apply_post_transition_effects(&res, true).await;
        Ok(res)
    }

    /// Performs a state transition and Phase-1 rollup claim **without** dispatching Phase-2 wake
    /// (used to verify crash-recovery healing between Phase-1 commit and parent wake).
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn transition_state_phase1_only(
        &self,
        thread_id: RoomId,
        next: DelegationState,
        reason: Option<&str>,
    ) -> Result<TransitionResult, DelegationServiceError> {
        let res = self
            .store
            .transition_state(thread_id, next, reason, self.clock.now())
            .await
            .map_err(map_db_error)?;
        self.apply_post_transition_effects(&res, false).await;
        Ok(res)
    }

    /// Completes a delegated child Thread and processes rollups/wakes.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn complete_child(
        &self,
        thread_id: RoomId,
        summary: Option<&str>,
    ) -> Result<TransitionResult, DelegationServiceError> {
        self.transition_state(thread_id, DelegationState::Completed, summary)
            .await
    }

    /// Fails a delegated child Thread, triggering `I-DEL-6b` propagation, revocation, and rollups.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn fail_child(
        &self,
        thread_id: RoomId,
        reason: Option<&str>,
    ) -> Result<TransitionResult, DelegationServiceError> {
        self.transition_state(thread_id, DelegationState::Failed, reason)
            .await
    }

    /// Pauses a running Thread into `WaitingApproval`, releasing its concurrency slot immediately.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn pause_for_approval(
        &self,
        thread_id: RoomId,
    ) -> Result<TransitionResult, DelegationServiceError> {
        self.transition_state(thread_id, DelegationState::WaitingApproval, None)
            .await
    }

    /// Resumes an approved Thread into `Queued` and attempts to claim a slot if available.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn resume_from_approval(
        &self,
        thread_id: RoomId,
    ) -> Result<ClaimSlotOutcome, DelegationServiceError> {
        let _ = self
            .transition_state(thread_id, DelegationState::Queued, None)
            .await?;
        self.claim_thread_slot(thread_id).await
    }

    /// Runs the two-phase outbox recovery sweep for unclaimed terminal groups, unnotified
    /// `OnEachTerminal` children, and unacked parent wakes.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn sweep_recovery(&self) -> Result<RecoverySweepReport, DelegationServiceError> {
        let data = self
            .store
            .sweep_recovery(self.clock.now())
            .await
            .map_err(map_db_error)?;
        let mut report = RecoverySweepReport {
            claimed_rollups: data.newly_claimed_rollups.len(),
            notified_children: data.newly_notified_children.len(),
            woken_groups: data.unacked_wakes.len(),
            acked_groups: 0,
        };
        for wake in &data.newly_claimed_rollups {
            self.emit_rolled_up(wake);
        }
        for wake in &data.unacked_wakes {
            let acked = self.dispatch_parent_wake(wake).await;
            if acked {
                report.acked_groups += 1;
            }
        }
        Ok(report)
    }

    /// Periodic background loop sweeping unclaimed and unacked delegation outbox records.
    pub async fn keep_sweeping(self, interval: Duration, stopping: CancellationToken) {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                () = stopping.cancelled() => return,
                _ = ticker.tick() => {
                    if let Err(err) = self.sweep_recovery().await {
                        tracing::warn!(%err, "delegation recovery sweep failed");
                    }
                }
            }
        }
    }

    /// Cancels delegated work (`Single` or `Cascade`), committing DB cancellation atomically
    /// before revoking tokens and invoking [`crate::services::execution_gate::LeaseRevoker`]s.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn cancel(
        &self,
        thread_ref: &str,
        req: CancelDelegationRequest,
    ) -> Result<CancelDelegationResponse, DelegationServiceError> {
        let target_room_id = self.resolve_thread_room(thread_ref).await?;
        let mode = match req.mode {
            ApiCancelMode::Single => CancelMode::Single,
            ApiCancelMode::Cascade => CancelMode::Cascade,
        };
        let res = self
            .store
            .cancel_delegation(target_room_id, mode, self.clock.now())
            .await
            .map_err(map_db_error)?;

        let mut withdrawn_approvals = 0u64;
        let mut refunded_cents = 0u64;
        let mut canceled_ids = Vec::with_capacity(res.canceled.len());
        let mut freed_agents = BTreeSet::new();
        for rec in &res.canceled {
            canceled_ids.push(ApiRoomId::new(rec.thread_id.get()));
            withdrawn_approvals = withdrawn_approvals.saturating_add(rec.withdrawn_approvals);
            refunded_cents = refunded_cents.saturating_add(rec.refunded_cents);
            if let Some(ref agent) = rec.assignee_agent_id {
                freed_agents.insert(agent.clone());
            }
            // Post-commit token revocation & LeaseRevoker invocation.
            self.execution_gate
                .on_fence_bumped(rec.thread_id, rec.old_fence)
                .await;
        }
        for wake in &res.rollups_claimed {
            self.emit_rolled_up(wake);
            let _ = self.dispatch_parent_wake(wake).await;
        }
        for agent_id in freed_agents {
            while let Ok(Some(_)) = self.claim_next_slot(&agent_id).await {}
        }

        Ok(CancelDelegationResponse {
            thread_id: ApiRoomId::new(target_room_id.get()),
            mode: req.mode,
            canceled_thread_ids: canceled_ids,
            withdrawn_approvals,
            refunded_cents,
        })
    }

    /// Lists delegation groups created under `thread_ref`.
    ///
    /// # Errors
    ///
    /// [`DelegationServiceError`].
    pub async fn list_groups(
        &self,
        thread_ref: &str,
    ) -> Result<DelegationGroupListResponse, DelegationServiceError> {
        let room_id = self.resolve_thread_room(thread_ref).await?;
        let rows = self.store.list_groups_for_parent(room_id).await?;
        let groups = rows
            .into_iter()
            .map(|(g, children)| group_to_api(g, children))
            .collect();
        Ok(DelegationGroupListResponse {
            thread_id: ApiRoomId::new(room_id.get()),
            groups,
        })
    }

    async fn apply_post_transition_effects(&self, res: &TransitionResult, dispatch_wake: bool) {
        let mut freed_agents = BTreeSet::new();
        if let Some(ref rec) = res.self_revoked {
            self.execution_gate
                .on_fence_bumped(rec.thread_id, rec.old_fence)
                .await;
            if let Some(ref agent) = rec.assignee_agent_id {
                freed_agents.insert(agent.clone());
            }
        } else if (res.new_state.is_terminal() || !res.new_state.holds_concurrency_slot())
            && let Ok(Some(meta)) = self.store.get_thread_delegation_meta(res.thread_id).await
            && let Some(agent) = meta.assignee_agent_id
        {
            freed_agents.insert(agent);
        }
        for rec in &res.propagated_canceled {
            self.execution_gate
                .on_fence_bumped(rec.thread_id, rec.old_fence)
                .await;
            if let Some(ref agent) = rec.assignee_agent_id {
                freed_agents.insert(agent.clone());
            }
        }
        if !res.propagated_blocked.is_empty()
            && let Some(parent_id) = res.parent_thread_id
        {
            let ids: Vec<String> = res
                .propagated_blocked
                .iter()
                .map(|r| format!("thread-{}", r.get()))
                .collect();
            let note = format!(
                "Delegation escalation: thread-{} failed; dependent(s) {} moved to blocked.",
                res.thread_id.get(),
                ids.join(", ")
            );
            if let Err(err) = self
                .store
                .post_event_message(parent_id, None, &note, self.clock.now())
                .await
            {
                tracing::warn!(%err, parent = %parent_id, "failed to post block_dependents escalation note");
            }
        }
        if let Some(ref wake) = res.rollup_claimed {
            self.emit_rolled_up(wake);
            if dispatch_wake {
                let _ = self.dispatch_parent_wake(wake).await;
            }
        }
        if let Some(ref wake) = res.each_terminal_notified {
            self.emit_rolled_up(wake);
            if dispatch_wake {
                let _ = self.dispatch_parent_wake(wake).await;
            }
        }
        if dispatch_wake {
            for agent_id in freed_agents {
                while let Ok(Some(_)) = self.claim_next_slot(&agent_id).await {}
            }
        }
    }

    async fn dispatch_parent_wake(&self, wake: &ClaimedRollupWake) -> bool {
        // Claiming the parent slot transitions Queued -> Running AND atomically stamps
        // rollup_wake_acked_at; if parent is at cap or non-queued, explicitly ack wake delivery.
        if let Ok(ClaimSlotOutcome::Claimed { .. }) = self
            .store
            .claim_thread_slot(wake.parent_thread_id, self.clock.now())
            .await
        {
            return true;
        }
        // Only ack groups whose Phase-1 rollup message is persisted (OnEachTerminal uses per-child
        // child_rollup_notified_at and does not populate thread_delegation_groups.rollup_message_id).
        self.store
            .ack_rollup_wake(&wake.group_id, self.clock.now())
            .await
            .unwrap_or(false)
    }

    fn emit_rolled_up(&self, wake: &ClaimedRollupWake) {
        let event = DelegationRolledUpEvent {
            group_id: wake.group_id.clone(),
            parent_thread_id: wake.parent_thread_id.get(),
            rollup_message_id: wake.rollup_message_id,
            terminal_counts: DelegationTerminalCounts {
                total: wake.terminal_counts.total,
                completed: wake.terminal_counts.completed,
                failed: wake.terminal_counts.failed,
                canceled: wake.terminal_counts.canceled,
            },
        };
        if let Err(err) = self
            .events
            .publish_typed(TOPIC_DELEGATION_ROLLED_UP, &event)
        {
            tracing::warn!(%err, group = %wake.group_id, "failed to publish kernel.delegation.rolled_up");
        }
    }

    async fn load_agent(&self, id: &AgentId) -> Result<Agent, DelegationServiceError> {
        if id.is_main() {
            return Ok(Agent::main());
        }
        self.agents
            .get(id)
            .await?
            .ok_or_else(|| DelegationServiceError::NotFound(format!("agent '{id}' not found")))
    }

    async fn build_space_access(
        &self,
    ) -> Result<opensecond_core::rebac::SpaceAccess, DelegationServiceError> {
        let mut access = opensecond_core::rebac::SpaceAccess::new().map_err(|err| {
            DelegationServiceError::Db(DbError::CorruptValue {
                column: "configured_agents.home_space",
                value: err.to_string(),
            })
        })?;
        let all_agents = self.agents.list().await?;
        for agent in &all_agents {
            if let Err(err) =
                access.bind_agent_space(&agent.id, agent.home_space, agent.principal_kind)
            {
                tracing::warn!(agent = %agent.id, %err, "skipping corrupt agent Space binding");
            }
        }
        if !all_agents.iter().any(|agent| agent.id.is_main()) {
            let main = Agent::main();
            if let Err(err) =
                access.bind_agent_space(&main.id, main.home_space, main.principal_kind)
            {
                tracing::warn!(%err, "failed to bind default agent Space");
            }
        }
        Ok(access)
    }
}

fn map_db_error(err: DelegationDbError) -> DelegationServiceError {
    match err {
        DelegationDbError::NotFound(id) => {
            DelegationServiceError::NotFound(format!("thread-{id} not found"))
        }
        DelegationDbError::NotBounded(id) => {
            DelegationServiceError::InvalidRef(format!("room {id} is not a bounded work thread"))
        }
        DelegationDbError::AgentNotFound(id) => {
            DelegationServiceError::NotFound(format!("agent '{id}' not found"))
        }
        DelegationDbError::Refused(r) => DelegationServiceError::Refused(r),
        DelegationDbError::Db(db) => DelegationServiceError::Db(db),
        other => DelegationServiceError::InvalidRef(other.to_string()),
    }
}

const fn api_to_core_rollup(policy: ApiRollupPolicy) -> RollupPolicy {
    match policy {
        ApiRollupPolicy::OnAllSiblingsTerminal => RollupPolicy::OnAllSiblingsTerminal,
        ApiRollupPolicy::OnEachTerminal => RollupPolicy::OnEachTerminal,
        ApiRollupPolicy::Manual => RollupPolicy::Manual,
    }
}

const fn core_to_api_rollup(policy: RollupPolicy) -> ApiRollupPolicy {
    match policy {
        RollupPolicy::OnAllSiblingsTerminal => ApiRollupPolicy::OnAllSiblingsTerminal,
        RollupPolicy::OnEachTerminal => ApiRollupPolicy::OnEachTerminal,
        RollupPolicy::Manual => ApiRollupPolicy::Manual,
    }
}

const fn api_to_core_dep_policy(policy: ApiDependencyFailurePolicy) -> DependencyFailurePolicy {
    match policy {
        ApiDependencyFailurePolicy::CancelDependents => DependencyFailurePolicy::CancelDependents,
        ApiDependencyFailurePolicy::BlockDependents => DependencyFailurePolicy::BlockDependents,
    }
}

const fn core_to_api_dep_policy(policy: DependencyFailurePolicy) -> ApiDependencyFailurePolicy {
    match policy {
        DependencyFailurePolicy::CancelDependents => ApiDependencyFailurePolicy::CancelDependents,
        DependencyFailurePolicy::BlockDependents => ApiDependencyFailurePolicy::BlockDependents,
    }
}

const fn core_to_api_state(state: DelegationState) -> ApiDelegationState {
    match state {
        DelegationState::Queued => ApiDelegationState::Queued,
        DelegationState::Running => ApiDelegationState::Running,
        DelegationState::WaitingApproval => ApiDelegationState::WaitingApproval,
        DelegationState::WaitingChildren => ApiDelegationState::WaitingChildren,
        DelegationState::Blocked => ApiDelegationState::Blocked,
        DelegationState::Completed => ApiDelegationState::Completed,
        DelegationState::Failed => ApiDelegationState::Failed,
        DelegationState::Canceled => ApiDelegationState::Canceled,
    }
}

fn group_to_api(
    group: StoredDelegationGroup,
    children: Vec<StoredGroupChild>,
) -> DelegationGroupSummary {
    DelegationGroupSummary {
        group_id: group.id,
        parent_thread_id: ApiRoomId::new(group.parent_thread_id.get()),
        delegated_by_agent_id: ConfiguredAgentId::new(group.delegated_by_agent_id.as_str()),
        rollup_policy: core_to_api_rollup(group.rollup_policy),
        dependency_failure_policy: core_to_api_dep_policy(group.dependency_failure_policy),
        fail_fast: group.fail_fast,
        expected_count: group.expected_count,
        summary_title: group.summary_title,
        total_reserved_cents: group.total_reserved_cents,
        rollup_message_id: group.rollup_message_id,
        wake_acked: group.rollup_wake_acked_at.is_some(),
        children: children
            .into_iter()
            .map(|c| DelegationGroupBlockChild {
                thread_id: ApiRoomId::new(c.thread_id.get()),
                title: c.title,
                assignee_agent_id: c
                    .assignee_agent_id
                    .map(|a| ConfiguredAgentId::new(a.as_str())),
                state: core_to_api_state(c.state),
                depth: c.depth,
                fence_token: c.fence_token,
                budget_allocated_cents: c.budget_allocated_cents,
                budget_spent_cents: c.budget_spent_cents,
            })
            .collect(),
    }
}
