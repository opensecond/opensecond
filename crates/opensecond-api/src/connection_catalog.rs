//! Browse (ADR 0046 Server PR 4): every app, MCP server, AI account and device the owner can
//! connect, by category and by what they want done, with its live status in a Space;
//! requested connectors ("Requested by you"); and the connectors suggested for a Space,
//! ranked from its action ledger, with "Try asking" prompts for what is connected there.

use serde::{Deserialize, Serialize};

use crate::connections::GroupPolicy;
use crate::time::Timestamp;

/// `GET`: the Browse catalog ([`CatalogPage`]). A signed-in device only.
pub const CATALOG: &str = "/api/connections/catalog";
/// `GET`: the owner's requests ([`ConnectorRequestsPage`]); `POST`: a new one
/// ([`ConnectorRequestWrite`] → [`ConnectorRequestView`]). A signed-in device only.
pub const REQUESTS: &str = "/api/connections/requests";
/// `DELETE`: withdraw one request. A signed-in device only.
pub const REQUEST: &str = "/api/connections/requests/{id}";
/// `GET`: the suggestions for a Space ([`SuggestionsPage`]). A signed-in device only.
pub const SUGGESTIONS: &str = "/api/connections/suggestions";

/// Every catalog category, in the order Browse shows them.
pub const CATEGORIES: [&str; 8] = [
    "mail_calendar",
    "messaging",
    "code_dev",
    "docs_storage",
    "analytics_ops",
    "ai_models",
    "devices",
    "mcp",
];

/// The request `id` ([`REQUEST`]).
#[must_use]
pub fn request(id: i64) -> String {
    format!("{REQUESTS}/{id}")
}

/// `GET /api/connections/catalog` filters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams, utoipa::ToSchema))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct CatalogQuery {
    /// Only this category (one of [`CATEGORIES`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Search text or intent: every word must match the entry's title,
    /// description, tags, capabilities, action groups or "Try asking" prompts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    /// The Space whose connections the status is read in; left out: the Personal Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<i64>,
}

/// One action group an entry brings, with the policy it starts at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CatalogGroup {
    /// Its id (`read`, `send`).
    pub id: String,
    /// What the owner reads.
    pub label: String,
    /// The policy it starts at.
    pub default_policy: GroupPolicy,
    /// A fixed-core effect (sending as the owner, paying): never `allow`.
    #[serde(default)]
    pub fixed_core: bool,
}

/// One thing the owner can connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CatalogEntry {
    /// Its id (`gmail`, `linear`, `claude`).
    pub id: String,
    /// Its name.
    pub title: String,
    /// What it does, in a sentence.
    pub description: String,
    /// What its connections are: `app`, `mcp`, `ai` or `device`.
    pub kind: String,
    /// Its category (one of [`CATEGORIES`]).
    pub category: String,
    /// Where the entry comes from: `library` (a connector's manifest), `curated` (a
    /// well-known remote MCP server) or `builtin` (AI accounts and devices).
    pub source: String,
    /// A remote MCP server's endpoint, for adding it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// How it signs in: `oauth`, `api_key`, `none` or `local_handoff`.
    pub auth_modes: Vec<String>,
    /// What it can do: `read`, `watch`, `act`.
    pub capabilities: Vec<String>,
    /// Its action groups, with the policies they start at.
    pub action_groups: Vec<CatalogGroup>,
    /// Words it is found by.
    pub tags: Vec<String>,
    /// "Try asking" prompts for once it is connected.
    pub starter_prompts: Vec<String>,
    /// It has a connection usable from the Space.
    pub connected: bool,
    /// Those connections' ids.
    pub connection_ids: Vec<String>,
}

/// One category, with how many entries it holds under the query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CatalogCategory {
    /// Its id.
    pub id: String,
    /// Its name.
    pub label: String,
    /// The entries in it that match `q` (whatever `category` says).
    pub count: u32,
}

/// `GET /api/connections/catalog`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CatalogPage {
    /// The Space the status is read in.
    pub space: i64,
    /// Every category.
    pub categories: Vec<CatalogCategory>,
    /// The entries that match, best match first for a query, else in catalog order.
    pub entries: Vec<CatalogEntry>,
}

/// `POST /api/connections/requests`: a requested app or MCP server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ConnectorRequestWrite {
    /// What it is called, 1 to 80 characters.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, min = 1, max = 80))
    )]
    pub name: String,
    /// Where it lives: an `https://` address, up to 500 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::https_url_opt)))]
    pub url: Option<String>,
    /// Intended use or details, up to 1000 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, max = 1000))))]
    pub notes: Option<String>,
    /// The category it would go in (one of [`CATEGORIES`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::catalog_category_opt))
    )]
    pub category: Option<String>,
}

/// One request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectorRequestView {
    /// Its id (for `DELETE`).
    pub id: i64,
    /// What it is called.
    pub name: String,
    /// Where it lives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Intended use or details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// The category it would go in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// `requested`, `planned`, `available` or `declined`.
    pub status: String,
    /// When it was asked for.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
}

/// `GET /api/connections/requests`: "Requested by you".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectorRequestsPage {
    /// Every request, newest first.
    pub requests: Vec<ConnectorRequestView>,
}

/// `GET /api/connections/suggestions` filters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams, utoipa::ToSchema))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct SuggestionsQuery {
    /// The Space to suggest for; left out: the Personal Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<i64>,
}

/// One connector suggested for a Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SuggestedConnector {
    /// The catalog entry.
    pub entry: CatalogEntry,
    /// Why it is suggested, in plain words.
    pub reason: String,
    /// Its rank's score: higher first; equal scores go in catalog order.
    pub score: u32,
}

/// One "Try asking" prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StarterPrompt {
    /// What to ask.
    pub prompt: String,
    /// The catalog entry it uses.
    pub connector: String,
    /// The connection in the Space it goes through.
    pub connection_id: String,
}

/// `GET /api/connections/suggestions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SuggestionsPage {
    /// The Space.
    pub space: i64,
    /// Catalog entries not connected in the Space, best first.
    pub recommended_connectors: Vec<SuggestedConnector>,
    /// "Try asking" prompts for the connections usable from the Space.
    pub starter_prompts: Vec<StarterPrompt>,
}
