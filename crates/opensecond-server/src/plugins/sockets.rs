// License: PolyForm-Noncommercial-1.0.0

//! Kernel adapters backing the generic microkernel extension host sockets:
//! - [`KernelSearchIndex`] over [`opensecond_db::SearchDocStore`]
//! - [`KernelRoomBadges`] over [`opensecond_db::RoomBadgeStore`]
//! - [`NoopCoreRunService`] and late-bindable [`KernelCoreRunService`]
//! - [`PluginStateRegistry`] aggregating [`StateContributor`] and [`NeedsYouContributor`] slices

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::Duration;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::chat::{ChatMessage, MessageBlock};
use opensecond_api::plugins::PluginLiveEvent;
use opensecond_core::agents::AgentId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::task::ThreadAssignee;
use opensecond_core::{MessageId, RoomId, SpaceId};
use opensecond_db::{
    NewBoundedThread, RoomBadgeRow, RoomBadgeStore, SearchDocQuery, SearchDocRow, SearchDocStore,
};
use opensecond_plugin_sdk::{
    AgentPolicyHook, CoreRunError, CoreRunHandle, CoreRunRequest, CoreRunService, CoreRunStatus,
    MessageBlockDecorator, NeedsYouContributor, NeedsYouItem, NewPluginBoundedRoom, PluginError,
    PluginStateChangedEvent, RoomBadge, RoomBadgePort, RoomWriter, RunLifecycleEvent,
    RunLifecycleKind, SearchDoc, SearchHit, SearchIndexPort, SearchQuery, StateContributor,
    TurnSpeakerResolver, timestamp_to_api,
};
use serde_json::{Map, Value};

use crate::app::AppState;
use crate::services::live::LiveHub;
use crate::services::state::{PluginStateContext, PluginStateContributor, StateError};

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
        room_id: RoomId,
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
        room_id: RoomId,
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
        room_ids: &'a [RoomId],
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

#[derive(Clone, Debug)]
struct TrackedCoreRun {
    room_id: RoomId,
    status: CoreRunStatus,
}

/// Real [`CoreRunService`] implementation backed by Core [`crate::services::talk::TalkService`],
/// [`opensecond_db::RoomStore`], and [`super::HookBus`] so plugins can spawn, cancel, resume, and
/// inspect background room runs without importing server internals.
#[derive(Clone, Default)]
pub struct TalkCoreRunService {
    inner: Arc<OnceLock<Weak<crate::app::Inner>>>,
    runs: Arc<Mutex<BTreeMap<String, TrackedCoreRun>>>,
    next_id: Arc<AtomicU64>,
}

impl std::fmt::Debug for TalkCoreRunService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        f.debug_struct("TalkCoreRunService")
            .field("bound", &self.inner.get().is_some())
            .field("tracked_runs", &count)
            .finish_non_exhaustive()
    }
}

impl TalkCoreRunService {
    /// Creates an unbound [`TalkCoreRunService`] ready for late binding to [`crate::AppState`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds this service to the assembled [`crate::app::Inner`].
    pub(crate) fn bind(&self, inner: Weak<crate::app::Inner>) {
        drop(self.inner.set(inner));
    }

    fn upgrade(&self) -> Result<AppState, CoreRunError> {
        self.inner
            .get()
            .and_then(Weak::upgrade)
            .map(AppState::from_inner)
            .ok_or_else(|| CoreRunError::Refused("core run service not bound yet".to_owned()))
    }
}

impl CoreRunService for TalkCoreRunService {
    fn spawn_run(&self, req: CoreRunRequest) -> BoxFuture<'_, Result<CoreRunHandle, CoreRunError>> {
        let this = self.clone();
        Box::pin(async move {
            let prompt = req.prompt.trim().to_owned();
            if prompt.is_empty() {
                return Err(CoreRunError::InvalidInput(
                    "core run prompt must not be empty".to_owned(),
                ));
            }
            let app = this.upgrade()?;
            let room_exists = app
                .rooms()
                .store()
                .get(req.room_id)
                .await
                .map_err(|e| CoreRunError::Internal(e.to_string()))?
                .is_some();
            if !room_exists {
                return Err(CoreRunError::NotFound(format!("room {}", req.room_id)));
            }
            let space_id = app
                .rooms()
                .store()
                .space_of(req.room_id)
                .await
                .ok()
                .flatten();
            let seq = this.next_id.fetch_add(1, Ordering::Relaxed) + 1;
            let run_id = format!("core-run-{seq}");
            app.talk()
                .post(req.room_id, prompt)
                .await
                .map_err(|e| CoreRunError::Refused(e.to_string()))?;
            this.runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(
                    run_id.clone(),
                    TrackedCoreRun {
                        room_id: req.room_id,
                        status: CoreRunStatus::Running,
                    },
                );
            let now = app.clock().now();
            app.plugins().hooks().on_run_event(RunLifecycleEvent {
                run_id: run_id.clone(),
                room_id: req.room_id,
                space_id,
                kind: RunLifecycleKind::Started,
                summary: req.label,
                occurred_at: now,
            });
            Ok(CoreRunHandle {
                run_id,
                room_id: req.room_id,
                status: CoreRunStatus::Running,
            })
        })
    }

    fn cancel_run<'a>(&'a self, run_id: &'a str) -> BoxFuture<'a, Result<(), CoreRunError>> {
        let this = self.clone();
        let run_id = run_id.to_owned();
        Box::pin(async move {
            let app = this.upgrade()?;
            let room_id = {
                let mut guard = this
                    .runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(entry) = guard.get_mut(&run_id) else {
                    return Err(CoreRunError::NotFound(run_id));
                };
                entry.status = CoreRunStatus::Cancelled;
                entry.room_id
            };
            drop(app.talk().interrupt(room_id).await);
            let space_id = app.rooms().store().space_of(room_id).await.ok().flatten();
            let now = app.clock().now();
            app.plugins().hooks().on_run_event(RunLifecycleEvent {
                run_id,
                room_id,
                space_id,
                kind: RunLifecycleKind::Cancelled,
                summary: None,
                occurred_at: now,
            });
            Ok(())
        })
    }

    fn resume_run<'a>(
        &'a self,
        run_id: &'a str,
        input: Option<String>,
    ) -> BoxFuture<'a, Result<CoreRunHandle, CoreRunError>> {
        let this = self.clone();
        let run_id = run_id.to_owned();
        Box::pin(async move {
            let app = this.upgrade()?;
            let room_id = {
                let guard = this
                    .runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(entry) = guard.get(&run_id) else {
                    return Err(CoreRunError::NotFound(run_id));
                };
                entry.room_id
            };
            let text = input
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Resume run.")
                .to_owned();
            app.talk()
                .post(room_id, text)
                .await
                .map_err(|e| CoreRunError::Refused(e.to_string()))?;
            {
                let mut guard = this
                    .runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(entry) = guard.get_mut(&run_id) {
                    entry.status = CoreRunStatus::Running;
                }
            }
            let space_id = app.rooms().store().space_of(room_id).await.ok().flatten();
            let now = app.clock().now();
            app.plugins().hooks().on_run_event(RunLifecycleEvent {
                run_id: run_id.clone(),
                room_id,
                space_id,
                kind: RunLifecycleKind::Started,
                summary: Some("resumed".to_owned()),
                occurred_at: now,
            });
            Ok(CoreRunHandle {
                run_id,
                room_id,
                status: CoreRunStatus::Running,
            })
        })
    }

    fn run_status<'a>(
        &'a self,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<CoreRunStatus>, CoreRunError>> {
        let this = self.clone();
        let run_id = run_id.to_owned();
        Box::pin(async move {
            let tracked = {
                let guard = this
                    .runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.get(&run_id).cloned()
            };
            let Some(entry) = tracked else {
                return Ok(None);
            };
            if entry.status == CoreRunStatus::Running
                && let Ok(app) = this.upgrade()
                && !app.talk().busy(entry.room_id)
                && app.live().now(entry.room_id).is_none()
            {
                let mut guard = this
                    .runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(slot) = guard.get_mut(&run_id)
                    && slot.status == CoreRunStatus::Running
                {
                    slot.status = CoreRunStatus::Completed;
                    return Ok(Some(CoreRunStatus::Completed));
                }
            }
            Ok(Some(entry.status))
        })
    }
}

/// Kernel [`RoomWriter`] implementation allowing plugins to create Core bounded rooms, post
/// messages/events, and rename rooms without importing Core stores directly.
#[derive(Clone, Default)]
pub struct KernelRoomWriter {
    inner: Arc<OnceLock<Weak<crate::app::Inner>>>,
}

impl std::fmt::Debug for KernelRoomWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KernelRoomWriter")
            .field("bound", &self.inner.get().is_some())
            .finish()
    }
}

impl KernelRoomWriter {
    /// Creates an unbound [`KernelRoomWriter`] ready for late binding to [`crate::AppState`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds this room writer to the assembled [`crate::app::Inner`].
    pub(crate) fn bind(&self, inner: Weak<crate::app::Inner>) {
        drop(self.inner.set(inner));
    }

    fn upgrade(&self) -> Result<AppState, PluginError> {
        self.inner
            .get()
            .and_then(Weak::upgrade)
            .map(AppState::from_inner)
            .ok_or_else(|| PluginError::Internal("room writer not bound yet".to_owned()))
    }
}

impl RoomWriter for KernelRoomWriter {
    fn create_bounded_room(
        &self,
        req: NewPluginBoundedRoom,
    ) -> BoxFuture<'_, Result<RoomId, PluginError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            let title = req.title.trim();
            if title.is_empty() {
                return Err(PluginError::ToolRefused(
                    "bounded room title must not be empty".to_owned(),
                ));
            }
            let assignee = if req.assign_human {
                ThreadAssignee::Human
            } else if let Some(raw) = req.assignee_agent_id.as_deref() {
                let agent_id = AgentId::parse(raw).map_err(|_| {
                    PluginError::ToolRefused(format!("invalid assignee agent id '{raw}'"))
                })?;
                ThreadAssignee::Agent(agent_id)
            } else {
                ThreadAssignee::Agent(AgentId::MAIN)
            };
            let now = app.clock().now();
            let room = app
                .rooms()
                .store()
                .create_bounded_thread(
                    NewBoundedThread {
                        parent: req.parent_room_id,
                        anchor: req.anchor_message_id,
                        name: title.to_owned(),
                        assignee,
                        root_thread_id: None,
                    },
                    now,
                )
                .await
                .map_err(|e| PluginError::Storage(e.to_string()))?;
            let space_id = app.rooms().store().space_of(room.id).await.ok().flatten();
            app.sync().publish_room(room.id, space_id, false).await;
            Box::pin(app.sync().publish_thread(room.id, false)).await;
            Ok(room.id)
        })
    }

    fn post_message(
        &self,
        room_id: RoomId,
        author: &str,
        text: String,
        blocks: Vec<MessageBlock>,
    ) -> BoxFuture<'_, Result<MessageId, PluginError>> {
        let this = self.clone();
        let author = author.to_owned();
        Box::pin(async move {
            let app = this.upgrade()?;
            if author.eq_ignore_ascii_case("user") {
                let msg = app
                    .talk()
                    .post_user_message(room_id, text)
                    .await
                    .map_err(|e| PluginError::Storage(e.to_string()))?;
                return Ok(MessageId::new(msg.id.get()));
            }
            let msg = app
                .talk()
                .post_assistant_message(room_id, text, &blocks, &[])
                .await
                .map_err(|e| PluginError::Storage(e.to_string()))?;
            Ok(MessageId::new(msg.id.get()))
        })
    }

    fn post_event_line(
        &self,
        room_id: RoomId,
        text: String,
    ) -> BoxFuture<'_, Result<MessageId, PluginError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            let now = app.clock().now();
            let stored = app
                .messages()
                .append(
                    NewMessage {
                        room: room_id,
                        author: Author::Event,
                        text,
                        reply_to: None,
                    },
                    now,
                )
                .await
                .map_err(|e| PluginError::Storage(e.to_string()))?;
            let chat_msg =
                crate::services::runners::chat_message_from_stored(&stored, now, Vec::new());
            let seq = app
                .sync()
                .publish_message(room_id, None, &stored, &chat_msg, None, None)
                .await;
            app.live().push_message_with_sync(
                room_id,
                None,
                chat_msg,
                Some(seq),
                stored.client_id,
                stored.author_is_guest,
            );
            Ok(stored.id)
        })
    }

    fn update_room_title(
        &self,
        room_id: RoomId,
        title: String,
    ) -> BoxFuture<'_, Result<(), PluginError>> {
        let this = self.clone();
        Box::pin(async move {
            let app = this.upgrade()?;
            app.rooms()
                .rename_thread(room_id, &title)
                .await
                .map_err(|e| PluginError::Storage(e.to_string()))?;
            let space_id = app.rooms().store().space_of(room_id).await.ok().flatten();
            app.sync().publish_room(room_id, space_id, false).await;
            Ok(())
        })
    }
}

type EnabledPluginPredicate = Arc<dyn Fn(&str) -> bool + Send + Sync>;
type NeedsYouContributorEntry = (Option<String>, Arc<dyn NeedsYouContributor>);
type TurnSpeakerResolverEntry = (Option<String>, Arc<dyn TurnSpeakerResolver>);
type AgentPolicyHookEntry = (Option<String>, Arc<dyn AgentPolicyHook>);

/// Unified host registry collecting plugin [`StateContributor`] slices, [`NeedsYouContributor`]
/// items, [`MessageBlockDecorator`] hooks, optional [`TurnSpeakerResolver`] and
/// [`AgentPolicyHook`] sockets, legacy [`PluginStateContributor`] adapters, and emitting generic
/// `state_changed` live events.
#[derive(Clone, Default)]
pub struct PluginStateRegistry {
    state_contributors: Arc<RwLock<Vec<Arc<dyn StateContributor>>>>,
    legacy_contributors: Arc<RwLock<Vec<Arc<dyn PluginStateContributor>>>>,
    needs_you_contributors: Arc<RwLock<Vec<NeedsYouContributorEntry>>>,
    message_decorators: Arc<RwLock<Vec<Arc<dyn MessageBlockDecorator>>>>,
    turn_speaker_resolver: Arc<RwLock<Option<TurnSpeakerResolverEntry>>>,
    agent_policy_hook: Arc<RwLock<Option<AgentPolicyHookEntry>>>,
    enabled_predicate: Arc<RwLock<Option<EnabledPluginPredicate>>>,
}

impl std::fmt::Debug for PluginStateRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state_count = self
            .state_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        let legacy_ids: Vec<String> = self
            .legacy_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|c| c.id().to_owned())
            .collect();
        let needs_you_count = self
            .needs_you_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        let decorator_count = self
            .message_decorators
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        let has_turn_speaker_resolver = self
            .turn_speaker_resolver
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        let has_agent_policy_hook = self
            .agent_policy_hook
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        f.debug_struct("PluginStateRegistry")
            .field("state_contributors", &state_count)
            .field("legacy_contributors", &legacy_ids)
            .field("needs_you_contributors", &needs_you_count)
            .field("message_decorators", &decorator_count)
            .field("has_turn_speaker_resolver", &has_turn_speaker_resolver)
            .field("has_agent_policy_hook", &has_agent_policy_hook)
            .finish_non_exhaustive()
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

    /// Registers a legacy [`PluginStateContributor`] mutating `GET /api/state` directly.
    pub fn register(&self, contributor: Arc<dyn PluginStateContributor>) {
        self.legacy_contributors
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(contributor);
    }

    /// Configures an optional predicate deciding whether a plugin's contributors are currently active.
    pub fn set_enabled_predicate(&self, predicate: EnabledPluginPredicate) {
        *self
            .enabled_predicate
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(predicate);
    }

    /// Returns whether `plugin_id` is currently enabled according to the host predicate.
    /// Defaults to `true` when no host predicate has been attached or `plugin_id` is unknown.
    #[must_use]
    pub fn is_plugin_enabled(&self, plugin_id: &str) -> bool {
        self.is_plugin_active(plugin_id)
    }

    fn is_plugin_active(&self, plugin_id: &str) -> bool {
        let guard = self
            .enabled_predicate
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().is_none_or(|pred| pred(plugin_id))
    }

    /// Registers a [`TurnSpeakerResolver`] socket for multi-speaker turn routing.
    pub fn register_turn_speaker_resolver(&self, resolver: Arc<dyn TurnSpeakerResolver>) {
        *self
            .turn_speaker_resolver
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((None, resolver));
    }

    /// Registers a plugin-owned [`TurnSpeakerResolver`] gated on `plugin_id`'s live enabled state.
    pub fn register_plugin_turn_speaker_resolver(
        &self,
        plugin_id: impl Into<String>,
        resolver: Arc<dyn TurnSpeakerResolver>,
    ) {
        *self
            .turn_speaker_resolver
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((Some(plugin_id.into()), resolver));
    }

    /// Returns the active [`TurnSpeakerResolver`], or `None` if unregistered or if its owning
    /// plugin is currently disabled.
    #[must_use]
    pub fn turn_speaker_resolver(&self) -> Option<Arc<dyn TurnSpeakerResolver>> {
        let guard = self
            .turn_speaker_resolver
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (owner, resolver) = guard.as_ref()?;
        if let Some(plugin_id) = owner.as_deref()
            && !self.is_plugin_active(plugin_id)
        {
            return None;
        }
        Some(Arc::clone(resolver))
    }

    /// Registers an [`AgentPolicyHook`] socket for evaluating guarded agent actions.
    pub fn register_agent_policy_hook(&self, hook: Arc<dyn AgentPolicyHook>) {
        *self
            .agent_policy_hook
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((None, hook));
    }

    /// Registers a plugin-owned [`AgentPolicyHook`] gated on `plugin_id`'s live enabled state.
    pub fn register_plugin_agent_policy_hook(
        &self,
        plugin_id: impl Into<String>,
        hook: Arc<dyn AgentPolicyHook>,
    ) {
        *self
            .agent_policy_hook
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((Some(plugin_id.into()), hook));
    }

    /// Returns the active [`AgentPolicyHook`], or `None` if unregistered or if its owning plugin
    /// is currently disabled.
    #[must_use]
    pub fn agent_policy_hook(&self) -> Option<Arc<dyn AgentPolicyHook>> {
        let guard = self
            .agent_policy_hook
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (owner, hook) = guard.as_ref()?;
        if let Some(plugin_id) = owner.as_deref()
            && !self.is_plugin_active(plugin_id)
        {
            return None;
        }
        Some(Arc::clone(hook))
    }

    /// Registers a [`NeedsYouContributor`] supplying actionable owner items.
    pub fn register_needs_you_contributor(&self, contributor: Arc<dyn NeedsYouContributor>) {
        self.needs_you_contributors
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((None, contributor));
    }

    /// Registers a plugin-owned [`NeedsYouContributor`] gated on `plugin_id`'s live enabled state.
    pub fn register_plugin_needs_you_contributor(
        &self,
        plugin_id: impl Into<String>,
        contributor: Arc<dyn NeedsYouContributor>,
    ) {
        self.needs_you_contributors
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((Some(plugin_id.into()), contributor));
    }

    /// Registers a [`MessageBlockDecorator`] hydrating message blocks & inline metadata.
    pub fn register_message_decorator(&self, decorator: Arc<dyn MessageBlockDecorator>) {
        self.message_decorators
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(decorator);
    }

    /// Whether no state contributors (generic or legacy) are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Total number of registered state contributors (generic + legacy).
    #[must_use]
    pub fn len(&self) -> usize {
        let generic = self
            .state_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        let legacy = self
            .legacy_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        generic + legacy
    }

    /// Identifiers of registered state contributors in execution order.
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .legacy_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|c| c.id().to_owned())
            .collect();
        out.extend(
            self.state_contributors
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .map(|c| c.plugin_id().to_owned()),
        );
        out
    }

    /// Combined runtime fingerprint across all registered legacy state contributors.
    #[must_use]
    pub fn runtime_fingerprint(&self, now: Timestamp) -> u64 {
        use std::hash::{Hash as _, Hasher as _};

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let legacy = self
            .legacy_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for contributor in &legacy {
            contributor.id().hash(&mut hasher);
            contributor.runtime_fingerprint(now).hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Applies every registered legacy [`PluginStateContributor`] AND collects all generic
    /// [`StateContributor`] slices into `state.plugin_state`.
    ///
    /// # Errors
    ///
    /// Returns the first [`StateError`] reported by a legacy contributor.
    pub async fn apply_all(
        &self,
        ctx: PluginStateContext,
        state: &mut opensecond_api::state::State,
    ) -> Result<(), StateError> {
        let legacy = self
            .legacy_contributors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for contributor in &legacy {
            if !self.is_plugin_active(contributor.id()) {
                continue;
            }
            contributor.apply(ctx, state).await?;
        }
        let slices = self.collect_state_slices().await;
        for (plugin_id, value) in slices {
            state.plugin_state.insert(plugin_id, value);
        }
        Ok(())
    }

    /// Runs every registered [`MessageBlockDecorator`] across `lines` in registration order,
    /// isolating errors so one plugin cannot break chat loading.
    pub async fn decorate_messages(&self, lines: &mut [ChatMessage]) {
        if lines.is_empty() {
            return;
        }
        let decorators = self
            .message_decorators
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for decorator in decorators {
            let plugin_id = decorator.plugin_id();
            if !self.is_plugin_active(plugin_id) {
                continue;
            }
            if let Err(err) = decorator.decorate(lines).await {
                tracing::warn!(plugin = %plugin_id, %err, "message block decorator failed");
            }
        }
    }

    /// Whether at least one [`MessageBlockDecorator`] is registered.
    #[must_use]
    pub fn has_message_decorators(&self) -> bool {
        !self
            .message_decorators
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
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
            if !self.is_plugin_active(plugin_id) {
                continue;
            }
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
        for (owner_plugin_id, contributor) in contributors {
            if let Some(plugin_id) = owner_plugin_id.as_deref()
                && !self.is_plugin_active(plugin_id)
            {
                continue;
            }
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

    #[tokio::test]
    async fn state_registry_gates_turn_speaker_resolver_and_agent_policy_hook() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use opensecond_plugin_sdk::{
            AgentPolicyCheckInput, AgentPolicyDecision, NoAgentPolicyHook, NoTurnSpeakerResolver,
            SpeakerResolution, SpeakerRoutingInput,
        };

        let enabled = Arc::new(AtomicBool::new(true));
        let registry = PluginStateRegistry::new();
        let flag = Arc::clone(&enabled);
        registry.set_enabled_predicate(Arc::new(move |plugin_id: &str| {
            plugin_id != "agents" || flag.load(Ordering::Acquire)
        }));

        assert!(registry.turn_speaker_resolver().is_none());
        assert!(registry.agent_policy_hook().is_none());

        registry.register_plugin_turn_speaker_resolver("agents", Arc::new(NoTurnSpeakerResolver));
        registry.register_plugin_agent_policy_hook("agents", Arc::new(NoAgentPolicyHook));

        let resolver = registry.turn_speaker_resolver().unwrap();
        let res = resolver
            .resolve_turn(SpeakerRoutingInput {
                room_id: RoomId::MAIN,
                message_id: MessageId::new(1),
                text: "hi".to_owned(),
                author_is_user: true,
                author_agent_id: None,
                active_speaker_agent_id: None,
            })
            .await
            .unwrap();
        assert_eq!(res, SpeakerResolution::DefaultAssistant);

        let policy = registry.agent_policy_hook().unwrap();
        let decision = policy
            .evaluate(AgentPolicyCheckInput {
                agent_id: "main".to_owned(),
                room_id: Some(RoomId::MAIN),
                space_id: Some(SpaceId::PERSONAL),
                action: "ping".to_owned(),
                target: None,
            })
            .await
            .unwrap();
        assert_eq!(decision, AgentPolicyDecision::Allow);

        enabled.store(false, Ordering::Release);
        assert!(!registry.is_plugin_enabled("agents"));
        assert!(registry.turn_speaker_resolver().is_none());
        assert!(registry.agent_policy_hook().is_none());
    }
}
