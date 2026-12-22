//! Scopes (ADR 0045): a room as a Channel (`#` public or `🔒` private), a Thread or a Task, with
//! its Space, its Agents and their modes, whether the person starred it, and the people from
//! outside its Space let into it. Every field these add to a room's line is optional, so an
//! older app reads a Channel as a room.

use serde::{Deserialize, Serialize};

use crate::ids::{RoomId, TaskId};
use crate::time::Timestamp;

/// One Agent in a Scope's roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScopeAgent {
    /// The Agent's id (`main` for the owner's assistant).
    pub agent: String,
    /// Its name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// When it answers: `active`, `listen` or `mention`.
    pub mode: String,
    /// Its session: `per_channel`, or `per_agent` (one across the Space's public Channels).
    pub lane_policy: String,
    /// `member`, or `thread_guest` (in this one Thread or Task only).
    pub role: String,
    /// The Agent's owning Space id when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_space: Option<i64>,
    /// The Agent's principal classification when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_kind: Option<crate::agents::AgentPrincipalKind>,
}

/// A person from outside a Space, let into one of its Scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalConnection {
    /// Its id.
    pub id: i64,
    /// The Scope they are in.
    pub room: RoomId,
    /// How to reach them.
    pub address: String,
    /// Their name, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `member` (of a Channel) or `thread_guest` (of one Thread or Task).
    pub role: String,
    /// When they were let in.
    pub created_at: Timestamp,
}

/// A room as a Scope (`GET /api/rooms/{id}/scope`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScopeView {
    /// The room.
    pub room: RoomId,
    /// Its name.
    pub name: String,
    /// Its Space (`1`: the Personal Space).
    pub space: i64,
    /// `public` (`#`) or `private` (`🔒`).
    pub visibility: String,
    /// `ongoing` (a Channel), `direct` (a private 1:1 Agent DM), or `bounded` (a Thread or a Task).
    pub kind: String,
    /// The task whose Scope it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    /// Its parent room (a Channel's is Main in storage; a Thread's or Task's is its Scope).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<RoomId>,
    /// Whether the person starred it.
    pub starred: bool,
    /// Its Agents and their modes.
    pub agents: Vec<ScopeAgent>,
    /// The people from outside its Space let into it.
    pub external_connections: Vec<ExternalConnection>,
}

/// One Agent to put in a roster, with its mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RosterAgent {
    /// The Agent's id.
    pub agent: String,
    /// `active`, `listen` or `mention`; `active` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// `per_channel` or `per_agent`; `per_channel` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_policy: Option<String>,
    /// `member` (default) or `thread_guest` (for bounded Threads and Tasks only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// `POST /api/channels`: a new Channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NewChannel {
    /// Its name.
    pub name: String,
    /// Owning Space id; `1` (Personal Space) when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
    /// `public` or `private`; private when left out (the Personal Space's default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    /// The Agents to put in it, each with its mode; the owner's assistant (`active`) when
    /// left out.
    #[serde(default)]
    pub agents: Vec<RosterAgent>,
}

/// `PUT /api/rooms/{id}/agents`: the whole roster, replacing the one there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RosterChange {
    /// The Agents, each with its mode.
    pub agents: Vec<RosterAgent>,
    /// `public` or `private`, to change the Channel's too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
}

/// `POST /api/rooms/{id}/external`: let someone from outside the Space in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NewExternalConnection {
    /// How to reach them (an address or a handle).
    pub address: String,
    /// Their name, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `thread_guest` (the default, for a Thread or a Task) or `member` (of a Channel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// `POST /api/rooms/{id}/guests`: invite an Agent into a bounded Thread or Task as an isolated
/// `thread_guest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NewThreadGuest {
    /// The Agent's id.
    pub agent: String,
    /// `active`, `listen` or `mention`; `mention` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}
