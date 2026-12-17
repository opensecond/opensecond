//! Sealed workspace export, atomic restore, primary handover, and streaming migration
//! progress (`/api/workspace/*`).
//!
//! These types define the open-core server-to-server workspace migration and primary-promotion
//! protocol:
//!
//! - `POST /api/workspace/transfer-code`: mint a short-lived, single-use transfer ticket.
//! - `POST /api/workspace/export`: stream an end-to-end AEAD-encrypted workspace archive.
//! - `POST /api/workspace/restore`: decrypt, verify, and atomically restore a workspace archive.
//! - `POST /api/workspace/handover`: sign or complete a primary-role identity handover.
//! - `POST /api/workspace/migrations`: start an asynchronous pull/restore/promote job.
//! - `GET  /api/workspace/migrations/{id}`: read a migration job snapshot.
//! - `GET  /api/workspace/migrations/{id}/events`: stream structured SSE migration progress events.

use std::fmt;

use opensecond_identity::{MachineId, PublicKey, RelayDomain, Signature, UnixMillis};
use serde::{Deserialize, Serialize};

use crate::serde_util::is_false;

/// Current sealed workspace archive manifest format version.
pub const FORMAT_VERSION: u32 = 1;

/// SSE `event:` name for workspace migration progress events.
pub const WORKSPACE_MIGRATION_EVENT: &str = "migration";

/// Wire content type of a sealed encrypted workspace bundle.
pub const WORKSPACE_BUNDLE_CONTENT_TYPE: &str = "application/octet-stream";

/// Optional request header carrying the single-use transfer code or redeem token.
pub const TRANSFER_CODE_HEADER: &str = "x-workspace-transfer-code";

/// Request header carrying the base64url 32-byte transfer AEAD key for direct restore uploads.
pub const TRANSFER_KEY_HEADER: &str = "x-workspace-transfer-key";

/// Optional request header (`"true"` / `"1"`) asking restore to replace `machine.key` when
/// included in the archive.
pub const RESTORE_MACHINE_KEY_HEADER: &str = "x-workspace-restore-machine-key";

/// Response header carrying the 16-hex-character key fingerprint bound to a transfer bundle.
pub const FINGERPRINT_HEADER: &str = "x-workspace-fingerprint";

/// Placeholder printed in `Debug` output instead of secret values.
struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("..")
    }
}

const fn default_true() -> bool {
    true
}

/// `POST /api/workspace/transfer-code`: options for minting a single-use workspace transfer code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct TransferCodeRequest {
    /// Ticket lifetime in seconds (`60..=3600`); defaults to `600` (10 minutes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 60, max = 3600)))]
    pub ttl_seconds: Option<u64>,
    /// Whether the exported archive should include the server's `machine.key` continuity envelope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub include_machine_key: Option<bool>,
    /// Optional `http://` or `https://` reachability override advertised in the response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::runner_url_opt)))]
    pub source_url: Option<String>,
}

/// `POST /api/workspace/transfer-code`: minted single-use transfer ticket bound to an
/// ephemeral AEAD transfer key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TransferCodeResponse {
    /// Single-use high-entropy transfer code (`oswt_...`).
    pub code: String,
    /// When the transfer code expires (RFC 3339 UTC timestamp).
    pub expires_at: String,
    /// Reachable URL of the source server for pulling the sealed bundle.
    pub source_url: String,
    /// Source server's machine id, if configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_machine_id: Option<String>,
    /// Key confirmation fingerprint (first 16 lowercase hex chars of the key digest).
    pub fingerprint: String,
    /// Whether the export bound to this ticket includes `machine.key`.
    #[serde(default)]
    pub include_machine_key: bool,
}

impl fmt::Debug for TransferCodeResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransferCodeResponse")
            .field("code", &Redacted)
            .field("expires_at", &self.expires_at)
            .field("source_url", &self.source_url)
            .field("source_machine_id", &self.source_machine_id)
            .field("fingerprint", &self.fingerprint)
            .field("include_machine_key", &self.include_machine_key)
            .finish()
    }
}

/// `POST /api/workspace/export`: authenticate either with a domain-separated `redeemToken`
/// (derived from the transfer code so the AEAD key never crosses the wire), the raw `code`, or
/// a signed-in owner session with an explicit `transferKey`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct WorkspaceExportRequest {
    /// Domain-separated redeem token (base64url without padding) derived from the transfer code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub redeem_token: Option<String>,
    /// Transfer code (`oswt_...`) for callers that do not pre-derive `redeemToken`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub code: Option<String>,
    /// Explicit base64url-encoded 32-byte AEAD transfer key (requires a signed-in device session).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub transfer_key: Option<String>,
    /// Whether to include `machine.key` when exporting with an explicit `transferKey`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub include_machine_key: Option<bool>,
}

impl fmt::Debug for WorkspaceExportRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceExportRequest")
            .field(
                "redeem_token",
                &self.redeem_token.as_ref().map(|_| Redacted),
            )
            .field("code", &self.code.as_ref().map(|_| Redacted))
            .field(
                "transfer_key",
                &self.transfer_key.as_ref().map(|_| Redacted),
            )
            .field("include_machine_key", &self.include_machine_key)
            .finish()
    }
}

/// One file entry inside a verified [`WorkspaceManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkspaceManifestEntry {
    /// Archive-relative POSIX path (`opensecond.db`, `data/...`, `secrets/...`, `identity/...`).
    pub path: String,
    /// Uncompressed file length in bytes.
    pub size: u64,
    /// Lowercase hex SHA-256 digest of the file bytes.
    pub sha256: String,
}

/// Integrity manifest embedded inside every sealed workspace export bundle (`manifest.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkspaceManifest {
    /// Manifest format version ([`FORMAT_VERSION`]).
    pub format_version: u32,
    /// When the bundle was created (RFC 3339 UTC timestamp).
    pub created_at: String,
    /// Machine id of the exporting server, if configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_machine_id: Option<String>,
    /// Whether `identity/machine.key` was bundled.
    #[serde(default)]
    pub includes_machine_key: bool,
    /// Sorted list of every verified payload file inside the archive.
    pub entries: Vec<WorkspaceManifestEntry>,
    /// Sum of uncompressed byte sizes across all listed entries.
    pub total_bytes: u64,
    /// Deterministic SHA-256 digest computed over all manifest entries.
    pub sha256: String,
}

/// `POST /api/workspace/restore`: result of an atomic workspace restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkspaceRestoreResponse {
    /// Always `true` when the atomic swap succeeded.
    pub restored: bool,
    /// Verified manifest from the restored bundle.
    pub manifest: WorkspaceManifest,
    /// Whether `machine.key` was replaced from the archive.
    pub machine_key_restored: bool,
    /// Whether a server restart is required for live in-memory pools to pick up the restored state.
    pub restart_required: bool,
}

/// Action requested of `POST /api/workspace/handover`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum HandoverAction {
    /// Authorize primary identity handover by signing `opensecond key handover v1`.
    #[default]
    Sign,
    /// Persist local demotion to `runner` role after relay cutover succeeds.
    Demote,
}

impl HandoverAction {
    /// Wire label for logging and formatting.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sign => "sign",
            Self::Demote => "demote",
        }
    }
}

impl fmt::Display for HandoverAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `POST /api/workspace/handover`: sign or commit primary-role handover on the source primary.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct WorkspaceHandoverRequest {
    /// Whether to sign the handover statement (`sign`) or mark the source demoted (`demote`).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub action: HandoverAction,
    /// Single-use domain-separated `handoverToken` (`sign`) or `demoteToken` (`demote`), base64url.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), custom(crate::rules::one_line))
    )]
    pub token: String,
    /// Ed25519 public key of the promoted target primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub target_public_key: PublicKey,
    /// Optional relay domain context for the handover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub relay_domain: Option<RelayDomain>,
    /// Timestamp covered by the `opensecond key handover v1` signature.
    #[cfg_attr(feature = "openapi", schema(value_type = u64))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub time: UnixMillis,
}

impl fmt::Debug for WorkspaceHandoverRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceHandoverRequest")
            .field("action", &self.action)
            .field("token", &Redacted)
            .field("target_public_key", &self.target_public_key)
            .field("relay_domain", &self.relay_domain)
            .field("time", &self.time)
            .finish()
    }
}

/// `POST /api/workspace/handover`: signed handover statement or demotion confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkspaceHandoverResponse {
    /// Machine id of the source primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub old_machine_id: MachineId,
    /// Ed25519 public key of the source primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub old_public_key: PublicKey,
    /// Machine id of the promoted target primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub new_machine_id: MachineId,
    /// Ed25519 public key of the promoted target primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub new_public_key: PublicKey,
    /// Timestamp covered by the handover signature.
    #[cfg_attr(feature = "openapi", schema(value_type = u64))]
    pub time: UnixMillis,
    /// Source primary's signature over `opensecond key handover v1`.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub old_signature: Signature,
    /// `true` once the source server has persisted its demoted `runner` role.
    #[serde(default, skip_serializing_if = "is_false")]
    pub demoted: bool,
}

/// Lifecycle phase of a workspace migration / primary-promotion job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum MigrationPhase {
    /// Validating the transfer code and preparing staging directories.
    Preparing,
    /// Requesting a sealed snapshot export from the source primary.
    Exporting,
    /// Streaming encrypted workspace bytes over the wire.
    Transferring,
    /// Verifying AEAD authenticity, manifest SHA-256 digests, and SQLite integrity.
    Verifying,
    /// Atomically swapping database, data folders, and secrets into live paths.
    Restoring,
    /// Promoting the target to `primary` in the relay directory with signed handover.
    Promoting,
    /// Demoting the previous primary to `runner` role.
    DemotingSource,
    /// Migration and promotion succeeded cleanly.
    Completed,
    /// Migration failed before altering live state.
    Failed,
    /// Migration failed after swap and cleanly restored the previous state.
    RolledBack,
}

impl MigrationPhase {
    /// Whether no further phase transitions can happen for the job.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::RolledBack)
    }

    /// Lowercase wire name for this phase.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Exporting => "exporting",
            Self::Transferring => "transferring",
            Self::Verifying => "verifying",
            Self::Restoring => "restoring",
            Self::Promoting => "promoting",
            Self::DemotingSource => "demoting_source",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::RolledBack => "rolled_back",
        }
    }
}

impl fmt::Display for MigrationPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `POST /api/workspace/migrations`: start pulling a sealed workspace bundle from `sourceUrl`
/// and optionally promote this server to `primary`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct StartMigrationRequest {
    /// Single-use transfer code (`oswt_...` or `<url>#oswt_...`).
    #[cfg_attr(
        feature = "validate",
        garde(
            custom(crate::rules::not_blank),
            custom(crate::rules::one_line),
            length(chars, min = 8, max = 2048)
        )
    )]
    pub code: String,
    /// Base URL of the source primary server (`http://...` or `https://...`).
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::runner_url)))]
    pub source_url: String,
    /// Whether to perform relay primary promotion and old-primary demotion after restore.
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub promote_primary: bool,
    /// Whether to replace this server's `machine.key` if included in the archive.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub restore_machine_key: bool,
    /// Optional relay account directory base URL (`https://<relay-domain>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::runner_url_opt)))]
    pub directory_url: Option<String>,
    /// Optional relay domain for signed handover verification when promoting via directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub relay_domain: Option<RelayDomain>,
    /// Optional account bearer token for directory promotion calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub account_token: Option<String>,
}

impl fmt::Debug for StartMigrationRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartMigrationRequest")
            .field("code", &Redacted)
            .field("source_url", &self.source_url)
            .field("promote_primary", &self.promote_primary)
            .field("restore_machine_key", &self.restore_machine_key)
            .field("directory_url", &self.directory_url)
            .field("relay_domain", &self.relay_domain)
            .field(
                "account_token",
                &self.account_token.as_ref().map(|_| Redacted),
            )
            .finish()
    }
}

/// Snapshot of a workspace migration / promotion job (`GET /api/workspace/migrations/{id}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkspaceMigrationJob {
    /// Job identifier (`mig_...`).
    pub id: String,
    /// Current phase of the migration.
    pub phase: MigrationPhase,
    /// Encrypted payload bytes transferred so far.
    pub bytes_transferred: u64,
    /// Total bytes known once transfer completes (or from headers when available).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// Human-readable status summary for the current phase.
    pub message: String,
    /// Source server URL.
    pub source_url: String,
    /// Source primary machine id, once discovered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_machine_id: Option<String>,
    /// Target machine id, if configured on this server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_machine_id: Option<String>,
    /// Whether primary promotion was requested.
    pub promote_primary: bool,
    /// When the job started (RFC 3339 UTC timestamp).
    pub started_at: String,
    /// When the job last changed state (RFC 3339 UTC timestamp).
    pub updated_at: String,
    /// When the job reached a terminal phase, if finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// Error summary if the job entered `failed` or `rolled_back`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Verified archive manifest once verification completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<WorkspaceManifest>,
}

/// One streamed SSE event emitted by `GET /api/workspace/migrations/{id}/events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkspaceMigrationEvent {
    /// Migration job identifier (`mig_...`).
    pub id: String,
    /// Strictly increasing event sequence number starting at `1`.
    pub seq: u64,
    /// Phase reported by this event.
    pub phase: MigrationPhase,
    /// Encrypted bytes transferred at the time of this event.
    pub bytes_transferred: u64,
    /// Total payload bytes, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// Human-readable phase progress message.
    pub message: String,
    /// When this event was emitted (RFC 3339 UTC timestamp).
    pub timestamp: String,
    /// Failure description when `phase` is `failed` or `rolled_back`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_phase_terminal_and_wire_names() {
        assert_eq!(
            serde_json::to_string(&MigrationPhase::DemotingSource).unwrap(),
            "\"demoting_source\""
        );
        assert_eq!(
            serde_json::to_string(&MigrationPhase::RolledBack).unwrap(),
            "\"rolled_back\""
        );
        assert!(MigrationPhase::Completed.is_terminal());
        assert!(MigrationPhase::Failed.is_terminal());
        assert!(MigrationPhase::RolledBack.is_terminal());
        assert!(!MigrationPhase::Preparing.is_terminal());
        assert!(!MigrationPhase::Transferring.is_terminal());
        assert!(!MigrationPhase::Promoting.is_terminal());
    }

    #[test]
    fn secret_bearing_dtos_redact_secrets_in_debug() {
        let code_resp = TransferCodeResponse {
            code: "oswt_super_secret_code_123456".to_owned(),
            expires_at: "2026-12-17T12:00:00Z".to_owned(),
            source_url: "https://source.example.com".to_owned(),
            source_machine_id: None,
            fingerprint: "0123456789abcdef".to_owned(),
            include_machine_key: false,
        };
        assert!(!format!("{code_resp:?}").contains("oswt_super_secret"));

        let export_req = WorkspaceExportRequest {
            redeem_token: Some("secret_redeem_tok".to_owned()),
            code: Some("secret_raw_code".to_owned()),
            transfer_key: Some("secret_aead_key".to_owned()),
            include_machine_key: None,
        };
        let debug_export = format!("{export_req:?}");
        assert!(!debug_export.contains("secret_redeem_tok"));
        assert!(!debug_export.contains("secret_raw_code"));
        assert!(!debug_export.contains("secret_aead_key"));

        let start_req = StartMigrationRequest {
            code: "oswt_super_secret_code_123456".to_owned(),
            source_url: "https://source.example.com".to_owned(),
            promote_primary: true,
            restore_machine_key: false,
            directory_url: None,
            relay_domain: None,
            account_token: Some("bearer_secret_token".to_owned()),
        };
        let debug_start = format!("{start_req:?}");
        assert!(!debug_start.contains("oswt_super_secret"));
        assert!(!debug_start.contains("bearer_secret_token"));
    }
}
