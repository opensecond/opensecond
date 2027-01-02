//! Agents: configured assistants that work for someone on the owner's behalf, each with its own
//! persona, room, tools, channels, accounts, policies and budget.
//!
//! - `GET /api/agents` ([`AgentsPage`]), `POST /api/agents` ([`NewAgent`]);
//! - `GET /api/agents/{id}` ([`AgentPage`]), `PATCH` ([`AgentChange`]), `DELETE`; the default
//!   agent (`main`) cannot be deleted, renamed, given a persona or narrowed;
//! - `PUT /api/agents/{id}/channels` ([`ChannelsRequest`]), `/tools` ([`ToolsRequest`]),
//!   `/accounts` ([`AccountsRequest`]), `/policies` ([`PoliciesRequest`]): each replaces the
//!   whole list;
//! - `GET`/`POST /api/approvers` ([`ApproversPage`], [`Approver`]), `PATCH`
//!   ([`ApproverChange`]) and `DELETE /api/approvers/{id}`;
//! - `GET`/`PUT /api/trusted-requesters` ([`TrustedRequestersPage`]);
//! - `POST /api/agents/{id}/inbound` ([`InboundMessage`], answered [`InboundReply`]): a bridge
//!   passes on a message from one of the agent's channels, with the agent's inbound bearer
//!   token; `POST /api/agents/{id}/notes` ([`InboundNote`], answered [`InboundReply`]): the
//!   bridge's own note about its connection, with the same token.
//!
//! Every write answers the thing as it is after it ([`AgentPage`], [`Approver`],
//! [`TrustedRequestersPage`]); a refusal is a 400 with an [`crate::error::ErrorBody`] naming
//! the field.

use serde::{Deserialize, Serialize};

use crate::approvals::ActionKind;
use crate::ids::{ApproverId, ConfiguredAgentId, MessageId, ProjectId, RoomId};
use crate::open_enum::open_enum;
use crate::patch::Patch;

open_enum! {
    /// Where a channel is.
    pub enum ChannelKind {
        /// A Slack channel, through the agent's own bot.
        Slack = "slack",
        /// A WhatsApp chat.
        WhatsApp = "whatsapp",
        /// A chat in another program (an admin app's assistant panel), passed on by its
        /// bridge and answered through that program's own MCP server.
        App = "app",
    }
}

open_enum! {
    /// Where a tool comes from.
    pub enum ToolKind {
        /// One of the server's own MCP tools.
        Server = "server",
        /// An MCP server of the agent's own.
        Mcp = "mcp",
    }
}

/// Security boundary classification of a persistent Agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentPrincipalKind {
    /// Owner-trusted internal specialist running inside Personal or Shared Spaces.
    #[default]
    InternalSpecialist,
    /// Client-facing or external-principal Agent confined to its owning Space (or bounded
    /// Thread guest invitations).
    ExternalPrincipal,
}

/// How a returned Agent relates to a queried Space (`GET /api/agents?space=...`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentSpaceRelation {
    /// The Agent's home Space is this Space.
    Home,
    /// The Agent holds an active `thread_guest` invitation in a bounded Thread of this Space.
    Guest,
}

/// Query parameters for `GET /api/agents`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
pub struct AgentsQuery {
    /// Restrict to Agents belonging to this Space (`home_space` relation in `opensecond-rebac`),
    /// plus active bounded-Thread guests when `includeGuests` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<i64>,
    /// Restrict to `internal_specialist` or `external_principal` Agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_kind: Option<AgentPrincipalKind>,
    /// When `space` is set, also include Agents holding an active bounded-Thread guest
    /// invitation in that Space (`relation = "guest"`). Defaults to `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_guests: bool,
    /// Whether disabled Agents are returned. Defaults to `false` when filtering by `space`,
    /// and `true` when listing all Agents across Spaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_disabled: Option<bool>,
}

fn default_home_space() -> i64 {
    1
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

/// Calm UI placement mode for an agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentVisibilityMode {
    /// Direct reports appear on Home; nested agents stay tucked in their lead's drawer unless
    /// escalated.
    #[default]
    Auto,
    /// Pin the agent directly to Home even if it reports to another agent.
    HomeDirect,
    /// Keep the agent tucked in its lead's team drawer unless escalated.
    TeamDrawer,
}

/// Escalation routing policy for an agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentEscalationPolicy {
    /// Escalate to the direct manager first, reaching the owner when blocked or on hard brakes.
    #[default]
    OneHop,
    /// Escalate directly to the human owner.
    DirectOwner,
    /// Escalate only to the manager unless a hard brake or safety floor fires.
    ManagerOnly,
}

/// Budget brake status computed from parent-to-child rolled-up spend.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum BudgetBrakeStatus {
    /// Spend is below 80% of the cap (or uncapped).
    #[default]
    Ok,
    /// Spend reached 80%–99% of the cap.
    SoftWarn,
    /// Spend reached or exceeded 100% of the cap.
    HardBrake,
}

/// Organizational tier of an agent inside the supervision tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentRoleTier {
    /// Executive coordinator reporting directly to the owner.
    Chief,
    /// Domain lead managing specialists and delegated subtrees.
    Lead,
    /// Focused specialist reporting to a manager agent.
    Specialist,
}

/// Parent-to-child rolled-up budget summary for one agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentBudgetSummary {
    /// Configured budget limit in USD cents (`None` = uncapped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_cents: Option<u64>,
    /// Own accumulated spend in USD cents.
    pub own_spent_cents: u64,
    /// Rolled-up spend including all descendants in USD cents.
    pub subtree_spent_cents: u64,
    /// Integer utilization percentage (`0..=999`), or `None` when uncapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utilization_pct: Option<u32>,
    /// Brake state (`ok`, `soft_warn`, `hard_brake`).
    #[serde(default)]
    pub brake: BudgetBrakeStatus,
}

/// Per-agent live work summary and org counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentWorkSummary {
    /// Items needing owner attention (`needs_you`).
    pub needs_you: u32,
    /// Items shown directly on Home (`home_direct`).
    pub home_direct: u32,
    /// Items tucked in a team drawer (`team_drawer`).
    pub team_drawer: u32,
    /// Escalated items or active escalation flags.
    pub escalated: u32,
    /// Actively running or queued items.
    pub active: u32,
    /// Immediate direct reports beneath this agent.
    pub direct_reports: u32,
    /// Total descendants beneath this agent.
    pub descendants: u32,
}

/// `PATCH /api/agents/{id}/supervision`: update hierarchy, budget, visibility, and escalation
/// policy with cycle and depth validation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AgentSupervisionChange {
    /// New manager agent id, or `null` to report directly to the owner / Home.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub reports_to: Patch<ConfiguredAgentId>,
    /// New execution budget cap in USD cents, or `null` for uncapped.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<u64>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub budget_limit_cents: Patch<u64>,
    /// Updated own accumulated spend in USD cents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub budget_spent_cents: Option<u64>,
    /// Updated calm UI visibility mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub visibility_mode: Option<AgentVisibilityMode>,
    /// Updated escalation routing policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub escalation_policy: Option<AgentEscalationPolicy>,
    /// Enables or pauses the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enabled: Option<bool>,
}

/// Action to execute on a supervised agent (`POST /api/agents/{id}/supervision/action`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentSupervisionAction {
    /// Pause the agent (refused for `main`).
    Pause,
    /// Resume the agent and clear any active escalation note.
    Resume,
    /// Route an escalation according to the agent's policy, manager state, and budget brakes.
    Escalate,
    /// Promote the agent directly to the owner (`reportsTo = null`), resume it, and clear any
    /// escalation note.
    Takeover,
    /// Clear the active escalation note without changing hierarchy or pause state.
    Resolve,
}

/// Request body for `POST /api/agents/{id}/supervision/action`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AgentSupervisionActionRequest {
    /// Action to perform.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub action: AgentSupervisionAction,
    /// Optional concise reason (used for `escalate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 500)))]
    pub reason: Option<String>,
}

/// Response body for `POST /api/agents/{id}/supervision/action`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentSupervisionActionResponse {
    /// The updated agent page.
    pub agent: AgentPage,
    /// Escalation target (`human:owner` or `agent:<id>`), when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation_target: Option<String>,
    /// Whether this action woke the human owner.
    #[serde(default)]
    pub wakes_human: bool,
    /// Ordered principal lineage from the agent upward.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lineage: Vec<String>,
}

fn default_max_concurrent_threads() -> u8 {
    4
}

/// Optional thread spun out atomically when opening or messaging an Agent's 1:1 DM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct SpinOutThreadRequest {
    /// Bounded Thread title (1 to 500 characters).
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 500)))]
    pub title: String,
    /// Optional work brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 20_000)))]
    pub brief: Option<String>,
    /// Assign the spun-out Thread to this Agent (`true` by default).
    #[serde(default = "enabled")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub assign_to_self: bool,
}

/// `POST /api/agents/{id}/dm`: lazily open (and optionally message / spin out a Thread from) a
/// 1:1 `direct` DM room with `id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AgentDmRequest {
    /// Optional message to post immediately into the DM room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 100_000)))]
    pub message: Option<String>,
    /// Optional bounded Thread to spin out under this DM room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub spin_out_thread: Option<SpinOutThreadRequest>,
}

/// Response body for `GET` / `POST /api/agents/{id}/dm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentDmResponse {
    /// The Agent's id.
    pub agent_id: ConfiguredAgentId,
    /// Its private top-level `direct` DM room id (`null` on `GET` when none exists yet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm_room_id: Option<RoomId>,
    /// Whether this call lazily created the DM room.
    #[serde(default)]
    pub created: bool,
    /// Bounded Thread id spun out under the DM room, when requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<RoomId>,
}

/// Live availability status shown on Group Info and Agent Info views.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentAvailabilityStatus {
    /// Enabled and ready to respond.
    #[default]
    Active,
    /// Currently running a live turn or bounded thread.
    Busy,
    /// Enabled but awaiting escalation resolution, pending approval, or budget headroom.
    Idle,
    /// Disabled or archived.
    Offline,
}

/// An agent, as lists show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Agent {
    /// Its id.
    pub id: ConfiguredAgentId,
    /// Its name, as the apps show it.
    pub name: String,
    /// Optional concise role subtitle (e.g. `"Architect"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Its system prompt; none for the default agent.
    #[serde(default)]
    pub persona: Option<String>,
    /// Who it works for, a display name.
    pub principal: String,
    /// Deprecated nullable alias of `dmRoomId` kept for older clients during transition.
    #[serde(default)]
    pub room: Option<RoomId>,
    /// Its optional 1:1 private DM room (`rooms.kind = 'direct'`); decoupled from work ownership.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm_room_id: Option<RoomId>,
    /// Maximum bounded Threads simultaneously `running` for this Agent (`1..=32`).
    #[serde(default = "default_max_concurrent_threads")]
    pub max_concurrent_threads: u8,
    /// Owning Space id (`1` for the Personal Space).
    #[serde(default = "default_home_space")]
    pub home_space: i64,
    /// Principal classification (`internal_specialist` or `external_principal`).
    #[serde(default)]
    pub principal_kind: AgentPrincipalKind,
    /// Relation to the queried Space when filtering `GET /api/agents?space=...`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<AgentSpaceRelation>,
    /// Compute brain configuration for this Team Lead, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain: Option<crate::compute::AgentBrainView>,
    /// The project it is scoped to.
    #[serde(default)]
    pub project: Option<ProjectId>,
    /// Its monthly spending cap, in cents; none: no spending at all.
    #[serde(default)]
    pub spend_cap_cents: Option<u64>,
    /// The cap's currency (`EUR`).
    #[serde(default)]
    pub spend_currency: Option<String>,
    /// A disabled agent's room takes no turns and its approvals are not routed.
    pub enabled: bool,
    /// Its tasks' workers may run shell commands, as the server's user.
    #[serde(default)]
    pub worker_shell: bool,
    /// How many of its requests wait on an answer.
    #[serde(default)]
    pub pending_approvals: u32,
    /// Optional manager agent id; `None` reports directly to the owner / Home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reports_to: Option<ConfiguredAgentId>,
    /// Optional execution budget limit in USD cents; `None` means uncapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_limit_cents: Option<u64>,
    /// Accumulated own spend in USD cents.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub budget_spent_cents: u64,
    /// Calm UI placement mode (`auto`, `home_direct`, `team_drawer`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility_mode: Option<AgentVisibilityMode>,
    /// Escalation routing policy (`one_hop`, `direct_owner`, `manager_only`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation_policy: Option<AgentEscalationPolicy>,
    /// Optional concise escalation note while awaiting owner attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation_note: Option<String>,
    /// Computed organizational tier in the supervision tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_tier: Option<AgentRoleTier>,
    /// Computed depth under the human root (`1` = direct report).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// Canonical attention surface computed by `opensecond-supervise`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<crate::execution::AttentionSurface>,
    /// Top-level branch lead hosting the drawer when tucked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawer_lead: Option<String>,
    /// Computed rolled-up budget summary for this agent and its descendants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<AgentBudgetSummary>,
    /// Default notification preference (`all`, `important`, or `muted`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_mode: Option<crate::room_notifications::NotificationMode>,
}

impl Agent {
    /// Whether this is the default agent.
    #[must_use]
    pub fn is_main(&self) -> bool {
        self.id.is_main()
    }
}

/// `GET /api/agents`: every agent, the default agent first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentsPage {
    /// The agents.
    pub agents: Vec<Agent>,
}

/// `GET /api/agents/{id}`: an agent with everything configured around it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentPage {
    /// The agent.
    pub agent: Agent,
    /// Its channels, in order.
    #[serde(default)]
    pub channels: Vec<Channel>,
    /// Its own tools, in order (none listed for the default agent: it has every tool).
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// Its accounts, in order.
    #[serde(default)]
    pub accounts: Vec<Account>,
    /// Its policies, by kind; a kind without one is the owner's.
    #[serde(default)]
    pub policies: Vec<Policy>,
}

/// `POST /api/agents`: a new agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct NewAgent {
    /// Its id: 1 to 40 of `a-z`, `0-9` and `-`, not starting with `-`.
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::agent_id)))]
    pub id: ConfiguredAgentId,
    /// Its name, 1 to 80 characters.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, max = 80))
    )]
    pub name: String,
    /// Optional concise role subtitle (1 to 80 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 80)))]
    pub role: Option<String>,
    /// Its system prompt, up to 50,000 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 50_000)))]
    pub persona: Option<String>,
    /// Who it works for, 1 to 120 characters.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, max = 120))
    )]
    pub principal: String,
    /// Optional existing DM room; deprecated alias of `dmRoomId`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub room: Option<RoomId>,
    /// Optional existing `direct` DM room id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub dm_room_id: Option<RoomId>,
    /// Whether to create a `direct` DM room immediately (`true` by default for compatibility).
    /// Pass `false` to create a headless Agent with `dmRoomId = null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub create_dm_room: Option<bool>,
    /// Optional concurrency cap (`1..=32`; default `4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1, max = 32)))]
    pub max_concurrent_threads: Option<u8>,
    /// Owning Space id (`1` = Personal Space when omitted; inferred from `room` when `room` is
    /// given without `homeSpace`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub home_space: Option<i64>,
    /// Principal classification (`internal_specialist` by default). External-principal Agents
    /// cannot target the Personal Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub principal_kind: Option<AgentPrincipalKind>,
    /// Optional initial compute Brain binding validated against `homeSpace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub brain: Option<crate::compute::AgentBrainWrite>,
    /// The project it is scoped to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub project: Option<ProjectId>,
    /// Its monthly cap, with its currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub spend_cap: Option<SpendCap>,
    /// Whether it starts enabled (yes when left out).
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enabled: bool,
    /// Whether its tasks' workers may run shell commands, as the server's user (no when left
    /// out): for an agent the owner trusts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub worker_shell: bool,
    /// Optional manager agent id; `None` reports directly to the owner / Home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub reports_to: Option<ConfiguredAgentId>,
    /// Optional execution budget limit in USD cents; `None` means uncapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub budget_limit_cents: Option<u64>,
    /// Calm UI placement mode (`auto` when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub visibility_mode: Option<AgentVisibilityMode>,
    /// Escalation routing policy (`one_hop` when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub escalation_policy: Option<AgentEscalationPolicy>,
    /// Default notification preference (`all` when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub notification_mode: Option<crate::room_notifications::NotificationMode>,
}

fn enabled() -> bool {
    true
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
fn is_enabled(enabled: &bool) -> bool {
    *enabled
}

/// A monthly spending cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct SpendCap {
    /// The most, in cents.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub cents: u64,
    /// Its currency: three capital letters (`EUR`).
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::currency)))]
    pub currency: String,
}

/// `PATCH /api/agents/{id}`: only the fields given change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AgentChange {
    /// Its new name, 1 to 80 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 80)))]
    pub name: Option<String>,
    /// Its new role subtitle, or `null` to clear it.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub role: Patch<String>,
    /// Its new persona, or `null` for none.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub persona: Patch<String>,
    /// Who it works for now, 1 to 120 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 120)))]
    pub principal: Option<String>,
    /// Its new project, or `null` for none.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<i64>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub project: Patch<ProjectId>,
    /// Its new cap, or `null` for no spending at all.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<SpendCap>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub spend_cap: Patch<SpendCap>,
    /// Switches it on or off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enabled: Option<bool>,
    /// Lets its tasks' workers run shell commands, or stops that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub worker_shell: Option<bool>,
    /// Principal classification (`internal_specialist` or `external_principal`). Changing a
    /// Personal Space Agent to `external_principal` is refused (`422`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub principal_kind: Option<AgentPrincipalKind>,
    /// New manager agent id, or `null` to report directly to the owner / Home.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub reports_to: Patch<ConfiguredAgentId>,
    /// New execution budget limit in USD cents, or `null` for uncapped.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<u64>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub budget_limit_cents: Patch<u64>,
    /// Updated own accumulated spend in USD cents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub budget_spent_cents: Option<u64>,
    /// Updated calm UI placement mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub visibility_mode: Option<AgentVisibilityMode>,
    /// Updated escalation routing policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub escalation_policy: Option<AgentEscalationPolicy>,
    /// Optional concise escalation note, or `null` to clear it.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub escalation_note: Patch<String>,
    /// Optional updated concurrency cap (`1..=32`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1, max = 32)))]
    pub max_concurrent_threads: Option<u8>,
    /// Updated notification preference (`all`, `important`, or `muted`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub notification_mode: Option<crate::room_notifications::NotificationMode>,
}

/// One conversation an agent is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct Channel {
    /// Where it is.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: ChannelKind,
    /// The Slack team's id; none for the other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(max = 64)))]
    pub workspace: Option<String>,
    /// The channel's id, the WhatsApp chat's, or the name an app's bridge gives its chat.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(max = 128))
    )]
    pub address: String,
    /// For Slack, the name of the secret holding the bot token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 64)))]
    pub token_secret: Option<String>,
}

/// One tool an agent has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct Tool {
    /// Where it comes from.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: ToolKind,
    /// The server tool's name, or the MCP server's.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(max = 64))
    )]
    pub name: String,
    /// An MCP server's configuration: the absolute path of its JSON file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 1024)))]
    pub config: Option<String>,
}

/// A credential an agent's MCP servers may use, by label; the secret itself is never shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema), schema(as = AgentAccount))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct Account {
    /// Its label (`admin`): its MCP servers read `OPENSECOND_AGENT_ACCOUNT_ADMIN`.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 32)))]
    pub label: String,
    /// The name of the secret file holding it.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 64)))]
    pub secret: String,
}

/// Who approves one kind of an agent's actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct Policy {
    /// The kind of action.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: ActionKind,
    /// `owner`, `none` (no approval needed), or an approver's id (or comma-joined summary for
    /// multi-approver reads; optional when `approvers` is given on write). The fixed core's
    /// kinds are only ever the owner's.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(length(max = 700)))]
    pub approver: String,
    /// Multiple external approver ids (1 to 16) for a multi-approver policy; omitted for
    /// `owner`, `none`, or a single external approver (`approver` alone carries that value).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(
        feature = "validate",
        garde(length(max = 16), inner(length(min = 1, max = 40)))
    )]
    pub approvers: Vec<String>,
}

/// `PUT /api/agents/{id}/channels`: the agent's whole list of channels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ChannelsRequest {
    /// The channels, in order.
    #[cfg_attr(feature = "validate", garde(length(max = 50), dive))]
    pub channels: Vec<Channel>,
}

/// `PUT /api/agents/{id}/tools`: the agent's whole list of tools.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ToolsRequest {
    /// The tools, in order.
    #[cfg_attr(feature = "validate", garde(length(max = 200), dive))]
    pub tools: Vec<Tool>,
}

/// `PUT /api/agents/{id}/accounts`: the agent's whole list of accounts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AccountsRequest {
    /// The accounts, in order.
    #[cfg_attr(feature = "validate", garde(length(max = 50), dive))]
    pub accounts: Vec<Account>,
}

/// `PUT /api/agents/{id}/policies`: the agent's whole list of policies.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct PoliciesRequest {
    /// One per kind at most.
    #[cfg_attr(feature = "validate", garde(length(max = 20), dive))]
    pub policies: Vec<Policy>,
}

/// A kind of an agent's steps that needs no approval for targets matching a pattern, whatever
/// the kind's policy says. A target is what the step reaches: `owner/repo:branch` for a push
/// or a merge into a branch, `METHOD host/path` for an HTTP write (then its body, JSON keys
/// sorted, when the command holds all of it), a page's address without
/// its scheme for a final click. `*` stands for any run of characters; letters match in
/// either case. The fixed core's kinds are never exempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct Exemption {
    /// The kind of action.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: ActionKind,
    /// The target pattern.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 200)))]
    pub target: String,
}

/// `PUT /api/agents/{id}/exemptions`: the agent's whole list of exemptions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ExemptionsRequest {
    /// The exemptions.
    #[cfg_attr(feature = "validate", garde(length(max = 100), dive))]
    pub exemptions: Vec<Exemption>,
}

/// An agent's exemptions (`GET`/`PUT /api/agents/{id}/exemptions`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExemptionsPage {
    /// The exemptions, in the order they were written.
    pub exemptions: Vec<Exemption>,
}

/// An external approver, as the owner set them up (`GET /api/approvers` lists them, `POST`
/// makes one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct Approver {
    /// Its id: 1 to 40 of `a-z`, `0-9` and `-`, never `owner` or `none`.
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::approver_id)))]
    pub id: ApproverId,
    /// Its name, 1 to 80 characters.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, max = 80))
    )]
    pub name: String,
    /// Its Slack team's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(max = 32)))]
    pub slack_workspace: Option<String>,
    /// Its Slack user's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(max = 32)))]
    pub slack_user: Option<String>,
    /// Where requests are posted to its own app (`https`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(max = 2048)))]
    pub webhook_url: Option<String>,
    /// The name of the secret file both sides sign webhook calls with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 64)))]
    pub webhook_secret: Option<String>,
    /// A signed link may be sent to it.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub link: bool,
}

/// `PATCH /api/approvers/{id}`: only the fields given change; `null` clears one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ApproverChange {
    /// Its new name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 80)))]
    pub name: Option<String>,
    /// Its Slack team's id.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub slack_workspace: Patch<String>,
    /// Its Slack user's id.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub slack_user: Patch<String>,
    /// Its own app's URL.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub webhook_url: Patch<String>,
    /// Its webhook secret's name.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub webhook_secret: Patch<String>,
    /// Whether a signed link may be sent to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub link: Option<bool>,
}

/// `GET /api/approvers`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ApproversPage {
    /// Every external approver, by name.
    pub approvers: Vec<Approver>,
}

/// A person whose requests count as the owner's own request, for one agent or for all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct TrustedRequester {
    /// The name a task's request carries (or display label for a verified identity), 1 to 120
    /// characters.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, max = 120))
    )]
    pub requester: String,
    /// The agent whose tasks it counts for; none: every agent's (legacy name-based only).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub agent: Option<ConfiguredAgentId>,
    /// Optional verified inbound channel kind (`slack`, `whatsapp`, `app`) bound to this
    /// trusted requester.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub channel_kind: Option<ChannelKind>,
    /// Optional verified Slack team id (`T0EXAMPLE`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(max = 64))
    )]
    pub workspace: Option<String>,
    /// Optional verified external user id in that channel (such as a Slack user id `U0TRUSTED`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(max = 256))
    )]
    pub user: Option<String>,
}

/// `GET /api/trusted-requesters`, and the whole list `PUT` there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct TrustedRequestersPage {
    /// The trusted requesters.
    #[cfg_attr(feature = "validate", garde(length(max = 200), dive))]
    pub requesters: Vec<TrustedRequester>,
}

/// `POST /api/agents/{id}/inbound`: a message from one of the agent's channels, as a bridge
/// passes it on. Never an approval: the bridge's word for who said what is not proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct InboundMessage {
    /// Where it came from.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: ChannelKind,
    /// The Slack team's id; none for the other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(max = 64))
    )]
    pub workspace: Option<String>,
    /// The channel's id, the WhatsApp chat's, or the name an app's bridge gives its chat.
    #[cfg_attr(
        feature = "validate",
        garde(
            custom(crate::rules::not_blank),
            custom(crate::rules::one_line),
            length(max = 128)
        )
    )]
    pub channel: String,
    /// The thread it is in, if any (Slack's thread timestamp).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(max = 64))
    )]
    pub thread: Option<String>,
    /// Who said it, as the channel names them.
    #[cfg_attr(
        feature = "validate",
        garde(
            custom(crate::rules::not_blank),
            custom(crate::rules::one_line),
            length(max = 128)
        )
    )]
    pub from: String,
    /// What was said.
    #[cfg_attr(feature = "validate", garde(length(max = 40_000)))]
    pub text: String,
    /// The message's own id in the channel (Slack's message timestamp), if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(max = 64))
    )]
    pub ts: Option<String>,
    /// The channel's id for who said it (a Slack user id, an app's email for them), if it has
    /// one: the bridge's word, which proves nobody's identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(max = 256))
    )]
    pub user: Option<String>,
    /// The channel's name, as people know it (`#launch`), if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(max = 128))
    )]
    pub channel_name: Option<String>,
    /// The files shared with it, as the channel names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "validate", garde(length(max = 20), dive))]
    pub files: Vec<InboundFile>,
    /// It mentions the agent.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mention: bool,
    /// It is a direct message to the agent (a message in an app's chat always counts as one).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub direct: bool,
}

/// A file shared with an inbound message, as its channel names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct InboundFile {
    /// Its id in the channel (a Slack file id).
    #[cfg_attr(
        feature = "validate",
        garde(
            custom(crate::rules::not_blank),
            custom(crate::rules::one_line),
            length(max = 64)
        )
    )]
    pub id: String,
    /// Its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(max = 256))
    )]
    pub name: Option<String>,
}

/// `POST /api/agents/{id}/notes`: a note from the agent's bridge about the bridge itself (its
/// connection was down and is back, a button on one of the agent's own messages was tapped),
/// not from anyone in a channel. It is no one's request and never an approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct InboundNote {
    /// What the bridge says.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(max = 2_000))
    )]
    pub text: String,
}

/// What became of an inbound message or a bridge's note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InboundReply {
    /// It became a turn in the agent's room.
    pub turn: bool,
    /// Why it did not, when it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// The lists of an agent's that are replaced whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentList {
    /// Its channels.
    Channels,
    /// Its tools.
    Tools,
    /// Its accounts.
    Accounts,
    /// Its policies.
    Policies,
}

impl AgentList {
    /// The list's path segment.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Channels => "channels",
            Self::Tools => "tools",
            Self::Accounts => "accounts",
            Self::Policies => "policies",
        }
    }
}

/// The state's line for one agent (`agents` in `GET /api/state`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentRow {
    /// Its id.
    pub id: ConfiguredAgentId,
    /// Its name.
    pub name: String,
    /// Who it works for.
    pub principal: String,
    /// Deprecated nullable alias of `dmRoomId` kept for older clients during transition.
    #[serde(default)]
    pub room: Option<RoomId>,
    /// Its optional 1:1 private DM room (`rooms.kind = 'direct'`); decoupled from work ownership.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm_room_id: Option<RoomId>,
    /// Maximum bounded Threads simultaneously `running` for this Agent (`1..=32`).
    #[serde(default = "default_max_concurrent_threads")]
    pub max_concurrent_threads: u8,
    /// Owning Space id (`1` for the Personal Space).
    #[serde(default = "default_home_space")]
    pub home_space: i64,
    /// Principal classification (`internal_specialist` or `external_principal`).
    #[serde(default)]
    pub principal_kind: AgentPrincipalKind,
    /// Whether it takes turns.
    pub enabled: bool,
    /// How many of its requests wait on an answer.
    #[serde(default)]
    pub pending_approvals: u32,
    /// Canonical attention surface derived from the supervision tree. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<crate::execution::AttentionSurface>,
    /// Branch lead whose team drawer hosts this agent when tucked. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawer_lead: Option<String>,
    /// Optional manager agent id; `None` reports directly to the owner / Home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reports_to: Option<ConfiguredAgentId>,
    /// Computed organizational tier in the supervision tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_tier: Option<AgentRoleTier>,
    /// Computed depth under the human root (`1` = direct report).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// Calm UI placement mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility_mode: Option<AgentVisibilityMode>,
    /// Escalation routing policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation_policy: Option<AgentEscalationPolicy>,
    /// Optional concise escalation note while awaiting owner intervention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation_note: Option<String>,
    /// Optional execution budget limit in USD cents; `None` means uncapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_limit_cents: Option<u64>,
    /// Accumulated own spend in USD cents.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub budget_spent_cents: u64,
    /// Computed rolled-up budget summary for this agent and its descendants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<AgentBudgetSummary>,
    /// Per-agent live work summary and descendant counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_summary: Option<AgentWorkSummary>,
    /// Optional custom avatar slug or emoji for the unified list circle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Optional accent color token or hex string for `@mention` tinting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Timestamp of the agent's most recent chat or thread activity (used for quiet-bot folding).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active_at: Option<crate::time::Timestamp>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_new_agent_reads_with_its_defaults() {
        let agent: NewAgent = serde_json::from_value(json!({
            "id": "client-a", "name": "Example helper", "principal": "Example Ltd",
            "spendCap": { "cents": 10000, "currency": "EUR" }
        }))
        .unwrap();
        assert!(agent.enabled);
        assert_eq!(agent.room, None);
        assert_eq!(agent.spend_cap.unwrap().cents, 10_000);
    }

    #[test]
    fn a_change_keeps_clears_or_sets() {
        let change: AgentChange =
            serde_json::from_value(json!({ "persona": null, "project": 3 })).unwrap();
        assert_eq!(change.persona, Patch::Clear);
        assert_eq!(change.project, Patch::Set(ProjectId::new(3)));
        assert_eq!(change.spend_cap, Patch::Keep);
        assert_eq!(
            serde_json::to_value(&change).unwrap(),
            json!({ "persona": null, "project": 3 })
        );
    }

    #[test]
    fn kinds_keep_words_they_dont_know() {
        let channel: Channel =
            serde_json::from_value(json!({ "kind": "telegram", "address": "x" })).unwrap();
        assert_eq!(channel.kind, ChannelKind::Other("telegram".to_owned()));
        let tool: Tool = serde_json::from_value(
            json!({ "kind": "mcp", "name": "example-admin", "config": "/srv/a.json" }),
        )
        .unwrap();
        assert_eq!(tool.kind, ToolKind::Mcp);
    }

    #[test]
    fn an_inbound_message_reads_with_only_its_required_fields() {
        let message: InboundMessage = serde_json::from_value(json!({
            "kind": "slack", "workspace": "T0EXAMPLE", "channel": "C0EXAMPLE",
            "from": "Example person", "text": "hello"
        }))
        .unwrap();
        assert!(!message.mention && !message.direct);
        assert!(message.files.is_empty() && message.ts.is_none());
        let full: InboundMessage = serde_json::from_value(json!({
            "kind": "slack", "workspace": "T0EXAMPLE", "channel": "D0EXAMPLE",
            "thread": "1800000000.000100", "ts": "1800000000.000200", "from": "Example person",
            "user": "U0EXAMPLE", "channelName": "launch", "text": "see this",
            "files": [{ "id": "F0EXAMPLE", "name": "brief.pdf" }], "mention": true, "direct": true
        }))
        .unwrap();
        assert_eq!(full.files[0].name.as_deref(), Some("brief.pdf"));
        assert_eq!(full.channel_name.as_deref(), Some("launch"));
        assert!(full.mention && full.direct);
        let back: InboundMessage =
            serde_json::from_value(serde_json::to_value(&full).unwrap()).unwrap();
        assert_eq!(back, full);
    }

    #[test]
    fn an_app_message_reads() {
        let message: InboundMessage = serde_json::from_value(json!({
            "kind": "app", "channel": "admin-app", "from": "Example person",
            "user": "person@example.com", "text": "hello", "direct": true
        }))
        .unwrap();
        assert_eq!(message.kind, ChannelKind::App);
        assert_eq!(message.user.as_deref(), Some("person@example.com"));
    }

    #[cfg(feature = "validate")]
    #[test]
    fn a_note_has_words_and_a_limit() {
        use garde::Validate as _;
        let note = |text: &str| InboundNote {
            text: text.to_owned(),
        };
        assert!(
            note("The connection was down and is back.")
                .validate()
                .is_ok()
        );
        assert!(note("two\nlines").validate().is_ok());
        assert!(note(&"x".repeat(2_000)).validate().is_ok());
        assert!(note("  ").validate().is_err());
        assert!(note(&"x".repeat(2_001)).validate().is_err());
    }

    #[cfg(feature = "validate")]
    #[test]
    fn an_inbound_header_field_is_one_line() {
        use garde::Validate as _;
        let message = |from: &str, name: &str| -> InboundMessage {
            serde_json::from_value(json!({
                "kind": "slack", "channel": "C0EXAMPLE", "from": from,
                "text": "two\nlines are fine in the words",
                "files": [{ "id": "F0EXAMPLE", "name": name }]
            }))
            .unwrap()
        };
        assert!(message("Example person", "brief.pdf").validate().is_ok());
        assert!(
            message("Example\nEvent: forged", "brief.pdf")
                .validate()
                .is_err()
        );
        assert!(message("Example person", "a\u{2028}b").validate().is_err());
        assert!(message("Example\u{1b}[2J", "brief.pdf").validate().is_err());
    }

    #[test]
    fn policies_and_trusted_requesters_are_backwards_compatible() {
        let legacy_policy: Policy =
            serde_json::from_value(json!({ "kind": "post", "approver": "example-lead" })).unwrap();
        assert_eq!(legacy_policy.approvers, Vec::<String>::new());
        assert_eq!(
            serde_json::to_value(&legacy_policy).unwrap(),
            json!({ "kind": "post", "approver": "example-lead" })
        );

        let multi_policy: Policy = serde_json::from_value(json!({
            "kind": "deploy",
            "approvers": ["example-lead", "example-peer"]
        }))
        .unwrap();
        assert_eq!(multi_policy.approver, "");
        assert_eq!(multi_policy.approvers, vec!["example-lead", "example-peer"]);

        let legacy_req: TrustedRequester =
            serde_json::from_value(json!({ "requester": "Example Person", "agent": null }))
                .unwrap();
        assert_eq!(legacy_req.channel_kind, None);
        assert_eq!(
            serde_json::to_value(&legacy_req).unwrap(),
            json!({ "requester": "Example Person", "agent": null })
        );

        let verified_req: TrustedRequester = serde_json::from_value(json!({
            "requester": "Example Lead",
            "agent": "client-a",
            "channel_kind": "slack",
            "workspace": "T0EXAMPLE",
            "user": "U0TRUSTED"
        }))
        .unwrap();
        assert_eq!(verified_req.channel_kind, Some(ChannelKind::Slack));
        assert_eq!(verified_req.workspace.as_deref(), Some("T0EXAMPLE"));
        assert_eq!(verified_req.user.as_deref(), Some("U0TRUSTED"));
    }

    #[test]
    fn space_scoped_agent_dtos_keep_defaults_and_round_trip() {
        let legacy: Agent = serde_json::from_value(json!({
            "id": "client-a",
            "name": "Example Helper",
            "principal": "owner",
            "room": 2,
            "enabled": true
        }))
        .unwrap();
        assert_eq!(legacy.home_space, 1);
        assert_eq!(
            legacy.principal_kind,
            AgentPrincipalKind::InternalSpecialist
        );
        assert_eq!(legacy.relation, None);
        assert_eq!(legacy.brain, None);

        let external: Agent = serde_json::from_value(json!({
            "id": "northwind-liaison",
            "name": "Northwind Liaison",
            "principal": "Northwind Corp",
            "room": 4,
            "homeSpace": 3,
            "principalKind": "external_principal",
            "relation": "guest",
            "enabled": true
        }))
        .unwrap();
        assert_eq!(external.home_space, 3);
        assert_eq!(
            external.principal_kind,
            AgentPrincipalKind::ExternalPrincipal
        );
        assert_eq!(external.relation, Some(AgentSpaceRelation::Guest));

        let row: AgentRow = serde_json::from_value(json!({
            "id": "eng-lead",
            "name": "Engineering Lead",
            "principal": "owner",
            "room": 5,
            "homeSpace": 2,
            "principalKind": "internal_specialist",
            "enabled": true
        }))
        .unwrap();
        assert_eq!(row.home_space, 2);
        assert_eq!(row.principal_kind, AgentPrincipalKind::InternalSpecialist);
    }

    #[test]
    fn agent_row_unified_list_fields_back_compat_and_round_trip() {
        let legacy: AgentRow = serde_json::from_value(json!({
            "id": "eng-lead",
            "name": "Engineering Lead",
            "principal": "owner",
            "enabled": true
        }))
        .unwrap();
        assert_eq!(legacy.avatar, None);
        assert_eq!(legacy.accent, None);
        assert_eq!(legacy.last_active_at, None);

        let legacy_json = serde_json::to_value(&legacy).unwrap();
        for key in ["avatar", "accent", "lastActiveAt"] {
            assert!(
                legacy_json.get(key).is_none(),
                "expected None field {key} to be omitted"
            );
        }

        let mut populated = legacy;
        populated.avatar = Some("🧭".to_owned());
        populated.accent = Some("#4f46e5".to_owned());
        populated.last_active_at = Some(crate::time::Timestamp::new("2026-12-31T09:30:00.000Z"));
        let encoded = serde_json::to_value(&populated).unwrap();
        assert_eq!(encoded["avatar"], "🧭");
        assert_eq!(encoded["accent"], "#4f46e5");
        assert_eq!(encoded["lastActiveAt"], "2026-12-31T09:30:00.000Z");
        assert_eq!(
            serde_json::from_value::<AgentRow>(encoded).unwrap(),
            populated
        );
    }

    #[test]
    fn supervision_fields_round_trip_and_patch_cleanly() {
        let change: AgentSupervisionChange = serde_json::from_value(json!({
            "reportsTo": null,
            "budgetLimitCents": 5000,
            "visibilityMode": "home_direct",
            "escalationPolicy": "manager_only"
        }))
        .unwrap();
        assert_eq!(change.reports_to, Patch::Clear);
        assert_eq!(change.budget_limit_cents, Patch::Set(5_000));
        assert_eq!(
            change.visibility_mode,
            Some(AgentVisibilityMode::HomeDirect)
        );
        assert_eq!(
            change.escalation_policy,
            Some(AgentEscalationPolicy::ManagerOnly)
        );
        assert_eq!(
            serde_json::to_value(&change).unwrap(),
            json!({
                "reportsTo": null,
                "budgetLimitCents": 5000,
                "visibilityMode": "home_direct",
                "escalationPolicy": "manager_only"
            })
        );

        let action: AgentSupervisionActionRequest = serde_json::from_value(json!({
            "action": "escalate",
            "reason": "Blocked on credentials"
        }))
        .unwrap();
        assert_eq!(action.action, AgentSupervisionAction::Escalate);
        assert_eq!(action.reason.as_deref(), Some("Blocked on credentials"));
    }

    #[test]
    fn agent_info_update_request_round_trips_and_patches() {
        let req: AgentInfoUpdateRequest = serde_json::from_value(json!({
            "role": "Staff Architect",
            "instructions": null,
            "notifications": "important",
            "monthlyLimitCents": 2500,
            "active": true
        }))
        .unwrap();
        assert_eq!(req.role, Patch::Set("Staff Architect".to_owned()));
        assert_eq!(req.instructions, Patch::Clear);
        assert_eq!(
            req.notifications,
            Some(crate::room_notifications::NotificationMode::Important)
        );
        assert_eq!(req.monthly_limit_cents, Patch::Set(2_500));
        assert_eq!(req.active, Some(true));
        assert_eq!(req.model_compute, Patch::Keep);
        assert_eq!(
            serde_json::from_value::<AgentInfoUpdateRequest>(serde_json::to_value(&req).unwrap())
                .unwrap(),
            req
        );
    }
}

/// Summary counts displayed on the Agent Info overview rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentInfoCounts {
    /// Bounded Threads assigned to or rooted under this Agent.
    pub threads: u32,
    /// Shared media and files authored by or exchanged with this Agent.
    pub media: u32,
    /// Memory notes/facts scoped to this Agent (or owner facts for `main`).
    pub memory: u32,
    /// Pinned messages in the Agent's DM plus starred groups containing it.
    pub starred: u32,
}

/// One connected app, MCP server, or channel entry summarized on Agent Info.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentAppToolSummary {
    /// Entry kind (`tool`, `mcp`, `channel`, or `connection`).
    pub kind: String,
    /// Human-readable name.
    pub name: String,
    /// Optional secondary detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Whether this app/tool is currently connected or enabled.
    pub connected: bool,
}

/// Summary of apps and tools available to an agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentAppsToolsSummary {
    /// Total count of connected apps/tools.
    pub count: u32,
    /// Individual app/tool items.
    #[serde(default)]
    pub items: Vec<AgentAppToolSummary>,
}

/// Summary of an agent's approval policy and operational limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentApprovalsLimitsSummary {
    /// Concise human-readable summary label (e.g. `"Ask outward"`).
    pub summary: String,
    /// Number of currently pending approval requests.
    pub pending_approvals: u32,
    /// Escalation routing policy.
    pub escalation_policy: AgentEscalationPolicy,
    /// Max concurrently running bounded Threads.
    pub max_concurrent_threads: u8,
    /// Whether tasks' workers may run shell commands.
    pub worker_shell: bool,
    /// Configured action approval policies.
    #[serde(default)]
    pub policies: Vec<Policy>,
    /// Count of configured approval exemptions.
    pub exemptions_count: u32,
    /// Optional external spending cap with currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend_cap: Option<SpendCap>,
}

/// Summary of an agent's model and compute configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentModelComputeSummary {
    /// Concise human-readable label (e.g. `"Auto"` or provider/model label).
    pub label: String,
    /// Configured Brain override, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain: Option<crate::compute::AgentBrainView>,
    /// Default provider name when using Auto routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_provider: Option<String>,
    /// Default model name when using Auto routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
}

/// Monthly USD execution budget summary backed by the budget ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentMonthlyLimitSummary {
    /// Current billing month (`YYYY-MM`, UTC).
    pub period_month: String,
    /// Monthly cap in USD cents (`None` = uncapped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_cents: Option<u64>,
    /// Settled USD spend in the current period.
    pub spent_cents: u64,
    /// Actively reserved USD cents in the current period.
    pub reserved_cents: u64,
    /// Remaining USD headroom in cents (`None` = uncapped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_cents: Option<u64>,
    /// Integer utilization percentage (`0..=999`), when capped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utilization_pct: Option<u32>,
    /// Budget brake status (`ok`, `soft_warn`, `hard_brake`).
    pub brake: BudgetBrakeStatus,
}

/// One group channel this agent participates in (displayed in Agent Info `Groups in common`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentGroupMembership {
    /// The group channel room id.
    pub room: RoomId,
    /// Group display name.
    pub name: String,
    /// Group's owning Space id.
    pub space_id: i64,
    /// Group's owning Space display name.
    pub space_name: String,
    /// Agent's canonical mode in this group (`active`, `listen` (Smart), or `mention`).
    pub mode: crate::scopes::AgentMode,
    /// Whether this agent is the designated Lead in this group.
    #[serde(default)]
    pub is_lead: bool,
    /// Whether this agent sees messages sent before joining this group.
    pub share_past_messages: bool,
    /// Whether this agent participates as an isolated cross-Space Guest.
    pub is_guest: bool,
    /// Display names of other agents in the group.
    #[serde(default)]
    pub member_names: Vec<String>,
    /// Total member count including the owner.
    pub member_count: u32,
    /// When the agent joined this group.
    pub joined_at: crate::time::Timestamp,
}

/// Group channel the agent is not yet a member of (for `"Add to a group"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AvailableGroupSummary {
    /// The group channel room id.
    pub room: RoomId,
    /// Group display name.
    pub name: String,
    /// Group's owning Space id.
    pub space_id: i64,
    /// Group's owning Space display name.
    pub space_name: String,
    /// Whether adding this agent would join it as an isolated cross-Space Guest.
    pub would_join_as_guest: bool,
    /// Default past-history sharing setting when added.
    pub default_share_past_messages: bool,
    /// Total current member count including the owner.
    pub member_count: u32,
}

/// `GET /api/agents/{id}/info`: complete Agent Info payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentInfoResponse {
    /// The Agent's id.
    pub id: ConfiguredAgentId,
    /// Display name.
    pub name: String,
    /// Optional concise role subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// System prompt / instructions (none for `main`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// Principal display name.
    pub principal: String,
    /// Owning Space id.
    pub home_space_id: i64,
    /// Owning Space display name.
    pub home_space_name: String,
    /// Principal classification.
    pub principal_kind: AgentPrincipalKind,
    /// Optional private 1:1 DM room id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm_room_id: Option<RoomId>,
    /// Live availability state (`active`, `busy`, `idle`, `offline`).
    pub availability_status: AgentAvailabilityStatus,
    /// Whether the agent is active/enabled.
    pub active: bool,
    /// Summary counts for threads, media, memory, and starred items.
    pub counts: AgentInfoCounts,
    /// Connected apps and tools summary.
    pub apps_tools: AgentAppsToolsSummary,
    /// Approval policy and operational limits.
    pub approvals_limits: AgentApprovalsLimitsSummary,
    /// Default notification preference (`all`, `important`, or `muted`).
    pub notifications: crate::room_notifications::NotificationMode,
    /// Model and compute configuration summary.
    pub model_compute: AgentModelComputeSummary,
    /// Monthly USD execution budget cap and ledger usage.
    pub monthly_limit: AgentMonthlyLimitSummary,
    /// Group channels this agent participates in.
    #[serde(default)]
    pub groups_in_common: Vec<AgentGroupMembership>,
    /// Non-archived group channels the agent can be added to.
    #[serde(default)]
    pub available_groups: Vec<AvailableGroupSummary>,
}

/// `PATCH /api/agents/{id}/info`: partial update for Agent Info controls.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AgentInfoUpdateRequest {
    /// Updated display name (1 to 80 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 80)))]
    pub name: Option<String>,
    /// Updated role subtitle, or `null` to clear.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub role: Patch<String>,
    /// Updated instructions / persona, or `null` to clear.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub instructions: Patch<String>,
    /// Updated notification preference (`all`, `important`, or `muted`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub notifications: Option<crate::room_notifications::NotificationMode>,
    /// Updated model/compute Brain binding, or `null` to revert to Auto.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(
        feature = "openapi",
        schema(value_type = Option<crate::compute::AgentBrainWrite>)
    )]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub model_compute: Patch<crate::compute::AgentBrainWrite>,
    /// Updated monthly USD budget limit in cents, or `null` for uncapped.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<u64>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub monthly_limit_cents: Patch<u64>,
    /// Toggle agent active/enabled state (`false` pauses it across groups).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub active: Option<bool>,
    /// Updated escalation routing policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub escalation_policy: Option<AgentEscalationPolicy>,
    /// Updated concurrent thread cap (`1..=32`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1, max = 32)))]
    pub max_concurrent_threads: Option<u8>,
    /// Toggle shell execution permission for this agent's task workers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub worker_shell: Option<bool>,
    /// Updated external spending cap, or `null` to clear.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<SpendCap>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub spend_cap: Patch<SpendCap>,
    /// Full replacement list of approval policies when provided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(max = 20), dive))]
    pub policies: Option<Vec<Policy>>,
}

/// `POST /api/agents/{id}/groups`: add an agent to a group channel from Agent Info.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AddAgentToGroupRequest {
    /// Target group channel room id.
    #[cfg_attr(feature = "validate", garde(dive))]
    pub room: RoomId,
    /// Initial canonical mode (`listen` / Smart by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: Option<crate::scopes::AgentMode>,
    /// Whether to designate this agent as the group Lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub is_lead: Option<bool>,
    /// Whether past messages are shared (`true` same-Space, `false` Guest when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub share_past_messages: Option<bool>,
}

/// `POST /api/agents/hatch`: zero-form bot creation from a single natural-language prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct HatchAgentRequest {
    /// Natural-language description of the bot to hatch.
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 2_000)))]
    pub prompt: String,
    /// Optional owning Space id (defaults to Personal Space when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub space_id: Option<i64>,
    /// Optional room where the inline `BotHatched` card should be posted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub room_id: Option<RoomId>,
}

/// Response body for `POST /api/agents/hatch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct HatchAgentResponse {
    /// State row for the newly hatched agent.
    pub agent: AgentRow,
    /// Private 1:1 DM room id created for the bot.
    pub dm_room_id: RoomId,
    /// Inline confirmation card payload.
    pub block: crate::chat::BotHatchedBlock,
    /// Posted chat message id when `roomId` was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageId>,
}

#[cfg(test)]
mod hatch_tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn hatch_request_and_response_round_trip() {
        let req: HatchAgentRequest = serde_json::from_value(json!({
            "prompt": "A bot that watches our CI builds and summarizes failures",
            "spaceId": 2,
            "roomId": 9
        }))
        .unwrap();
        assert_eq!(req.space_id, Some(2));
        assert_eq!(req.room_id, Some(RoomId::new(9)));
        assert_eq!(
            serde_json::from_value::<HatchAgentRequest>(serde_json::to_value(&req).unwrap())
                .unwrap(),
            req
        );

        let minimal: HatchAgentRequest =
            serde_json::from_value(json!({ "prompt": "Inbox helper" })).unwrap();
        assert_eq!(minimal.space_id, None);
        assert_eq!(minimal.room_id, None);
        let minimal_json = serde_json::to_value(&minimal).unwrap();
        assert!(minimal_json.get("spaceId").is_none());
        assert!(minimal_json.get("roomId").is_none());

        let resp_json = json!({
            "agent": {
                "id": "ci-watch",
                "name": "CI Watch",
                "principal": "the owner",
                "dmRoomId": 14,
                "homeSpace": 2,
                "enabled": true,
                "avatar": "radar",
                "accent": "#0ea5e9"
            },
            "dmRoomId": 14,
            "block": {
                "agentId": "ci-watch",
                "name": "CI Watch",
                "avatar": "radar",
                "accent": "#0ea5e9",
                "purpose": "Watches CI builds and summarizes failures",
                "dmRoomId": 14,
                "suggestedConnector": "github"
            },
            "messageId": 77
        });
        let resp: HatchAgentResponse = serde_json::from_value(resp_json).unwrap();
        assert_eq!(resp.dm_room_id, RoomId::new(14));
        assert_eq!(resp.message_id, Some(MessageId::new(77)));
        assert_eq!(resp.block.agent_id, "ci-watch");
        assert_eq!(resp.agent.avatar.as_deref(), Some("radar"));
        assert_eq!(resp.agent.accent.as_deref(), Some("#0ea5e9"));
        assert_eq!(
            serde_json::from_value::<HatchAgentResponse>(serde_json::to_value(&resp).unwrap())
                .unwrap(),
            resp
        );
    }

    #[cfg(feature = "validate")]
    #[test]
    fn hatch_request_validates_prompt_bounds() {
        use garde::Validate as _;

        let ok = HatchAgentRequest {
            prompt: "Summarize PRs".to_owned(),
            space_id: Some(1),
            room_id: Some(RoomId::new(1)),
        };
        assert!(ok.validate().is_ok());

        let empty = HatchAgentRequest {
            prompt: String::new(),
            space_id: None,
            room_id: None,
        };
        assert!(empty.validate().is_err());

        let too_long = HatchAgentRequest {
            prompt: "a".repeat(2_001),
            space_id: None,
            room_id: None,
        };
        assert!(too_long.validate().is_err());
    }
}
