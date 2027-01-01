// License: PolyForm-Noncommercial-1.0.0

//! Kernel implementation of [`WorkEvidenceSink`] backing built-in inbound connectors
//! (`ADR 0042` / `ADR 0043`).
//!
//! Release build provenance lives in Core (`release_builds`); work-item evidence itself is owned
//! by the `tasks` microkernel plugin, so Core's work-item evidence methods fail closed or return
//! empty sets with zero task-domain storage coupling.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock, Weak};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{Database, RecordBuildProvenanceInput, ReleaseBuildPlatform};
use opensecond_plugin_sdk::{
    ActivePrBinding, PluginError, PrBindingLookup, RecordEvidenceInput, RecordReleaseBuildInput,
    RecordedEvidenceResult, RevertCommitEvidenceInput, WorkEvidenceSink,
};

use crate::app::Inner;
use crate::services::connections::catalog::Source as ConnectionSource;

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

/// Core host bridge persisting verified release build provenance into `ReleaseBuildStore` while
/// leaving work-item evidence mutations to the `tasks` microkernel plugin.
#[derive(Clone, Debug)]
pub struct KernelWorkEvidenceSink {
    db: Database,
    clock: Arc<dyn Clock>,
    source_plugin: String,
    app: Arc<OnceLock<Weak<Inner>>>,
}

impl KernelWorkEvidenceSink {
    /// Creates an unbound sink over `db` and `clock` (call `Self::bind` once [`crate::app::AppState`] exists).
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

impl WorkEvidenceSink for KernelWorkEvidenceSink {
    fn record_evidence(
        &self,
        _input: RecordEvidenceInput,
    ) -> BoxFuture<'_, Result<RecordedEvidenceResult, PluginError>> {
        Box::pin(async move {
            let _source_plugin = self.require_source_plugin()?;
            Err(PluginError::ToolRefused(
                "work item evidence is owned by the tasks plugin".to_owned(),
            ))
        })
    }

    fn list_active_pr_bindings(
        &self,
        _repo: &str,
    ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn list_active_pr_bindings_for_connection(
        &self,
        _connection_id: &str,
        _repo: &str,
    ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn find_work_items_by_commit_sha(
        &self,
        _commit_sha: &str,
    ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn resolve_pr_bindings<'a>(
        &'a self,
        _lookup: &'a PrBindingLookup,
    ) -> BoxFuture<'a, Result<Vec<RoomId>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn record_revert_by_commit_sha(
        &self,
        _input: RevertCommitEvidenceInput,
    ) -> BoxFuture<'_, Result<Vec<RecordedEvidenceResult>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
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
            Ok(outcome.matched_thread_ids)
        })
    }
}
