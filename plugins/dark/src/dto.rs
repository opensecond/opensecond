//! Typed DTOs for `/api/plugins/dark/*` `OpenAPI` routes (`ADR 0042` Phase 2c).
//!
//! Strictly limited to non-sensitive routing policy, isolation guarantees, and aggregate
//! in-memory reply counters; never exposes chat messages, history counts, or prompts.

use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// Persisted local-first routing and local-model sampling policy for `DarkPlugin`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DarkConfigView {
    /// Whether the local model is tried before cloud fallback when configured.
    pub prefer_local: bool,
    /// Whether the cloud model is allowed when local is down or fails before writing text.
    pub allow_cloud_fallback: bool,
    /// Local model sampling temperature (`0.0..=2.0`, default `0.1`).
    pub local_temperature: f64,
    /// Local model top-k sampling (`1..=200`, default `50`).
    pub local_top_k: u32,
    /// Local model repetition penalty (`0.5..=2.0`, default `1.05`).
    pub local_repeat_penalty: f64,
    /// Local model max generation tokens (`256..=32768`, default `8192`).
    pub local_max_tokens: u32,
}

/// Partial update request for `POST /api/plugins/dark/config`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct DarkConfigUpdateRequest {
    /// Prefer local model first when configured.
    #[garde(skip)]
    pub prefer_local: Option<bool>,
    /// Allow fallback to cloud model when local is offline or fails before first token.
    #[garde(skip)]
    pub allow_cloud_fallback: Option<bool>,
    /// Local model sampling temperature (`0.0..=2.0`).
    #[garde(range(min = 0.0, max = 2.0))]
    pub local_temperature: Option<f64>,
    /// Local model top-k (`1..=200`).
    #[garde(range(min = 1, max = 200))]
    pub local_top_k: Option<u32>,
    /// Local model repetition penalty (`0.5..=2.0`).
    #[garde(range(min = 0.5, max = 2.0))]
    pub local_repeat_penalty: Option<f64>,
    /// Local model max generation tokens (`256..=32768`).
    #[garde(range(min = 256, max = 32768))]
    pub local_max_tokens: Option<u32>,
}

/// Structural isolation guarantees enforced for the off-the-record room.
#[expect(
    clippy::struct_excessive_bools,
    reason = "isolation policy guarantees are serialized as explicit boolean flags"
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DarkIsolationGuaranteesView {
    /// Separate SQLite database filename (`dark.db`, excluded from backups).
    pub isolated_file_name: String,
    /// Always `true`: `dark.db` is excluded from server database backups.
    pub excluded_from_backups: bool,
    /// Always `true`: `DarkPlugin` registers zero assistant MCP tools.
    pub zero_assistant_tools: bool,
    /// Always `true`: `DarkPlugin` registers zero turn or memory lifecycle hooks.
    pub zero_turn_hooks: bool,
    /// Whether `dark.db` currently exists on disk (checked without opening it).
    pub store_initialized: bool,
}

/// Non-sensitive live model routing metadata for `/api/dark`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DarkRoutingStatusView {
    /// Configured cloud fallback label.
    pub cloud_label: String,
    /// Configured local model label, if any.
    pub local_label: Option<String>,
    /// Whether a local model endpoint is configured.
    pub local_configured: bool,
    /// Whether a Dark room reply or clear operation is currently running.
    pub busy: bool,
}

/// Aggregate in-memory counters (never persisted alongside prompts or chat history).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DarkTelemetryView {
    /// Replies served by the local model in this process.
    pub local_replies: u64,
    /// Replies served via cloud fallback in this process.
    pub cloud_fallbacks: u64,
    /// Room clears executed in this process.
    pub clears: u64,
    /// Policy revisions persisted in `plugin_dark_policy_revisions`.
    pub config_updates: u64,
}

/// Persisted routing policy revision row in `plugin_dark_policy_revisions`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DarkPolicyRevisionView {
    /// Unique revision identifier.
    pub revision_id: String,
    /// Whether local model is tried first.
    pub prefer_local: bool,
    /// Whether cloud fallback is enabled.
    pub allow_cloud_fallback: bool,
    /// Local sampling temperature.
    pub local_temperature: f64,
    /// Local sampling top-k.
    pub local_top_k: u32,
    /// Local sampling repetition penalty.
    pub local_repeat_penalty: f64,
    /// Local max tokens.
    pub local_max_tokens: u32,
    /// Timestamp in Unix seconds.
    pub updated_at: i64,
}

/// Query parameters for `GET /api/plugins/dark/revisions`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct DarkRevisionsQuery {
    /// Maximum number of policy revisions to return (`1..=50`, defaults to `20`).
    #[garde(range(min = 1, max = 50))]
    pub limit: Option<usize>,
}

/// Response returned by `GET /api/plugins/dark/revisions`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DarkRevisionsResponse {
    /// Policy revision history, newest first.
    pub revisions: Vec<DarkPolicyRevisionView>,
}

/// Non-sensitive Dark Room plugin status returned by `GET /api/plugins/dark/summary`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DarkSummaryResponse {
    /// Canonical plugin identifier (`"dark"`).
    pub plugin_id: String,
    /// Current Dark Room routing & local sampling policy.
    pub config: DarkConfigView,
    /// Isolation invariants verified by the kernel.
    pub isolation: DarkIsolationGuaranteesView,
    /// Non-sensitive model routing status.
    pub routing: DarkRoutingStatusView,
    /// Aggregate in-memory counters.
    pub telemetry: DarkTelemetryView,
    /// Number of policy revisions stored in `plugin_dark_policy_revisions`.
    pub revisions_count: usize,
}
