//! The inbound MCP gateway (ADR 0046 Section 3, item 4): outside AI clients call the
//! assistant's connection tools at `/mcp/external`, each with a revocable grant bound to the
//! Spaces and scopes granted to it, or with an account token whose audience is this
//! resource. Every call goes through the same gate and ledger as the assistant's own.

use serde::{Deserialize, Serialize};

use crate::time::Timestamp;

/// The MCP endpoint outside AI clients call.
pub const MCP_EXTERNAL: &str = "/mcp/external";
/// RFC 9728 protected-resource metadata for the server as a whole.
pub const PROTECTED_RESOURCE: &str = "/.well-known/oauth-protected-resource";
/// RFC 9728 protected-resource metadata for [`MCP_EXTERNAL`] (the path inserted after the
/// well-known prefix, as RFC 9728 Section 3.1 builds it).
pub const PROTECTED_RESOURCE_MCP: &str = "/.well-known/oauth-protected-resource/mcp/external";
/// `GET`: every inbound client's grant; `POST`: a new one. A signed-in device only.
pub const INBOUND_CLIENTS: &str = "/api/connections/inbound";
/// `DELETE`: revoke one grant at once. A signed-in device only.
pub const INBOUND_CLIENT: &str = "/api/connections/inbound/{id}";
/// `GET` / `PUT`: server-wide external memory sharing config (master switch + opted-in Spaces).
/// A signed-in device only.
pub const INBOUND_MEMORY: &str = "/api/connections/inbound/memory";

/// The scope that lists tools and calls the ones that only read.
pub const SCOPE_READ: &str = "mcp:read";
/// The scope that calls every tool the gate lets through.
pub const SCOPE_TOOLS: &str = "mcp:tools";
/// The scope that reads Space-scoped non-sensitive memory over `/mcp/external`.
pub const SCOPE_MEMORY_READ: &str = "memory:read";
/// The scope that writes or forgets Space-scoped memory over `/mcp/external`.
pub const SCOPE_MEMORY_WRITE: &str = "memory:write";
/// Default scopes when a new client grant omits `scopes` (memory scopes stay OFF by default).
pub const DEFAULT_SCOPES: [&str; 2] = [SCOPE_READ, SCOPE_TOOLS];
/// Every scope a grant or token may carry.
pub const SCOPES: [&str; 4] = [
    SCOPE_READ,
    SCOPE_TOOLS,
    SCOPE_MEMORY_READ,
    SCOPE_MEMORY_WRITE,
];

/// The grant `id` ([`INBOUND_CLIENT`]).
#[must_use]
pub fn inbound_client(id: i64) -> String {
    format!("{INBOUND_CLIENTS}/{id}")
}

/// RFC 9728 protected-resource metadata. Its keys are the RFC's own (`snake_case`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProtectedResourceMetadata {
    /// The resource: this server's `/mcp/external` URL. A token's audience must be exactly this.
    pub resource: String,
    /// The authorization servers that issue tokens for it: the account directory's issuer
    /// (none when the server has no account).
    pub authorization_servers: Vec<String>,
    /// How a token is sent: in the `Authorization` header only.
    pub bearer_methods_supported: Vec<String>,
    /// The scopes it takes.
    pub scopes_supported: Vec<String>,
    /// Its name, for a consent screen.
    pub resource_name: String,
}

/// One outside AI client's grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InboundClientView {
    /// Its id (for `DELETE`).
    pub id: i64,
    /// The owner's name for it.
    pub name: String,
    /// Its public id, as the action ledger's `inboundClient` names it.
    pub client_id: String,
    /// The Spaces it may act in.
    pub spaces: Vec<i64>,
    /// What it may do (`mcp:read`, `mcp:tools`, `memory:read`, `memory:write`).
    pub scopes: Vec<String>,
    /// When it was made.
    pub created_at: Timestamp,
    /// When it last called.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<Timestamp>,
    /// When the owner revoked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<Timestamp>,
    /// It may still call (not revoked).
    pub active: bool,
}

/// `GET /api/connections/inbound`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InboundClientsPage {
    /// Every grant, revoked ones too, oldest first.
    pub clients: Vec<InboundClientView>,
    /// The URL the clients call (`/mcp/external` on this server).
    pub resource: String,
}

/// `POST /api/connections/inbound`: a new grant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct InboundClientCreate {
    /// The owner's name for the client ("Desk assistant"), 1 to 80 characters.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, min = 1, max = 80))
    )]
    pub name: String,
    /// The Spaces it may act in, at least one.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 64)))]
    pub spaces: Vec<i64>,
    /// What it may do; left out: `mcp:read` and `mcp:tools` (memory scopes stay off by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 4))))]
    pub scopes: Option<Vec<String>>,
}

/// `GET` / `PUT /api/connections/inbound/memory`: server-wide external memory sharing config.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct InboundMemoryConfig {
    /// Master switch for sharing memory over `/mcp/external` (strictly `false` by default).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub external_memory_enabled: bool,
    /// Spaces explicitly opted in for external memory sharing (strictly empty by default).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(length(max = 64)))]
    pub allowed_spaces: Vec<i64>,
}

/// `POST /api/connections/inbound` → `201`: the grant and its bearer token, shown this once
/// (the server keeps only its SHA-256).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InboundClientCreated {
    /// The grant.
    pub client: InboundClientView,
    /// Its bearer token, for `Authorization: Bearer <token>` at `resource`.
    pub token: String,
    /// The URL the client calls.
    pub resource: String,
}
