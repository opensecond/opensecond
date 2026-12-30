//! Narrow core port used by `opensecond-plugin-connections` (`browse`, `gdrive`, `imap`,
//! `calendar`, and the 7 `gdrive_*` MCP tools) without depending on server internals.

use std::fmt;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::connections::{
    ConnectionDiscovery, ConnectionView, GroupPolicy, StarterRulePreset,
};
use opensecond_connector_core::SecretStore;
use opensecond_connector_imap::MailTransport;
use opensecond_core::task::TaskId;
use opensecond_core::{RoomId, SpaceId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Resolved starter rule policies plus whether the copied source had project defaults.
pub type StarterPolicies = (Vec<(String, GroupPolicy)>, bool);

/// API endpoint URLs needed by the `SaaS` connectors in this plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortEndpoints {
    /// Google Calendar API base URL.
    pub calendar_api: String,
    /// Google Drive metadata API base URL.
    pub drive_api: String,
    /// Google Drive media upload API base URL.
    pub drive_upload_api: String,
    /// Microsoft Graph API base URL.
    pub graph_api: String,
}

/// Stored connector record mirrored across the plugin/core boundary.
#[derive(Clone, Debug, Default)]
pub struct PortStoredConnector {
    /// Canonical connection id (`imap:work`, `google-drive:personal`).
    pub id: String,
    /// Connector slug (`imap`, `google-drive`, `google-calendar`, `outlook`).
    pub connector: String,
    /// Account identifier (email or username), if known.
    pub account: Option<String>,
    /// Owner-facing label.
    pub label: Option<String>,
    /// Connector JSON configuration payload.
    pub config: String,
    /// Auth status string (`connected`, `expired`, `needs_setup`).
    pub auth: String,
    /// Hash of the last discovered tool list, if any.
    pub tools_hash: Option<String>,
    /// Serialized tool groups map, if any.
    pub tool_groups: Option<String>,
    /// Last successful check timestamp.
    pub last_ok_at: Option<Timestamp>,
    /// Consecutive failure count.
    pub failures: u32,
    /// Last error message, if any.
    pub last_error: Option<String>,
    /// When the record was created.
    pub created_at: Option<Timestamp>,
}

/// Stored per-connection lifecycle/scope record mirrored across the boundary.
#[derive(Clone, Debug, Default)]
pub struct PortStoredConnectionState {
    /// Canonical connection id.
    pub connection_id: String,
    /// Label override.
    pub label: Option<String>,
    /// When paused, if paused.
    pub paused_at: Option<Timestamp>,
    /// Who paused it, if paused.
    pub paused_by: Option<String>,
    /// Snoozed-until timestamp, if snoozed.
    pub snoozed_until: Option<Timestamp>,
    /// Serialized scope JSON, if configured.
    pub scope: Option<String>,
}

/// Stored connector request row mirrored across the boundary.
#[derive(Clone, Debug)]
pub struct PortConnectorRequest {
    /// Row id.
    pub id: i64,
    /// Requested app or server name.
    pub name: String,
    /// Optional URL.
    pub url: Option<String>,
    /// Optional owner notes.
    pub notes: Option<String>,
    /// Optional catalog category id.
    pub category: Option<String>,
    /// Request status string.
    pub status: String,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
}

/// New connector request input mirrored across the boundary.
#[derive(Clone, Debug)]
pub struct PortNewConnectorRequest {
    /// Requested app or server name.
    pub name: String,
    /// Optional URL.
    pub url: Option<String>,
    /// Optional owner notes.
    pub notes: Option<String>,
    /// Optional catalog category id.
    pub category: Option<String>,
}

/// Storage error returned by [`ConnectionsCorePort`].
#[derive(Clone, Debug, thiserror::Error)]
#[error("{0}")]
pub struct PortStorageError(pub String);

/// Domain error returned by [`ConnectionsCorePort`] and plugin handlers.
#[derive(Clone, Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PortError {
    /// No such connection or request.
    #[error("No such connection.")]
    NotFound,
    /// Invalid request parameter or configuration.
    #[error("{0}")]
    Invalid(String),
    /// Fixed-core policy violation.
    #[error("{0}")]
    FixedCore(String),
    /// Unknown action group or policy.
    #[error("{0}")]
    UnknownGroup(String),
    /// Conflict with current state.
    #[error("{0}")]
    Conflict(String),
    /// Unsafe or disallowed target.
    #[error("{0}")]
    Refused(String),
    /// Requires explicit owner confirmation.
    #[error("{0}")]
    NeedsOk(String),
    /// Upstream provider error.
    #[error("{0}")]
    Upstream(String),
    /// Vault or secret store failure.
    #[error("{0}")]
    Store(String),
    /// Persistence error.
    #[error("database error")]
    Database(#[from] PortStorageError),
}

/// Subset of `stored.config` JSON read/written by the `SaaS` connectors in this plugin.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ImapStoredConfig {
    /// Preset name (`gmail`, `icloud`, `fastmail`, `custom`).
    pub preset: String,
    /// IMAP endpoint.
    pub imap: opensecond_connector_imap::ServerEndpoint,
    /// Optional SMTP endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp: Option<opensecond_connector_imap::ServerEndpoint>,
    /// Login username.
    pub username: String,
    /// Optional `From` address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_address: Option<String>,
    /// Optional sender display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Optional drafts folder name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafts_folder: Option<String>,
}

/// Helper for reading/writing `SaaS` connector fields inside `PortStoredConnector::config`
/// without discarding unknown keys owned by Core `ConnectorConfig`.
pub(crate) fn config_object(raw: &str) -> Map<String, Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

/// Reads the cached `discovery` summary from a connector config JSON string.
pub(crate) fn config_discovery(raw: &str) -> Option<ConnectionDiscovery> {
    let map = config_object(raw);
    map.get("discovery")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
}

/// Reads the `send` (or write) scope boolean from a connector config JSON string.
pub(crate) fn config_send(raw: &str) -> bool {
    config_object(raw)
        .get("send")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Reads the stored `imap` configuration block from a connector config JSON string.
pub(crate) fn config_imap(raw: &str) -> Option<ImapStoredConfig> {
    config_object(raw)
        .get("imap")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
}

/// Updates the `imap` and `discovery` fields of a connector config JSON string while
/// preserving all other keys.
pub(crate) fn update_imap_config(
    raw: &str,
    imap: ImapStoredConfig,
    discovery: ConnectionDiscovery,
) -> String {
    let mut map = config_object(raw);
    if let Ok(val) = serde_json::to_value(imap) {
        map.insert("imap".to_owned(), val);
    }
    if let Ok(val) = serde_json::to_value(discovery) {
        map.insert("discovery".to_owned(), val);
    }
    Value::Object(map).to_string()
}

/// Converts a connector library [`opensecond_connector_core::DiscoverySummary`] to the API view.
pub(crate) fn discovery_to_api(
    summary: opensecond_connector_core::DiscoverySummary,
) -> ConnectionDiscovery {
    ConnectionDiscovery {
        summary: summary.summary,
        counts: summary.counts,
        items: summary
            .items
            .into_iter()
            .map(|item| opensecond_api::connections::DiscoveredResourceView {
                kind: item.kind,
                id: item.external_id,
                title: item.title,
                description: item.description,
                metadata: item.metadata,
            })
            .collect(),
    }
}

/// Kebab-case short connection name (lowercase ASCII letters, digits, dashes; max 40 chars).
#[must_use]
pub(crate) fn short_name(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut dash = true;
    for c in raw.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    (!out.is_empty()).then_some(out)
}

/// Slim Core interface bound onto [`crate::ConnectionsPlugin`] by the host server.
pub trait ConnectionsCorePort: Send + Sync + fmt::Debug + 'static {
    /// Current clock instant.
    fn now(&self) -> Timestamp;

    /// Generates a short random idempotency key suffix.
    fn next_idempotency_suffix(&self) -> String;

    /// Provider API base URLs.
    fn endpoints(&self) -> PortEndpoints;

    /// Optional custom mail transport override (used in offline tests).
    fn mail_transport(&self) -> Option<Arc<dyn MailTransport>>;

    /// Secret store backed by the Core OAuth broker and encrypted vault.
    fn token_secrets(&self) -> Arc<dyn SecretStore>;

    /// Seals a secret into the encrypted vault under `(connection_id, key)`.
    fn vault_put<'a>(
        &'a self,
        id: &'a str,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// Updates a connector's auth state and error text in Core.
    fn mark_auth<'a>(
        &'a self,
        stored: &'a PortStoredConnector,
        state: &'a str,
        error: Option<String>,
    ) -> BoxFuture<'a, ()>;

    /// Reads one stored connector by id.
    fn connector_get<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<PortStoredConnector>, PortStorageError>>;

    /// Lists all stored connectors.
    fn connector_list(&self) -> BoxFuture<'_, Result<Vec<PortStoredConnector>, PortStorageError>>;

    /// Upserts a stored connector.
    fn connector_put<'a>(
        &'a self,
        stored: &'a PortStoredConnector,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), PortStorageError>>;

    /// Reads a connection's lifecycle/scope state row.
    fn state<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<PortStoredConnectionState>, PortStorageError>>;

    /// Persists a connection's lifecycle/scope state row.
    fn put_state<'a>(
        &'a self,
        state: &'a PortStoredConnectionState,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), PortStorageError>>;

    /// Returns the `ReBAC` object key for a connection id, if valid.
    fn object_id_for(&self, id: &str) -> Option<String>;

    /// Replaces the Space bindings for a `ReBAC` object id.
    fn set_bindings<'a>(
        &'a self,
        object_id: &'a str,
        spaces: &'a [SpaceId],
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), PortStorageError>>;

    /// Reports whether `connection_id` is usable from `space`.
    fn usable<'a>(
        &'a self,
        connection_id: &'a str,
        space: SpaceId,
    ) -> BoxFuture<'a, Result<bool, String>>;

    /// Resolves the caller's Space from room, worker task, or inbound gateway space.
    fn caller_space(
        &self,
        room: RoomId,
        worker: Option<TaskId>,
        inbound_space: Option<SpaceId>,
    ) -> BoxFuture<'_, SpaceId>;

    /// Resolves optional Space ids into validated [`SpaceId`]s.
    fn spaces_named<'a>(
        &'a self,
        names: Option<&'a Vec<i64>>,
    ) -> BoxFuture<'a, Result<Option<Vec<SpaceId>>, PortError>>;

    /// Returns whichever of `ids` are not valid Spaces.
    fn unknown_spaces<'a>(
        &'a self,
        ids: &'a [i64],
    ) -> BoxFuture<'a, Result<Vec<i64>, PortStorageError>>;

    /// Lists room names belonging to `space`.
    fn room_names_in(&self, space: SpaceId)
    -> BoxFuture<'_, Result<Vec<String>, PortStorageError>>;

    /// Reads `(connection_id, decision)` ledger entries in `space` since `since`.
    fn decisions_in_space<'a>(
        &'a self,
        space: &'a str,
        since: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<(String, String)>, PortStorageError>>;

    /// Lists owner connector requests, newest first.
    fn request_list(&self) -> BoxFuture<'_, Result<Vec<PortConnectorRequest>, PortStorageError>>;

    /// Persists a new owner connector request.
    fn request_create<'a>(
        &'a self,
        new: &'a PortNewConnectorRequest,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<PortConnectorRequest, PortStorageError>>;

    /// Deletes a connector request by id; returns `false` if not found.
    fn request_delete(&self, id: i64) -> BoxFuture<'_, Result<bool, PortStorageError>>;

    /// Lists composite connection views across Core.
    fn views(&self) -> BoxFuture<'_, Result<Vec<ConnectionView>, PortError>>;

    /// Fetches one composite connection view without impact details.
    fn get_view<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<ConnectionView, PortError>>;

    /// Fetches one composite connection view including impact details.
    fn detail<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<ConnectionView, PortError>>;

    /// Validates starter rule presets and `copy_rules_from` for a new connection.
    fn resolve_starter_policies<'a>(
        &'a self,
        connector: &'a str,
        starter_rules: Option<StarterRulePreset>,
        copy_from: Option<&'a str>,
    ) -> BoxFuture<'a, Result<StarterPolicies, PortError>>;

    /// Applies starter rule policies and optional project defaults to a newly created connection.
    fn apply_starter_rules_and_projects<'a>(
        &'a self,
        connector: &'a str,
        id: &'a str,
        starter_rules: Option<StarterRulePreset>,
        copied: &'a [(String, GroupPolicy)],
        projects: Option<&'a [String]>,
    ) -> BoxFuture<'a, Result<(), PortError>>;

    /// Broadcasts a `connection.changed` event on Core's SSE stream.
    fn emit_connection_changed(&self, view: ConnectionView);

    /// Triggers a Core connection lifecycle reconciliation pass.
    fn reconcile(&self) -> BoxFuture<'_, Result<(), PortError>>;

    /// Notifies the onboarding state evaluator that connections changed.
    fn notify_onboarding_changed(&self) -> BoxFuture<'_, ()>;
}
