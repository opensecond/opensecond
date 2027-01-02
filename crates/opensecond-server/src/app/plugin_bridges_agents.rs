//! Kernel [`AgentsHostPort`] bridge adapting `opensecond-plugin-agents` routes and `MCP` tools
//! to `AppState`'s agent, delegation, inbound conversation, approval, and permission services.

use std::fmt;
use std::sync::{Arc, OnceLock, Weak};

use futures_util::future::BoxFuture;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::agent_permissions::{AgentPermissions, AgentPermissionsRequest};
use opensecond_api::agents::{
    AccountsRequest, AddAgentToGroupRequest, AgentChange, AgentDmRequest, AgentDmResponse,
    AgentInfoResponse, AgentInfoUpdateRequest, AgentPage, AgentSupervisionActionRequest,
    AgentSupervisionActionResponse, AgentSupervisionChange, AgentsPage, AgentsQuery,
    ChannelsRequest, ExemptionsPage, ExemptionsRequest, HatchAgentRequest, HatchAgentResponse,
    InboundMessage, InboundNote, InboundReply, NewAgent, PoliciesRequest, ToolsRequest,
};
use opensecond_api::chat::{BotHatchedBlock, MessageBlock};
use opensecond_api::delegation::{
    CancelDelegationRequest, CancelDelegationResponse, DelegateChildSpec, DelegateThreadRequest,
    DelegateThreadResponse, DelegationGroupListResponse, DependencyFailurePolicy, RollupPolicy,
};
use opensecond_api::ids::ConfiguredAgentId;
use opensecond_core::RoomId;
use opensecond_core::agents::{Agent, AgentId, LEGACY_ORPHANED_AGENT_ID, quote};
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::recall::ReadableScope;
use opensecond_core::message::{Author, preview};
use opensecond_plugin_agents::tools::{
    AgentFactDropArgs, AgentFactSetArgs, AgentReplyArgs, AgentSendArgs, AgentThreadArgs,
    AgentsArgs, ThreadArg, ThreadDelegateArgs,
};
use opensecond_plugin_agents::{AgentsHostError, AgentsHostPort, AgentsSummary};
use opensecond_plugin_memory::FactError;
use opensecond_plugin_memory::facts::{ProjectChange, SetFact};
use opensecond_plugin_sdk::{PluginToolContext, PluginToolOutput};
use serde::Serialize;
use serde_json::Value;

use super::{AppState, Inner};
use crate::services::agent_info::AgentInfoError;
use crate::services::agent_permissions::AgentPermissionsError;
use crate::services::agents::{
    AgentSendError, AgentServiceError, ConversationError, InboundError, Reply,
};
use crate::services::approvals::ApprovalError;
use crate::services::compute::ComputeError;
use crate::services::delegation::{DelegateCaller, DelegationServiceError};

/// Late-bound kernel adapter implementing [`AgentsHostPort`] without introducing a reference cycle
/// back into `AppState::Inner`.
#[derive(Clone, Default)]
pub(super) struct KernelAgentsHost {
    inner: Arc<OnceLock<Weak<Inner>>>,
}

impl fmt::Debug for KernelAgentsHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KernelAgentsHost")
            .field("bound", &self.inner.get().is_some())
            .finish()
    }
}

impl KernelAgentsHost {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn bind(&self, inner: Weak<Inner>) {
        drop(self.inner.set(inner));
    }

    fn upgrade(&self) -> Result<AppState, AgentsHostError> {
        self.inner
            .get()
            .and_then(Weak::upgrade)
            .map(AppState::from_inner)
            .ok_or_else(|| AgentsHostError::unavailable("agents host port is not bound yet"))
    }
}

fn validate_req<T: garde::Validate<Context = ()>>(req: &T) -> Result<(), AgentsHostError> {
    req.validate().map_err(|report| {
        let message = report
            .iter()
            .map(|(path, err)| format!("{path}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        AgentsHostError::bad_request(message)
    })
}

fn map_agent_error(err: AgentServiceError) -> AgentsHostError {
    match err {
        AgentServiceError::Refused(msg) => AgentsHostError::bad_request(msg),
        AgentServiceError::RefusedCode { message, code } => {
            AgentsHostError::bad_request_code(message, code)
        }
        AgentServiceError::Forbidden { message, code } => {
            AgentsHostError::forbidden_code(message, code)
        }
        AgentServiceError::Unprocessable { message, code } => {
            AgentsHostError::unprocessable_code(message, code)
        }
        AgentServiceError::NotFound(msg) => AgentsHostError::not_found(msg),
        AgentServiceError::Conflict(msg) => AgentsHostError::conflict(msg),
        other => AgentsHostError::internal(other.to_string()),
    }
}

fn map_compute_error(err: ComputeError) -> AgentsHostError {
    match err {
        ComputeError::SpaceComputeDenied(message) => AgentsHostError::forbidden_code(
            message,
            crate::services::compute::code::SPACE_COMPUTE_DENIED,
        ),
        ComputeError::Invalid(message) | ComputeError::NotFound(message) => {
            AgentsHostError::bad_request(message)
        }
        ComputeError::Database(db) => AgentsHostError::internal(db.to_string()),
        other => AgentsHostError::bad_request(other.to_string()),
    }
}

fn map_agent_info_error(err: AgentInfoError) -> AgentsHostError {
    match err {
        AgentInfoError::NotFound(message) => AgentsHostError::not_found(message),
        AgentInfoError::Refused {
            message,
            code: Some(code),
        } => AgentsHostError::bad_request_code(message, code),
        AgentInfoError::Refused {
            message,
            code: None,
        } => AgentsHostError::bad_request(message),
        AgentInfoError::Forbidden { message, code } => {
            AgentsHostError::forbidden_code(message, code)
        }
        AgentInfoError::Database(db) => AgentsHostError::internal(db.to_string()),
    }
}

fn map_inbound_error(err: &InboundError) -> AgentsHostError {
    match err {
        InboundError::Unproven => AgentsHostError::unauthorized(err.to_string()),
        InboundError::NotItsChannel(_) => AgentsHostError::forbidden(err.to_string()),
        InboundError::NoAgent(_) => AgentsHostError::not_found(err.to_string()),
        InboundError::Talk(_) | InboundError::Db(_) => AgentsHostError::internal(err.to_string()),
    }
}

fn map_approval_error(err: ApprovalError) -> AgentsHostError {
    match err {
        ApprovalError::NoAgent(_) | ApprovalError::NotFound => {
            AgentsHostError::not_found(err.to_string())
        }
        ApprovalError::File(_)
        | ApprovalError::Invalid(_)
        | ApprovalError::OverCap(_)
        | ApprovalError::Malformed(_) => AgentsHostError::bad_request(err.to_string()),
        ApprovalError::Unproven(_) => AgentsHostError::unauthorized(err.to_string()),
        ApprovalError::NotYours(_) | ApprovalError::Disabled(_) => {
            AgentsHostError::forbidden(err.to_string())
        }
        ApprovalError::Mismatch | ApprovalError::Closed => {
            AgentsHostError::conflict(err.to_string())
        }
        other => AgentsHostError::internal(other.to_string()),
    }
}

fn map_delegation_error(err: &DelegationServiceError) -> AgentsHostError {
    let message = err.to_string();
    let code = err.code();
    match err.http_status() {
        400 => AgentsHostError::bad_request_code(message, code),
        401 => AgentsHostError::unauthorized(message),
        403 => AgentsHostError::forbidden_code(message, code),
        404 => AgentsHostError::not_found(message),
        409 => AgentsHostError::conflict_code(message, code),
        422 => AgentsHostError::unprocessable_code(message, code),
        _ => AgentsHostError::internal(message),
    }
}

fn map_permissions_error(err: AgentPermissionsError) -> AgentsHostError {
    match err {
        AgentPermissionsError::InvalidMode(_) => AgentsHostError::bad_request(err.to_string()),
        other => AgentsHostError::internal(other.to_string()),
    }
}

fn map_conversation_error(err: ConversationError) -> AgentsHostError {
    match err {
        ConversationError::Db(db) => AgentsHostError::internal(db.to_string()),
        other => AgentsHostError::conflict(format!("Not done: {other}")),
    }
}

fn map_fact_error(err: FactError) -> AgentsHostError {
    match err {
        FactError::Refused(msg) => AgentsHostError::conflict(msg),
        other => AgentsHostError::internal(other.to_string()),
    }
}

impl AgentsHostPort for KernelAgentsHost {
    fn list_agents(
        &self,
        query: AgentsQuery,
    ) -> BoxFuture<'_, Result<AgentsPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            app.agents()
                .list_filtered(&query)
                .await
                .map_err(map_agent_error)
        })
    }

    fn create_agent(&self, req: NewAgent) -> BoxFuture<'_, Result<AgentPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            if let Some(brain_write) = &req.brain {
                let target_space = app
                    .agents()
                    .resolve_new_agent_home_space(&req)
                    .await
                    .map_err(map_agent_error)?;
                let _ = app
                    .compute()
                    .validate_agent_brain_for_space(req.id.as_str(), target_space, brain_write)
                    .await
                    .map_err(map_compute_error)?;
            }
            let mut page = app.agents().create(&req).await.map_err(map_agent_error)?;
            if let Some(brain_write) = &req.brain {
                let saved = app
                    .compute()
                    .set_agent_brain(page.agent.id.as_str(), brain_write)
                    .await
                    .map_err(map_compute_error)?;
                page.agent.brain = Some(saved);
            }
            app.notify_onboarding_changed().await;
            Ok(page)
        })
    }

    fn hatch_agent(
        &self,
        req: HatchAgentRequest,
    ) -> BoxFuture<'_, Result<HatchAgentResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            hatch_agent_impl(&app, req).await
        })
    }

    fn get_agent_dm<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<AgentDmResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            let page = app.agents().page(id).await.map_err(map_agent_error)?;
            Ok(AgentDmResponse {
                agent_id: page.agent.id,
                dm_room_id: page.agent.dm_room_id,
                created: false,
                thread_id: None,
            })
        })
    }

    fn ensure_agent_dm<'a>(
        &'a self,
        id: &'a str,
        req: AgentDmRequest,
    ) -> BoxFuture<'a, Result<AgentDmResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            ensure_agent_dm_impl(&app, id, req).await
        })
    }

    fn get_agent<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<AgentPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            app.agents().page(id).await.map_err(map_agent_error)
        })
    }

    fn update_agent<'a>(
        &'a self,
        id: &'a str,
        change: AgentChange,
    ) -> BoxFuture<'a, Result<AgentPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&change)?;
            let app = this.upgrade()?;
            app.agents()
                .change(id, &change)
                .await
                .map_err(map_agent_error)
        })
    }

    fn delete_agent<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<AgentsPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            let page = app.agents().delete(id).await.map_err(map_agent_error)?;
            app.notify_onboarding_changed().await;
            Ok(page)
        })
    }

    fn replace_channels<'a>(
        &'a self,
        id: &'a str,
        req: ChannelsRequest,
    ) -> BoxFuture<'a, Result<AgentPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agents()
                .replace_channels(id, &req)
                .await
                .map_err(map_agent_error)
        })
    }

    fn replace_tools<'a>(
        &'a self,
        id: &'a str,
        req: ToolsRequest,
    ) -> BoxFuture<'a, Result<AgentPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agents()
                .replace_tools(id, &req)
                .await
                .map_err(map_agent_error)
        })
    }

    fn replace_accounts<'a>(
        &'a self,
        id: &'a str,
        req: AccountsRequest,
    ) -> BoxFuture<'a, Result<AgentPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agents()
                .replace_accounts(id, &req)
                .await
                .map_err(map_agent_error)
        })
    }

    fn replace_policies<'a>(
        &'a self,
        id: &'a str,
        req: PoliciesRequest,
    ) -> BoxFuture<'a, Result<AgentPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agents()
                .replace_policies(id, &req)
                .await
                .map_err(map_agent_error)
        })
    }

    fn list_exemptions<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<ExemptionsPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            app.agents().exemptions(id).await.map_err(map_agent_error)
        })
    }

    fn replace_exemptions<'a>(
        &'a self,
        id: &'a str,
        req: ExemptionsRequest,
    ) -> BoxFuture<'a, Result<ExemptionsPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agents()
                .replace_exemptions(id, &req)
                .await
                .map_err(map_agent_error)
        })
    }

    fn update_supervision<'a>(
        &'a self,
        id: &'a str,
        change: AgentSupervisionChange,
    ) -> BoxFuture<'a, Result<AgentPage, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&change)?;
            let app = this.upgrade()?;
            app.agents()
                .update_supervision(id, &change)
                .await
                .map_err(map_agent_error)
        })
    }

    fn supervision_action<'a>(
        &'a self,
        id: &'a str,
        req: AgentSupervisionActionRequest,
    ) -> BoxFuture<'a, Result<AgentSupervisionActionResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agents()
                .supervision_action(id, &req)
                .await
                .map_err(map_agent_error)
        })
    }

    fn get_agent_info<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<AgentInfoResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            app.agent_info()
                .get_info(id)
                .await
                .map_err(map_agent_info_error)
        })
    }

    fn update_agent_info<'a>(
        &'a self,
        id: &'a str,
        req: AgentInfoUpdateRequest,
    ) -> BoxFuture<'a, Result<AgentInfoResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agent_info()
                .update_info(opensecond_core::group_info::AgentInfoActor::Owner, id, req)
                .await
                .map_err(map_agent_info_error)
        })
    }

    fn add_agent_to_group<'a>(
        &'a self,
        id: &'a str,
        req: AddAgentToGroupRequest,
    ) -> BoxFuture<'a, Result<AgentInfoResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agent_info()
                .add_to_group(id, req)
                .await
                .map_err(map_agent_info_error)
        })
    }

    fn inbound_message<'a>(
        &'a self,
        id: &'a str,
        bearer: Option<&'a str>,
        msg: InboundMessage,
    ) -> BoxFuture<'a, Result<InboundReply, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            let agent = app
                .agent_conversations()
                .bridge_of(id, bearer)
                .await
                .map_err(|err| map_inbound_error(&err))?;
            validate_req(&msg)?;
            app.agent_conversations()
                .inbound(&agent, &msg)
                .await
                .map_err(|err| map_inbound_error(&err))
        })
    }

    fn inbound_note<'a>(
        &'a self,
        id: &'a str,
        bearer: Option<&'a str>,
        note: InboundNote,
    ) -> BoxFuture<'a, Result<InboundReply, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            let agent = app
                .agent_conversations()
                .bridge_of(id, bearer)
                .await
                .map_err(|err| map_inbound_error(&err))?;
            validate_req(&note)?;
            app.agent_conversations()
                .note(&agent, &note)
                .await
                .map_err(|err| map_inbound_error(&err))
        })
    }

    fn slack_action<'a>(
        &'a self,
        id: &'a str,
        bearer: Option<&'a str>,
        payload: Value,
    ) -> BoxFuture<'a, Result<(), AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            let agent = app
                .agent_conversations()
                .bridge_of(id, bearer)
                .await
                .map_err(|err| map_inbound_error(&err))?;
            app.approvals()
                .bridged_slack_action(&agent, &payload)
                .await
                .map(|_| ())
                .map_err(map_approval_error)
        })
    }

    fn delegate_thread<'a>(
        &'a self,
        thread_ref: &'a str,
        req: DelegateThreadRequest,
    ) -> BoxFuture<'a, Result<DelegateThreadResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            Box::pin(
                app.delegation()
                    .delegate(thread_ref, req, DelegateCaller::HumanHttp),
            )
            .await
            .map_err(|err| map_delegation_error(&err))
        })
    }

    fn list_delegations<'a>(
        &'a self,
        thread_ref: &'a str,
    ) -> BoxFuture<'a, Result<DelegationGroupListResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            Box::pin(app.delegation().list_groups(thread_ref))
                .await
                .map_err(|err| map_delegation_error(&err))
        })
    }

    fn cancel_delegation<'a>(
        &'a self,
        thread_ref: &'a str,
        req: CancelDelegationRequest,
    ) -> BoxFuture<'a, Result<CancelDelegationResponse, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            Box::pin(app.delegation().cancel(thread_ref, req))
                .await
                .map_err(|err| map_delegation_error(&err))
        })
    }

    fn get_agent_permissions(&self) -> BoxFuture<'_, Result<AgentPermissions, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            app.agent_permissions()
                .get()
                .await
                .map_err(|err| AgentsHostError::internal(err.to_string()))
        })
    }

    fn update_agent_permissions(
        &self,
        req: AgentPermissionsRequest,
    ) -> BoxFuture<'_, Result<AgentPermissions, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            validate_req(&req)?;
            let app = this.upgrade()?;
            app.agent_permissions()
                .set(&req)
                .await
                .map_err(map_permissions_error)
        })
    }

    fn mcp_call_tool<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        tool_name: &'a str,
        args: Value,
    ) -> BoxFuture<'a, Result<PluginToolOutput, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            dispatch_mcp_tool(&app, ctx, tool_name, args).await
        })
    }

    fn summary(&self) -> BoxFuture<'_, Result<AgentsSummary, AgentsHostError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            if let Some(plugin) = app
                .plugins()
                .service::<opensecond_plugin_agents::AgentsPlugin>()
                && let Some(store) = plugin.store()
                && let Ok(snap) = store.summary().await
            {
                return Ok(AgentsSummary {
                    total_agents: snap.total_agents,
                    enabled_agents: snap.enabled_agents,
                    active_delegation_groups: snap.active_delegation_groups,
                    scope_memberships: snap.scope_memberships,
                });
            }
            let agents = app
                .agents()
                .store()
                .list()
                .await
                .map_err(|err| AgentsHostError::internal(err.to_string()))?;
            let total_agents = u64::try_from(agents.len()).unwrap_or(u64::MAX);
            let enabled_agents =
                u64::try_from(agents.iter().filter(|a| a.enabled).count()).unwrap_or(u64::MAX);
            Ok(AgentsSummary {
                total_agents,
                enabled_agents,
                active_delegation_groups: 0,
                scope_memberships: 0,
            })
        })
    }
}

async fn ensure_agent_dm_impl(
    app: &AppState,
    id: &str,
    body: AgentDmRequest,
) -> Result<AgentDmResponse, AgentsHostError> {
    let agent_id =
        AgentId::parse(id).map_err(|_| AgentsHostError::not_found(format!("no agent {id:?}")))?;
    let existing = app
        .agents()
        .store()
        .get(&agent_id)
        .await
        .map_err(|e| AgentsHostError::internal(e.to_string()))?
        .ok_or_else(|| AgentsHostError::not_found(format!("no agent {id}")))?;
    let (dm_room, created) = app
        .agents()
        .store()
        .ensure_dm_room(&agent_id, app.clock().now())
        .await
        .map_err(|e| map_agent_error(e.into()))?;

    let mut thread_id = None;
    if let Some(spin) = body.spin_out_thread {
        let req = opensecond_api::canonical_threads::CreateThreadRequest {
            title: spin.title,
            channel_id: Some(crate::convert::room_to_api(dm_room)),
            space_id: Some(existing.home_space.get()),
            parent_thread_id: None,
            anchor_message_id: None,
            brief: spin.brief.or_else(|| body.message.clone()),
            owner: if spin.assign_to_self {
                Some("assistant".to_owned())
            } else {
                Some("owner".to_owned())
            },
            ..opensecond_api::canonical_threads::CreateThreadRequest::default()
        };
        let detail = Box::pin(app.canonical_threads().create(req, None))
            .await
            .map_err(|e| AgentsHostError::bad_request(e.to_string()))?;
        let tid = crate::convert::room_from_api(detail.summary.id);
        if spin.assign_to_self {
            let assignee = opensecond_core::task::ThreadAssignee::Agent(agent_id.clone());
            app.rooms()
                .store()
                .assign_bounded_thread(tid, &assignee, app.clock().now())
                .await
                .map_err(|e| AgentsHostError::bad_request(e.to_string()))?;
        }
        thread_id = Some(detail.summary.id);
    }

    if let Some(text) = body.message.as_deref().filter(|t| !t.trim().is_empty()) {
        app.talk()
            .post(dm_room, text.to_owned())
            .await
            .map_err(|e| AgentsHostError::bad_request(e.to_string()))?;
    }

    Ok(AgentDmResponse {
        agent_id: ConfiguredAgentId::new(agent_id.as_str()),
        dm_room_id: Some(crate::convert::room_to_api(dm_room)),
        created,
        thread_id,
    })
}

/// Deterministic zero-I/O blueprint synthesized from a one-sentence bot prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BotBlueprint {
    name: String,
    base_slug: String,
    avatar: String,
    accent: String,
    purpose: String,
    instructions: String,
    suggested_connector: Option<String>,
}

type DomainPreset<'a> = (&'a [&'a str], &'a str, &'a str, &'a str, Option<&'a str>);

const DOMAIN_PRESETS: &[DomainPreset<'_>] = &[
    (
        &[
            "stripe", "churn", "billing", "invoice", "revenue", "payment",
        ],
        "Stripe Watch",
        "credit-card",
        "#10b981",
        Some("stripe"),
    ),
    (
        &[
            "github",
            "pr",
            "pull request",
            "ci",
            "commit",
            "repo",
            "deploy",
        ],
        "PR Reviewer",
        "code",
        "#6366f1",
        Some("github"),
    ),
    (
        &["gmail", "email", "inbox", "mail", "newsletter"],
        "Inbox Helper",
        "mail",
        "#ef4444",
        Some("gmail"),
    ),
    (
        &["slack", "standup", "channel"],
        "Slack Digest",
        "message-square",
        "#8b5cf6",
        Some("slack"),
    ),
    (
        &["linear", "ticket", "issue", "backlog", "sprint"],
        "Issue Triage",
        "check-square",
        "#3b82f6",
        Some("linear"),
    ),
    (
        &["calendar", "meeting", "schedule", "reminder"],
        "Calendar Bot",
        "calendar",
        "#f59e0b",
        Some("calendar"),
    ),
    (
        &["notion", "wiki", "docs", "notes", "knowledge"],
        "Docs Helper",
        "file-text",
        "#64748b",
        Some("notion"),
    ),
    (
        &["postgres", "sql", "database", "query", "analytics"],
        "DB Monitor",
        "database",
        "#0ea5e9",
        Some("postgres"),
    ),
    (
        &["health", "workout", "sleep", "fitness", "habit"],
        "Health Coach",
        "heart",
        "#ec4899",
        None,
    ),
];

const STOP_WORDS: &[&str] = &[
    "a",
    "an",
    "the",
    "my",
    "our",
    "your",
    "me",
    "us",
    "bot",
    "agent",
    "helper",
    "assistant",
    "that",
    "which",
    "who",
    "to",
    "and",
    "or",
    "for",
    "of",
    "on",
    "in",
    "at",
    "with",
    "from",
    "about",
    "into",
    "when",
    "whenever",
    "create",
    "make",
    "build",
    "new",
];

fn matches_keyword(lower: &str, keyword: &str) -> bool {
    if keyword.contains(' ') {
        return lower.contains(keyword);
    }
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == keyword)
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in text.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "bot".to_owned()
    } else {
        truncate_chars(trimmed, 36).trim_end_matches('-').to_owned()
    }
}

fn title_case_word(word: &str) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = first.to_uppercase().collect::<String>();
    out.push_str(&chars.as_str().to_lowercase());
    out
}

fn derive_fallback_name(prompt: &str) -> String {
    let words: Vec<String> = prompt
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter(|w| !STOP_WORDS.contains(&w.to_ascii_lowercase().as_str()))
        .take(2)
        .map(title_case_word)
        .collect();
    if words.is_empty() {
        "Helper Bot".to_owned()
    } else {
        truncate_chars(&words.join(" "), 32).trim().to_owned()
    }
}

fn synthesize_bot_blueprint(prompt: &str) -> BotBlueprint {
    let single_line = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = single_line.to_ascii_lowercase();
    let matched = DOMAIN_PRESETS
        .iter()
        .find(|(keywords, ..)| keywords.iter().any(|kw| matches_keyword(&lower, kw)));
    let (name, avatar, accent, suggested_connector) = match matched {
        Some((_, preset_name, icon, color, connector)) => (
            truncate_chars(preset_name, 32),
            (*icon).to_owned(),
            (*color).to_owned(),
            (*connector).map(str::to_owned),
        ),
        None => (
            derive_fallback_name(&single_line),
            "sparkles".to_owned(),
            "#0ea5e9".to_owned(),
            None,
        ),
    };
    let base_slug = slugify(&name);
    let purpose = truncate_chars(&single_line, 200);
    let instructions = format!(
        "You are {name}, a focused specialist assistant. Your purpose: {single_line}. \
         Stay concise, proactive, and grounded in verified facts."
    );
    BotBlueprint {
        name,
        base_slug,
        avatar,
        accent,
        purpose,
        instructions,
        suggested_connector,
    }
}

fn unique_agent_slug(base: &str, existing: &[Agent]) -> String {
    let is_taken = |candidate: &str| {
        candidate == "main"
            || candidate == LEGACY_ORPHANED_AGENT_ID
            || existing.iter().any(|a| a.id.as_str() == candidate)
    };
    let clean_base = slugify(base);
    if !is_taken(&clean_base) {
        return clean_base;
    }
    for n in 2_u32..10_000 {
        let suffix = format!("-{n}");
        let max_prefix = 40_usize.saturating_sub(suffix.len());
        let prefix = truncate_chars(&clean_base, max_prefix);
        let candidate = format!("{}{suffix}", prefix.trim_end_matches('-'));
        if !is_taken(&candidate) {
            return candidate;
        }
    }
    format!("{}-{}", truncate_chars(&clean_base, 28), 10_000)
}

fn hatched_new_agent(slug: &str, blueprint: &BotBlueprint, space_id: Option<i64>) -> NewAgent {
    NewAgent {
        id: ConfiguredAgentId::new(slug),
        name: blueprint.name.clone(),
        role: Some(truncate_chars(&blueprint.purpose, 80)),
        persona: Some(blueprint.instructions.clone()),
        principal: "the owner".to_owned(),
        room: None,
        dm_room_id: None,
        create_dm_room: Some(true),
        max_concurrent_threads: None,
        home_space: space_id,
        principal_kind: None,
        brain: None,
        project: None,
        spend_cap: None,
        enabled: true,
        worker_shell: false,
        reports_to: None,
        budget_limit_cents: None,
        visibility_mode: None,
        escalation_policy: None,
        notification_mode: None,
    }
}

async fn post_hatched_card(
    app: &AppState,
    room_id: RoomId,
    name: &str,
    block: &BotHatchedBlock,
) -> Option<opensecond_api::ids::MessageId> {
    let blocks = [MessageBlock::BotHatched(Box::new(block.clone()))];
    match app
        .talk()
        .post_assistant_message(room_id, format!("Created {name}."), &blocks, &[])
        .await
    {
        Ok(posted) => {
            app.sync().publish_room(room_id, None, false).await;
            Some(posted.id)
        }
        Err(error) => {
            tracing::warn!(%room_id, %error, "failed posting BotHatched card");
            None
        }
    }
}

async fn hatch_agent_impl(
    app: &AppState,
    body: HatchAgentRequest,
) -> Result<HatchAgentResponse, AgentsHostError> {
    let prompt = body.prompt.trim();
    if prompt.is_empty() {
        return Err(AgentsHostError::bad_request("prompt must not be blank"));
    }
    let target_room = if let Some(room_api) = body.room_id {
        let room_id = RoomId::new(room_api.get());
        if app
            .rooms()
            .store()
            .get(room_id)
            .await
            .map_err(|e| AgentsHostError::internal(e.to_string()))?
            .is_none()
        {
            return Err(AgentsHostError::not_found(format!("no room {room_id}")));
        }
        Some(room_id)
    } else {
        None
    };

    let blueprint = synthesize_bot_blueprint(prompt);
    let existing = app
        .agents()
        .store()
        .list()
        .await
        .map_err(|e| AgentsHostError::internal(e.to_string()))?;
    let slug = unique_agent_slug(&blueprint.base_slug, &existing);
    let new_agent = hatched_new_agent(&slug, &blueprint, body.space_id);
    let page = app
        .agents()
        .create(&new_agent)
        .await
        .map_err(map_agent_error)?;
    let agent_id = AgentId::parse(page.agent.id.as_str())
        .map_err(|err| AgentsHostError::bad_request(err.to_string()))?;
    app.agents()
        .store()
        .set_appearance(
            &agent_id,
            Some(&blueprint.avatar),
            Some(&blueprint.accent),
            app.clock().now(),
        )
        .await
        .map_err(|err| map_agent_error(err.into()))?;
    app.sync().publish_agent(agent_id.as_str(), false).await;

    let agent_row = app
        .agents()
        .row_for(&agent_id)
        .await
        .map_err(|err| map_agent_error(err.into()))?
        .ok_or_else(|| AgentsHostError::not_found(format!("no agent {agent_id}")))?;
    let dm_room_id = agent_row
        .dm_room_id
        .ok_or_else(|| AgentsHostError::bad_request("hatched agent did not receive a DM room"))?;
    let block = BotHatchedBlock {
        agent_id: agent_id.as_str().to_owned(),
        name: blueprint.name.clone(),
        avatar: Some(blueprint.avatar),
        accent: Some(blueprint.accent),
        purpose: blueprint.purpose,
        dm_room_id: Some(dm_room_id),
        suggested_connector: blueprint.suggested_connector,
    };
    let message_id = match target_room {
        Some(room_id) => post_hatched_card(app, room_id, &blueprint.name, &block).await,
        None => None,
    };

    app.notify_onboarding_changed().await;
    Ok(HatchAgentResponse {
        agent: agent_row,
        dm_room_id,
        block,
        message_id,
    })
}

// ---------------------------------------------------------------------------
// MCP Tool Dispatch (`agents`, `agent_reply`, `agent_thread`, `agent_send`,
// `agent_dm`, `facts`, `fact_set`, `fact_drop`, `thread_delegate`)
// ---------------------------------------------------------------------------

async fn calling_agent(app: &AppState, ctx: &PluginToolContext) -> Result<Agent, AgentsHostError> {
    let Some(actor) = ctx.actor_agent_id.as_ref() else {
        return Ok(Agent::main());
    };
    if actor.is_main() {
        return Ok(Agent::main());
    }
    app.agents()
        .store()
        .get(actor)
        .await
        .map_err(|e| AgentsHostError::internal(e.to_string()))?
        .ok_or_else(|| AgentsHostError::not_found(format!("agent '{actor}' not found")))
}

async fn ensure_not_guest_or_revoked(
    app: &AppState,
    ctx: &PluginToolContext,
    tool_name: &str,
) -> Result<bool, AgentsHostError> {
    let Some(actor) = ctx.actor_agent_id.as_ref() else {
        if ctx.inbound_space.is_some() {
            return Ok(false);
        }
        return Err(AgentsHostError::conflict(format!(
            "missing execution identity for `{tool_name}`"
        )));
    };
    match app
        .agent_turns()
        .scopes()
        .readable_scope(ctx.room, actor)
        .await
    {
        Ok(ReadableScope::Denied) => {
            if actor.is_main() {
                return Ok(false);
            }
            Err(AgentsHostError::conflict(
                "membership revoked for this room",
            ))
        }
        Ok(ReadableScope::GuestRoom { .. }) => Err(AgentsHostError::conflict(format!(
            "cross-space guests cannot call `{tool_name}`"
        ))),
        Ok(ReadableScope::Space { .. }) => Ok(false),
        Err(_) => Err(AgentsHostError::conflict(
            "could not verify room membership; access denied",
        )),
    }
}

async fn dispatch_mcp_tool(
    app: &AppState,
    ctx: &PluginToolContext,
    tool_name: &str,
    args: Value,
) -> Result<PluginToolOutput, AgentsHostError> {
    match tool_name {
        "agents" => {
            let parsed: AgentsArgs = serde_json::from_value(args)
                .map_err(|err| AgentsHostError::bad_request(err.to_string()))?;
            mcp_agents(app, parsed).await
        }
        "agent_reply" => {
            let parsed: AgentReplyArgs = serde_json::from_value(args)
                .map_err(|err| AgentsHostError::bad_request(err.to_string()))?;
            mcp_agent_reply(app, ctx, parsed).await
        }
        "agent_thread" => {
            let parsed: AgentThreadArgs = serde_json::from_value(args)
                .map_err(|err| AgentsHostError::bad_request(err.to_string()))?;
            mcp_agent_thread(app, ctx, parsed).await
        }
        "agent_send" => {
            let parsed: AgentSendArgs = serde_json::from_value(args)
                .map_err(|err| AgentsHostError::bad_request(err.to_string()))?;
            mcp_agent_send(app, ctx, parsed).await
        }
        "agent_dm" => Err(AgentsHostError::conflict(
            "use_thread_delegate: Agents may not call agent_dm (human 1:1 DM rooms only); \
             use agent_send for direct agent-to-agent messages or thread_delegate for \
             bounded delegated work.",
        )),
        "facts" => mcp_agent_facts(app, ctx).await,
        "fact_set" => {
            let parsed: AgentFactSetArgs = serde_json::from_value(args)
                .map_err(|err| AgentsHostError::bad_request(err.to_string()))?;
            mcp_agent_fact_set(app, ctx, parsed).await
        }
        "fact_drop" => {
            let parsed: AgentFactDropArgs = serde_json::from_value(args)
                .map_err(|err| AgentsHostError::bad_request(err.to_string()))?;
            mcp_agent_fact_drop(app, ctx, parsed).await
        }
        "thread_delegate" => {
            let parsed: ThreadDelegateArgs = serde_json::from_value(args)
                .map_err(|err| AgentsHostError::bad_request(err.to_string()))?;
            mcp_thread_delegate(app, ctx, parsed).await
        }
        other => Err(AgentsHostError::not_found(format!(
            "unknown agents tool `{other}`"
        ))),
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentState {
    id: String,
    name: String,
    principal: String,
    enabled: bool,
    room: opensecond_api::ids::RoomId,
    working: bool,
    pending_approvals: u32,
    open_tasks: Vec<String>,
}

async fn mcp_agents(app: &AppState, args: AgentsArgs) -> Result<PluginToolOutput, AgentsHostError> {
    let only = match args.agent.as_deref() {
        Some(id) => Some(
            AgentId::parse(id)
                .map_err(|_| AgentsHostError::conflict(format!("{id:?} is not an agent's id")))?,
        ),
        None => None,
    };
    let page = app
        .agents()
        .list()
        .await
        .map_err(|e| AgentsHostError::internal(e.to_string()))?;
    let mut states = Vec::new();
    for agent in page
        .agents
        .iter()
        .filter(|agent| agent.id.as_str() != AgentId::MAIN.as_str())
    {
        if only
            .as_ref()
            .is_some_and(|only| only.as_str() != agent.id.as_str())
        {
            continue;
        }
        let Some(api_room) = agent.dm_room_id.or(agent.room) else {
            continue;
        };
        let room = RoomId::new(api_room.get());
        let open_tasks = open_agent_threads(app, agent.id.as_str()).await?;
        states.push(AgentState {
            id: agent.id.as_str().to_owned(),
            name: agent.name.clone(),
            principal: agent.principal.clone(),
            enabled: agent.enabled,
            room: api_room,
            working: app.talk().busy(room),
            pending_approvals: agent.pending_approvals,
            open_tasks,
        });
    }
    let Some(only) = only else {
        if states.is_empty() {
            return Ok(PluginToolOutput::text("No agents are configured."));
        }
        return PluginToolOutput::json(&states)
            .map_err(|e| AgentsHostError::internal(e.to_string()));
    };
    let Some(state) = states.into_iter().next() else {
        return Err(AgentsHostError::conflict(format!("No agent {only}.")));
    };
    let since = match args.since.as_deref() {
        Some(text) => text.parse::<Timestamp>().map_err(|_| {
            AgentsHostError::conflict("since is an ISO time, like 2026-11-26T09:00:00Z")
        })?,
        None => app.clock().now() - SignedDuration::from_hours(24),
    };
    let room = RoomId::new(state.room.get());
    let said = app
        .agent_conversations()
        .said_since(room, since, args.limit)
        .await
        .map_err(|e| AgentsHostError::internal(e.to_string()))?;
    let lines: Vec<String> = said
        .iter()
        .map(|message| {
            let who = match message.author {
                Author::User => "the owner",
                Author::Assistant => "the agent",
                Author::Event => "the server, or a channel",
            };
            format!(
                "[{}] from {who}:\n{}",
                message.created_at.strftime("%Y-%m-%dT%H:%M"),
                quote::quote(&preview(&message.text, 700))
            )
        })
        .collect();
    let state_json = serde_json::to_string_pretty(&state)
        .map_err(|e| AgentsHostError::internal(e.to_string()))?;
    let said_text = if lines.is_empty() {
        "Nothing said since then.".to_owned()
    } else {
        lines.join("\n")
    };
    Ok(PluginToolOutput::text(format!(
        "{state_json}\n\n{said_text}"
    )))
}

async fn open_agent_threads(app: &AppState, raw_id: &str) -> Result<Vec<String>, AgentsHostError> {
    let Ok(agent_id) = AgentId::parse(raw_id) else {
        return Ok(Vec::new());
    };
    let store = app.rooms().store();
    let thread_ids = store
        .bounded_rooms_for_assignee(&agent_id, 50)
        .await
        .map_err(|e| AgentsHostError::internal(e.to_string()))?;
    if thread_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rooms = store
        .get_many(&thread_ids)
        .await
        .map_err(|e| AgentsHostError::internal(e.to_string()))?;
    let metas = store
        .thread_metas(&thread_ids)
        .await
        .map_err(|e| AgentsHostError::internal(e.to_string()))?;
    Ok(rooms
        .into_iter()
        .filter(|r| !r.is_archived() && metas.get(&r.id).is_none_or(|m| m.settled_at.is_none()))
        .map(|r| format!("thread-{} {}", r.id.get(), r.name))
        .collect())
}

async fn mcp_agent_reply(
    app: &AppState,
    ctx: &PluginToolContext,
    args: AgentReplyArgs,
) -> Result<PluginToolOutput, AgentsHostError> {
    let _ = ensure_not_guest_or_revoked(app, ctx, "agent_reply").await?;
    let agent = calling_agent(app, ctx).await?;
    let files = args.files.unwrap_or_default();
    let count = files.len();
    let reply = Reply {
        channel: args.channel,
        thread: args.thread,
        text: args.text,
        files: files.into_iter().map(Into::into).collect(),
    };
    app.agent_conversations()
        .reply(&agent, &reply)
        .await
        .map_err(map_conversation_error)?;
    Ok(PluginToolOutput::text(match count {
        0 => "Posted.".to_owned(),
        1 => "Posted with 1 file.".to_owned(),
        n => format!("Posted with {n} files."),
    }))
}

async fn mcp_agent_thread(
    app: &AppState,
    ctx: &PluginToolContext,
    args: AgentThreadArgs,
) -> Result<PluginToolOutput, AgentsHostError> {
    let _ = ensure_not_guest_or_revoked(app, ctx, "agent_thread").await?;
    let agent = calling_agent(app, ctx).await?;
    let messages = app
        .agent_conversations()
        .thread(&agent, &args.channel, &args.thread, args.limit)
        .await
        .map_err(map_conversation_error)?;
    if messages.is_empty() {
        return Ok(PluginToolOutput::text("Nothing there."));
    }
    let lines: Vec<String> = messages
        .iter()
        .map(|message| {
            let who = match (&message.user, message.bot) {
                (_, true) | (None, _) => agent.name.clone(),
                (Some(user), false) => user.clone(),
            };
            let files = message
                .files
                .iter()
                .map(|(id, name)| format!("\n  [file: {name}; Slack file {id}]"))
                .collect::<Vec<_>>()
                .concat();
            format!("- {who} (ts {}): {}{files}", message.ts, message.text)
        })
        .collect();
    Ok(PluginToolOutput::text(lines.join("\n")))
}

async fn mcp_agent_send(
    app: &AppState,
    ctx: &PluginToolContext,
    args: AgentSendArgs,
) -> Result<PluginToolOutput, AgentsHostError> {
    let sender_is_guest = if ctx.actor_agent_id.is_some() {
        ensure_not_guest_or_revoked(app, ctx, "agent_send").await?
    } else {
        false
    };
    let caller = calling_agent(app, ctx).await?;
    match app
        .agent_conversations()
        .send_to_agent(&caller, sender_is_guest, &args.agent, &args.text)
        .await
    {
        Ok(receipt) => {
            let masked = opensecond_core::guard::key_mask::mask(&args.text, &[], None);
            let shown = preview(&masked, 80);
            app.activity()
                .note(format!(
                    "{} messaged {} ({}): {shown}",
                    caller.name, receipt.target_name, receipt.target_id
                ))
                .await
                .map_err(|e| AgentsHostError::internal(e.to_string()))?;
            Ok(PluginToolOutput::text(format!(
                "Sent directly to {} (agent_id={}); it wakes with it.",
                receipt.target_name, receipt.target_id
            )))
        }
        Err(AgentSendError::Db(err)) => Err(AgentsHostError::internal(err.to_string())),
        Err(err) => Ok(PluginToolOutput::error(format!("{}: {err}", err.code()))),
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentFact {
    id: String,
    title: String,
    text: String,
    source: String,
    updated: String,
    read_only: bool,
}

impl AgentFact {
    fn of(fact: Fact, read_only: bool) -> Self {
        Self {
            id: fact.id,
            title: fact.title,
            text: fact.text,
            source: fact.source,
            updated: fact.updated,
            read_only,
        }
    }
}

fn own_fact_prefix(agent: &Agent) -> String {
    format!("{}/", agent.id.facts_category())
}

async fn mcp_agent_facts(
    app: &AppState,
    ctx: &PluginToolContext,
) -> Result<PluginToolOutput, AgentsHostError> {
    let agent = calling_agent(app, ctx).await?;
    let facts = app
        .facts()
        .ok_or_else(|| AgentsHostError::conflict("Memory plugin is not available."))?;
    let shown: Vec<AgentFact> = facts
        .facts(Some(&agent.id.facts_category()))
        .await
        .map_err(map_fact_error)?
        .into_iter()
        .map(|fact| AgentFact::of(fact, false))
        .collect();
    let scope = app
        .agent_turns()
        .scopes()
        .readable_scope(ctx.room, &agent.id)
        .await
        .unwrap_or(ReadableScope::Denied);
    if scope.is_denied() {
        return Err(AgentsHostError::conflict(
            "membership revoked for this room",
        ));
    }
    PluginToolOutput::json(&shown).map_err(|e| AgentsHostError::internal(e.to_string()))
}

async fn mcp_agent_fact_set(
    app: &AppState,
    ctx: &PluginToolContext,
    args: AgentFactSetArgs,
) -> Result<PluginToolOutput, AgentsHostError> {
    let _ = ensure_not_guest_or_revoked(app, ctx, "fact_set").await?;
    let agent = calling_agent(app, ctx).await?;
    let prefix = own_fact_prefix(&agent);
    let id = args.id.filter(|id| !id.is_empty());
    if id.as_deref().is_some_and(|id| !id.starts_with(&prefix)) {
        return Err(AgentsHostError::conflict(format!(
            "Not yours: your facts' ids start with {prefix}"
        )));
    }
    let facts = app
        .facts()
        .ok_or_else(|| AgentsHostError::conflict("Memory plugin is not available."))?;
    let saved = facts
        .set_fact(SetFact {
            id,
            category: agent.id.facts_category(),
            title: args.title,
            text: args.text,
            source: args.source,
            project: ProjectChange::Keep,
            ..SetFact::default()
        })
        .await
        .map_err(map_fact_error)?;
    Ok(PluginToolOutput::text(format!("Kept as {saved}.")))
}

async fn mcp_agent_fact_drop(
    app: &AppState,
    ctx: &PluginToolContext,
    args: AgentFactDropArgs,
) -> Result<PluginToolOutput, AgentsHostError> {
    let _ = ensure_not_guest_or_revoked(app, ctx, "fact_drop").await?;
    let agent = calling_agent(app, ctx).await?;
    let prefix = own_fact_prefix(&agent);
    if !args.id.starts_with(&prefix) {
        return Err(AgentsHostError::conflict(format!(
            "Not yours: your facts' ids start with {prefix}"
        )));
    }
    let facts = app
        .facts()
        .ok_or_else(|| AgentsHostError::conflict("Memory plugin is not available."))?;
    facts.drop_fact(&args.id).await.map_err(map_fact_error)?;
    Ok(PluginToolOutput::text("Forgotten."))
}

async fn resolve_parent_thread_ref(
    app: &AppState,
    ctx: &PluginToolContext,
    parent: Option<&ThreadArg>,
) -> Result<String, AgentsHostError> {
    let Some(arg) = parent else {
        return Ok(format!("thread-{}", ctx.room.get()));
    };
    match arg {
        ThreadArg::Number(n) => {
            if *n <= 0 {
                return Err(AgentsHostError::conflict(format!(
                    "invalid thread id `{n}`"
                )));
            }
            let room_id = RoomId::new(*n);
            if app
                .rooms()
                .store()
                .get(room_id)
                .await
                .map_err(|e| AgentsHostError::internal(e.to_string()))?
                .is_some()
            {
                return Ok(format!("thread-{n}"));
            }
            Ok(format!("T-{n}"))
        }
        ThreadArg::Key(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(format!("thread-{}", ctx.room.get()));
            }
            Ok(trimmed.to_owned())
        }
    }
}

async fn mcp_thread_delegate(
    app: &AppState,
    ctx: &PluginToolContext,
    a: ThreadDelegateArgs,
) -> Result<PluginToolOutput, AgentsHostError> {
    let _ = ensure_not_guest_or_revoked(app, ctx, "thread_delegate").await?;
    if a.allow_reentry {
        return Err(AgentsHostError::forbidden_code(
            "allow_reentry requires a human owner HTTP request",
            "human_owner_required",
        ));
    }
    let parent_ref = resolve_parent_thread_ref(app, ctx, a.parent.as_ref()).await?;
    let rollup_policy = match a.rollup_policy.as_deref() {
        None | Some("on_all_siblings_terminal") => RollupPolicy::OnAllSiblingsTerminal,
        Some("on_each_terminal") => RollupPolicy::OnEachTerminal,
        Some("manual") => RollupPolicy::Manual,
        Some(other) => {
            return Err(AgentsHostError::conflict(format!(
                "invalid rollup_policy `{other}`"
            )));
        }
    };
    let dependency_failure_policy = match a.dependency_failure_policy.as_deref() {
        None | Some("cancel_dependents") => DependencyFailurePolicy::CancelDependents,
        Some("block_dependents") => DependencyFailurePolicy::BlockDependents,
        Some(other) => {
            return Err(AgentsHostError::conflict(format!(
                "invalid dependency_failure_policy `{other}`"
            )));
        }
    };
    let req = DelegateThreadRequest {
        children: a
            .children
            .into_iter()
            .map(|c| DelegateChildSpec {
                title: c.title,
                brief: c.brief,
                assignee_agent_id: ConfiguredAgentId::new(c.assignee_agent_id),
                depends_on_indices: c.depends_on_indices,
                budget_allocated_cents: c.budget_allocated_cents,
                guest: c.guest,
                runtime_kind: c.runtime_kind,
            })
            .collect(),
        summary_title: a.summary_title,
        rollup_policy,
        dependency_failure_policy,
        fail_fast: a.fail_fast,
        suspend_parent: a.suspend_parent,
        allow_reentry: a.allow_reentry,
    };
    let actor_agent_id = ctx.actor_agent_id.clone().unwrap_or(AgentId::MAIN);
    let reply = Box::pin(app.delegation().delegate(
        &parent_ref,
        req,
        DelegateCaller::AgentMcp { actor_agent_id },
    ))
    .await
    .map_err(|err| match err {
        DelegationServiceError::HumanOwnerRequired => {
            AgentsHostError::forbidden_code(err.to_string(), "human_owner_required")
        }
        DelegationServiceError::Refused(ref refusal) if refusal.http_status() == 403 => {
            AgentsHostError::forbidden_code(refusal.to_string(), refusal.code())
        }
        other => AgentsHostError::conflict(other.to_string()),
    })?;
    PluginToolOutput::json(&reply).map_err(|e| AgentsHostError::internal(e.to_string()))
}

#[cfg(test)]
mod hatch_tests {
    use super::*;

    #[test]
    fn synthesize_bot_blueprint_matches_domain_presets() {
        let stripe = synthesize_bot_blueprint("Watch my Stripe account and alert me on churn");
        assert_eq!(stripe.name, "Stripe Watch");
        assert_eq!(stripe.base_slug, "stripe-watch");
        assert_eq!(stripe.avatar, "credit-card");
        assert_eq!(stripe.accent, "#10b981");
        assert_eq!(stripe.suggested_connector.as_deref(), Some("stripe"));
        assert_ne!(stripe.purpose, "");

        let github = synthesize_bot_blueprint("Review pull requests on GitHub and flag CI flakes");
        assert_eq!(github.name, "PR Reviewer");
        assert_eq!(github.avatar, "code");
        assert_eq!(github.suggested_connector.as_deref(), Some("github"));

        let mail = synthesize_bot_blueprint("Summarize my inbox every morning");
        assert_eq!(mail.avatar, "mail");
        assert_eq!(mail.suggested_connector.as_deref(), Some("gmail"));
    }

    #[test]
    fn synthesize_bot_blueprint_builds_clean_fallback_and_caps_length() {
        let custom = synthesize_bot_blueprint("Track competitor pricing changes weekly");
        assert_eq!(custom.name, "Track Competitor");
        assert_eq!(custom.base_slug, "track-competitor");
        assert_eq!(custom.avatar, "sparkles");
        assert_eq!(custom.suggested_connector, None);
        assert!(custom.name.chars().count() <= 32);

        let generic = synthesize_bot_blueprint("a bot for me");
        assert_eq!(generic.name, "Helper Bot");
        assert_eq!(generic.base_slug, "helper-bot");
    }

    #[test]
    fn unique_agent_slug_avoids_collisions() {
        let mut taken = Agent::main();
        taken.id = AgentId::parse("stripe-watch").unwrap();
        let mut taken_two = Agent::main();
        taken_two.id = AgentId::parse("stripe-watch-2").unwrap();

        assert_eq!(
            unique_agent_slug("stripe-watch", &[taken, taken_two]),
            "stripe-watch-3"
        );
        assert_eq!(unique_agent_slug("main", &[]), "main-2");
    }
}
