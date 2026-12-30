// License: PolyForm-Noncommercial-1.0.0

//! Kernel adapters backing the generic microkernel extension host sockets:
//! - [`KernelSearchIndex`] over [`opensecond_db::SearchDocStore`]
//! - [`KernelRoomBadges`] over [`opensecond_db::RoomBadgeStore`]
//! - [`NoopCoreRunService`] and late-bindable [`KernelCoreRunService`]
//! - [`PluginStateRegistry`] aggregating [`StateContributor`] and [`NeedsYouContributor`] slices

use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::plugins::PluginLiveEvent;
use opensecond_core::SpaceId;
use opensecond_db::{RoomBadgeRow, RoomBadgeStore, SearchDocQuery, SearchDocRow, SearchDocStore};
use opensecond_plugin_sdk::{
    CoreRunError, CoreRunHandle, CoreRunRequest, CoreRunService, CoreRunStatus,
    NeedsYouContributor, NeedsYouItem, PluginError, PluginStateChangedEvent, RoomBadge,
    RoomBadgePort, SearchDoc, SearchHit, SearchIndexPort, SearchQuery, StateContributor,
    timestamp_to_api,
};
use serde_json::{Map, Value};

use crate::services::live::LiveHub;

/// Per-contributor timeout when collecting aggregated plugin state or needs-you items.
const CONTRIBUTOR_TIMEOUT: Duration = Duration::from_secs(2);

/// Kernel [`SearchIndexPort`] implementation backed by SQLite FTS5 (`search_docs`).
#[derive(Clone, Debug)]
pub struct KernelSearchIndex {
    store: SearchDocStore,
}

impl KernelSearchIndex {
    /// Creates a search index adapter backed by `store`.
    #[must_use]
    pub fn new(store: SearchDocStore) -> Self {
        Self { store }
    }
}

impl SearchIndexPort for KernelSearchIndex {
    fn upsert(&self, doc: SearchDoc) -> BoxFuture<'_, Result<(), PluginError>> {
        let store = self.store.clone();
        Box::pin(async move {
            store
                .upsert(&SearchDocRow {
                    plugin_id: doc.plugin_id,
                    doc_id: doc.doc_id,
                    space_id: doc.space_id,
                    room_id: doc.room_id,
                    kind: doc.kind,
                    title: doc.title,
                    body: doc.body,
                    updated_at: doc.updated_at,
                })
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn remove<'a>(
        &'a self,
        plugin_id: &'a str,
        doc_id: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let store = self.store.clone();
        let plugin_id = plugin_id.to_owned();
        let doc_id = doc_id.to_owned();
        Box::pin(async move {
            let _deleted = store
                .remove(&plugin_id, &doc_id)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(())
        })
    }

    fn remove_plugin<'a>(&'a self, plugin_id: &'a str) -> BoxFuture<'a, Result<(), PluginError>> {
        let store = self.store.clone();
        let plugin_id = plugin_id.to_owned();
        Box::pin(async move {
            let _deleted = store
                .remove_plugin(&plugin_id)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(())
        })
    }

    fn search(&self, query: SearchQuery) -> BoxFuture<'_, Result<Vec<SearchHit>, PluginError>> {
        let store = self.store.clone();
        Box::pin(async move {
            let rows = store
                .search(&SearchDocQuery {
                    query: query.query,
                    space_id: query.space_id,
                    room_id: query.room_id,
                    plugin_id: query.plugin_id,
                    kind: query.kind,
                    limit: query.limit,
                })
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(rows
                .into_iter()
                .map(|hit| SearchHit {
                    plugin_id: hit.plugin_id,
                    doc_id: hit.doc_id,
                    space_id: hit.space_id,
                    room_id: hit.room_id,
                    kind: hit.kind,
                    title: hit.title,
                    snippet: hit.snippet,
                    score: hit.score,
                    updated_at: hit.updated_at,
                })
                .collect())
        })
    }
}

/// Kernel [`RoomBadgePort`] implementation backed by `room_badges`.
#[derive(Clone, Debug)]
pub struct KernelRoomBadges {
    store: RoomBadgeStore,
}

impl KernelRoomBadges {
    /// Creates a room badge adapter backed by `store`.
    #[must_use]
    pub fn new(store: RoomBadgeStore) -> Self {
        Self { store }
    }
}

impl RoomBadgePort for KernelRoomBadges {
    fn set_badge(&self, badge: RoomBadge) -> BoxFuture<'_, Result<(), PluginError>> {
        let store = self.store.clone();
        Box::pin(async move {
            store
                .set_badge(&RoomBadgeRow {
                    plugin_id: badge.plugin_id,
                    room_id: badge.room_id,
                    kind: badge.kind,
                    label: badge.label,
                    count: badge.count,
                    tone: badge.tone,
                    updated_at: badge.updated_at,
                })
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn clear_badge<'a>(
        &'a self,
        plugin_id: &'a str,
        room_id: opensecond_core::RoomId,
        kind: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let store = self.store.clone();
        let plugin_id = plugin_id.to_owned();
        let kind = kind.to_owned();
        Box::pin(async move {
            let _deleted = store
                .clear_badge(&plugin_id, room_id, &kind)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(())
        })
    }

    fn badges_for_room(
        &self,
        room_id: opensecond_core::RoomId,
    ) -> BoxFuture<'_, Result<Vec<RoomBadge>, PluginError>> {
        let store = self.store.clone();
        Box::pin(async move {
            let rows = store
                .badges_for_room(room_id)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(rows.into_iter().map(row_to_badge).collect())
        })
    }

    fn badges_for_rooms<'a>(
        &'a self,
        room_ids: &'a [opensecond_core::RoomId],
    ) -> BoxFuture<'a, Result<Vec<RoomBadge>, PluginError>> {
        let store = self.store.clone();
        let ids = room_ids.to_vec();
        Box::pin(async move {
            let rows = store
                .badges_for_rooms(&ids)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(rows.into_iter().map(row_to_badge).collect())
        })
    }
}

fn row_to_badge(row: RoomBadgeRow) -> RoomBadge {
    RoomBadge {
        plugin_id: row.plugin_id,
        room_id: row.room_id,
        kind: row.kind,
        label: row.label,
        count: row.count,
        tone: row.tone,
        updated_at: row.updated_at,
    }
}

/// Fallback [`CoreRunService`] refusing mutations when no runtime implementation is bound.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopCoreRunService;

impl CoreRunService for NoopCoreRunService {
    fn spawn_run(
        &self,
        _req: CoreRunRequest,
    ) -> BoxFuture<'_, Result<CoreRunHandle, CoreRunError>> {
        Box::pin(async {
            Err(CoreRunError::Refused(
                "core run service is not configured".to_owned(),
            ))
        })
    }

    fn cancel_run<'a>(&'a self, _run_id: &'a str) -> BoxFuture<'a, Result<(), CoreRunError>> {
        Box::pin(async {
            Err(CoreRunError::Refused(
                "core run service is not configured".to_owned(),
            ))
        })
    }

    fn resume_run<'a>(
        &'a self,
        _run_id: &'a str,
        _input: Option<String>,
    ) -> BoxFuture<'a, Result<CoreRunHandle, CoreRunError>> {
        Box::pin(async {
            Err(CoreRunError::Refused(
                "core run service is not configured".to_owned(),
            ))
        })
    }

    fn run_status<'a>(
        &'a self,
        _run_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<CoreRunStatus>, CoreRunError>> {
        Box::pin(async { Ok(None) })
    }
}

/// Late-bindable [`CoreRunService`] wrapper wired through [`super::PluginRegistry`] so the
/// composition root can attach a runtime implementation after constructing the registry.
#[derive(Clone, Default)]
pub struct KernelCoreRunService {
    inner: Arc<OnceLock<Arc<dyn CoreRunService>>>,
}

impl std::fmt::Debug for KernelCoreRunService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KernelCoreRunService")
            .field("bound", &self.inner.get().is_some())
            .finish()
    }
}

impl KernelCoreRunService {
    /// Creates an unbound core run service wrapper.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the underlying runtime implementation (first caller wins).
    pub fn bind(&self, service: Arc<dyn CoreRunService>) {
        drop(self.inner.set(service));
    }

    fn delegate(&self) -> Result<Arc<dyn CoreRunService>, CoreRunError> {
        self.inner.get().cloned().ok_or_else(|| {
            CoreRunError::Refused("core run service not bound to kernel runtime".to_owned())
        })
    }
}

impl CoreRunService for KernelCoreRunService {
    fn spawn_run(&self, req: CoreRunRequest) -> BoxFuture<'_, Result<CoreRunHandle, CoreRunError>> {
        let delegate = self.delegate();
        Box::pin(async move { delegate?.spawn_run(req).await })
    }

    fn cancel_run<'a>(&'a self, run_id: &'a str) -> BoxFuture<'a, Result<(), CoreRunError>> {
        let delegate = self.delegate();
        let run_id = run_id.to_owned();
        Box::pin(async move { delegate?.cancel_run(&run_id).await })
    }

    fn resume_run<'a>(
        &'a self,
        run_id: &'a str,
        input: Option<String>,
    ) -> BoxFuture<'a, Result<CoreRunHandle, CoreRunError>> {
        let delegate = self.delegate();
        let run_id = run_id.to_owned();
        Box::pin(async move { delegate?.resume_run(&run_id, input).await })
    }

    fn run_status<'a>(
        &'a self,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<CoreRunStatus>, CoreRunError>> {
        let delegate = self.inner.get().cloned();
        let run_id = run_id.to_owned();
        Box::pin(async move {
            match delegate {
                Some(service) => service.run_status(&run_id).await,
                None => Ok(None),
            }
        })
    }
}

/// Host registry collecting plugin [`StateContributor`] slices, [`NeedsYouContributor`] items,
/// and emitting generic `state_changed` live events.
#[derive(Clone, Default)]
pub struct PluginStateRegistry {
    state_contributors: Arc<RwLock<Vec<Arc<dyn StateContributor>>>>,
    needs_you_contributors: Arc<RwLock<Vec<Arc<dyn NeedsYouContributor>>>>,
}

impl std::fmt::Debug for PluginStateRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state_count = self
            .state_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        let needs_you_count = self
            .needs_you_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        f.debug_struct("PluginStateRegistry")
            .field("state_contributors", &state_count)
            .field("needs_you_contributors", &needs_you_count)
            .finish()
    }
}

impl PluginStateRegistry {
    /// Creates an empty state contributor registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a [`StateContributor`] whose JSON slice is included in aggregated state maps.
    pub fn register_state_contributor(&self, contributor: Arc<dyn StateContributor>) {
        self.state_contributors
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(contributor);
    }

    /// Registers a [`NeedsYouContributor`] supplying actionable owner items.
    pub fn register_needs_you_contributor(&self, contributor: Arc<dyn NeedsYouContributor>) {
        self.needs_you_contributors
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(contributor);
    }

    /// Collects all registered plugin state slices into a map keyed by `plugin_id`.
    ///
    /// Slow or panicking contributors are isolated so they cannot fail the aggregated snapshot.
    pub async fn collect_state_slices(&self) -> Map<String, Value> {
        let contributors = self
            .state_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let mut out = Map::new();
        for contributor in contributors {
            let plugin_id = contributor.plugin_id();
            let task = tokio::spawn(async move { contributor.state_slice().await });
            match tokio::time::timeout(CONTRIBUTOR_TIMEOUT, task).await {
                Ok(Ok(value)) => {
                    out.insert(plugin_id.to_owned(), value);
                }
                Ok(Err(join_err)) => {
                    tracing::warn!(plugin = %plugin_id, error = %join_err, "state contributor panicked");
                }
                Err(_) => {
                    tracing::warn!(plugin = %plugin_id, "state contributor timed out");
                }
            }
        }
        out
    }

    /// Collects all pending "needs you" items across registered contributors.
    ///
    /// Slow or panicking contributors are isolated so partial results remain available.
    pub async fn collect_needs_you(&self, space_id: Option<SpaceId>) -> Vec<NeedsYouItem> {
        let contributors = self
            .needs_you_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let mut out = Vec::new();
        for contributor in contributors {
            let task = tokio::spawn(async move { contributor.items(space_id).await });
            match tokio::time::timeout(CONTRIBUTOR_TIMEOUT, task).await {
                Ok(Ok(items)) => out.extend(items),
                Ok(Err(join_err)) => {
                    tracing::warn!(error = %join_err, "needs-you contributor panicked");
                }
                Err(_) => {
                    tracing::warn!("needs-you contributor timed out");
                }
            }
        }
        out
    }

    /// Publishes a generic `plugin_event` with topic `"state_changed"` on `live`.
    pub fn emit_state_changed(
        &self,
        live: &LiveHub,
        plugin_id: impl Into<String>,
        revision: Option<u64>,
        payload: Option<Value>,
    ) {
        let plugin_id = plugin_id.into();
        let event = PluginStateChangedEvent {
            plugin_id: plugin_id.clone(),
            revision,
            payload,
        };
        let encoded = match serde_json::to_value(event) {
            Ok(value) => value,
            Err(err) => {
                tracing::warn!(plugin = %plugin_id, %err, "failed to serialize state_changed event");
                return;
            }
        };
        live.publish_plugin_event(PluginLiveEvent {
            plugin_id,
            topic: "state_changed".to_owned(),
            payload: encoded,
            emitted_at: timestamp_to_api(Timestamp::now()),
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(Debug)]
    struct StubStateContributor;

    impl StateContributor for StubStateContributor {
        fn plugin_id(&self) -> &'static str {
            "tasks"
        }

        fn state_slice(&self) -> BoxFuture<'_, Value> {
            Box::pin(async { json!({ "open": 4 }) })
        }
    }

    #[derive(Debug)]
    struct StubNeedsYouContributor;

    impl NeedsYouContributor for StubNeedsYouContributor {
        fn items(&self, space_id: Option<SpaceId>) -> BoxFuture<'_, Vec<NeedsYouItem>> {
            Box::pin(async move {
                vec![NeedsYouItem {
                    plugin_id: "tasks".to_owned(),
                    item_id: "item-1".to_owned(),
                    space_id,
                    room_id: None,
                    title: "Approve plan".to_owned(),
                    detail: None,
                    urgency: "high".to_owned(),
                    action_route: None,
                    updated_at: "2026-12-30T00:00:00.000Z".to_owned(),
                }]
            })
        }
    }

    #[tokio::test]
    async fn state_registry_collects_slices_and_needs_you() {
        let registry = PluginStateRegistry::new();
        registry.register_state_contributor(Arc::new(StubStateContributor));
        registry.register_needs_you_contributor(Arc::new(StubNeedsYouContributor));

        let slices = registry.collect_state_slices().await;
        assert_eq!(slices.get("tasks"), Some(&json!({ "open": 4 })));

        let items = registry.collect_needs_you(Some(SpaceId::PERSONAL)).await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].space_id, Some(SpaceId::PERSONAL));
    }

    #[tokio::test]
    async fn kernel_core_run_service_refuses_until_bound() {
        let service = KernelCoreRunService::new();
        assert_eq!(service.run_status("r1").await.unwrap(), None);
        assert!(matches!(
            service.cancel_run("r1").await,
            Err(CoreRunError::Refused(_))
        ));
    }
}
