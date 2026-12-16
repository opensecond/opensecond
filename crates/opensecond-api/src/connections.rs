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
    /// It as it is now; left out when it was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<ConnectionView>,
}
