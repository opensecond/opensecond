//! `/api/connections` (ADR 0046): every app, MCP server, AI account and device the assistant
//! reaches, in one list with one state, one health shape, its Spaces and what it may do, plus
//! the week's numbers from the action ledger.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::open_enum::open_enum;
use crate::time::Timestamp;

/// The SSE event name of [`ConnectionEvent`] on `GET /api/connections/events`.
pub const CONNECTION_CHANGED_EVENT: &str = "connection.changed";
/// The SSE event name of a removed connection on `GET /api/connections/events`.
pub const CONNECTION_REMOVED_EVENT: &str = "connection.removed";
/// The SSE event name when a sign-in flow starts, completes, fails or expires.
pub const CONNECTION_FLOW_EVENT: &str = "connection.flow";
/// The SSE event name when a connection's sign-in expires (or it stops answering): its
/// Needs-you item is up, and the steps waiting on it are blocked.
pub const CONNECTION_AUTH_EXPIRED_EVENT: &str = "connection.auth_expired";
/// The SSE event name when a connection that was out works again: its Needs-you item is
/// withdrawn, and the steps it blocked resume.
pub const CONNECTION_RECOVERED_EVENT: &str = "connection.recovered";
/// The SSE event name when a connector's multi-account routing rules change.
pub const CONNECTION_ROUTING_CHANGED_EVENT: &str = "connection.routing_changed";
/// The kind of a connection's Needs-you item.
pub const CONNECTION_AUTH_ALERT: &str = "connection_auth";

open_enum! {
    /// What a connection is.
    pub enum ConnectionKind {
        /// An outside app, through a connector.
        App = "app",
        /// An MCP server.
        Mcp = "mcp",
        /// An AI account or failover pool.
        Ai = "ai",
        /// One of the owner's devices: a Chrome profile, the Mac.
        Device = "device",
    }
}

open_enum! {
    /// A connection's state, computed in one place.
    pub enum ConnectionStatus {
        /// It works.
        Connected = "connected",
        /// Its sign-in expired or it is down: the owner must act.
        NeedsYou = "needs_you",
        /// Every group that changes something is set to never.
        ReadOnly = "read_only",
        /// The owner paused it.
        Paused = "paused",
        /// A device seen in the last hour but not connected now.
        Asleep = "asleep",
    }
}

open_enum! {
    /// What an action group may do.
    pub enum GroupPolicy {
        /// Runs without asking.
        Allow = "allow",
        /// Asks the owner each time.
        Ask = "ask",
        /// Never runs; no approval can make it.
        Never = "never",
    }
}

/// A connection's health, one shape for every source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionHealthView {
    /// `ok`, `degraded`, `down` or `unknown`.
    pub status: String,
    /// When it last worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ok_at: Option<Timestamp>,
    /// How many times in a row it failed.
    #[serde(default)]
    pub consecutive_failures: u32,
    /// When it is tried again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_retry_at: Option<Timestamp>,
    /// What went wrong last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// One action group of a connection and its policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionGroupView {
    /// Its id: `read`, `change`, `delete`, `send` or `pay`.
    pub id: String,
    /// What the owner reads.
    pub label: String,
    /// Its policy now.
    pub policy: GroupPolicy,
    /// Its policy until the owner picks one.
    pub default_policy: GroupPolicy,
    /// It is a fixed-core effect (payments, credentials): `allow` is refused.
    #[serde(default)]
    pub fixed_core: bool,
}

/// Who paused a connection, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionPause {
    /// When.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
    /// Who.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// One connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionView {
    /// Its id (`chrome:3`, `provider:server:claude`, `slack:acme`, `hands`).
    pub id: String,
    /// What it is.
    pub kind: ConnectionKind,
    /// The connector or subsystem behind it (`github`, `chrome`, `claude`, `slack`).
    pub connector: String,
    /// Its name in words.
    pub label: String,
    /// The account it is signed in as, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The Spaces it is usable from.
    pub spaces: Vec<i64>,
    /// It is bound to every Space there is.
    #[serde(default)]
    pub all_spaces: bool,
    /// Its state.
    pub state: ConnectionStatus,
    /// Its sign-in: `connected`, `expired`, `needs_setup` or `unknown`.
    pub auth: String,
    /// The owner's pause, while it lasts.
    #[serde(default)]
    pub paused: Option<ConnectionPause>,
    /// Its Needs-you item is snoozed until then.
    #[serde(default)]
    pub snoozed_until: Option<Timestamp>,
    /// Its health.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<ConnectionHealthView>,
    /// Its action groups and what each may do.
    pub groups: Vec<ConnectionGroupView>,
    /// What it may read (folders, labels, channels, repositories), as its connector says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Value>,
    /// Actions it took in the last 7 days.
    pub actions_this_week: u64,
    /// Its own subsystem keeps it read-only here until it moves onto the connector library:
    /// pause and policy still apply, but its sign-in is changed where it lives.
    #[serde(default)]
    pub legacy: bool,
    /// How many tasks, plan steps and routines wait on it.
    #[serde(default)]
    pub dependents: ConnectionDependents,
    /// Its Needs-you item, while its sign-in is expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<ConnectionAlert>,
    /// What waits on it, in detail: only on `GET /api/connections/{id}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impact: Option<ConnectionImpact>,
    /// What this connection can see upstream (folders, mailboxes), populated on
    /// `GET /api/connections/{id}` when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<ConnectionDiscovery>,
}

/// One upstream resource surfaced by connector discovery (a mail folder or Drive folder).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DiscoveredResourceView {
    /// Connector-defined resource kind (`folder`).
    pub kind: String,
    /// Stable upstream identifier, usable inside `scope`.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Optional secondary details (counts, unread).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Connector-defined attributes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, Value>,
}

/// Read-only discovery summary for a connection, included on `GET /api/connections/{id}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionDiscovery {
    /// One-line summary of discovered upstream resources.
    pub summary: String,
    /// Counts keyed by resource kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub counts: BTreeMap<String, u64>,
    /// Bounded sample of discovered resources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<DiscoveredResourceView>,
}

/// How many tasks, plan steps and routines wait on a connection (open ones only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionDependents {
    /// Open tasks that used it or a step of which did.
    pub tasks: u32,
    /// Open plan steps that used it.
    pub steps: u32,
    /// Routines that read through it (the morning brief).
    pub routines: u32,
}

/// A connection's Needs-you item (`kind` `connection_auth`): one per connection however often
/// it fails, out of sight while the owner's snooze lasts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionAlert {
    /// `connection_auth`.
    pub kind: String,
    /// The connection.
    pub connection: String,
    /// The owner's task that carries it under Needs you.
    pub task: i64,
    /// What it asks, in words (`Sign in to Work Calendar again`).
    pub title: String,
    /// Snoozed: out of sight until the connection's `snoozedUntil`.
    pub snoozed: bool,
    /// What fixes it: `reauth`.
    pub action: String,
    /// Where that starts (`POST`).
    pub reauth: String,
}

/// One open task that waits on a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ImpactTask {
    /// Its id.
    pub id: i64,
    /// Its key, as the apps show it.
    pub key: String,
    /// Its title.
    pub title: String,
    /// Its status.
    pub status: String,
}

/// One plan step that waits on a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ImpactStep {
    /// Its task's id.
    pub task: i64,
    /// Its id within that task's plan.
    pub step: u32,
    /// Its title.
    pub title: String,
    /// Its state.
    pub state: String,
    /// The server blocked it until the connection works again.
    pub blocked: bool,
}

/// One routine that reads through a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ImpactRoutine {
    /// Its id (`morning_brief`).
    pub id: String,
    /// Its name in words (`Morning brief`).
    pub label: String,
    /// What it reads through the connection (`read_calendar`).
    pub capability: String,
    /// What that means now, in plain words (`Your morning brief will skip your calendar
    /// check until Work Calendar is signed in again`).
    pub line: String,
}

/// What waits on a connection, in detail.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionImpact {
    /// The open tasks.
    pub tasks: Vec<ImpactTask>,
    /// The open plan steps, blocked ones first.
    pub steps: Vec<ImpactStep>,
    /// The routines.
    pub routines: Vec<ImpactRoutine>,
}

/// One dependency link: a task, plan step or routine that needs a connection's capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DependencyLinkView {
    /// `task`, `plan_step` or `routine`.
    pub subject_kind: String,
    /// Its id (`42`, `42:3`, `morning_brief`).
    pub subject_id: String,
    /// The connection.
    pub connection: String,
    /// An action group or a plugin capability (`read`, `read_calendar`).
    pub capability: String,
    /// `declared` by a routine or `observed` by the gate.
    pub origin: String,
    /// When it was first recorded.
    pub created_at: Timestamp,
    /// When a call last used it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<Timestamp>,
}

/// `GET /api/connections/{id}/dependencies`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionDependenciesPage {
    /// Its links, by subject.
    pub links: Vec<DependencyLinkView>,
}

/// The week's numbers, from real state and the action ledger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionKpis {
    /// Connections that work now.
    pub connected: u64,
    /// Connections the owner must act on.
    pub needs_you: u64,
    /// Actions taken in the last 7 days.
    pub actions_this_week: u64,
    /// Sent in the owner's name without asking and without a standing OK (7 days).
    pub sent_without_ok: u64,
    /// Sent in the owner's name without asking, under a standing OK (7 days).
    pub sent_under_standing_ok: u64,
}

/// `GET /api/connections`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionsPage {
    /// Every connection that matches.
    pub connections: Vec<ConnectionView>,
    /// The week's numbers, over every connection.
    pub kpis: ConnectionKpis,
}

/// `GET /api/connections` filters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams, utoipa::ToSchema))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct ConnectionsQuery {
    /// Only connections usable from this Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<i64>,
    /// Only connections of this kind (`app`, `mcp`, `ai`, `device`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// `PATCH /api/connections/{id}`: each field given changes the connection.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ConnectionPatch {
    /// Its name (empty: its own again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, max = 80))))]
    pub label: Option<String>,
    /// Pause (`true`) or resume (`false`) it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub paused: Option<bool>,
    /// Snooze its Needs-you item until then (empty: no snooze).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 40))))]
    pub snoozed_until: Option<String>,
    /// The Spaces it is usable from, replacing its own (at least one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub spaces: Option<Vec<i64>>,
    /// Bind it to every Space there is now (one binding each).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub all_spaces: Option<bool>,
    /// What it may read, as its connector takes it (`null`: everything).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub scope: Option<Value>,
    /// A policy per action group id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 16))))]
    pub groups: Option<BTreeMap<String, GroupPolicy>>,
}

/// One row of a connection's action ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionActivity {
    /// Its id (for `before`).
    pub id: i64,
    /// When.
    pub at: Timestamp,
    /// The action group.
    pub group: String,
    /// The tool called.
    pub tool: String,
    /// The calling Scope's Space.
    pub space: String,
    /// What the gate decided.
    pub decision: String,
    /// The task it was for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The Agent that called.
    pub agent: String,
    /// The outside AI client that called through `/mcp/external`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound_client: Option<String>,
    /// It went through under the owner's standing OK.
    #[serde(default)]
    pub standing_ok: bool,
    /// It acted in the owner's name.
    #[serde(default)]
    pub as_owner: bool,
}

/// `GET /api/connections/{id}/activity`: newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionActivityPage {
    /// The rows.
    pub rows: Vec<ConnectionActivity>,
}

/// `GET /api/connections/{id}/activity` paging.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams, utoipa::ToSchema))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct ConnectionActivityQuery {
    /// Rows before this row id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
}

/// What a `connection.auth_expired` or `connection.recovered` event says happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionLifecycle {
    /// `auth_expired` or `recovered`.
    pub event: String,
    /// Why it was out: `auth_expired`, `paused` or `down`.
    pub reason: String,
    /// The plan steps it blocked (on `auth_expired`).
    #[serde(default)]
    pub blocked_steps: u32,
    /// The plan steps it resumed (on `recovered`).
    #[serde(default)]
    pub resumed_steps: u32,
    /// Its Needs-you item: up on `auth_expired`, withdrawn on `recovered`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<ConnectionAlert>,
}

/// A `connection.changed`, `connection.removed`, `connection.flow`, `connection.auth_expired`
/// or `connection.recovered` event on `GET /api/connections/events`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionEvent {
    /// The connection's id.
    pub id: String,
    /// It as it is now; left out when it was removed, and on a `connection.flow` event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<ConnectionView>,
    /// On a `connection.flow` event: the sign-in flow as it is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<ConnectionFlow>,
    /// On a `connection.auth_expired` or `connection.recovered` event: what happened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<ConnectionLifecycle>,
    /// On a `connection.routing_changed` event: the updated connector routing rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<ConnectorRoutingView>,
}

// ── Multi-account routing rules ──

/// Fallback behavior when a connector has multiple accounts and context does not pick one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum WhenUnsurePolicy {
    /// Ask the owner before acting when uncertain.
    #[default]
    Ask,
    /// Fall back to the default account (`priorityOrder[0]`).
    Default,
}

/// Starter rule preset selected when adding another account of a connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum StarterRulePreset {
    /// Read/search allowed; every mutating or send group set to `never`.
    ReadOnly,
    /// Copy effective group policies from an existing account of the same connector.
    CopyFrom,
}

/// `GET /api/connections/connectors/{connector}/routing`: multi-account selection rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectorRoutingView {
    /// Connector slug (`gmail`, `outlook`, `slack`, ...).
    pub connector: String,
    /// Ordered connection IDs (`priorityOrder[0]` is default).
    pub priority_order: Vec<String>,
    /// Reply from the account that received the original message.
    #[serde(default = "default_true")]
    pub reply_uses_original: bool,
    /// Mapping from project/channel/space key to connection ID.
    #[serde(default)]
    pub project_defaults: BTreeMap<String, String>,
    /// Fallback when uncertain: `ask` or `default`.
    #[serde(default)]
    pub when_unsure: WhenUnsurePolicy,
    /// When the rules were last persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Timestamp>,
}

const fn default_true() -> bool {
    true
}

/// `PUT /api/connections/connectors/{connector}/routing`: replaces routing rules whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ConnectorRoutingWrite {
    /// Ordered connection IDs (`priorityOrder[0]` is default).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(length(max = 64)))]
    pub priority_order: Vec<String>,
    /// Reply from the account that received the original message.
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub reply_uses_original: bool,
    /// Mapping from project/channel/space key to connection ID.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(length(max = 128)))]
    pub project_defaults: BTreeMap<String, String>,
    /// Fallback when uncertain: `ask` or `default`.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub when_unsure: WhenUnsurePolicy,
}

impl Default for ConnectorRoutingWrite {
    fn default() -> Self {
        Self {
            priority_order: Vec::new(),
            reply_uses_original: true,
            project_defaults: BTreeMap::new(),
            when_unsure: WhenUnsurePolicy::Ask,
        }
    }
}

/// `PATCH /api/connections/connectors/{connector}/routing`: updates selected routing fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ConnectorRoutingPatch {
    /// Replaces `priorityOrder` when supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 64))))]
    pub priority_order: Option<Vec<String>>,
    /// Replaces `replyUsesOriginal` when supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub reply_uses_original: Option<bool>,
    /// Merges project/channel/space defaults into the existing map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 128))))]
    pub set_project_defaults: Option<BTreeMap<String, String>>,
    /// Removes these keys from `projectDefaults`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 128))))]
    pub clear_project_defaults: Option<Vec<String>>,
    /// Replaces `whenUnsure` when supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub when_unsure: Option<WhenUnsurePolicy>,
}

/// One candidate account in an inline chat account-picker card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AccountPickerOption {
    /// Connection ID (`gmail:personal`, `gmail:work`).
    pub connection_id: String,
    /// Display label (`Personal`, `Work`).
    pub label: String,
    /// Account handle or email address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Brief contextual reason shown beside the choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Whether this choice is pre-selected by default.
    #[serde(default)]
    pub recommended: bool,
}

/// Inline `Needs you` card asking which account of a connector to act with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AccountPickerBlock {
    /// Unique identifier for this disambiguation request.
    pub request_id: String,
    /// Connector slug (`gmail`, `outlook`, `slack`, ...).
    pub connector: String,
    /// Connector display name (`Gmail`, `Outlook`).
    pub connector_label: String,
    /// Prompt heading (`Send from which account?`).
    pub question: String,
    /// Action summary line shown below the heading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Primary action verb prefix (`Send from`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_verb: Option<String>,
    /// Toggle label for the expandable payload preview (`Show the email`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_label: Option<String>,
    /// Expandable preview body text (email draft or payload summary).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_body: Option<String>,
    /// Project key persisted into `projectDefaults` when remembered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_key: Option<String>,
    /// Human-readable project name for the checkbox copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_label: Option<String>,
    /// Optional linked approval ID resolved when confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<i64>,
    /// Payload hash matching `approval_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_payload_hash: Option<String>,
    /// Optional linked task ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<i64>,
    /// Available accounts to choose between.
    #[serde(default)]
    pub options: Vec<AccountPickerOption>,
    /// Connection ID chosen once resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_connection_id: Option<String>,
}

// ── Sign-in flows (the auth broker) ──

open_enum! {
    /// Where a sign-in flow is.
    pub enum FlowState {
        /// Waiting for the owner to finish signing in at [`ConnectionFlow::authorize_url`].
        Pending = "pending",
        /// Signed in: the tokens are sealed in the vault and the connection works.
        Completed = "completed",
        /// The provider or the exchange refused; [`ConnectionFlow::error`] says why.
        Failed = "failed",
        /// Nobody finished it in time.
        Expired = "expired",
    }
}

/// A sign-in flow: `POST /api/connections/{id}/reauth`, `POST /api/connections/oauth/start`, or
/// `POST /api/connections/mcp` (`202`) start one; `GET /api/connections/flows/{flowId}` and the
/// `connection.flow` events follow it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionFlow {
    /// The flow's id.
    pub flow_id: String,
    /// The connection it signs in (`gmail:work`, `mcp:linear`).
    pub connection_id: String,
    /// Where the owner signs in and consents.
    pub authorize_url: String,
    /// Where it is.
    pub state: FlowState,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When it started.
    pub started_at: Timestamp,
    /// When it stops waiting.
    pub expires_at: Timestamp,
}

/// An OAuth client the owner brings for an app (their own Google, Microsoft or Slack app),
/// instead of the server's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct OAuthClientCredentials {
    /// The client id.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 512)))]
    pub client_id: String,
    /// The client secret (sealed in the vault, never shown again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 512))))]
    pub client_secret: Option<String>,
}

/// `POST /api/connections/oauth/start`: sign in a new app connection (or another account of
/// one): `gmail`, `google-calendar`, `google-drive`, `outlook` or `slack`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ConnectionStart {
    /// The connector: `gmail`, `google-calendar`, `google-drive`, `outlook` or `slack`.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 40)))]
    pub connector: String,
    /// The connection's short name, its id's second half (`work` makes `gmail:work`):
    /// lowercase letters, digits and dashes. Left out: `main`, or the next free name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 40))))]
    pub name: Option<String>,
    /// The owner's name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, max = 80))))]
    pub label: Option<String>,
    /// The Spaces it is usable from once signed in; left out: the Personal Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub spaces: Option<Vec<i64>>,
    /// Ask for sending too (Gmail's `gmail.send`, Outlook's `Mail.Send`): every send still asks
    /// the owner first. Left out: read only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub send: Option<bool>,
    /// Outlook only. Read full messages and attachments instead of basic mail properties.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub read_body: Option<bool>,
    /// Outlook only. Calendar permission: `none` (default), `read`, or `write` (includes read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 5))))]
    pub calendar: Option<String>,
    /// Outlook only. Request a refresh token for access after the current token expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub background_sync: Option<bool>,
    /// Ask for write access too (for `google-drive`: requests `drive` alongside `drive.readonly`,
    /// gated by `Ask` / `Never` policies). Left out: read only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub write: Option<bool>,
    /// Optional connector scope (`{"folders": [...]}` or `[...]`), validated before sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub scope: Option<Value>,
    /// The owner's own OAuth client; left out: the server's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub client: Option<OAuthClientCredentials>,
    /// Starter rule preset (`read_only` or `copy_from`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub starter_rules: Option<StarterRulePreset>,
    /// Existing connection ID of the same connector to copy policies from when `starterRules` is `copy_from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 100))))]
    pub copy_rules_from: Option<String>,
    /// Project/channel/space keys to route to this account in `projectDefaults`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 64))))]
    pub projects: Option<Vec<String>>,
}

/// TLS security mode for an `IMAP` or `SMTP` endpoint (plaintext is never offered).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ImapTlsMode {
    /// Implicit TLS from byte 0 (`IMAPS` 993, `SMTPS` 465).
    #[default]
    Implicit,
    /// Explicit TLS upgrade via `STARTTLS` before credentials are sent (`IMAP` 143, `SMTP` 587).
    StartTls,
}

/// An `IMAP` or `SMTP` server host, port and TLS mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ImapEndpointInput {
    /// Hostname (also checked against the TLS certificate).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 255)))]
    pub host: String,
    /// TCP port (`1..=65535`).
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub port: u16,
    /// TLS mode (`implicit` or `start_tls`).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub tls: ImapTlsMode,
}

/// `POST /api/connections/imap`: connect an `IMAP`/`SMTP` mailbox with an app password.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ImapConnectRequest {
    /// Provider preset: `gmail`, `icloud`, `fastmail`, or `custom`.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 20)))]
    pub preset: String,
    /// Login name (normally the full email address).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 320)))]
    pub username: String,
    /// App-specific password (sealed strictly in the vault, never echoed or stored in plaintext).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 512)))]
    pub app_password: String,
    /// Short connection name (`fastmail` makes `imap:fastmail`); defaults to a slug of `username`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 40))))]
    pub name: Option<String>,
    /// Display label in Connections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, max = 80))))]
    pub label: Option<String>,
    /// `IMAP` server endpoint (required when `preset` is `custom`; optional override otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub imap: Option<ImapEndpointInput>,
    /// Optional `SMTP` submission endpoint (optional override for presets, or custom submission host).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub smtp: Option<ImapEndpointInput>,
    /// Whether `SMTP` sending should be configured (defaults to `true` for presets or when `smtp` is set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable_smtp: Option<bool>,
    /// Optional `From` address (defaults to `username`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 320))))]
    pub from_address: Option<String>,
    /// Optional sender display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 120))))]
    pub display_name: Option<String>,
    /// Optional drafts folder name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 120))))]
    pub drafts_folder: Option<String>,
    /// Spaces this mailbox is usable from; left out: Personal Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub spaces: Option<Vec<i64>>,
    /// Folder scope (`{"folders": ["INBOX", ...]}` or `["INBOX", ...]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub scope: Option<Value>,
    /// Starter rule preset (`read_only` or `copy_from`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub starter_rules: Option<StarterRulePreset>,
    /// Existing connection ID of the same connector to copy policies from when `starterRules` is `copy_from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 100))))]
    pub copy_rules_from: Option<String>,
    /// Project/channel/space keys to route to this account in `projectDefaults`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 64))))]
    pub projects: Option<Vec<String>>,
}

impl std::fmt::Debug for ImapConnectRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImapConnectRequest")
            .field("preset", &self.preset)
            .field("username", &self.username)
            .field("app_password", &"[REDACTED]")
            .field("name", &self.name)
            .field("label", &self.label)
            .field("imap", &self.imap)
            .field("smtp", &self.smtp)
            .field("enable_smtp", &self.enable_smtp)
            .field("from_address", &self.from_address)
            .field("display_name", &self.display_name)
            .field("drafts_folder", &self.drafts_folder)
            .field("spaces", &self.spaces)
            .field("scope", &self.scope)
            .field("starter_rules", &self.starter_rules)
            .field("copy_rules_from", &self.copy_rules_from)
            .field("projects", &self.projects)
            .finish()
    }
}

/// `GET /api/connections/oauth/callback`: what the provider sends the owner's browser back with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams, utoipa::ToSchema))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct OAuthCallbackQuery {
    /// The authorization code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The flow's state token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The provider's refusal (`access_denied`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The provider's words for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_description: Option<String>,
}

// ── MCP servers ──

open_enum! {
    /// How an MCP server signs in.
    pub enum McpAuthMode {
        /// MCP authorization: OAuth 2.1 with discovery and dynamic client registration.
        Oauth = "oauth",
        /// A key the owner pastes.
        ApiKey = "api_key",
        /// Nothing.
        None = "none",
    }
}

/// An MCP server to look at or add: a remote `url` (`https` only), or a local `command` run
/// over `stdio`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct McpProbeRequest {
    /// A remote server's Streamable HTTP endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 2048))))]
    pub url: Option<String>,
    /// A local server's command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 512))))]
    pub command: Option<String>,
    /// Its arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "validate", garde(length(max = 64)))]
    pub args: Vec<String>,
    /// Its environment, beyond the few variables every local server gets.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "validate", garde(length(max = 64)))]
    pub env: BTreeMap<String, String>,
}

/// An MCP server's name and version, from its `initialize` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct McpServerInfoView {
    /// Its name.
    pub name: String,
    /// Its version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Its title for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// One tool of an MCP server, and its group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct McpToolView {
    /// Its name.
    pub name: String,
    /// `read`, `change` or `delete`.
    pub group: String,
    /// What it does, as the server says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One group of an MCP server's tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct McpGroupView {
    /// `read`, `change` or `delete`.
    pub id: String,
    /// How many tools it has.
    pub tools: u32,
    /// Its policy until the owner changes it: `allow` for `read`, `ask` for the others.
    pub default_policy: GroupPolicy,
}

/// `POST /api/connections/mcp/probe`'s answer: what the server is and offers. Nothing is saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct McpProbe {
    /// `http` or `stdio`.
    pub transport: String,
    /// Its name and version; left out when it signs in first (`auth` is `oauth` or `api_key`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_info: Option<McpServerInfoView>,
    /// How it signs in.
    pub auth: McpAuthMode,
    /// Its tools, each with its group (none until signed in when it signs in first).
    pub tools: Vec<McpToolView>,
    /// Its groups.
    pub groups: Vec<McpGroupView>,
    /// A `stdio` server is an install: adding it asks the owner (`confirmInstall`).
    #[serde(default)]
    pub install: bool,
}

/// `POST /api/connections/mcp`: add an MCP server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct McpAddRequest {
    /// The server: a `url`, or a `command` with `args` and `env`.
    #[serde(flatten)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub server: McpProbeRequest,
    /// The connection's short name (`linear` makes `mcp:linear`): lowercase letters, digits
    /// and dashes. Left out: made from the server's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 40))))]
    pub name: Option<String>,
    /// The owner's name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, max = 80))))]
    pub label: Option<String>,
    /// The Spaces it is usable from; left out: the Personal Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub spaces: Option<Vec<i64>>,
    /// The key of a server that takes one (sealed in the vault).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 4096))))]
    pub api_key: Option<String>,
    /// The owner's OK to run a local (`stdio`) command: it is an install, so it is never run
    /// without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub confirm_install: Option<bool>,
}

#[cfg(test)]
mod flow_tests {
    use super::*;

    #[test]
    fn a_flow_and_a_probe_are_camel_case() {
        let flow = ConnectionFlow {
            flow_id: "f1".to_owned(),
            connection_id: "gmail:work".to_owned(),
            authorize_url: "https://accounts.example.com/auth".to_owned(),
            state: FlowState::Pending,
            error: None,
            started_at: Timestamp::from("2026-12-16T00:00:00Z".to_owned()),
            expires_at: Timestamp::from("2026-12-16T00:10:00Z".to_owned()),
        };
        let json = serde_json::to_value(&flow).unwrap();
        assert_eq!(json["flowId"], "f1");
        assert_eq!(json["authorizeUrl"], "https://accounts.example.com/auth");
        assert_eq!(json["state"], "pending");

        let add: McpAddRequest = serde_json::from_value(serde_json::json!({
            "url": "https://mcp.example.com/mcp",
            "label": "Tracker",
            "apiKey": "k",
            "confirmInstall": false
        }))
        .unwrap();
        assert_eq!(
            add.server.url.as_deref(),
            Some("https://mcp.example.com/mcp")
        );
        assert_eq!(add.api_key.as_deref(), Some("k"));
        assert_eq!(
            serde_json::to_value(McpAuthMode::ApiKey).unwrap(),
            "api_key"
        );
    }
}
