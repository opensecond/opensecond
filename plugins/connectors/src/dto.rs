//! Typed DTOs for `/api/plugins/jisr/*` `OpenAPI` routes and MCP tools (`ADR 0043`).

use std::collections::BTreeMap;

use garde::Validate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

/// Persistence mode for Jisr SQLite cursor, dedupe, lease, health, and event tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JisrStorageMode {
    /// Ephemeral in-memory SQLite store (default on fresh installs).
    #[default]
    InMemory,
    /// Durable WAL-mode SQLite database on disk for cursor resume across restarts.
    File,
}

/// Persisted configuration for `JisrPlugin` (stores env var names and paths only, never secrets).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrConfigView {
    /// Master enablement toggle (`false` by default on fresh installs for fail-open boot).
    pub enabled: bool,
    /// Whether the hybrid background fallback poller runs when `enabled == true`.
    pub background_polling: bool,
    /// Opt-in flag enabling bounded `before_turn_context` injection from recent ingested signals.
    pub inject_turn_context: bool,
    /// Base background poll interval in seconds (`5..=86400`).
    pub poll_interval_secs: u64,
    /// Extended idle poll interval in seconds (`5..=86400`).
    pub idle_poll_interval_secs: u64,
    /// Maximum tokens injected into `before_turn_context` (`32..=2048`).
    pub max_context_tokens: usize,
    /// Optional SQLite database path for durable Jisr SQLite cursor/event persistence.
    #[serde(default)]
    pub sqlite_path: Option<String>,
}

/// Partial update request for `POST /api/plugins/jisr/config`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct JisrConfigUpdateRequest {
    /// Enable or disable inbound connector ingestion and webhook processing.
    #[garde(skip)]
    pub enabled: Option<bool>,
    /// Enable or disable the background hybrid poller.
    #[garde(skip)]
    pub background_polling: Option<bool>,
    /// Enable or disable bounded turn-context injection from recent ingested events.
    #[garde(skip)]
    pub inject_turn_context: Option<bool>,
    /// Base poll interval in seconds (`5..=86400`).
    #[garde(range(min = 5, max = 86_400))]
    pub poll_interval_secs: Option<u64>,
    /// Idle poll interval in seconds (`5..=86400`).
    #[garde(range(min = 5, max = 86_400))]
    pub idle_poll_interval_secs: Option<u64>,
    /// Maximum `before_turn_context` token contribution (`32..=2048`).
    #[garde(range(min = 32, max = 2_048))]
    pub max_context_tokens: Option<usize>,
    /// Optional SQLite file path for durable cursor resume (empty string resets to in-memory).
    #[garde(length(max = 1_024))]
    pub sqlite_path: Option<String>,
}

/// Summary of configured connector counts returned inside [`JisrStatusResponse`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrConnectorSummaryView {
    /// Total configured connections.
    pub configured_count: usize,
    /// Connections currently marked enabled.
    pub enabled_count: usize,
    /// Connections currently reporting healthy (`status == "ok"`).
    pub healthy_count: usize,
    /// Connections reporting degraded/warning (`status == "warn"`).
    pub warn_count: usize,
    /// Connections reporting down (`status == "down"`).
    pub down_count: usize,
}

/// Cumulative runtime telemetry counters for `JisrPlugin`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrTelemetryView {
    /// Total fresh canonical events persisted to the event sink.
    pub events_ingested: u64,
    /// Total duplicate signal deliveries suppressed before persisting.
    pub events_deduped: u64,
    /// Total manual or scheduled sync turns completed.
    pub sync_runs: u64,
    /// Total sync turns that encountered an upstream error or deferral.
    pub sync_failures: u64,
    /// Total authenticated webhook deliveries accepted.
    pub webhooks_received: u64,
    /// Total webhook calls rejected due to missing/invalid `X-Hub-Signature-256`.
    pub webhooks_rejected: u64,
    /// Total authenticated webhooks ignored (e.g., `"ping"` or unsupported events).
    pub webhooks_ignored: u64,
}

/// Non-sensitive operational status returned by `GET /api/plugins/jisr/status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrStatusResponse {
    /// Canonical plugin identifier (`"jisr"`).
    pub plugin_id: String,
    /// Strict inbound-only invariant (`true`: zero outbound `ActionConnector` writes).
    pub inbound_only: bool,
    /// Supported upstream connector IDs (currently `["github"]`).
    pub available_connectors: Vec<String>,
    /// Active storage backend mode (`in_memory` or `file`).
    pub storage_mode: JisrStorageMode,
    /// Whether the hybrid background poller loop is currently active.
    pub poller_active: bool,
    /// Persisted plugin configuration.
    pub config: JisrConfigView,
    /// Aggregate connector health counts.
    pub connectors: JisrConnectorSummaryView,
    /// Cumulative runtime counters.
    pub telemetry: JisrTelemetryView,
    /// Total canonical events persisted in Jisr SQLite.
    pub stored_events_count: usize,
}

/// Capability flags advertised by an underlying `opensecond-connector-core` connector manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrCapabilitiesView {
    /// Supports incremental pull ingestion (`read`).
    pub read: bool,
    /// Supports real-time push hints or webhooks (`watch`).
    pub watch: bool,
    /// Always `false`: inbound-only enforcement prohibits outbound actions.
    pub act: bool,
}

/// Public connector manifest metadata surfaced alongside connection status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrConnectorManifestView {
    /// Connector family identifier (e.g., `"github"`).
    pub id: String,
    /// Display name.
    pub display_name: String,
    /// Concise connector summary.
    pub description: String,
    /// Declared capability flags (`act` is always `false`).
    pub capabilities: JisrCapabilitiesView,
}

/// Per-connection operational health tracked in Jisr SQLite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JisrHealthBand {
    /// Healthy and ready for sync.
    Ok,
    /// Temporary error or rate limit; scheduled retry backoff active.
    Warn,
    /// Auth expired or fatal error; awaiting operator intervention.
    Down,
    /// Disabled by configuration.
    Off,
}

/// Health snapshot for a configured connector instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrConnectionHealthView {
    /// Coarse health status (`ok`, `warn`, `down`, `off`).
    pub status: JisrHealthBand,
    /// Most recent sanitized diagnostic message, if any.
    #[serde(default)]
    pub last_error: Option<String>,
    /// RFC 3339 timestamp of the last successful sync, if any.
    #[serde(default)]
    pub last_synced_at_utc: Option<String>,
    /// Consecutive sync failures since last success.
    pub consecutive_failures: u32,
    /// Earliest RFC 3339 retry timestamp during backoff/`429` deferral, if any.
    #[serde(default)]
    pub next_retry_at_utc: Option<String>,
}

/// Non-sensitive summary of a persisted connector cursor checkpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrCursorSummaryView {
    /// `true` when at least one cursor checkpoint is saved in Jisr SQLite.
    pub has_cursor: bool,
    /// RFC 3339 timestamp when the cursor last advanced, if present.
    #[serde(default)]
    pub updated_at_utc: Option<String>,
    /// Number of tracked upstream streams (e.g. repository issues/pulls/comments/notifications).
    pub tracked_streams: usize,
    /// Earliest rate-limit reset RFC 3339 timestamp persisted on the cursor, if any.
    #[serde(default)]
    pub rate_limit_reset_utc: Option<String>,
}

/// Non-sensitive configuration and live state view for a single GitHub connector instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors Jisr GitHubTargetConfig stream flags cleanly in one configuration view"
)]
pub struct JisrConnectionView {
    /// Stable unique identifier (`1..=64` URL-safe identifier).
    pub connection_id: String,
    /// Connector type identifier (`"github"`).
    pub connector_id: String,
    /// Whether this connection participates in polling and webhook ingestion.
    pub enabled: bool,
    /// GitHub REST API v3 base URL (`https://...` or loopback `http://...`).
    pub api_base_url: String,
    /// Configured `owner/name` repository slugs.
    pub repos: Vec<String>,
    /// Whether `/repos/{owner}/{repo}/issues` polling is enabled.
    pub poll_issues: bool,
    /// Whether `/repos/{owner}/{repo}/pulls` polling is enabled.
    pub poll_pulls: bool,
    /// Whether `/repos/{owner}/{repo}/issues/comments` polling is enabled.
    pub poll_issue_comments: bool,
    /// Whether `/notifications` polling is enabled.
    pub poll_notifications: bool,
    /// Whether `/notifications` includes already-read items.
    pub notifications_include_read: bool,
    /// GitHub REST `per_page` page size (`1..=100`).
    pub per_page: u8,
    /// Environment variable name holding the read-only API token (never the secret value).
    pub token_env: String,
    /// Environment variable name holding the HMAC-SHA256 webhook secret (never the secret value).
    pub webhook_secret_env: String,
    /// Whether unauthenticated public polling is allowed when no token is configured.
    pub allow_unauthenticated: bool,
    /// Proactive `X-RateLimit-Remaining` threshold below which pulls defer until reset.
    pub rate_limit_floor: u32,
    /// Whether an API token is currently present at runtime (never reveals the value).
    pub token_configured: bool,
    /// Whether a webhook secret is currently present at runtime (never reveals the value).
    pub webhook_secret_configured: bool,
    /// Relative webhook receiver endpoint path (`/api/plugins/jisr/webhooks/github/{connectionId}`).
    pub webhook_path: String,
    /// Latest connection health snapshot.
    pub health: JisrConnectionHealthView,
    /// Latest durable cursor checkpoint summary.
    pub cursor: JisrCursorSummaryView,
    /// Total canonical events persisted for this connection.
    pub stored_events_count: usize,
}

/// Response returned by `GET /api/plugins/jisr/connectors`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrConnectorsResponse {
    /// Available built-in connector manifests (`act` always `false`).
    pub manifests: Vec<JisrConnectorManifestView>,
    /// Configured connector instances and their current status.
    pub connections: Vec<JisrConnectionView>,
}

/// Create or update request for `POST /api/plugins/jisr/connectors` (GitHub inbound bridge).
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct JisrUpsertConnectionRequest {
    /// Stable connection identifier (`[A-Za-z0-9][A-Za-z0-9._-]*`).
    #[garde(length(min = 1, max = 64))]
    pub connection_id: String,
    /// Connector family (`"github"`). Defaults to `"github"` when omitted.
    #[garde(length(min = 1, max = 32))]
    pub connector_id: Option<String>,
    /// Administrative enablement flag (defaults to `true`).
    #[garde(skip)]
    pub enabled: Option<bool>,
    /// GitHub REST API base URL (`https://api.github.com` or loopback `http://` for tests).
    #[garde(length(min = 1, max = 512))]
    pub api_base_url: Option<String>,
    /// List of `owner/name` repository slugs to poll.
    #[garde(skip)]
    pub repos: Vec<String>,
    /// Poll `/repos/{owner}/{repo}/issues` (defaults to `true`).
    #[garde(skip)]
    pub poll_issues: Option<bool>,
    /// Poll `/repos/{owner}/{repo}/pulls` (defaults to `true`).
    #[garde(skip)]
    pub poll_pulls: Option<bool>,
    /// Poll `/repos/{owner}/{repo}/issues/comments` (defaults to `true`).
    #[garde(skip)]
    pub poll_issue_comments: Option<bool>,
    /// Poll `/notifications` (defaults to `false`).
    #[garde(skip)]
    pub poll_notifications: Option<bool>,
    /// Include read notifications (`all=true`, defaults to `false`).
    #[garde(skip)]
    pub notifications_include_read: Option<bool>,
    /// GitHub REST `per_page` (`1..=100`, defaults to `50`).
    #[garde(range(min = 1, max = 100))]
    pub per_page: Option<u8>,
    /// Environment variable name holding the read-only API token.
    #[garde(length(min = 1, max = 128))]
    pub token_env: Option<String>,
    /// Environment variable name holding the `X-Hub-Signature-256` webhook secret.
    #[garde(length(min = 1, max = 128))]
    pub webhook_secret_env: Option<String>,
    /// Permit unauthenticated REST pulls on public endpoints (defaults to `false`).
    #[garde(skip)]
    pub allow_unauthenticated: Option<bool>,
    /// Proactive rate-limit floor (`X-RateLimit-Remaining`, defaults to `0`).
    #[garde(skip)]
    pub rate_limit_floor: Option<u32>,
}

/// Response returned by `DELETE /api/plugins/jisr/connectors/{connection_id}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrDeleteConnectionResponse {
    /// Deleted connection identifier.
    pub connection_id: String,
    /// `true` when the connection configuration existed and was removed.
    pub deleted: bool,
}

/// Query parameters for `GET /api/plugins/jisr/events`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct JisrEventsQuery {
    /// Optional connection filter.
    #[garde(length(min = 1, max = 64))]
    pub connection_id: Option<String>,
    /// Optional canonical `source` filter (e.g., `"github"`).
    #[garde(length(min = 1, max = 32))]
    pub source: Option<String>,
    /// Maximum events to return (`1..=100`, defaults to `25`).
    #[garde(range(min = 1, max = 100))]
    pub limit: Option<usize>,
}

/// Canonical external `SignalEvent` view returned by `GET /api/plugins/jisr/events`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrSignalEventView {
    /// Owning connection identifier.
    pub connection_id: String,
    /// Canonical provider family (`"github"`).
    pub source: String,
    /// Canonical provider account or repository (`"acme-org/widget-api"`).
    pub account: String,
    /// Immutable upstream item identifier.
    pub external_id: String,
    /// Thread grouping key (for example `"acme-org/widget-api#42"`), if present.
    #[serde(default)]
    pub thread_key: Option<String>,
    /// Actor or author handle, if known.
    #[serde(default)]
    pub sender_key: Option<String>,
    /// Event timestamp in UTC RFC 3339 format.
    pub occurred_at_utc: String,
    /// Ingestion timestamp in UTC RFC 3339 format.
    pub received_at_utc: String,
    /// Canonical `SignalKind` serialized string (`"task"`, `"message"`, etc.).
    pub kind: String,
    /// Normalized metadata headers (for example `"title"`, `"state"`).
    pub headers: BTreeMap<String, String>,
    /// Normalized summary/body text.
    pub body: String,
    /// Structured provider metadata.
    pub metadata: BTreeMap<String, Value>,
}

/// Response returned by `GET /api/plugins/jisr/events`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrEventsResponse {
    /// Canonical persisted events ordered newest first.
    pub events: Vec<JisrSignalEventView>,
    /// Total matching persisted events before truncation.
    pub total: usize,
}

/// Manual sync trigger request for `POST /api/plugins/jisr/sync`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct JisrSyncRequest {
    /// Optional target `connectionId`; when omitted, syncs all enabled connections.
    #[garde(length(min = 1, max = 64))]
    pub connection_id: Option<String>,
}

/// Coarse result status for a single connection sync attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JisrSyncOutcomeKind {
    /// Completed pull cycle cleanly.
    Synced,
    /// Connection is administratively disabled.
    Disabled,
    /// Deferred due to backoff / rate-limit window or `Down` health.
    Deferred,
    /// Skipped because another worker currently holds an active lease.
    LeaseBusy,
    /// Upstream connector reported an error.
    Failed,
    /// The owner paused or snoozed the connection: nothing was pulled.
    Paused,
}

/// Per-connection outcome returned inside [`JisrSyncResponse`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrConnectionSyncResult {
    /// Synced connection identifier.
    pub connection_id: String,
    /// Outcome classification.
    pub outcome: JisrSyncOutcomeKind,
    /// Newly ingested unique events persisted in this cycle.
    pub emitted: usize,
    /// Duplicate items suppressed during this cycle.
    pub deduped: usize,
    /// HTTP pages pulled in this cycle.
    pub pages: usize,
    /// Updated cursor RFC 3339 timestamp when committed.
    #[serde(default)]
    pub cursor_updated_at_utc: Option<String>,
    /// Diagnostic error message when `outcome == "failed"` or `"deferred"`.
    #[serde(default)]
    pub error: Option<String>,
}

/// Aggregate result returned by `POST /api/plugins/jisr/sync`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrSyncResponse {
    /// Total unique events newly persisted across synced connections.
    pub total_emitted: usize,
    /// Total duplicates suppressed across synced connections.
    pub total_deduped: usize,
    /// Individual connection outcomes.
    pub results: Vec<JisrConnectionSyncResult>,
}

/// Ingestion outcome returned by `POST /api/plugins/jisr/webhooks/github/{connection_id}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JisrWebhookStatus {
    /// Verified delivery normalized and persisted cleanly.
    Emitted,
    /// Verified delivery was already recorded (`ExternalIdentity` deduped).
    Duplicate,
    /// Verified delivery ignored intentionally (e.g. `"ping"` or unsupported event).
    Ignored,
}

/// Response returned by `POST /api/plugins/jisr/webhooks/github/{connection_id}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JisrWebhookResponse {
    /// Target connection identifier.
    pub connection_id: String,
    /// Processing status (`emitted`, `duplicate`, or `ignored`).
    pub status: JisrWebhookStatus,
    /// Canonical `externalId` when emitted or deduplicated.
    #[serde(default)]
    pub external_id: Option<String>,
    /// GitHub event name or ignore reason.
    #[serde(default)]
    pub detail: Option<String>,
}

/// One configured connection as the host composes it into its connections view (ADR 0046):
/// the connector library's [`ConnectionMeta`](opensecond_connector_core::ConnectionMeta) with
/// its lifecycle, and its last persisted health.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorConnection {
    /// The connection's metadata and lifecycle (label, pause, snooze, scope).
    pub meta: opensecond_connector_core::ConnectionMeta,
    /// Its last persisted health; `None` before its first sync.
    pub health: Option<opensecond_connector_core::ConnectionHealth>,
    /// Whether its token is configured.
    pub token_configured: bool,
}
