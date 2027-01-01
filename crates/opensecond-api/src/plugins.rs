//! Microkernel plugin discovery (`GET /api/plugins`), external plugin management
//! (`/api/plugins/external/*`), declarative UI slot payloads, and live `plugin_event` SSE frames.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::open_enum::open_enum;
use crate::time::Timestamp;

/// Named SSE event emitted on `GET /api/live` when a plugin publishes an event onto
/// `KernelEventBus`.
pub const PLUGIN_EVENT: &str = "plugin_event";

open_enum! {
    /// Operational health state reported for a microkernel plugin.
    pub enum PluginHealthStatus {
        /// Plugin is healthy.
        Healthy = "healthy",
        /// Plugin had recent recoverable failures or timeouts.
        Degraded = "degraded",
        /// Repeated failures tripped the hook circuit breaker.
        CircuitOpen = "circuit_open",
        /// Plugin is disabled.
        Disabled = "disabled",
        /// Plugin failed startup or fatal checks.
        Failed = "failed",
    }
}

open_enum! {
    /// Hosting boundary of a registered microkernel plugin.
    pub enum PluginSource {
        /// Compile-time built-in Rust crate running in-process.
        Builtin = "builtin",
        /// Out-of-process loopback HTTP/MCP plugin hosted via `ExternalPluginAdapter`.
        External = "external",
    }
}

#[expect(
    clippy::derivable_impls,
    reason = "open_enum! variants cannot carry #[default] directly"
)]
impl Default for PluginSource {
    fn default() -> Self {
        Self::Builtin
    }
}

open_enum! {
    /// Declarative UI anchor slot supported by client shells.
    pub enum PluginSlotKind {
        /// Collapsible right rail inside the chat workspace.
        ChatRightRail = "chat.rightRail",
        /// Collapsible section inside the workspace sidebar.
        SidebarSection = "sidebar.section",
        /// Inline status/metric pill on task rows and headers.
        TaskBadge = "task.badge",
        /// Entries injected into the command palette (`SpotlightDialog`).
        CommandPalette = "command.palette",
        /// Card or settings pane in Settings -> Connections.
        SettingsPanel = "settings.panel",
    }
}

/// Generic room badge contributed by a plugin via `RoomBadgePort`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PluginRoomBadge {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Plugin-defined badge kind (unique per `(plugin_id, room_id)`).
    pub kind: String,
    /// Short display label.
    pub label: String,
    /// Optional numeric count (`0` when non-numeric).
    #[serde(default)]
    pub count: i64,
    /// Visual tone hint (`"neutral"`, `"info"`, `"warning"`, `"danger"`).
    pub tone: String,
    /// Timestamp when the badge was last updated.
    pub updated_at: Timestamp,
}

/// Health snapshot reported for a registered plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PluginHealthInfo {
    /// Operational health status.
    pub status: PluginHealthStatus,
    /// Optional human-readable diagnostic summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Consecutive kernel hook/runtime failures.
    #[serde(default)]
    pub consecutive_failures: u32,
    /// Cumulative failures since server start.
    #[serde(default)]
    pub total_failures: u64,
    /// Most recent error or panic summary, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Timestamp when health was last updated or probed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
}

/// UI slot contribution exposed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PluginUiSlot {
    /// Host anchor where the slot mounts.
    pub slot: PluginSlotKind,
    /// Plugin-unique slot identifier.
    pub slot_id: String,
    /// Human-readable slot title.
    pub title: String,
    /// Optional subtitle or tooltip description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional deep-link or plugin-relative route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    /// Ordering hint (higher renders earlier).
    #[serde(default)]
    pub priority: i16,
}

/// Versioned storage migration metadata declared by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PluginMigrationInfo {
    /// Strictly positive migration version.
    pub version: u32,
    /// Short migration name.
    pub name: String,
}

/// Discovery record for one registered microkernel plugin returned by `GET /api/plugins`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PluginDescriptor {
    /// Unique plugin identifier (`[a-z0-9_-]+`).
    pub id: String,
    /// Display title.
    pub name: String,
    /// Semantic version string.
    pub version: String,
    /// Concise summary.
    pub description: String,
    /// Hosting boundary (`builtin` or `external`).
    #[serde(default)]
    pub source: PluginSource,
    /// Whether the plugin is currently active.
    pub enabled: bool,
    /// Whether the plugin defaults to enabled without explicit settings override.
    pub default_enabled: bool,
    /// Declared kernel capabilities (`read_tasks`, `plugin_storage`, ...).
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Declared lifecycle hooks (`before_turn_context`, ...).
    #[serde(default)]
    pub hooks: Vec<String>,
    /// Declared storage migrations.
    #[serde(default)]
    pub migrations: Vec<PluginMigrationInfo>,
    /// Declared UI slot contributions.
    #[serde(default)]
    pub ui_slots: Vec<PluginUiSlot>,
    /// Mounted HTTP route prefix (`/api/plugins/<id>`) when the plugin registered routes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_prefix: Option<String>,
    /// Optional JSON Schema string describing plugin settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_schema: Option<String>,
    /// Merged operational health snapshot.
    pub health: PluginHealthInfo,
}

/// Response body of `GET /api/plugins`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PluginsPage {
    /// Registered microkernel plugins, in registration order.
    #[serde(default)]
    pub plugins: Vec<PluginDescriptor>,
}

/// Request body of `PATCH /api/plugins/builtin/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UpdateBuiltinPluginRequest {
    /// Desired active state for the built-in official extension.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enabled: bool,
}

/// Response body of `PATCH /api/plugins/builtin/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UpdateBuiltinPluginResponse {
    /// Updated descriptor for the toggled plugin.
    pub plugin: PluginDescriptor,
    /// Full updated plugin registry snapshot, in registration order.
    #[serde(default)]
    pub plugins: Vec<PluginDescriptor>,
}

/// Live SSE frame emitted on `GET /api/live` under `event: plugin_event`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PluginLiveEvent {
    /// Originating plugin identifier.
    pub plugin_id: String,
    /// Namespaced topic string.
    pub topic: String,
    /// Arbitrary JSON payload emitted by the plugin.
    #[cfg_attr(feature = "openapi", schema(value_type = Value))]
    pub payload: Value,
    /// Timestamp when the event was published onto `KernelEventBus`.
    pub emitted_at: Timestamp,
}

/// MCP tool descriptor advertised by an external plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalPluginToolInfo {
    /// Wire tool name exposed to agents.
    pub name: String,
    /// Tool description shown in MCP `tools/list`.
    pub description: String,
    /// Target MCP scopes (`room`, `runner`, `family`, `agent`, `worker`).
    #[serde(default)]
    pub scopes: Vec<String>,
}

/// Installed out-of-process external plugin record returned by `/api/plugins/external/*`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalPluginRecord {
    /// Unique plugin identifier (`[a-z0-9_-]+`).
    pub id: String,
    /// Display title.
    pub name: String,
    /// Semantic version string.
    pub version: String,
    /// Concise summary.
    pub description: String,
    /// Validated loopback base URL.
    pub endpoint_url: String,
    /// Optional validated loopback MCP endpoint URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_endpoint_url: Option<String>,
    /// Transport kind (`"loopback_http"`).
    pub transport: String,
    /// Capabilities requested by the probed manifest.
    #[serde(default)]
    pub declared_capabilities: Vec<String>,
    /// Capabilities explicitly approved by the owner.
    #[serde(default)]
    pub approved_capabilities: Vec<String>,
    /// Whether the owner explicitly approved capabilities.
    pub capabilities_approved: bool,
    /// Whether the plugin is currently active.
    pub enabled: bool,
    /// Declared lifecycle hooks (`before_turn_context`, ...).
    #[serde(default)]
    pub hooks: Vec<String>,
    /// Declared UI slot contributions.
    #[serde(default)]
    pub ui_slots: Vec<PluginUiSlot>,
    /// Declared or discovered MCP tools.
    #[serde(default)]
    pub tools: Vec<ExternalPluginToolInfo>,
    /// Optional JSON Schema string describing plugin configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_schema: Option<String>,
    /// Persisted JSON configuration object for this external plugin.
    #[cfg_attr(feature = "openapi", schema(value_type = Value))]
    pub config: Value,
    /// Merged operational health snapshot.
    pub health: PluginHealthInfo,
    /// Timestamp when installed.
    pub installed_at: Timestamp,
    /// Timestamp when capabilities were last approved, if approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<Timestamp>,
    /// Timestamp when the record was last updated.
    pub updated_at: Timestamp,
    /// Timestamp when the endpoint was last probed, if recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_probed_at: Option<Timestamp>,
}

/// Response body of `GET /api/plugins/external`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalPluginsPage {
    /// Installed external plugins, ordered by installation time.
    #[serde(default)]
    pub plugins: Vec<ExternalPluginRecord>,
}

/// Request body of `POST /api/plugins/external/install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct InstallExternalPluginRequest {
    /// Loopback HTTP(S) base URL of the external plugin host (`127.0.0.1`, `[::1]`, or `localhost`).
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, max = 512))
    )]
    pub endpoint_url: String,
    /// Optional loopback MCP endpoint URL overriding manifest `mcpEndpoint`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 512)))]
    pub mcp_endpoint_url: Option<String>,
    /// When `true`, probes and previews the manifest without persisting or registering the plugin.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub probe_only: bool,
}

/// Response body of `POST /api/plugins/external/install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InstallExternalPluginResponse {
    /// `true` when persisted; `false` when `probeOnly` preview was requested.
    pub installed: bool,
    /// Probed (and, when `installed == true`, persisted fail-closed) plugin record.
    pub plugin: ExternalPluginRecord,
}

/// Request body of `POST /api/plugins/external/{id}/approve`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ApproveExternalPluginRequest {
    /// Optional subset of declared capabilities to approve (defaults to all declared capabilities).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub capabilities: Option<Vec<String>>,
    /// Optionally enable or keep disabled immediately after approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable: Option<bool>,
}

/// Request body of `PATCH /api/plugins/external/{id}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UpdateExternalPluginRequest {
    /// Enable or disable the plugin (enabling fails with 403 until capabilities are approved).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enabled: Option<bool>,
    /// Replacement JSON object configuration for the plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<Value>))]
    pub config: Option<Value>,
}

/// Response body of `POST /api/plugins/external/{id}/probe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProbeExternalPluginResponse {
    /// Updated external plugin record after probing.
    pub plugin: ExternalPluginRecord,
    /// `true` when the probe discovered newly added capabilities (approval revoked fail-closed).
    pub capabilities_changed: bool,
    /// Whether the loopback plugin host responded cleanly.
    pub reachable: bool,
    /// Measured round-trip probe duration in milliseconds.
    pub latency_ms: u64,
}

/// Response body of `DELETE /api/plugins/external/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DeleteExternalPluginResponse {
    /// Uninstalled plugin identifier.
    pub id: String,
    /// `true` when removed.
    pub removed: bool,
}

/// HTTP method forwarded by `POST /api/plugins/external/{id}/proxy`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ExternalProxyMethod {
    /// HTTP `GET`.
    #[default]
    Get,
    /// HTTP `POST`.
    Post,
    /// HTTP `PUT`.
    Put,
    /// HTTP `PATCH`.
    Patch,
    /// HTTP `DELETE`.
    Delete,
}

/// Request body of `POST /api/plugins/external/{id}/proxy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ExternalPluginProxyRequest {
    /// Forwarded HTTP method.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub method: ExternalProxyMethod,
    /// Plugin-relative HTTP path beginning with `/` (no `..`, query string, or scheme).
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, max = 512))
    )]
    pub path: String,
    /// Optional query parameters encoded onto the loopback request.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub query: BTreeMap<String, String>,
    /// Optional specific capability required by this call (checked against approved capabilities).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub capability: Option<String>,
    /// Optional JSON request body forwarded to the external plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<Value>))]
    pub body: Option<Value>,
}

/// Semantic token tone for safe declarative external UI slot blocks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ExternalSlotTone {
    /// Neutral surface/text.
    #[default]
    Neutral,
    /// Primary accent tone.
    Accent,
    /// Positive / healthy tone.
    Success,
    /// Warning / degraded tone.
    Warning,
    /// Error / danger tone.
    Danger,
}

/// Declarative badge rendered inside a safe external UI slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalSlotBadge {
    /// Short badge label.
    pub label: String,
    /// Visual tone.
    #[serde(default)]
    pub tone: ExternalSlotTone,
}

/// Key-value metric tile inside a declarative external UI slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalSlotMetric {
    /// Metric label.
    pub label: String,
    /// Formatted metric value.
    pub value: String,
    /// Optional semantic tone.
    #[serde(default)]
    pub tone: ExternalSlotTone,
}

/// List row rendered inside a declarative external UI slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalSlotListItem {
    /// Row headline.
    pub label: String,
    /// Optional secondary detail line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Optional inline badge text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    /// Optional badge tone.
    #[serde(default)]
    pub tone: ExternalSlotTone,
}

/// Structured, zero-script UI block rendered exclusively by trusted React primitives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ExternalSlotBlock {
    /// Plain-text paragraph.
    Text {
        /// Plain text content (rendered escaped, never HTML).
        text: String,
        /// Use muted secondary text color.
        #[serde(default)]
        muted: bool,
    },
    /// Compact KPI metrics grid.
    Metrics {
        /// Metric tiles.
        items: Vec<ExternalSlotMetric>,
    },
    /// Structured item list.
    List {
        /// Optional list section heading.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Rows in display order.
        items: Vec<ExternalSlotListItem>,
    },
    /// Badge strip.
    Badges {
        /// Badges in display order.
        items: Vec<ExternalSlotBadge>,
    },
    /// Highlighted status notice box.
    Notice {
        /// Semantic tone.
        tone: ExternalSlotTone,
        /// Plain text notice.
        text: String,
    },
    /// Button triggering a capability-checked proxy action.
    Action {
        /// Button label.
        label: String,
        /// Relative plugin proxy path beginning with `/`.
        path: String,
        /// HTTP method to dispatch.
        #[serde(default)]
        method: ExternalProxyMethod,
        /// Optional required capability name checked by the kernel proxy.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capability: Option<String>,
        /// Optional JSON body sent with the action.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "openapi", schema(value_type = Option<Value>))]
        payload: Option<Value>,
    },
}

/// Safe declarative JSON payload returned by external plugin UI slot endpoints (`version == 1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalSlotPayload {
    /// Schema version (`1`).
    pub version: u32,
    /// Optional card title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Optional subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Optional header status badge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<ExternalSlotBadge>,
    /// Ordered declarative UI blocks.
    #[serde(default)]
    pub blocks: Vec<ExternalSlotBlock>,
}

/// Response body of `POST /api/plugins/external/{id}/proxy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalPluginProxyResponse {
    /// Upstream HTTP status returned by the loopback external plugin.
    pub status: u16,
    /// JSON body (or `{ "text": ... }` wrapper for non-JSON text responses) returned by upstream.
    #[cfg_attr(feature = "openapi", schema(value_type = Value))]
    pub body: Value,
    /// Validated declarative UI slot payload when `body` conforms to [`ExternalSlotPayload`] v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_payload: Option<ExternalSlotPayload>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_page_and_event_round_trip_with_camel_case_wire_names() {
        let page = PluginsPage {
            plugins: vec![PluginDescriptor {
                id: "demo".to_owned(),
                name: "Demo".to_owned(),
                version: "0.1.0".to_owned(),
                description: "Demo plugin".to_owned(),
                source: PluginSource::Builtin,
                enabled: true,
                default_enabled: true,
                capabilities: vec!["plugin_storage".to_owned()],
                hooks: vec!["before_turn_context".to_owned()],
                migrations: vec![PluginMigrationInfo {
                    version: 1,
                    name: "init".to_owned(),
                }],
                ui_slots: vec![PluginUiSlot {
                    slot: PluginSlotKind::ChatRightRail,
                    slot_id: "demo-rail".to_owned(),
                    title: "Demo Rail".to_owned(),
                    description: Some("Rail view".to_owned()),
                    route: Some("/api/plugins/demo/state".to_owned()),
                    priority: 50,
                }],
                route_prefix: Some("/api/plugins/demo".to_owned()),
                settings_schema: None,
                health: PluginHealthInfo {
                    status: PluginHealthStatus::Healthy,
                    message: None,
                    consecutive_failures: 0,
                    total_failures: 0,
                    last_error: None,
                    checked_at: None,
                },
            }],
        };

        let json = serde_json::to_string(&page).unwrap();
        assert!(json.contains("defaultEnabled"), "{json}");
        assert!(json.contains("uiSlots"), "{json}");
        assert!(json.contains("chat.rightRail"), "{json}");
        assert!(json.contains("routePrefix"), "{json}");
        assert!(json.contains("consecutiveFailures"), "{json}");
        assert_eq!(serde_json::from_str::<PluginsPage>(&json).unwrap(), page);

        let evt = PluginLiveEvent {
            plugin_id: "demo".to_owned(),
            topic: "stack_updated".to_owned(),
            payload: serde_json::json!({ "depth": 2 }),
            emitted_at: Timestamp::from("2026-12-06T12:00:00Z".to_owned()),
        };
        let evt_json = serde_json::to_string(&evt).unwrap();
        assert!(evt_json.contains("pluginId"), "{evt_json}");
        assert!(evt_json.contains("emittedAt"), "{evt_json}");
        assert_eq!(
            serde_json::from_str::<PluginLiveEvent>(&evt_json).unwrap(),
            evt
        );
    }
}
