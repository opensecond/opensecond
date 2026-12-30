//! Read-only kernel reader implementations (`TaskReader`, `RoomReader`, `TurnReader`,
//! `CalendarReader`, `MemoryReader`, `HealthReader`, `DarkStatusReader`, `OutageReader`) and
//! `PluginStorageBackend` bridging `opensecond_db::PluginStore`.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::agent_provider::ClaudeCliState;
use opensecond_api::chat::{ChatMessage, MessageBlock};
use opensecond_api::connection_catalog::{CatalogEntry, CatalogQuery};
use opensecond_api::connections::{ConnectionKind, ConnectionStatus, ConnectionsQuery};
use opensecond_api::health_today::HealthToday;
use opensecond_api::onboarding::HostingMode;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::forget::Tombstone;
use opensecond_core::memory::learning::{Lesson, TRIAL_DAYS};
use opensecond_core::memory::recall::{Filter, Found, ReadableScope};
use opensecond_core::message::{Author, HistoryQuery};
use opensecond_core::session::DeviceSummary;
use opensecond_core::task::{ProjectId, TaskId};
use opensecond_core::{MessageId, RoomId, SpaceId, is_mobile_platform};
use opensecond_db::{
    Database, DependencyStore, MessageStore, PRIMARY_MACHINE_ID, PluginStore, ProjectStore,
    RoomStore, ScopeStore, SqlValue, TaskStore, WORKSPACE_ROLE,
};
use opensecond_plugin_sdk::{
    AiReadiness, CalendarEventSummary, CalendarReader, DarkStatusReader, DarkStatusSnapshot,
    EpisodeQuery, EpisodeSearch, FeaturedConnectorReadiness, GuidedTurnRequest, GuidedTurnResult,
    HealthReader, HealthSyncSnapshot, HostedProviderConfig, HostingReadiness, MemoryReader,
    MemorySnapshot, MintedPairingLink, OnboardingHost, OutageReader, PluginError, PluginManifest,
    PluginStorageBackend, RecallIndexStats, RoomReader, RoomSummary, SkippedSource, SqlParam,
    SqlRow, TaskPlanStepSummary, TaskReader, TaskSummary, TurnMessageSummary, TurnReader,
    WorkspaceReadinessReader, WorkspaceReadinessSnapshot, timestamp_to_api,
};
use serde_json::Value;

use crate::app::{AppState, Inner};
use crate::services::agent_provider::ThinksWith;
use crate::services::calendar::{CalendarService, text_of, truthy};
use crate::services::dark::DarkService;
use crate::services::facts::FactService;
use crate::services::health_data::HealthDataService;
use crate::services::learning::LearningService;
use crate::services::pairing::CodeMaker;
use crate::services::recall::RecallService;

/// Read-only adapter exposing [`TaskStore`] via [`TaskReader`].
#[derive(Clone, Debug)]
pub struct KernelTaskReader {
    tasks: TaskStore,
}

impl KernelTaskReader {
    /// Wraps `tasks`.
    #[must_use]
    pub fn new(tasks: TaskStore) -> Self {
        Self { tasks }
    }
}

impl TaskReader for KernelTaskReader {
    fn get_task(&self, id: TaskId) -> BoxFuture<'_, Result<Option<TaskSummary>, PluginError>> {
        Box::pin(async move {
            let task = self
                .tasks
                .get(id)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(task.map(|t| TaskSummary {
                id: t.id,
                title: t.title,
                status: t.status,
                updated_at: t.updated,
                parent: t.parent,
                project: t.pid,
                space: t.space,
            }))
        })
    }

    fn list_open_tasks(
        &self,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<TaskSummary>, PluginError>> {
        Box::pin(async move {
            let mut tasks = self
                .tasks
                .open()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            tasks.sort_by_key(|a| std::cmp::Reverse(a.updated));
            tasks.truncate(limit);
            Ok(tasks
                .into_iter()
                .map(|t| TaskSummary {
                    id: t.id,
                    title: t.title,
                    status: t.status,
                    updated_at: t.updated,
                    parent: t.parent,
                    project: t.pid,
                    space: t.space,
                })
                .collect())
        })
    }

    fn task_plan(
        &self,
        id: TaskId,
    ) -> BoxFuture<'_, Result<Vec<TaskPlanStepSummary>, PluginError>> {
        Box::pin(async move {
            let plan = self
                .tasks
                .plan(id)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(plan
                .map_or_default(|p| p.steps)
                .into_iter()
                .map(|s| TaskPlanStepSummary {
                    id: s.id,
                    parent: s.parent,
                    title: s.title,
                    state: s.state,
                    note: s.note,
                })
                .collect())
        })
    }
}

/// Read-only adapter exposing [`RoomStore`] via [`RoomReader`].
#[derive(Clone, Debug)]
pub struct KernelRoomReader {
    rooms: RoomStore,
    scopes: Option<ScopeStore>,
}

impl KernelRoomReader {
    /// Wraps `rooms`.
    #[must_use]
    pub fn new(rooms: RoomStore) -> Self {
        Self {
            rooms,
            scopes: None,
        }
    }

    /// Attaches [`ScopeStore`] so callers can inspect each room's ADR 0045 Space partition.
    #[must_use]
    pub fn with_scopes(mut self, scopes: ScopeStore) -> Self {
        self.scopes = Some(scopes);
        self
    }
}

impl RoomReader for KernelRoomReader {
    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<RoomSummary>, PluginError>> {
        Box::pin(async move {
            let room = self
                .rooms
                .get(id)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(room.map(|r| RoomSummary {
                id: r.id,
                name: r.name.clone(),
                task: r.task,
                parent: r.parent,
                project: r.project,
                archived: r.is_archived(),
            }))
        })
    }

    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<RoomSummary>, PluginError>> {
        Box::pin(async move {
            let rooms = self
                .rooms
                .list()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(rooms
                .into_iter()
                .map(|r| RoomSummary {
                    archived: r.is_archived(),
                    id: r.id,
                    name: r.name,
                    task: r.task,
                    parent: r.parent,
                    project: r.project,
                })
                .collect())
        })
    }

    fn room_space(&self, id: RoomId) -> BoxFuture<'_, Result<Option<SpaceId>, PluginError>> {
        Box::pin(async move {
            let Some(scopes) = &self.scopes else {
                return Ok(None);
            };
            let meta = scopes
                .meta(id)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(meta.map(|m| m.space))
        })
    }

    fn room_spaces(&self) -> BoxFuture<'_, Result<HashMap<RoomId, SpaceId>, PluginError>> {
        Box::pin(async move {
            let Some(scopes) = &self.scopes else {
                return Ok(HashMap::new());
            };
            let metas = scopes
                .all_meta()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(metas.into_iter().map(|m| (m.room, m.space)).collect())
        })
    }
}

/// Read-only adapter exposing [`MessageStore`] via [`TurnReader`].
#[derive(Clone, Debug)]
pub struct KernelTurnReader {
    messages: MessageStore,
}

impl KernelTurnReader {
    /// Wraps `messages`.
    #[must_use]
    pub fn new(messages: MessageStore) -> Self {
        Self { messages }
    }
}

impl TurnReader for KernelTurnReader {
    fn recent_messages(
        &self,
        room: RoomId,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<TurnMessageSummary>, PluginError>> {
        Box::pin(async move {
            let capped = u64::try_from(limit.min(200)).unwrap_or(200);
            let messages = if capped == 0 {
                Vec::new()
            } else {
                let page = self
                    .messages
                    .latest_page(room, capped)
                    .await
                    .map_err(|err| PluginError::Storage(err.to_string()))?;
                if page.messages.is_empty() {
                    self.messages
                        .page(room, HistoryQuery::default())
                        .await
                        .map_err(|err| PluginError::Storage(err.to_string()))?
                } else {
                    page.messages
                }
            };
            Ok(messages
                .into_iter()
                .map(|m| TurnMessageSummary {
                    id: m.id,
                    room: m.room,
                    author: match m.author {
                        Author::User => "owner".to_owned(),
                        Author::Assistant => "assistant".to_owned(),
                        Author::Event => "event".to_owned(),
                    },
                    text: m.text,
                    created_at: m.created_at,
                })
                .collect())
        })
    }

    fn messages_after(
        &self,
        room: RoomId,
        after: MessageId,
    ) -> BoxFuture<'_, Result<Vec<TurnMessageSummary>, PluginError>> {
        Box::pin(async move {
            let messages = self
                .messages
                .page(
                    room,
                    HistoryQuery {
                        before: None,
                        after: Some(after),
                    },
                )
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(messages
                .into_iter()
                .map(|m| TurnMessageSummary {
                    id: m.id,
                    room: m.room,
                    author: match m.author {
                        Author::User => "owner".to_owned(),
                        Author::Assistant => "assistant".to_owned(),
                        Author::Event => "event".to_owned(),
                    },
                    text: m.text,
                    created_at: m.created_at,
                })
                .collect())
        })
    }
}

/// Kernel adapter exposing [`opensecond_db::PluginStore`] through [`PluginStorageBackend`].
#[derive(Clone, Debug)]
pub struct DbPluginStorage {
    store: PluginStore,
}

impl DbPluginStorage {
    /// Wraps `store`.
    #[must_use]
    pub fn new(store: PluginStore) -> Self {
        Self { store }
    }
}

fn map_param(param: SqlParam) -> SqlValue {
    match param {
        SqlParam::Null => SqlValue::Null,
        SqlParam::Integer(v) => SqlValue::Integer(v),
        SqlParam::Real(v) => SqlValue::Real(v),
        SqlParam::Text(v) => SqlValue::Text(v),
        SqlParam::Blob(v) => SqlValue::Blob(v),
    }
}

impl PluginStorageBackend for DbPluginStorage {
    fn plugin_id(&self) -> &str {
        self.store.plugin_id()
    }

    fn table_prefix(&self) -> &str {
        self.store.table_prefix()
    }

    fn execute<'a>(
        &'a self,
        sql: &'a str,
        params: Vec<SqlParam>,
    ) -> BoxFuture<'a, Result<u64, PluginError>> {
        Box::pin(async move {
            let mapped = params.into_iter().map(map_param).collect();
            self.store
                .execute(sql, mapped)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn query<'a>(
        &'a self,
        sql: &'a str,
        params: Vec<SqlParam>,
    ) -> BoxFuture<'a, Result<Vec<SqlRow>, PluginError>> {
        Box::pin(async move {
            let mapped = params.into_iter().map(map_param).collect();
            self.store
                .query(sql, mapped)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn get_setting<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, PluginError>> {
        Box::pin(async move {
            self.store
                .settings()
                .get_json(key)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn set_setting<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.store
                .settings()
                .set_json(key, &value)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn delete_setting<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.store
                .settings()
                .delete(key)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }
}

/// Read-only adapter exposing [`CalendarService`] via [`CalendarReader`].
#[derive(Clone, Debug)]
pub struct KernelCalendarReader {
    calendar: CalendarService,
}

impl KernelCalendarReader {
    /// Wraps `calendar`.
    #[must_use]
    pub fn new(calendar: CalendarService) -> Self {
        Self { calendar }
    }
}

impl CalendarReader for KernelCalendarReader {
    fn events_starting(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<CalendarEventSummary>, PluginError>> {
        Box::pin(async move {
            let events = self
                .calendar
                .starting(from, to)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(events
                .iter()
                .map(|event| CalendarEventSummary {
                    title: text_of(event.get("title")),
                    start: text_of(event.get("start")),
                    end: event.get("end").and_then(Value::as_str).map(str::to_owned),
                    kind: event.get("kind").and_then(Value::as_str).map(str::to_owned),
                    location: truthy(event.get("location")).then(|| text_of(event.get("location"))),
                    people: event
                        .get("people")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok()),
                    notes: truthy(event.get("notes")).then(|| text_of(event.get("notes"))),
                    all_day: truthy(event.get("allDay")),
                })
                .collect())
        })
    }
}

/// What a plugin's routines skip while a connection is out (ADR 0046): the routine's
/// dependency links to an outage, behind the plugin's own declared capabilities only.
#[derive(Clone, Debug)]
pub(crate) struct KernelOutageReader {
    store: DependencyStore,
    capabilities: Vec<String>,
}

impl KernelOutageReader {
    pub(crate) fn new(store: DependencyStore, manifest: &PluginManifest) -> Self {
        Self {
            store,
            capabilities: manifest
                .capabilities
                .iter()
                .map(|c| c.as_str().to_owned())
                .collect(),
        }
    }
}

impl OutageReader for KernelOutageReader {
    fn skipped(&self, routine: &str) -> BoxFuture<'_, Result<Vec<SkippedSource>, PluginError>> {
        let routine = routine.to_owned();
        Box::pin(async move {
            let out = crate::services::connections::skipped_for_routine(&self.store, &routine)
                .await
                .map_err(|e| PluginError::Internal(e.to_string()))?;
            Ok(out
                .into_iter()
                .filter(|s| self.capabilities.contains(&s.capability))
                .collect())
        })
    }
}

/// Fallback empty [`CalendarReader`] when `PluginRegistry` boots outside `AppState`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EmptyCalendarReader;

impl CalendarReader for EmptyCalendarReader {
    fn events_starting(
        &self,
        _from: Timestamp,
        _to: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<CalendarEventSummary>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Read-only adapter exposing [`LearningService`], [`FactService`], [`RecallService`], and
/// [`ProjectStore`] via [`MemoryReader`].
#[derive(Clone, Debug)]
pub struct KernelMemoryReader {
    learning: LearningService,
    facts: FactService,
    recall: Option<RecallService>,
    projects: Option<ProjectStore>,
}

impl KernelMemoryReader {
    /// Wraps `learning` and `facts`.
    #[must_use]
    pub fn new(learning: LearningService, facts: FactService) -> Self {
        Self {
            learning,
            facts,
            recall: None,
            projects: None,
        }
    }

    /// Attaches [`RecallService`] for read-only recall search and index stats.
    #[must_use]
    pub fn with_recall(mut self, recall: RecallService) -> Self {
        self.recall = Some(recall);
        self
    }

    /// Attaches [`ProjectStore`] for resolving project names in profile previews.
    #[must_use]
    pub fn with_projects(mut self, projects: ProjectStore) -> Self {
        self.projects = Some(projects);
        self
    }
}

impl MemoryReader for KernelMemoryReader {
    fn snapshot(&self) -> BoxFuture<'_, Result<MemorySnapshot, PluginError>> {
        Box::pin(async move {
            let trials = self
                .learning
                .trials()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            let recent_corrections = self
                .learning
                .corrections(TRIAL_DAYS * 2)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            let untriaged_candidates = self
                .learning
                .untriaged(TRIAL_DAYS)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            let pending_facts = self
                .facts
                .facts(None)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?
                .into_iter()
                .filter(|fact| fact.pending)
                .collect();
            Ok(MemorySnapshot {
                trials,
                recent_corrections,
                untriaged_candidates,
                pending_facts,
            })
        })
    }

    fn list_facts<'a>(
        &'a self,
        category: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Fact>, PluginError>> {
        Box::pin(async move {
            self.facts
                .facts(category)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn list_lessons(&self) -> BoxFuture<'_, Result<Vec<Lesson>, PluginError>> {
        Box::pin(async move {
            self.learning
                .lessons()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn list_tombstones(&self) -> BoxFuture<'_, Result<Vec<Tombstone>, PluginError>> {
        Box::pin(async move {
            self.facts
                .tombstones()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn search_recall<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
        filter: &'a Filter,
        scope: &'a ReadableScope,
    ) -> BoxFuture<'a, Result<Found, PluginError>> {
        Box::pin(async move {
            let Some(recall) = &self.recall else {
                return Ok(Found::default());
            };
            recall
                .search(query, limit, filter, scope)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn search_episodes<'a>(
        &'a self,
        query: &'a EpisodeQuery,
    ) -> BoxFuture<'a, Result<EpisodeSearch, PluginError>> {
        Box::pin(async move {
            let Some(recall) = &self.recall else {
                return Ok(EpisodeSearch::default());
            };
            match tokio::time::timeout(query.budget, recall.search_episodes(query)).await {
                Ok(found) => found.map_err(|err| PluginError::Storage(err.to_string())),
                Err(_) => Ok(EpisodeSearch {
                    degraded: true,
                    ..EpisodeSearch::default()
                }),
            }
        })
    }

    fn recall_stats(&self) -> BoxFuture<'_, Result<RecallIndexStats, PluginError>> {
        Box::pin(async move {
            let Some(recall) = &self.recall else {
                return Ok(RecallIndexStats::default());
            };
            recall
                .stats()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn project_name(&self, id: ProjectId) -> BoxFuture<'_, Result<Option<String>, PluginError>> {
        Box::pin(async move {
            let Some(projects) = &self.projects else {
                return Ok(None);
            };
            let project = projects
                .get(id)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(project.map(|p| p.name))
        })
    }
}

/// Fallback empty [`MemoryReader`] when `PluginRegistry` boots outside `AppState`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EmptyMemoryReader;

impl MemoryReader for EmptyMemoryReader {
    fn snapshot(&self) -> BoxFuture<'_, Result<MemorySnapshot, PluginError>> {
        Box::pin(async { Ok(MemorySnapshot::default()) })
    }
}

/// Read-only adapter exposing [`HealthDataService`] via [`HealthReader`].
#[derive(Clone, Debug)]
pub struct KernelHealthReader {
    health: HealthDataService,
}

impl KernelHealthReader {
    /// Wraps `health`.
    #[must_use]
    pub fn new(health: HealthDataService) -> Self {
        Self { health }
    }
}

impl HealthReader for KernelHealthReader {
    fn today(&self) -> BoxFuture<'_, Result<Option<HealthToday>, PluginError>> {
        Box::pin(async move {
            self.health
                .now()
                .await
                .map(Some)
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn recent_health_days(&self, limit: u64) -> BoxFuture<'_, Result<Vec<Value>, PluginError>> {
        Box::pin(async move {
            self.health
                .raw_recent_health_days(limit)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn recent_screentime_days(&self, days: i64) -> BoxFuture<'_, Result<Vec<Value>, PluginError>> {
        Box::pin(async move {
            self.health
                .raw_recent_screentime_days(days)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }

    fn sync_snapshot(&self) -> BoxFuture<'_, Result<HealthSyncSnapshot, PluginError>> {
        Box::pin(async move {
            self.health
                .sync_snapshot()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))
        })
    }
}

/// Fallback empty [`HealthReader`] when `PluginRegistry` boots outside `AppState`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EmptyHealthReader;

impl HealthReader for EmptyHealthReader {}

/// Read-only non-sensitive status adapter exposing [`DarkService`] via [`DarkStatusReader`]
/// without opening `dark.db`.
#[derive(Clone, Debug)]
pub struct KernelDarkStatusReader {
    dark: DarkService,
}

impl KernelDarkStatusReader {
    /// Wraps `dark`.
    #[must_use]
    pub fn new(dark: DarkService) -> Self {
        Self { dark }
    }
}

impl DarkStatusReader for KernelDarkStatusReader {
    fn status(&self) -> BoxFuture<'_, Result<DarkStatusSnapshot, PluginError>> {
        Box::pin(async move { Ok(self.dark.status_snapshot()) })
    }
}

/// Fallback empty [`DarkStatusReader`] when `PluginRegistry` boots outside `AppState`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EmptyDarkStatusReader;

impl DarkStatusReader for EmptyDarkStatusReader {}

/// Fallback empty [`WorkspaceReadinessReader`] when `PluginRegistry` boots outside `AppState`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EmptyWorkspaceReadinessReader;

impl WorkspaceReadinessReader for EmptyWorkspaceReadinessReader {}

/// Fallback [`OnboardingHost`] when `PluginRegistry` boots outside `AppState`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EmptyOnboardingHost;

impl OnboardingHost for EmptyOnboardingHost {
    fn mint_pairing_link(&self) -> BoxFuture<'_, Result<MintedPairingLink, PluginError>> {
        Box::pin(async {
            Err(PluginError::Internal(
                "onboarding host not bound to kernel AppState".to_owned(),
            ))
        })
    }

    fn append_guided_turn(
        &self,
        _req: GuidedTurnRequest,
    ) -> BoxFuture<'_, Result<GuidedTurnResult, PluginError>> {
        Box::pin(async {
            Err(PluginError::Internal(
                "onboarding host not bound to kernel AppState".to_owned(),
            ))
        })
    }

    fn attach_block_or_post(
        &self,
        _room: RoomId,
        _fallback_text: String,
        _block: MessageBlock,
    ) -> BoxFuture<'_, Result<Option<ChatMessage>, PluginError>> {
        Box::pin(async { Ok(None) })
    }
}

/// Consolidated read-only onboarding snapshot reader backed by kernel services and SQLite stores.
#[derive(Clone, Debug)]
pub struct KernelWorkspaceReadinessReader {
    db: Database,
    app: Arc<OnceLock<Weak<Inner>>>,
}

impl KernelWorkspaceReadinessReader {
    /// Creates an unbound readiness reader over `db` (call `Self::bind` once [`AppState`] exists).
    #[must_use]
    pub fn new(db: Database) -> Self {
        Self {
            db,
            app: Arc::default(),
        }
    }

    /// Binds this reader to the weak kernel state without forming an `Arc` cycle.
    pub(crate) fn bind(&self, inner: Weak<Inner>) {
        drop(self.app.set(inner));
    }

    fn upgrade_app(&self) -> Result<AppState, PluginError> {
        let weak = self.app.get().ok_or_else(|| {
            PluginError::Internal("workspace readiness reader not bound to AppState".to_owned())
        })?;
        let arc = weak
            .upgrade()
            .ok_or_else(|| PluginError::Internal("kernel AppState has been dropped".to_owned()))?;
        Ok(AppState::from_inner(arc))
    }
}

impl WorkspaceReadinessReader for KernelWorkspaceReadinessReader {
    fn snapshot(&self) -> BoxFuture<'_, Result<WorkspaceReadinessSnapshot, PluginError>> {
        Box::pin(async move {
            let app = self.upgrade_app()?;
            let ai = read_ai_readiness(&app).await?;
            let (non_ai_connections_count, catalog_total_count, featured_connectors) =
                read_connections(&app).await?;
            let tasks_count = self
                .db
                .tasks()
                .count_all()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            let agents = app
                .agents()
                .store()
                .list()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            let custom_agents_count =
                saturating_u32(agents.iter().filter(|a| !a.id.is_main()).count());
            let user_facts_count = match app.facts() {
                Some(facts) => saturating_u32(
                    facts
                        .facts(None)
                        .await
                        .map_err(|err| PluginError::Storage(err.to_string()))?
                        .len(),
                ),
                None => 0,
            };
            let user_rules_count = match app.learning() {
                Some(learning) => saturating_u32(
                    learning
                        .lessons()
                        .await
                        .map_err(|err| PluginError::Storage(err.to_string()))?
                        .len(),
                ),
                None => 0,
            };
            let devices = app
                .auth()
                .devices()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            let active_device_ids: Vec<_> = devices.iter().map(|d| d.id).collect();
            let push_registered = app
                .push()
                .has_active_device(&active_device_ids)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            let mobile_paired = push_registered
                || devices.iter().any(DeviceSummary::is_mobile)
                || devices
                    .iter()
                    .any(|d| is_mobile_platform(d.platform.as_deref()));
            let hosting =
                read_hosting_readiness(&self.db, &app, saturating_u32(devices.len())).await?;
            let spaces_count = match app.connections() {
                Some(connections) => saturating_u32(
                    connections
                        .spaces()
                        .await
                        .map_err(|err| PluginError::Storage(err.to_string()))?
                        .spaces
                        .len(),
                ),
                None => 0,
            };
            let goals_count = saturating_u32(
                app.plan()
                    .goals()
                    .await
                    .map_err(|err| PluginError::Storage(err.to_string()))?
                    .len(),
            );
            let main_room_message_count = self
                .db
                .messages()
                .count_in_room(RoomId::MAIN)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;

            Ok(WorkspaceReadinessSnapshot {
                ai,
                non_ai_connections_count,
                featured_connectors,
                catalog_total_count,
                tasks_count: u32::try_from(tasks_count).unwrap_or(u32::MAX),
                custom_agents_count,
                user_facts_count,
                user_rules_count,
                mobile_paired,
                hosting,
                spaces_count,
                goals_count,
                main_room_message_count,
            })
        })
    }
}

async fn read_ai_readiness(app: &AppState) -> Result<AiReadiness, PluginError> {
    let thinks = app
        .agent_provider()
        .thinks_with()
        .await
        .map_err(|err| PluginError::Storage(err.to_string()))?;
    let status = app
        .agent_provider()
        .status()
        .await
        .map_err(|err| PluginError::Storage(err.to_string()))?;

    let mut out = match thinks {
        ThinksWith::Accounts { count, saved } => AiReadiness {
            ready: true,
            provider: saved
                .map(|p| p.kind().as_str().to_owned())
                .or_else(|| Some("claude".to_owned())),
            model: status.model.clone(),
            detail: format!("Using {count} configured agent account(s)."),
        },
        ThinksWith::Saved { provider, model } => AiReadiness {
            ready: true,
            provider: Some(provider.kind().as_str().to_owned()),
            model,
            detail: format!("Using saved {} provider.", provider.name()),
        },
        ThinksWith::Claude { answered: true } | ThinksWith::Unsaved { answered: true } => {
            AiReadiness {
                ready: true,
                provider: Some("claude".to_owned()),
                model: status.model.clone(),
                detail: "Agent CLI login verified by recent turn.".to_owned(),
            }
        }
        ThinksWith::Claude { answered: false } | ThinksWith::Unsaved { answered: false } => {
            let live = app
                .agent_provider()
                .live_claude_status()
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            if let Some(cli) = live
                && cli.state == ClaudeCliState::Ready
            {
                AiReadiness {
                    ready: true,
                    provider: Some("claude".to_owned()),
                    model: status.model.clone(),
                    detail: cli.subscription.map_or_else(
                        || "Claude Code CLI signed in.".to_owned(),
                        |s| format!("Claude Code CLI ({s})."),
                    ),
                }
            } else {
                AiReadiness::default()
            }
        }
        ThinksWith::NoAgent
        | ThinksWith::SignedOut
        | ThinksWith::BridgeOff(_)
        | ThinksWith::ModelMissing(_)
        | ThinksWith::KeyMissing(_) => AiReadiness::default(),
    };

    // When no agent CLI path is attached (e.g., API-only setups or test harnesses), honor an
    // explicitly saved usable provider key or configured account ids cleanly.
    if !out.ready {
        if let Some(provider) = status.provider.filter(|_| status.key_set || status.in_use) {
            out = AiReadiness {
                ready: true,
                provider: Some(provider.as_str().to_owned()),
                model: status.model,
                detail: format!("Saved {} provider ready.", provider.as_str()),
            };
        } else if !app.agent_account_ids().is_empty() {
            out = AiReadiness {
                ready: true,
                provider: Some("claude".to_owned()),
                model: None,
                detail: format!(
                    "{} agent account(s) configured.",
                    app.agent_account_ids().len()
                ),
            };
        }
    }
    Ok(out)
}

async fn read_connections(
    app: &AppState,
) -> Result<(u32, u32, Vec<FeaturedConnectorReadiness>), PluginError> {
    let Some(connections) = app.connections() else {
        return Ok((0, 0, Vec::new()));
    };
    let views = connections
        .list(&ConnectionsQuery::default())
        .await
        .map_err(|err| PluginError::Internal(err.to_string()))?;
    let non_ai_connections_count = saturating_u32(
        views
            .connections
            .iter()
            .filter(|v| {
                matches!(v.kind, ConnectionKind::App | ConnectionKind::Mcp)
                    && !(v.id == "whatsapp:owner" && v.state != ConnectionStatus::Connected)
            })
            .count(),
    );

    let catalog_entries = match connections.external_connectors() {
        Some(external) => {
            external
                .catalog(&CatalogQuery::default())
                .await
                .map_err(|err| PluginError::Internal(err.to_string()))?
                .entries
        }
        None => Vec::new(),
    };
    let catalog_total_count = saturating_u32(catalog_entries.len());

    let featured_specs = [
        (
            "gmail",
            "Gmail",
            "Read, search, and answer your Gmail; sending asks first.",
        ),
        (
            "google-calendar",
            "Google Calendar",
            "Read calendar events and manage schedule blocks cleanly.",
        ),
        (
            "slack",
            "Slack",
            "Follow channels and draft replies in workspace threads.",
        ),
        (
            "notion",
            "Notion",
            "Search notes, databases, and docs over MCP.",
        ),
    ];

    let mut featured = Vec::with_capacity(featured_specs.len());
    for (id, default_title, default_desc) in featured_specs {
        if let Some(entry) = catalog_entries.iter().find(|e| e.id == id) {
            featured.push(featured_from_entry(entry));
        } else {
            let matching_ids: Vec<String> = views
                .connections
                .iter()
                .filter(|v| {
                    (v.kind == ConnectionKind::App || v.kind == ConnectionKind::Mcp)
                        && (v.id == id
                            || v.id.starts_with(&format!("{id}:"))
                            || v.connector.eq_ignore_ascii_case(id)
                            || v.label.to_ascii_lowercase().contains(id))
                })
                .map(|v| v.id.clone())
                .collect();
            featured.push(FeaturedConnectorReadiness {
                id: id.to_owned(),
                title: default_title.to_owned(),
                description: default_desc.to_owned(),
                connected: !matching_ids.is_empty(),
                connection_ids: matching_ids,
            });
        }
    }

    Ok((non_ai_connections_count, catalog_total_count, featured))
}

fn featured_from_entry(entry: &CatalogEntry) -> FeaturedConnectorReadiness {
    FeaturedConnectorReadiness {
        id: entry.id.clone(),
        title: entry.title.clone(),
        description: entry.description.clone(),
        connected: entry.connected,
        connection_ids: entry.connection_ids.clone(),
    }
}

async fn read_hosting_readiness(
    db: &Database,
    app: &AppState,
    paired_devices_count: u32,
) -> Result<HostingReadiness, PluginError> {
    let workspace_role = db
        .settings()
        .get(&WORKSPACE_ROLE)
        .await
        .map_err(|err| PluginError::Storage(err.to_string()))?
        .unwrap_or_else(|| "primary".to_owned());
    let primary_machine_id = db
        .settings()
        .get(&PRIMARY_MACHINE_ID)
        .await
        .map_err(|err| PluginError::Storage(err.to_string()))?;
    let paired_machines_count = saturating_u32(app.runners().machines().len());
    let non_loopback_public = url::Url::parse(app.public_url())
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| !matches!(h, "127.0.0.1" | "localhost" | "::1"))
        })
        .unwrap_or(false);
    let remote_reachable = non_loopback_public
        || app.has_relay()
        || workspace_role != "primary"
        || primary_machine_id.is_some();

    let cfg = app.hosting();
    let current_mode = match cfg.mode {
        Some(mode) => mode.into(),
        None if remote_reachable => HostingMode::SelfHosted,
        None => HostingMode::Local,
    };
    let hosted_provider = cfg
        .hosted_provider_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| HostedProviderConfig {
            name: name.to_owned(),
            summary: cfg
                .hosted_provider_summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Managed cloud hosting option from server configuration.")
                .to_owned(),
            url: cfg
                .hosted_provider_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_owned),
        });

    Ok(HostingReadiness {
        current_mode,
        workspace_role,
        paired_devices_count,
        paired_machines_count,
        remote_reachable,
        hosted_provider,
    })
}

fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Narrow kernel host bridge for minting phone pairing links and appending guided chat turns.
#[derive(Clone, Debug)]
pub struct KernelOnboardingHost {
    db: Database,
    app: Arc<OnceLock<Weak<Inner>>>,
}

impl KernelOnboardingHost {
    /// Creates an unbound host bridge over `db` (call `Self::bind` once [`AppState`] exists).
    #[must_use]
    pub fn new(db: Database) -> Self {
        Self {
            db,
            app: Arc::default(),
        }
    }

    /// Binds this host bridge to the weak kernel state without forming an `Arc` cycle.
    pub(crate) fn bind(&self, inner: Weak<Inner>) {
        drop(self.app.set(inner));
    }

    fn upgrade_app(&self) -> Result<AppState, PluginError> {
        let weak = self.app.get().ok_or_else(|| {
            PluginError::Internal("onboarding host not bound to AppState".to_owned())
        })?;
        let arc = weak
            .upgrade()
            .ok_or_else(|| PluginError::Internal("kernel AppState has been dropped".to_owned()))?;
        Ok(AppState::from_inner(arc))
    }
}

impl OnboardingHost for KernelOnboardingHost {
    fn mint_pairing_link(&self) -> BoxFuture<'_, Result<MintedPairingLink, PluginError>> {
        Box::pin(async move {
            let app = self.upgrade_app()?;
            let issued = app
                .pairing()
                .new_code(CodeMaker::Onboarding)
                .await
                .map_err(|err| PluginError::Internal(err.to_string()))?;
            let code = issued.code.to_string();
            let link = app.machine().and_then(|machine| {
                machine
                    .pairing_link(&code, app.pairing_routes())
                    .ok()
                    .map(|l| l.to_url())
            });
            let note = link.is_none().then(|| {
                "No public pairing link is configured on this server yet; type this one-time code in the mobile app."
                    .to_owned()
            });
            Ok(MintedPairingLink {
                code,
                link,
                expires_at: timestamp_to_api(issued.expires_at),
                note,
            })
        })
    }

    fn append_guided_turn(
        &self,
        req: GuidedTurnRequest,
    ) -> BoxFuture<'_, Result<GuidedTurnResult, PluginError>> {
        Box::pin(async move {
            let app = self.upgrade_app()?;
            crate::services::suggested_replies::clear(&self.db.suggested_replies(), req.room).await;
            let user_message = match req.user_text {
                Some(text) => Some(
                    app.talk()
                        .post_user_message(req.room, text)
                        .await
                        .map_err(|err| PluginError::Storage(err.to_string()))?,
                ),
                None => None,
            };
            let assistant_message = app
                .talk()
                .post_assistant_message(
                    req.room,
                    req.assistant_text,
                    &req.blocks,
                    &req.suggested_replies,
                )
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(GuidedTurnResult {
                user_message,
                assistant_message,
            })
        })
    }

    fn attach_block_or_post(
        &self,
        room: RoomId,
        fallback_text: String,
        block: MessageBlock,
    ) -> BoxFuture<'_, Result<Option<ChatMessage>, PluginError>> {
        Box::pin(async move {
            let app = self.upgrade_app()?;
            if app.talk().attach_block(room, block.clone()) {
                return Ok(None);
            }
            let posted = app
                .talk()
                .post_assistant_message(room, fallback_text, &[block], &[])
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            Ok(Some(posted))
        })
    }
}
