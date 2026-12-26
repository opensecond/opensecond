// License: PolyForm-Noncommercial-1.0.0

//! Kernel implementation of [`WorkEvidenceSink`] backing built-in inbound connectors
//! (`ADR 0042` / `ADR 0043`).
//!
//! Enforces three structural invariants on every call:
//! 1. `source_plugin` is stamped from the calling plugin's verified manifest ID.
//! 2. `trust_level` is forced to [`EvidenceTrustLevel::VerifiedExternal`] (never `VerifiedHuman`).
//! 3. All PR resolution, active-binding listing, and revert-by-SHA lookups are strictly bounded
//!    to the Space bindings of the calling connector connection (defaulting to
//!    [`SpaceId::PERSONAL`] when unbound, matching `ADR 0046`).

use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, OnceLock, Weak};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::work_items::{
    EvidenceKind as ApiEvidenceKind, EvidenceState as ApiEvidenceState,
};
use opensecond_core::work_item::{
    EvidenceDetail, EvidenceKind, EvidenceState, EvidenceTrustLevel, MergeState, WorkRefusal,
    canonicalize_github_repo, extract_unique_issue_key, format_pr_target_ref, parse_thread_trailer,
    parse_worktree_branch_thread_id,
};
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{
    Database, RecordBuildProvenanceInput, RecordEvidenceInput as DbRecordEvidenceInput,
    ReleaseBuildPlatform, WorkItemStoreError,
};
use opensecond_plugin_connections::catalog::Source as ConnectionSource;
use opensecond_plugin_sdk::{
    ActivePrBinding, PluginError, PrBindingLookup, RecordEvidenceInput, RecordReleaseBuildInput,
    RecordedEvidenceResult, RevertCommitEvidenceInput, WorkEvidenceSink,
};
use serde_json::{Value, json};

use crate::app::{AppState, Inner};

/// Fallback [`WorkEvidenceSink`] used when `PluginRegistry` boots without a kernel sink bound.
#[derive(Clone, Copy, Debug, Default)]
pub struct EmptyWorkEvidenceSink;

impl WorkEvidenceSink for EmptyWorkEvidenceSink {
    fn record_evidence(
        &self,
        _input: RecordEvidenceInput,
    ) -> BoxFuture<'_, Result<RecordedEvidenceResult, PluginError>> {
        Box::pin(async {
            Err(PluginError::Internal(
                "work evidence sink not configured by kernel".to_owned(),
            ))
        })
    }

    fn list_active_pr_bindings(
        &self,
        _repo: &str,
    ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>> {
        Box::pin(async {
            Err(PluginError::Internal(
                "work evidence sink not configured by kernel".to_owned(),
            ))
        })
    }

    fn find_work_items_by_commit_sha(
        &self,
        _commit_sha: &str,
    ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>> {
        Box::pin(async {
            Err(PluginError::Internal(
                "work evidence sink not configured by kernel".to_owned(),
            ))
        })
    }
}

/// Kernel host bridge persisting verified external work-item evidence into `WorkItemStore` and
/// cascading Home SSE `v=5` `thread_updated` events to affected threads and parents.
#[derive(Clone, Debug)]
pub struct KernelWorkEvidenceSink {
    db: Database,
    clock: Arc<dyn Clock>,
    source_plugin: String,
    app: Arc<OnceLock<Weak<Inner>>>,
}

impl KernelWorkEvidenceSink {
    /// Creates an unbound sink over `db` and `clock` (call `Self::bind` once [`AppState`] exists).
    #[must_use]
    pub fn new(db: Database, clock: Arc<dyn Clock>) -> Self {
        Self {
            db,
            clock,
            source_plugin: String::new(),
            app: Arc::default(),
        }
    }

    /// Returns a handle scoped to a verified built-in plugin manifest ID.
    #[must_use]
    pub fn for_plugin(&self, plugin_id: impl Into<String>) -> Self {
        Self {
            db: self.db.clone(),
            clock: Arc::clone(&self.clock),
            source_plugin: plugin_id.into(),
            app: Arc::clone(&self.app),
        }
    }

    /// Binds this sink to the weak kernel state without forming an `Arc` cycle.
    pub(crate) fn bind(&self, inner: Weak<Inner>) {
        drop(self.app.set(inner));
    }

    async fn allowed_spaces_for_connection(
        &self,
        connection_id: &str,
    ) -> Result<BTreeSet<SpaceId>, PluginError> {
        let trimmed = connection_id.trim();
        if trimmed.is_empty() {
            return Err(PluginError::ToolInvalid(
                "connection_id must not be empty".to_owned(),
            ));
        }
        let rebac_object =
            ConnectionSource::of(&format!("github:{trimmed}")).map(|src| src.object());
        let legacy_object = format!("connection:github:{trimmed}");
        let bindings = self
            .db
            .connections()
            .bindings()
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        let mut allowed = BTreeSet::new();
        for (object, space_id) in bindings {
            if object == legacy_object || rebac_object.as_deref() == Some(object.as_str()) {
                allowed.insert(space_id);
            }
        }
        if allowed.is_empty() {
            // ADR 0046: an unbound connection is usable from the Personal Space only.
            allowed.insert(SpaceId::PERSONAL);
        }
        Ok(allowed)
    }

    async fn thread_in_allowed_spaces(
        &self,
        thread_id: RoomId,
        allowed_spaces: &BTreeSet<SpaceId>,
    ) -> Result<bool, PluginError> {
        let item = self
            .db
            .work_items()
            .get(thread_id)
            .await
            .map_err(map_store_err)?;
        Ok(item.is_some_and(|wi| allowed_spaces.contains(&wi.space_id)))
    }

    async fn cascade_publish(
        &self,
        thread_id: RoomId,
        parent_id: Option<RoomId>,
        reconciled_parents: &[RoomId],
        change_kind: &str,
    ) {
        let Some(inner) = self.app.get().and_then(Weak::upgrade) else {
            return;
        };
        let mut ids = vec![thread_id];
        if let Some(pid) = parent_id {
            ids.push(pid);
        }
        ids.extend_from_slice(reconciled_parents);
        AppState::from_inner(inner)
            .work_items()
            .cascade_publish(&ids, change_kind)
            .await;
    }

    fn require_source_plugin(&self) -> Result<&str, PluginError> {
        let trimmed = self.source_plugin.trim();
        if trimmed.is_empty() {
            return Err(PluginError::Internal(
                "work evidence sink missing manifest source_plugin identity".to_owned(),
            ));
        }
        Ok(trimmed)
    }
}

struct RevertContext<'a> {
    source_plugin: &'a str,
    canonical_repo: &'a str,
    reverted_sha: &'a str,
    observed_at: Timestamp,
    idempotency_key: &'a str,
    input: &'a RevertCommitEvidenceInput,
}

impl KernelWorkEvidenceSink {
    fn pr_evidence_matches_revert(
        pr_ev: &opensecond_db::StoredWorkEvidence,
        reverted_sha: &str,
        canonical_repo: &str,
    ) -> bool {
        if pr_ev.kind != EvidenceKind::Pr || pr_ev.state != EvidenceState::Merged {
            return false;
        }
        let sha_matches = pr_ev
            .commit_sha
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(reverted_sha))
            || matches!(
                &pr_ev.detail,
                EvidenceDetail::Pr(info)
                    if info
                        .merge_commit_sha
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(reverted_sha))
            );
        if !sha_matches {
            return false;
        }
        match &pr_ev.detail {
            EvidenceDetail::Pr(info) => {
                canonicalize_github_repo(&info.repo).is_some_and(|r| r == canonical_repo)
            }
            _ => true,
        }
    }

    async fn revert_matching_pr_evidence_for_thread(
        &self,
        ctx: &RevertContext<'_>,
        thread_id: RoomId,
        parent_thread_id: Option<RoomId>,
    ) -> Result<Vec<RecordedEvidenceResult>, PluginError> {
        let evidence_rows = self
            .db
            .work_items()
            .list_evidence(thread_id)
            .await
            .map_err(map_store_err)?;
        let mut results = Vec::new();
        for pr_ev in evidence_rows {
            if !Self::pr_evidence_matches_revert(&pr_ev, ctx.reverted_sha, ctx.canonical_repo) {
                continue;
            }
            let mut payload = serde_json::from_str::<Value>(&pr_ev.payload_json)
                .ok()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("repo".to_owned(), json!(ctx.canonical_repo));
                obj.insert(
                    "mergeState".to_owned(),
                    json!(MergeState::Reverted.as_str()),
                );
                obj.insert("confirmedBy".to_owned(), json!("github"));
                obj.insert("revertedByUri".to_owned(), json!(ctx.input.external_uri));
                if let Some(ref revert_sha) = ctx.input.revert_commit_sha {
                    obj.insert("revertCommitSha".to_owned(), json!(revert_sha));
                }
            }

            let per_thread_key = format!(
                "{}:thread-{}:ev-{}",
                ctx.idempotency_key,
                thread_id.get(),
                pr_ev.id
            );
            let record_res = self
                .db
                .work_items()
                .record_evidence(
                    DbRecordEvidenceInput {
                        thread_id,
                        kind: EvidenceKind::Pr,
                        external_uri: pr_ev.external_uri,
                        external_id: pr_ev.external_id,
                        commit_sha: pr_ev.commit_sha,
                        state: EvidenceState::Reverted,
                        trust_level: EvidenceTrustLevel::VerifiedExternal,
                        source_plugin: ctx.source_plugin.to_owned(),
                        payload_json: payload,
                        observed_at: ctx.observed_at.max(pr_ev.observed_at),
                        idempotency_key: Some(per_thread_key),
                        auto_advance: true,
                    },
                    self.clock.now(),
                )
                .await;
            match record_res {
                Ok(outcome) => {
                    if !outcome.stale_ignored {
                        let change_kind = if outcome.transitioned_to.is_some() {
                            "status"
                        } else {
                            "evidence"
                        };
                        self.cascade_publish(
                            thread_id,
                            parent_thread_id,
                            &outcome.reconciled_parents,
                            change_kind,
                        )
                        .await;
                    }
                    results.push(RecordedEvidenceResult {
                        evidence_id: outcome.evidence.id,
                        transitioned_to: outcome.transitioned_to.map(|s| s.as_str().to_owned()),
                    });
                }
                Err(WorkItemStoreError::Refused(WorkRefusal::CannotRevertShippedItem)) => {}
                Err(err) => return Err(map_store_err(err)),
            }
        }
        Ok(results)
    }
}

impl WorkEvidenceSink for KernelWorkEvidenceSink {
    fn record_evidence(
        &self,
        input: RecordEvidenceInput,
    ) -> BoxFuture<'_, Result<RecordedEvidenceResult, PluginError>> {
        Box::pin(async move {
            let source_plugin = self.require_source_plugin()?;
            let idempotency_key = input.idempotency_key.trim();
            if idempotency_key.is_empty() {
                return Err(PluginError::ToolInvalid(
                    "evidence idempotency_key must not be empty".to_owned(),
                ));
            }
            let observed_at = Timestamp::from_millisecond(input.observed_at_ms).map_err(|err| {
                PluginError::ToolInvalid(format!(
                    "invalid observed_at_ms {}: {err}",
                    input.observed_at_ms
                ))
            })?;
            let allowed_spaces = self
                .allowed_spaces_for_connection(&input.connection_id)
                .await?;
            let item = self
                .db
                .work_items()
                .get(input.thread_id)
                .await
                .map_err(map_store_err)?
                .ok_or_else(|| {
                    PluginError::ToolInvalid(format!(
                        "work item thread-{} not found",
                        input.thread_id.get()
                    ))
                })?;
            if !allowed_spaces.contains(&item.space_id) {
                return Err(PluginError::ToolRefused(format!(
                    "connection '{}' is not bound to the Space of work item thread-{}",
                    input.connection_id.trim(),
                    input.thread_id.get()
                )));
            }
            let parent_id = item.parent_thread_id;

            let outcome = self
                .db
                .work_items()
                .record_evidence(
                    DbRecordEvidenceInput {
                        thread_id: input.thread_id,
                        kind: map_evidence_kind(input.kind),
                        external_uri: input.external_uri,
                        external_id: input.external_id,
                        commit_sha: input.commit_sha,
                        state: map_evidence_state(input.state),
                        // Always force VerifiedExternal and manifest source_plugin.
                        trust_level: EvidenceTrustLevel::VerifiedExternal,
                        source_plugin: source_plugin.to_owned(),
                        payload_json: input.payload_json,
                        observed_at,
                        idempotency_key: Some(idempotency_key.to_owned()),
                        auto_advance: true,
                    },
                    self.clock.now(),
                )
                .await
                .map_err(map_store_err)?;

            if !outcome.stale_ignored {
                let change_kind = if outcome.transitioned_to.is_some() {
                    "status"
                } else {
                    "evidence"
                };
                self.cascade_publish(
                    input.thread_id,
                    parent_id,
                    &outcome.reconciled_parents,
                    change_kind,
                )
                .await;
            }

            Ok(RecordedEvidenceResult {
                evidence_id: outcome.evidence.id,
                transitioned_to: outcome.transitioned_to.map(|s| s.as_str().to_owned()),
            })
        })
    }

    fn list_active_pr_bindings(
        &self,
        repo: &str,
    ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>> {
        let repo = repo.to_owned();
        Box::pin(async move {
            let rows = self
                .db
                .work_items()
                .list_active_pr_bindings(&repo)
                .await
                .map_err(map_store_err)?;
            Ok(rows
                .into_iter()
                .map(|b| ActivePrBinding {
                    thread_id: b.thread_id,
                    repo: b.repo,
                    pr_number: b.pr_number,
                    last_head_sha: b.last_head_sha,
                })
                .collect())
        })
    }

    fn list_active_pr_bindings_for_connection(
        &self,
        connection_id: &str,
        repo: &str,
    ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>> {
        let connection_id = connection_id.to_owned();
        let repo = repo.to_owned();
        Box::pin(async move {
            let allowed_spaces = self.allowed_spaces_for_connection(&connection_id).await?;
            let rows = self
                .db
                .work_items()
                .list_active_pr_bindings(&repo)
                .await
                .map_err(map_store_err)?;
            let mut filtered = Vec::with_capacity(rows.len());
            for binding in rows {
                if self
                    .thread_in_allowed_spaces(binding.thread_id, &allowed_spaces)
                    .await?
                {
                    filtered.push(ActivePrBinding {
                        thread_id: binding.thread_id,
                        repo: binding.repo,
                        pr_number: binding.pr_number,
                        last_head_sha: binding.last_head_sha,
                    });
                }
            }
            Ok(filtered)
        })
    }

    fn find_work_items_by_commit_sha(
        &self,
        commit_sha: &str,
    ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>> {
        let commit_sha = commit_sha.to_owned();
        Box::pin(async move {
            self.db
                .work_items()
                .find_threads_by_commit_sha(&commit_sha)
                .await
                .map_err(map_store_err)
        })
    }

    fn resolve_pr_bindings<'a>(
        &'a self,
        lookup: &'a PrBindingLookup,
    ) -> BoxFuture<'a, Result<Vec<RoomId>, PluginError>> {
        Box::pin(async move {
            let allowed_spaces = self
                .allowed_spaces_for_connection(&lookup.connection_id)
                .await?;

            // Priority 1: explicit target_ref / placeholder external_id binding.
            if let Some(target_ref) = format_pr_target_ref(&lookup.repo, lookup.pr_number) {
                let explicit = self
                    .db
                    .work_items()
                    .find_threads_by_external_id(&target_ref)
                    .await
                    .map_err(map_store_err)?;
                let mut matched = Vec::new();
                for thread_id in explicit {
                    if self
                        .thread_in_allowed_spaces(thread_id, &allowed_spaces)
                        .await?
                    {
                        matched.push(thread_id);
                    }
                }
                if !matched.is_empty() {
                    return Ok(matched);
                }
            }

            // Priority 2: deterministic `os/thread-<room_id>` worktree branch convention.
            if let Some(raw_id) = lookup
                .head_ref
                .as_deref()
                .and_then(parse_worktree_branch_thread_id)
            {
                let tid = RoomId::new(raw_id);
                if self.thread_in_allowed_spaces(tid, &allowed_spaces).await? {
                    return Ok(vec![tid]);
                }
            }

            // Priority 3: structured `OpenSecond-Thread:` trailer or unique Space-scoped key.
            if let Some(body) = lookup.body.as_deref() {
                if let Some(raw_id) = parse_thread_trailer(body) {
                    let tid = RoomId::new(raw_id);
                    if self.thread_in_allowed_spaces(tid, &allowed_spaces).await? {
                        return Ok(vec![tid]);
                    }
                } else if let Some(task_id) = extract_unique_issue_key(body)
                    && let Some(tid) = self
                        .db
                        .work_items()
                        .find_thread_by_task_id(task_id)
                        .await
                        .map_err(map_store_err)?
                    && self.thread_in_allowed_spaces(tid, &allowed_spaces).await?
                {
                    return Ok(vec![tid]);
                }
            }

            // Non-guessing rule: ambiguous or unmatched PRs never mutate any work item.
            Ok(Vec::new())
        })
    }

    fn record_revert_by_commit_sha(
        &self,
        input: RevertCommitEvidenceInput,
    ) -> BoxFuture<'_, Result<Vec<RecordedEvidenceResult>, PluginError>> {
        Box::pin(async move {
            let source_plugin = self.require_source_plugin()?;
            let reverted_sha = input.reverted_commit_sha.trim();
            if reverted_sha.len() != 40 || !reverted_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(PluginError::ToolInvalid(
                    "reverted_commit_sha must be a 40-character hexadecimal SHA".to_owned(),
                ));
            }
            let idempotency_key = input.idempotency_key.trim();
            if idempotency_key.is_empty() {
                return Err(PluginError::ToolInvalid(
                    "revert idempotency_key must not be empty".to_owned(),
                ));
            }
            let Some(canonical_repo) = canonicalize_github_repo(&input.repo) else {
                return Err(PluginError::ToolInvalid(
                    "repo must be formatted as owner/repo".to_owned(),
                ));
            };
            let observed_at = Timestamp::from_millisecond(input.observed_at_ms).map_err(|err| {
                PluginError::ToolInvalid(format!(
                    "invalid observed_at_ms {}: {err}",
                    input.observed_at_ms
                ))
            })?;

            let allowed_spaces = self
                .allowed_spaces_for_connection(&input.connection_id)
                .await?;
            let thread_ids = self
                .db
                .work_items()
                .find_threads_by_commit_sha(reverted_sha)
                .await
                .map_err(map_store_err)?;

            let ctx = RevertContext {
                source_plugin,
                canonical_repo: &canonical_repo,
                reverted_sha,
                observed_at,
                idempotency_key,
                input: &input,
            };
            let mut results = Vec::new();
            let mut seen = HashSet::new();
            for thread_id in thread_ids {
                if !seen.insert(thread_id) {
                    continue;
                }
                let Some(item) = self
                    .db
                    .work_items()
                    .get(thread_id)
                    .await
                    .map_err(map_store_err)?
                else {
                    continue;
                };
                if !allowed_spaces.contains(&item.space_id) {
                    continue;
                }
                results.extend(
                    Box::pin(self.revert_matching_pr_evidence_for_thread(
                        &ctx,
                        thread_id,
                        item.parent_thread_id,
                    ))
                    .await?,
                );
            }
            Ok(results)
        })
    }

    fn latest_release_tag<'a>(
        &'a self,
        platform: &'a str,
        repo: &'a str,
        exclude_tag: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, PluginError>> {
        Box::pin(async move {
            let Some(parsed_platform) = ReleaseBuildPlatform::parse(platform) else {
                return Ok(None);
            };
            self.db
                .release_builds()
                .latest_release_tag_for_repo(parsed_platform, repo, exclude_tag)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn record_release_build(
        &self,
        input: RecordReleaseBuildInput,
    ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>> {
        Box::pin(async move {
            let source_plugin = self.require_source_plugin()?;
            let platform = ReleaseBuildPlatform::parse(&input.platform).ok_or_else(|| {
                PluginError::ToolInvalid(format!(
                    "unsupported release platform '{}'",
                    input.platform
                ))
            })?;
            let published_at =
                Timestamp::from_millisecond(input.published_at_ms).map_err(|err| {
                    PluginError::ToolInvalid(format!(
                        "invalid published_at_ms {}: {err}",
                        input.published_at_ms
                    ))
                })?;
            let allowed_spaces = self
                .allowed_spaces_for_connection(&input.connection_id)
                .await?;
            let outcome = self
                .db
                .release_builds()
                .record_provenance(
                    RecordBuildProvenanceInput {
                        platform,
                        repo: input.repo,
                        build_number: input.build_number,
                        version: input.version,
                        commit_sha: input.commit_sha,
                        parent_commit_sha: input.parent_commit_sha,
                        commit_shas: input.commit_shas,
                        release_tag: input.release_tag,
                        published_at,
                        source: format!("github_release:{source_plugin}"),
                        actor_kind: opensecond_core::work_item::ActorKind::Plugin,
                        allowed_spaces: Some(allowed_spaces),
                    },
                    self.clock.now(),
                )
                .await
                .map_err(|err| match err {
                    opensecond_db::ReleaseBuildStoreError::InvalidInput(msg) => {
                        PluginError::ToolInvalid(msg)
                    }
                    opensecond_db::ReleaseBuildStoreError::Conflict(msg) => {
                        PluginError::ToolRefused(msg)
                    }
                    opensecond_db::ReleaseBuildStoreError::Db(db) => {
                        PluginError::Storage(db.to_string())
                    }
                    other => PluginError::Internal(other.to_string()),
                })?;
            if !outcome.affected_thread_ids.is_empty()
                && let Some(inner) = self.app.get().and_then(Weak::upgrade)
            {
                AppState::from_inner(inner)
                    .work_items()
                    .cascade_publish(&outcome.affected_thread_ids, "build")
                    .await;
            }
            Ok(outcome.matched_thread_ids)
        })
    }
}

const fn map_evidence_kind(kind: ApiEvidenceKind) -> EvidenceKind {
    match kind {
        ApiEvidenceKind::Pr => EvidenceKind::Pr,
        ApiEvidenceKind::CiSuite => EvidenceKind::CiSuite,
        ApiEvidenceKind::Commit => EvidenceKind::Commit,
        ApiEvidenceKind::InBuild => EvidenceKind::InBuild,
        ApiEvidenceKind::Deployed => EvidenceKind::Deployed,
        ApiEvidenceKind::Approval => EvidenceKind::Approval,
        ApiEvidenceKind::Artifact => EvidenceKind::Artifact,
    }
}

const fn map_evidence_state(state: ApiEvidenceState) -> EvidenceState {
    match state {
        ApiEvidenceState::Open => EvidenceState::Open,
        ApiEvidenceState::Pending => EvidenceState::Pending,
        ApiEvidenceState::Passed => EvidenceState::Passed,
        ApiEvidenceState::Failed => EvidenceState::Failed,
        ApiEvidenceState::Merged => EvidenceState::Merged,
        ApiEvidenceState::Closed => EvidenceState::Closed,
        ApiEvidenceState::Reverted => EvidenceState::Reverted,
    }
}

fn map_store_err(err: WorkItemStoreError) -> PluginError {
    match err {
        WorkItemStoreError::NotFound(_)
        | WorkItemStoreError::RecordNotFound { .. }
        | WorkItemStoreError::AgentNotFound(_)
        | WorkItemStoreError::InvalidInput(_) => PluginError::ToolInvalid(err.to_string()),
        WorkItemStoreError::Refused(_)
        | WorkItemStoreError::CannotRemoveLead(_)
        | WorkItemStoreError::Conflict(_) => PluginError::ToolRefused(err.to_string()),
        WorkItemStoreError::Db(db_err) => PluginError::Storage(db_err.to_string()),
        other => PluginError::Internal(other.to_string()),
    }
}
