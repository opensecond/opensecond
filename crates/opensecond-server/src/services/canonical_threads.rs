//! Canonical unified Core Thread service backing `/api/threads/*`.
//!
//! Pure Core bounded Threads backed solely by Core `rooms`, `room_threads`, `messages`,
//! `threads` (runner sessions), `approvals`, `live`, `talk`, and `sync`, with full
//! `opensecond-rebac` containment. Work-item / task facets live in external plugins.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use opensecond_api::canonical_threads::{
    CreateThreadRequest, MoveThreadDeviceRequest, MoveThreadDeviceResponse, SendNowThreadReply,
    SendNowThreadRequest, SendThreadMessageReply, SendThreadMessageRequest, ThreadDetail,
    ThreadExecutionLease, ThreadListQuery, ThreadListResponse, ThreadSummary, UpdateThreadRequest,
};
use opensecond_api::execution::{
    AttentionSurface as ApiAttentionSurface, ExecutionActivity as ApiExecutionActivity,
    ExecutionPolicy as ApiExecutionPolicy, SuperviseWorkState as ApiWorkState,
    ThreadGroup as ApiThreadGroup, ThreadState as ApiThreadState, ThreadStatus as ApiThreadStatus,
};
use opensecond_api::room_target::RoomTargetChange;
use opensecond_api::talk::BusySendMode;
use opensecond_api::task_thread::{AnchorThread, BranchTaskReply, BranchTaskRequest, ThreadAnchor};
use opensecond_api::tasks::TaskStatus;
use opensecond_api::work::RunnerSession;
use opensecond_core::agents::AgentId;
use opensecond_core::message::{Author, HistoryQuery, NewMessage, preview};
use opensecond_core::room::{Room, RoomThreadMeta};
use opensecond_core::scope::{Audience, ScopeRole, check_agent_roster_membership, owner_subject};
use opensecond_core::space::SpaceKind;
use opensecond_core::supervise::{ExecutionActivity, SupervisionTree, ThreadStatus};
use opensecond_core::task::{Owner, TaskId, ThreadAssignee};
use opensecond_core::{MessageId, RoomId, SpaceId};
use opensecond_db::{DbError, NewBoundedThread, RoomStoreError, ThreadStats};

use crate::app::AppState;
use crate::convert::{
    message_from_api, message_to_api, room_from_api, room_to_api, task_to_api, timestamp_to_api,
};
use crate::services::executions;
use crate::services::runner_api::RunnerError;
use crate::services::runners::SessionId;
use crate::services::scopes::ScopeSnapshot;
use crate::services::talk::{Said, TalkError, normalize_quotes};
use crate::services::uploads::UploadError;

/// Optional header carrying the calling Scope (room id) for cross-Space/private containment checks.
pub const CALLER_SCOPE_HEADER: &str = "x-opensecond-scope";

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 200;
const ANCHOR_PREVIEW_CHARS: usize = 120;
const HISTORY_PAGE_SIZE: usize = 60;

/// Errors returned by [`CanonicalThreadService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CanonicalThreadError {
    /// Referenced Thread, Channel, Message, or Session does not exist.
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

impl From<RoomStoreError> for CanonicalThreadError {
    fn from(error: RoomStoreError) -> Self {
        match error {
            RoomStoreError::NotFound(_) => Self::NotFound,
            RoomStoreError::Db(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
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

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CoreThreadDetailPayload {
    #[serde(flatten)]
    summary: ThreadSummary,
    messages: Vec<opensecond_api::chat::ChatMessage>,
    earlier: bool,
    live: Option<opensecond_api::live::Live>,
    approvals: Vec<opensecond_api::approvals::Approval>,
    sub_threads: Vec<ThreadSummary>,
    can_report: bool,
    anchor_message: Option<ThreadAnchor>,
}

/// Service implementing the canonical Core `/api/threads/*` HTTP API.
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
            let room = self
                .app
                .rooms()
                .store()
                .of_task(TaskId::new(id))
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
        reason = "projects pure Core bounded thread room, room_threads metadata, and live execution state"
    )]
    fn build_summary(
        &self,
        ctx: &ProjectionContext,
        room: &Room,
        rooms_by_id: &BTreeMap<RoomId, &Room>,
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
        let room_busy = live_now.is_some() || linked_session.is_some_and(|s| s.status == "running");
        let has_tool_step = has_active_tool_step(live_now.as_ref());
        let room_doing = live_now.as_ref().and_then(|l| l.doing.as_deref());
        let has_pending_approval = room
            .task
            .is_some_and(|tid| ctx.pending_approval_tasks.contains(&tid))
            || ctx.pending_approval_rooms.contains(&room.id);

        let projection = executions::project_bounded_thread(
            &ctx.tree,
            &ctx.name_to_id,
            room,
            None,
            linked_session,
            has_pending_approval,
            room_busy,
            has_tool_step,
            room_doing,
            None,
            u32::try_from(stats.replies).unwrap_or(u32::MAX),
            ctx.now,
        );

        let (assignee_kind, assignee_agent_id, fence_token, agent_id) = summary_assignee(ctx, room);
        let execution =
            build_execution_lease(linked_session, room_doing, ctx.live_screen_label.as_deref());
        let mut thread_status = ApiThreadStatus::from(projection.thread_status.as_str());
        let mut activity = ApiExecutionActivity::from(projection.execution_activity.as_str());
        if room.archived_at.is_none()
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
        let updated_at = ctx
            .thread_metas
            .get(&room.id)
            .map(|m| m.updated_at)
            .into_iter()
            .chain(stats.last_at)
            .chain(linked_session.and_then(|s| s.updated_at.as_str().parse::<Timestamp>().ok()))
            .chain(std::iter::once(room.created_at))
            .max()
            .unwrap_or(room.created_at);

        ThreadSummary {
            id: room_to_api(room.id),
            handle: format!("thread-{}", room.id.get()),
            title: room.name.clone(),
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
            last_message: None,
            last_at: stats.last_at.map(timestamp_to_api),
            created_at: timestamp_to_api(room.created_at),
            updated_at: timestamp_to_api(updated_at),
            work: None,
            execution,
            work_item: None,
        }
    }

    /// Lists unified Core bounded Threads filtered by Space, Channel, status, activity, archive
    /// state, and text.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::Refused`] for invalid filters,
    /// [`CanonicalThreadError::Forbidden`] on Space/Channel mismatch, or database errors.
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
                let stats = stats_map.get(&room.id).copied().unwrap_or_default();
                self.build_summary(&ctx, room, &rooms_by_id, stats, None)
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
        Ok(ThreadListResponse {
            threads: rows,
            total,
        })
    }

    /// Opens a pure Core bounded Thread anchored to a Channel/Space (or message/parent thread),
    /// optionally applying target/compute overrides and dispatching an opening message.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::Refused`] for invalid inputs/family rooms,
    /// [`CanonicalThreadError::Forbidden`] on Space or agent isolation violations, or
    /// [`CanonicalThreadError::NotFound`] for missing anchor/channel/parent.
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
        let parent_room_for_thread = match req.parent_thread_id {
            Some(parent_room_api) => {
                let parent_room = self
                    .app
                    .rooms()
                    .store()
                    .get(room_from_api(parent_room_api))
                    .await?
                    .ok_or(CanonicalThreadError::NotFound)?;
                Self::check_view_access(&ctx, parent_room.id, caller_scope)?;
                parent_room.id
            }
            None => channel_row.id,
        };
        let override_mode = parse_runtime_mode_opt(req.mode.as_deref())?;
        let assignee = Self::resolve_create_assignee(&req)?;
        let thread_room = self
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

        self.apply_optional_target(thread_room.id, req.target.as_ref())
            .await?;
        self.apply_create_compute_override(thread_room.id, &req, override_mode)
            .await?;
        self.dispatch_initial_thread_action(
            thread_room.id,
            req.initial_message,
            req.files,
            caller_scope,
        )
        .await?;
        self.app.rooms().notify_created(thread_room.id).await;
        self.app.state_versioner().bump_global();
        self.app
            .sync()
            .publish_room(thread_room.id, Some(channel_space), false)
            .await;
        Box::pin(self.app.sync().publish_thread(thread_room.id, false)).await;
        Box::pin(self.detail(&thread_room.id.get().to_string(), caller_scope)).await
    }

    fn resolve_create_assignee(
        req: &CreateThreadRequest,
    ) -> Result<ThreadAssignee, CanonicalThreadError> {
        let owner = req
            .owner
            .as_deref()
            .and_then(Owner::parse)
            .unwrap_or(Owner::Assistant);
        if let Some(raw_agent) = req
            .agent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let agent_id = AgentId::parse(raw_agent).map_err(|_| {
                CanonicalThreadError::Refused(format!("invalid agent id '{raw_agent}'"))
            })?;
            Ok(ThreadAssignee::Agent(agent_id))
        } else if owner == Owner::Person {
            Ok(ThreadAssignee::Human)
        } else {
            Ok(ThreadAssignee::Agent(AgentId::MAIN))
        }
    }

    async fn apply_optional_target(
        &self,
        room_id: RoomId,
        target: Option<&opensecond_api::room_target::RoomTarget>,
    ) -> Result<(), CanonicalThreadError> {
        let Some(target) = target else {
            return Ok(());
        };
        self.app
            .room_targets()
            .change(
                room_id,
                RoomTargetChange {
                    target: Some(target.clone()),
                    server_once: false,
                },
            )
            .await
            .map_err(|error| CanonicalThreadError::Refused(error.to_string()))?;
        Ok(())
    }

    async fn dispatch_branch_brief(
        &self,
        room_id: RoomId,
        brief: Option<&str>,
        start: bool,
        now: Timestamp,
    ) -> Result<(), CanonicalThreadError> {
        let Some(brief) = brief.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        if start {
            let _ = self
                .app
                .talk()
                .talk_with_files_quotes_and_client_id(
                    room_id,
                    brief.to_owned(),
                    Vec::new(),
                    Vec::new(),
                    None,
                    None,
                )
                .await?;
        } else {
            let _ = self
                .app
                .messages()
                .append(
                    NewMessage {
                        room: room_id,
                        author: Author::Event,
                        text: brief.to_owned(),
                        reply_to: None,
                    },
                    now,
                )
                .await?;
        }
        Ok(())
    }

    /// Branches `message_id` into a pure Core bounded Thread anchored to that message.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`] when `message_id` does not exist,
    /// [`CanonicalThreadError::Refused`] for invalid inputs or tree refusals, or
    /// [`CanonicalThreadError::Database`].
    pub async fn branch_message(
        &self,
        message_id: MessageId,
        req: BranchTaskRequest,
    ) -> Result<BranchTaskReply, CanonicalThreadError> {
        let Some(anchor_msg) = self.app.messages().get(message_id).await? else {
            return Err(CanonicalThreadError::NotFound);
        };
        let parent_id = anchor_msg.room;
        let title = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                anchor_msg
                    .text
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .map(|l| preview(l, ANCHOR_PREVIEW_CHARS))
            })
            .unwrap_or_else(|| "Thread".to_owned());

        let now = self.now();
        let room = self
            .app
            .rooms()
            .store()
            .create_bounded_thread(
                NewBoundedThread {
                    parent: parent_id,
                    anchor: Some(message_id),
                    name: title.clone(),
                    assignee: ThreadAssignee::Agent(AgentId::MAIN),
                    root_thread_id: None,
                },
                now,
            )
            .await?;

        self.apply_optional_target(room.id, req.target.as_ref())
            .await?;
        self.dispatch_branch_brief(room.id, req.brief.as_deref(), req.start, now)
            .await?;

        let space_id = self
            .app
            .rooms()
            .store()
            .space_of(room.id)
            .await
            .ok()
            .flatten();
        self.app.rooms().notify_created(room.id).await;
        self.app.state_versioner().bump_global();
        self.app.sync().publish_room(room.id, space_id, false).await;
        Box::pin(self.app.sync().publish_thread(room.id, false)).await;

        let task_api = opensecond_api::ids::TaskId::new(room.id.get());
        let key = format!("thread-{}", room.id.get());
        let thread = AnchorThread {
            room: room_to_api(room.id),
            task: task_api,
            key: key.clone(),
            title,
            status: TaskStatus::Todo,
            live: None,
            plan_done: None,
            plan_total: None,
            replies: 0,
            unread: 0,
            last_at: Some(timestamp_to_api(now)),
            thread_group: Some(ApiThreadGroup::Idle),
            surface: Some(ApiAttentionSurface::HomeDirect),
            status_summary: Some("Open".to_owned()),
            thread_status: Some(ApiThreadStatus::Active),
            execution_activity: Some(ApiExecutionActivity::Idle),
            phase: None,
        };
        Ok(BranchTaskReply {
            ok: true,
            task: task_api,
            key,
            room: room_to_api(room.id),
            parent: room_to_api(parent_id),
            anchor: message_to_api(message_id),
            thread,
        })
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
        initial_message: Option<String>,
        files: Vec<opensecond_api::chat::ChatFile>,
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
        }
        Ok(())
    }

    /// Reads canonical `ThreadDetail` for a Core bounded Thread reference (`<roomId>`,
    /// `thread-<id>`, `room:<id>`, or linked `session:<id>`).
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`], [`CanonicalThreadError::Forbidden`],
    /// [`CanonicalThreadError::Refused`], or [`CanonicalThreadError::Database`].
    #[expect(
        clippy::too_many_lines,
        reason = "loads target bounded thread, ancestors, visible children, messages, and approvals in parallel"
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
        let (
            children_res,
            ancestors_res,
            stars_res,
            sessions_res,
            approvals_res,
            live_screen_res,
            anchor_res,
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

        let (all_stats_res, thread_metas_res, can_report) = tokio::join!(
            self.app.rooms().store().thread_stats(&stats_room_ids),
            self.app.rooms().store().thread_metas(&stats_room_ids),
            self.app.state().ops_host().can_report_room(&room),
        );
        let mut all_stats = all_stats_res?;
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
        let mut summary = self.build_summary(&ctx, &room, &rooms_by_id, room_stats, anchor_preview);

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

        let sub_threads = child_rooms
            .iter()
            .map(|r| {
                let st = all_stats.get(&r.id).copied().unwrap_or_default();
                self.build_summary(&ctx, r, &rooms_by_id, st, None)
            })
            .collect();

        let anchor_message = anchor_msg.map(|msg| {
            let parent_id = room.parent.unwrap_or(RoomId::MAIN);
            let parent_name = rooms_by_id
                .get(&parent_id)
                .map_or_else(|| "Main".to_owned(), |r| r.name.clone());
            ThreadAnchor {
                id: message_to_api(msg.id),
                room: room_to_api(parent_id),
                room_name: parent_name,
                mine: msg.author == Author::User,
                author_agent_id: msg
                    .author_agent_id
                    .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
                text: msg.text,
                at: timestamp_to_api(msg.created_at),
                files: Vec::new(),
            }
        });

        let encoded = serde_json::to_value(CoreThreadDetailPayload {
            summary,
            messages,
            earlier,
            live,
            approvals,
            sub_threads,
            can_report,
            anchor_message,
        })
        .map_err(|e| CanonicalThreadError::Refused(e.to_string()))?;
        serde_json::from_value(encoded).map_err(|e| CanonicalThreadError::Refused(e.to_string()))
    }

    /// Updates a Core bounded Thread's title, canonical status, pin, or stop state.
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
            self.app
                .rooms()
                .rename_thread(room.id, raw_title)
                .await
                .map_err(map_room_manage_error)?;
        }
        if let Some(pinned) = req.pinned {
            self.app
                .scope_routes()
                .star(room.id, pinned)
                .await
                .map_err(|e| CanonicalThreadError::Refused(e.to_string()))?;
        }
        if let Some(status) = req.status.as_ref() {
            self.apply_thread_status_update(&room, status.as_str(), now)
                .await?;
        }
        if req.stop.unwrap_or(false)
            && let Err(error) = self.app.talk().interrupt(room.id).await
        {
            tracing::warn!(room = %room.id, %error, "could not interrupt thread room turn on stop");
        }
        let space_hint = ctx.snapshot.metas.get(&room.id).map(|m| m.space);
        self.app.state_versioner().bump_global();
        self.app
            .sync()
            .publish_room(room.id, space_hint, false)
            .await;
        Box::pin(self.app.sync().publish_thread(room.id, false)).await;
        Box::pin(self.detail(&room.id.get().to_string(), caller_scope)).await
    }

    async fn apply_thread_status_update(
        &self,
        room: &Room,
        status: &str,
        now: Timestamp,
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
        self.app
            .rooms()
            .set_archived_state(room.id, archived_at)
            .await
            .map_err(map_room_manage_error)?;
        match status {
            "archived" => {
                if let Err(error) = self.app.talk().interrupt(room.id).await {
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
            }
            "parked" | "active" => {
                self.app
                    .rooms()
                    .store()
                    .set_settled_at(room.id, None, now)
                    .await?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Sends a message to any unified Thread, routing to a standalone runner session or Core room
    /// turn seamlessly.
    ///
    /// # Errors
    ///
    /// [`CanonicalThreadError::NotFound`], [`CanonicalThreadError::Forbidden`],
    /// [`CanonicalThreadError::Refused`], or [`CanonicalThreadError::Database`].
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
                let mode = req.send_now.then_some(BusySendMode::Interrupt);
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
                let (message_id, delivery, queued, started) = match said {
                    Said::Posted(msg) => (
                        Some(message_to_api(msg.id)),
                        "room_turn".to_owned(),
                        false,
                        true,
                    ),
                    Said::Duplicate(msg) => (
                        Some(message_to_api(msg.id)),
                        "room_turn".to_owned(),
                        false,
                        false,
                    ),
                    Said::Queued(_) => (None, "queued".to_owned(), true, false),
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
                    session_id: None,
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
        let (interrupted, delivered) = if let Some(msg_id) = req.message_id {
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
        self.app.state_versioner().bump_global();
        Box::pin(self.app.sync().publish_thread(room.id, false)).await;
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
    ) -> Result<ThreadAssignee, CanonicalThreadError> {
        use opensecond_api::canonical_threads::ThreadAssigneeKind;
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
        target_assignee: &ThreadAssignee,
        note: &str,
    ) {
        let label = target_assignee.agent_id().map_or("human", AgentId::as_str);
        if let Err(error) = self
            .app
            .messages()
            .append(
                NewMessage {
                    room: room_id,
                    author: Author::User,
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
        self.app.state_versioner().bump_global();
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

fn summary_assignee(
    ctx: &ProjectionContext,
    room: &Room,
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
                    ThreadAssignee::Human => {
                        opensecond_api::canonical_threads::ThreadAssigneeKind::Human
                    }
                    ThreadAssignee::Agent(_) => {
                        opensecond_api::canonical_threads::ThreadAssigneeKind::Agent
                    }
                };
                let aid = meta
                    .assignee
                    .agent_id()
                    .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str()));
                (Some(kind), aid, Some(meta.fence_token))
            });
    let agent_id = assignee_agent_id.as_ref().map(|id| id.as_str().to_owned());
    (assignee_kind, assignee_agent_id, fence_token, agent_id)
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
            "{} {} {}",
            summary.title, summary.handle, summary.status_summary,
        )
        .to_ascii_lowercase();
        if !search_words.iter().all(|w| haystack.contains(w)) {
            return false;
        }
    }
    true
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
    session: Option<&RunnerSession>,
    room_doing: Option<&str>,
    live_screen: Option<&str>,
) -> Option<ThreadExecutionLease> {
    if session.is_none() && room_doing.is_none() && live_screen.is_none() {
        return None;
    }
    let session_id = session.map(|s| s.id.clone());
    let policy = session.map(|s| {
        if s.direct {
            ApiExecutionPolicy::Direct
        } else {
            ApiExecutionPolicy::Coding
        }
    });
    let machine = session.map(|s| s.machine.clone());
    let place = session.map(|s| s.place.clone()).filter(|p| !p.is_empty());
    let doing = room_doing
        .map(str::to_owned)
        .or_else(|| session.and_then(|s| s.doing.clone()));
    let since = session.and_then(|s| s.since.clone());

    Some(ThreadExecutionLease {
        session_id,
        policy,
        machine,
        place,
        worker: false,
        doing,
        runner: None,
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
