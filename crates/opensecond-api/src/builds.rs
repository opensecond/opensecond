//! The newest build of the app per platform: the state's `builds`, and the release step's
//! report of a build a store has ready, `POST /api/settings` with
//! `{ "build": { "platform": "ios" | "mac", "number": 12 } }`.
//!
//! An app older than its platform's build offers the update ("Build N is ready"). A report only
//! ever moves a platform's number up. It is [`crate::settings::SettingsRequest`]'s `build`; a
//! refused report is 400 with `{ ok: false, error }`, a taken one answers like every
//! `/api/settings` change ([`crate::settings::SettingsReply`]).

use serde::{Deserialize, Serialize};

/// The newest build reported per platform: `null` where none was. The server writes
/// both fields always.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LatestBuilds {
    /// The phone app's newest build.
    #[serde(default)]
    pub ios: Option<u32>,
    /// The desktop app's newest build.
    #[serde(default)]
    pub mac: Option<u32>,
}

/// A platform builds are reported for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum BuildPlatform {
    /// The phone app.
    Ios,
    /// The desktop app.
    Mac,
}

/// Build `number` is ready on `platform`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BuildReport {
    /// Where.
    pub platform: BuildPlatform,
    /// Which build: a whole number from 1.
    #[cfg_attr(feature = "openapi", schema(minimum = 1, maximum = 2_147_483_647))]
    pub number: u32,
}

/// Platform supported by release build provenance records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ProvenancePlatform {
    /// The iOS app.
    Ios,
    /// The macOS desktop app.
    Mac,
    /// The server binary or container.
    Server,
}

/// Request body for `POST /api/builds/provenance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct RecordBuildProvenanceRequest {
    /// Target platform (`ios`, `mac`, or `server`).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub platform: ProvenancePlatform,
    /// Repository slug (`owner/repo`).
    #[cfg_attr(feature = "validate", garde(length(chars, min = 3, max = 200)))]
    pub repo: String,
    /// Build number or identifier string.
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 64)))]
    pub build_number: String,
    /// Optional marketing version string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 64)))]
    pub version: Option<String>,
    /// Built commit SHA (40 hex chars).
    #[cfg_attr(feature = "validate", garde(length(chars, min = 40, max = 40)))]
    pub commit_sha: String,
    /// Optional previous/parent release commit SHA (40 hex chars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 40, max = 40)))]
    pub parent_commit_sha: Option<String>,
    /// Commit SHAs included since the previous release (each 40 hex chars, max 2000).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub commit_shas: Vec<String>,
    /// Optional git release tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 128)))]
    pub release_tag: Option<String>,
    /// Build publication timestamp (RFC 3339).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub published_at: crate::time::Timestamp,
    /// Optional provenance source identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 128)))]
    pub source: Option<String>,
}

/// Persisted release build provenance record returned by `POST /api/builds/provenance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReleaseBuildView {
    /// Row identifier.
    pub id: i64,
    /// Target platform.
    pub platform: ProvenancePlatform,
    /// Canonical lowercase repository slug (`owner/repo`).
    pub repo: String,
    /// Build number or identifier string.
    pub build_number: String,
    /// Optional marketing version string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Built commit SHA (40 lowercase hex chars).
    pub commit_sha: String,
    /// Optional previous/parent release commit SHA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_commit_sha: Option<String>,
    /// Optional git release tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_tag: Option<String>,
    /// Publication timestamp.
    pub published_at: crate::time::Timestamp,
    /// Source identifier.
    pub source: String,
    /// Number of unique commit SHAs indexed for this build.
    pub commit_count: u32,
}

/// Response body for `POST /api/builds/provenance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RecordBuildProvenanceResponse {
    /// Recorded release build provenance row.
    pub build: ReleaseBuildView,
    /// True when a new build row was created; false on idempotent replay.
    pub created: bool,
    /// Work item thread IDs (including propagated parents) linked to this build.
    pub matched_thread_ids: Vec<crate::ids::RoomId>,
    /// Number of `in_build` evidence rows inserted or updated.
    pub linked_evidence_count: u32,
}
