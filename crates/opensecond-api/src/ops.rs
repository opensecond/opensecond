//! Wire contract for **Report to Ops** (`/api/plugins/ops/*`) and the structured
//! [`crate::chat::MessageBlock::IncidentReport`] and [`crate::chat::MessageBlock::OpsReportReceipt`]
//! message blocks.

use serde::{Deserialize, Serialize};

use crate::ids::{ConfiguredAgentId, MessageId, RoomId, TaskId};
use crate::open_enum::open_enum;
use crate::time::Timestamp;

/// Maximum length of an optional report note on the wire.
pub const OPS_NOTE_MAX_CHARS: usize = 280;

/// Maximum length of an optional resolution note on the wire.
pub const OPS_RESOLUTION_MAX_CHARS: usize = 280;

/// Maximum length of an optional client telemetry field on the wire.
pub const OPS_TELEMETRY_MAX_CHARS: usize = 64;

open_enum! {
    /// Lifecycle status of a reported incident tracked in `#ops`.
    #[derive(Default)]
    pub enum OpsReportStatus {
        /// Newly reported, waiting for or starting Ops triage.
        #[default]
        Open = "open",
        /// Actively being diagnosed by Ops or Architect.
        Investigating = "investigating",
        /// Mitigated or resolved.
        Resolved = "resolved",
    }
}

/// Optional client-side runtime telemetry attached at report time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct OpsClientTelemetry {
    /// Client app version (e.g. `"0.1.0-alpha.21"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub app_version: Option<String>,
    /// Client platform (e.g. `"ios"`, `"android"`, `"darwin"`, `"linux"`, `"win32"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub platform: Option<String>,
    /// Observed network state captured at tap time (`"online"`, `"no_internet"`, `"offline"`, `"degraded"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub network_state: Option<String>,
    /// Active transport (`"direct"`, `"relay"`, `"fallback"`, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub transport: Option<String>,
}

/// `GET /api/plugins/ops/config` and `PUT /api/plugins/ops/config` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OpsConfigResponse {
    /// Whether a target Ops channel is currently explicitly configured in plugin storage.
    pub configured: bool,
    /// Resolved target Ops channel id, if configured or auto-discovered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_room_id: Option<RoomId>,
    /// Display name of the resolved target Ops channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_room_name: Option<String>,
    /// Space id owning the resolved target Ops channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_space_id: Option<i64>,
    /// Display name of the Space owning the resolved target Ops channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_space_name: Option<String>,
    /// Designated lead agent id on the target Ops channel, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_agent_id: Option<ConfiguredAgentId>,
}

/// `PUT /api/plugins/ops/config` request body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct OpsConfigUpdateRequest {
    /// Target owner Ops channel id, or `null` to clear the explicit override and use auto-discovery.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub target_room_id: Option<RoomId>,
}

/// Source message metadata captured server-side for an incident report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IncidentSourceMeta {
    /// Owning Space id.
    pub space_id: i64,
    /// Owning Space display name.
    pub space_name: String,
    /// Source room or bounded thread room id.
    pub room_id: RoomId,
    /// Source room display name.
    pub room_name: String,
    /// Source room kind (`"direct"`, `"ongoing"`, `"bounded"`).
    pub room_kind: String,
    /// Reported message id.
    pub message_id: MessageId,
    /// Timestamp when the reported message was created.
    pub message_at: Timestamp,
    /// Author kind (`"owner"`, `"assistant"`, `"event"`).
    pub author_kind: String,
    /// Human-readable author label.
    pub author_label: String,
    /// Configured agent id when authored by an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_agent_id: Option<ConfiguredAgentId>,
    /// Whether the reported message was authored by a guest participant.
    #[serde(default)]
    pub author_is_guest: bool,
    /// Masked, truncated message text excerpt (exact text previewed and sent).
    pub excerpt: String,
    /// Client deep link jumping back to the reported message.
    pub deep_link: String,
}

/// Runtime forensics captured server-side for the reported message's turn.
///
/// Omits account identifiers so account names/emails are never echoed on incident cards.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IncidentRuntimeMeta {
    /// Run row id linked to the message, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<i64>,
    /// Runtime session id (from `message_traces`, `room_turn_usage`, or `runs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Active model identifier at that turn, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Active driver/runtime kind (e.g. `"claude"`, `"acp"`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    /// Machine or runner name that executed the turn, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// Number of tool steps recorded in the message's trace, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_steps: Option<u32>,
}

/// Linked thread or task metadata attached to an incident report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IncidentLinkedWork {
    /// Linked task id, when the source room or run belongs to a task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// Linked task display key (e.g. `"TASK-42"`), when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_key: Option<String>,
    /// Linked task title, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_title: Option<String>,
    /// Linked task status word, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_status: Option<String>,
    /// Linked bounded thread room id (either the source room or an anchored child thread).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_room_id: Option<RoomId>,
    /// Parent room id when the source room is a bounded thread or child room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_room_id: Option<RoomId>,
    /// Parent room display name, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_room_name: Option<String>,
}

/// One masked preceding message captured from the same source room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IncidentContextMessage {
    /// Preceding message id.
    pub message_id: MessageId,
    /// When the preceding message was created.
    pub at: Timestamp,
    /// Author kind (`"owner"`, `"assistant"`, `"event"`).
    pub author_kind: String,
    /// Human-readable author label.
    pub author_label: String,
    /// Configured agent id when authored by an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_agent_id: Option<ConfiguredAgentId>,
    /// Masked, truncated message text excerpt.
    pub excerpt: String,
}

/// Structured incident card attached to the message posted into `#ops`
/// ([`crate::chat::MessageBlock::IncidentReport`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IncidentReportBlock {
    /// Report identifier assigned by the Ops plugin.
    pub report_id: i64,
    /// Current lifecycle status.
    pub status: OpsReportStatus,
    /// Timestamp when the server received the report (authoritative ordering).
    pub reported_at: Timestamp,
    /// Optional client-captured timestamp when the user tapped Report (clamped `<= reportedAt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_reported_at: Option<Timestamp>,
    /// Prior resolved report id when filed via "Report again".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_report_id: Option<i64>,
    /// Who picked up the incident for investigation, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked_up_by: Option<String>,
    /// Timestamp when investigation started, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked_up_at: Option<Timestamp>,
    /// Timestamp when the incident was resolved, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<Timestamp>,
    /// Optional one-line resolution summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    /// Optional masked owner note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Display name of the person who filed this report, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_by: Option<String>,
    /// Captured source message and Space/room provenance.
    pub source: IncidentSourceMeta,
    /// Captured turn runtime metadata (without account names/emails); `null` for human messages.
    #[serde(default)]
    pub runtime: Option<IncidentRuntimeMeta>,
    /// Linked thread or task metadata, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked: Option<IncidentLinkedWork>,
    /// Up to 3 preceding messages from the same source room (empty unless opted in).
    #[serde(default)]
    pub context: Vec<IncidentContextMessage>,
    /// Optional sanitized client telemetry captured at report time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<OpsClientTelemetry>,
}

/// Quiet receipt pill attached to the original reported message
/// ([`crate::chat::MessageBlock::OpsReportReceipt`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OpsReportReceiptBlock {
    /// Report identifier assigned by the Ops plugin.
    pub report_id: i64,
    /// Destination `#ops` room id.
    pub target_room_id: RoomId,
    /// Destination `#ops` room display name.
    pub target_room_name: String,
    /// Message id of the incident card posted inside `#ops`.
    pub report_message_id: MessageId,
    /// Timestamp when the server received the report.
    pub reported_at: Timestamp,
    /// Optional client-captured timestamp when the user tapped Report (clamped `<= reportedAt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_reported_at: Option<Timestamp>,
    /// Prior resolved report id when filed via "Report again".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_report_id: Option<i64>,
    /// Current lifecycle status.
    pub status: OpsReportStatus,
    /// Who picked up the incident for investigation, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked_up_by: Option<String>,
    /// Timestamp when investigation started, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked_up_at: Option<Timestamp>,
    /// Timestamp when the incident was resolved, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<Timestamp>,
    /// Optional one-line resolution summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
}

/// `GET /api/plugins/ops/preview/{message_id}` response showing the exact redacted payload
/// that will be sent before confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OpsReportPreviewResponse {
    /// Resolved target `#ops` room id.
    pub target_room_id: RoomId,
    /// Resolved target `#ops` room display name.
    pub target_room_name: String,
    /// Captured source message metadata with server-redacted `excerpt`.
    pub source: IncidentSourceMeta,
    /// Captured runtime metadata (without account names/emails); `null` for human messages.
    #[serde(default)]
    pub runtime: Option<IncidentRuntimeMeta>,
    /// Linked task/thread metadata, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked: Option<IncidentLinkedWork>,
    /// Exact server-redacted nearby messages attached only if `includeContext` is enabled.
    #[serde(default)]
    pub context: Vec<IncidentContextMessage>,
    /// Count of preceding context messages available to attach (0..=3).
    pub context_count: u32,
    /// Fixed field-list / digest schema version used to compute `previewDigest`.
    #[serde(default)]
    pub digest_version: u32,
    /// Fixed ordered field names hashed for this message's author kind.
    #[serde(default)]
    pub digest_fields: Vec<String>,
    /// Deterministic SHA-256 digest of the previewed redacted payload to verify on send.
    pub preview_digest: String,
    /// Existing latest receipt (active or resolved) for this message in the target room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_report: Option<OpsReportReceiptBlock>,
}

/// Machine-readable reason returned when `POST /api/plugins/ops/reports` rejects with `409`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum OpsPreviewMismatchReason {
    /// The source message text changed since preview or capture.
    MessageChanged,
    /// A secret or key was masked in the user-supplied note.
    NoteRedacted,
    /// A secret or key was masked in the reported source message.
    MessageRedacted,
    /// Nearby context messages or attached metadata changed.
    DetailsChanged,
    /// Client digest schema/field-list version does not match the server.
    VersionMismatch,
}

/// Exact server-redacted payload returned on `409` digest/version mismatch.
///
/// Never includes unredacted text from the source message, note, or context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OpsPreviewMismatchPayload {
    /// Specific reason the report was paused for review.
    pub reason: OpsPreviewMismatchReason,
    /// Server's current digest schema/field-list version.
    pub digest_version: u32,
    /// Server's computed SHA-256 digest over the redacted payload below.
    pub digest: String,
    /// Fixed ordered field-name list hashed by the server.
    pub fields: Vec<String>,
    /// Server-redacted reported message excerpt.
    pub excerpt: String,
    /// Server-redacted optional note (`null` when absent/blank).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Server-redacted nearby messages (empty when `includeContext` is `false`).
    #[serde(default)]
    pub context: Vec<IncidentContextMessage>,
    /// Refreshed redacted preview snapshot so clients can update inline without another round-trip.
    pub preview: OpsReportPreviewResponse,
}

/// Conflict response body returned on `409` from `POST /api/plugins/ops/reports`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OpsReportConflictBody {
    /// Human-readable message describing the conflict.
    pub error: String,
    /// Machine-readable error code (`preview_mismatch`, `version_mismatch`, etc.).
    pub code: String,
    /// Present for `preview_mismatch` and `version_mismatch` with strictly redacted fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<OpsPreviewMismatchPayload>,
}

/// `POST /api/plugins/ops/reports` request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CreateOpsReportRequest {
    /// Message id to report to Ops.
    #[cfg_attr(feature = "validate", garde(dive))]
    pub message_id: MessageId,
    /// Optional explicit destination Ops room id (defaults to configured or auto-discovered `#ops`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub target_room_id: Option<RoomId>,
    /// Optional owner note describing what went wrong (max 280 Unicode scalar values).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 280)))]
    pub note: Option<String>,
    /// Whether to attach the 2-3 preceding same-room context messages (opt-in, default `false`).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub include_context: bool,
    /// Digest schema/field-list version used to compute `previewDigest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub digest_version: Option<u32>,
    /// Shared SHA-256 digest computed over the previewed/submitted payload (required).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 128)))]
    pub preview_digest: Option<String>,
    /// Optional SHA-256 digest of just the reported message excerpt to refine mismatch reasons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 128)))]
    pub excerpt_digest: Option<String>,
    /// Optional client-supplied reporter display name fallback when server owner name is unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub reporter_name: Option<String>,
    /// Client-generated idempotency key for safe offline retries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 128)))]
    pub client_report_id: Option<String>,
    /// Timestamp when the user tapped Report on the client (clamped `<=` server time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub client_reported_at: Option<Timestamp>,
    /// Prior resolved report id when explicitly filing "Report again".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub previous_report_id: Option<i64>,
    /// Optional client runtime telemetry captured at tap time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub telemetry: Option<OpsClientTelemetry>,
}

/// `POST /api/plugins/ops/reports` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateOpsReportResponse {
    /// Always `true` when accepted or deduplicated cleanly.
    pub ok: bool,
    /// `true` when matched by `clientReportId`, active report dedup, or un-reopened resolved report.
    pub already_reported: bool,
    /// Stored Ops report identifier.
    pub report_id: i64,
    /// Destination `#ops` room id.
    pub target_room_id: RoomId,
    /// Destination `#ops` room display name.
    pub target_room_name: String,
    /// Posted incident message id inside `#ops`.
    pub report_message_id: MessageId,
    /// Original reported message's room id.
    pub source_room_id: RoomId,
    /// Original reported message id.
    pub source_message_id: MessageId,
    /// Receipt attached to the source message.
    pub receipt: OpsReportReceiptBlock,
    /// Incident card attached to the `#ops` message.
    pub incident: IncidentReportBlock,
}

/// `PATCH /api/plugins/ops/reports/{report_id}` request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UpdateOpsReportStatusRequest {
    /// Next forward-only lifecycle status (`open -> investigating -> resolved`).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub status: OpsReportStatus,
    /// Who picked up the incident (e.g. `"ops"`, `"owner"`, `"architect"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub picked_up_by: Option<String>,
    /// Optional one-line resolution summary (max 280 chars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 280)))]
    pub resolution: Option<String>,
}

/// `PATCH /api/plugins/ops/reports/{report_id}` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UpdateOpsReportStatusResponse {
    /// Always `true` when the transition committed.
    pub ok: bool,
    /// Updated report identifier.
    pub report_id: i64,
    /// New lifecycle status.
    pub status: OpsReportStatus,
    /// Updated receipt block on the source message.
    pub receipt: OpsReportReceiptBlock,
    /// Updated incident block inside `#ops`.
    pub incident: IncidentReportBlock,
}

/// Query parameters for `GET /api/plugins/ops/reports`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
pub struct OpsReportListQuery {
    /// Maximum rows to return (default 50, capped at 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Optional filter matching a single source `messageId`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageId>,
}

/// Summary record returned by `GET /api/plugins/ops/reports`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OpsReportListItem {
    /// Report identifier.
    pub report_id: i64,
    /// Source room id.
    pub source_room_id: RoomId,
    /// Source message id.
    pub source_message_id: MessageId,
    /// Destination `#ops` room id.
    pub target_room_id: RoomId,
    /// Destination `#ops` room display name.
    pub target_room_name: String,
    /// Incident message id inside `#ops`.
    pub report_message_id: MessageId,
    /// Current lifecycle status.
    pub status: OpsReportStatus,
    /// Timestamp when reported (server-received).
    pub reported_at: Timestamp,
    /// Optional client-captured timestamp when the user tapped Report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_reported_at: Option<Timestamp>,
    /// Prior resolved report id when filed via "Report again".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_report_id: Option<i64>,
    /// Who picked up the incident, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked_up_by: Option<String>,
    /// Timestamp when investigation started, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked_up_at: Option<Timestamp>,
    /// Timestamp when resolved, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<Timestamp>,
    /// Optional one-line resolution summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    /// Optional owner note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Display name of the person who filed this report, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_by: Option<String>,
    /// Full structured incident payload.
    pub incident: IncidentReportBlock,
}

/// `GET /api/plugins/ops/reports` response body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OpsReportListResponse {
    /// Matching incident reports, newest first.
    #[serde(default)]
    pub reports: Vec<OpsReportListItem>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::MessageBlock;

    #[test]
    fn ops_status_tolerates_unknown_words() {
        assert_eq!(OpsReportStatus::default(), OpsReportStatus::Open);
        let parsed: OpsReportStatus = serde_json::from_str(r#""mitigated""#).unwrap();
        assert_eq!(parsed, OpsReportStatus::Other("mitigated".to_owned()));
        assert_eq!(
            serde_json::to_string(&OpsReportStatus::Investigating).unwrap(),
            r#""investigating""#
        );
    }

    #[test]
    fn create_request_defaults_include_context_to_false() {
        let req: CreateOpsReportRequest =
            serde_json::from_value(serde_json::json!({ "messageId": 42 })).unwrap();
        assert!(!req.include_context);
        assert_eq!(req.preview_digest, None);
        assert_eq!(req.client_report_id, None);
        assert_eq!(req.client_reported_at, None);
        assert_eq!(req.previous_report_id, None);
    }

    #[test]
    fn incident_and_receipt_blocks_round_trip_through_message_block() {
        let incident = MessageBlock::IncidentReport(Box::new(IncidentReportBlock {
            report_id: 12,
            status: OpsReportStatus::Investigating,
            reported_at: Timestamp::new("2026-12-24T19:30:00.000Z"),
            client_reported_at: Some(Timestamp::new("2026-12-24T19:29:15.000Z")),
            previous_report_id: Some(9),
            picked_up_by: Some("ops".to_owned()),
            picked_up_at: Some(Timestamp::new("2026-12-24T19:31:00.000Z")),
            resolved_at: None,
            resolution: None,
            note: Some("model stalled after switch".to_owned()),
            reported_by: Some("Alex".to_owned()),
            source: IncidentSourceMeta {
                space_id: 2,
                space_name: "OpenSecond".to_owned(),
                room_id: RoomId::new(14),
                room_name: "general".to_owned(),
                room_kind: "ongoing".to_owned(),
                message_id: MessageId::new(900),
                message_at: Timestamp::new("2026-12-24T19:25:00.000Z"),
                author_kind: "assistant".to_owned(),
                author_label: "Lead".to_owned(),
                author_agent_id: Some(ConfiguredAgentId::new("lead")),
                author_is_guest: false,
                excerpt: "Reply cut off".to_owned(),
                deep_link: "opensecond://room/14?message=900".to_owned(),
            },
            runtime: Some(IncidentRuntimeMeta {
                run_id: Some(8),
                session_id: Some("sess-1".to_owned()),
                model: Some("test-model".to_owned()),
                driver: Some("acp".to_owned()),
                machine: Some("runner".to_owned()),
                trace_steps: Some(3),
            }),
            linked: Some(IncidentLinkedWork {
                task_id: Some(TaskId::new(42)),
                task_key: Some("TASK-42".to_owned()),
                task_title: Some("Fix switch".to_owned()),
                task_status: Some("working".to_owned()),
                thread_room_id: Some(RoomId::new(55)),
                parent_room_id: Some(RoomId::new(14)),
                parent_room_name: Some("general".to_owned()),
            }),
            context: vec![IncidentContextMessage {
                message_id: MessageId::new(899),
                at: Timestamp::new("2026-12-24T19:24:00.000Z"),
                author_kind: "owner".to_owned(),
                author_label: "Owner".to_owned(),
                author_agent_id: None,
                excerpt: "try switching now".to_owned(),
            }],
            telemetry: Some(OpsClientTelemetry {
                app_version: Some("0.1.0".to_owned()),
                platform: Some("darwin".to_owned()),
                network_state: Some("online".to_owned()),
                transport: Some("direct".to_owned()),
            }),
        }));

        let receipt = MessageBlock::OpsReportReceipt(Box::new(OpsReportReceiptBlock {
            report_id: 12,
            target_room_id: RoomId::new(20),
            target_room_name: "ops".to_owned(),
            report_message_id: MessageId::new(905),
            reported_at: Timestamp::new("2026-12-24T19:30:00.000Z"),
            client_reported_at: Some(Timestamp::new("2026-12-24T19:29:15.000Z")),
            previous_report_id: Some(9),
            status: OpsReportStatus::Investigating,
            picked_up_by: Some("ops".to_owned()),
            picked_up_at: Some(Timestamp::new("2026-12-24T19:31:00.000Z")),
            resolved_at: None,
            resolution: None,
        }));

        for block in [incident, receipt] {
            let wire = serde_json::to_string(&block).unwrap();
            let decoded: MessageBlock = serde_json::from_str(&wire).unwrap();
            assert_eq!(decoded, block);
            let payload = block.payload_json().unwrap();
            assert_eq!(
                MessageBlock::from_stored(block.kind(), &payload).unwrap(),
                block
            );
        }
    }
}
