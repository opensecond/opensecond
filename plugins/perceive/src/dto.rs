//! Typed DTOs for `/api/plugins/perceive/*` `OpenAPI` routes (`ADR 0042` Phase 2d).

use garde::Validate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

use crate::backend::BackendKind;

/// Persisted configuration for `PerceivePlugin` (stores paths and env var names only, never secrets).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveConfigView {
    /// Active inference backend mode (`disabled` by default on fresh installs).
    pub backend: BackendKind,
    /// Whether `before_turn_context` injects cached dual-track perception context and anchors.
    pub inject_turn_context: bool,
    /// Whether `after_turn` evaluates completed turns asynchronously off the reply critical path.
    pub observe_turns: bool,
    /// Configured model identifier (defaults to `perceive-1.7b`).
    pub model_id: String,
    /// Configured model version tag (defaults to `v2`).
    pub model_version: String,
    /// Optional quantization tag (`Q4_K_M`, `Q8_0`, etc.).
    #[serde(default)]
    pub quantization: Option<String>,
    /// Local `llama-server` endpoint URL when `backend == "local_llama_cpp"`.
    #[serde(default)]
    pub local_endpoint_url: Option<String>,
    /// Hosted Perceive endpoint URL when `backend == "hosted_http"`.
    #[serde(default)]
    pub hosted_endpoint_url: Option<String>,
    /// Environment variable name holding optional hosted bearer token (never stores raw secret).
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// External local GGUF file path (weights are never bundled in the repository).
    #[serde(default)]
    pub model_path: Option<String>,
    /// Optional expected 64-char hex `SHA-256` digest for the local GGUF artifact.
    #[serde(default)]
    pub expected_sha256: Option<String>,
    /// Optional path to `manifest.json` describing external GGUF artifacts.
    #[serde(default)]
    pub manifest_path: Option<String>,
    /// Optional path to `calibration.json` (`tau_low`, `tau_high`, Platt parameters).
    #[serde(default)]
    pub calibration_path: Option<String>,
    /// Per-call inference timeout in milliseconds (`250..=30000`, default `2500`).
    pub inference_timeout_ms: u64,
    /// Maximum estimated tokens contributed by `before_turn_context` frames (`64..=1000`).
    pub max_context_tokens: usize,
}

/// Partial update request for `POST /api/plugins/perceive/config`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveConfigUpdateRequest {
    /// Switch active perception backend (`disabled`, `local_llama_cpp`, `hosted_http`).
    #[garde(skip)]
    pub backend: Option<BackendKind>,
    /// Enable or disable `before_turn_context` annotations.
    #[garde(skip)]
    pub inject_turn_context: Option<bool>,
    /// Enable or disable asynchronous `after_turn` observation.
    #[garde(skip)]
    pub observe_turns: Option<bool>,
    /// Model identifier override.
    #[garde(length(min = 1, max = 128))]
    pub model_id: Option<String>,
    /// Model version tag override.
    #[garde(length(min = 1, max = 64))]
    pub model_version: Option<String>,
    /// Optional quantization tag (empty string clears).
    #[garde(length(max = 32))]
    pub quantization: Option<String>,
    /// Local `llama.cpp` server URL (empty string clears).
    #[garde(length(max = 512))]
    pub local_endpoint_url: Option<String>,
    /// Hosted Perceive HTTPS URL (empty string clears).
    #[garde(length(max = 512))]
    pub hosted_endpoint_url: Option<String>,
    /// Environment variable name holding optional hosted bearer token (empty string clears).
    #[garde(length(max = 64))]
    pub api_key_env: Option<String>,
    /// External local GGUF artifact path (empty string clears).
    #[garde(length(max = 1024))]
    pub model_path: Option<String>,
    /// Expected 64-hex `SHA-256` checksum (empty string clears).
    #[garde(length(max = 64))]
    pub expected_sha256: Option<String>,
    /// External `manifest.json` path (empty string clears).
    #[garde(length(max = 1024))]
    pub manifest_path: Option<String>,
    /// External `calibration.json` path (empty string clears).
    #[garde(length(max = 1024))]
    pub calibration_path: Option<String>,
    /// Inference timeout in milliseconds (`250..=30000`).
    #[garde(range(min = 250, max = 30_000))]
    pub inference_timeout_ms: Option<u64>,
    /// Max context tokens injected by `before_turn_context` (`64..=1000`).
    #[garde(range(min = 64, max = 1_000))]
    pub max_context_tokens: Option<usize>,
}

/// Live backend readiness status returned inside [`PerceiveSummaryResponse`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveBackendStatusView {
    /// Active backend mode.
    pub kind: BackendKind,
    /// Non-sensitive human-readable backend label.
    pub label: String,
    /// `true` when an active local or hosted backend is configured.
    pub configured: bool,
    /// `true` when the latest backend probe succeeded (always `false` when disabled).
    pub reachable: bool,
    /// Measured probe round-trip latency in milliseconds, if attempted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,
    /// Concise readiness message.
    pub detail: String,
}

/// Calibration parameters currently governing the 3-way Bayes/conformal cascade.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveCalibrationView {
    /// `true` when parameters were loaded from an external `calibration.json` artifact.
    pub loaded: bool,
    /// Source identifier (`"calibration.json"` or `"bunyan-perceive-default"`).
    pub source: String,
    /// Filesystem path of loaded `calibration.json`, if any.
    #[serde(default)]
    pub calibration_path: Option<String>,
    /// Lowercase `SHA-256` digest of the loaded `calibration.json` file, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration_sha256: Option<String>,
    /// Schema version declared inside `calibration.json`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<u32>,
    /// Target model identifier declared inside `calibration.json`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// Target model release version declared inside `calibration.json`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    /// Expected `GGUF` `SHA-256` bound inside `calibration.json`, if declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gguf_sha256: Option<String>,
    /// Lower abstention threshold (`tau_low`).
    pub tau_low: f64,
    /// Upper local-acceptance conformal threshold (`tau_high`).
    pub tau_high: f64,
    /// Target split-conformal miscoverage risk level `alpha` in `(0, 1)`.
    pub target_risk_alpha: f64,
    /// Held-out calibration sample count `calibration_n`.
    pub calibration_n: usize,
    /// Active `Platt` slope.
    pub platt_slope: f64,
    /// Active `Platt` intercept.
    pub platt_intercept: f64,
    /// L2 regularization penalty applied during online `Platt` updates.
    pub platt_l2_reg: f64,
    /// Minimum decision-token `mutation_gate_margin` floor.
    pub min_mutation_margin: f64,
    /// Active confidence feature name (`decision_composite`, etc.).
    pub confidence_feature: String,
    /// Number of online `Platt` updates applied from operator feedback.
    pub online_updates: usize,
}

/// External model weight & `SHA-256` verification summary (never bundles weights).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveArtifactStatusView {
    /// Always `false`: binary model weights are never bundled in the repository.
    pub weights_bundled: bool,
    /// Recommended model identifier (`"perceive-1.7b"`).
    pub recommended_model_id: String,
    /// Recommended model release tag (`"v2"`).
    pub recommended_model_version: String,
    /// Recommended `GGUF` quantizations.
    pub recommended_quantizations: Vec<String>,
    /// Configured external `GGUF` path, if any.
    #[serde(default)]
    pub model_path: Option<String>,
    /// Expected `SHA-256` digest from config, `manifest.json`, or `calibration.json`.
    #[serde(default)]
    pub expected_sha256: Option<String>,
    /// Actual streaming `SHA-256` digest computed from `model_path`, if read.
    #[serde(default)]
    pub actual_sha256: Option<String>,
    /// Verified file size in bytes, if read.
    #[serde(default)]
    pub size_bytes: Option<u64>,
    /// `true` when a local `GGUF` file passed `SHA-256` verification.
    pub verified: bool,
    /// `true` when an external `manifest.json` was loaded.
    pub manifest_loaded: bool,
    /// Filesystem path of loaded `manifest.json`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_path: Option<String>,
    /// Lowercase `SHA-256` digest of the loaded `manifest.json` file, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_sha256: Option<String>,
    /// Model identifier declared inside `manifest.json`, if loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_model_id: Option<String>,
    /// Model version tag declared inside `manifest.json` (for example `"v2"`), if loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_version: Option<String>,
    /// Schema version declared inside `manifest.json`, if loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_schema_version: Option<u32>,
    /// Latest manifest/checksum verification error, if any.
    #[serde(default)]
    pub error: Option<String>,
}

/// Live chat-grounding fan-out readiness and delivery counters across downstream consumers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveGroundingStatusView {
    /// `true` when turn observation, a non-disabled backend, and calibration are all active.
    pub active: bool,
    /// Registered downstream grounding consumer plugin identifiers (`beliefs`, `memory`, etc.).
    pub consumers: Vec<String>,
    /// Total `GroundingPacket` deliveries emitted by `after_turn`.
    pub packets_emitted: u64,
    /// Total grounding packet observations delivered to downstream consumers.
    pub packets_delivered: u64,
    /// Concise explanation when live grounding is currently inactive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inactive_reason: Option<String>,
}

/// Live backend readiness and calibration check returned by `GET /api/plugins/perceive/probe`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveProbeResponse {
    /// Live backend status and probe result (`reachable == false` when disabled).
    pub backend: PerceiveBackendStatusView,
    /// `true` when an external `calibration.json` artifact is loaded.
    pub calibration_loaded: bool,
    /// `true` when a local `GGUF` artifact passed `SHA-256` verification.
    pub artifact_verified: bool,
    /// `true` when calibrated live chat grounding is active.
    pub grounding_active: bool,
    /// Latest manifest, calibration, or `SHA-256` verification error, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_error: Option<String>,
    /// UTC probe timestamp in Unix seconds.
    pub checked_at: i64,
}

/// Request payload for `POST /api/plugins/perceive/calibration/reload`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveCalibrationReloadRequest {
    /// Optional external local `GGUF` artifact path override (empty string clears).
    #[serde(default)]
    #[garde(length(max = 1024))]
    pub model_path: Option<String>,
    /// Optional expected 64-hex `SHA-256` checksum override (empty string clears).
    #[serde(default)]
    #[garde(length(max = 64))]
    pub expected_sha256: Option<String>,
    /// Optional external `manifest.json` path override (empty string clears).
    #[serde(default)]
    #[garde(length(max = 1024))]
    pub manifest_path: Option<String>,
    /// Optional external `calibration.json` path override (empty string clears).
    #[serde(default)]
    #[garde(length(max = 1024))]
    pub calibration_path: Option<String>,
    /// Whether to reset per-room online `Platt` updates back to the loaded artifact priors.
    #[serde(default)]
    #[garde(skip)]
    pub reset_online_platt: Option<bool>,
}

/// Result returned by `POST /api/plugins/perceive/calibration/reload`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveCalibrationReloadResponse {
    /// Always `true` when artifacts verified and reloaded cleanly.
    pub reloaded: bool,
    /// `true` when per-room online `Platt` calibrators were reset to artifact priors.
    pub online_platt_reset: bool,
    /// Active calibration and conformal thresholds after reload.
    pub calibration: PerceiveCalibrationView,
    /// External artifact manifest and `SHA-256` verification state after reload.
    pub artifact: PerceiveArtifactStatusView,
    /// Live grounding fan-out readiness after reload.
    pub grounding: PerceiveGroundingStatusView,
}

/// Cumulative runtime telemetry counters for `PerceivePlugin`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveTelemetryView {
    /// Total perception decisions evaluated in this process.
    pub total_decisions: u64,
    /// Decisions cleared by the 3-way cascade (`AcceptLocal`).
    pub accepted_local: u64,
    /// Decisions routed to escalation (`Escalate`).
    pub escalated: u64,
    /// Decisions withheld safely (`Abstain`).
    pub abstained: u64,
    /// Verified Track A claims cleared into `GroundHandoff::raw_claims`.
    pub mutated_claims: u64,
    /// Candidate Track A claims quarantined by the strict mutation gate.
    pub quarantined_claims: u64,
    /// Generations flagged by `diagnose_sequence_saturation` under GBNF syntax saturation.
    pub saturation_warnings: u64,
    /// Backend call/timeout failures handled fail-open without blocking turns.
    pub backend_failures: u64,
    /// Online Platt feedback updates recorded.
    pub feedback_updates: u64,
}

/// Complete non-sensitive status payload returned by `GET /api/plugins/perceive/summary`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveSummaryResponse {
    /// Canonical plugin identifier (`"perceive"`).
    pub plugin_id: String,
    /// Persisted configuration.
    pub config: PerceiveConfigView,
    /// Live backend status and probe result.
    pub backend: PerceiveBackendStatusView,
    /// Active calibration and conformal thresholds.
    pub calibration: PerceiveCalibrationView,
    /// External artifact manifest and `SHA-256` verification state.
    pub artifact: PerceiveArtifactStatusView,
    /// Live chat-grounding fan-out readiness and delivery counters.
    pub grounding: PerceiveGroundingStatusView,
    /// Cumulative runtime telemetry.
    pub telemetry: PerceiveTelemetryView,
    /// Total perception decisions stored in `plugin_perceive_decisions`.
    pub stored_decisions_count: usize,
}

/// Query parameters for `GET /api/plugins/perceive/decisions`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveDecisionsQuery {
    /// Optional room filter (`>= 1`).
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// Maximum rows to return (`1..=100`, defaults to `20`).
    #[garde(range(min = 1, max = 100))]
    pub limit: Option<usize>,
}

/// Concise persisted dual-track perception decision record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveDecisionView {
    /// Unique decision identifier (`dec:...`).
    pub decision_id: String,
    /// Originating envelope identifier.
    pub envelope_id: String,
    /// Multi-tenant scope (`room:<id>`).
    pub scope: String,
    /// Room identifier parsed from scope, if applicable.
    #[serde(default)]
    pub room_id: Option<i64>,
    /// Unconditional Track B social tone.
    pub social_tone: String,
    /// Unconditional Track B context summary note.
    pub summary_notes: String,
    /// Classified Track A dialogue act, if parsed cleanly.
    #[serde(default)]
    pub dialogue_act: Option<String>,
    /// Classified Track A epistemic modality, if parsed cleanly.
    #[serde(default)]
    pub modality: Option<String>,
    /// 3-way cascade verdict (`accept_local`, `escalate`, or `abstain`).
    pub cascade_action: String,
    /// Calibrated probability in `(0, 1)`.
    pub calibrated_confidence: f64,
    /// Raw decision-token score prior to Platt scaling.
    pub raw_confidence_score: f64,
    /// Semantic `mutation_gate_margin` on `should_mutate_belief`.
    pub mutation_gate_margin: f64,
    /// Verified Track A claims cleared into `GroundHandoff::raw_claims`.
    pub mutated_claims: usize,
    /// Leaked or unverified candidate claims quarantined by the mutation gate.
    pub quarantined_claims: usize,
    /// `true` when the cascade recommended frontier escalation.
    pub requires_escalation: bool,
    /// `true` when GBNF forced-syntax saturation hid lower decision certainty.
    pub saturated: bool,
    /// Observed inference latency in milliseconds, if reported.
    #[serde(default)]
    pub latency_ms: Option<f64>,
    /// UTC timestamp in Unix seconds.
    pub created_at: i64,
}

/// Response returned by `GET /api/plugins/perceive/decisions`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveDecisionsResponse {
    /// Recent dual-track perception decisions, newest first.
    pub decisions: Vec<PerceiveDecisionView>,
}

/// Active proposal supplied to `POST /api/plugins/perceive/analyze`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveOpenProposalInput {
    /// Unique proposal identifier.
    #[garde(length(min = 1, max = 128))]
    pub proposal_id: String,
    /// Proposal author display name.
    #[garde(length(min = 1, max = 128))]
    pub proposer: String,
    /// Proposal message text.
    #[garde(length(min = 1, max = 2_000))]
    pub text: String,
}

/// Request payload for `POST /api/plugins/perceive/analyze`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveAnalyzeRequest {
    /// Target room identifier (defaults to `1`, the main room).
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// Sender display name (defaults to `"Owner"`).
    #[serde(default)]
    #[garde(length(min = 1, max = 128))]
    pub sender_name: Option<String>,
    /// Message text to perceive through the active backend.
    #[garde(length(min = 1, max = 16_000))]
    pub text: String,
    /// Optional open proposals visible for confirmation grounding.
    #[serde(default)]
    #[garde(dive)]
    pub open_proposals: Vec<PerceiveOpenProposalInput>,
    /// Whether to persist the decision into `plugin_perceive_decisions` (defaults to `true`).
    #[serde(default)]
    #[garde(skip)]
    pub persist: Option<bool>,
}

/// Span-verified claim cleared into `GroundHandoff`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveClaimView {
    /// Resolved canonical entity name.
    pub entity: String,
    /// Predicate/attribute key.
    pub attribute: String,
    /// Claimed value.
    pub value: String,
    /// Polarity (`assert` or `retract`).
    pub polarity: String,
    /// Verbatim UTF-8 source quote.
    pub evidence_quote: String,
    /// Start byte offset of `evidence_quote`.
    pub evidence_span_start: usize,
    /// End byte offset of `evidence_quote`.
    pub evidence_span_end: usize,
}

/// Response returned by `POST /api/plugins/perceive/analyze`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveAnalyzeResponse {
    /// Verified perception decision summary.
    pub decision: PerceiveDecisionView,
    /// Verified claims cleared into `GroundHandoff::raw_claims`.
    pub accepted_claims: Vec<PerceiveClaimView>,
    /// Suggested salience bucket for `opensecond-wake`.
    pub wake_category: String,
    /// Model identifier reported by the backend.
    pub model_id: String,
    /// Whether strict GBNF grammar constraints were active.
    pub gbnf_constrained: bool,
}

/// Online Platt feedback update request for `POST /api/plugins/perceive/feedback`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveFeedbackRequest {
    /// Room identifier owning the decision (defaults to `1`).
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// Target decision identifier (`dec:...`).
    #[garde(length(min = 1, max = 128))]
    pub decision_id: String,
    /// Ground-truth outcome (`true` if local perception was accurate).
    #[garde(skip)]
    pub was_correct: bool,
}

/// Updated online Platt calibration state returned by `POST /api/plugins/perceive/feedback`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveFeedbackResponse {
    /// Updated decision identifier.
    pub decision_id: String,
    /// Scope where calibration updated (`room:<id>`).
    pub scope: String,
    /// Recorded outcome label.
    pub was_correct: bool,
    /// Total online feedback updates in this scope.
    pub feedback_count: usize,
    /// Updated Platt slope.
    pub platt_slope: f64,
    /// Updated Platt intercept.
    pub platt_intercept: f64,
}

/// Deterministic dual-track GBNF grammar and Draft 2020-12 JSON Schema returned by
/// `GET /api/plugins/perceive/grammar`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerceiveGrammarResponse {
    /// Wire schema version (`1`).
    pub schema_version: u32,
    /// Recommended model identifier (`perceive-1.7b`).
    pub recommended_model_id: String,
    /// Recommended model release (`v2`).
    pub recommended_model_version: String,
    /// Recommended GGUF quantizations.
    pub recommended_quantizations: Vec<String>,
    /// Always `false` (no model weights bundled in the repository).
    pub weights_bundled: bool,
    /// `llama.cpp` GBNF grammar enforcing `track_b` before `track_a`.
    pub gbnf_grammar: String,
    /// Draft 2020-12 JSON Schema matching `gbnf_grammar`.
    pub json_schema: Value,
}
