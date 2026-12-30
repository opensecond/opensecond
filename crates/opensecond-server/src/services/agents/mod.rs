//! Agents as the owner configures them, from a signed-in device only: each agent with its room,
//! channels, tools, accounts and policies; the external approvers; and the trusted requesters.
//! No agent tool reaches this service's writes.
//!
//! The rules are `opensecond_core`'s, checked again by the store: the default agent can't be deleted,
//! renamed, given a persona or narrowed; a tool that acts as the owner is no other agent's; a
//! fixed-core kind is the owner's whatever a policy says. A new agent gets a room of its own,
//! made with it in one transaction. An agent with approval history is disabled, not deleted.

pub mod conversations;
mod inbound;
mod messaging;
pub use opensecond_server_chat::agent_scope as scope;
pub mod slack;
pub(crate) use opensecond_server_chat::agent_wire as wire;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use opensecond_api::agents::{
    AccountsRequest, AgentChange, AgentPage, AgentRow, AgentSpaceRelation, AgentSupervisionAction,
    AgentSupervisionActionRequest, AgentSupervisionActionResponse, AgentSupervisionChange,
    AgentsPage, AgentsQuery, Approver, ApproverChange, ApproversPage, ChannelsRequest,
    ExemptionsPage, ExemptionsRequest, NewAgent, PoliciesRequest, ToolsRequest,
    TrustedRequestersPage,
};
use opensecond_api::patch::Patch;
use opensecond_core::agents::{Agent, AgentError, AgentId, AgentPrincipalKind};
use opensecond_core::approvals::{ApproverId, ApproverRecord};
use opensecond_core::rebac::SpaceAccess;
use opensecond_core::supervise::{
    self, AgentBudgetInput, BudgetDimension, BudgetStatus, EscalationTrigger, SuperviseError,
    TreeError,
};
use opensecond_core::task::ProjectId;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{
    AgentStore, AgentStoreError, ApprovalStore, ComputeStore, DbError, ScopeStore, SpaceStore,
};

pub use self::conversations::{AgentConversations, ConversationError, ConversationParts, Reply};
pub use self::inbound::InboundError;
pub use self::messaging::{AgentSendError, AgentSendReceipt};

/// Why an agent, or something configured around one, was not read or written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AgentServiceError {
    /// The body asks for something an agent or its lists may not be (400).
    #[error("{0}")]
    Refused(String),
    /// A request was refused with a structured wire error code (400).
    #[error("{message}")]
    RefusedCode {
        /// Human-readable reason.
        message: String,
        /// Stable machine-readable code (`ErrorBody.code`).
        code: &'static str,
    },
    /// Action forbidden by Space or compute isolation policy (403).
    #[error("{message}")]
    Forbidden {
        /// Human-readable reason.
        message: String,
        /// Stable machine-readable code (`ErrorBody.code`).
        code: &'static str,
    },
    /// Request refused by a semantic Space or principal invariant (422).
    #[error("{message}")]
    Unprocessable {
        /// Human-readable reason.
        message: String,
        /// Stable machine-readable code (`ErrorBody.code`).
        code: &'static str,
    },
    /// There is no such agent or approver (404).
    #[error("{0}")]
    NotFound(String),
    /// It clashes with what is there (409): an id taken, a room another agent's, an agent with
    /// approval history, an approver a policy names.
    #[error("{0}")]
    Conflict(String),
    /// The database failed (500).
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<AgentStoreError> for AgentServiceError {
    fn from(error: AgentStoreError) -> Self {
        let words = error.to_string();
        match error {
            AgentStoreError::Invalid(AgentError::ExternalPrincipalInPersonalSpace) => {
                Self::Unprocessable {
                    message: words,
                    code: "external_principal_personal_space_forbidden",
                }
            }
            AgentStoreError::Invalid(AgentError::HomeSpaceImmutable { .. }) => Self::RefusedCode {
                message: words,
                code: "home_space_immutable",
            },
            AgentStoreError::Invalid(_)
            | AgentStoreError::Policy(_)
            | AgentStoreError::Exemption(_)
            | AgentStoreError::Approver(_)
            | AgentStoreError::NoRoom(_)
            | AgentStoreError::NoSpace(_)
            | AgentStoreError::RoomSpaceMismatch { .. }
            | AgentStoreError::NoProject(_)
            | AgentStoreError::NoApprover(_) => Self::Refused(words),
            AgentStoreError::NoAgent(_) => Self::NotFound(words),
            AgentStoreError::Db(error) => Self::Db(error),
            _ => Self::Conflict(words),
        }
    }
}

/// Reads and changes agents, approvers and trusted requesters. Cheap to clone.
#[derive(Clone, Debug)]
pub struct AgentService {
    agents: AgentStore,
    approvals: ApprovalStore,
    scopes: ScopeStore,
    spaces: SpaceStore,
    compute: ComputeStore,
    clock: Arc<dyn Clock>,
    execution_gate: std::sync::OnceLock<crate::services::execution_gate::ExecutionGateService>,
    sync: std::sync::OnceLock<crate::services::sync::SyncService>,
}

impl AgentService {
    /// The service over the stores, at `clock`'s time.
    #[must_use]
    pub fn new(
        agents: AgentStore,
        approvals: ApprovalStore,
        scopes: ScopeStore,
        spaces: SpaceStore,
        compute: ComputeStore,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            agents,
            approvals,
            scopes,
            spaces,
            compute,
            clock,
            execution_gate: std::sync::OnceLock::new(),
            sync: std::sync::OnceLock::new(),
        }
    }

    /// Binds [`ExecutionGateService`](crate::services::execution_gate::ExecutionGateService) so
    /// disabling or pausing an Agent immediately revokes all active tokens and triggers revokers.
    pub fn use_execution_gate(&self, gate: crate::services::execution_gate::ExecutionGateService) {
        drop(self.execution_gate.set(gate));
    }

    /// Binds [`SyncService`](crate::services::sync::SyncService) so agent mutations broadcast
    /// typed SSE `v=5` `agent_updated` events.
    pub fn use_sync(&self, sync: crate::services::sync::SyncService) {
        drop(self.sync.set(sync));
    }

    async fn publish_agent_updated(&self, id: &str, deleted: bool) {
        if let Some(sync) = self.sync.get() {
            sync.publish_agent(id, deleted).await;
        }
    }

    /// Returns every configured agent row (including `main`) for delta sync hydration.
    ///
    /// # Errors
    ///
    /// The database's.
    pub(crate) async fn all_rows(&self) -> Result<Vec<AgentRow>, DbError> {
        let agents = self.agents.list().await?;
        let pending = self.pending().await?;
        Ok(agents
            .iter()
            .map(|agent| wire::agent_row(agent, pending.get(&agent.id).copied().unwrap_or(0)))
            .collect())
    }

    /// Returns a single configured agent row for SSE `v=5` `agent_updated` hydration.
    ///
    /// # Errors
    ///
    /// The database's.
    pub(crate) async fn row_for(&self, id: &AgentId) -> Result<Option<AgentRow>, DbError> {
        let Some(agent) = self.agents.get(id).await? else {
            return Ok(None);
        };
        let pending = self.pending().await?;
        Ok(Some(wire::agent_row(
            &agent,
            pending.get(&agent.id).copied().unwrap_or(0),
        )))
    }

    /// The agents' store, for the areas that read an agent's lists as they act.
    #[must_use]
    pub fn store(&self) -> &AgentStore {
        &self.agents
    }

    /// How many requests wait on an answer, per agent id.
    async fn pending(&self) -> Result<HashMap<AgentId, u32>, DbError> {
        Ok(self.approvals.pending_counts().await?.into_iter().collect())
    }

    /// Every agent, the default agent first.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn list(&self) -> Result<AgentsPage, DbError> {
        match self.list_filtered(&AgentsQuery::default()).await {
            Ok(page) => Ok(page),
            Err(AgentServiceError::Db(err)) => Err(err),
            Err(other) => {
                tracing::warn!(error = %other, "unfiltered agent listing returned non-db error");
                Ok(AgentsPage::default())
            }
        }
    }

    /// Lists agents matching `query`, enforcing `opensecond-rebac` Space membership when
    /// `query.space` is given.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::RefusedCode`] for a non-positive `space` filter or
    /// [`AgentServiceError::Db`].
    pub async fn list_filtered(
        &self,
        query: &AgentsQuery,
    ) -> Result<AgentsPage, AgentServiceError> {
        if let Some(space_id) = query.space
            && space_id <= 0
        {
            return Err(AgentServiceError::RefusedCode {
                message: "space must be a positive integer".to_owned(),
                code: "invalid_space_id",
            });
        }
        let all_agents = self.agents.list().await?;
        let pending = self.pending().await?;
        let supervision_meta = self.supervision_meta_map(&all_agents, &pending);
        let brains: HashMap<String, _> = self
            .compute
            .list_brains()
            .await?
            .into_iter()
            .map(|brain| (brain.agent_id.clone(), brain))
            .collect();
        let brain_for = |agent: &Agent| {
            brains.get(agent.id.as_str()).map(|brain| {
                crate::services::compute::convert::brain_to_api(agent.id.as_str(), Some(brain))
            })
        };
        let meta_for = |agent: &Agent| {
            supervision_meta
                .get(agent.id.as_str())
                .cloned()
                .unwrap_or_default()
        };
        let core_kind = query.principal_kind.map(wire::principal_kind_from_api);
        let include_disabled = query.include_disabled.unwrap_or(query.space.is_none());

        let Some(space_raw) = query.space else {
            let agents = all_agents
                .iter()
                .filter(|agent| include_disabled || agent.enabled)
                .filter(|agent| core_kind.is_none_or(|kind| agent.principal_kind == kind))
                .map(|agent| {
                    wire::agent(
                        agent,
                        pending.get(&agent.id).copied().unwrap_or(0),
                        None,
                        brain_for(agent),
                        meta_for(agent),
                    )
                })
                .collect();
            return Ok(AgentsPage { agents });
        };

        let space = SpaceId::new(space_raw);
        let access = hydrate_agent_space_access(&all_agents)?;
        let home_ids: BTreeSet<AgentId> = access
            .list_space_agents(space, core_kind, None)
            .map_err(|err| AgentServiceError::Refused(err.to_string()))?
            .into_iter()
            .collect();

        let mut agents: Vec<opensecond_api::agents::Agent> = all_agents
            .iter()
            .filter(|agent| include_disabled || agent.enabled)
            .filter(|agent| home_ids.contains(&agent.id))
            .map(|agent| {
                wire::agent(
                    agent,
                    pending.get(&agent.id).copied().unwrap_or(0),
                    Some(AgentSpaceRelation::Home),
                    brain_for(agent),
                    meta_for(agent),
                )
            })
            .collect();

        if query.include_guests {
            let guest_ids: BTreeSet<AgentId> = self
                .scopes
                .guest_agents_in_space(space)
                .await?
                .into_iter()
                .collect();
            for agent in &all_agents {
                if !home_ids.contains(&agent.id)
                    && guest_ids.contains(&agent.id)
                    && (include_disabled || agent.enabled)
                    && core_kind.is_none_or(|kind| agent.principal_kind == kind)
                {
                    agents.push(wire::agent(
                        agent,
                        pending.get(&agent.id).copied().unwrap_or(0),
                        Some(AgentSpaceRelation::Guest),
                        brain_for(agent),
                        meta_for(agent),
                    ));
                }
            }
        }

        Ok(AgentsPage { agents })
    }

    /// The state's `agents`: every agent with its pending count, the default agent first, or
    /// none at all when the default agent is the only one (an installation without agents
    /// shows nothing new).
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn state_rows(&self) -> Result<Vec<AgentRow>, DbError> {
        let agents = self.agents.list().await?;
        if agents.iter().all(|agent| agent.id.is_main()) {
            return Ok(Vec::new());
        }
        let pending = self.pending().await?;
        Ok(agents
            .iter()
            .map(|agent| wire::agent_row(agent, pending.get(&agent.id).copied().unwrap_or(0)))
            .collect())
    }

    /// The agent `id` with its lists.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::NotFound`], or the database's.
    pub async fn page(&self, id: &str) -> Result<AgentPage, AgentServiceError> {
        let id = known_agent(id)?;
        let agent = self.existing(&id).await?;
        self.page_of(&agent).await
    }

    async fn existing(&self, id: &AgentId) -> Result<Agent, AgentServiceError> {
        self.agents
            .get(id)
            .await?
            .ok_or_else(|| AgentServiceError::NotFound(format!("no agent {id}")))
    }

    fn supervision_meta_map(
        &self,
        all_agents: &[Agent],
        pending: &HashMap<AgentId, u32>,
    ) -> HashMap<String, wire::AgentSupervisionMeta> {
        let _ = self;
        let tree = crate::services::executions::build_agent_tree_from_core(all_agents);
        let budgets = supervise::compute_budget_summaries(
            &tree,
            all_agents.iter().map(|agent| AgentBudgetInput {
                id: agent.id.as_str(),
                limit_cents: agent.budget_limit_cents,
                own_spent_cents: agent.budget_spent_cents,
            }),
        );
        let mut out = HashMap::with_capacity(all_agents.len());
        for agent in all_agents {
            let budget = budgets.get(agent.id.as_str()).copied();
            let has_escalation = pending.get(&agent.id).copied().unwrap_or(0) > 0
                || agent.escalation_note.is_some()
                || budget.is_some_and(|b| b.brake == BudgetStatus::HardBrake);
            let node = supervise::supervise_agent_id(agent.id.as_str())
                .ok()
                .and_then(|id| tree.get(&id).cloned().zip(tree.depth_of(&id)));
            let (role_tier, depth) = node.map_or((None, None), |(n, d)| {
                (
                    Some(wire::role_tier_to_api(n.role_tier)),
                    u32::try_from(d).ok(),
                )
            });
            let (surface, drawer_lead) =
                match supervise::project_agent(&tree, agent.id.as_str(), has_escalation) {
                    Ok(proj) => (
                        Some(opensecond_api::execution::AttentionSurface::from(
                            proj.surface.as_str(),
                        )),
                        proj.drawer_lead,
                    ),
                    Err(_) => (None, None),
                };
            out.insert(
                agent.id.as_str().to_owned(),
                wire::AgentSupervisionMeta {
                    role_tier,
                    depth,
                    surface,
                    drawer_lead,
                    budget: budget.map(wire::budget_summary_to_api),
                },
            );
        }
        out
    }

    async fn validate_hierarchy(
        &self,
        proposed: &Agent,
        is_new: bool,
    ) -> Result<(), AgentServiceError> {
        let mut all = self.agents.list().await?;
        if is_new {
            if all.iter().any(|a| a.id == proposed.id) {
                return Err(AgentServiceError::Conflict(format!(
                    "there is an agent {} already",
                    proposed.id
                )));
            }
            all.push(proposed.clone());
        } else if let Some(slot) = all.iter_mut().find(|a| a.id == proposed.id) {
            *slot = proposed.clone();
        } else {
            all.push(proposed.clone());
        }
        let inputs = all.iter().map(supervise::agent_to_supervise_input);
        supervise::validate_agent_hierarchy(inputs)
            .map(|_| ())
            .map_err(|err| map_supervise_error(&err))
    }

    async fn page_of(&self, agent: &Agent) -> Result<AgentPage, AgentServiceError> {
        let all_agents = self.agents.list().await?;
        let pending = self.pending().await?;
        let supervision_meta = self.supervision_meta_map(&all_agents, &pending);
        let id = &agent.id;
        let brain = self.compute.get_brain(id.as_str()).await?.map(|brain| {
            crate::services::compute::convert::brain_to_api(id.as_str(), Some(&brain))
        });
        let meta = supervision_meta
            .get(id.as_str())
            .cloned()
            .unwrap_or_default();
        Ok(AgentPage {
            agent: wire::agent(
                agent,
                pending.get(id).copied().unwrap_or(0),
                None,
                brain,
                meta,
            ),
            channels: self
                .agents
                .channels(id)
                .await?
                .iter()
                .map(wire::channel_to_api)
                .collect(),
            tools: self
                .agents
                .tools(id)
                .await?
                .iter()
                .map(wire::tool_to_api)
                .collect(),
            accounts: self
                .agents
                .accounts(id)
                .await?
                .iter()
                .map(wire::account_to_api)
                .collect(),
            policies: self
                .agents
                .policies(id)
                .await?
                .iter()
                .map(wire::policy_to_api)
                .collect(),
        })
    }

    /// Resolves the target `home_space` for a [`NewAgent`] payload before persistence:
    /// explicit `home_space` when given, else `room`'s Space if `room` is given, else Personal Space.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::RefusedCode`] when `home_space` is non-positive,
    /// [`AgentServiceError::Refused`] when `home_space` does not exist, or
    /// [`AgentServiceError::Db`].
    pub async fn resolve_new_agent_home_space(
        &self,
        new: &NewAgent,
    ) -> Result<SpaceId, AgentServiceError> {
        let resolved = if let Some(space_id) = new.home_space {
            if space_id <= 0 {
                return Err(AgentServiceError::RefusedCode {
                    message: "homeSpace must be a positive integer".to_owned(),
                    code: "invalid_space_id",
                });
            }
            SpaceId::new(space_id)
        } else if let Some(room) = new.dm_room_id.or(new.room) {
            self.scopes
                .meta(RoomId::new(room.get()))
                .await?
                .map_or(SpaceId::PERSONAL, |meta| meta.space)
        } else {
            SpaceId::PERSONAL
        };
        if self.spaces.get(resolved).await?.is_none() {
            return Err(AgentServiceError::Refused(format!("no space {resolved}")));
        }
        Ok(resolved)
    }

    /// Makes the agent `new`, in the room it names or (none named) in a new room of its own.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::Refused`] for an agent that can't be one (Main as its room, a room,
    /// space or project that isn't there), [`AgentServiceError::Unprocessable`] when an
    /// external-principal agent targets the Personal Space, [`AgentServiceError::Conflict`] for
    /// an id taken or a room another agent's, or the database's.
    pub async fn create(&self, new: &NewAgent) -> Result<AgentPage, AgentServiceError> {
        let default_home_space = self.resolve_new_agent_home_space(new).await?;
        let agent = wire::new_agent(new, default_home_space).map_err(AgentServiceError::Refused)?;
        if agent.id.is_main() {
            return Err(AgentServiceError::Conflict(
                "main is the default agent's id".to_owned(),
            ));
        }
        let explicit_room = new.dm_room_id.or(new.room);
        let headless = explicit_room.is_none() && new.create_dm_room == Some(false);
        if explicit_room.is_some() || headless {
            agent
                .validate()
                .map_err(|err| AgentServiceError::Refused(err.to_string()))?;
        }
        self.validate_hierarchy(&agent, true).await?;
        let now = self.clock.now();
        let agent = if explicit_room.is_some() || headless {
            self.agents.create(&agent, now).await?;
            agent
        } else {
            self.agents.create_in_new_room(&agent, now).await?
        };
        self.publish_agent_updated(agent.id.as_str(), false).await;
        self.page_of(&agent).await
    }

    /// Changes the agent `id` as `change` says.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::Refused`] for a change the rules refuse (the default agent's name,
    /// persona or principal), [`AgentServiceError::Unprocessable`] when switching a Personal Space
    /// agent to `external_principal`, [`AgentServiceError::NotFound`], or the database's.
    pub async fn change(
        &self,
        id: &str,
        change: &AgentChange,
    ) -> Result<AgentPage, AgentServiceError> {
        let id = known_agent(id)?;
        let mut agent = self.existing(&id).await?;
        if let Some(name) = &change.name {
            agent.name.clone_from(name);
        }
        if let Some(principal) = &change.principal {
            agent.principal.clone_from(principal);
        }
        if let Some(kind) = change.principal_kind {
            agent.principal_kind = wire::principal_kind_from_api(kind);
        }
        patch(&mut agent.persona, &change.persona, Clone::clone);
        patch(&mut agent.role, &change.role, Clone::clone);
        if let Some(mode) = &change.notification_mode {
            agent.notification_mode = crate::services::room_notifications::mode_from_api(mode);
        }
        patch(&mut agent.project, &change.project, |project| {
            ProjectId::new(project.get())
        });
        match &change.spend_cap {
            Patch::Keep => {}
            Patch::Clear => agent.spend_cap = None,
            Patch::Set(cap) => {
                agent.spend_cap = Some(wire::spend_cap(cap).map_err(AgentServiceError::Refused)?);
            }
        }
        if let Some(enabled) = change.enabled {
            agent.enabled = enabled;
        }
        if let Some(max) = change.max_concurrent_threads {
            agent.max_concurrent_threads = max;
        }
        if let Some(shell) = change.worker_shell {
            agent.worker_shell = shell;
        }
        match &change.reports_to {
            Patch::Keep => {}
            Patch::Clear => agent.reports_to = None,
            Patch::Set(raw) => {
                agent.reports_to =
                    Some(wire::agent_id(raw.as_str()).map_err(AgentServiceError::Refused)?);
            }
        }
        match &change.budget_limit_cents {
            Patch::Keep => {}
            Patch::Clear => agent.budget_limit_cents = None,
            Patch::Set(limit) => agent.budget_limit_cents = Some(*limit),
        }
        if let Some(spent) = change.budget_spent_cents {
            agent.budget_spent_cents = spent;
        }
        if let Some(mode) = change.visibility_mode {
            agent.visibility_mode = wire::visibility_mode_from_api(mode);
        }
        if let Some(policy) = change.escalation_policy {
            agent.escalation_policy = wire::escalation_policy_from_api(policy);
        }
        patch(
            &mut agent.escalation_note,
            &change.escalation_note,
            Clone::clone,
        );
        self.validate_hierarchy(&agent, false).await?;
        self.agents.update(&agent, self.clock.now()).await?;
        if !agent.enabled
            && let Some(gate) = self.execution_gate.get()
        {
            gate.on_agent_disabled(&agent.id).await;
        }
        self.publish_agent_updated(agent.id.as_str(), false).await;
        self.page_of(&agent).await
    }

    /// Updates an agent's supervision hierarchy, budget, visibility mode, escalation policy, and
    /// enabled state with strict cycle/depth validation.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::NotFound`], [`AgentServiceError::RefusedCode`] for cycle/self-report/
    /// unknown-supervisor/depth errors, [`AgentServiceError::Refused`] for rule violations, or
    /// [`AgentServiceError::Db`].
    pub async fn update_supervision(
        &self,
        id: &str,
        change: &AgentSupervisionChange,
    ) -> Result<AgentPage, AgentServiceError> {
        let id = known_agent(id)?;
        let mut agent = self.existing(&id).await?;
        match &change.reports_to {
            Patch::Keep => {}
            Patch::Clear => agent.reports_to = None,
            Patch::Set(raw) => {
                agent.reports_to =
                    Some(wire::agent_id(raw.as_str()).map_err(AgentServiceError::Refused)?);
            }
        }
        match &change.budget_limit_cents {
            Patch::Keep => {}
            Patch::Clear => agent.budget_limit_cents = None,
            Patch::Set(limit) => agent.budget_limit_cents = Some(*limit),
        }
        if let Some(spent) = change.budget_spent_cents {
            agent.budget_spent_cents = spent;
        }
        if let Some(mode) = change.visibility_mode {
            agent.visibility_mode = wire::visibility_mode_from_api(mode);
        }
        if let Some(policy) = change.escalation_policy {
            agent.escalation_policy = wire::escalation_policy_from_api(policy);
        }
        if let Some(enabled) = change.enabled {
            agent.enabled = enabled;
        }
        agent
            .validate()
            .map_err(|err| AgentServiceError::Refused(err.to_string()))?;
        self.validate_hierarchy(&agent, false).await?;
        self.agents.update(&agent, self.clock.now()).await?;
        if !agent.enabled
            && let Some(gate) = self.execution_gate.get()
        {
            gate.on_agent_disabled(&agent.id).await;
        }
        self.publish_agent_updated(agent.id.as_str(), false).await;
        self.page_of(&agent).await
    }

    /// Runs a supervision action (`pause`, `resume`, `escalate`, `takeover`, `resolve`) on `id`.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::NotFound`], [`AgentServiceError::Refused`] when `main` cannot be
    /// paused or a note fails validation, or [`AgentServiceError::Db`].
    pub async fn supervision_action(
        &self,
        id: &str,
        request: &AgentSupervisionActionRequest,
    ) -> Result<AgentSupervisionActionResponse, AgentServiceError> {
        let id = known_agent(id)?;
        let mut agent = self.existing(&id).await?;
        let now = self.clock.now();
        match request.action {
            AgentSupervisionAction::Pause => {
                agent.enabled = false;
                agent
                    .validate()
                    .map_err(|err| AgentServiceError::Refused(err.to_string()))?;
                self.agents.update(&agent, now).await?;
                if let Some(gate) = self.execution_gate.get() {
                    gate.on_agent_disabled(&agent.id).await;
                }
                Ok(AgentSupervisionActionResponse {
                    agent: self.page_of(&agent).await?,
                    escalation_target: None,
                    wakes_human: false,
                    lineage: Vec::new(),
                })
            }
            AgentSupervisionAction::Resume => {
                agent.enabled = true;
                agent.escalation_note = None;
                self.agents.update(&agent, now).await?;
                if let Some(gate) = self.execution_gate.get() {
                    gate.on_agent_disabled(&agent.id).await;
                }
                Ok(AgentSupervisionActionResponse {
                    agent: self.page_of(&agent).await?,
                    escalation_target: None,
                    wakes_human: false,
                    lineage: Vec::new(),
                })
            }
            AgentSupervisionAction::Takeover => {
                agent.reports_to = None;
                agent.enabled = true;
                agent.escalation_note = None;
                self.validate_hierarchy(&agent, false).await?;
                self.agents.update(&agent, now).await?;
                if let Some(gate) = self.execution_gate.get() {
                    gate.on_agent_disabled(&agent.id).await;
                }
                Ok(AgentSupervisionActionResponse {
                    agent: self.page_of(&agent).await?,
                    escalation_target: Some("human:owner".to_owned()),
                    wakes_human: true,
                    lineage: vec![format!("agent:{}", agent.id), "human:owner".to_owned()],
                })
            }
            AgentSupervisionAction::Resolve => {
                agent.escalation_note = None;
                self.agents.update(&agent, now).await?;
                if let Some(gate) = self.execution_gate.get() {
                    gate.on_agent_disabled(&agent.id).await;
                }
                Ok(AgentSupervisionActionResponse {
                    agent: self.page_of(&agent).await?,
                    escalation_target: None,
                    wakes_human: false,
                    lineage: Vec::new(),
                })
            }
            AgentSupervisionAction::Escalate => {
                self.escalate_agent(&mut agent, request.reason.as_deref())
                    .await
            }
        }
    }

    async fn escalate_agent(
        &self,
        agent: &mut Agent,
        raw_reason: Option<&str>,
    ) -> Result<AgentSupervisionActionResponse, AgentServiceError> {
        let now = self.clock.now();
        let all_agents = self.agents.list().await?;
        let tree = crate::services::executions::build_agent_tree_from_core(&all_agents);
        let budgets = supervise::compute_budget_summaries(
            &tree,
            all_agents.iter().map(|a| AgentBudgetInput {
                id: a.id.as_str(),
                limit_cents: a.budget_limit_cents,
                own_spent_cents: a.budget_spent_cents,
            }),
        );
        let budget = budgets.get(agent.id.as_str()).copied();
        let manager_blocked = agent.reports_to.as_ref().is_some_and(|mgr_id| {
            all_agents
                .iter()
                .find(|a| &a.id == mgr_id)
                .is_some_and(|mgr| !mgr.enabled || mgr.escalation_note.is_some())
        });
        let reason = raw_reason
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Escalated for supervision")
            .to_owned();
        let trigger = match budget {
            Some(b) if b.brake == BudgetStatus::HardBrake => EscalationTrigger::BudgetHardBrake {
                dimension: BudgetDimension::CostCents,
                used: b.subtree_spent_cents,
                limit: b.limit_cents.unwrap_or(0),
            },
            _ => EscalationTrigger::Blocked {
                summary: reason.clone(),
            },
        };
        let route = supervise::evaluate_agent_escalation(
            &tree,
            agent.id.as_str(),
            agent.escalation_policy,
            manager_blocked,
            trigger,
        )
        .map_err(|err| map_supervise_error(&err))?;
        if route.wakes_human {
            agent.escalation_note = Some(reason);
            agent
                .validate()
                .map_err(|err| AgentServiceError::Refused(err.to_string()))?;
            self.agents.update(agent, now).await?;
        }
        Ok(AgentSupervisionActionResponse {
            agent: self.page_of(agent).await?,
            escalation_target: Some(route.target.to_string()),
            wakes_human: route.wakes_human,
            lineage: route.lineage.into_iter().map(|p| p.to_string()).collect(),
        })
    }

    /// Deletes the agent `id`, what is configured around it and its empty room.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::Refused`] for the default agent, [`AgentServiceError::NotFound`],
    /// [`AgentServiceError::Conflict`] for an agent with approval history (disable it
    /// instead), or the database's.
    pub async fn delete(&self, id: &str) -> Result<AgentsPage, AgentServiceError> {
        let id = known_agent(id)?;
        if !self.agents.delete(&id).await? {
            return Err(AgentServiceError::NotFound(format!("no agent {id}")));
        }
        self.publish_agent_updated(id.as_str(), true).await;
        Ok(self.list().await?)
    }

    /// Replaces the agent `id`'s channels.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::Refused`] for a list the rules refuse,
    /// [`AgentServiceError::NotFound`], or the database's.
    pub async fn replace_channels(
        &self,
        id: &str,
        body: &ChannelsRequest,
    ) -> Result<AgentPage, AgentServiceError> {
        let agent = self.for_list(id).await?;
        let channels = wire::channels(&body.channels).map_err(AgentServiceError::Refused)?;
        self.agents.replace_channels(&agent.id, &channels).await?;
        self.page_of(&agent).await
    }

    /// Replaces the agent `id`'s tools. A tool that acts as the owner is refused for any agent
    /// but the default, whose tools are never narrowed.
    ///
    /// # Errors
    ///
    /// As [`AgentService::replace_channels`].
    pub async fn replace_tools(
        &self,
        id: &str,
        body: &ToolsRequest,
    ) -> Result<AgentPage, AgentServiceError> {
        let agent = self.for_list(id).await?;
        let tools = wire::tools(&body.tools).map_err(AgentServiceError::Refused)?;
        self.agents.replace_tools(&agent.id, &tools).await?;
        self.page_of(&agent).await
    }

    /// Replaces the agent `id`'s accounts.
    ///
    /// # Errors
    ///
    /// As [`AgentService::replace_channels`].
    pub async fn replace_accounts(
        &self,
        id: &str,
        body: &AccountsRequest,
    ) -> Result<AgentPage, AgentServiceError> {
        let agent = self.for_list(id).await?;
        let accounts = wire::accounts(&body.accounts).map_err(AgentServiceError::Refused)?;
        self.agents.replace_accounts(&agent.id, &accounts).await?;
        self.page_of(&agent).await
    }

    /// Replaces the agent `id`'s policies. A fixed-core kind given to anyone but the owner is
    /// refused, and so is any policy of the default agent's but the owner's.
    ///
    /// # Errors
    ///
    /// As [`AgentService::replace_channels`]; an approver that isn't there is refused.
    pub async fn replace_policies(
        &self,
        id: &str,
        body: &PoliciesRequest,
    ) -> Result<AgentPage, AgentServiceError> {
        let agent = self.for_list(id).await?;
        let policies = wire::policies(&body.policies).map_err(AgentServiceError::Refused)?;
        self.agents.replace_policies(&agent.id, &policies).await?;
        self.page_of(&agent).await
    }

    /// The agent's exemptions.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError`]: not found, or the database's.
    pub async fn exemptions(&self, id: &str) -> Result<ExemptionsPage, AgentServiceError> {
        let agent = self.for_list(id).await?;
        let exemptions = self.agents.exemptions(&agent.id).await?;
        Ok(ExemptionsPage {
            exemptions: exemptions.iter().map(wire::exemption_to_api).collect(),
        })
    }

    /// Replaces the agent's exemptions.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError`]: refused (a fixed-core kind, the default agent, a bad pattern),
    /// not found, or the database's.
    pub async fn replace_exemptions(
        &self,
        id: &str,
        body: &ExemptionsRequest,
    ) -> Result<ExemptionsPage, AgentServiceError> {
        let agent = self.for_list(id).await?;
        let exemptions = wire::exemptions(&body.exemptions).map_err(AgentServiceError::Refused)?;
        self.agents
            .replace_exemptions(&agent.id, &exemptions)
            .await?;
        self.exemptions(id).await
    }

    async fn for_list(&self, id: &str) -> Result<Agent, AgentServiceError> {
        let id = known_agent(id)?;
        self.existing(&id).await
    }

    /// Every external approver.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn approvers(&self) -> Result<ApproversPage, DbError> {
        Ok(ApproversPage {
            approvers: self
                .agents
                .approvers()
                .await?
                .iter()
                .map(wire::approver_to_api)
                .collect(),
        })
    }

    /// Adds the approver `body`.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::Refused`] for an approver that can't be one,
    /// [`AgentServiceError::Conflict`] for an id taken, or the database's.
    pub async fn create_approver(&self, body: &Approver) -> Result<Approver, AgentServiceError> {
        let record = wire::approver(body).map_err(AgentServiceError::Refused)?;
        self.agents
            .create_approver(&record, self.clock.now())
            .await?;
        Ok(wire::approver_to_api(&record))
    }

    /// Changes the approver `id` as `change` says.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::Refused`] for a change that leaves no approver,
    /// [`AgentServiceError::NotFound`], or the database's.
    pub async fn change_approver(
        &self,
        id: &str,
        change: &ApproverChange,
    ) -> Result<Approver, AgentServiceError> {
        let id = known_approver(id)?;
        let mut record = self.existing_approver(&id).await?;
        if let Some(name) = &change.name {
            record.name.clone_from(name);
        }
        let (mut workspace, mut user) = record
            .slack
            .take()
            .map_or((None, None), |s| (Some(s.workspace), Some(s.user)));
        patch(&mut workspace, &change.slack_workspace, Clone::clone);
        patch(&mut user, &change.slack_user, Clone::clone);
        let (mut url, mut secret) = record.webhook.take().map_or((None, None), |w| {
            (Some(w.url.to_string()), Some(w.secret.as_str().to_owned()))
        });
        patch(&mut url, &change.webhook_url, Clone::clone);
        patch(&mut secret, &change.webhook_secret, Clone::clone);
        let changed = wire::approver(&Approver {
            id: opensecond_api::ids::ApproverId::new(id.as_str()),
            name: record.name.clone(),
            slack_workspace: workspace,
            slack_user: user,
            webhook_url: url,
            webhook_secret: secret,
            link: change.link.unwrap_or(record.link),
        })
        .map_err(AgentServiceError::Refused)?;
        self.agents
            .update_approver(&changed, self.clock.now())
            .await?;
        Ok(wire::approver_to_api(&changed))
    }

    async fn existing_approver(
        &self,
        id: &ApproverId,
    ) -> Result<ApproverRecord, AgentServiceError> {
        self.agents
            .approver(id)
            .await?
            .ok_or_else(|| AgentServiceError::NotFound(format!("no approver {id}")))
    }

    /// Deletes the approver `id`.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::NotFound`], [`AgentServiceError::Conflict`] while a policy names
    /// it, or the database's.
    pub async fn delete_approver(&self, id: &str) -> Result<ApproversPage, AgentServiceError> {
        let id = known_approver(id)?;
        if !self.agents.delete_approver(&id).await? {
            return Err(AgentServiceError::NotFound(format!("no approver {id}")));
        }
        Ok(self.approvers().await?)
    }

    /// The trusted requesters.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn trusted_requesters(&self) -> Result<TrustedRequestersPage, DbError> {
        Ok(TrustedRequestersPage {
            requesters: self
                .agents
                .trusted_requesters()
                .await?
                .iter()
                .map(wire::requester_to_api)
                .collect(),
        })
    }

    /// Replaces the trusted requesters.
    ///
    /// # Errors
    ///
    /// [`AgentServiceError::Refused`] for a list the rules refuse (or naming an agent that
    /// isn't there), or the database's.
    pub async fn replace_trusted_requesters(
        &self,
        body: &TrustedRequestersPage,
    ) -> Result<TrustedRequestersPage, AgentServiceError> {
        let requesters = wire::requesters(&body.requesters).map_err(AgentServiceError::Refused)?;
        for requester in &requesters {
            if let Some(agent) = &requester.agent
                && self.agents.get(agent).await?.is_none()
            {
                return Err(AgentServiceError::Refused(format!("no agent {agent}")));
            }
        }
        self.agents.replace_trusted_requesters(&requesters).await?;
        Ok(self.trusted_requesters().await?)
    }
}

/// The agent `id` names: one that can't be an agent's id is no agent.
fn known_agent(id: &str) -> Result<AgentId, AgentServiceError> {
    wire::agent_id(id).map_err(|_| AgentServiceError::NotFound(format!("no agent {id:?}")))
}

/// The approver `id` names: one that can't be an approver's id is no approver.
fn known_approver(id: &str) -> Result<ApproverId, AgentServiceError> {
    wire::approver_id(id).map_err(|_| AgentServiceError::NotFound(format!("no approver {id:?}")))
}

/// Hydrates `opensecond-rebac` `SpaceAccess` tuples (`home_space` / `external_principal`) for
/// every configured agent.
fn hydrate_agent_space_access(agents: &[Agent]) -> Result<SpaceAccess, DbError> {
    let mut access = SpaceAccess::new().map_err(|err| DbError::CorruptValue {
        column: "configured_agents.home_space",
        value: err.to_string(),
    })?;
    for agent in agents {
        if let Err(err) = access.bind_agent_space(&agent.id, agent.home_space, agent.principal_kind)
        {
            tracing::warn!(agent = %agent.id, %err, "skipping corrupt agent Space binding");
        }
    }
    if !agents.iter().any(|agent| agent.id.is_main())
        && let Err(err) = access.bind_agent_space(
            &AgentId::MAIN,
            SpaceId::PERSONAL,
            AgentPrincipalKind::InternalSpecialist,
        )
    {
        tracing::warn!(%err, "failed to bind default agent Space");
    }
    Ok(access)
}

/// Applies a `Patch` to an optional field, converting a value with `convert`.
fn patch<T, U>(field: &mut Option<T>, change: &Patch<U>, convert: impl FnOnce(&U) -> T) {
    match change {
        Patch::Keep => {}
        Patch::Clear => *field = None,
        Patch::Set(value) => *field = Some(convert(value)),
    }
}

fn map_supervise_error(error: &SuperviseError) -> AgentServiceError {
    let message = error.to_string();
    match error {
        SuperviseError::Tree(TreeError::CycleDetected { .. }) => AgentServiceError::RefusedCode {
            message,
            code: "supervision_cycle",
        },
        SuperviseError::Tree(TreeError::SelfReport { .. }) => AgentServiceError::RefusedCode {
            message,
            code: "supervision_self_report",
        },
        SuperviseError::Tree(TreeError::UnknownSupervisor { .. }) => {
            AgentServiceError::RefusedCode {
                message,
                code: "supervision_unknown_supervisor",
            }
        }
        SuperviseError::Tree(TreeError::MaxDepthExceeded { .. }) => {
            AgentServiceError::RefusedCode {
                message,
                code: "supervision_max_depth",
            }
        }
        _ => AgentServiceError::Refused(message),
    }
}
