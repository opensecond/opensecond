//! Agents and what is configured around them, between the contract's types (`opensecond_api::agents`)
//! and the domain's (`opensecond_core::agents`, `opensecond_core::approvals`). Reading the contract's is
//! where a body that can't be one is refused, with the field it names.

use opensecond_api::agents as api;
use opensecond_api::compute::AgentBrainView;
use opensecond_api::ids::{ApproverId as ApiApproverId, ConfiguredAgentId};
use opensecond_core::SpaceId;
use opensecond_core::agents::{
    Agent, AgentAccount, AgentId, AgentPrincipalKind, AgentTool, Channel, ChannelKind, Currency,
    EscalationPolicy, SpendCap, TrustedRequester, VerifiedIdentity, VisibilityMode,
};
use opensecond_core::approvals::{
    ActionKind, Approver, ApproverId, ApproverRecord, Exemption, Policy, SlackIdentity,
    WebhookTarget,
};
use opensecond_core::secret_link::SecretName;
use opensecond_core::supervise::{self, BudgetStatus, RoleTier};
use opensecond_core::task::ProjectId;
use url::Url;

use opensecond_server_foundation::convert::{room_from_api, room_to_api};

/// A body the domain can't take, and why (the field first).
pub type Refusal = String;

/// The agent `id`, read from the contract.
///
/// # Errors
///
/// Returns a [`Refusal`] when `id` is not a valid agent id.
pub fn agent_id(id: &str) -> Result<AgentId, Refusal> {
    AgentId::parse(id).map_err(|error| error.to_string())
}

/// The approver `id`, read from the contract.
///
/// # Errors
///
/// Returns a [`Refusal`] when `id` is not a valid approver id.
pub fn approver_id(id: &str) -> Result<ApproverId, Refusal> {
    ApproverId::parse(id).map_err(|error| error.to_string())
}

/// Converts a core [`AgentPrincipalKind`] to its wire [`api::AgentPrincipalKind`].
#[must_use]
pub const fn principal_kind_to_api(kind: AgentPrincipalKind) -> api::AgentPrincipalKind {
    match kind {
        AgentPrincipalKind::InternalSpecialist => api::AgentPrincipalKind::InternalSpecialist,
        AgentPrincipalKind::ExternalPrincipal => api::AgentPrincipalKind::ExternalPrincipal,
    }
}

/// Converts a wire [`api::AgentPrincipalKind`] to its core [`AgentPrincipalKind`].
#[must_use]
pub const fn principal_kind_from_api(kind: api::AgentPrincipalKind) -> AgentPrincipalKind {
    match kind {
        api::AgentPrincipalKind::InternalSpecialist => AgentPrincipalKind::InternalSpecialist,
        api::AgentPrincipalKind::ExternalPrincipal => AgentPrincipalKind::ExternalPrincipal,
    }
}

/// Converts a core [`VisibilityMode`] to its wire [`api::AgentVisibilityMode`].
#[must_use]
pub const fn visibility_mode_to_api(mode: VisibilityMode) -> api::AgentVisibilityMode {
    match mode {
        VisibilityMode::Auto => api::AgentVisibilityMode::Auto,
        VisibilityMode::HomeDirect => api::AgentVisibilityMode::HomeDirect,
        VisibilityMode::TeamDrawer => api::AgentVisibilityMode::TeamDrawer,
    }
}

/// Converts a wire [`api::AgentVisibilityMode`] to its core [`VisibilityMode`].
#[must_use]
pub const fn visibility_mode_from_api(mode: api::AgentVisibilityMode) -> VisibilityMode {
    match mode {
        api::AgentVisibilityMode::Auto => VisibilityMode::Auto,
        api::AgentVisibilityMode::HomeDirect => VisibilityMode::HomeDirect,
        api::AgentVisibilityMode::TeamDrawer => VisibilityMode::TeamDrawer,
    }
}

/// Converts a core [`EscalationPolicy`] to its wire [`api::AgentEscalationPolicy`].
#[must_use]
pub const fn escalation_policy_to_api(policy: EscalationPolicy) -> api::AgentEscalationPolicy {
    match policy {
        EscalationPolicy::OneHop => api::AgentEscalationPolicy::OneHop,
        EscalationPolicy::DirectOwner => api::AgentEscalationPolicy::DirectOwner,
        EscalationPolicy::ManagerOnly => api::AgentEscalationPolicy::ManagerOnly,
    }
}

/// Converts a wire [`api::AgentEscalationPolicy`] to its core [`EscalationPolicy`].
#[must_use]
pub const fn escalation_policy_from_api(policy: api::AgentEscalationPolicy) -> EscalationPolicy {
    match policy {
        api::AgentEscalationPolicy::OneHop => EscalationPolicy::OneHop,
        api::AgentEscalationPolicy::DirectOwner => EscalationPolicy::DirectOwner,
        api::AgentEscalationPolicy::ManagerOnly => EscalationPolicy::ManagerOnly,
    }
}

/// Converts a core [`RoleTier`] to its wire [`api::AgentRoleTier`].
#[must_use]
pub const fn role_tier_to_api(tier: RoleTier) -> api::AgentRoleTier {
    match tier {
        RoleTier::Chief => api::AgentRoleTier::Chief,
        RoleTier::Lead => api::AgentRoleTier::Lead,
        RoleTier::Specialist => api::AgentRoleTier::Specialist,
    }
}

/// Converts a core [`BudgetStatus`] to its wire [`api::BudgetBrakeStatus`].
#[must_use]
pub const fn brake_status_to_api(status: BudgetStatus) -> api::BudgetBrakeStatus {
    match status {
        BudgetStatus::Ok => api::BudgetBrakeStatus::Ok,
        BudgetStatus::SoftWarn => api::BudgetBrakeStatus::SoftWarn,
        BudgetStatus::HardBrake => api::BudgetBrakeStatus::HardBrake,
    }
}

/// Converts a core [`supervise::AgentBudgetSummary`] to its wire [`api::AgentBudgetSummary`].
#[must_use]
pub const fn budget_summary_to_api(
    summary: supervise::AgentBudgetSummary,
) -> api::AgentBudgetSummary {
    api::AgentBudgetSummary {
        limit_cents: summary.limit_cents,
        own_spent_cents: summary.own_spent_cents,
        subtree_spent_cents: summary.subtree_spent_cents,
        utilization_pct: summary.utilization_pct,
        brake: brake_status_to_api(summary.brake),
    }
}

/// Converts a core [`supervise::AgentWorkSummary`] to its wire [`api::AgentWorkSummary`].
#[must_use]
pub const fn work_summary_to_api(summary: supervise::AgentWorkSummary) -> api::AgentWorkSummary {
    api::AgentWorkSummary {
        needs_you: summary.needs_you,
        home_direct: summary.home_direct,
        team_drawer: summary.team_drawer,
        escalated: summary.escalated,
        active: summary.active,
        direct_reports: summary.direct_reports,
        descendants: summary.descendants,
    }
}

/// Computed supervision metadata attached to [`api::Agent`].
#[derive(Clone, Debug, Default)]
pub struct AgentSupervisionMeta {
    /// Agent's computed role tier within the supervision tree.
    pub role_tier: Option<api::AgentRoleTier>,
    /// Depth from the root supervisor in the supervision tree.
    pub depth: Option<u32>,
    /// Attention surface classification for the agent.
    pub surface: Option<opensecond_api::execution::AttentionSurface>,
    /// Lead agent id when routed into the team drawer.
    pub drawer_lead: Option<String>,
    /// Computed budget utilization summary.
    pub budget: Option<api::AgentBudgetSummary>,
}

/// `agent` as the contract shows it, with pending requests, optional Space relation, Brain, and
/// supervision metadata.
#[must_use]
pub fn agent(
    agent: &Agent,
    pending: u32,
    relation: Option<api::AgentSpaceRelation>,
    brain: Option<AgentBrainView>,
    supervision: AgentSupervisionMeta,
) -> api::Agent {
    let dm_room = agent.dm_room_id.map(room_to_api);
    api::Agent {
        id: ConfiguredAgentId::new(agent.id.as_str()),
        name: agent.name.clone(),
        persona: agent.persona.clone(),
        principal: agent.principal.clone(),
        room: dm_room,
        dm_room_id: dm_room,
        max_concurrent_threads: agent.max_concurrent_threads,
        home_space: agent.home_space.get(),
        principal_kind: principal_kind_to_api(agent.principal_kind),
        relation,
        brain,
        project: agent
            .project
            .map(|project| opensecond_api::ids::ProjectId::new(project.get())),
        spend_cap_cents: agent.spend_cap.as_ref().map(|cap| cap.cents),
        spend_currency: agent
            .spend_cap
            .as_ref()
            .map(|cap| cap.currency.as_str().to_owned()),
        enabled: agent.enabled,
        worker_shell: agent.worker_shell,
        pending_approvals: pending,
        role: agent.role.clone(),
        notification_mode: Some(crate::room_notifications::mode_to_api(
            agent.notification_mode,
        )),
        reports_to: agent
            .reports_to
            .as_ref()
            .map(|id| ConfiguredAgentId::new(id.as_str())),
        budget_limit_cents: agent.budget_limit_cents,
        budget_spent_cents: agent.budget_spent_cents,
        visibility_mode: Some(visibility_mode_to_api(agent.visibility_mode)),
        escalation_policy: Some(escalation_policy_to_api(agent.escalation_policy)),
        escalation_note: agent.escalation_note.clone(),
        role_tier: supervision.role_tier,
        depth: supervision.depth,
        surface: supervision.surface,
        drawer_lead: supervision.drawer_lead,
        budget: supervision.budget,
    }
}

/// `agent` as the state's row of it.
#[must_use]
pub fn agent_row(agent: &Agent, pending: u32) -> api::AgentRow {
    let dm_room = agent.dm_room_id.map(room_to_api);
    api::AgentRow {
        id: ConfiguredAgentId::new(agent.id.as_str()),
        name: agent.name.clone(),
        principal: agent.principal.clone(),
        room: dm_room,
        dm_room_id: dm_room,
        max_concurrent_threads: agent.max_concurrent_threads,
        home_space: agent.home_space.get(),
        principal_kind: principal_kind_to_api(agent.principal_kind),
        enabled: agent.enabled,
        pending_approvals: pending,
        surface: None,
        drawer_lead: None,
        reports_to: agent
            .reports_to
            .as_ref()
            .map(|id| ConfiguredAgentId::new(id.as_str())),
        role_tier: None,
        depth: None,
        visibility_mode: Some(visibility_mode_to_api(agent.visibility_mode)),
        escalation_policy: Some(escalation_policy_to_api(agent.escalation_policy)),
        escalation_note: agent.escalation_note.clone(),
        budget_limit_cents: agent.budget_limit_cents,
        budget_spent_cents: agent.budget_spent_cents,
        budget: None,
        work_summary: None,
        avatar: agent.avatar.clone(),
        accent: agent.accent.clone(),
        last_active_at: None,
    }
}

/// A new agent from the contract; its `dm_room_id` is `None` when headless (`createDmRoom: false`)
/// or before `create_in_new_room` allocates one.
///
/// # Errors
///
/// Returns a [`Refusal`] when an id or spend cap fails validation.
pub fn new_agent(new: &api::NewAgent, default_home_space: SpaceId) -> Result<Agent, Refusal> {
    let reports_to = new
        .reports_to
        .as_ref()
        .map(|id| agent_id(id.as_str()))
        .transpose()?;
    let dm_room_id = new.dm_room_id.or(new.room).map(room_from_api);
    Ok(Agent {
        id: agent_id(new.id.as_str())?,
        name: new.name.clone(),
        persona: new.persona.clone(),
        avatar: None,
        accent: None,
        principal: new.principal.clone(),
        dm_room_id,
        home_space: new.home_space.map_or(default_home_space, SpaceId::new),
        principal_kind: new.principal_kind.map_or(
            AgentPrincipalKind::InternalSpecialist,
            principal_kind_from_api,
        ),
        project: new.project.map(|project| ProjectId::new(project.get())),
        spend_cap: new.spend_cap.as_ref().map(spend_cap).transpose()?,
        enabled: new.enabled,
        worker_shell: new.worker_shell,
        reports_to,
        budget_limit_cents: new.budget_limit_cents,
        budget_spent_cents: 0,
        visibility_mode: new
            .visibility_mode
            .map_or(VisibilityMode::Auto, visibility_mode_from_api),
        escalation_policy: new
            .escalation_policy
            .map_or(EscalationPolicy::OneHop, escalation_policy_from_api),
        escalation_note: None,
        max_concurrent_threads: new
            .max_concurrent_threads
            .unwrap_or(opensecond_core::agents::DEFAULT_MAX_CONCURRENT_THREADS),
        role: new.role.clone(),
        notification_mode: new.notification_mode.as_ref().map_or(
            opensecond_core::room_notifications::NotificationMode::All,
            crate::room_notifications::mode_from_api,
        ),
    })
}

/// A spending cap from the contract.
///
/// # Errors
///
/// Returns a [`Refusal`] when the currency is invalid.
pub fn spend_cap(cap: &api::SpendCap) -> Result<SpendCap, Refusal> {
    Ok(SpendCap {
        cents: cap.cents,
        currency: Currency::parse(&cap.currency)
            .map_err(|error| format!("spendCap.currency: {error}"))?,
    })
}

/// A secret's name from the contract, for `field`.
fn secret(name: &str, field: &str) -> Result<SecretName, Refusal> {
    SecretName::parse(name).map_err(|error| format!("{field}: {error}"))
}

/// A channel as the contract shows it.
#[must_use]
pub fn channel_to_api(channel: &Channel) -> api::Channel {
    api::Channel {
        kind: api::ChannelKind::from(channel.kind.as_str()),
        workspace: channel.workspace.clone(),
        address: channel.address.clone(),
        token_secret: channel
            .token_secret
            .as_ref()
            .map(|name| name.as_str().to_owned()),
    }
}

/// The channels of a `PUT`.
///
/// # Errors
///
/// Returns a [`Refusal`] when any channel kind or secret name is invalid.
pub fn channels(channels: &[api::Channel]) -> Result<Vec<Channel>, Refusal> {
    channels
        .iter()
        .enumerate()
        .map(|(index, channel)| {
            Ok(Channel {
                kind: ChannelKind::parse(channel.kind.as_str())
                    .ok_or_else(|| format!("channels[{index}].kind: slack, whatsapp or app"))?,
                workspace: channel.workspace.clone(),
                address: channel.address.clone(),
                token_secret: channel
                    .token_secret
                    .as_deref()
                    .map(|name| secret(name, &format!("channels[{index}].tokenSecret")))
                    .transpose()?,
            })
        })
        .collect()
}

/// A tool as the contract shows it.
#[must_use]
pub fn tool_to_api(tool: &AgentTool) -> api::Tool {
    match tool {
        AgentTool::Server { name } => api::Tool {
            kind: api::ToolKind::Server,
            name: name.clone(),
            config: None,
        },
        AgentTool::Mcp { name, config } => api::Tool {
            kind: api::ToolKind::Mcp,
            name: name.clone(),
            config: Some(config.clone()),
        },
    }
}

/// The tools of a `PUT`.
///
/// # Errors
///
/// Returns a [`Refusal`] when any tool kind or config combination is invalid.
pub fn tools(tools: &[api::Tool]) -> Result<Vec<AgentTool>, Refusal> {
    tools
        .iter()
        .enumerate()
        .map(|(index, tool)| match (&tool.kind, &tool.config) {
            (api::ToolKind::Server, None) => Ok(AgentTool::Server {
                name: tool.name.clone(),
            }),
            (api::ToolKind::Mcp, Some(config)) => Ok(AgentTool::Mcp {
                name: tool.name.clone(),
                config: config.clone(),
            }),
            (api::ToolKind::Server, Some(_)) => {
                Err(format!("tools[{index}].config: a server tool has none"))
            }
            (api::ToolKind::Mcp, None) => Err(format!(
                "tools[{index}].config: an MCP server's config file is required"
            )),
            _ => Err(format!("tools[{index}].kind: server or mcp")),
        })
        .collect()
}

/// An account as the contract shows it.
#[must_use]
pub fn account_to_api(account: &AgentAccount) -> api::Account {
    api::Account {
        label: account.label.clone(),
        secret: account.secret.as_str().to_owned(),
    }
}

/// The accounts of a `PUT`.
///
/// # Errors
///
/// Returns a [`Refusal`] when any account secret name is invalid.
pub fn accounts(accounts: &[api::Account]) -> Result<Vec<AgentAccount>, Refusal> {
    accounts
        .iter()
        .enumerate()
        .map(|(index, account)| {
            Ok(AgentAccount {
                label: account.label.clone(),
                secret: secret(&account.secret, &format!("accounts[{index}].secret"))?,
            })
        })
        .collect()
}

/// A policy as the contract shows it.
#[must_use]
pub fn policy_to_api(policy: &Policy) -> api::Policy {
    let approvers = match &policy.approver {
        Approver::AnyOf(ids) => ids.iter().map(ToString::to_string).collect(),
        Approver::Owner | Approver::Nobody | Approver::External(_) => Vec::new(),
    };
    api::Policy {
        kind: opensecond_api::approvals::ActionKind::from(policy.kind.as_str()),
        approver: policy.approver.as_str().into_owned(),
        approvers,
    }
}

/// The policies of a `PUT`.
///
/// # Errors
///
/// Returns a [`Refusal`] when any policy kind, approver, or approvers list is invalid.
pub fn policies(policies: &[api::Policy]) -> Result<Vec<Policy>, Refusal> {
    policies
        .iter()
        .enumerate()
        .map(|(index, policy)| {
            let kind = ActionKind::parse(policy.kind.as_str())
                .ok_or_else(|| format!("policies[{index}].kind: not a kind of action"))?;
            let approver =
                if !policy.approvers.is_empty() {
                    let mut ids = Vec::with_capacity(policy.approvers.len());
                    for (sub, id) in policy.approvers.iter().enumerate() {
                        ids.push(ApproverId::parse(id).map_err(|error| {
                            format!("policies[{index}].approvers[{sub}]: {error}")
                        })?);
                    }
                    let built = Approver::from_externals(ids)
                        .map_err(|error| format!("policies[{index}].approvers: {error}"))?;
                    if !policy.approver.is_empty() && policy.approver != built.as_str().as_ref() {
                        return Err(format!(
                            "policies[{index}]: approver and approvers conflict"
                        ));
                    }
                    built
                } else if policy.approver.trim().is_empty() {
                    return Err(format!(
                        "policies[{index}].approver: an approver or approvers list is required"
                    ));
                } else {
                    Approver::parse(&policy.approver)
                        .map_err(|error| format!("policies[{index}].approver: {error}"))?
                };
            Ok(Policy { kind, approver })
        })
        .collect()
}

/// An exemption as the contract shows it.
#[must_use]
pub fn exemption_to_api(exemption: &Exemption) -> api::Exemption {
    api::Exemption {
        kind: opensecond_api::approvals::ActionKind::from(exemption.kind.as_str()),
        target: exemption.target.clone(),
    }
}

/// The exemptions of a `PUT`.
///
/// # Errors
///
/// Returns a [`Refusal`] when any exemption action kind is invalid.
pub fn exemptions(exemptions: &[api::Exemption]) -> Result<Vec<Exemption>, Refusal> {
    exemptions
        .iter()
        .enumerate()
        .map(|(index, exemption)| {
            let kind = ActionKind::parse(exemption.kind.as_str())
                .ok_or_else(|| format!("exemptions[{index}].kind: not a kind of action"))?;
            Ok(Exemption {
                kind,
                target: exemption.target.trim().to_owned(),
            })
        })
        .collect()
}

/// An approver as the contract shows it.
#[must_use]
pub fn approver_to_api(record: &ApproverRecord) -> api::Approver {
    api::Approver {
        id: ApiApproverId::new(record.id.as_str()),
        name: record.name.clone(),
        slack_workspace: record.slack.as_ref().map(|s| s.workspace.clone()),
        slack_user: record.slack.as_ref().map(|s| s.user.clone()),
        webhook_url: record.webhook.as_ref().map(|w| w.url.to_string()),
        webhook_secret: record
            .webhook
            .as_ref()
            .map(|w| w.secret.as_str().to_owned()),
        link: record.link,
    }
}

/// An approver from the contract.
///
/// # Errors
///
/// Returns a [`Refusal`] when the approver id, Slack identity, or webhook target is invalid.
pub fn approver(approver: &api::Approver) -> Result<ApproverRecord, Refusal> {
    let slack = match (&approver.slack_workspace, &approver.slack_user) {
        (Some(workspace), Some(user)) => Some(SlackIdentity {
            workspace: workspace.clone(),
            user: user.clone(),
        }),
        (None, None) => None,
        _ => return Err("slackWorkspace and slackUser go together".to_owned()),
    };
    let webhook = match (&approver.webhook_url, &approver.webhook_secret) {
        (Some(url), Some(name)) => Some(WebhookTarget {
            url: Url::parse(url).map_err(|error| format!("webhookUrl: {error}"))?,
            secret: secret(name, "webhookSecret")?,
        }),
        (None, None) => None,
        _ => return Err("webhookUrl and webhookSecret go together".to_owned()),
    };
    Ok(ApproverRecord {
        id: approver_id(approver.id.as_str())?,
        name: approver.name.clone(),
        slack,
        webhook,
        link: approver.link,
    })
}

/// A trusted requester as the contract shows it.
#[must_use]
pub fn requester_to_api(requester: &TrustedRequester) -> api::TrustedRequester {
    let (channel_kind, workspace, user) = match &requester.identity {
        Some(id) => (
            Some(api::ChannelKind::from(id.kind.as_str())),
            id.workspace.clone(),
            Some(id.user.clone()),
        ),
        None => (None, None, None),
    };
    api::TrustedRequester {
        requester: requester.requester.clone(),
        agent: requester
            .agent
            .as_ref()
            .map(|agent| ConfiguredAgentId::new(agent.as_str())),
        channel_kind,
        workspace,
        user,
    }
}

/// The trusted requesters of a `PUT`.
///
/// # Errors
///
/// Returns a [`Refusal`] when any external identity or agent id is invalid.
pub fn requesters(requesters: &[api::TrustedRequester]) -> Result<Vec<TrustedRequester>, Refusal> {
    requesters
        .iter()
        .enumerate()
        .map(|(index, requester)| {
            let has_identity = requester.channel_kind.is_some()
                || requester.workspace.is_some()
                || requester.user.is_some();
            let identity = if has_identity {
                let Some(kind) = &requester.channel_kind else {
                    return Err(format!(
                        "requesters[{index}].channel_kind: channel_kind is required with an \
                         external identity"
                    ));
                };
                let kind = ChannelKind::parse(kind.as_str()).ok_or_else(|| {
                    format!("requesters[{index}].channel_kind: slack, whatsapp or app is required")
                })?;
                let Some(user) = requester.user.clone() else {
                    return Err(format!(
                        "requesters[{index}].user: user is required with an external identity"
                    ));
                };
                let verified = VerifiedIdentity {
                    kind,
                    workspace: requester.workspace.clone(),
                    user,
                };
                verified
                    .validate()
                    .map_err(|why| format!("requesters[{index}]: {why}"))?;
                Some(verified)
            } else {
                None
            };
            Ok(TrustedRequester {
                requester: requester.requester.clone(),
                agent: requester
                    .agent
                    .as_ref()
                    .map(|agent| {
                        agent_id(agent.as_str())
                            .map_err(|error| format!("requesters[{index}].agent: {error}"))
                    })
                    .transpose()?,
                identity,
            })
        })
        .collect()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct VerifiedRequesterJson {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace: Option<String>,
    user: String,
}

/// Serializes `identity` into the server-managed `issues.verified_requester` JSON shape.
#[must_use]
pub fn verified_requester_to_json(identity: &VerifiedIdentity) -> String {
    let wire = VerifiedRequesterJson {
        kind: identity.kind.as_str().to_owned(),
        workspace: identity.workspace.clone(),
        user: identity.user.clone(),
    };
    serde_json::to_string(&wire).unwrap_or_default()
}

/// Parses and validates `raw` from `issues.verified_requester`, failing closed if malformed.
#[must_use]
pub fn verified_requester_from_json(raw: &str) -> Option<VerifiedIdentity> {
    let parsed: VerifiedRequesterJson = serde_json::from_str(raw).ok()?;
    let kind = ChannelKind::parse(&parsed.kind)?;
    let identity = VerifiedIdentity {
        kind,
        workspace: parsed.workspace,
        user: parsed.user,
    };
    identity.validate().ok()?;
    Some(identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_row_propagates_avatar_and_accent() {
        let mut core = Agent::main();
        core.avatar = Some("credit-card".to_owned());
        core.accent = Some("#10b981".to_owned());

        let row = agent_row(&core, 2);
        assert_eq!(row.avatar.as_deref(), Some("credit-card"));
        assert_eq!(row.accent.as_deref(), Some("#10b981"));
        assert_eq!(row.pending_approvals, 2);
    }
}
