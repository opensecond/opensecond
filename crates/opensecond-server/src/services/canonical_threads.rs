//! Canonical unified Thread service backing `/api/threads/*`.
//!
//! Converges bounded Thread `rooms`, optional attached Work facets (`thread_work`), and active
//! execution leases (`threads` / workers / live turns) behind one API surface with full
//! `opensecond-rebac` containment. Legacy `/api/tasks/*` and `/api/runner/sessions/*` routes
//! continue to operate as thin adapters alongside this service.

use std::collections::{BTreeMap, BTreeSet};

use jiff::{SignedDuration, Timestamp};
use opensecond_api::canonical_threads::{
    CreateThreadRequest, MoveThreadDeviceRequest, MoveThreadDeviceResponse, SendNowThreadReply,
    SendNowThreadRequest, SendThreadMessageReply, SendThreadMessageRequest, ThreadDetail,
    ThreadExecutionLease, ThreadListQuery, ThreadListResponse, ThreadSummary, ThreadWorkFacet,
    UpdateThreadRequest, UpdateThreadWorkRequest,
};
use opensecond_api::execution::{
    AttentionSurface as ApiAttentionSurface, ExecutionActivity as ApiExecutionActivity,
    ExecutionPolicy as ApiExecutionPolicy, SuperviseWorkState as ApiWorkState,
    ThreadGroup as ApiThreadGroup, ThreadState as ApiThreadState, ThreadStatus as ApiThreadStatus,
};
use opensecond_api::patch::Patch;
use opensecond_api::room_target::RoomTargetChange;
use opensecond_api::talk::BusySendMode;
use opensecond_api::task_message::MessageTo;
use opensecond_api::tasks::Issue;
use opensecond_api::work::RunnerSession;
use opensecond_core::agents::AgentId;
use opensecond_core::message::{HistoryQuery, preview};
use opensecond_core::room::{Room, RoomThreadMeta};
use opensecond_core::scope::{Audience, ScopeRole, check_agent_roster_membership, owner_subject};
use opensecond_core::space::SpaceKind;
use opensecond_core::supervise::{ExecutionActivity, SupervisionTree, ThreadStatus};
use opensecond_core::task::{GoalId, Owner, Size, Status, TaskChange, TaskId, Who};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{
    DbError, NewBoundedThread, NewTask, NewTaskThread, RoomStoreError, TaskStoreError, ThreadStats,
};

use crate::app::AppState;
use crate::convert::{
    message_from_api, message_to_api, room_from_api, room_to_api, task_to_api, timestamp_to_api,
};
use crate::services::executions;
use crate::services::runner_api::RunnerError;
use crate::services::runners::SessionId;
use crate::services::scopes::ScopeSnapshot;
use crate::services::talk::{Said, TalkError, normalize_quotes};
use crate::services::task_threads::{TaskThreadError, ThreadRoute};
use crate::services::tasks::TaskError;
use crate::services::uploads::UploadError;

/// Optional header carrying the calling Scope (room id) for cross-Space/private containment checks.
pub const CALLER_SCOPE_HEADER: &str = "x-opensecond-scope";

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 200;
const ANCHOR_PREVIEW_CHARS: usize = 120;
const HISTORY_PAGE_SIZE: usize = 60;
const DEFAULT_PARK_DAYS: i64 = 7;

/// Errors returned by [`CanonicalThreadService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CanonicalThreadError {
    /// Referenced Thread, Task, Channel, Message, or Session does not exist.
    #[error("not found")]
    NotFound,
    /// Caller lacks `ReBAC` permission or violated Space/Scope containment.
    #[error("{0}")]
    Forbidden(String),
    /// Invalid request parameters or domain rule refusal.
    #[error("{0}")]
    Refused(String),
    /// State conflict (for example, a delegation cycle on reassignment).
    #[error("{message}")]
    Conflict {
        /// Human-readable reason.
        message: String,
        /// Stable wire error code (`ErrorBody.code`).
        code: &'static str,
    },
    /// Underlying SQLite failure.
    #[error("database error")]
    Database(#[from] DbError),
}

impl From<TaskError> for CanonicalThreadError {
    fn from(error: TaskError) -> Self {
        match error {
            TaskError::Refused(msg) => Self::Refused(msg),
            TaskError::Db(db) => Self::Database(db),
        }
    }
}

impl From<TaskStoreError> for CanonicalThreadError {
    fn from(error: TaskStoreError) -> Self {
        match error {
            TaskStoreError::Refused(r) => Self::Refused(r.to_string()),
            TaskStoreError::Db(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<RoomStoreError> for CanonicalThreadError {
    fn from(error: RoomStoreError) -> Self {
        match error {
            RoomStoreError::NotFound(_) => Self::NotFound,
            RoomStoreError::Db(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<TaskThreadError> for CanonicalThreadError {
    fn from(error: TaskThreadError) -> Self {
        match error {
            TaskThreadError::NotFound => Self::NotFound,
            TaskThreadError::Refused(msg) => Self::Refused(msg),
            TaskThreadError::Database(db) => Self::Database(db),
        }
    }
}

impl From<TalkError> for CanonicalThreadError {
    fn from(error: TalkError) -> Self {
        match error {
            TalkError::Database(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<UploadError> for CanonicalThreadError {
    fn from(error: UploadError) -> Self {
        match error {
            UploadError::Database(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "Room gained two small brief metadata fields; boxing would churn all callers"
)]
enum ResolvedRef {
    Room(Room),
    StandaloneSession(SessionId),
}

struct ProjectionContext {
    snapshot: ScopeSnapshot,
    audience: Option<Audience>,
    tree: SupervisionTree,
    name_to_id: BTreeMap<String, String>,
    stars: BTreeSet<RoomId>,
    sessions_by_room: BTreeMap<RoomId, RunnerSession>,
    sessions_by_task: BTreeMap<TaskId, RunnerSession>,
    pending_approval_tasks: BTreeSet<TaskId>,
    pending_approval_rooms: BTreeSet<RoomId>,
    thread_metas: BTreeMap<RoomId, RoomThreadMeta>,
    live_screen_label: Option<String>,
    now: Timestamp,
}

/// Service implementing the canonical `/api/threads/*` HTTP API.
#[derive(Clone, Debug)]
pub struct CanonicalThreadService {
    app: AppState,
}

impl CanonicalThreadService {
    /// Builds the service over `app`.
    #[must_use]
    pub fn new(app: AppState) -> Self {
        Self { app }
    }

    fn now(&self) -> Timestamp {
        self.app.clock().now()
    }

    async fn load_context(&self) -> Result<ProjectionContext, CanonicalThreadError> {
        let scopes = self.app.agent_turns().scopes();
        let snapshot = scopes.snapshot().await?;
        let audience = snapshot.audience();
        let agents = self.app.agents().store().list().await?;
        let tree = executions::build_agent_tree_from_core(&agents);
        let name_to_id: BTreeMap<String, String> = agents
            .iter()
            .filter(|a| !a.id.is_main())
            .map(|a| (a.name.clone(), a.id.as_str().to_owned()))
            .collect();
        let agent_room_by_id: BTreeMap<String, RoomId> = agents
            .iter()
            .filter_map(|a| a.dm_room_id.map(|r| (a.id.as_str().to_owned(), r)))
            .collect();
        let thread_metas = self.app.rooms().store().all_thread_metas().await?;
        let stars: BTreeSet<RoomId> = scopes
            .store()
            .stars(crate::services::state::STAR_USER)
            .await?
            .into_iter()
            .map(|(room_id, _)| room_id)
            .collect();

        let state_sessions = self.app.runners().state_sessions().await?;
        let my_sessions = self.app.runners().my_sessions().await?;
        let mut sessions_by_room = BTreeMap::new();
        let mut sessions_by_task = BTreeMap::new();
        for s in state_sessions.into_iter().chain(my_sessions) {
            if let Some(tr) = s.thread_room {
                sessions_by_room
                    .entry(room_from_api(tr))
                    .or_insert_with(|| s.clone());
            }
            for task_id in &s.tasks {
                sessions_by_task
                    .entry(TaskId::new(task_id.get()))
                    .or_insert_with(|| s.clone());
            }
        }

        let mut pending_approval_tasks = BTreeSet::new();
        let mut pending_approval_rooms = BTreeSet::new();
        if let Ok(approvals) = self.app.approvals().pending().await {
            for approval in approvals {
                if !approval.waits_on_owner {
                    continue;
                }
                if let Some(tid) = approval.task {
                    pending_approval_tasks.insert(TaskId::new(tid.get()));
                }
                if let Some(&room_id) = agent_room_by_id.get(approval.agent.as_str()) {
                    pending_approval_rooms.insert(room_id);
                }
            }
        }

        let live_screen_label = match self.app.live_screen() {
            Some(screen) => screen.state_summary().await.and_then(|sum| {
                sum.sessions
                    .iter()
                    .find(|s| {
                        s.sidecar_state == opensecond_api::live_screen::ScreenSidecarState::Running
                    })
                    .map(|s| format!("cloud_vm:{}", s.vm_id))
            }),
            None => None,
        };

        Ok(ProjectionContext {
            snapshot,
            audience,
            tree,
            name_to_id,
            stars,
            sessions_by_room,
            sessions_by_task,
            pending_approval_tasks,
            pending_approval_rooms,
            thread_metas,
            live_screen_label,
            now: self.now(),
        })
    }

    fn has_tasks_plugin(&self) -> bool {
        self.app
            .plugins()
            .has_plugin(opensecond_plugin_tasks::TASKS_PLUGIN_ID)
    }

    fn check_view_access(
        ctx: &ProjectionContext,
        target_room: RoomId,
        caller_scope: Option<RoomId>,
    ) -> Result<(), CanonicalThreadError> {
        if let Some(caller) = caller_scope
            && caller != target_room
        {
            let caller_space = ctx.snapshot.metas.get(&caller).map(|m| m.space);
            let target_space = ctx.snapshot.metas.get(&target_room).map(|m| m.space);
            match (caller_space, target_space) {
                (Some(cs), Some(ts)) if cs == ts => {}
                _ => {
                    return Err(CanonicalThreadError::Forbidden(
                        "calling scope cannot view across Spaces".to_owned(),
                    ));
                }
            }
        }
        let Some(audience) = ctx.audience.as_ref() else {
            return Ok(());
        };
        let owner = owner_subject().map_err(|e| CanonicalThreadError::Forbidden(e.to_string()))?;
        let Some(viewers) = audience.viewers(target_room) else {
            return Err(CanonicalThreadError::Forbidden(
                "access denied to thread scope".to_owned(),
            ));
        };
        if !viewers.contains(&owner) {
            return Err(CanonicalThreadError::Forbidden(
                "access denied to thread scope".to_owned(),
            ));
        }
        if let Some(caller) = caller_scope
            && !audience.contains(caller, target_room)
        {
            return Err(CanonicalThreadError::Forbidden(
                "calling scope cannot view this thread".to_owned(),
            ));
        }
        Ok(())
    }

    fn can_view_in_list(
        ctx: &ProjectionContext,
        target_room: RoomId,
        caller_scope: Option<RoomId>,
    ) -> bool {
        Self::check_view_access(ctx, target_room, caller_scope).is_ok()
    }

    fn host_channel_of(
        room: &Room,
        rooms_by_id: &BTreeMap<RoomId, &Room>,
        snapshot: &ScopeSnapshot,
    ) -> RoomId {
        let mut current = room.parent.unwrap_or(RoomId::MAIN);
        for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
            let Some(node) = rooms_by_id.get(&current) else {
                return RoomId::MAIN;
            };
            let is_bounded = node.task.is_some()
                || snapshot
                    .metas
                    .get(&node.id)
                    .is_some_and(|m| m.lifetime == opensecond_core::scope::ScopeLifetime::Bounded);
            if !is_bounded {
                return node.id;
            }
            match node.parent {
                Some(parent) if parent != current => current = parent,
                _ => return RoomId::MAIN,
            }
        }
        RoomId::MAIN
    }

    fn parse_status_filter(
        raw: Option<&str>,
    ) -> Result<Option<BTreeSet<String>>, CanonicalThreadError> {
        let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let mut set = BTreeSet::new();
        for token in raw.split(',') {
            let word = token.trim().to_ascii_lowercase();
            if word.is_empty() {
                continue;
            }
            if ThreadStatus::parse(&word).is_none() {
                return Err(CanonicalThreadError::Refused(format!(
                    "unknown thread status '{word}'"
                )));
            }
            set.insert(word);
        }
        Ok((!set.is_empty()).then_some(set))
    }

    fn parse_activity_filter(
        raw: Option<&str>,
    ) -> Result<Option<BTreeSet<String>>, CanonicalThreadError> {
        let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let mut set = BTreeSet::new();
        for token in raw.split(',') {
            let word = token.trim().to_ascii_lowercase();
            if word.is_empty() {
                continue;
            }
            if ExecutionActivity::parse(&word).is_none() {
                return Err(CanonicalThreadError::Refused(format!(
                    "unknown execution activity '{word}'"
                )));
            }
            set.insert(word);
        }
        Ok((!set.is_empty()).then_some(set))
    }

    async fn resolve_ref(&self, raw: &str) -> Result<ResolvedRef, CanonicalThreadError> {
        self.resolve_ref_with_snapshot(raw, None).await
    }

    async fn resolve_ref_with_snapshot(
        &self,
        raw: &str,
        preloaded: Option<&ScopeSnapshot>,
    ) -> Result<ResolvedRef, CanonicalThreadError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CanonicalThreadError::Refused(
                "thread id must not be empty".to_owned(),
            ));
        }
        let lower = trimmed.to_ascii_lowercase();
        let key_prefix = opensecond_core::task::wire::KEY_PREFIX.to_ascii_lowercase();

        if let Some(rest) = lower
            .strip_prefix("task:")
            .or_else(|| lower.strip_prefix(&key_prefix))
        {
            let id = parse_positive_i64(rest, "task id")?;
            let task_id = TaskId::new(id);
            if self.app.tasks().get_task_row(task_id).await?.is_none() {
                return Err(CanonicalThreadError::NotFound);
            }
            let room = self
                .app
                .tasks()
                .ensure_thread_room(task_id)
                .await?
                .ok_or(CanonicalThreadError::NotFound)?;
            return Ok(ResolvedRef::Room(room));
        }

        if let Some(rest) = lower.strip_prefix("session:") {
            let sid_str = trimmed.get(8..).unwrap_or(rest).trim();
            return self.resolve_session_ref(sid_str).await;
        }
        if lower.starts_with(opensecond_core::task::wire::RUNNER_SESSION_PREFIX) {
            return self.resolve_session_ref(trimmed).await;
        }

        let numeric = lower
            .strip_prefix("thread-")
            .or_else(|| lower.strip_prefix("room:"))
            .unwrap_or(trimmed);
        let id = parse_positive_i64(numeric, "thread id")?;
        let room_id = RoomId::new(id);
        let Some(room) = self.app.rooms().store().get(room_id).await? else {
            return Err(CanonicalThreadError::NotFound);
        };
        let is_bounded = if room.task.is_some() {
            true
        } else if let Some(snapshot) = preloaded {
            snapshot
                .metas
                .get(&room_id)
                .is_some_and(|m| !m.is_ongoing())
        } else {
            self.app
                .agent_turns()
                .scopes()
                .snapshot()
                .await?
                .metas
                .get(&room_id)
                .is_some_and(|m| !m.is_ongoing())
        };
        if !is_bounded {
            return Err(CanonicalThreadError::Refused(
                "id refers to an ongoing channel, not a thread".to_owned(),
            ));
        }
        Ok(ResolvedRef::Room(room))
    }

    async fn resolve_session_ref(&self, raw: &str) -> Result<ResolvedRef, CanonicalThreadError> {
        let session_id = SessionId::parse(raw)
            .map_err(|_| CanonicalThreadError::Refused("invalid session id".to_owned()))?;
        // Check persisted `threads.thread_id` first so historical/migrated sessions remain
        // resolvable even if their original runner machine is no longer configured.
        if let Some(room_id) = self
            .app
            .threads()
            .thread_room_of(session_id.as_str(), None)
            .await
            .map_err(|e| match e {
                crate::services::threads::ThreadError::Database(db) => {
                    CanonicalThreadError::Database(db)
                }
                other => CanonicalThreadError::Refused(other.to_string()),
            })?
            && let Some(room) = self.app.rooms().store().get(room_id).await?
        {
            return Ok(ResolvedRef::Room(room));
        }
        if self
            .app
            .runners()
            .session(session_id.as_str())
            .await?
            .is_none()
        {
            return Err(CanonicalThreadError::NotFound);
        }
        let all_sessions = self
            .app
            .runners()
            .state_sessions()
            .await?
            .into_iter()
            .chain(self.app.runners().my_sessions().await?);
        for s in all_sessions {
            if s.id.as_ref() != session_id.as_str() {
                continue;
            }
            if let Some(tr) = s.thread_room
                && let Some(room) = self.app.rooms().store().get(room_from_api(tr)).await?
            {
                return Ok(ResolvedRef::Room(room));
            }
            if let Some(first_task) = s.tasks.first()
                && let Some(room) = self
                    .app
                    .tasks()
                    .ensure_thread_room(TaskId::new(first_task.get()))
                    .await?
            {
                return Ok(ResolvedRef::Room(room));
            }
        }
        Ok(ResolvedRef::StandaloneSession(session_id))
    }

    async fn resolve_room_only(
        &self,
        raw: &str,
        ctx: &ProjectionContext,
        caller_scope: Option<RoomId>,
    ) -> Result<Room, CanonicalThreadError> {
        match self.resolve_ref(raw).await? {
            ResolvedRef::Room(room) => {
                Self::check_view_access(ctx, room.id, caller_scope)?;
                Ok(room)
            }
            ResolvedRef::StandaloneSession(_) => Err(CanonicalThreadError::Refused(
                "standalone runner session has no backing thread room".to_owned(),
            )),
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "projects Core bounded thread room, room_threads metadata, live run, and optional work facet"
    )]
    fn build_summary(
        &self,
        ctx: &ProjectionContext,
        room: &Room,
        rooms_by_id: &BTreeMap<RoomId, &Room>,
        issue: Option<&Issue>,
        stats: ThreadStats,
        anchor_preview: Option<String>,
    ) -> ThreadSummary {
        let host_channel = Self::host_channel_of(room, rooms_by_id, &ctx.snapshot);
        let parent_thread_id = room.parent.filter(|pid| {
            rooms_by_id.get(pid).is_some_and(|p| {
                p.task.is_some()
                    || ctx.snapshot.metas.get(pid).is_some_and(|m| {
                        m.lifetime == opensecond_core::scope::ScopeLifetime::Bounded
                    })
            })
        });
        let space_id = ctx
            .snapshot
            .metas
            .get(&room.id)
            .or_else(|| ctx.snapshot.metas.get(&host_channel))
            .map_or(SpaceId::PERSONAL.get(), |m| m.space.get());
        let linked_session = ctx
            .sessions_by_room
            .get(&room.id)
            .or_else(|| room.task.and_then(|tid| ctx.sessions_by_task.get(&tid)));
        let live_now = self.app.live().now(room.id);
        let room_busy = live_now.is_some()
            || linked_session.is_some_and(|s| s.status == "running")
            || room
                .task
                .is_some_and(|tid| self.app.tasks().workers().is_starting(tid));
        let has_tool_step = has_active_tool_step(live_now.as_ref());
        let room_doing = live_now.as_ref().and_then(|l| l.doing.as_deref());
        let has_pending_approval = room
            .task
            .is_some_and(|tid| ctx.pending_approval_tasks.contains(&tid))
            || ctx.pending_approval_rooms.contains(&room.id);
        let last_message = issue.and_then(|i| i.last.clone());

        let projection = executions::project_bounded_thread(
            &ctx.tree,
            &ctx.name_to_id,
            room,
            issue,
            linked_session,
            has_pending_approval,
            room_busy,
            has_tool_step,
            room_doing,
            last_message.as_deref(),
            u32::try_from(stats.replies).unwrap_or(u32::MAX),
            ctx.now,
        );

        let title = issue.map_or_else(|| room.name.clone(), |i| i.title.clone());
        let (assignee_kind, assignee_agent_id, fence_token, agent_id) =
            summary_assignee(ctx, room, issue);
        let work = issue.map(build_work_facet);
        let execution = build_execution_lease(
            issue,
            linked_session,
            room_doing,
            ctx.live_screen_label.as_deref(),
        );
        let mut thread_status = ApiThreadStatus::from(projection.thread_status.as_str());
        let mut activity = ApiExecutionActivity::from(projection.execution_activity.as_str());
        if issue.is_none()
            && room.archived_at.is_none()
            && let Some(meta) = ctx.thread_metas.get(&room.id)
        {
            if meta.delegation_state
                == Some(opensecond_core::delegation::DelegationState::WaitingApproval)
            {
                thread_status = ApiThreadStatus::NeedsYou;
                activity = ApiExecutionActivity::WaitingInput;
            } else if meta.settled_at.is_some() {
                thread_status = ApiThreadStatus::Done;
            }
        }
        let updated_at = issue
            .and_then(|i| i.updated.as_str().parse::<Timestamp>().ok())
            .into_iter()
            .chain(ctx.thread_metas.get(&room.id).map(|m| m.updated_at))
            .chain(stats.last_at)
            .chain(linked_session.and_then(|s| s.updated_at.as_str().parse::<Timestamp>().ok()))
            .chain(std::iter::once(room.created_at))
            .max()
            .unwrap_or(room.created_at);

        ThreadSummary {
            id: room_to_api(room.id),
            handle: format!("thread-{}", room.id.get()),
            title,
            space_id,
            channel_id: room_to_api(host_channel),
            parent_thread_id: parent_thread_id.map(room_to_api),
            anchor_message_id: room.anchor.map(message_to_api),
            anchor_preview,
            status: thread_status,
            activity,
            work_state: Some(ApiWorkState::from(projection.work_state.name())),
            thread_group: ApiThreadGroup::from(projection.thread_group.as_str()),
            thread_state: ApiThreadState::from(projection.thread_state.as_str()),
            surface: ApiAttentionSurface::from(projection.surface.as_str()),
            drawer_lead: projection.drawer_lead,
            status_label: projection.status_label,
            status_summary: projection.status_summary,
            phase: Some(executions::api_thread_phase(&projection.phase)),
            agent_id,
            assignee_kind,
            assignee_agent_id,
            fence_token,
            pinned: ctx.stars.contains(&room.id),
            unread: u32::try_from(stats.unread).unwrap_or(u32::MAX),
            replies: u32::try_from(stats.replies).unwrap_or(u32::MAX),
            last_message,
            last_at: stats.last_at.map(timestamp_to_api),
            created_at: timestamp_to_api(room.created_at),
            updated_at: timestamp_to_api(updated_at),
            work,
            execution,
            work_item: None,
        }
    }

    /// Lists unified Threads filtered by Space, Channel, status, activity, archive state, and text.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::Refused`] for invalid filters,
    /// [`CanonicalThreadError::Forbidden`] on Space/Channel mismatch, or database errors.
    #[expect(
        clippy::too_many_lines,
        reason = "filters unified Core bounded threads and standalone runner sessions across scopes"
    )]
    pub async fn list(
        &self,
        query: &ThreadListQuery,
        caller_scope: Option<RoomId>,
    ) -> Result<ThreadListResponse, CanonicalThreadError> {
        let status_filter = Self::parse_status_filter(query.status.as_deref())?;
        let activity_filter = Self::parse_activity_filter(query.activity.as_deref())?;
        let include_archived = query.include_archived.unwrap_or(false)
            || status_filter
                .as_ref()
                .is_some_and(|set| set.contains("archived"));

        let tasks_enabled = self.has_tasks_plugin();
        if tasks_enabled {
            self.app.tasks().ensure_all_scopes().await?;
        }
        let ctx = self.load_context().await?;

        if let (Some(space_id), Some(channel_id)) = (query.space_id, query.channel_id)
            && let Some(meta) = ctx.snapshot.metas.get(&RoomId::new(channel_id))
            && meta.space.get() != space_id
        {
            return Err(CanonicalThreadError::Forbidden(
                "channel does not belong to requested space".to_owned(),
            ));
        }

        let all_rooms = self.app.rooms().store().list().await?;
        let rooms_by_id: BTreeMap<RoomId, &Room> = all_rooms.iter().map(|r| (r.id, r)).collect();
        let bounded_rooms: Vec<&Room> = all_rooms
            .iter()
            .filter(|r| {
                r.task.is_some()
                    || ctx
                        .snapshot
                        .metas
                        .get(&r.id)
                        .is_some_and(|m| !m.is_ongoing())
            })
            .filter(|r| Self::can_view_in_list(&ctx, r.id, caller_scope))
            .collect();

        let room_ids: Vec<RoomId> = bounded_rooms.iter().map(|r| r.id).collect();
        let stats_map = self.app.rooms().store().thread_stats(&room_ids).await?;
        let task_ids: Vec<TaskId> = bounded_rooms.iter().filter_map(|r| r.task).collect();
        let issues = if tasks_enabled && !task_ids.is_empty() {
            self.app.tasks().issues_for(&task_ids).await?
        } else {
            Vec::new()
        };
        let issues_by_task: BTreeMap<i64, &Issue> =
            issues.iter().map(|i| (i.id.get(), i)).collect();

        let search_words: Vec<String> = query
            .q
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();

        let mut rows: Vec<ThreadSummary> = bounded_rooms
            .into_iter()
            .map(|room| {
                let issue = room
                    .task
                    .and_then(|tid| issues_by_task.get(&tid.get()).copied());
                let stats = stats_map.get(&room.id).copied().unwrap_or_default();
                self.build_summary(&ctx, room, &rooms_by_id, issue, stats, None)
            })
            .filter(|summary| {
                matches_thread_list_filters(
                    summary,
                    query,
                    include_archived,
                    status_filter.as_ref(),
                    activity_filter.as_ref(),
                    &search_words,
                )
            })
            .collect();

        rows.sort_by(|a, b| {
            summary_rank(a)
                .cmp(&summary_rank(b))
                .then_with(|| b.updated_at.as_str().cmp(a.updated_at.as_str()))
        });
        let total = rows.len();
        let limit = query
            .limit
            .map_or(DEFAULT_LIMIT, |n| usize::try_from(n).unwrap_or(MAX_LIMIT))
            .clamp(1, MAX_LIMIT);
        rows.truncate(limit);
        let work_thread_ids: Vec<RoomId> = rows
            .iter()
            .filter(|row| row.work.is_some())
            .map(|row| room_from_api(row.id))
            .collect();
        let mut work_summaries = if tasks_enabled && !work_thread_ids.is_empty() {
            self.app
                .work_items()
                .summaries_for_threads(&work_thread_ids)
                .await
        } else {
            std::collections::HashMap::new()
        };
        for row in &mut rows {
            if row.work.is_some() {
                row.work_item = work_summaries.remove(&room_from_api(row.id));
            }
        }
        Ok(ThreadListResponse {
            threads: rows,
            total,
        })
    }

    /// Opens a unified Thread anchored to a Channel/Space (or message/parent thread), optionally
    /// attaching work metadata, dispatching an opening message, or starting a worker.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::Refused`] for invalid inputs/family rooms,
    /// [`CanonicalThreadError::Forbidden`] on Space or agent isolation violations, or
    /// [`CanonicalThreadError::NotFound`] for missing anchor/channel/parent.
    #[expect(
        clippy::too_many_lines,
        reason = "creates thread room, work metadata, optional opening message, and publishes sync event"
    )]
    pub async fn create(
        &self,
        req: CreateThreadRequest,
        caller_scope: Option<RoomId>,
    ) -> Result<ThreadDetail, CanonicalThreadError> {
        let title = req.title.trim();
        if title.is_empty() {
            return Err(CanonicalThreadError::Refused(
                "thread title must not be empty".to_owned(),
            ));
        }
        let ctx = self.load_context().await?;
        let channel_id = req.channel_id.map_or(RoomId::MAIN, room_from_api);
        let Some(channel_row) = self.app.rooms().store().get(channel_id).await? else {
            return Err(CanonicalThreadError::NotFound);
        };
        let channel_meta = ctx.snapshot.metas.get(&channel_id);
        let channel_space = channel_meta.map_or(SpaceId::PERSONAL, |m| m.space);
        if let Some(expected_space) = req.space_id
            && channel_space.get() != expected_space
        {
            return Err(CanonicalThreadError::Forbidden(
                "channel does not belong to requested space".to_owned(),
            ));
        }
        Self::check_view_access(&ctx, channel_id, caller_scope)?;
        if let Some(raw_agent) = req
            .agent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.validate_create_agent(raw_agent, channel_space, channel_meta)
                .await?;
        }
        let parent_task = match req.parent_thread_id {
            Some(parent_room_api) => {
                let parent_room = self
                    .app
                    .rooms()
                    .store()
                    .get(room_from_api(parent_room_api))
                    .await?
                    .ok_or(CanonicalThreadError::NotFound)?;
                Self::check_view_access(&ctx, parent_room.id, caller_scope)?;
                parent_room.task
            }
            None => None,
        };
        let owner = req
            .owner
            .as_deref()
            .and_then(Owner::parse)
            .unwrap_or(Owner::Assistant);
        let due = parse_day(req.deadline.as_ref().map(opensecond_api::time::Day::as_str))?;
        let size = parse_size_opt(req.size.as_deref())?;
        let override_mode = parse_runtime_mode_opt(req.mode.as_deref())?;
        let has_brief = req.brief.as_deref().is_some_and(|b| !b.trim().is_empty());
        let has_anchor = req.anchor_message_id.is_some();
        let wants_work_facet = self.has_tasks_plugin() && has_work_facet_fields(&req);
        let (thread_room, task_id) = if wants_work_facet {
            let (room, tid) = self
                .create_thread_record(&CreateRecordInput {
                    req: &req,
                    title,
                    channel_row: &channel_row,
                    channel_space,
                    parent_task,
                    owner,
                    due,
                    size,
                })
                .await?;
            let patch = build_create_patch(&req, owner, due, size, parent_task);
            if !patch.is_empty() {
                self.app
                    .tasks()
                    .update(tid, patch, Who::Person, None)
                    .await?;
            }
            (room, Some(tid))
        } else {
            let parent_room_for_thread = req.parent_thread_id.map_or(channel_row.id, room_from_api);
            let assignee = if let Some(raw_agent) = req
                .agent_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let agent_id = AgentId::parse(raw_agent).map_err(|_| {
                    CanonicalThreadError::Refused(format!("invalid agent id '{raw_agent}'"))
                })?;
                opensecond_core::task::ThreadAssignee::Agent(agent_id)
            } else if owner == Owner::Person {
                opensecond_core::task::ThreadAssignee::Human
            } else {
                opensecond_core::task::ThreadAssignee::Agent(AgentId::MAIN)
            };
            let room = self
                .app
                .rooms()
                .store()
                .create_bounded_thread(
                    NewBoundedThread {
                        parent: parent_room_for_thread,
                        anchor: req.anchor_message_id.map(message_from_api),
                        name: title.to_owned(),
                        assignee,
                        root_thread_id: None,
                    },
                    self.now(),
                )
                .await?;
            (room, None)
        };
        if !(has_anchor && task_id.is_some())
            && let Some(ref target) = req.target
            && let Err(error) = self
                .app
                .room_targets()
                .change(
                    thread_room.id,
                    RoomTargetChange {
                        target: Some(target.clone()),
                        server_once: false,
                    },
                )
                .await
        {
            return Err(CanonicalThreadError::Refused(error.to_string()));
        }
        self.apply_create_compute_override(thread_room.id, &req, override_mode)
            .await?;
        self.dispatch_initial_thread_action(
            thread_room.id,
            task_id,
            req.initial_message,
            req.files,
            req.start.unwrap_or(false) && has_brief,
            caller_scope,
        )
        .await?;
        self.app.rooms().notify_created(thread_room.id).await;
        self.app
            .sync()
            .publish_room(thread_room.id, Some(channel_space), false)
            .await;
        Box::pin(self.app.sync().publish_thread(thread_room.id, false)).await;
        Box::pin(self.detail(&thread_room.id.get().to_string(), caller_scope)).await
    }

    async fn validate_create_agent(
        &self,
        raw_agent: &str,
        channel_space: SpaceId,
        channel_meta: Option<&opensecond_core::scope::ScopeMeta>,
    ) -> Result<(), CanonicalThreadError> {
        let agent_id = AgentId::parse(raw_agent).map_err(|_| {
            CanonicalThreadError::Refused(format!("invalid agent id '{raw_agent}'"))
        })?;
        let (access, agents_map) = self.app.agent_turns().scopes().agent_space_access().await?;
        let Some(agent) = agents_map.get(&agent_id) else {
            return Err(CanonicalThreadError::Refused(format!(
                "unknown agent '{agent_id}'"
            )));
        };
        let space_kind = self
            .app
            .agent_turns()
            .scopes()
            .space_kind(channel_space)
            .await?
            .unwrap_or(SpaceKind::Personal);
        if let Some(meta) = channel_meta
            && let Err(refusal) =
                check_agent_roster_membership(&access, agent, meta, space_kind, ScopeRole::Member)
        {
            return if refusal.is_forbidden() {
                Err(CanonicalThreadError::Forbidden(refusal.to_string()))
            } else {
                Err(CanonicalThreadError::Refused(refusal.to_string()))
            };
        }
        Ok(())
    }

    async fn create_thread_record(
        &self,
        input: &CreateRecordInput<'_>,
    ) -> Result<(Room, TaskId), CanonicalThreadError> {
        let req = input.req;
        let title = input.title;
        if let Some(anchor_id) = req.anchor_message_id {
            let branched = self
                .app
                .task_threads()
                .branch_message(
                    message_from_api(anchor_id),
                    opensecond_api::task_thread::BranchTaskRequest {
                        title: Some(title.to_owned()),
                        brief: req.brief.clone(),
                        model: req.model.clone(),
                        target: req.target.clone(),
                        start: false,
                    },
                )
                .await?;
            let room_id = room_from_api(branched.room);
            let tid = TaskId::new(branched.task.get());
            let room = self
                .app
                .rooms()
                .store()
                .get(room_id)
                .await?
                .ok_or(CanonicalThreadError::NotFound)?;
            return Ok((room, tid));
        }
        let parent_room_for_thread = req
            .parent_thread_id
            .map_or(input.channel_row.id, room_from_api);
        let (task, maybe_room) = self
            .app
            .tasks()
            .store()
            .create_with_thread(
                NewTask {
                    title: title.to_owned(),
                    owner: Some(input.owner),
                    body: req.brief.clone().filter(|b| !b.trim().is_empty()),
                    pid: input.channel_row.project,
                    parent: input.parent_task,
                    due: input.due,
                    hard: req.hard.unwrap_or(false),
                    size: input.size,
                    priority: Some(req.priority.unwrap_or(0)),
                    goal: req.goal.map(|g| GoalId::new(g.get())),
                    today: req.today.unwrap_or(false),
                    space: Some(input.channel_space),
                    room: Some(input.channel_row.id),
                    thread: Some(NewTaskThread {
                        parent: parent_room_for_thread,
                        anchor: None,
                        name: Some(title.to_owned()),
                    }),
                    ..NewTask::default()
                },
                Who::Person,
                self.now(),
            )
            .await?;
        let room = maybe_room.ok_or_else(|| {
            CanonicalThreadError::Refused("thread room could not be created".to_owned())
        })?;
        Ok((room, task.id))
    }

    async fn apply_create_compute_override(
        &self,
        room_id: RoomId,
        req: &CreateThreadRequest,
        mode: Option<opensecond_core::providers::RuntimeMode>,
    ) -> Result<(), CanonicalThreadError> {
        let instance_id = non_empty_opt(req.instance_id.as_deref());
        let driver_raw = non_empty_opt(req.driver.as_deref());
        let model_raw = non_empty_opt(req.model.as_deref());
        let effort_raw = non_empty_opt(req.effort.as_deref());
        let device_raw = non_empty_opt(req.device.as_deref());
        if instance_id.is_none()
            && driver_raw.is_none()
            && model_raw.is_none()
            && effort_raw.is_none()
            && mode.is_none()
            && device_raw.is_none()
        {
            return Ok(());
        }

        let mut options = BTreeMap::new();
        if let Some(effort) = effort_raw {
            options.insert(
                opensecond_core::providers::models::REASONING.to_owned(),
                effort.to_owned(),
            );
        }

        let target = self
            .resolve_create_override_target(
                room_id,
                instance_id,
                driver_raw,
                device_raw,
                model_raw,
                &options,
            )
            .await?;

        self.app
            .compute()
            .set_room_chat_target(room_id, target, options, mode)
            .await
            .map_err(map_compute_error)
    }

    async fn resolve_create_override_target(
        &self,
        room_id: RoomId,
        instance_id: Option<&str>,
        driver_raw: Option<&str>,
        device_raw: Option<&str>,
        model_raw: Option<&str>,
        options: &BTreeMap<String, String>,
    ) -> Result<opensecond_core::compute::ComputeTarget, CanonicalThreadError> {
        let compute = self.app.compute();
        let default_chat = compute.resolve_room_chat(room_id).await.ok().flatten();
        let driver_hint = driver_raw
            .map(parse_compute_driver)
            .or_else(|| infer_compute_driver(instance_id, model_raw));

        if let Some(inst) = instance_id {
            let model_str = model_raw.unwrap_or_default();
            if let Some(found) = compute
                .target_from_picker_selection(inst, device_raw, model_str, options.clone())
                .await
                .map_err(map_compute_error)?
            {
                return Ok(found);
            }
            let device = device_raw
                .or_else(|| {
                    default_chat
                        .as_ref()
                        .map(|rc| rc.decision.selected.device.as_str())
                })
                .unwrap_or(crate::services::providers::SERVER_DEVICE);
            let driver = driver_hint
                .or_else(|| default_chat.as_ref().map(|rc| rc.decision.selected.driver))
                .unwrap_or(opensecond_core::compute::DriverKind::Claude);
            let model = model_raw
                .or_else(|| {
                    default_chat
                        .as_ref()
                        .map(|rc| rc.decision.selected.model.as_str())
                })
                .unwrap_or_default();
            return Ok(compute.synthesized_target(device, inst, driver, model, options.clone()));
        }

        let inventory = compute
            .collect_inventory()
            .await
            .map_err(map_compute_error)?;
        if (device_raw.is_some() || driver_hint.is_some())
            && let Some(item) = inventory.iter().find(|item| {
                item.enabled
                    && device_raw.is_none_or(|d| item.device == d)
                    && driver_hint.is_none_or(|drv| item.driver == drv)
            })
        {
            return Ok(item.to_target(model_raw, options.clone()));
        }

        if let Some(mut base) = default_chat.map(|rc| rc.decision.selected) {
            if let Some(dev) = device_raw {
                dev.clone_into(&mut base.device);
            }
            if let Some(drv) = driver_hint {
                base.driver = drv;
            }
            if let Some(model) = model_raw {
                model.clone_into(&mut base.model);
            }
            base.options.clone_from(options);
            return Ok(base);
        }

        let device = device_raw.unwrap_or(crate::services::providers::SERVER_DEVICE);
        let inst = driver_raw.unwrap_or("default");
        let driver = driver_hint.unwrap_or(opensecond_core::compute::DriverKind::Claude);
        let model = model_raw.unwrap_or_default();
        Ok(compute.synthesized_target(device, inst, driver, model, options.clone()))
    }

    async fn dispatch_initial_thread_action(
        &self,
        thread_room_id: RoomId,
        task_id: Option<TaskId>,
        initial_message: Option<String>,
        files: Vec<opensecond_api::chat::ChatFile>,
        start_worker: bool,
        caller_scope: Option<RoomId>,
    ) -> Result<(), CanonicalThreadError> {
        if let Some(initial) = initial_message
            .as_deref()
            .filter(|s| !s.trim().is_empty() || !files.is_empty())
        {
            Box::pin(self.send_message(
                &thread_room_id.get().to_string(),
                SendThreadMessageRequest {
                    text: initial.to_owned(),
                    files,
                    reply_to: None,
                    reply_quote: None,
                    quotes: Vec::new(),
                    send_now: false,
                    client_id: None,
                },
                caller_scope,
            ))
            .await?;
        } else if start_worker
            && let Some(tid) = task_id
            && let Err(error) = self.app.tasks().start_worker(tid).await
        {
            tracing::debug!(%error, task = tid.get(), "deferred thread worker start");
        }
        Ok(())
    }

    /// Reads canonical `ThreadDetail` for a bounded Thread reference (`<roomId>`, `thread-<id>`,
    /// `task:<id>`, `T-<id>`, or linked `session:<id>`).
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`], [`CanonicalThreadError::Forbidden`],
    /// [`CanonicalThreadError::Refused`], or [`CanonicalThreadError::Database`].
    #[expect(
        clippy::too_many_lines,
        reason = "loads only target thread, ancestors, visible children, and approvals in parallel join stages"
    )]
    pub async fn detail(
        &self,
        id_ref: &str,
        caller_scope: Option<RoomId>,
    ) -> Result<ThreadDetail, CanonicalThreadError> {
        let scopes = self.app.agent_turns().scopes();
        let snapshot = scopes.snapshot().await?;
        let room = match self
            .resolve_ref_with_snapshot(id_ref, Some(&snapshot))
            .await?
        {
            ResolvedRef::Room(room) => room,
            ResolvedRef::StandaloneSession(_) => {
                return Err(CanonicalThreadError::Refused(
                    "standalone runner session has no backing thread room".to_owned(),
                ));
            }
        };
        let audience = snapshot.audience();
        let owner = owner_subject().map_err(|_| {
            CanonicalThreadError::Forbidden("access denied to thread scope".to_owned())
        })?;
        if let Some(caller) = caller_scope
            && caller != room.id
        {
            let caller_space = snapshot.metas.get(&caller).map(|m| m.space);
            let target_space = snapshot.metas.get(&room.id).map(|m| m.space);
            match (caller_space, target_space) {
                (Some(cs), Some(ts)) if cs == ts => {}
                _ => {
                    return Err(CanonicalThreadError::Forbidden(
                        "calling scope cannot view across Spaces".to_owned(),
                    ));
                }
            }
        }
        if let Some(aud) = audience.as_ref() {
            let Some(viewers) = aud.viewers(room.id) else {
                return Err(CanonicalThreadError::Forbidden(
                    "access denied to thread scope".to_owned(),
                ));
            };
            if !viewers.contains(&owner) {
                return Err(CanonicalThreadError::Forbidden(
                    "access denied to thread scope".to_owned(),
                ));
            }
            if let Some(caller) = caller_scope
                && !aud.contains(caller, room.id)
            {
                return Err(CanonicalThreadError::Forbidden(
                    "calling scope cannot view this thread".to_owned(),
                ));
            }
        }

        let mut ancestor_ids = Vec::new();
        let mut cursor = room.parent;
        for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
            let Some(pid) = cursor else { break };
            if pid == room.id || ancestor_ids.contains(&pid) {
                break;
            }
            ancestor_ids.push(pid);
            cursor = snapshot.metas.get(&pid).and_then(|m| m.parent);
        }
        if !ancestor_ids.contains(&RoomId::MAIN) && room.id != RoomId::MAIN {
            ancestor_ids.push(RoomId::MAIN);
        }

        let room_anchor = room.anchor;
        let tasks_enabled = self.has_tasks_plugin();
        let room_task = if tasks_enabled { room.task } else { None };
        let (
            children_res,
            ancestors_res,
            stars_res,
            sessions_res,
            approvals_res,
            live_screen_res,
            anchor_res,
            task_page_res,
            history_res,
        ) = tokio::join!(
            self.app.rooms().store().children(room.id),
            self.app.rooms().store().get_many(&ancestor_ids),
            scopes.store().stars(crate::services::state::STAR_USER),
            self.app.runners().state_and_my_sessions(),
            self.app.approvals().pending(),
            async {
                match self.app.live_screen() {
                    Some(screen) => screen.state_summary().await.and_then(|sum| {
                        sum.sessions
                            .iter()
                            .find(|s| {
                                s.sidecar_state
                                    == opensecond_api::live_screen::ScreenSidecarState::Running
                            })
                            .map(|s| format!("cloud_vm:{}", s.vm_id))
                    }),
                    None => None,
                }
            },
            async {
                match room_anchor {
                    Some(msg_id) => self.app.messages().get(msg_id).await,
                    None => Ok(None),
                }
            },
            async {
                match room_task {
                    Some(tid) => self.app.tasks().detail(tid).await,
                    None => Ok(None),
                }
            },
            self.app.history().page(room.id, HistoryQuery::default()),
        );

        let all_child_rooms = children_res?;
        let ancestor_rooms = ancestors_res?;
        let stars: BTreeSet<RoomId> = stars_res?.into_iter().map(|(room_id, _)| room_id).collect();
        let (state_sessions, my_sessions) = sessions_res?;
        let all_pending_approvals = approvals_res.unwrap_or_default();
        let live_screen_label = live_screen_res;
        let anchor_msg = anchor_res?;
        let anchor_preview = anchor_msg
            .as_ref()
            .map(|m| preview(&m.text, ANCHOR_PREVIEW_CHARS))
            .filter(|s| !s.is_empty());
        let task_page = task_page_res?;
        let messages = history_res?.chat;

        let agents: Vec<_> = snapshot.agents.values().cloned().collect();
        let tree = executions::build_agent_tree_from_core(&agents);
        let name_to_id: BTreeMap<String, String> = agents
            .iter()
            .filter(|a| !a.id.is_main())
            .map(|a| (a.name.clone(), a.id.as_str().to_owned()))
            .collect();
        let agent_room_by_id: BTreeMap<String, RoomId> = agents
            .iter()
            .filter_map(|a| a.dm_room_id.map(|r| (a.id.as_str().to_owned(), r)))
            .collect();

        let mut sessions_by_room = BTreeMap::new();
        let mut sessions_by_task = BTreeMap::new();
        for s in state_sessions.into_iter().chain(my_sessions) {
            if let Some(tr) = s.thread_room {
                sessions_by_room
                    .entry(room_from_api(tr))
                    .or_insert_with(|| s.clone());
            }
            for task_id in &s.tasks {
                sessions_by_task
                    .entry(TaskId::new(task_id.get()))
                    .or_insert_with(|| s.clone());
            }
        }

        let mut pending_approval_tasks = BTreeSet::new();
        let mut pending_approval_rooms = BTreeSet::new();
        let mut approvals = Vec::new();
        for approval in all_pending_approvals {
            if approval.waits_on_owner {
                if let Some(tid) = approval.task {
                    pending_approval_tasks.insert(TaskId::new(tid.get()));
                }
                if let Some(&room_id) = agent_room_by_id.get(approval.agent.as_str()) {
                    pending_approval_rooms.insert(room_id);
                }
            }
            if room.task.is_some_and(|tid| {
                approval.task.map(opensecond_api::ids::TaskId::get) == Some(tid.get())
            }) {
                approvals.push(approval);
            }
        }

        let child_rooms: Vec<Room> = all_child_rooms
            .into_iter()
            .filter(|r| {
                if let Some(caller) = caller_scope
                    && caller != r.id
                {
                    let caller_space = snapshot.metas.get(&caller).map(|m| m.space);
                    let target_space = snapshot.metas.get(&r.id).map(|m| m.space);
                    match (caller_space, target_space) {
                        (Some(cs), Some(ts)) if cs == ts => {}
                        _ => return false,
                    }
                }
                match audience.as_ref() {
                    None => true,
                    Some(aud) => {
                        aud.viewers(r.id).is_some_and(|v| v.contains(&owner))
                            && caller_scope.is_none_or(|caller| aud.contains(caller, r.id))
                    }
                }
            })
            .collect();
        let mut stats_room_ids = Vec::with_capacity(1 + child_rooms.len());
        stats_room_ids.push(room.id);
        stats_room_ids.extend(child_rooms.iter().map(|r| r.id));
        let child_task_ids: Vec<TaskId> = if tasks_enabled {
            child_rooms.iter().filter_map(|r| r.task).collect()
        } else {
            Vec::new()
        };

        let (all_stats_res, child_issues_res, thread_metas_res) = tokio::join!(
            self.app.rooms().store().thread_stats(&stats_room_ids),
            async {
                if child_task_ids.is_empty() {
                    Ok(Vec::new())
                } else {
                    self.app.tasks().issues_for(&child_task_ids).await
                }
            },
            self.app.rooms().store().thread_metas(&stats_room_ids),
        );
        let mut all_stats = all_stats_res?;
        let child_issues = child_issues_res?;
        let thread_metas = thread_metas_res?;

        let ctx = ProjectionContext {
            snapshot,
            audience,
            tree,
            name_to_id,
            stars,
            sessions_by_room,
            sessions_by_task,
            pending_approval_tasks,
            pending_approval_rooms,
            thread_metas,
            live_screen_label,
            now: self.now(),
        };

        let mut rooms_by_id: BTreeMap<RoomId, &Room> = BTreeMap::new();
        rooms_by_id.insert(room.id, &room);
        for ancestor in &ancestor_rooms {
            rooms_by_id.insert(ancestor.id, ancestor);
        }
        for child in &child_rooms {
            rooms_by_id.insert(child.id, child);
        }

        let room_stats = all_stats.remove(&room.id).unwrap_or_default();
        let issue = task_page.as_ref().map(|p| &p.task);
        let mut summary =
            self.build_summary(&ctx, &room, &rooms_by_id, issue, room_stats, anchor_preview);

        if let Some(newest_preview) = messages
            .iter()
            .rev()
            .find(|m| !m.text.trim().is_empty())
            .map(|m| preview(&m.text, ANCHOR_PREVIEW_CHARS))
        {
            summary.last_message = Some(newest_preview);
        }
        let earlier = messages.len() >= HISTORY_PAGE_SIZE;
        let live = self.app.live().now(room.id);

        let child_issue_map: BTreeMap<i64, &Issue> =
            child_issues.iter().map(|i| (i.id.get(), i)).collect();
        let sub_threads = child_rooms
            .iter()
            .map(|r| {
                let st = all_stats.get(&r.id).copied().unwrap_or_default();
                let ci = r
                    .task
                    .and_then(|tid| child_issue_map.get(&tid.get()).copied());
                self.build_summary(&ctx, r, &rooms_by_id, ci, st, None)
            })
            .collect();

        let work_items_svc = self.app.work_items();
        let work_item_fut = async {
            if tasks_enabled && room.task.is_some() {
                work_items_svc.detail_for_thread(room.id).await
            } else {
                None
            }
        };
        let can_report_fut = self.app.state().ops_host().can_report_room(&room);
        let (work_item_detail, can_report) = tokio::join!(work_item_fut, can_report_fut);
        summary.work_item = work_item_detail.as_ref().map(|d| d.summary.clone());
        let anchor_message = match anchor_msg.as_ref() {
            Some(msg) => {
                let parent_id = room.parent.unwrap_or(RoomId::MAIN);
                let parent_name = rooms_by_id
                    .get(&parent_id)
                    .map_or_else(|| "Main".to_owned(), |r| r.name.clone());
                self.app
                    .task_threads()
                    .resolve_anchor_message(msg.id, parent_id, &parent_name)
                    .await?
            }
            None => None,
        };

        Ok(ThreadDetail {
            summary,
            messages,
            earlier,
            live,
            plan: task_page.as_ref().and_then(|p| p.plan.clone()),
            approvals,
            artifacts: task_page
                .as_ref()
                .map_or_default(|p| p.task.artifacts.clone()),
            links: task_page.as_ref().map_or_default(|p| p.links.clone()),
            runs: task_page
                .as_ref()
                .and_then(|p| p.runs.clone())
                .unwrap_or_default(),
            sub_threads,
            history: task_page.map_or_default(|p| p.history),
            can_report,
            work_item_detail,
            anchor_message,
        })
    }

    /// Updates a Thread's title, canonical status, pin, parked date, brief, or start/stop state.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`], [`CanonicalThreadError::Forbidden`],
    /// [`CanonicalThreadError::Refused`], or [`CanonicalThreadError::Database`].
    pub async fn update(
        &self,
        id_ref: &str,
        req: UpdateThreadRequest,
        caller_scope: Option<RoomId>,
    ) -> Result<ThreadDetail, CanonicalThreadError> {
        let ctx = self.load_context().await?;
        let room = self.resolve_room_only(id_ref, &ctx, caller_scope).await?;
        let now = self.now();

        if let Some(raw_title) = req.title.as_deref() {
            let updated_room = self
                .app
                .rooms()
                .rename_thread(room.id, raw_title)
                .await
                .map_err(map_room_manage_error)?;
            if let Some(tid) = room.task {
                self.app
                    .tasks()
                    .update(
                        tid,
                        TaskChange {
                            title: Some(updated_room.name),
                            ..TaskChange::default()
                        },
                        Who::Person,
                        None,
                    )
                    .await?;
            }
        }
        if let Some(pinned) = req.pinned {
            self.app
                .scope_routes()
                .star(room.id, pinned)
                .await
                .map_err(|e| CanonicalThreadError::Refused(e.to_string()))?;
        }
        let mut task_change = TaskChange::default();
        if let Patch::Set(brief) = req.brief {
            task_change.body = Some(Some(brief));
        } else if matches!(req.brief, Patch::Clear) {
            task_change.body = Some(None);
        }
        if let Patch::Set(parked) = &req.parked_until {
            task_change.parked_until = Some(Some(parked.trim().to_owned()));
        } else if matches!(req.parked_until, Patch::Clear) {
            task_change.parked_until = Some(None);
        }
        if let Some(status) = req.status.as_ref() {
            self.apply_thread_status_update(&room, status.as_str(), now, &mut task_change)
                .await?;
        }
        if let Some(tid) = room.task
            && !task_change.is_empty()
        {
            self.app
                .tasks()
                .update(tid, task_change, Who::Person, None)
                .await?;
        }
        if req.stop.unwrap_or(false) {
            match self.app.task_threads().interrupt_thread(room.id).await {
                Ok(true) => {}
                Ok(false) => {
                    if let Err(error) = self.app.talk().interrupt(room.id).await {
                        tracing::warn!(room = %room.id, %error, "could not interrupt thread room turn on stop");
                    }
                }
                Err(error) => {
                    tracing::warn!(room = %room.id, %error, "could not interrupt thread on stop");
                }
            }
        }
        if req.start.unwrap_or(false)
            && let Some(tid) = room.task
            && let Err(error) = self.app.tasks().start_worker(tid).await
        {
            return Err(CanonicalThreadError::Refused(error.to_string()));
        }
        if room.task.is_some() && self.has_tasks_plugin() {
            Box::pin(
                self.app
                    .work_items()
                    .cascade_publish_after_task(room.id, "status"),
            )
            .await;
        } else {
            let space_hint = ctx.snapshot.metas.get(&room.id).map(|m| m.space);
            self.app
                .sync()
                .publish_room(room.id, space_hint, false)
                .await;
            Box::pin(self.app.sync().publish_thread(room.id, false)).await;
        }
        Box::pin(self.detail(&room.id.get().to_string(), caller_scope)).await
    }

    async fn guard_human_done_transition(
        &self,
        room_id: RoomId,
    ) -> Result<(), CanonicalThreadError> {
        let now = self.now();
        let current = self
            .app
            .work_items_store()
            .get(room_id)
            .await
            .map_err(
                |e| match crate::services::work_items::WorkItemServiceError::from(e) {
                    crate::services::work_items::WorkItemServiceError::NotFound(_) => {
                        CanonicalThreadError::NotFound
                    }
                    crate::services::work_items::WorkItemServiceError::Forbidden {
                        message,
                        ..
                    } => CanonicalThreadError::Forbidden(message),
                    crate::services::work_items::WorkItemServiceError::Conflict {
                        message,
                        code,
                    } => CanonicalThreadError::Conflict { message, code },
                    crate::services::work_items::WorkItemServiceError::Invalid(msg) => {
                        CanonicalThreadError::Refused(msg)
                    }
                    crate::services::work_items::WorkItemServiceError::Database(db) => {
                        CanonicalThreadError::Database(db)
                    }
                },
            )?;
        if let Some(item) = current
            && item.stage != opensecond_core::work_item::WorkStatus::Done
        {
            self.app
                .work_items_store()
                .transition_stage(
                    opensecond_db::TransitionStageInput {
                        thread_id: room_id,
                        to: opensecond_core::work_item::WorkStatus::Done,
                        actor: opensecond_core::work_item::WorkActor::human_owner("owner"),
                        reason: None,
                        manual_close: true,
                        idempotency_key: None,
                    },
                    now,
                )
                .await
                .map_err(
                    |e| match crate::services::work_items::WorkItemServiceError::from(e) {
                        crate::services::work_items::WorkItemServiceError::NotFound(_) => {
                            CanonicalThreadError::NotFound
                        }
                        crate::services::work_items::WorkItemServiceError::Forbidden {
                            message,
                            ..
                        } => CanonicalThreadError::Forbidden(message),
                        crate::services::work_items::WorkItemServiceError::Conflict {
                            message,
                            code,
                        } => CanonicalThreadError::Conflict { message, code },
                        crate::services::work_items::WorkItemServiceError::Invalid(msg) => {
                            CanonicalThreadError::Refused(msg)
                        }
                        crate::services::work_items::WorkItemServiceError::Database(db) => {
                            CanonicalThreadError::Database(db)
                        }
                    },
                )?;
        }
        Ok(())
    }

    async fn guard_reopen_from_done(&self, room_id: RoomId) -> Result<(), CanonicalThreadError> {
        let now = self.now();
        if let Ok(Some(item)) = self.app.work_items_store().get(room_id).await
            && item.stage == opensecond_core::work_item::WorkStatus::Done
        {
            self.app
                .work_items_store()
                .revert_before_ship(
                    opensecond_db::RevertBeforeShipInput {
                        thread_id: room_id,
                        actor: opensecond_core::work_item::WorkActor::human_owner("owner"),
                        reason: Some("Reopened via thread update".to_owned()),
                        reverted_pr_uri: None,
                        idempotency_key: None,
                    },
                    now,
                )
                .await
                .map_err(
                    |e| match crate::services::work_items::WorkItemServiceError::from(e) {
                        crate::services::work_items::WorkItemServiceError::NotFound(_) => {
                            CanonicalThreadError::NotFound
                        }
                        crate::services::work_items::WorkItemServiceError::Forbidden {
                            message,
                            ..
                        } => CanonicalThreadError::Forbidden(message),
                        crate::services::work_items::WorkItemServiceError::Conflict {
                            message,
                            code,
                        } => CanonicalThreadError::Conflict { message, code },
                        crate::services::work_items::WorkItemServiceError::Invalid(msg) => {
                            CanonicalThreadError::Refused(msg)
                        }
                        crate::services::work_items::WorkItemServiceError::Database(db) => {
                            CanonicalThreadError::Database(db)
                        }
                    },
                )?;
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "updates archive, Core room_threads settlement/state, and optional task-backed status"
    )]
    async fn apply_thread_status_update(
        &self,
        room: &Room,
        status: &str,
        now: Timestamp,
        task_change: &mut TaskChange,
    ) -> Result<(), CanonicalThreadError> {
        let archived_at = match status {
            "archived" => Some(now),
            "done" | "needs_you" | "parked" | "active" => None,
            other => {
                return Err(CanonicalThreadError::Refused(format!(
                    "unknown thread status '{other}'"
                )));
            }
        };
        let is_done = if let Some(tid) = room.task {
            self.app
                .work_items_store()
                .get(room.id)
                .await
                .ok()
                .flatten()
                .is_some_and(|item| item.stage == opensecond_core::work_item::WorkStatus::Done)
                || self.app.tasks().status_of(tid).await? == Some(Status::Done)
        } else {
            false
        };
        match status {
            "done" if room.task.is_some() => {
                self.guard_human_done_transition(room.id).await?;
            }
            "needs_you" | "active" if is_done => {
                self.guard_reopen_from_done(room.id).await?;
            }
            _ => {}
        }
        self.app
            .rooms()
            .set_archived_state(room.id, archived_at)
            .await
            .map_err(map_room_manage_error)?;
        match status {
            "archived" => {
                if room.task.is_some() {
                    if let Err(error) = self.app.task_threads().interrupt_thread(room.id).await {
                        tracing::warn!(room = %room.id, %error, "could not interrupt thread on archive");
                    }
                    if !is_done {
                        task_change.status = Some(Status::Canceled);
                    }
                } else if let Err(error) = self.app.talk().interrupt(room.id).await {
                    tracing::warn!(room = %room.id, %error, "could not interrupt bounded thread on archive");
                }
            }
            "done" => {
                self.app
                    .rooms()
                    .store()
                    .set_thread_state(
                        room.id,
                        Some(now),
                        Some(opensecond_core::delegation::DelegationState::Completed),
                        now,
                    )
                    .await?;
                task_change.status = Some(Status::Done);
                task_change.parked_until = Some(None);
            }
            "needs_you" => {
                self.app
                    .rooms()
                    .store()
                    .set_thread_state(
                        room.id,
                        None,
                        Some(opensecond_core::delegation::DelegationState::WaitingApproval),
                        now,
                    )
                    .await?;
                task_change.status = Some(Status::Waiting);
                let has_action = match room.task {
                    Some(tid) => self
                        .app
                        .tasks()
                        .get_task_row(tid)
                        .await?
                        .and_then(|t| t.action)
                        .is_some_and(|a| !a.trim().is_empty()),
                    None => false,
                };
                if !has_action {
                    task_change.action = Some(Some("Needs your reply".to_owned()));
                }
            }
            "parked" => {
                self.app
                    .rooms()
                    .store()
                    .set_settled_at(room.id, None, now)
                    .await?;
                if task_change.parked_until.is_none() {
                    task_change.parked_until = Some(Some(default_park_day(now)));
                }
            }
            "active" => {
                self.app
                    .rooms()
                    .store()
                    .set_settled_at(room.id, None, now)
                    .await?;
                task_change.parked_until = Some(None);
                if !is_done
                    && let Some(tid) = room.task
                    && let Some(current) = self.app.tasks().status_of(tid).await?
                    && matches!(current, Status::Canceled | Status::Waiting)
                {
                    task_change.status = Some(Status::Todo);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Updates a Thread's attached Work facet (`PATCH /api/threads/{id}/work`).
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`], [`CanonicalThreadError::Forbidden`],
    /// [`CanonicalThreadError::Refused`], or [`CanonicalThreadError::Database`].
    pub async fn update_work(
        &self,
        id_ref: &str,
        req: UpdateThreadWorkRequest,
        caller_scope: Option<RoomId>,
    ) -> Result<ThreadDetail, CanonicalThreadError> {
        let ctx = self.load_context().await?;
        let room = self.resolve_room_only(id_ref, &ctx, caller_scope).await?;
        let Some(task_id) = room.task else {
            return Err(CanonicalThreadError::Refused(
                "thread has no attached work facet".to_owned(),
            ));
        };
        if let Some(choice) = req
            .decide_choice
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.app.tasks().decide(task_id, choice).await?;
        }
        let mut change = build_work_patch(&req)?;
        if let Some(task_status) = req.task_status.as_ref() {
            let parsed = Status::parse(task_status.as_str())
                .ok_or_else(|| CanonicalThreadError::Refused("unknown task status".to_owned()))?;
            if parsed == Status::Done {
                self.guard_human_done_transition(room.id).await?;
            } else {
                self.guard_reopen_from_done(room.id).await?;
            }
            change.status = Some(parsed);
        } else if let Some(status) = req.status.as_ref() {
            self.apply_work_status(room.id, status.as_str(), &mut change)
                .await?;
        }
        if !change.is_empty() {
            self.app
                .tasks()
                .update(task_id, change, Who::Person, None)
                .await?;
        }
        self.app
            .work_items()
            .cascade_publish_after_task(room.id, "status")
            .await;
        Box::pin(self.detail(&room.id.get().to_string(), caller_scope)).await
    }

    async fn apply_work_status(
        &self,
        room_id: RoomId,
        status: &str,
        change: &mut TaskChange,
    ) -> Result<(), CanonicalThreadError> {
        let is_done = self
            .app
            .work_items_store()
            .get(room_id)
            .await
            .ok()
            .flatten()
            .is_some_and(|item| item.stage == opensecond_core::work_item::WorkStatus::Done);
        match status {
            "archived" => {
                self.app
                    .rooms()
                    .store()
                    .set_archived(room_id, Some(self.now()))
                    .await?;
                if let Err(error) = self.app.task_threads().interrupt_thread(room_id).await {
                    tracing::warn!(room = %room_id, %error, "could not interrupt thread on archive");
                }
                if !is_done {
                    change.status = Some(Status::Canceled);
                }
            }
            "done" => {
                self.guard_human_done_transition(room_id).await?;
                change.status = Some(Status::Done);
                change.parked_until = Some(None);
            }
            "needs_you" => {
                if is_done {
                    self.guard_reopen_from_done(room_id).await?;
                }
                change.status = Some(Status::Waiting);
                if change.action.is_none() {
                    change.action = Some(Some("Needs your reply".to_owned()));
                }
            }
            "parked" => {
                if change.parked_until.is_none() {
                    change.parked_until = Some(Some(default_park_day(self.now())));
                }
            }
            "active" => {
                if is_done {
                    self.guard_reopen_from_done(room_id).await?;
                } else {
                    change.status = Some(Status::Todo);
                }
                self.app.rooms().store().set_archived(room_id, None).await?;
                change.parked_until = Some(None);
            }
            other => {
                return Err(CanonicalThreadError::Refused(format!(
                    "unknown thread status '{other}'"
                )));
            }
        }
        Ok(())
    }

    /// Sends a message or steering instruction to any unified Thread, choosing room turn vs
    /// active worker vs runner session seamlessly on the server side.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`], [`CanonicalThreadError::Forbidden`],
    /// [`CanonicalThreadError::Refused`], or [`CanonicalThreadError::Database`].
    #[expect(
        clippy::too_many_lines,
        reason = "dispatches thread messages across standalone sessions, steering workers, and room turns"
    )]
    pub async fn send_message(
        &self,
        id_ref: &str,
        req: SendThreadMessageRequest,
        caller_scope: Option<RoomId>,
    ) -> Result<SendThreadMessageReply, CanonicalThreadError> {
        let files = self.app.uploads().attachments(&req.files).await?;
        let quotes = normalize_quotes(
            req.reply_to.map(message_from_api),
            req.reply_quote,
            req.quotes,
        );
        let has_quote_comment = quotes.iter().any(|q| q.comment.is_some());
        if req.text.trim().is_empty() && files.is_empty() && !has_quote_comment {
            return Err(CanonicalThreadError::Refused(
                "message must contain text, files, or a quote comment".to_owned(),
            ));
        }

        let ctx = self.load_context().await?;
        match self.resolve_ref(id_ref).await? {
            ResolvedRef::StandaloneSession(session_id) => {
                let chat_files: Vec<opensecond_api::chat::ChatFile> = files
                    .iter()
                    .map(|att| opensecond_api::chat::ChatFile {
                        path: Some(att.path.to_string_lossy().into_owned()),
                        ..crate::services::uploads::chat_file(&att.file)
                    })
                    .collect();
                self.send_standalone_session_message(&session_id, &req.text, &chat_files)
                    .await
            }
            ResolvedRef::Room(room) => {
                Self::check_view_access(&ctx, room.id, caller_scope)?;
                let route = if room.task.is_some() {
                    self.app.task_threads().route_for(room.id).await?
                } else {
                    None
                };
                let (message_id, session_id, delivery, queued, started) = if matches!(
                    route,
                    Some(ThreadRoute::Steer)
                ) {
                    let reply = self
                        .app
                        .task_threads()
                        .steer_with_options(
                            room.id,
                            req.text,
                            files,
                            quotes,
                            req.client_id.as_deref(),
                            req.send_now,
                        )
                        .await?;
                    self.app.sync().publish_room(room.id, None, false).await;
                    let delivery = if reply.to == MessageTo::Session {
                        "runner_session"
                    } else {
                        "worker"
                    };
                    (
                        Some(reply.message),
                        reply.session,
                        delivery.to_owned(),
                        reply.queued,
                        !reply.queued,
                    )
                } else {
                    let mode = req.send_now.then_some(BusySendMode::Interrupt);
                    let note_text = req.text.clone();
                    let said = self
                        .app
                        .talk()
                        .talk_with_files_quotes_and_client_id(
                            room.id,
                            req.text,
                            files,
                            quotes,
                            mode,
                            req.client_id.as_deref(),
                        )
                        .await?;
                    if !matches!(said, Said::Duplicate(_))
                        && let Some(ThreadRoute::Chat(task)) = route
                        && let Err(error) = self.app.tasks().said_in_scope(task, &note_text).await
                    {
                        tracing::warn!(room = %room.id, %error, "task did not note scope message");
                    }
                    match said {
                        Said::Posted(msg) => (
                            Some(message_to_api(msg.id)),
                            None,
                            "room_turn".to_owned(),
                            false,
                            true,
                        ),
                        Said::Duplicate(msg) => (
                            Some(message_to_api(msg.id)),
                            None,
                            "room_turn".to_owned(),
                            false,
                            false,
                        ),
                        Said::Queued(_) => (None, None, "queued".to_owned(), true, false),
                    }
                };

                let updated_detail =
                    Box::pin(self.detail(&room.id.get().to_string(), caller_scope)).await?;
                Ok(SendThreadMessageReply {
                    ok: true,
                    thread_id: Some(room_to_api(room.id)),
                    handle: Some(format!("thread-{}", room.id.get())),
                    message_id,
                    client_id: req.client_id,
                    task_id: room.task.map(task_to_api),
                    session_id,
                    delivery,
                    queued,
                    started,
                    status: updated_detail.summary.status,
                    activity: updated_detail.summary.activity,
                })
            }
        }
    }

    /// Stops the current turn without dropping waiting messages and delivers queued messages
    /// immediately in oldest-first order (`POST /api/threads/{id}/send-now`).
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`], [`CanonicalThreadError::Forbidden`],
    /// [`CanonicalThreadError::Refused`], or [`CanonicalThreadError::Database`].
    pub async fn send_now(
        &self,
        id_ref: &str,
        req: SendNowThreadRequest,
        caller_scope: Option<RoomId>,
    ) -> Result<SendNowThreadReply, CanonicalThreadError> {
        let ctx = self.load_context().await?;
        let room = self.resolve_room_only(id_ref, &ctx, caller_scope).await?;
        let route = if room.task.is_some() {
            self.app.task_threads().route_for(room.id).await?
        } else {
            None
        };
        let (interrupted, delivered) = if matches!(route, Some(ThreadRoute::Steer)) {
            let res = self
                .app
                .task_threads()
                .send_now(room.id, req.message_id.map(message_from_api))
                .await?;
            (res.interrupted, res.delivered)
        } else if let Some(msg_id) = req.message_id {
            let ok = self
                .app
                .talk()
                .run_queued_now(room.id, opensecond_core::QueuedId::new(msg_id.get()));
            (ok, ok)
        } else {
            let first = self
                .app
                .talk()
                .queued(room.id)
                .into_iter()
                .next()
                .map(|q| opensecond_core::QueuedId::new(q.id.get()));
            match first {
                Some(qid) => {
                    let ok = self.app.talk().run_queued_now(room.id, qid);
                    (ok, ok)
                }
                None => (false, false),
            }
        };
        self.app.sync().publish_room(room.id, None, false).await;
        Box::pin(self.app.sync().publish_thread(room.id, false)).await;
        let updated_detail =
            Box::pin(self.detail(&room.id.get().to_string(), caller_scope)).await?;
        Ok(SendNowThreadReply {
            ok: true,
            thread_id: room_to_api(room.id),
            handle: format!("thread-{}", room.id.get()),
            interrupted,
            delivered,
            status: updated_detail.summary.status,
            activity: updated_detail.summary.activity,
        })
    }

    async fn send_standalone_session_message(
        &self,
        session_id: &SessionId,
        text: &str,
        chat_files: &[opensecond_api::chat::ChatFile],
    ) -> Result<SendThreadMessageReply, CanonicalThreadError> {
        let sent = self
            .app
            .runners()
            .reply(session_id, text, chat_files)
            .await
            .map_err(|err| match err {
                crate::services::runners::SessionError::Runner(RunnerError::Unknown(_)) => {
                    CanonicalThreadError::NotFound
                }
                other => CanonicalThreadError::Refused(other.to_string()),
            })?;
        let queued = sent
            .get("queued")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        Ok(SendThreadMessageReply {
            ok: true,
            thread_id: None,
            handle: None,
            message_id: None,
            client_id: None,
            task_id: None,
            session_id: Some(opensecond_api::ids::SessionId::new(session_id.as_str())),
            delivery: "runner_session".to_owned(),
            queued,
            started: !queued,
            status: ApiThreadStatus::Active,
            activity: ApiExecutionActivity::Thinking,
        })
    }

    /// Reassigns a bounded Thread's DRI (`human` or `agent`), enforcing Space/principal containment
    /// and ancestor acyclicity, atomically bumping `fence_token`, withdrawing open approvals bound
    /// to the old fence, revoking stale execution tokens, and notifying `LeaseRevoker`s.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`], [`CanonicalThreadError::Forbidden`],
    /// [`CanonicalThreadError::Refused`], [`CanonicalThreadError::Conflict`], or
    /// [`CanonicalThreadError::Database`].
    pub async fn assign(
        &self,
        id_ref: &str,
        req: opensecond_api::canonical_threads::AssignThreadRequest,
        caller_scope: Option<RoomId>,
    ) -> Result<opensecond_api::canonical_threads::AssignThreadResponse, CanonicalThreadError> {
        use opensecond_api::canonical_threads::{AssignThreadResponse, ThreadAssigneeKind};
        use opensecond_core::task::ThreadAssignee;

        let ctx = self.load_context().await?;
        let ResolvedRef::Room(room) = self.resolve_ref(id_ref).await? else {
            return Err(CanonicalThreadError::Refused(
                "standalone runner session has no bounded Thread room".to_owned(),
            ));
        };
        Self::check_view_access(&ctx, room.id, caller_scope)?;
        let Some(meta) = ctx.snapshot.metas.get(&room.id) else {
            return Err(CanonicalThreadError::NotFound);
        };
        if meta.lifetime != opensecond_core::scope::ScopeLifetime::Bounded {
            return Err(CanonicalThreadError::Refused(
                "only bounded Threads can be assigned".to_owned(),
            ));
        }

        let target_assignee = self.resolve_target_assignee(room.id, meta, &req).await?;
        let (previous_agent_id, old_fence, new_fence, withdrawn_approvals) = self
            .app
            .rooms()
            .store()
            .assign_bounded_thread(room.id, &target_assignee, self.now())
            .await?
            .ok_or_else(|| {
                CanonicalThreadError::Refused("only bounded Threads can be assigned".to_owned())
            })?;
        if room.task.is_some() {
            self.app
                .tasks()
                .store()
                .mirror_thread_assignment(room.id, &target_assignee, new_fence, self.now())
                .await?;
        }
        self.app
            .execution_gate()
            .on_fence_bumped(room.id, old_fence)
            .await;
        if let Some(note) = req
            .handoff_note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.record_assignment_handoff(room.id, &target_assignee, note)
                .await;
        }
        let assignee_kind = match &target_assignee {
            ThreadAssignee::Human => ThreadAssigneeKind::Human,
            ThreadAssignee::Agent(_) => ThreadAssigneeKind::Agent,
        };
        self.publish_thread_assigned(
            room.id,
            meta.space,
            assignee_kind,
            target_assignee.agent_id(),
            previous_agent_id.as_ref(),
            new_fence,
        );
        if room.task.is_some() && self.has_tasks_plugin() {
            Box::pin(
                self.app
                    .work_items()
                    .cascade_publish_after_task(room.id, "assignment"),
            )
            .await;
        } else {
            Box::pin(self.app.sync().publish_thread(room.id, false)).await;
        }
        Ok(AssignThreadResponse {
            thread_id: room_to_api(room.id),
            assignee_kind,
            assignee_agent_id: target_assignee
                .agent_id()
                .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
            previous_agent_id: previous_agent_id
                .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
            fence_token: new_fence,
            withdrawn_approvals,
        })
    }

    async fn resolve_target_assignee(
        &self,
        room_id: RoomId,
        meta: &opensecond_core::scope::ScopeMeta,
        req: &opensecond_api::canonical_threads::AssignThreadRequest,
    ) -> Result<opensecond_core::task::ThreadAssignee, CanonicalThreadError> {
        use opensecond_api::canonical_threads::ThreadAssigneeKind;
        use opensecond_core::task::ThreadAssignee;
        match (req.assignee_kind, req.assignee_agent_id.as_ref()) {
            (ThreadAssigneeKind::Human, None) => Ok(ThreadAssignee::Human),
            (ThreadAssigneeKind::Human, Some(_)) => Err(CanonicalThreadError::Refused(
                "assigneeAgentId must be omitted when assigneeKind is human".to_owned(),
            )),
            (ThreadAssigneeKind::Agent, None) => Err(CanonicalThreadError::Refused(
                "assigneeAgentId is required when assigneeKind is agent".to_owned(),
            )),
            (ThreadAssigneeKind::Agent, Some(raw_id)) => {
                let agent_id = AgentId::parse(raw_id.as_str()).map_err(|_| {
                    CanonicalThreadError::Refused(format!("invalid agent id '{}'", raw_id.as_str()))
                })?;
                let agent = if agent_id.is_main() {
                    opensecond_core::agents::Agent::main()
                } else {
                    self.app
                        .agents()
                        .store()
                        .get(&agent_id)
                        .await?
                        .ok_or(CanonicalThreadError::NotFound)?
                };
                if !agent.enabled {
                    return Err(CanonicalThreadError::Forbidden(format!(
                        "agent '{agent_id}' is disabled"
                    )));
                }
                let role = if req.guest {
                    ScopeRole::ThreadGuest
                } else {
                    ScopeRole::Member
                };
                let space_kind = self
                    .app
                    .agent_turns()
                    .scopes()
                    .space_kind(meta.space)
                    .await?
                    .unwrap_or(SpaceKind::Personal);
                let (space_access, _) =
                    self.app.agent_turns().scopes().agent_space_access().await?;
                check_agent_roster_membership(&space_access, &agent, meta, space_kind, role)
                    .map_err(|e| CanonicalThreadError::Forbidden(e.to_string()))?;
                // Combined acyclicity check (I-DEL-1): refuse assigning to an agent that already
                // owns any ancestor/upstream or descendant/downstream Thread along BOTH
                // `parent_thread_id` and `room_links(kind='depends_on')`.
                self.app
                    .delegation()
                    .check_assign_acyclicity(room_id, &agent_id)
                    .await
                    .map_err(|e| match e {
                        crate::services::delegation::DelegationServiceError::Refused(
                            opensecond_core::delegation::DelegationRefusal::DelegationCycle {
                                reason,
                            },
                        ) => CanonicalThreadError::Conflict {
                            message: reason,
                            code: "delegation_cycle",
                        },
                        other => CanonicalThreadError::Refused(other.to_string()),
                    })?;
                Ok(ThreadAssignee::Agent(agent_id))
            }
        }
    }

    async fn record_assignment_handoff(
        &self,
        room_id: RoomId,
        target_assignee: &opensecond_core::task::ThreadAssignee,
        note: &str,
    ) {
        let label = target_assignee.agent_id().map_or("human", AgentId::as_str);
        if let Err(error) = self
            .app
            .messages()
            .append(
                opensecond_core::message::NewMessage {
                    room: room_id,
                    author: opensecond_core::message::Author::User,
                    text: format!("[Handoff -> {label}] {note}"),
                    reply_to: None,
                },
                self.now(),
            )
            .await
        {
            tracing::warn!(room = %room_id, %error, "failed to record assignment handoff note");
        }
    }

    fn publish_thread_assigned(
        &self,
        room_id: RoomId,
        space: SpaceId,
        assignee_kind: opensecond_api::canonical_threads::ThreadAssigneeKind,
        assignee_agent_id: Option<&AgentId>,
        previous_agent_id: Option<&AgentId>,
        fence_token: u64,
    ) {
        use opensecond_api::canonical_threads::ThreadAssigneeKind;
        let assigned_event = opensecond_plugin_sdk::ThreadAssignedEvent {
            thread_id: room_id.get(),
            assignee_kind: match assignee_kind {
                ThreadAssigneeKind::Human => "human".to_owned(),
                ThreadAssigneeKind::Agent => "agent".to_owned(),
            },
            assignee_agent_id: assignee_agent_id.map(|id| id.as_str().to_owned()),
            previous_agent_id: previous_agent_id.map(|id| id.as_str().to_owned()),
            fence_token,
            space_id: space.get(),
        };
        if let Err(err) = self.app.kernel_events().publish_typed(
            opensecond_plugin_sdk::TOPIC_THREAD_ASSIGNED,
            &assigned_event,
        ) {
            tracing::warn!(%err, room = %room_id, "failed to publish kernel.thread.assigned");
        }
    }

    /// Moves a bounded Thread's execution target to another device (`"server"` / `"cloud"` or a
    /// paired runner machine), quiescing any active turn and persisting a durable handover note.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`] when the thread does not exist,
    /// [`CanonicalThreadError::Forbidden`] on caller-scope or Space compute denial,
    /// [`CanonicalThreadError::Refused`] for blank device, non-pinnable rooms, or unknown runners,
    /// or [`CanonicalThreadError::Database`] on storage failures.
    #[expect(
        clippy::too_many_lines,
        reason = "validates scope/target, quiesces active turn, persists handover, and emits handover notice"
    )]
    pub async fn move_device(
        &self,
        id_ref: &str,
        req: MoveThreadDeviceRequest,
        caller_scope: Option<RoomId>,
    ) -> Result<MoveThreadDeviceResponse, CanonicalThreadError> {
        use opensecond_api::room_target::{PinnedTarget, RoomTarget};

        let ctx = self.load_context().await?;
        let room = self.resolve_room_only(id_ref, &ctx, caller_scope).await?;
        let target_device = req.device.trim();
        if target_device.is_empty() {
            return Err(CanonicalThreadError::Refused(
                "target device must not be empty".to_owned(),
            ));
        }

        let is_server = target_device.eq_ignore_ascii_case("server")
            || target_device.eq_ignore_ascii_case("cloud");
        let saved = self.app.room_targets().saved_target(room.id).await?;
        let existing_override = self
            .app
            .compute()
            .get_room_override(room.id)
            .await
            .map_err(map_compute_error)?;
        let previous_cwd = saved.pinned().map(|p| p.cwd.clone());
        let previous_device = saved
            .pinned()
            .map(|p| p.machine.as_str().to_owned())
            .or_else(|| {
                existing_override
                    .as_ref()
                    .map(|ov| ov.target.device.clone())
            });

        let new_target = if is_server {
            RoomTarget::Auto
        } else {
            let kind = self.app.room_targets().room_kind(room.id).await?;
            if let Err(why) = opensecond_core::room_target::can_pin(kind) {
                return Err(CanonicalThreadError::Refused(why.to_owned()));
            }
            if !self.app.room_targets().has_runner(target_device) {
                return Err(CanonicalThreadError::Refused(format!(
                    "No runner called {target_device}"
                )));
            }
            let cwd = req
                .cwd
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or(previous_cwd)
                .unwrap_or_else(|| "~/".to_owned());
            RoomTarget::Pinned(PinnedTarget {
                machine: target_device.to_owned().into(),
                cwd,
                worktree: req.worktree.unwrap_or(false),
            })
        };

        let quiesced_turn = if self.app.live().now(room.id).is_some() {
            self.app.talk().stop_room(room.id).await;
            true
        } else {
            false
        };

        self.app
            .room_targets()
            .change(
                room.id,
                RoomTargetChange {
                    target: Some(new_target),
                    server_once: false,
                },
            )
            .await
            .map_err(|err| match err {
                crate::services::room_target::RoomTargetError::NotFound => {
                    CanonicalThreadError::NotFound
                }
                crate::services::room_target::RoomTargetError::Refused(msg) => {
                    CanonicalThreadError::Refused(msg)
                }
                crate::services::room_target::RoomTargetError::Database(db) => {
                    CanonicalThreadError::Database(db)
                }
            })?;

        if let Some(mut ov) = existing_override
            && ov.target.device != target_device
        {
            ov.target.device = target_device.to_owned();
            self.app
                .compute()
                .set_room_chat_target(room.id, ov.target, ov.options, ov.mode)
                .await
                .map_err(map_compute_error)?;
        }

        let handover_note = format_handover_note(req.branch.as_deref(), req.note.as_deref());
        self.app
            .rooms()
            .store()
            .set_handover(room.id, true, handover_note.as_deref())
            .await?;

        let space_hint = ctx.snapshot.metas.get(&room.id).map(|m| m.space);
        self.app
            .sync()
            .publish_room(room.id, space_hint, false)
            .await;

        Ok(MoveThreadDeviceResponse {
            thread_id: room_to_api(room.id),
            previous_device,
            target_device: target_device.to_owned(),
            quiesced_turn,
            handover_pending: true,
        })
    }
}

fn format_handover_note(branch: Option<&str>, note: Option<&str>) -> Option<String> {
    let branch = branch.map(str::trim).filter(|s| !s.is_empty());
    let note = note.map(str::trim).filter(|s| !s.is_empty());
    match (branch, note) {
        (Some(b), Some(n)) => Some(format!("Branch: {b}\n{n}")),
        (Some(b), None) => Some(format!("Branch: {b}")),
        (None, Some(n)) => Some(n.to_owned()),
        (None, None) => None,
    }
}

struct CreateRecordInput<'a> {
    req: &'a CreateThreadRequest,
    title: &'a str,
    channel_row: &'a Room,
    channel_space: SpaceId,
    parent_task: Option<TaskId>,
    owner: Owner,
    due: Option<jiff::civil::Date>,
    size: Option<Size>,
}

fn has_work_facet_fields(req: &CreateThreadRequest) -> bool {
    req.brief.as_deref().is_some_and(|b| !b.trim().is_empty())
        || req.priority.is_some()
        || req.deadline.is_some()
        || req.hard.is_some()
        || req.goal.is_some()
        || req.size.as_deref().is_some_and(|s| !s.trim().is_empty())
        || req.today.is_some()
        || req
            .parked_until
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
        || req.start.unwrap_or(false)
}

fn summary_assignee(
    ctx: &ProjectionContext,
    room: &Room,
    issue: Option<&Issue>,
) -> (
    Option<opensecond_api::canonical_threads::ThreadAssigneeKind>,
    Option<opensecond_api::ids::ConfiguredAgentId>,
    Option<u64>,
    Option<String>,
) {
    let (assignee_kind, assignee_agent_id, fence_token) =
        ctx.thread_metas
            .get(&room.id)
            .map_or((None, None, None), |meta| {
                let kind = match &meta.assignee {
                    opensecond_core::task::ThreadAssignee::Human => {
                        opensecond_api::canonical_threads::ThreadAssigneeKind::Human
                    }
                    opensecond_core::task::ThreadAssignee::Agent(_) => {
                        opensecond_api::canonical_threads::ThreadAssigneeKind::Agent
                    }
                };
                let aid = meta
                    .assignee
                    .agent_id()
                    .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str()));
                (Some(kind), aid, Some(meta.fence_token))
            });
    let agent_id = assignee_agent_id
        .as_ref()
        .map(|id| id.as_str().to_owned())
        .or_else(|| {
            issue
                .and_then(|i| executions::resolve_agent_id(i.agent.as_deref(), &ctx.name_to_id))
                .map(str::to_owned)
        });
    (assignee_kind, assignee_agent_id, fence_token, agent_id)
}

fn build_work_facet(i: &Issue) -> ThreadWorkFacet {
    ThreadWorkFacet {
        task_id: i.id,
        key: i.key.clone(),
        brief: i.body.clone(),
        owner: i.owner.clone(),
        priority: i.priority,
        size: i.size.as_ref().map(|s| s.as_str().to_owned()),
        due: i.due.clone(),
        hard: i.hard,
        deadline: i.deadline.clone().or_else(|| i.due.clone()),
        goal: i.goal,
        project: i.pid,
        today: i.today,
        parked_until: i.parked_until.clone(),
        eta: i.eta.clone(),
        model: i.model.clone(),
        tracked: i.tracked,
        ultra: i.ultra,
        progress: i.progress,
        total: i.total,
        unit: i.unit.clone(),
        task_status: i.status.clone(),
        action: i.action.clone(),
        decision: i.decision.clone(),
        plan: i.plan.clone(),
    }
}

fn matches_thread_list_filters(
    summary: &ThreadSummary,
    query: &ThreadListQuery,
    include_archived: bool,
    status_filter: Option<&BTreeSet<String>>,
    activity_filter: Option<&BTreeSet<String>>,
    search_words: &[String],
) -> bool {
    if let Some(space_id) = query.space_id
        && summary.space_id != space_id
    {
        return false;
    }
    if let Some(channel_id) = query.channel_id
        && summary.channel_id.get() != channel_id
    {
        return false;
    }
    if !include_archived && summary.status.as_str() == "archived" {
        return false;
    }
    if let Some(filter) = status_filter
        && !filter.contains(summary.status.as_str())
    {
        return false;
    }
    if let Some(filter) = activity_filter
        && !filter.contains(summary.activity.as_str())
    {
        return false;
    }
    if !search_words.is_empty() {
        let haystack = format!(
            "{} {} {} {} {}",
            summary.title,
            summary.handle,
            summary.status_summary,
            summary.work.as_ref().map_or("", |w| w.key.as_str()),
            summary
                .work
                .as_ref()
                .and_then(|w| w.brief.as_deref())
                .unwrap_or("")
        )
        .to_ascii_lowercase();
        if !search_words.iter().all(|w| haystack.contains(w)) {
            return false;
        }
    }
    true
}

fn parse_size_opt(raw: Option<&str>) -> Result<Option<Size>, CanonicalThreadError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(text) => Size::parse(text)
            .map(Some)
            .ok_or_else(|| CanonicalThreadError::Refused("unknown size".to_owned())),
    }
}

fn build_create_patch(
    req: &CreateThreadRequest,
    owner: Owner,
    due: Option<jiff::civil::Date>,
    size: Option<Size>,
    parent_task: Option<TaskId>,
) -> TaskChange {
    let mut patch = TaskChange::default();
    if req.owner.is_some() {
        patch.owner = Some(owner);
    }
    if let Some(due_day) = due {
        patch.due = Some(Some(due_day));
    }
    if let Some(hard) = req.hard {
        patch.hard = Some(hard);
    }
    if let Some(goal) = req.goal {
        patch.goal = Some(Some(GoalId::new(goal.get())));
    }
    if let Some(sz) = size {
        patch.size = Some(Some(sz));
    }
    if let Some(priority) = req.priority {
        patch.priority = Some(priority);
    }
    if let Some(today) = req.today {
        patch.today = Some(today);
    }
    if let Some(parked) = req
        .parked_until
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        patch.parked_until = Some(Some(parked.to_owned()));
    }
    if let Some(model) = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        patch.model = Some(Some(model.to_owned()));
    }
    if let Some(parent) = parent_task {
        patch.parent = Some(Some(parent));
    }
    patch
}

fn build_work_patch(req: &UpdateThreadWorkRequest) -> Result<TaskChange, CanonicalThreadError> {
    let mut change = TaskChange::default();
    match &req.brief {
        Patch::Keep => {}
        Patch::Clear => change.body = Some(None),
        Patch::Set(v) => change.body = Some(Some(v.clone())),
    }
    if let Some(priority) = req.priority {
        change.priority = Some(priority);
    }
    match &req.deadline {
        Patch::Keep => {}
        Patch::Clear => change.due = Some(None),
        Patch::Set(day) => change.due = Some(parse_day(Some(day.as_str()))?),
    }
    if let Some(hard) = req.hard {
        change.hard = Some(hard);
    }
    match &req.goal {
        Patch::Keep => {}
        Patch::Clear => change.goal = Some(None),
        Patch::Set(goal) => change.goal = Some(Some(GoalId::new(goal.get()))),
    }
    match &req.size {
        Patch::Keep => {}
        Patch::Clear => change.size = Some(None),
        Patch::Set(raw) => {
            let parsed = Size::parse(raw.trim())
                .ok_or_else(|| CanonicalThreadError::Refused("unknown size".to_owned()))?;
            change.size = Some(Some(parsed));
        }
    }
    if let Some(today) = req.today {
        change.today = Some(today);
    }
    match &req.parked_until {
        Patch::Keep => {}
        Patch::Clear => change.parked_until = Some(None),
        Patch::Set(v) => change.parked_until = Some(Some(v.clone())),
    }
    match &req.eta {
        Patch::Keep => {}
        Patch::Clear => change.eta = Some(None),
        Patch::Set(v) => change.eta = Some(Some(v.clone())),
    }
    match &req.model {
        Patch::Keep => {}
        Patch::Clear => change.model = Some(None),
        Patch::Set(v) => change.model = Some(Some(v.clone())),
    }
    if let Some(raw_owner) = req.owner.as_deref() {
        let parsed = Owner::parse(raw_owner.trim())
            .ok_or_else(|| CanonicalThreadError::Refused("unknown owner".to_owned()))?;
        change.owner = Some(parsed);
    }
    if let Some(tracked) = req.tracked {
        change.tracked = Some(tracked);
    }
    if let Some(ultra) = req.ultra {
        change.ultra = Some(ultra);
    }
    if let Some(v) = req.progress {
        change.progress = Some(i64::from(v));
    }
    if let Some(v) = req.total {
        change.total = Some(i64::from(v));
    }
    if let Some(v) = &req.unit {
        change.unit = Some(v.clone());
    }
    match &req.action {
        Patch::Keep => {}
        Patch::Clear => change.action = Some(None),
        Patch::Set(v) => change.action = Some(Some(v.clone())),
    }
    Ok(change)
}

fn map_room_manage_error(err: crate::services::rooms::RoomManageError) -> CanonicalThreadError {
    match err {
        crate::services::rooms::RoomManageError::Database(db) => CanonicalThreadError::Database(db),
        other => CanonicalThreadError::Refused(other.to_string()),
    }
}

fn map_compute_error(err: crate::services::compute::ComputeError) -> CanonicalThreadError {
    match err {
        crate::services::compute::ComputeError::SpaceComputeDenied(msg) => {
            CanonicalThreadError::Forbidden(msg)
        }
        crate::services::compute::ComputeError::Database(db) => CanonicalThreadError::Database(db),
        other => CanonicalThreadError::Refused(other.to_string()),
    }
}

fn non_empty_opt(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn parse_runtime_mode_opt(
    raw: Option<&str>,
) -> Result<Option<opensecond_core::providers::RuntimeMode>, CanonicalThreadError> {
    let Some(word) = non_empty_opt(raw) else {
        return Ok(None);
    };
    opensecond_core::providers::RuntimeMode::parse(word)
        .map(Some)
        .ok_or_else(|| CanonicalThreadError::Refused(format!("invalid runtime mode '{word}'")))
}

fn parse_compute_driver(raw: &str) -> opensecond_core::compute::DriverKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "claude" | "anthropic" | "anthropic-compatible" => {
            opensecond_core::compute::DriverKind::Claude
        }
        "codex" | "openai" | "openai-compatible" => opensecond_core::compute::DriverKind::Codex,
        "acp" | "gemini" | "google" | "antigravity" => opensecond_core::compute::DriverKind::Acp,
        "opencode" => opensecond_core::compute::DriverKind::OpenCode,
        "http" | "openrouter" | "ollama" => opensecond_core::compute::DriverKind::Http,
        other => opensecond_core::compute::driver_to_compute(
            &opensecond_core::providers::DriverKind::from(other),
        ),
    }
}

fn infer_compute_driver(
    instance_id: Option<&str>,
    model: Option<&str>,
) -> Option<opensecond_core::compute::DriverKind> {
    if let Some(inst) = instance_id.map(str::to_ascii_lowercase) {
        if inst == "openrouter"
            || inst.starts_with("openrouter/")
            || inst.starts_with("openrouter-")
            || inst == "ollama"
            || inst.starts_with("ollama/")
            || inst.starts_with("ollama-")
        {
            return Some(opensecond_core::compute::DriverKind::Http);
        }
        if inst.starts_with("codex") {
            return Some(opensecond_core::compute::DriverKind::Codex);
        }
        if inst.starts_with("opencode") {
            return Some(opensecond_core::compute::DriverKind::OpenCode);
        }
        if inst.starts_with("acp") || inst.starts_with("gemini") {
            return Some(opensecond_core::compute::DriverKind::Acp);
        }
        if inst.starts_with("claude") {
            return Some(opensecond_core::compute::DriverKind::Claude);
        }
    }
    let m = model?.trim().to_ascii_lowercase();
    if m.starts_with("openrouter/") || m.starts_with("ollama/") || m.starts_with("ollama:") {
        Some(opensecond_core::compute::DriverKind::Http)
    } else if m.contains("gemini") {
        Some(opensecond_core::compute::DriverKind::Acp)
    } else if m.starts_with("gpt")
        || m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.starts_with("chatgpt")
    {
        Some(opensecond_core::compute::DriverKind::Codex)
    } else if m.contains("claude")
        || m.contains("sonnet")
        || m.contains("opus")
        || m.contains("haiku")
    {
        Some(opensecond_core::compute::DriverKind::Claude)
    } else {
        None
    }
}

fn parse_positive_i64(raw: &str, label: &str) -> Result<i64, CanonicalThreadError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(CanonicalThreadError::Refused(format!(
            "{label} must be a positive number"
        )));
    }
    trimmed
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| CanonicalThreadError::Refused(format!("{label} must be a positive number")))
}

fn parse_day(raw: Option<&str>) -> Result<Option<jiff::civil::Date>, CanonicalThreadError> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    text.parse::<jiff::civil::Date>()
        .map(Some)
        .map_err(|_| CanonicalThreadError::Refused(format!("invalid date '{text}'")))
}

fn default_park_day(now: Timestamp) -> String {
    let later = now
        .checked_add(SignedDuration::from_hours(DEFAULT_PARK_DAYS * 24))
        .unwrap_or(now);
    let text = later.to_string();
    text.get(..10).unwrap_or(&text).to_owned()
}

fn has_active_tool_step(live: Option<&opensecond_api::live::Live>) -> bool {
    let Some(live) = live else {
        return false;
    };
    live.steps.iter().any(|step| {
        matches!(
            step.kind.as_str(),
            "tool" | "command" | "browser" | "shell" | "subagent"
        ) && matches!(step.status.as_str(), "running" | "started" | "in_progress")
    })
}

fn build_execution_lease(
    issue: Option<&Issue>,
    session: Option<&RunnerSession>,
    room_doing: Option<&str>,
    live_screen: Option<&str>,
) -> Option<ThreadExecutionLease> {
    let live = issue.and_then(|i| i.live.as_ref());
    let run = live.and_then(|l| l.run.as_ref());
    if run.is_none()
        && session.is_none()
        && live.and_then(|l| l.runner.as_ref()).is_none()
        && room_doing.is_none()
        && live_screen.is_none()
    {
        return None;
    }
    let worker = run.is_some_and(|r| r.worker);
    let session_id = run
        .and_then(|r| r.session.clone())
        .or_else(|| session.map(|s| s.id.clone()));
    let policy = if worker {
        Some(ApiExecutionPolicy::Guarded)
    } else if let Some(s) = session {
        Some(if s.direct {
            ApiExecutionPolicy::Direct
        } else {
            ApiExecutionPolicy::Coding
        })
    } else if session_id.as_ref().is_some_and(|s| {
        s.as_ref()
            .starts_with(opensecond_core::task::wire::RUNNER_SESSION_PREFIX)
    }) {
        Some(ApiExecutionPolicy::Coding)
    } else {
        None
    };
    let machine = run
        .map(|r| r.machine.clone())
        .or_else(|| session.map(|s| s.machine.clone()));
    let place = run
        .and_then(|r| r.place.clone())
        .or_else(|| session.map(|s| s.place.clone()).filter(|p| !p.is_empty()));
    let doing = room_doing
        .map(str::to_owned)
        .or_else(|| live.and_then(|l| l.doing.clone()))
        .or_else(|| session.and_then(|s| s.doing.clone()));
    let runner = live.and_then(|l| l.runner.clone());
    let since = live
        .and_then(|l| l.since.clone())
        .or_else(|| run.and_then(|r| r.started.clone()))
        .or_else(|| session.and_then(|s| s.since.clone()));

    Some(ThreadExecutionLease {
        session_id,
        policy,
        machine,
        place,
        worker,
        doing,
        runner,
        since,
        live_screen: live_screen.map(str::to_owned),
    })
}

fn summary_rank(summary: &ThreadSummary) -> u8 {
    match summary.status.as_str() {
        "needs_you" => 0,
        "active" => match summary.activity.as_str() {
            "running_tools" | "thinking" => 1,
            "error" => 2,
            _ => 3,
        },
        "parked" => 4,
        "done" => 5,
        _ => 6,
    }
}
