//! Agent Info read, partial update, and add-to-group service (adds zero fields to
//! `AppState::Inner`).

use std::collections::BTreeSet;

use opensecond_api::agents::{
    AddAgentToGroupRequest, AgentAppToolSummary, AgentApprovalsLimitsSummary,
    AgentAppsToolsSummary, AgentGroupMembership, AgentInfoCounts, AgentInfoResponse,
    AgentInfoUpdateRequest, AgentModelComputeSummary, AvailableGroupSummary, PoliciesRequest,
};
use opensecond_api::connections::{ConnectionKind, ConnectionStatus, ConnectionsQuery};
use opensecond_api::ids::ConfiguredAgentId;
use opensecond_api::patch::Patch;
use opensecond_api::room_notifications::RoomNotificationPatch;
use opensecond_api::scopes::AddGroupMembersRequest;
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::group_info::{
    AgentInfoActor, GroupCandidateMembership, check_agent_info_spend_compute_auth,
    classify_group_candidate, default_share_past_messages,
};
use opensecond_core::scope::ScopeLifetime;
use opensecond_core::space::SpaceKind;
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::DbError;

use self::agent_info_helpers::{approvals_summary_label, budget_summary, model_compute_label};
use crate::app::AppState;
use crate::convert::{room_to_api, timestamp_to_api};
use crate::services::agents::AgentServiceError;
use crate::services::agents::wire::{
    escalation_policy_from_api, escalation_policy_to_api, principal_kind_to_api,
    spend_cap as wire_spend_cap,
};
use crate::services::compute::ComputeError;
use crate::services::group_info::{
    GroupInfoError, availability_to_api, fallback_agent_name, saturating_u32, space_name_for,
};
use crate::services::room_notifications::{mode_from_api, mode_to_api};
use crate::services::state::{STAR_USER, agent_mode_to_api};

/// Why an Agent Info request was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AgentInfoError {
    /// No such agent or room.
    #[error("{0}")]
    NotFound(String),
    /// Invalid or refused update (400).
    #[error("{message}")]
    Refused {
        /// Human-readable reason.
        message: String,
        /// Optional machine-readable error code.
        code: Option<&'static str>,
    },
    /// Space compute or isolation policy denied the operation (403).
    #[error("{message}")]
    Forbidden {
        /// Human-readable reason.
        message: String,
        /// Machine-readable error code.
        code: &'static str,
    },
    /// Storage failed.
    #[error(transparent)]
    Database(#[from] DbError),
}

impl AgentInfoError {
    fn refused(message: impl Into<String>) -> Self {
        Self::Refused {
            message: message.into(),
            code: None,
        }
    }

    fn from_agent_service(error: AgentServiceError) -> Self {
        match error {
            AgentServiceError::NotFound(msg) => Self::NotFound(msg),
            AgentServiceError::Refused(msg) => Self::refused(msg),
            AgentServiceError::RefusedCode { message, code } => Self::Refused {
                message,
                code: Some(code),
            },
            AgentServiceError::Forbidden { message, code } => Self::Forbidden { message, code },
            AgentServiceError::Db(err) => Self::Database(err),
            other => Self::refused(other.to_string()),
        }
    }

    fn from_compute(error: ComputeError) -> Self {
        match error {
            ComputeError::NotFound(msg) => Self::NotFound(msg),
            ComputeError::Invalid(msg) => Self::refused(msg),
            ComputeError::SpaceComputeDenied(msg) => Self::Forbidden {
                message: msg,
                code: "space_compute_denied",
            },
            ComputeError::Database(err) => Self::Database(err),
            other => Self::refused(other.to_string()),
        }
    }

    fn from_group_info(error: GroupInfoError) -> Self {
        match error {
            GroupInfoError::NotFound(msg) => Self::NotFound(msg.to_owned()),
            GroupInfoError::Refused { message, code } => Self::Refused { message, code },
            GroupInfoError::Forbidden { message, code } => Self::Forbidden { message, code },
            GroupInfoError::Database(err) => Self::Database(err),
        }
    }
}

/// On-demand service backing Agent Info read, partial update, and add-to-group routes.
#[derive(Clone, Debug)]
pub struct AgentInfoService {
    app: AppState,
}

impl AgentInfoService {
    /// Constructs an [`AgentInfoService`] over `app`.
    #[must_use]
    pub const fn new(app: AppState) -> Self {
        Self { app }
    }

    /// Reads the complete Agent Info payload for `raw_id`.
    ///
    /// # Errors
    ///
    /// [`AgentInfoError::Refused`], [`AgentInfoError::NotFound`], or [`AgentInfoError::Database`].
    pub async fn get_info(&self, raw_id: &str) -> Result<AgentInfoResponse, AgentInfoError> {
        let agent = self.load_agent(raw_id).await?;
        let page = self
            .app
            .agents()
            .page(agent.id.as_str())
            .await
            .map_err(AgentInfoError::from_agent_service)?;
        let exemptions_count = self
            .app
            .agents()
            .exemptions(agent.id.as_str())
            .await
            .map_or(0, |ex| saturating_u32(ex.exemptions.len()));
        let scopes = self.app.agent_turns().scopes();
        let snapshot = scopes.snapshot().await?;
        let space_names = scopes.space_names().await?;
        let active_agents = self.app.live().active_agent_ids();
        let availability = self
            .app
            .group_info()
            .availability_for(&agent, &active_agents)
            .await;
        let monthly_limit =
            budget_summary(self.app.budget_ledger().snapshot(&agent.id, None).await?);
        let brain = self
            .app
            .compute()
            .get_agent_brain(agent.id.as_str())
            .await
            .ok();
        let status = self.app.agent_provider().status().await.ok();
        let default_provider = status
            .as_ref()
            .and_then(|s| s.provider.as_ref().map(|p| p.as_str().to_owned()));
        let default_model = status.and_then(|s| s.model);
        let model_compute = AgentModelComputeSummary {
            label: model_compute_label(
                brain.as_ref(),
                default_provider.as_deref(),
                default_model.as_deref(),
            ),
            brain,
            default_provider,
            default_model,
        };
        let counts = self.counts_for(&agent, &snapshot).await?;
        let apps_tools = self.apps_tools_for(&agent, &page).await;
        let approvals_limits = AgentApprovalsLimitsSummary {
            summary: approvals_summary_label(&page.policies, agent.escalation_policy),
            pending_approvals: page.agent.pending_approvals,
            escalation_policy: escalation_policy_to_api(agent.escalation_policy),
            max_concurrent_threads: agent.max_concurrent_threads,
            worker_shell: agent.worker_shell,
            exemptions_count,
            spend_cap: agent
                .spend_cap
                .as_ref()
                .map(|cap| opensecond_api::agents::SpendCap {
                    cents: cap.cents,
                    currency: cap.currency.as_str().to_owned(),
                }),
            policies: page.policies,
        };
        let (groups_in_common, available_groups) =
            self.groups_for(&agent, &snapshot, &space_names).await?;

        Ok(AgentInfoResponse {
            id: ConfiguredAgentId::new(agent.id.as_str()),
            name: agent.name,
            role: agent.role,
            instructions: agent.persona,
            principal: agent.principal,
            home_space_id: agent.home_space.get(),
            home_space_name: space_name_for(&space_names, agent.home_space),
            principal_kind: principal_kind_to_api(agent.principal_kind),
            dm_room_id: agent.dm_room_id.map(room_to_api),
            availability_status: availability_to_api(availability),
            active: agent.enabled,
            counts,
            apps_tools,
            approvals_limits,
            notifications: mode_to_api(agent.notification_mode),
            model_compute,
            monthly_limit,
            groups_in_common,
            available_groups,
        })
    }

    /// Updates Agent Info controls, enforcing owner-only authorization on `monthlyLimitCents`,
    /// `spendCap`, and `modelCompute`, validating compute authorization upfront, and syncing DM
    /// room notification preferences when `notifications` changes.
    ///
    /// # Errors
    ///
    /// [`AgentInfoError::Refused`], [`AgentInfoError::Forbidden`], [`AgentInfoError::NotFound`],
    /// or [`AgentInfoError::Database`].
    pub async fn update_info(
        &self,
        actor: AgentInfoActor,
        raw_id: &str,
        req: AgentInfoUpdateRequest,
    ) -> Result<AgentInfoResponse, AgentInfoError> {
        if is_empty_update(&req) {
            return Err(AgentInfoError::refused(
                "Specify at least one Agent Info field to update.",
            ));
        }
        check_agent_info_spend_compute_auth(
            actor,
            !req.monthly_limit_cents.is_keep(),
            !req.model_compute.is_keep(),
            !req.spend_cap.is_keep(),
        )
        .map_err(|(code, message)| AgentInfoError::Forbidden {
            message: message.to_owned(),
            code,
        })?;
        let mut agent = self.load_agent(raw_id).await?;
        if let Patch::Set(ref write) = req.model_compute {
            self.app
                .compute()
                .validate_agent_brain_for_space(agent.id.as_str(), agent.home_space, write)
                .await
                .map_err(AgentInfoError::from_compute)?;
        }
        if agent.id.is_main() && req.active == Some(false) {
            return Err(AgentInfoError::refused(
                "The default agent cannot be disabled.",
            ));
        }

        let notifications_patch = req.notifications.clone();
        let policies_patch = req.policies.clone();
        let model_compute_patch = req.model_compute.clone();
        let agent_changed = apply_agent_info_patch(&mut agent, req)?;

        if agent_changed {
            agent
                .validate()
                .map_err(|err| AgentInfoError::refused(err.to_string()))?;
            self.app
                .agents()
                .store()
                .update(&agent, self.app.clock().now())
                .await
                .map_err(|err| match err {
                    opensecond_db::AgentStoreError::Db(db) => AgentInfoError::Database(db),
                    other => AgentInfoError::refused(other.to_string()),
                })?;
            if !agent.enabled {
                self.app.execution_gate().on_agent_disabled(&agent.id).await;
            }
        }

        if let Some(notifications) = notifications_patch
            && let Some(dm) = agent.dm_room_id
        {
            let patch = RoomNotificationPatch {
                mode: Some(notifications),
                ..RoomNotificationPatch::default()
            };
            match self.app.room_notifications().patch(dm, patch).await {
                Ok(_)
                | Err(crate::services::room_notifications::RoomNotificationError::NotFound) => {}
                Err(err) => return Err(AgentInfoError::refused(err.to_string())),
            }
        }

        if let Some(policies) = policies_patch {
            self.app
                .agents()
                .replace_policies(agent.id.as_str(), &PoliciesRequest { policies })
                .await
                .map_err(AgentInfoError::from_agent_service)?;
        }

        match model_compute_patch {
            Patch::Keep => {}
            Patch::Clear => {
                let _ = self
                    .app
                    .compute()
                    .clear_agent_brain(agent.id.as_str())
                    .await
                    .map_err(AgentInfoError::from_compute)?;
            }
            Patch::Set(write) => {
                let _ = self
                    .app
                    .compute()
                    .set_agent_brain(agent.id.as_str(), &write)
                    .await
                    .map_err(AgentInfoError::from_compute)?;
            }
        }

        self.get_info(agent.id.as_str()).await
    }

    /// Adds `raw_id` to a group channel from Agent Info and returns the refreshed Agent Info.
    ///
    /// # Errors
    ///
    /// [`AgentInfoError::NotFound`], [`AgentInfoError::Refused`], [`AgentInfoError::Forbidden`],
    /// or [`AgentInfoError::Database`].
    pub async fn add_to_group(
        &self,
        raw_id: &str,
        req: AddAgentToGroupRequest,
    ) -> Result<AgentInfoResponse, AgentInfoError> {
        let agent = self.load_agent(raw_id).await?;
        self.app
            .group_info()
            .add_members(
                RoomId::new(req.room.get()),
                AddGroupMembersRequest {
                    agent_id: Some(ConfiguredAgentId::new(agent.id.as_str())),
                    mode: req.mode,
                    is_lead: req.is_lead,
                    share_past_messages: req.share_past_messages,
                    members: Vec::new(),
                },
            )
            .await
            .map_err(AgentInfoError::from_group_info)?;
        self.get_info(agent.id.as_str()).await
    }

    async fn load_agent(&self, raw_id: &str) -> Result<Agent, AgentInfoError> {
        let id = AgentId::parse(raw_id.trim())
            .map_err(|err| AgentInfoError::refused(err.to_string()))?;
        if let Some(found) = self.app.agents().store().get(&id).await? {
            return Ok(found);
        }
        if id.is_main() {
            return Ok(Agent::main());
        }
        Err(AgentInfoError::NotFound(format!("no such agent: {id}")))
    }

    async fn counts_for(
        &self,
        agent: &Agent,
        snapshot: &crate::services::scopes::ScopeSnapshot,
    ) -> Result<AgentInfoCounts, DbError> {
        let threads = self
            .app
            .agents()
            .store()
            .count_assigned_threads(&agent.id, agent.dm_room_id)
            .await?;
        let media = self
            .app
            .uploads()
            .store()
            .count_for_agent(&agent.id, agent.dm_room_id)
            .await?;
        let memory = match self.app.facts() {
            Some(facts) => {
                let category = (!agent.id.is_main()).then(|| agent.id.facts_category());
                facts
                    .facts(category.as_deref())
                    .await
                    .map_or(0, |list| saturating_u32(list.len()))
            }
            None => 0,
        };
        let dm_pins = match agent.dm_room_id {
            Some(dm) => self.app.pinned_messages().count_in_room(dm).await?,
            None => 0,
        };
        let stars: BTreeSet<RoomId> = self
            .app
            .agent_turns()
            .scopes()
            .store()
            .stars(STAR_USER)
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let starred_groups = stars
            .into_iter()
            .filter(|room| {
                snapshot
                    .roster(*room)
                    .iter()
                    .any(|entry| entry.agent == agent.id)
            })
            .count();
        Ok(AgentInfoCounts {
            threads,
            media,
            memory,
            starred: dm_pins.saturating_add(saturating_u32(starred_groups)),
        })
    }

    async fn apps_tools_for(
        &self,
        agent: &Agent,
        page: &opensecond_api::agents::AgentPage,
    ) -> AgentAppsToolsSummary {
        let mut items = Vec::new();
        for tool in &page.tools {
            items.push(AgentAppToolSummary {
                kind: tool.kind.as_str().to_owned(),
                name: tool.name.clone(),
                subtitle: tool.config.clone(),
                connected: true,
            });
        }
        for channel in &page.channels {
            items.push(AgentAppToolSummary {
                kind: "channel".to_owned(),
                name: channel.address.clone(),
                subtitle: Some(channel.kind.as_str().to_owned()),
                connected: true,
            });
        }
        if let Some(connections) = self.app.connections()
            && let Ok(views) = connections
                .list(&ConnectionsQuery {
                    space: Some(agent.home_space.get()),
                    kind: None,
                })
                .await
        {
            for view in views.connections {
                if matches!(view.kind, ConnectionKind::App | ConnectionKind::Mcp) {
                    items.push(AgentAppToolSummary {
                        kind: "connection".to_owned(),
                        name: view.label,
                        subtitle: view.account.or(Some(view.connector)),
                        connected: view.state == ConnectionStatus::Connected,
                    });
                }
            }
        }
        AgentAppsToolsSummary {
            count: saturating_u32(items.len()),
            items,
        }
    }

    async fn groups_for(
        &self,
        agent: &Agent,
        snapshot: &crate::services::scopes::ScopeSnapshot,
        space_names: &std::collections::BTreeMap<SpaceId, String>,
    ) -> Result<(Vec<AgentGroupMembership>, Vec<AvailableGroupSummary>), DbError> {
        let scopes = self.app.agent_turns().scopes();
        let (access, _) = scopes.agent_space_access().await?;
        let all_rooms = self.app.rooms().store().list().await?;
        let mut space_kinds = std::collections::BTreeMap::new();
        for space_id in space_names.keys() {
            if let Some(kind) = scopes.space_kind(*space_id).await? {
                space_kinds.insert(*space_id, kind);
            }
        }
        let mut in_common = Vec::new();
        let mut available = Vec::new();
        for room in all_rooms {
            if room.is_archived() {
                continue;
            }
            let Some(meta) = snapshot.metas.get(&room.id) else {
                continue;
            };
            if meta.lifetime != ScopeLifetime::Ongoing {
                continue;
            }
            let roster = snapshot.roster(room.id);
            let external_count = snapshot.external_of(room.id).count();
            let member_count = 1u32
                .saturating_add(saturating_u32(roster.len()))
                .saturating_add(saturating_u32(external_count));
            let space_name = space_name_for(space_names, meta.space);
            if let Some(entry) = roster.iter().find(|entry| entry.agent == agent.id) {
                let member_names = roster
                    .iter()
                    .filter(|other| other.agent != agent.id)
                    .map(|other| {
                        snapshot.agents.get(&other.agent).map_or_else(
                            || fallback_agent_name(&other.agent),
                            |record| record.name.clone(),
                        )
                    })
                    .collect();
                in_common.push(AgentGroupMembership {
                    room: room_to_api(room.id),
                    name: room.name,
                    space_id: meta.space.get(),
                    space_name,
                    mode: agent_mode_to_api(entry.mode),
                    is_lead: room.lead_agent_id.as_ref() == Some(&agent.id),
                    share_past_messages: entry.share_past_messages,
                    is_guest: entry.role.is_guest(),
                    member_names,
                    member_count,
                    joined_at: timestamp_to_api(entry.added_at),
                });
            } else {
                let space_kind = space_kinds
                    .get(&meta.space)
                    .copied()
                    .unwrap_or(SpaceKind::Shared);
                let would_join_as_guest =
                    match classify_group_candidate(&access, agent, meta, space_kind, None) {
                        GroupCandidateMembership::CanAdd {
                            is_cross_space_guest,
                        } => is_cross_space_guest,
                        GroupCandidateMembership::InGroup { is_guest } => is_guest,
                        GroupCandidateMembership::Ineligible => continue,
                    };
                available.push(AvailableGroupSummary {
                    room: room_to_api(room.id),
                    name: room.name,
                    space_id: meta.space.get(),
                    space_name,
                    would_join_as_guest,
                    default_share_past_messages: default_share_past_messages(would_join_as_guest),
                    member_count,
                });
            }
        }
        Ok((in_common, available))
    }
}

fn apply_agent_info_patch(
    agent: &mut Agent,
    req: AgentInfoUpdateRequest,
) -> Result<bool, AgentInfoError> {
    let mut changed = false;
    if let Some(name) = req.name {
        agent.name = name;
        changed = true;
    }
    changed |= apply_opt_patch(&mut agent.role, req.role);
    changed |= apply_opt_patch(&mut agent.persona, req.instructions);
    if let Some(notifications) = &req.notifications {
        agent.notification_mode = mode_from_api(notifications);
        changed = true;
    }
    changed |= apply_opt_patch(&mut agent.budget_limit_cents, req.monthly_limit_cents);
    if let Some(active) = req.active {
        agent.enabled = active;
        changed = true;
    }
    if let Some(policy) = req.escalation_policy {
        agent.escalation_policy = escalation_policy_from_api(policy);
        changed = true;
    }
    if let Some(max) = req.max_concurrent_threads {
        agent.max_concurrent_threads = max;
        changed = true;
    }
    if let Some(shell) = req.worker_shell {
        agent.worker_shell = shell;
        changed = true;
    }
    match req.spend_cap {
        Patch::Keep => {}
        Patch::Clear => {
            agent.spend_cap = None;
            changed = true;
        }
        Patch::Set(cap) => {
            agent.spend_cap = Some(wire_spend_cap(&cap).map_err(AgentInfoError::refused)?);
            changed = true;
        }
    }
    Ok(changed)
}

fn apply_opt_patch<T>(slot: &mut Option<T>, patch: Patch<T>) -> bool {
    match patch {
        Patch::Keep => false,
        Patch::Clear => {
            *slot = None;
            true
        }
        Patch::Set(value) => {
            *slot = Some(value);
            true
        }
    }
}

fn is_empty_update(req: &AgentInfoUpdateRequest) -> bool {
    req.name.is_none()
        && req.role.is_keep()
        && req.instructions.is_keep()
        && req.notifications.is_none()
        && req.model_compute.is_keep()
        && req.monthly_limit_cents.is_keep()
        && req.active.is_none()
        && req.escalation_policy.is_none()
        && req.max_concurrent_threads.is_none()
        && req.worker_shell.is_none()
        && req.spend_cap.is_keep()
        && req.policies.is_none()
}

mod agent_info_helpers {
    use opensecond_api::agents::{AgentMonthlyLimitSummary, BudgetBrakeStatus, Policy};
    use opensecond_api::compute::AgentBrainView;
    use opensecond_core::agents::EscalationPolicy;
    use opensecond_db::StoredBudgetSnapshot;

    pub(super) fn budget_summary(snap: StoredBudgetSnapshot) -> AgentMonthlyLimitSummary {
        let spent = snap.agent_spent_cents;
        let reserved = snap.agent_active_reserved_cents;
        let remaining = snap
            .agent_limit_cents
            .map(|limit| limit.saturating_sub(spent.saturating_add(reserved)));
        let utilization_pct = snap
            .agent_limit_cents
            .filter(|&limit| limit > 0)
            .map(|limit| {
                u32::try_from(((u128::from(spent) * 100) / u128::from(limit)).min(999))
                    .unwrap_or(999)
            });
        let brake = match snap.agent_limit_cents {
            Some(limit) if limit > 0 && spent >= limit => BudgetBrakeStatus::HardBrake,
            Some(limit) if limit > 0 && spent.saturating_mul(10) >= limit.saturating_mul(8) => {
                BudgetBrakeStatus::SoftWarn
            }
            _ => BudgetBrakeStatus::Ok,
        };
        AgentMonthlyLimitSummary {
            period_month: snap.period_month,
            limit_cents: snap.agent_limit_cents,
            spent_cents: spent,
            reserved_cents: reserved,
            remaining_cents: remaining,
            utilization_pct,
            brake,
        }
    }

    pub(super) fn model_compute_label(
        brain: Option<&AgentBrainView>,
        default_provider: Option<&str>,
        default_model: Option<&str>,
    ) -> String {
        if let Some(primary) = brain.and_then(|b| b.primary.as_ref()) {
            return format!("{}:{}", primary.device, primary.instance_id);
        }
        if let Some(model) = default_model.filter(|m| !m.trim().is_empty()) {
            return format!("Auto ({model})");
        }
        if let Some(provider) = default_provider.filter(|p| !p.trim().is_empty()) {
            return format!("Auto ({provider})");
        }
        "Auto".to_owned()
    }

    pub(super) fn approvals_summary_label(
        policies: &[Policy],
        escalation: EscalationPolicy,
    ) -> String {
        if policies.is_empty() {
            return match escalation {
                EscalationPolicy::OneHop => "Ask outward".to_owned(),
                EscalationPolicy::DirectOwner => "Ask owner".to_owned(),
                EscalationPolicy::ManagerOnly => "Ask lead".to_owned(),
            };
        }
        format!("{} custom policies", policies.len())
    }
}
