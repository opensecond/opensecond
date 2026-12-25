//! Space `# issues` tracker service: idempotent per-Space `# issues` channel creation,
//! duplicate detection across open tasks, message-to-issue tracking, duplicate resolution, and
//! fast structured responses inside `# issues`.
//!
//! Zero second store: every issue is a regular `thread_work` / `tasks` row with its existing
//! backing Thread room, assignee, status, and decision prompt.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_api::chat::MessageBlock;
use opensecond_api::issues::{
    CheckDuplicateRequest, CheckDuplicateResponse, DuplicateIssueMatch, DuplicateResolutionAction,
    EnsureIssuesChannelResponse, IssueCardBlock, IssueDuplicateBlock, IssueListBlock,
    IssueListItem, ResolveDuplicateRequest, TrackIssueReply, TrackIssueRequest,
};
use opensecond_api::task_thread::BranchTaskRequest;
use opensecond_api::tasks::{Decision, TaskStatus};
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::issues::{
    DuplicateCandidate, ISSUES_CHANNEL_ICON_COLOR, ISSUES_CHANNEL_ICON_SHAPE, ISSUES_CHANNEL_NAME,
    IssuesIntent, classify_issues_message, find_duplicates, is_issues_channel_name,
};
use opensecond_core::message::Message;
use opensecond_core::room_notifications::{RoomNotificationIcon, RoomNotificationPrefs};
use opensecond_core::scope::{AgentMode, ScopeLifetime, Visibility};
use opensecond_core::task::{Owner, Status, Task, TaskId, ThreadAssignee, Who};
use opensecond_core::{Clock, MessageId, RoomId, SpaceId};
use opensecond_db::{
    AgentStore, DbError, MessageBlockStore, MessageStore, NewTask, NewTaskThread,
    RoomNotificationStore, RoomStore, ScopeStore, ScopeStoreError, TaskStore, TaskStoreError,
};
use std::sync::Arc;

use crate::convert::{message_to_api, room_to_api, task_to_api};
use crate::services::rooms::RoomsService;
use crate::services::state_version::StateVersioner;
use crate::services::talk::TalkService;
use crate::services::task_threads::{TaskThreadError, TaskThreadService};
use crate::services::tasks::{TaskError, TaskService};

const ISSUES_GROUP_BRIEF: &str = "Shared issue tracker for this Space. Ask what is open, what needs you, what shipped, or report something to track as an issue.";

/// Errors returned by [`IssuesService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum IssuesError {
    /// Referenced task, message, room, or duplicate prompt was not found.
    #[error("not found")]
    NotFound,
    /// Input or rule refusal.
    #[error("{0}")]
    Refused(String),
    /// Database error.
    #[error("database error")]
    Database(#[from] DbError),
}

impl From<ScopeStoreError> for IssuesError {
    fn from(error: ScopeStoreError) -> Self {
        match error {
            ScopeStoreError::NotFound(_) => Self::NotFound,
            ScopeStoreError::Db(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<TaskStoreError> for IssuesError {
    fn from(error: TaskStoreError) -> Self {
        match error {
            TaskStoreError::Db(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<TaskError> for IssuesError {
    fn from(error: TaskError) -> Self {
        match error {
            TaskError::Db(db) => Self::Database(db),
            TaskError::Refused(why) => Self::Refused(why),
        }
    }
}

impl From<TaskThreadError> for IssuesError {
    fn from(error: TaskThreadError) -> Self {
        match error {
            TaskThreadError::NotFound => Self::NotFound,
            TaskThreadError::Database(db) => Self::Database(db),
            TaskThreadError::Refused(why) => Self::Refused(why),
        }
    }
}

/// Dependencies for [`IssuesService`].
#[derive(Clone, Debug)]
pub struct IssuesParts {
    /// SQLite task store.
    pub tasks_store: TaskStore,
    /// Task service for notes/actions.
    pub tasks: TaskService,
    /// Task thread service for branching messages into anchored threads.
    pub task_threads: TaskThreadService,
    /// Room store.
    pub rooms_store: RoomStore,
    /// Room service for SSE room-list notifications.
    pub rooms: RoomsService,
    /// Scope store for per-Space `# issues` channel creation.
    pub scopes: ScopeStore,
    /// Agent store for resolving names and routing reports.
    pub agents: AgentStore,
    /// Message store for loading source messages.
    pub messages: MessageStore,
    /// Message block store for duplicate-check block updates.
    pub blocks: MessageBlockStore,
    /// Room notification store for setting the default concentric sky emblem.
    pub room_notifications: RoomNotificationStore,
    /// Talk service for emitting structured assistant replies with blocks.
    pub talk: TalkService,
    /// Global state versioner for cache invalidation.
    pub versioner: StateVersioner,
    /// Server clock.
    pub clock: Arc<dyn Clock>,
}

/// Coordinates the Space `# issues` channel, duplicate detection, and issue tracking over the
/// existing `tasks` / `thread_work` store.
#[derive(Clone, Debug)]
pub struct IssuesService {
    inner: Arc<IssuesParts>,
}

impl IssuesService {
    /// Creates a new [`IssuesService`].
    #[must_use]
    pub fn new(parts: IssuesParts) -> Self {
        Self {
            inner: Arc::new(parts),
        }
    }

    fn now(&self) -> jiff::Timestamp {
        self.inner.clock.now()
    }

    /// Returns `true` when `room` is an active ongoing `# issues` channel.
    ///
    /// # Errors
    ///
    /// [`IssuesError::Database`] on storage failures.
    pub async fn is_issues_room(&self, room: RoomId) -> Result<bool, IssuesError> {
        let Some(row) = self.inner.rooms_store.get(room).await? else {
            return Ok(false);
        };
        let meta = self.inner.scopes.meta(room).await?;
        Ok(row.task.is_none()
            && meta.is_none_or(|m| m.lifetime != ScopeLifetime::Direct)
            && is_issues_channel_name(&row.name))
    }

    /// Ensures the target Space has an active `# issues` channel with its default concentric sky
    /// emblem and brief. Idempotent and safe across multiple Spaces.
    ///
    /// # Errors
    ///
    /// [`IssuesError::Refused`] if the Space does not exist, or [`IssuesError::Database`].
    pub async fn ensure_channel(
        &self,
        space_id: Option<i64>,
    ) -> Result<EnsureIssuesChannelResponse, IssuesError> {
        let space = SpaceId::new(space_id.unwrap_or(SpaceId::PERSONAL.get()));
        let now = self.now();
        let all_agents = self.inner.agents.list().await?;
        let mut roster: Vec<(AgentId, AgentMode)> = vec![(AgentId::MAIN, AgentMode::Active)];
        for agent in &all_agents {
            if !agent.id.is_main() && agent.enabled && agent.home_space == space {
                roster.push((agent.id.clone(), AgentMode::Mention));
            }
        }
        let (room, created) = self
            .inner
            .scopes
            .ensure_space_channel(
                ISSUES_CHANNEL_NAME,
                space,
                Visibility::Public,
                &roster,
                "owner",
                now,
            )
            .await?;
        if created {
            let prefs = RoomNotificationPrefs {
                icon: Some(RoomNotificationIcon::Geometry {
                    shape: ISSUES_CHANNEL_ICON_SHAPE.to_owned(),
                    color: Some(ISSUES_CHANNEL_ICON_COLOR.to_owned()),
                }),
                ..RoomNotificationPrefs::default()
            };
            drop(
                self.inner
                    .room_notifications
                    .upsert(room.id, &prefs, now)
                    .await,
            );
            drop(
                self.inner
                    .rooms_store
                    .set_group_brief(room.id, Some(ISSUES_GROUP_BRIEF), Some("owner"))
                    .await,
            );
            self.inner.rooms.notify_created(room.id).await;
            self.inner.versioner.bump_room_and_global(room.id);
        }
        Ok(EnsureIssuesChannelResponse {
            room: room_to_api(room.id),
            name: room.name,
            space_id: space.get(),
            created,
        })
    }

    /// Checks `req.text` against open non-finding issues in the optional Space scope.
    ///
    /// # Errors
    ///
    /// [`IssuesError::Refused`] for blank text, or [`IssuesError::Database`].
    pub async fn check_duplicate(
        &self,
        req: CheckDuplicateRequest,
    ) -> Result<CheckDuplicateResponse, IssuesError> {
        let trimmed = req.text.trim();
        if trimmed.is_empty() {
            return Err(IssuesError::Refused("text cannot be blank".to_owned()));
        }
        let exclude = req.exclude_task_id.map(opensecond_api::ids::TaskId::get);
        let open_tasks: Vec<Task> = self
            .inner
            .tasks_store
            .open()
            .await?
            .into_iter()
            .filter(|t| !t.finding)
            .filter(|t| exclude != Some(t.id.get()))
            .filter(|t| {
                req.space_id.is_none_or(|sid| {
                    t.space
                        .map_or(sid == SpaceId::PERSONAL.get(), |s| s.get() == sid)
                })
            })
            .collect();
        let candidates: Vec<DuplicateCandidate<'_>> = open_tasks
            .iter()
            .map(|t| DuplicateCandidate {
                id: t.id.get(),
                title: t.title.as_str(),
                body: t.body.as_deref(),
            })
            .collect();
        let scored = find_duplicates(trimmed, &candidates);
        if scored.is_empty() {
            return Ok(CheckDuplicateResponse {
                duplicates: Vec::new(),
            });
        }
        let by_id: BTreeMap<i64, &Task> = open_tasks.iter().map(|t| (t.id.get(), t)).collect();
        let task_ids: Vec<TaskId> = scored.iter().map(|s| TaskId::new(s.id)).collect();
        let matched_tasks: Vec<Task> = scored
            .iter()
            .filter_map(|s| by_id.get(&s.id).map(|t| (*t).clone()))
            .collect();
        let (thread_rooms, all_agents, running_ids) = tokio::try_join!(
            self.inner.rooms_store.of_tasks(&task_ids),
            self.inner.agents.list(),
            self.inner.tasks.live_running_task_ids(&matched_tasks),
        )?;
        let agent_names = agent_name_map(&all_agents);
        let duplicates = scored
            .into_iter()
            .filter_map(|s| {
                let task = by_id.get(&s.id)?;
                let assignee_id = task_assignee_id(task);
                let agent_name = assignee_id
                    .as_deref()
                    .and_then(|id| agent_names.get(id).cloned());
                Some(DuplicateIssueMatch {
                    id: task_to_api(task.id),
                    key: task.key(),
                    title: task.title.clone(),
                    status: TaskStatus::from(task.status.as_str()),
                    assignee_agent_id: assignee_id,
                    agent_name,
                    thread_room: thread_rooms.get(&task.id).map(|r| room_to_api(r.id)),
                    channel_id: task.room.map(room_to_api),
                    is_running: Some(running_ids.contains(&task.id)),
                    score_bps: s.score_bps,
                })
            })
            .collect();
        Ok(CheckDuplicateResponse { duplicates })
    }

    /// Tracks a chat message or plain text report as an issue (or merges it into an existing
    /// issue), performing duplicate detection unless `force_new` or `merge_into_task_id` is set.
    ///
    /// # Errors
    ///
    /// [`IssuesError::NotFound`] if the referenced message or merge target does not exist,
    /// [`IssuesError::Refused`] if neither text nor message is given, or [`IssuesError::Database`].
    #[expect(
        clippy::too_many_lines,
        reason = "single cohesive track flow covering merge, duplicate check, thread creation, and card emission"
    )]
    pub async fn track(&self, req: TrackIssueRequest) -> Result<TrackIssueReply, IssuesError> {
        let source_msg = match req.message_id {
            Some(mid) => Some(
                self.inner
                    .messages
                    .get(MessageId::new(mid.get()))
                    .await?
                    .ok_or(IssuesError::NotFound)?,
            ),
            None => None,
        };
        let source_room = match &source_msg {
            Some(msg) => self.inner.rooms_store.get(msg.room).await?,
            None => match req.channel_id {
                Some(cid) => self.inner.rooms_store.get(RoomId::new(cid.get())).await?,
                None => None,
            },
        };
        let text = req
            .text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| source_msg.as_ref().map(|m| m.text.trim()))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| IssuesError::Refused("text or messageId is required".to_owned()))?
            .to_owned();
        let source_meta = match &source_room {
            Some(r) => self.inner.scopes.meta(r.id).await?,
            None => None,
        };
        let space_id = req
            .space_id
            .or_else(|| source_meta.as_ref().map(|m| m.space.get()))
            .unwrap_or(SpaceId::PERSONAL.get());
        let ensured = self.ensure_channel(Some(space_id)).await?;
        let issues_room = RoomId::new(ensured.room.get());
        let all_agents = self.inner.agents.list().await?;
        let agent_names = agent_name_map(&all_agents);

        if let Some(merge_id) = req.merge_into_task_id {
            let tid = TaskId::new(merge_id.get());
            let task = self
                .inner
                .tasks_store
                .get(tid)
                .await?
                .ok_or(IssuesError::NotFound)?;
            let note = match source_room.as_ref() {
                Some(room) => format!("Also reported in #{}: {text}", room.name),
                None => format!("Also reported: {text}"),
            };
            self.inner
                .tasks
                .note(tid, Who::Person, &note, false)
                .await?;
            let thread_rooms = self.inner.rooms_store.of_tasks(&[tid]).await?;
            let thread_room = thread_rooms.get(&tid).map(|r| room_to_api(r.id));
            let running_ids = self
                .inner
                .tasks
                .live_running_task_ids(std::slice::from_ref(&task))
                .await?;
            let card = build_issue_card(&task, &agent_names, thread_room, &running_ids);
            self.inner
                .talk
                .emit_assistant_message_with_blocks(
                    issues_room,
                    &AgentId::MAIN,
                    format!("Added your note to {}.", task.key()),
                    vec![MessageBlock::IssueCard(Box::new(card))],
                )
                .await
                .map_err(|e| IssuesError::Refused(e.to_string()))?;
            self.inner.versioner.bump_room_and_global(issues_room);
            return Ok(TrackIssueReply {
                ok: true,
                merged: true,
                duplicate_found: false,
                duplicate: None,
                task: Some(task_to_api(tid)),
                key: Some(task.key()),
                room: thread_room,
                issues_room: Some(ensured.room),
            });
        }

        if !req.force_new {
            let dup = self
                .check_duplicate(CheckDuplicateRequest {
                    text: text.clone(),
                    space_id: Some(space_id),
                    exclude_task_id: None,
                })
                .await?;
            if let Some(top) = dup.duplicates.into_iter().next() {
                return Ok(TrackIssueReply {
                    ok: true,
                    merged: false,
                    duplicate_found: true,
                    duplicate: Some(top),
                    task: None,
                    key: None,
                    room: None,
                    issues_room: Some(ensured.room),
                });
            }
        }

        let title = derive_issue_title(&text);
        let chosen_agent = resolve_assignee_agent(
            req.assignee_agent_id.as_deref(),
            source_room.as_ref().map(|r| r.id),
            &text,
            &all_agents,
            SpaceId::new(space_id),
        );
        let (task, thread_room_id) = if let Some(msg) = source_msg.as_ref() {
            let reply = self
                .inner
                .task_threads
                .branch_message(
                    msg.id,
                    BranchTaskRequest {
                        title: Some(title.clone()),
                        brief: Some(text.clone()),
                        start: req.start.unwrap_or(false),
                        model: None,
                        target: None,
                    },
                )
                .await?;
            let tid = TaskId::new(reply.task.get());
            let tr = RoomId::new(reply.room.get());
            drop(
                self.inner
                    .tasks_store
                    .assign_thread(tr, &ThreadAssignee::Agent(chosen_agent.clone()), self.now())
                    .await?,
            );
            let task = self
                .inner
                .tasks_store
                .get(tid)
                .await?
                .ok_or(IssuesError::NotFound)?;
            (task, Some(tr))
        } else {
            let host_room = req
                .channel_id
                .map_or(issues_room, |cid| RoomId::new(cid.get()));
            let (created_task, maybe_thread) = self
                .inner
                .tasks_store
                .create_with_thread(
                    NewTask {
                        title: title.clone(),
                        owner: Some(Owner::Assistant),
                        body: Some(text.clone()),
                        room: Some(host_room),
                        space: Some(SpaceId::new(space_id)),
                        thread: Some(NewTaskThread {
                            parent: host_room,
                            anchor: None,
                            name: None,
                        }),
                        ..NewTask::default()
                    },
                    Who::Person,
                    self.now(),
                )
                .await?;
            let tr = maybe_thread.map(|r| r.id);
            if let Some(room_id) = tr {
                drop(
                    self.inner
                        .tasks_store
                        .assign_thread(
                            room_id,
                            &ThreadAssignee::Agent(chosen_agent.clone()),
                            self.now(),
                        )
                        .await?,
                );
            }
            let task = self
                .inner
                .tasks_store
                .get(created_task.id)
                .await?
                .unwrap_or(created_task);
            (task, tr)
        };

        let thread_room_api = thread_room_id.map(room_to_api);
        let running_ids = self
            .inner
            .tasks
            .live_running_task_ids(std::slice::from_ref(&task))
            .await?;
        let card = build_issue_card(&task, &agent_names, thread_room_api, &running_ids);
        let owner_word = agent_names
            .get(chosen_agent.as_str())
            .map_or("I am", String::as_str);
        let reply_text = if chosen_agent.is_main() {
            format!("Logged as {}. I am on it.", task.key())
        } else {
            format!("Logged as {}. {owner_word} is on it.", task.key())
        };
        self.inner
            .talk
            .emit_assistant_message_with_blocks(
                issues_room,
                &AgentId::MAIN,
                reply_text,
                vec![MessageBlock::IssueCard(Box::new(card.clone()))],
            )
            .await
            .map_err(|e| IssuesError::Refused(e.to_string()))?;

        if let Some(src_room) = source_room.as_ref()
            && src_room.id != issues_room
        {
            self.inner
                .talk
                .emit_assistant_message_with_blocks(
                    src_room.id,
                    &AgentId::MAIN,
                    format!("Tracked as {} in # issues.", task.key()),
                    vec![MessageBlock::IssueCard(Box::new(card))],
                )
                .await
                .map_err(|e| IssuesError::Refused(e.to_string()))?;
            self.inner.versioner.bump_room_and_global(src_room.id);
        }
        self.inner.versioner.bump_room_and_global(issues_room);

        Ok(TrackIssueReply {
            ok: true,
            merged: false,
            duplicate_found: false,
            duplicate: None,
            task: Some(task_to_api(task.id)),
            key: Some(task.key()),
            room: thread_room_api,
            issues_room: Some(ensured.room),
        })
    }

    /// Resolves an inline `issue_duplicate` prompt (`Same thing` -> merge, `It is new` -> create).
    /// Idempotent when the prompt has already been resolved.
    ///
    /// # Errors
    ///
    /// [`IssuesError::NotFound`] if the message or its duplicate block is missing, or
    /// [`IssuesError::Database`].
    pub async fn resolve_duplicate(
        &self,
        req: ResolveDuplicateRequest,
    ) -> Result<TrackIssueReply, IssuesError> {
        let mid = MessageId::new(req.message_id.get());
        let Some(msg) = self.inner.messages.get(mid).await? else {
            return Err(IssuesError::NotFound);
        };
        let blocks_map = self.inner.blocks.of_messages(&[mid]).await?;
        let Some(stored) = blocks_map
            .get(&mid)
            .and_then(|list| list.iter().find(|b| b.kind == "issue_duplicate"))
        else {
            return Err(IssuesError::NotFound);
        };
        let mut payload: IssueDuplicateBlock = serde_json::from_str(&stored.payload_json)
            .map_err(|e| IssuesError::Refused(format!("corrupt duplicate block: {e}")))?;

        if let Some(resolved) = payload.resolved_action.as_deref() {
            return Ok(TrackIssueReply {
                ok: true,
                merged: resolved == "merged",
                duplicate_found: false,
                duplicate: None,
                task: payload.created_task_id.or(Some(payload.existing_task_id)),
                key: payload
                    .created_key
                    .clone()
                    .or_else(|| Some(payload.existing_key.clone())),
                room: payload.existing_thread_room,
                issues_room: Some(room_to_api(msg.room)),
            });
        }

        let meta = self.inner.scopes.meta(msg.room).await?;
        let space_id = meta.map(|m| m.space.get());
        let reply = match req.action {
            DuplicateResolutionAction::Merge => {
                let res = self
                    .track(TrackIssueRequest {
                        text: Some(payload.candidate_text.clone()),
                        message_id: payload.source_message_id,
                        space_id,
                        channel_id: payload.source_room_id,
                        assignee_agent_id: None,
                        merge_into_task_id: Some(payload.existing_task_id),
                        force_new: false,
                        start: Some(false),
                    })
                    .await?;
                payload.resolved_action = Some("merged".to_owned());
                res
            }
            DuplicateResolutionAction::CreateNew => {
                let res = self
                    .track(TrackIssueRequest {
                        text: Some(payload.candidate_text.clone()),
                        message_id: payload.source_message_id,
                        space_id,
                        channel_id: payload.source_room_id,
                        assignee_agent_id: None,
                        merge_into_task_id: None,
                        force_new: true,
                        start: Some(false),
                    })
                    .await?;
                payload.resolved_action = Some("created_new".to_owned());
                payload.created_task_id = res.task;
                payload.created_key.clone_from(&res.key);
                res
            }
        };
        if let Ok(updated_json) = serde_json::to_string(&payload) {
            let _ = self
                .inner
                .blocks
                .update_payload(mid, "issue_duplicate", &updated_json)
                .await?;
        }
        self.inner.versioner.bump_room_and_global(msg.room);
        Ok(reply)
    }

    /// Handles a user message sent directly inside `# issues`, emitting structured `IssueList`,
    /// `IssueCard`, or `IssueDuplicate` replies immediately without running a slow LLM turn.
    ///
    /// Returns `Ok(true)` if the message was inside `# issues` and handled.
    ///
    /// # Errors
    ///
    /// [`IssuesError::Database`] or [`IssuesError::Refused`] if persistence fails.
    #[expect(
        clippy::too_many_lines,
        reason = "single cohesive dispatch over all structured # issues intents"
    )]
    pub async fn handle_channel_message(
        &self,
        room: RoomId,
        said: &Message,
    ) -> Result<bool, IssuesError> {
        let Some(room_row) = self.inner.rooms_store.get(room).await? else {
            return Ok(false);
        };
        let meta = self.inner.scopes.meta(room).await?;
        if room_row.task.is_some()
            || meta
                .as_ref()
                .is_some_and(|m| m.lifetime == ScopeLifetime::Direct)
            || !is_issues_channel_name(&room_row.name)
        {
            return Ok(false);
        }
        let space_id = meta.map_or(SpaceId::PERSONAL, |m| m.space);
        let all_agents = self.inner.agents.list().await?;
        let agent_names = agent_name_map(&all_agents);
        let name_pairs: Vec<(String, String)> = all_agents
            .iter()
            .filter(|a| a.enabled && (a.id.is_main() || a.home_space == space_id))
            .map(|a| (a.id.as_str().to_owned(), a.name.clone()))
            .collect();
        let intent = classify_issues_message(&said.text, &name_pairs);
        let all_tasks: Vec<Task> = self
            .inner
            .tasks_store
            .listed(jiff::Timestamp::UNIX_EPOCH, self.now())
            .await?
            .into_iter()
            .filter(|t| !t.finding)
            .filter(|t| {
                t.space
                    .map_or(space_id == SpaceId::PERSONAL, |s| s == space_id)
            })
            .collect();
        let task_ids: Vec<TaskId> = all_tasks.iter().map(|t| t.id).collect();
        let (thread_rooms, running_ids) = tokio::try_join!(
            self.inner.rooms_store.of_tasks(&task_ids),
            self.inner.tasks.live_running_task_ids(&all_tasks),
        )?;

        match intent {
            IssuesIntent::LookupKey(raw_id) => {
                let tid = TaskId::new(raw_id);
                let found = match all_tasks.iter().find(|t| t.id == tid) {
                    Some(t) => Some(t.clone()),
                    None => self.inner.tasks_store.get(tid).await?,
                };
                if let Some(task) = found {
                    let tr = thread_rooms.get(&task.id).map(|r| room_to_api(r.id));
                    let lookup_running = if all_tasks.iter().any(|t| t.id == task.id) {
                        running_ids
                    } else {
                        self.inner
                            .tasks
                            .live_running_task_ids(std::slice::from_ref(&task))
                            .await?
                    };
                    let card = build_issue_card(&task, &agent_names, tr, &lookup_running);
                    self.emit(
                        room,
                        task.key(),
                        vec![MessageBlock::IssueCard(Box::new(card))],
                    )
                    .await?;
                } else {
                    self.emit(room, format!("I couldn't find T-{raw_id}."), Vec::new())
                        .await?;
                }
            }
            IssuesIntent::NeedsOwner => {
                let waiting: Vec<&Task> = all_tasks
                    .iter()
                    .filter(|t| t.status == Status::Waiting)
                    .collect();
                if waiting.is_empty() {
                    self.emit(room, "Nothing needs you right now.".to_owned(), Vec::new())
                        .await?;
                } else {
                    let text = if waiting.len() == 1 {
                        "One thing needs you.".to_owned()
                    } else {
                        format!("{} things need you.", waiting.len())
                    };
                    let blocks = waiting
                        .into_iter()
                        .map(|t| {
                            let tr = thread_rooms.get(&t.id).map(|r| room_to_api(r.id));
                            MessageBlock::IssueCard(Box::new(build_issue_card(
                                t,
                                &agent_names,
                                tr,
                                &running_ids,
                            )))
                        })
                        .collect();
                    self.emit(room, text, blocks).await?;
                }
            }
            IssuesIntent::ForAgent(agent_id) => {
                let open_for: Vec<&Task> = all_tasks
                    .iter()
                    .filter(|t| {
                        !matches!(t.status, Status::Done | Status::Canceled)
                            && task_assignee_id(t).as_deref() == Some(agent_id.as_str())
                    })
                    .collect();
                let label = agent_names
                    .get(agent_id.as_str())
                    .map_or("They", String::as_str);
                if open_for.is_empty() {
                    self.emit(room, format!("Nothing open for {label}."), Vec::new())
                        .await?;
                } else {
                    let items =
                        build_list_items(&open_for, &agent_names, &thread_rooms, &running_ids);
                    self.emit(
                        room,
                        format!("{label} has {} open.", items.len()),
                        vec![MessageBlock::IssueList(Box::new(IssueListBlock {
                            title: Some(format!("{label} · open")),
                            items,
                        }))],
                    )
                    .await?;
                }
            }
            IssuesIntent::Shipped => {
                let done: Vec<&Task> = all_tasks
                    .iter()
                    .filter(|t| t.status == Status::Done)
                    .take(20)
                    .collect();
                if done.is_empty() {
                    self.emit(room, "Nothing shipped yet.".to_owned(), Vec::new())
                        .await?;
                } else {
                    let items = build_list_items(&done, &agent_names, &thread_rooms, &running_ids);
                    self.emit(
                        room,
                        format!("{} resolved.", items.len()),
                        vec![MessageBlock::IssueList(Box::new(IssueListBlock {
                            title: Some("Resolved".to_owned()),
                            items,
                        }))],
                    )
                    .await?;
                }
            }
            IssuesIntent::OpenList => {
                let mut open: Vec<&Task> = all_tasks
                    .iter()
                    .filter(|t| !matches!(t.status, Status::Done | Status::Canceled))
                    .collect();
                open.sort_by_key(|t| status_rank(t.status, running_ids.contains(&t.id)));
                if open.is_empty() {
                    self.emit(room, "No open issues right now.".to_owned(), Vec::new())
                        .await?;
                } else {
                    let needs = open.iter().filter(|t| t.status == Status::Waiting).count();
                    let items = build_list_items(&open, &agent_names, &thread_rooms, &running_ids);
                    let text = if needs > 0 {
                        format!(
                            "{} open, {needs} need{} you.",
                            items.len(),
                            if needs == 1 { "s" } else { "" }
                        )
                    } else {
                        format!("{} open, nothing needs you.", items.len())
                    };
                    self.emit(
                        room,
                        text,
                        vec![MessageBlock::IssueList(Box::new(IssueListBlock {
                            title: Some("Open issues".to_owned()),
                            items,
                        }))],
                    )
                    .await?;
                }
            }
            IssuesIntent::Greeting => {
                self.emit(
                    room,
                    "Any time. Tell me what is broken, or ask what is open.".to_owned(),
                    Vec::new(),
                )
                .await?;
            }
            IssuesIntent::Help => {
                self.emit(
                    room,
                    "I can tell you what is open, what needs you, and what shipped — or tell me what is broken to track it."
                        .to_owned(),
                    Vec::new(),
                )
                .await?;
            }
            IssuesIntent::Report(report_text) => {
                let tracked = self
                    .track(TrackIssueRequest {
                        text: Some(report_text.clone()),
                        message_id: None,
                        space_id: Some(space_id.get()),
                        channel_id: Some(room_to_api(room)),
                        assignee_agent_id: None,
                        merge_into_task_id: None,
                        force_new: false,
                        start: Some(false),
                    })
                    .await?;
                if tracked.duplicate_found
                    && let Some(dup) = tracked.duplicate
                {
                    let block = IssueDuplicateBlock {
                        candidate_text: report_text,
                        existing_task_id: dup.id,
                        existing_key: dup.key.clone(),
                        existing_title: dup.title.clone(),
                        existing_status: dup.status,
                        existing_assignee_agent_id: dup.assignee_agent_id,
                        existing_agent_name: dup.agent_name,
                        existing_thread_room: dup.thread_room,
                        source_room_id: Some(room_to_api(room)),
                        source_message_id: Some(message_to_api(said.id)),
                        resolved_action: None,
                        created_task_id: None,
                        created_key: None,
                    };
                    self.emit(
                        room,
                        format!("That sounds like {}. Same thing?", dup.key),
                        vec![MessageBlock::IssueDuplicate(Box::new(block))],
                    )
                    .await?;
                }
            }
        }
        Ok(true)
    }

    async fn emit(
        &self,
        room: RoomId,
        text: String,
        blocks: Vec<MessageBlock>,
    ) -> Result<(), IssuesError> {
        self.inner
            .talk
            .emit_assistant_message_with_blocks(room, &AgentId::MAIN, text, blocks)
            .await
            .map_err(|e| IssuesError::Refused(e.to_string()))?;
        self.inner.versioner.bump_room_and_global(room);
        Ok(())
    }
}

fn agent_name_map(agents: &[Agent]) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = agents
        .iter()
        .map(|a| (a.id.as_str().to_owned(), a.name.clone()))
        .collect();
    map.entry(AgentId::MAIN.as_str().to_owned())
        .or_insert_with(|| "Main".to_owned());
    map
}

fn task_assignee_id(task: &Task) -> Option<String> {
    task.assignee_agent_id
        .as_ref()
        .map(|id| id.as_str().to_owned())
        .or_else(|| (task.owner == Owner::Assistant).then(|| AgentId::MAIN.as_str().to_owned()))
}

fn status_rank(status: Status, is_running: bool) -> u8 {
    match status {
        Status::Waiting => 0,
        _ if is_running => 1,
        Status::Working => 2,
        Status::Todo => 3,
        Status::Done | Status::Canceled => 4,
    }
}

fn build_issue_card(
    task: &Task,
    agent_names: &BTreeMap<String, String>,
    thread_room: Option<opensecond_api::ids::RoomId>,
    running_ids: &BTreeSet<TaskId>,
) -> IssueCardBlock {
    let assignee_id = task_assignee_id(task);
    let agent_name = assignee_id
        .as_deref()
        .and_then(|id| agent_names.get(id).cloned());
    let decision = if task.status == Status::Waiting {
        task.decision
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Decision>(raw).ok())
    } else {
        None
    };
    IssueCardBlock {
        task_id: task_to_api(task.id),
        key: task.key(),
        title: task.title.clone(),
        body: task.body.clone(),
        status: TaskStatus::from(task.status.as_str()),
        assignee_agent_id: assignee_id,
        agent_name,
        thread_room,
        channel_id: task.room.map(room_to_api),
        is_running: Some(running_ids.contains(&task.id)),
        decision,
    }
}

fn build_list_items(
    tasks: &[&Task],
    agent_names: &BTreeMap<String, String>,
    thread_rooms: &BTreeMap<TaskId, opensecond_core::room::Room>,
    running_ids: &BTreeSet<TaskId>,
) -> Vec<IssueListItem> {
    tasks
        .iter()
        .map(|task| {
            let assignee_id = task_assignee_id(task);
            let agent_name = assignee_id
                .as_deref()
                .and_then(|id| agent_names.get(id).cloned());
            IssueListItem {
                task_id: task_to_api(task.id),
                key: task.key(),
                title: task.title.clone(),
                status: TaskStatus::from(task.status.as_str()),
                assignee_agent_id: assignee_id,
                agent_name,
                thread_room: thread_rooms.get(&task.id).map(|r| room_to_api(r.id)),
                channel_id: task.room.map(room_to_api),
                is_running: Some(running_ids.contains(&task.id)),
            }
        })
        .collect()
}

fn derive_issue_title(text: &str) -> String {
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = one_line.chars();
    let Some(first) = chars.next() else {
        return "Tracked issue".to_owned();
    };
    let mut capped = String::new();
    for ch in first.to_uppercase() {
        capped.push(ch);
    }
    let rest: String = chars.take(119).collect();
    capped.push_str(&rest);
    if one_line.chars().count() > 120 {
        capped.push('…');
    }
    capped
}

fn resolve_assignee_agent(
    explicit: Option<&str>,
    source_room: Option<RoomId>,
    text: &str,
    agents: &[Agent],
    space_id: SpaceId,
) -> AgentId {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty())
        && let Ok(parsed) = AgentId::parse(raw)
        && (parsed.is_main() || agents.iter().any(|a| a.id == parsed && a.enabled))
    {
        return parsed;
    }
    if let Some(src) = source_room
        && let Some(dm_agent) = agents
            .iter()
            .find(|a| a.enabled && a.dm_room_id == Some(src))
    {
        return dm_agent.id.clone();
    }
    let lower = text.to_lowercase();
    for agent in agents {
        if !agent.enabled || agent.id.is_main() || agent.home_space != space_id {
            continue;
        }
        let name_l = agent.name.to_lowercase();
        let role_l = agent.role.as_deref().unwrap_or("").to_lowercase();
        if (!name_l.is_empty() && lower.contains(&name_l))
            || (!role_l.is_empty() && lower.contains(&role_l))
        {
            return agent.id.clone();
        }
    }
    AgentId::MAIN
}
