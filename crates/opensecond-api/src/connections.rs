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

/// A `connection.changed` or `connection.removed` event on `GET /api/connections/events`.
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
/// one): `gmail`, `google-calendar`, `outlook` or `slack`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ConnectionStart {
    /// The connector: `gmail`, `google-calendar`, `outlook` or `slack`.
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
    /// The owner's own OAuth client; left out: the server's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub client: Option<OAuthClientCredentials>,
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
