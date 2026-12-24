//! Narrow kernel host bridge for the built-in **Report to Ops** plugin (`ADR 0042`).
//!
//! Keeps `opensecond-plugin-ops` isolated from core SQL tables: the kernel resolves target Ops
//! rooms, gathers privacy-checked message forensics, posts the incident card (waking `#ops`),
//! and atomically updates incident + receipt blocks with live SSE pushes.

use futures_util::future::BoxFuture;
use opensecond_api::ops::{
    IncidentContextMessage, IncidentLinkedWork, IncidentReportBlock, IncidentRuntimeMeta,
    IncidentSourceMeta, OpsReportReceiptBlock,
};
use opensecond_core::{MessageId, RoomId, SpaceId};

/// Typed errors returned by [`OpsReportHost`] so plugin HTTP routes map status codes accurately.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OpsHostError {
    /// Caller or target room violates a privacy/isolation boundary (`403 Forbidden`).
    #[error("{0}")]
    Forbidden(String),
    /// Invalid request or target room configuration (`400 Bad Request`).
    #[error("{0}")]
    Invalid(String),
    /// Requested message or room does not exist (`404 Not Found`).
    #[error("{0}")]
    NotFound(String),
    /// Unexpected kernel/storage failure (`500 Internal Server Error`).
    #[error("{0}")]
    Internal(String),
}

/// Resolved destination `#ops` room metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpsTargetRoom {
    /// Owning room id.
    pub room_id: RoomId,
    /// Display room name (e.g. `"ops"`).
    pub room_name: String,
    /// Owning Space id.
    pub space_id: SpaceId,
    /// Owning Space display name.
    pub space_name: String,
    /// Designated lead agent id on the room, when configured.
    pub lead_agent_id: Option<String>,
}

/// Server-collected forensics snapshot for a single source message.
#[derive(Clone, PartialEq, Eq)]
pub struct CollectedMessageForensics {
    /// Source message and room/Space metadata (with redacted excerpt).
    pub source: IncidentSourceMeta,
    /// Turn runtime metadata (`run_id`, `session_id`, `model`, `driver`, `machine`, `trace_steps`).
    /// `None` for human-authored and event messages.
    pub runtime: Option<IncidentRuntimeMeta>,
    /// Linked task or bounded thread metadata, when available.
    pub linked: Option<IncidentLinkedWork>,
    /// Up to 3 masked preceding messages from the same source room, oldest first.
    pub context: Vec<IncidentContextMessage>,
    /// Internal-only raw source message text used strictly to classify redaction mismatches.
    pub raw_excerpt: String,
    /// Internal-only raw preceding message texts `(message_id, text)` for redaction classification.
    pub raw_context_excerpts: Vec<(i64, String)>,
}

impl std::fmt::Debug for CollectedMessageForensics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollectedMessageForensics")
            .field("source", &self.source)
            .field("runtime", &self.runtime)
            .field("linked", &self.linked)
            .field("context", &self.context)
            .field("raw_context_len", &self.raw_context_excerpts.len())
            .finish_non_exhaustive()
    }
}

/// Command handed to [`OpsReportHost::post_incident_and_receipt`] once validation succeeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostIncidentRequest {
    /// Target `#ops` room id.
    pub target_room_id: RoomId,
    /// Source message's room id.
    pub source_room_id: RoomId,
    /// Source message id receiving the quiet receipt pill.
    pub source_message_id: MessageId,
    /// Scannable fallback Markdown stored as the `#ops` message body.
    pub fallback_markdown: String,
    /// Structured incident card attached to the `#ops` message.
    pub incident: IncidentReportBlock,
    /// Quiet receipt pill attached to (or replacing the previous resolved receipt on) the source message.
    pub receipt_template: OpsReportReceiptBlock,
}

/// Command handed to [`OpsReportHost::update_incident_and_receipt`] when status changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateIncidentStatusRequest {
    /// Target `#ops` room id.
    pub target_room_id: RoomId,
    /// Incident card message id inside `#ops`.
    pub report_message_id: MessageId,
    /// Source message's room id.
    pub source_room_id: RoomId,
    /// Source message id carrying the receipt pill.
    pub source_message_id: MessageId,
    /// Updated incident card payload.
    pub incident: IncidentReportBlock,
    /// Updated receipt pill payload.
    pub receipt: OpsReportReceiptBlock,
}

/// Identifiers returned once the `#ops` card and source receipt pill are persisted and published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostedIncidentResult {
    /// Newly created incident message id inside `#ops`.
    pub report_message_id: MessageId,
    /// Finalized receipt pill attached to the source message.
    pub receipt: OpsReportReceiptBlock,
}

/// Capability-gated kernel bridge injected into `opensecond-plugin-ops`.
pub trait OpsReportHost: Send + Sync + std::fmt::Debug {
    /// Resolves the destination Ops channel in priority order: explicit override, configured
    /// room id, then auto-discovery (`lead_agent_id == "ops"`, else lowercase name `"ops"`).
    ///
    /// Returns [`OpsHostError::Forbidden`] if an explicit room is a family room, or
    /// [`OpsHostError::Invalid`] if an explicit room does not exist or is archived.
    fn resolve_target_room(
        &self,
        explicit: Option<RoomId>,
        configured: Option<RoomId>,
    ) -> BoxFuture<'_, Result<Option<OpsTargetRoom>, OpsHostError>>;

    /// Collects privacy-checked forensics for `message_id` and up to `context_limit` preceding
    /// messages from the same room.
    ///
    /// Returns `Ok(None)` when `message_id` does not exist, [`OpsHostError::Forbidden`] for
    /// family/dark rooms, and [`OpsHostError::Invalid`] if the source message already carries an
    /// `incident_report` block.
    fn collect_forensics(
        &self,
        message_id: MessageId,
        context_limit: usize,
    ) -> BoxFuture<'_, Result<Option<CollectedMessageForensics>, OpsHostError>>;

    /// Posts the incident card into `req.target_room_id` (waking the Ops teammate cleanly even
    /// when busy), attaches or replaces the receipt pill onto `req.source_message_id`, and
    /// publishes live updates for both messages.
    fn post_incident_and_receipt(
        &self,
        req: PostIncidentRequest,
    ) -> BoxFuture<'_, Result<PostedIncidentResult, OpsHostError>>;

    /// Atomically updates both the `#ops` incident card block and the source message's receipt
    /// block inside one database transaction, then publishes live SSE updates for both messages.
    fn update_incident_and_receipt(
        &self,
        req: UpdateIncidentStatusRequest,
    ) -> BoxFuture<'_, Result<(), OpsHostError>>;

    /// Resolves the workspace owner's real display name, if configured.
    fn owner_display_name(&self) -> BoxFuture<'_, Result<Option<String>, OpsHostError>> {
        Box::pin(async { Ok(None) })
    }

    /// Resolves an agent's display name by configured agent id, if present.
    fn agent_display_name(
        &self,
        _agent_id: &str,
    ) -> BoxFuture<'_, Result<Option<String>, OpsHostError>> {
        Box::pin(async { Ok(None) })
    }
}
