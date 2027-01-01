// License: PolyForm-Noncommercial-1.0.0

//! Generic microkernel extension host sockets (`ADR 0042`).
//!
//! Defines zero-I/O contracts so plugins can:
//! - spawn, resume, cancel, and inspect core background agent runs via [`CoreRunService`];
//! - subscribe to generic lifecycle events ([`RunLifecycleEvent`], [`RoomDeletedEvent`],
//!   [`SpaceDeletedEvent`]);
//! - index and search plugin-owned documents via the shared FTS5 [`SearchIndexPort`];
//! - persist and query generic room badges via [`RoomBadgePort`];
//! - contribute cross-plugin "needs you" items ([`NeedsYouContributor`]) and live state slices
//!   ([`StateContributor`], [`PluginStateChangedEvent`]).

use std::fmt;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::chat::{ChatMessage, MessageBlock};
use opensecond_core::{MessageId, RoomId, SpaceId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PluginError;

/// Request to spawn a background agent run owned by the core runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreRunRequest {
    /// Room where the run executes and posts updates.
    pub room_id: RoomId,
    /// Prompt or instruction delivered to the run.
    pub prompt: String,
    /// Optional human-readable label for status and audit views.
    pub label: Option<String>,
    /// Optional structured caller metadata.
    pub metadata: Option<Value>,
}

/// Coarse status of a core-managed background run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoreRunStatus {
    /// Accepted and queued to start.
    Pending,
    /// Actively executing.
    Running,
    /// Paused awaiting owner approval or input.
    WaitingForApproval,
    /// Finished successfully.
    Completed,
    /// Terminated with an error.
    Failed,
    /// Cancelled before completion.
    Cancelled,
}

/// Handle returned when a core background run is spawned or resumed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreRunHandle {
    /// Stable run identifier assigned by the core runtime.
    pub run_id: String,
    /// Room bound to the run.
    pub room_id: RoomId,
    /// Initial or updated run status.
    pub status: CoreRunStatus,
}

/// Errors returned by [`CoreRunService`] operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreRunError {
    /// Referenced run does not exist.
    #[error("core run not found: {0}")]
    NotFound(String),
    /// Request was refused by policy, state, or missing host binding.
    #[error("core run refused: {0}")]
    Refused(String),
    /// Caller supplied invalid parameters.
    #[error("invalid core run request: {0}")]
    InvalidInput(String),
    /// Unexpected internal runtime error.
    #[error("core run error: {0}")]
    Internal(String),
}

/// Host port allowing plugins to spawn, cancel, resume, and inspect core background runs
/// without depending on server internals.
pub trait CoreRunService: Send + Sync + fmt::Debug + 'static {
    /// Spawns a new background run in `req.room_id`.
    fn spawn_run(&self, req: CoreRunRequest) -> BoxFuture<'_, Result<CoreRunHandle, CoreRunError>>;

    /// Requests cancellation of the run identified by `run_id`.
    fn cancel_run<'a>(&'a self, run_id: &'a str) -> BoxFuture<'a, Result<(), CoreRunError>>;

    /// Resumes a paused or waiting run, optionally supplying owner input.
    fn resume_run<'a>(
        &'a self,
        run_id: &'a str,
        input: Option<String>,
    ) -> BoxFuture<'a, Result<CoreRunHandle, CoreRunError>>;

    /// Queries the current status of `run_id`, returning `Ok(None)` when unknown.
    fn run_status<'a>(
        &'a self,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<CoreRunStatus>, CoreRunError>>;
}

/// Lifecycle transition kind emitted for a core-managed run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunLifecycleKind {
    /// Run began executing.
    Started,
    /// Run finished successfully.
    Completed,
    /// Run paused waiting for owner approval or input.
    WaitingForApproval,
    /// Run failed.
    Failed,
    /// Run was cancelled.
    Cancelled,
}

/// Post-commit lifecycle event emitted when a core run transitions state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunLifecycleEvent {
    /// Run identifier.
    pub run_id: String,
    /// Room hosting the run.
    pub room_id: RoomId,
    /// Space containing `room_id`, if known.
    pub space_id: Option<SpaceId>,
    /// Transition kind.
    pub kind: RunLifecycleKind,
    /// Optional concise summary or error detail.
    pub summary: Option<String>,
    /// Event timestamp.
    pub occurred_at: Timestamp,
}

/// Post-commit lifecycle event emitted after a room is deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomDeletedEvent {
    /// Deleted room identifier.
    pub room_id: RoomId,
    /// Space that contained the room, if known.
    pub space_id: Option<SpaceId>,
    /// Deletion timestamp.
    pub occurred_at: Timestamp,
}

/// Post-commit lifecycle event emitted after a Space is deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceDeletedEvent {
    /// Deleted Space identifier.
    pub space_id: SpaceId,
    /// Deletion timestamp.
    pub occurred_at: Timestamp,
}

/// Observer hook invoked asynchronously after a core run lifecycle transition (`on_run_event`).
pub trait RunEventHook: Send + Sync + fmt::Debug + 'static {
    /// Handles a committed [`RunLifecycleEvent`].
    fn on_run_event<'a>(
        &'a self,
        event: &'a RunLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>>;
}

/// Observer hook invoked asynchronously after a room is deleted (`on_room_deleted`).
pub trait RoomDeletedHook: Send + Sync + fmt::Debug + 'static {
    /// Cleans up plugin state owned by `event.room_id`.
    fn on_room_deleted<'a>(
        &'a self,
        event: &'a RoomDeletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>>;
}

/// Observer hook invoked asynchronously after a Space is deleted (`on_space_deleted`).
pub trait SpaceDeletedHook: Send + Sync + fmt::Debug + 'static {
    /// Cleans up plugin state owned by `event.space_id`.
    fn on_space_deleted<'a>(
        &'a self,
        event: &'a SpaceDeletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>>;
}

/// Plugin-owned document indexed in the shared FTS5 search socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchDoc {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Plugin-unique document identifier.
    pub doc_id: String,
    /// Optional Space scope filter.
    pub space_id: Option<SpaceId>,
    /// Optional room scope filter.
    pub room_id: Option<RoomId>,
    /// Plugin-defined document kind (e.g., `"note"`, `"task"`).
    pub kind: String,
    /// Document title (weighted higher than `body`).
    pub title: String,
    /// Full-text searchable body text.
    pub body: String,
    /// RFC 3339 timestamp string representing the document's last update.
    pub updated_at: String,
}

/// Query passed to [`SearchIndexPort::search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    /// FTS5 query string.
    pub query: String,
    /// Optional Space filter.
    pub space_id: Option<SpaceId>,
    /// Optional room filter.
    pub room_id: Option<RoomId>,
    /// Optional plugin filter.
    pub plugin_id: Option<String>,
    /// Optional document kind filter.
    pub kind: Option<String>,
    /// Maximum number of hits to return.
    pub limit: usize,
}

/// Ranked full-text search hit returned by [`SearchIndexPort::search`].
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Plugin-unique document identifier.
    pub doc_id: String,
    /// Optional Space scope.
    pub space_id: Option<SpaceId>,
    /// Optional room scope.
    pub room_id: Option<RoomId>,
    /// Plugin-defined document kind.
    pub kind: String,
    /// Document title.
    pub title: String,
    /// Highlight-free body snippet produced by FTS5.
    pub snippet: String,
    /// Raw BM25 rank score (lower is better in SQLite FTS5).
    pub score: f64,
    /// RFC 3339 timestamp string representing the document's last update.
    pub updated_at: String,
}

/// Generic FTS5 search index port shared across plugins.
pub trait SearchIndexPort: Send + Sync + fmt::Debug + 'static {
    /// Inserts or updates a searchable document keyed by `(doc.plugin_id, doc.doc_id)`.
    fn upsert(&self, doc: SearchDoc) -> BoxFuture<'_, Result<(), PluginError>>;

    /// Deletes a single document identified by `(plugin_id, doc_id)`.
    fn remove<'a>(
        &'a self,
        plugin_id: &'a str,
        doc_id: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    /// Deletes all indexed documents belonging to `plugin_id`.
    fn remove_plugin<'a>(&'a self, plugin_id: &'a str) -> BoxFuture<'a, Result<(), PluginError>>;

    /// Executes a scoped full-text search and returns ranked hits.
    fn search(&self, query: SearchQuery) -> BoxFuture<'_, Result<Vec<SearchHit>, PluginError>>;
}

/// Generic badge attached to a room by a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomBadge {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Target room identifier.
    pub room_id: RoomId,
    /// Plugin-defined badge kind (unique per `(plugin_id, room_id)`).
    pub kind: String,
    /// Short display label.
    pub label: String,
    /// Optional numeric count (0 when non-numeric).
    pub count: i64,
    /// Visual tone hint (e.g., `"neutral"`, `"info"`, `"warning"`, `"danger"`).
    pub tone: String,
    /// RFC 3339 timestamp string representing the badge's last update.
    pub updated_at: String,
}

/// Generic room badge storage port shared across plugins and client snapshots.
pub trait RoomBadgePort: Send + Sync + fmt::Debug + 'static {
    /// Inserts or updates a badge keyed by `(badge.plugin_id, badge.room_id, badge.kind)`.
    fn set_badge(&self, badge: RoomBadge) -> BoxFuture<'_, Result<(), PluginError>>;

    /// Removes the badge identified by `(plugin_id, room_id, kind)`.
    fn clear_badge<'a>(
        &'a self,
        plugin_id: &'a str,
        room_id: RoomId,
        kind: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    /// Lists all badges attached to `room_id`.
    fn badges_for_room(
        &self,
        room_id: RoomId,
    ) -> BoxFuture<'_, Result<Vec<RoomBadge>, PluginError>>;

    /// Batch-loads all badges attached to any room in `room_ids`.
    fn badges_for_rooms<'a>(
        &'a self,
        room_ids: &'a [RoomId],
    ) -> BoxFuture<'a, Result<Vec<RoomBadge>, PluginError>>;
}

/// Actionable "needs you" item contributed by a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NeedsYouItem {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Plugin-unique item identifier.
    pub item_id: String,
    /// Optional Space scope.
    pub space_id: Option<SpaceId>,
    /// Optional related room identifier.
    pub room_id: Option<RoomId>,
    /// Short headline shown to the owner.
    pub title: String,
    /// Optional supporting detail text.
    pub detail: Option<String>,
    /// Urgency hint (e.g., `"low"`, `"normal"`, `"high"`, `"critical"`).
    pub urgency: String,
    /// Optional client deep-link or route to resolve the item.
    pub action_route: Option<String>,
    /// RFC 3339 timestamp string representing the item's last update.
    pub updated_at: String,
}

/// Contributor trait supplying actionable "needs you" items across Spaces.
pub trait NeedsYouContributor: Send + Sync + fmt::Debug + 'static {
    /// Returns pending items, optionally filtered to `space_id`.
    fn items(&self, space_id: Option<SpaceId>) -> BoxFuture<'_, Vec<NeedsYouItem>>;
}

/// Contributor trait publishing a plugin-owned JSON state slice into aggregated state snapshots.
pub trait StateContributor: Send + Sync + fmt::Debug + 'static {
    /// Stable plugin identifier used as the key in aggregated state maps.
    fn plugin_id(&self) -> &'static str;

    /// Returns the plugin's current serialized state slice.
    fn state_slice(&self) -> BoxFuture<'_, Value>;
}

/// Parameters for creating a bounded room on behalf of a plugin via [`RoomWriter`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPluginBoundedRoom {
    /// Parent ongoing channel or parent bounded thread.
    pub parent_room_id: RoomId,
    /// Optional anchor message inside `parent_room_id`.
    pub anchor_message_id: Option<MessageId>,
    /// Display title for the new bounded room.
    pub title: String,
    /// Optional assigned agent id (defaults to `"main"` when omitted).
    pub assignee_agent_id: Option<String>,
    /// When `true`, assigns the thread to the human owner instead of an agent.
    pub assign_human: bool,
}

/// Narrow kernel write port allowing plugins to create bounded rooms, post messages or event
/// lines, and update room titles without importing server internals or DB stores.
pub trait RoomWriter: Send + Sync + fmt::Debug + 'static {
    /// Creates a task-free Core bounded room under `req.parent_room_id`.
    fn create_bounded_room(
        &self,
        req: NewPluginBoundedRoom,
    ) -> BoxFuture<'_, Result<RoomId, PluginError>>;

    /// Posts a persisted chat message (`author`: `"user"` or `"assistant"`) with optional blocks
    /// into `room_id`, publishing live & sync updates.
    fn post_message(
        &self,
        room_id: RoomId,
        author: &str,
        text: String,
        blocks: Vec<MessageBlock>,
    ) -> BoxFuture<'_, Result<MessageId, PluginError>>;

    /// Posts a persisted event line (`author = "event"`) into `room_id`, publishing live updates.
    fn post_event_line(
        &self,
        room_id: RoomId,
        text: String,
    ) -> BoxFuture<'_, Result<MessageId, PluginError>>;

    /// Updates the display title of `room_id`.
    fn update_room_title(
        &self,
        room_id: RoomId,
        title: String,
    ) -> BoxFuture<'_, Result<(), PluginError>>;
}

/// Generic post-load decorator hook allowing plugins to hydrate domain-specific message blocks
/// or inline metadata (for example, live decision cards, issue cards, or task proposals) without
/// Core chat services importing plugin stores.
pub trait MessageBlockDecorator: Send + Sync + fmt::Debug + 'static {
    /// Owning plugin identifier.
    fn plugin_id(&self) -> &'static str;

    /// Decorates or hydrates `lines` in place before returning history, state, or live messages.
    fn decorate<'a>(
        &'a self,
        lines: &'a mut [ChatMessage],
    ) -> BoxFuture<'a, Result<(), PluginError>>;
}

/// Event emitted when a plugin's aggregated state slice changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginStateChangedEvent {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Optional monotonically increasing revision number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// Optional replacement or delta JSON payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::context::PluginContext;
    use crate::hooks::HookRegistrar;
    use crate::manifest::{Capability, HookKind, PluginManifest};

    const SOCKET_MANIFEST: PluginManifest = PluginManifest {
        id: Cow::Borrowed("socket-test"),
        name: Cow::Borrowed("Socket Test"),
        version: Cow::Borrowed("0.1.0"),
        description: Cow::Borrowed("Tests generic extension host sockets"),
        capabilities: Cow::Borrowed(&[Capability::ReadRooms]),
        hooks: Cow::Borrowed(&[
            HookKind::OnRunEvent,
            HookKind::OnRoomDeleted,
            HookKind::OnSpaceDeleted,
        ]),
        migrations: Cow::Borrowed(&[]),
        ui_slots: Cow::Borrowed(&[]),
        settings_schema: None,
        default_enabled: true,
    };

    #[derive(Debug)]
    struct StubRunService;

    impl CoreRunService for StubRunService {
        fn spawn_run(
            &self,
            req: CoreRunRequest,
        ) -> BoxFuture<'_, Result<CoreRunHandle, CoreRunError>> {
            Box::pin(async move {
                Ok(CoreRunHandle {
                    run_id: "run-1".to_owned(),
                    room_id: req.room_id,
                    status: CoreRunStatus::Pending,
                })
            })
        }

        fn cancel_run<'a>(&'a self, _run_id: &'a str) -> BoxFuture<'a, Result<(), CoreRunError>> {
            Box::pin(async { Ok(()) })
        }

        fn resume_run<'a>(
            &'a self,
            run_id: &'a str,
            _input: Option<String>,
        ) -> BoxFuture<'a, Result<CoreRunHandle, CoreRunError>> {
            let run_id = run_id.to_owned();
            Box::pin(async move {
                Ok(CoreRunHandle {
                    run_id,
                    room_id: RoomId::MAIN,
                    status: CoreRunStatus::Running,
                })
            })
        }

        fn run_status<'a>(
            &'a self,
            _run_id: &'a str,
        ) -> BoxFuture<'a, Result<Option<CoreRunStatus>, CoreRunError>> {
            Box::pin(async { Ok(Some(CoreRunStatus::Running)) })
        }
    }

    #[derive(Debug)]
    struct StubSearch;

    impl SearchIndexPort for StubSearch {
        fn upsert(&self, _doc: SearchDoc) -> BoxFuture<'_, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }

        fn remove<'a>(
            &'a self,
            _plugin_id: &'a str,
            _doc_id: &'a str,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }

        fn remove_plugin<'a>(
            &'a self,
            _plugin_id: &'a str,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }

        fn search(
            &self,
            _query: SearchQuery,
        ) -> BoxFuture<'_, Result<Vec<SearchHit>, PluginError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    #[derive(Debug)]
    struct StubBadges;

    impl RoomBadgePort for StubBadges {
        fn set_badge(&self, _badge: RoomBadge) -> BoxFuture<'_, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }

        fn clear_badge<'a>(
            &'a self,
            _plugin_id: &'a str,
            _room_id: RoomId,
            _kind: &'a str,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }

        fn badges_for_room(
            &self,
            _room_id: RoomId,
        ) -> BoxFuture<'_, Result<Vec<RoomBadge>, PluginError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn badges_for_rooms<'a>(
            &'a self,
            _room_ids: &'a [RoomId],
        ) -> BoxFuture<'a, Result<Vec<RoomBadge>, PluginError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    #[derive(Debug)]
    struct StubHooks;

    impl RunEventHook for StubHooks {
        fn on_run_event<'a>(
            &'a self,
            _event: &'a RunLifecycleEvent,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    impl RoomDeletedHook for StubHooks {
        fn on_room_deleted<'a>(
            &'a self,
            _event: &'a RoomDeletedEvent,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    impl SpaceDeletedHook for StubHooks {
        fn on_space_deleted<'a>(
            &'a self,
            _event: &'a SpaceDeletedEvent,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn context_socket_ports_default_to_none_and_wire_when_supplied() {
        let bare = PluginContext::builder(SOCKET_MANIFEST).build();
        assert!(bare.core_runs().is_none());
        assert!(bare.search_index().is_none());
        assert!(bare.room_badges().is_none());

        let wired = PluginContext::builder(SOCKET_MANIFEST)
            .with_core_runs(Arc::new(StubRunService))
            .with_search_index(Arc::new(StubSearch))
            .with_room_badges(Arc::new(StubBadges))
            .build();
        let handle = wired
            .core_runs()
            .unwrap()
            .spawn_run(CoreRunRequest {
                room_id: RoomId::MAIN,
                prompt: "check".to_owned(),
                label: Some("smoke".to_owned()),
                metadata: None,
            })
            .await
            .unwrap();
        assert_eq!(handle.status, CoreRunStatus::Pending);
        assert!(wired.search_index().is_some());
        assert!(wired.room_badges().is_some());
    }

    #[test]
    fn lifecycle_hook_kinds_round_trip_and_register() {
        for (kind, name) in [
            (HookKind::OnRunEvent, "on_run_event"),
            (HookKind::OnRoomDeleted, "on_room_deleted"),
            (HookKind::OnSpaceDeleted, "on_space_deleted"),
        ] {
            assert_eq!(kind.as_str(), name);
            assert_eq!(HookKind::from_str_name(name), Some(kind));
            assert_eq!(kind.required_capability(), Capability::ReadRooms);
        }

        let mut registrar = HookRegistrar::new(&SOCKET_MANIFEST);
        let hooks = Arc::new(StubHooks);
        registrar
            .on_run_event(Arc::clone(&hooks) as Arc<dyn RunEventHook>)
            .unwrap();
        registrar
            .on_room_deleted(Arc::clone(&hooks) as Arc<dyn RoomDeletedHook>)
            .unwrap();
        registrar
            .on_space_deleted(hooks as Arc<dyn SpaceDeletedHook>)
            .unwrap();
        let regs = registrar.into_registrations();
        assert_eq!(regs.on_run_event.len(), 1);
        assert_eq!(regs.on_room_deleted.len(), 1);
        assert_eq!(regs.on_space_deleted.len(), 1);
    }

    #[test]
    fn plugin_state_changed_event_serializes_camel_case() {
        let evt = PluginStateChangedEvent {
            plugin_id: "tasks".to_owned(),
            revision: Some(42),
            payload: Some(json!({ "open": 3 })),
        };
        let value = serde_json::to_value(&evt).unwrap();
        assert_eq!(value["pluginId"], "tasks");
        assert_eq!(value["revision"], 42);
        assert_eq!(value["payload"]["open"], 3);
        let round_trip: PluginStateChangedEvent = serde_json::from_value(value).unwrap();
        assert_eq!(round_trip, evt);
    }
}
