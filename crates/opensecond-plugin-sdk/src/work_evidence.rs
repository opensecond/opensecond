// License: PolyForm-Noncommercial-1.0.0

//! Narrow kernel host bridge allowing verified built-in inbound connectors to record external
//! work-item evidence (`ADR 0042` / `ADR 0043`).
//!
//! Never exposed as an MCP tool or granted to external plugins or agents: the kernel always
//! stamps `source_plugin` from the calling plugin's manifest and forces
//! `trust_level = verified_external`.

use futures_util::future::BoxFuture;
use opensecond_api::work_items::{EvidenceKind, EvidenceState};
use opensecond_core::RoomId;
use serde_json::Value;

use crate::error::PluginError;

/// External proof observation submitted by a verified inbound connector plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordEvidenceInput {
    /// Connector connection identifier (used by the kernel to enforce Space containment).
    pub connection_id: String,
    /// Target work-item thread identifier.
    pub thread_id: RoomId,
    /// Evidence kind (`Pr`, `CiSuite`, `Commit`, ...).
    pub kind: EvidenceKind,
    /// Canonical URI identifying the external proof object.
    pub external_uri: String,
    /// Optional external binding key (for example `github:owner/repo#42`).
    pub external_id: Option<String>,
    /// Optional commit SHA (head or merge commit).
    pub commit_sha: Option<String>,
    /// Observed state of the proof object.
    pub state: EvidenceState,
    /// Structured JSON metadata payload (`PrEvidenceMeta`, `CiSuiteEvidenceMeta`, ...).
    pub payload_json: Value,
    /// Observation timestamp in Unix epoch milliseconds.
    pub observed_at_ms: i64,
    /// Deduplication key for the append-only audit event.
    pub idempotency_key: String,
}

/// Active pull-request binding returned for targeted connector reconciliation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivePrBinding {
    /// Bound work-item thread identifier.
    pub thread_id: RoomId,
    /// Canonical repository slug (`owner/repo`).
    pub repo: String,
    /// Pull request number.
    pub pr_number: u64,
    /// Last observed PR head commit SHA, if any.
    pub last_head_sha: Option<String>,
}

/// Outcome returned after recording external work-item evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedEvidenceResult {
    /// Inserted or existing evidence row identifier.
    pub evidence_id: i64,
    /// Resulting canonical lifecycle stage name when the evidence triggered a transition.
    pub transitioned_to: Option<String>,
}

/// Deterministic, Space-scoped lookup parameters for binding a pull request to work items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrBindingLookup {
    /// Connector connection identifier (used to resolve allowed Spaces).
    pub connection_id: String,
    /// Repository slug (`owner/repo`).
    pub repo: String,
    /// Pull request number.
    pub pr_number: u64,
    /// Optional PR head branch name (for example `os/thread-42`).
    pub head_ref: Option<String>,
    /// Optional PR body text (for `OpenSecond-Thread:` trailer or unique `OS-<n>`/`T-<n>` key).
    pub body: Option<String>,
}

/// Pre-ship revert observation matched by the reverted commit SHA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertCommitEvidenceInput {
    /// Connector connection identifier (used to resolve allowed Spaces).
    pub connection_id: String,
    /// Repository slug (`owner/repo`).
    pub repo: String,
    /// 40-hex commit SHA named in `This reverts commit <sha>`.
    pub reverted_commit_sha: String,
    /// Optional commit SHA of the revert commit itself.
    pub revert_commit_sha: Option<String>,
    /// Canonical URI of the revert commit or revert pull request.
    pub external_uri: String,
    /// Observation timestamp in Unix epoch milliseconds.
    pub observed_at_ms: i64,
    /// Deduplication key prefix for per-thread revert audit events.
    pub idempotency_key: String,
}

/// Release build provenance observation submitted by a verified inbound connector (for example
/// on a GitHub `release` webhook).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordReleaseBuildInput {
    /// Connector connection identifier (used by the kernel to enforce Space containment).
    pub connection_id: String,
    /// Target platform (`"ios"`, `"mac"`, or `"server"`).
    pub platform: String,
    /// Canonical repository slug (`owner/repo`).
    pub repo: String,
    /// Build number or release identifier string.
    pub build_number: String,
    /// Optional marketing version string.
    pub version: Option<String>,
    /// Built commit SHA (40 hex chars).
    pub commit_sha: String,
    /// Optional parent/previous release commit SHA.
    pub parent_commit_sha: Option<String>,
    /// Additional commit SHAs included in the release (<= 2000 entries, each 40 hex chars).
    pub commit_shas: Vec<String>,
    /// Optional release tag name.
    pub release_tag: Option<String>,
    /// Publication timestamp in Unix epoch milliseconds.
    pub published_at_ms: i64,
}

/// Capability-gated host bridge implemented by the kernel for verified inbound connectors
/// declaring [`crate::Capability::WriteWorkEvidence`].
pub trait WorkEvidenceSink: Send + Sync + std::fmt::Debug {
    /// Upserts verified external evidence for a work item and evaluates `DoD` atomically.
    fn record_evidence(
        &self,
        input: RecordEvidenceInput,
    ) -> BoxFuture<'_, Result<RecordedEvidenceResult, PluginError>>;

    /// Lists active pull-request bindings registered for `repo`.
    fn list_active_pr_bindings(
        &self,
        repo: &str,
    ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>>;

    /// Finds work-item thread identifiers whose stored evidence references `commit_sha`.
    fn find_work_items_by_commit_sha(
        &self,
        commit_sha: &str,
    ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>>;

    /// Lists active pull-request bindings for `repo` visible to `connection_id`'s allowed Spaces.
    fn list_active_pr_bindings_for_connection(
        &self,
        _connection_id: &str,
        repo: &str,
    ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>> {
        self.list_active_pr_bindings(repo)
    }

    /// Deterministically resolves work items bound to a PR within `lookup.connection_id`'s
    /// allowed Spaces (explicit binding, `os/thread-<id>` branch, trailer, or unique issue key).
    fn resolve_pr_bindings<'a>(
        &'a self,
        _lookup: &'a PrBindingLookup,
    ) -> BoxFuture<'a, Result<Vec<RoomId>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Marks unshipped merged PR evidence matching `input.reverted_commit_sha` as `Reverted`
    /// within `input.connection_id`'s allowed Spaces.
    fn record_revert_by_commit_sha(
        &self,
        _input: RevertCommitEvidenceInput,
    ) -> BoxFuture<'_, Result<Vec<RecordedEvidenceResult>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Returns the most recently published release tag recorded for `(platform, repo)` (excluding
    /// `exclude_tag`), if any, so release webhooks can compare against the previous release.
    fn latest_release_tag<'a>(
        &'a self,
        _platform: &'a str,
        _repo: &'a str,
        _exclude_tag: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, PluginError>> {
        Box::pin(async { Ok(None) })
    }

    /// Records release build provenance and attaches `in_build` evidence to matching work items
    /// strictly within `input.connection_id`'s allowed Spaces. Returns matched thread IDs.
    fn record_release_build(
        &self,
        _input: RecordReleaseBuildInput,
    ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}
