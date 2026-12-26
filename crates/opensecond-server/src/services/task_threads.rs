//! Task threads, "Branch as task", "Track as task" session promotion, and thread composer
//! steering (ADR 0038 Phase 2).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use opensecond_api as api;
use opensecond_api::chat::{ChatFile, ChatMessage, DecisionCardState, MessageBlock};
use opensecond_api::live::TurnEndReason;
use opensecond_api::room_target::RoomTargetChange;
use opensecond_api::task_live::LiveState;
use opensecond_api::task_message::MessageTo;
use opensecond_api::task_thread::{
    AnchorThread, BranchTaskReply, BranchTaskRequest, ThreadAnchor, ThreadMeta, ThreadSteerReply,
    TrackSessionReply, TrackSessionRequest,
};
use opensecond_api::tasks::{Issue, TaskStatus};
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::message::{Author, HistoryQuery, NewMessage, ReplyQuote, preview};
use opensecond_core::room::Room;
use opensecond_core::task::{Owner, Task, TaskChange, TaskId, Who};
use opensecond_core::tree::{RoomTree, TreeRefusal};
use opensecond_core::{Clock, FileId, MessageId, RoomId};
use opensecond_db::{
    Database, DbError, FamilyStore, FileStore, MessageBlockStore, MessageStore, NewTask,
    NewTaskThread, RoomCardStore, RoomStore, SettingKey, SettingStore, TaskStore, TaskStoreError,
    ThreadStats, TrackedSessionTask,
};
use serde::{Deserialize, Serialize};

use crate::convert::{
    message_from_api, message_to_api, room_to_api, task_to_api, timestamp_to_api,
};
use crate::services::ember_model::{EmberModels, ModelChoice, ModelError};
use crate::services::live::LiveHub;
use crate::services::room_target::{RoomTargetError, RoomTargetService};
use crate::services::runner_api::RunnerError;
use crate::services::runners::{RunnerService, SessionError, SessionId};
use crate::services::tasks::{MessageFile, TaskError, TaskService};
use crate::services::uploads::{Attachment, chat_file};

/// Preview length for [`ThreadMeta::anchor_preview`] and [`title_from_message`].
const PREVIEW_CHARS: usize = 120;

/// Errors returned by [`TaskThreadService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TaskThreadError {
    /// The referenced message, room, task, or runner session does not exist.
    #[error("not found")]
    NotFound,
    /// The request violates a task, conversation-tree, model, or target rule.
    #[error("{0}")]
    Refused(String),
    /// Reading or writing SQLite failed.
    #[error("database error")]
    Database(#[from] DbError),
}

impl From<TaskStoreError> for TaskThreadError {
    fn from(error: TaskStoreError) -> Self {
        match error {
            TaskStoreError::Refused(refusal) => Self::Refused(refusal.to_string()),
            TaskStoreError::Tree(TreeRefusal::MissingParent(_) | TreeRefusal::MissingAnchor(_)) => {
                Self::NotFound
            }
            TaskStoreError::Tree(refusal) => Self::Refused(refusal.to_string()),
            TaskStoreError::Db(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<TaskError> for TaskThreadError {
    fn from(error: TaskError) -> Self {
        match error {
            TaskError::Refused(why) => Self::Refused(why),
            TaskError::Db(db) => Self::Database(db),
        }
    }
}

impl From<ModelError> for TaskThreadError {
    fn from(error: ModelError) -> Self {
        match error {
            ModelError::Database(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<RoomTargetError> for TaskThreadError {
    fn from(error: RoomTargetError) -> Self {
        match error {
            RoomTargetError::NotFound => Self::NotFound,
            RoomTargetError::Refused(why) => Self::Refused(why),
            RoomTargetError::Database(db) => Self::Database(db),
        }
    }
}

impl From<SessionError> for TaskThreadError {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::Runner(RunnerError::Unknown(_)) => Self::NotFound,
            SessionError::Refused(why) => Self::Refused(why),
            SessionError::Database(db) => Self::Database(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

/// Dependencies for [`TaskThreadService`].
#[derive(Clone, Debug)]
pub struct TaskThreadParts {
    /// SQLite stores.
    pub db: Database,
    /// Server clock.
    pub clock: Arc<dyn Clock>,
    /// Task service for steering, plans, and linked-session queries.
    pub tasks: TaskService,
    /// Runner sessions service for promoting/steering direct sessions.
    pub runners: RunnerService,
    /// Per-room / inherited model catalog and overrides.
    pub ember_models: EmberModels,
    /// Per-room / inherited execution target resolver.
    pub room_targets: RoomTargetService,
    /// Live hub for thread running state and clearing stopped turns.
    pub live: LiveHub,
    /// Family rooms (banned from branching).
    pub family: FamilyStore,
}

/// Coordinates Slack-style task threads across rooms, tasks, workers, and runner sessions.
#[derive(Clone, Debug)]
pub struct TaskThreadService {
    inner: Arc<Inner>,
}

/// Who answers a message in a Task Scope ([`TaskThreadService::route_for`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadRoute {
    /// Its linked runner session or its worker: [`TaskThreadService::steer`].
    Steer,
    /// The room's own turn pipeline on the Task's lane, like any Channel.
    Chat(TaskId),
}

/// A user message waiting in a task thread's durable queue behind an active turn (or held
/// unread across a plain Stop).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueuedThreadTurn {
    pub message_id: i64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ChatFile>,
    /// Preserved across plain Stop; re-delivered oldest-first on Send now or next reply/resume.
    #[serde(default)]
    pub held_after_stop: bool,
}

/// Result of attempting to deliver queued messages in a thread immediately (`Send now`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SendNowResult {
    /// Whether an active turn was interrupted to deliver waiting messages.
    pub interrupted: bool,
    /// Whether queued message delivery was triggered (`false` when already read).
    pub delivered: bool,
    /// Message ids actually removed from the durable queue and delivered.
    pub delivered_ids: Vec<MessageId>,
}

pub(crate) fn queued_key(room: RoomId) -> SettingKey<Vec<QueuedThreadTurn>> {
    SettingKey::named(format!("threadQueued:{room}"))
}

pub(crate) async fn clear_queued_setting_on_turn_started(
    settings: &SettingStore,
    room: RoomId,
    turn_id: Option<&str>,
    prompt: Option<&str>,
) -> Vec<MessageId> {
    let key = queued_key(room);
    let Ok(Some(mut entries)) = settings.get(&key).await else {
        return Vec::new();
    };
    if entries.is_empty() {
        return Vec::new();
    }
    let removed = if let Some(tid) = turn_id.map(str::trim).filter(|s| !s.is_empty())
        && let Some(pos) = entries
            .iter()
            .position(|e| e.turn_id.as_deref() == Some(tid))
    {
        Some(entries.remove(pos))
    } else if let Some(text) = prompt.map(str::trim).filter(|s| !s.is_empty())
        && let Some(pos) = entries.iter().position(|e| e.text.trim() == text)
    {
        Some(entries.remove(pos))
    } else {
        None
    };
    let Some(removed) = removed else {
        return Vec::new();
    };
    let write_res = if entries.is_empty() {
        settings.remove(&key).await.map(drop)
    } else {
        settings.set(&key, &entries).await
    };
    if let Err(error) = write_res {
        tracing::debug!(%room, %error, "failed updating queued thread entries on turn_started");
        return Vec::new();
    }
    vec![MessageId::new(removed.message_id)]
}

/// Records `sync_changes` message updates and broadcasts `chat_message` (`queued: false`) SSE
/// frames so SQLite mirrors and open thread views clear waiting rows immediately.
pub(crate) async fn notify_queued_cleared(
    db: &Database,
    live: &LiveHub,
    sync: Option<&crate::services::sync::SyncService>,
    clock: &dyn Clock,
    room: RoomId,
    cleared_ids: &[MessageId],
) {
    if cleared_ids.is_empty() {
        return;
    }
    let space_id = db.rooms().space_of(room).await.ok().flatten();
    let now = clock.now();
    let mut files_map = db
        .files()
        .of_messages(cleared_ids)
        .await
        .unwrap_or_default();
    let mut blocks_map = db
        .message_blocks()
        .of_messages(cleared_ids)
        .await
        .unwrap_or_default();
    let messages = db.messages();
    let sync_changes = db.sync_changes();
    for &msg_id in cleared_ids {
        let Some(stored) = messages.get(msg_id).await.ok().flatten() else {
            continue;
        };
        let seq = sync_changes
            .record(&opensecond_db::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Message,
                msg_id.get().to_string(),
                Some(room),
                space_id,
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ))
            .await
            .ok();
        let blocks = blocks_map
            .remove(&msg_id)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|item| MessageBlock::from_stored(&item.kind, &item.payload_json).ok())
            .collect();
        let files = files_map
            .remove(&msg_id)
            .unwrap_or_default()
            .iter()
            .map(chat_file)
            .collect();
        let mut chat_msg = crate::services::runners::chat_message_from_stored(&stored, now, blocks);
        chat_msg.files = files;
        chat_msg.queued = false;
        live.push_message_with_sync(
            room,
            None,
            chat_msg.clone(),
            seq,
            stored.client_id.clone(),
            stored.author_is_guest,
        );
        if let Some(sync_svc) = sync {
            sync_svc
                .publish_message(room, None, &stored, &chat_msg, None, None)
                .await;
        }
    }
    live.notify_room_changed(room);
}

#[derive(Debug)]
struct Inner {
    db: Database,
    sync: OnceLock<crate::services::sync::SyncService>,
    rooms: RoomStore,
    room_cards: RoomCardStore,
    messages: MessageStore,
    files: FileStore,
    blocks: MessageBlockStore,
    settings: SettingStore,
    tasks_store: TaskStore,
    clock: Arc<dyn Clock>,
    tasks: TaskService,
    runners: RunnerService,
    ember_models: EmberModels,
    room_targets: RoomTargetService,
    live: LiveHub,
    family: FamilyStore,
}

impl TaskThreadService {
    /// Creates a new [`TaskThreadService`] from `parts`.
    #[must_use]
    pub fn new(parts: TaskThreadParts) -> Self {
        Self {
            inner: Arc::new(Inner {
                db: parts.db.clone(),
                sync: OnceLock::new(),
                rooms: parts.db.rooms(),
                room_cards: parts.db.room_cards(),
                messages: parts.db.messages(),
                files: parts.db.files(),
                blocks: parts.db.message_blocks(),
                settings: parts.db.settings(),
                tasks_store: parts.db.tasks(),
                clock: parts.clock,
                tasks: parts.tasks,
                runners: parts.runners,
                ember_models: parts.ember_models,
                room_targets: parts.room_targets,
                live: parts.live,
                family: parts.family,
            }),
        }
    }

    /// Binds [`SyncService`](crate::services::sync::SyncService) so clearing queued messages
    /// publishes updated `chat_message` (`queued: false`) frames to home SSE v5 streams.
    pub fn use_sync(&self, sync: crate::services::sync::SyncService) {
        drop(self.inner.sync.set(sync));
    }

    async fn notify_queued_cleared(&self, room: RoomId, cleared_ids: &[MessageId]) {
        notify_queued_cleared(
            &self.inner.db,
            &self.inner.live,
            self.inner.sync.get(),
            self.inner.clock.as_ref(),
            room,
            cleared_ids,
        )
        .await;
    }

    pub(crate) async fn queued_entries(
        &self,
        room: RoomId,
    ) -> Result<Vec<QueuedThreadTurn>, DbError> {
        Ok(self
            .inner
            .settings
            .get(&queued_key(room))
            .await?
            .unwrap_or_default())
    }

    async fn set_queued_entries(
        &self,
        room: RoomId,
        entries: &[QueuedThreadTurn],
    ) -> Result<(), DbError> {
        let key = queued_key(room);
        if entries.is_empty() {
            self.inner.settings.remove(&key).await?;
        } else {
            self.inner.settings.set(&key, &entries.to_vec()).await?;
        }
        Ok(())
    }

    async fn append_queued_entry(
        &self,
        room: RoomId,
        entry: QueuedThreadTurn,
    ) -> Result<(), DbError> {
        let mut entries = self.queued_entries(room).await?;
        if !entries.iter().any(|e| e.message_id == entry.message_id) {
            entries.push(entry);
            self.set_queued_entries(room, &entries).await?;
        }
        Ok(())
    }

    pub(crate) async fn mark_queued_held_after_stop(&self, room: RoomId) -> Result<bool, DbError> {
        let mut entries = self.queued_entries(room).await?;
        if entries.is_empty() {
            return Ok(false);
        }
        for entry in &mut entries {
            entry.held_after_stop = true;
            entry.turn_id = None;
        }
        self.set_queued_entries(room, &entries).await?;
        Ok(true)
    }

    /// Marks any queued user messages inside `chat` for `room` with `queued = true`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading durable queue metadata fails.
    pub async fn apply_queued_flags(
        &self,
        room: RoomId,
        chat: &mut [ChatMessage],
    ) -> Result<(), DbError> {
        if chat.is_empty() {
            return Ok(());
        }
        let entries = self.queued_entries(room).await?;
        if entries.is_empty() {
            return Ok(());
        }
        let ids: BTreeSet<i64> = entries.into_iter().map(|e| e.message_id).collect();
        for msg in chat {
            if msg.mine && ids.contains(&msg.id.get()) {
                msg.queued = true;
            }
        }
        Ok(())
    }

    /// Loads the full original anchor message and its attachments for a thread.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn resolve_anchor_message(
        &self,
        anchor_id: MessageId,
        parent_id: RoomId,
        parent_name: &str,
    ) -> Result<Option<ThreadAnchor>, DbError> {
        let Some(anchor_msg) = self.inner.messages.get(anchor_id).await? else {
            return Ok(None);
        };
        if anchor_msg.room != parent_id {
            return Ok(None);
        }
        let files = self
            .inner
            .files
            .of_messages(&[anchor_id])
            .await?
            .remove(&anchor_id)
            .unwrap_or_default()
            .iter()
            .map(chat_file)
            .collect();
        Ok(Some(ThreadAnchor {
            id: message_to_api(anchor_msg.id),
            room: room_to_api(parent_id),
            room_name: parent_name.to_owned(),
            mine: anchor_msg.author == Author::User,
            author_agent_id: anchor_msg
                .author_agent_id
                .as_ref()
                .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
            text: anchor_msg.text,
            at: timestamp_to_api(anchor_msg.created_at),
            files,
        }))
    }

    async fn close_open_runner_question(&self, room: RoomId, answer_text: &str) {
        let trimmed = answer_text.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(page) = self
            .inner
            .messages
            .page(room, HistoryQuery::default())
            .await
        else {
            return;
        };
        let ids: Vec<MessageId> = page
            .iter()
            .filter(|m| m.author == Author::Assistant)
            .map(|m| m.id)
            .collect();
        if ids.is_empty() {
            return;
        }
        let Ok(mut blocks_map) = self.inner.blocks.of_messages(&ids).await else {
            return;
        };
        let now = self.now();
        let masked = mask_secrets(trimmed, &[], None);
        for msg_id in ids.into_iter().rev() {
            let Some(stored) = blocks_map.remove(&msg_id) else {
                continue;
            };
            let mut decoded = Vec::with_capacity(stored.len());
            let mut updated = false;
            for item in stored {
                match MessageBlock::from_stored(&item.kind, &item.payload_json) {
                    Ok(MessageBlock::Decision(mut card))
                        if card.session_id.is_some()
                            && !matches!(
                                card.state,
                                Some(DecisionCardState::Answered | DecisionCardState::Resolved)
                            ) =>
                    {
                        card.state = Some(DecisionCardState::Answered);
                        card.answered_choice = Some(masked.clone());
                        card.answered_at = Some(timestamp_to_api(now));
                        decoded.push(MessageBlock::Decision(card));
                        updated = true;
                    }
                    Ok(other) => decoded.push(other),
                    Err(error) => {
                        tracing::debug!(%error, %room, "skipped malformed block while closing question");
                    }
                }
            }
            if updated {
                if let Err(error) =
                    crate::services::message_blocks::keep(&self.inner.blocks, msg_id, &decoded, now)
                        .await
                {
                    tracing::warn!(%error, %room, "failed closing runner question card on typed reply");
                }
                return;
            }
        }
    }

    fn keep_live_transitioning(&self, room: RoomId) {
        if self.inner.live.now(room).is_some() {
            self.inner.live.update(room, |l| {
                l.doing = Some("Reading your message".to_owned());
            });
        } else {
            let turn = self.inner.live.begin_turn(
                room,
                timestamp_to_api(self.now()),
                Some("Reading your message".to_owned()),
            );
            tracing::debug!(%room, turn, "keeping thread live while delivering queued message");
        }
    }

    async fn flush_held_to_session(
        &self,
        room: RoomId,
        session_id: &SessionId,
    ) -> Result<(Vec<QueuedThreadTurn>, bool, Vec<MessageId>), TaskThreadError> {
        let entries = self.queued_entries(room).await?;
        let mut remaining = Vec::new();
        let mut started_any = false;
        let mut delivered_ids = Vec::new();
        for mut entry in entries {
            if entry.held_after_stop {
                let sent = self
                    .inner
                    .runners
                    .reply(session_id, &entry.text, &entry.files)
                    .await?;
                let queued = sent
                    .get("queued")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                if queued {
                    entry.session_id = Some(session_id.as_str().to_owned());
                    entry.turn_id = sent
                        .get("turn")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                    entry.held_after_stop = false;
                    remaining.push(entry);
                } else {
                    started_any = true;
                    delivered_ids.push(MessageId::new(entry.message_id));
                }
            } else {
                remaining.push(entry);
            }
        }
        self.set_queued_entries(room, &remaining).await?;
        Ok((remaining, started_any, delivered_ids))
    }

    /// Interrupts the current turn without discarding waiting messages and immediately delivers
    /// queued messages in oldest-first order. When `message_id` is supplied and no longer queued,
    /// performs no work and returns `delivered: false`.
    ///
    /// # Errors
    ///
    /// [`TaskThreadError`] on database, lookup, or runner failure.
    pub async fn send_now(
        &self,
        room: RoomId,
        message_id: Option<MessageId>,
    ) -> Result<SendNowResult, TaskThreadError> {
        let Some(row) = self.inner.rooms.get(room).await? else {
            return Err(TaskThreadError::NotFound);
        };
        let Some(task_id) = row.task else {
            return Ok(SendNowResult::default());
        };
        let entries = self.queued_entries(room).await?;
        if entries.is_empty() {
            return Ok(SendNowResult::default());
        }
        if let Some(target_id) = message_id
            && !entries.iter().any(|e| e.message_id == target_id.get())
        {
            return Ok(SendNowResult::default());
        }
        if let Some(session_id) = self.active_session_for_task(task_id).await? {
            let (mut remaining, started_any, mut delivered_ids) =
                self.flush_held_to_session(room, &session_id).await?;
            if remaining.is_empty() {
                if !delivered_ids.is_empty() {
                    self.notify_queued_cleared(room, &delivered_ids).await;
                }
                if started_any {
                    self.keep_live_transitioning(room);
                }
                return Ok(SendNowResult {
                    interrupted: false,
                    delivered: started_any,
                    delivered_ids,
                });
            }
            // Interrupt the active turn while preserving waiting turns on the runner.
            self.inner.runners.halt(&session_id, false).await?;
            let removed = remaining.remove(0);
            delivered_ids.push(MessageId::new(removed.message_id));
            self.set_queued_entries(room, &remaining).await?;
            self.notify_queued_cleared(room, &delivered_ids).await;
            self.keep_live_transitioning(room);
            return Ok(SendNowResult {
                interrupted: true,
                delivered: true,
                delivered_ids,
            });
        }
        // Worker without an active runner session: preserve queued instructions, stop active
        // worker, and resume immediately.
        let held_texts: Vec<String> = entries
            .iter()
            .filter(|e| e.held_after_stop && !e.text.trim().is_empty())
            .map(|e| e.text.trim().to_owned())
            .collect();
        if !held_texts.is_empty()
            && let Some(task_row) = self.inner.tasks_store.get(task_id).await?
            && task_row.next.as_deref().is_none_or(|n| n.trim().is_empty())
        {
            let combined = held_texts.join("\n\n");
            self.inner
                .tasks_store
                .queue_next(task_id, &combined, true, self.now())
                .await?;
        }
        let had_active_worker = self.inner.tasks_store.get(task_id).await?.is_some_and(|t| {
            t.worker.is_some() || t.status == opensecond_core::task::Status::Working
        });
        if had_active_worker && let Err(error) = self.inner.tasks.stop_worker(task_id).await {
            tracing::debug!(%error, task = task_id.get(), "stop_worker during send_now");
        }
        if let Err(error) = self.inner.tasks.workers().resume(task_id).await {
            tracing::info!(%error, task = task_id.get(), "worker resume during send_now deferred");
            return Ok(SendNowResult {
                interrupted: had_active_worker,
                delivered: false,
                delivered_ids: Vec::new(),
            });
        }
        let delivered_ids: Vec<MessageId> = entries
            .into_iter()
            .map(|e| MessageId::new(e.message_id))
            .collect();
        self.set_queued_entries(room, &[]).await?;
        self.notify_queued_cleared(room, &delivered_ids).await;
        self.keep_live_transitioning(room);
        Ok(SendNowResult {
            interrupted: had_active_worker,
            delivered: true,
            delivered_ids,
        })
    }

    fn now(&self) -> jiff::Timestamp {
        self.inner.clock.now()
    }

    /// Whether `room` exists and is a task thread room (`room.task.is_some()`).
    ///
    /// # Errors
    ///
    /// [`DbError`] when querying SQLite fails.
    pub async fn is_thread(&self, room: RoomId) -> Result<bool, DbError> {
        Ok(self
            .inner
            .rooms
            .get(room)
            .await?
            .is_some_and(|r| r.task.is_some()))
    }

    /// Who answers a message in the Task Scope `room`: the runner session linked to its task,
    /// its worker (an assistant task with a brief), or the room's own turn pipeline on the
    /// Task's lane (every other task); none when `room` is no task's Scope.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn route_for(&self, room: RoomId) -> Result<Option<ThreadRoute>, DbError> {
        let Some(row) = self.inner.rooms.get(room).await? else {
            return Ok(None);
        };
        let Some(task_id) = row.task else {
            return Ok(None);
        };
        if self.active_session_for_task(task_id).await?.is_some() {
            return Ok(Some(ThreadRoute::Steer));
        }
        let Some(task) = self.inner.tasks_store.get(task_id).await? else {
            return Ok(None);
        };
        let worked = task.owner == Owner::Assistant
            && !task.tracked
            && task.body.as_deref().is_some_and(|b| !b.trim().is_empty());
        Ok(Some(if worked {
            ThreadRoute::Steer
        } else {
            ThreadRoute::Chat(task_id)
        }))
    }

    /// Branches message `msg_id` into a new task and its anchored task thread room in one atomic
    /// `BEGIN IMMEDIATE` transaction, inheriting the parent room's model and execution target
    /// unless overridden, and starting its worker when requested.
    ///
    /// # Errors
    ///
    /// [`TaskThreadError::NotFound`] if the message or its room doesn't exist;
    /// [`TaskThreadError::Refused`] if the parent is a family room or overrides are invalid.
    pub async fn branch_message(
        &self,
        msg_id: MessageId,
        req: BranchTaskRequest,
    ) -> Result<BranchTaskReply, TaskThreadError> {
        let Some(anchor_msg) = self.inner.messages.get(msg_id).await? else {
            return Err(TaskThreadError::NotFound);
        };
        let Some(parent_room) = self.inner.rooms.get(anchor_msg.room).await? else {
            return Err(TaskThreadError::NotFound);
        };
        let all_rooms = self.inner.rooms.list().await?;
        let tree = RoomTree::from_rooms(&all_rooms);
        let root_id = tree.root_room(parent_room.id);
        if self.inner.family.person_of(parent_room.id).await?.is_some()
            || (root_id != parent_room.id && self.inner.family.person_of(root_id).await?.is_some())
        {
            return Err(TaskThreadError::Refused(
                "family rooms cannot branch task threads".to_owned(),
            ));
        }
        let title = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| title_from_message(&anchor_msg.text), str::to_owned);
        let parent_card = self.inner.room_cards.get(parent_room.id).await?;
        let brief = build_branch_brief(
            &parent_room.name,
            parent_card.as_ref().map(|c| c.body.as_str()),
            &anchor_msg.text,
            req.brief.as_deref(),
            &title,
        );
        let model_override = self.resolve_model_override(req.model.as_deref())?;
        let (task, maybe_thread) = self
            .inner
            .tasks_store
            .create_with_thread(
                NewTask {
                    title,
                    owner: Some(Owner::Assistant),
                    body: Some(brief),
                    pid: parent_room.project,
                    parent: parent_room.task,
                    thread: Some(NewTaskThread {
                        parent: parent_room.id,
                        anchor: Some(msg_id),
                        name: None,
                    }),
                    ..NewTask::default()
                },
                Who::Person,
                self.now(),
            )
            .await?;
        let Some(thread_room) = maybe_thread else {
            return Err(TaskThreadError::Refused(
                "thread room could not be created".to_owned(),
            ));
        };
        if let Some(choice) = model_override {
            let change = TaskChange {
                model: Some(Some(choice.model)),
                ..TaskChange::default()
            };
            self.inner
                .tasks_store
                .update(task.id, change, Who::Person, None, self.now())
                .await?;
        }
        if let Some(target) = req.target {
            self.inner
                .room_targets
                .change(
                    thread_room.id,
                    RoomTargetChange {
                        target: Some(target),
                        server_once: false,
                    },
                )
                .await?;
        }
        if req.start
            && let Err(error) = self.inner.tasks.start_worker(task.id).await
        {
            tracing::info!(%error, task = task.id.get(), "branched task runner dispatch deferred");
        }
        let thread = self.anchor_summary_for(&thread_room, &task).await?;
        Ok(BranchTaskReply {
            ok: true,
            task: task_to_api(task.id),
            key: task.key(),
            room: room_to_api(thread_room.id),
            parent: room_to_api(parent_room.id),
            anchor: message_to_api(msg_id),
            thread,
        })
    }

    fn resolve_model_override(
        &self,
        raw: Option<&str>,
    ) -> Result<Option<ModelChoice>, TaskThreadError> {
        let Some(name) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let Some(found) = self
            .inner
            .ember_models
            .options()
            .into_iter()
            .find(|opt| opt.model == name)
        else {
            return Err(TaskThreadError::Refused(format!("unknown model {name}")));
        };
        Ok(Some(ModelChoice {
            provider: found.provider,
            model: found.model,
            account: None,
        }))
    }

    /// Promotes an existing direct runner session into a tracked task and anchored thread room
    /// without restarting or altering the underlying runner session.
    ///
    /// # Errors
    ///
    /// [`TaskThreadError::NotFound`] if the runner session or target room does not exist;
    /// [`TaskThreadError::Refused`] if already tracked in a task thread or room is a family room.
    pub async fn track_session(
        &self,
        session_id: &SessionId,
        req: TrackSessionRequest,
    ) -> Result<TrackSessionReply, TaskThreadError> {
        let Some(coding_thread) = self.inner.runners.session(session_id.as_str()).await? else {
            return Err(TaskThreadError::NotFound);
        };
        let target_room = RoomId::new(req.room.get());
        let linked = self.inner.tasks.session_tasks(session_id.as_str()).await?;
        if !linked.is_empty() {
            let existing = self.inner.rooms.of_tasks(&linked).await?;
            if !existing.is_empty() {
                return Err(TaskThreadError::Refused(
                    "session is already tracked in a task thread".to_owned(),
                ));
            }
        }
        let place = self.inner.runners.place(&coding_thread.machine);
        let anchor_text = format!("Started from a session on {place}");
        let title = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                let t = coding_thread.title.trim();
                (!t.is_empty()).then(|| t.to_owned())
            })
            .or_else(|| {
                coding_thread
                    .ask
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(title_from_message)
            })
            .unwrap_or_else(|| format!("Session on {place}"));
        let created = self
            .inner
            .tasks_store
            .create_tracked_session_task(
                TrackedSessionTask {
                    room: target_room,
                    title,
                    anchor_text,
                    machine: coding_thread.machine,
                    session: session_id.as_str().to_owned(),
                    existing_task: linked.first().copied(),
                },
                self.now(),
            )
            .await?;
        let thread = self
            .anchor_summary_for(&created.room, &created.task)
            .await?;
        Ok(TrackSessionReply {
            ok: true,
            task: task_to_api(created.task.id),
            key: created.task.key(),
            room: room_to_api(created.room.id),
            parent: room_to_api(target_room),
            anchor: message_to_api(created.anchor),
            session: api::ids::SessionId::new(session_id.as_str()),
            thread,
        })
    }

    /// Sends a steering message from a task thread's composer straight to the task's worker or
    /// linked runner session while preserving supervisor tracking and `task_done`.
    ///
    /// # Errors
    ///
    /// [`TaskThreadError::NotFound`] if the room doesn't exist; [`TaskThreadError::Refused`] if
    /// the room is not a task thread, text/files are empty, or steering fails.
    pub async fn steer(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        quotes: Vec<ReplyQuote>,
    ) -> Result<ThreadSteerReply, TaskThreadError> {
        self.steer_with_client_id(room, text, files, quotes, None)
            .await
    }

    /// [`Self::steer`] with optional idempotent `client_id` deduplication.
    ///
    /// # Errors
    ///
    /// As [`Self::steer`].
    pub async fn steer_with_client_id(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        quotes: Vec<ReplyQuote>,
        client_id: Option<&str>,
    ) -> Result<ThreadSteerReply, TaskThreadError> {
        self.steer_with_options(room, text, files, quotes, client_id, false)
            .await
    }

    /// [`Self::steer_with_client_id`] with `send_now` support: when `send_now` is `true` and the
    /// active worker or runner session queues the message, interrupts the running turn without
    /// dropping waiting turns so the queued message runs next.
    ///
    /// # Errors
    ///
    /// As [`Self::steer`].
    #[expect(
        clippy::too_many_lines,
        reason = "deduplicates client_id, resolves quotes/files, persists message, and steers active session or worker"
    )]
    pub async fn steer_with_options(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        quotes: Vec<ReplyQuote>,
        client_id: Option<&str>,
        send_now: bool,
    ) -> Result<ThreadSteerReply, TaskThreadError> {
        let Some(room_row) = self.inner.rooms.get(room).await? else {
            return Err(TaskThreadError::NotFound);
        };
        let Some(task_id) = room_row.task else {
            return Err(TaskThreadError::Refused(
                "room is not a task thread".to_owned(),
            ));
        };
        let normalized_client_id = client_id.map(str::trim).filter(|s| !s.is_empty());
        if let Some(cid) = normalized_client_id
            && let Some(existing) = self.inner.messages.find_by_client_id(room, cid).await?
        {
            return Ok(ThreadSteerReply {
                ok: true,
                room: room_to_api(room),
                task: task_to_api(task_id),
                message: message_to_api(existing.id),
                to: MessageTo::Worker,
                session: None,
                queued: false,
            });
        }
        if text.trim().is_empty()
            && files.is_empty()
            && !crate::services::talk::any_comment(&quotes)
        {
            return Err(TaskThreadError::Refused("nothing to send".to_owned()));
        }
        let resolved_quotes =
            crate::services::talk::resolve_quotes(&self.inner.messages, quotes).await?;
        let persisted_quotes: Vec<ReplyQuote> = resolved_quotes
            .iter()
            .map(|(_, quote)| quote.clone())
            .collect();
        let file_ids: Vec<FileId> = files.iter().map(|f| f.file.id).collect();
        let (stored_msg, created) = self
            .inner
            .messages
            .append_with_files_quotes_and_client_id(
                NewMessage {
                    room,
                    author: Author::User,
                    text: text.clone(),
                    reply_to: persisted_quotes.first().map(|q| q.target),
                },
                &file_ids,
                &persisted_quotes,
                normalized_client_id,
                self.now(),
            )
            .await?;
        if !created {
            return Ok(ThreadSteerReply {
                ok: true,
                room: room_to_api(room),
                task: task_to_api(task_id),
                message: message_to_api(stored_msg.id),
                to: MessageTo::Worker,
                session: None,
                queued: false,
            });
        }
        if let Err(error) = self.inner.rooms.mark_seen(room, self.now()).await {
            tracing::warn!(%room, %error, "failed to advance seen_through on thread steer");
        }
        let forwarded = match resolved_quotes.as_slice() {
            [] => text.clone(),
            [(_, quote)] if quote.comment.is_none() => {
                match quote.excerpt.as_deref().map(str::trim) {
                    Some(excerpt) if !excerpt.is_empty() => {
                        format!("(quoting: \u{201c}{excerpt}\u{201d})\n\n{text}")
                    }
                    _ => text.clone(),
                }
            }
            many => format!("{}{text}", crate::services::talk::replying_to_quotes(many)),
        };
        self.close_open_runner_question(room, &text).await;
        if let Some(session_id) = self.active_session_for_task(task_id).await? {
            let (_, _, delivered_ids) = self.flush_held_to_session(room, &session_id).await?;
            if !delivered_ids.is_empty() {
                self.notify_queued_cleared(room, &delivered_ids).await;
            }
            return self
                .steer_active_session(
                    (room, task_id, stored_msg.id),
                    &session_id,
                    &text,
                    &forwarded,
                    &files,
                    send_now,
                )
                .await;
        }
        let msg_files: Vec<MessageFile> = files
            .iter()
            .map(|att| MessageFile {
                kind: Some(att.file.kind.as_str().to_owned()),
                path: Some(att.path.to_string_lossy().into_owned()),
            })
            .collect();
        let reply = self
            .inner
            .tasks
            .message(task_id, &forwarded, &msg_files)
            .await?;
        let mut queued = reply.queued.unwrap_or(false);
        if queued {
            let chat_files: Vec<ChatFile> = files
                .iter()
                .map(|att| ChatFile {
                    path: Some(att.path.to_string_lossy().into_owned()),
                    ..chat_file(&att.file)
                })
                .collect();
            self.append_queued_entry(
                room,
                QueuedThreadTurn {
                    message_id: stored_msg.id.get(),
                    text: forwarded.clone(),
                    session_id: None,
                    turn_id: None,
                    files: chat_files,
                    held_after_stop: false,
                },
            )
            .await?;
            if send_now {
                let res = self.send_now(room, Some(stored_msg.id)).await?;
                if res.delivered_ids.contains(&stored_msg.id) {
                    queued = false;
                }
            }
        } else if reply.to == MessageTo::Worker
            && reply.queued == Some(false)
            && let Err(error) = self.inner.tasks.workers().resume(task_id).await
        {
            tracing::info!(%error, task = task_id.get(), "thread steer immediate runner resume deferred");
        }
        Ok(ThreadSteerReply {
            ok: true,
            room: room_to_api(room),
            task: task_to_api(task_id),
            message: message_to_api(stored_msg.id),
            to: reply.to,
            session: reply.session,
            queued,
        })
    }

    async fn steer_active_session(
        &self,
        ids: (RoomId, TaskId, MessageId),
        session_id: &SessionId,
        text: &str,
        forwarded: &str,
        files: &[Attachment],
        send_now: bool,
    ) -> Result<ThreadSteerReply, TaskThreadError> {
        let (room, task_id, message_id) = ids;
        let chat_files: Vec<ChatFile> = files
            .iter()
            .map(|att| ChatFile {
                path: Some(att.path.to_string_lossy().into_owned()),
                ..chat_file(&att.file)
            })
            .collect();
        let sent = self
            .inner
            .runners
            .reply(session_id, forwarded, &chat_files)
            .await?;
        let mut queued = sent
            .get("queued")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let turn_id = sent
            .get("turn")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        if queued {
            self.append_queued_entry(
                room,
                QueuedThreadTurn {
                    message_id: message_id.get(),
                    text: forwarded.to_owned(),
                    session_id: Some(session_id.as_str().to_owned()),
                    turn_id,
                    files: chat_files,
                    held_after_stop: false,
                },
            )
            .await?;
            if send_now {
                let res = self.send_now(room, Some(message_id)).await?;
                if res.delivered_ids.contains(&message_id) {
                    queued = false;
                }
            }
        }
        let note_text = if text.trim().is_empty() {
            "(see the attached)".to_owned()
        } else {
            text.trim().to_owned()
        };
        self.inner
            .tasks
            .note_as(
                task_id,
                Who::Person,
                &note_text,
                opensecond_db::LineKind::Message,
                false,
            )
            .await?;
        Ok(ThreadSteerReply {
            ok: true,
            room: room_to_api(room),
            task: task_to_api(task_id),
            message: message_to_api(message_id),
            to: MessageTo::Session,
            session: Some(api::ids::SessionId::new(session_id.as_str())),
            queued,
        })
    }

    async fn active_session_for_task(&self, task_id: TaskId) -> Result<Option<SessionId>, DbError> {
        let linked = self.inner.tasks.linked_sessions(task_id).await?;
        for raw in linked.into_iter().rev() {
            if let Ok(parsed) = SessionId::parse(&raw)
                && self.inner.runners.session(parsed.as_str()).await?.is_some()
            {
                return Ok(Some(parsed));
            }
        }
        Ok(None)
    }

    /// Stops any worker or linked runner session running for `room` when `room` is a steered
    /// task thread. Preserves queued messages durably (marked held until Send now or the next
    /// reply/resume) so a plain Stop never drops messages waiting to be read.
    /// Returns `Ok(true)` if handled as a steered task thread, `Ok(false)` otherwise so the
    /// caller can fall through to [`TalkService::interrupt`](crate::services::talk::TalkService::interrupt).
    ///
    /// # Errors
    ///
    /// [`TaskThreadError`] on database or stop failure.
    pub async fn interrupt_thread(&self, room: RoomId) -> Result<bool, TaskThreadError> {
        let Some(ThreadRoute::Steer) = self.route_for(room).await? else {
            return Ok(false);
        };
        let Some(row) = self.inner.rooms.get(room).await? else {
            return Ok(false);
        };
        let Some(task_id) = row.task else {
            return Ok(false);
        };
        let had_queued = self.mark_queued_held_after_stop(room).await?;
        let had_worker_running = self.inner.tasks_store.get(task_id).await?.is_some_and(|t| {
            t.worker.is_some()
                || t.status == opensecond_core::task::Status::Working
                || self.inner.tasks.workers().is_starting(task_id)
        });
        if let Err(error) = self.inner.tasks.stop_worker(task_id).await {
            tracing::debug!(%error, task = task_id.get(), "stop_worker during thread interrupt");
        }
        if !had_worker_running
            && let Some(session_id) = self.active_session_for_task(task_id).await?
            && let Err(error) = self.inner.runners.halt(&session_id, true).await
        {
            tracing::debug!(%error, session = %session_id, "runner halt during thread interrupt");
        }
        if had_queued {
            self.inner.live.set(room, None);
        } else if let Some(live) = self.inner.live.now(room) {
            self.inner
                .live
                .end_turn(room, live.turn, TurnEndReason::Stopped, None);
        } else {
            self.inner.live.set(room, None);
        }
        Ok(true)
    }

    async fn anchor_summary_for(
        &self,
        room: &Room,
        task: &Task,
    ) -> Result<AnchorThread, TaskThreadError> {
        let stats = self
            .inner
            .rooms
            .thread_stats(&[room.id])
            .await?
            .remove(&room.id)
            .unwrap_or_default();
        let issue = self.inner.tasks.issue(task.id).await?;
        let plan = self.inner.tasks.plan_of(task.id).await?;
        let (plan_done, plan_total) = plan.as_ref().map_or((None, None), |p| {
            (Some(p.summary.done), Some(p.summary.total))
        });
        Ok(self.build_anchor(
            room,
            task.id,
            issue.as_ref(),
            Some(task),
            stats,
            plan_done.or_else(|| issue.as_ref().and_then(|i| i.progress)),
            plan_total.or_else(|| issue.as_ref().and_then(|i| i.total)),
        ))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "combines DB room/task/stats with optional issue and plan progress"
    )]
    fn build_anchor(
        &self,
        room: &Room,
        task_id: TaskId,
        issue: Option<&Issue>,
        task_row: Option<&Task>,
        stats: ThreadStats,
        plan_done: Option<u32>,
        plan_total: Option<u32>,
    ) -> AnchorThread {
        let running_live = self.inner.live.now(room.id).is_some()
            || self.inner.tasks.workers().is_starting(task_id);
        let live = issue
            .and_then(|i| i.live.as_ref().map(|l| l.state.clone()))
            .or_else(|| running_live.then_some(LiveState::Running));
        let task_status = issue
            .map(|i| i.status.clone())
            .or_else(|| task_row.map(|t| TaskStatus::from(t.status.as_str())))
            .unwrap_or(TaskStatus::Todo);
        let title = issue
            .map(|i| i.title.clone())
            .or_else(|| task_row.map(|t| t.title.clone()))
            .unwrap_or_else(|| room.name.clone());
        let key = issue
            .map(|i| i.key.clone())
            .or_else(|| task_row.map(Task::key))
            .unwrap_or_else(|| task_id.key());
        let mut anchor = AnchorThread {
            room: room_to_api(room.id),
            task: task_to_api(task_id),
            key,
            title,
            status: task_status,
            live,
            plan_done: plan_done.or_else(|| issue.and_then(|i| i.plan.as_ref().map(|p| p.done))),
            plan_total: plan_total.or_else(|| issue.and_then(|i| i.plan.as_ref().map(|p| p.total))),
            replies: u32::try_from(stats.replies).unwrap_or(u32::MAX),
            unread: u32::try_from(stats.unread).unwrap_or(u32::MAX),
            last_at: stats.last_at.map(timestamp_to_api),
            thread_group: None,
            surface: None,
            status_summary: None,
            thread_status: None,
            execution_activity: None,
            phase: None,
        };
        let tree = crate::services::executions::build_agent_tree(&[]);
        let empty_names = BTreeMap::new();
        crate::services::executions::apply_anchor_projection(
            &tree,
            &empty_names,
            &mut anchor,
            issue,
            self.now(),
        );
        anchor
    }

    async fn anchor_summaries(
        &self,
        thread_rooms: &[Room],
        issues: &[Issue],
    ) -> Result<BTreeMap<RoomId, AnchorThread>, DbError> {
        if thread_rooms.is_empty() {
            return Ok(BTreeMap::new());
        }
        let room_ids: Vec<RoomId> = thread_rooms.iter().map(|r| r.id).collect();
        let stats = self.inner.rooms.thread_stats(&room_ids).await?;
        let issue_by_task: BTreeMap<i64, &Issue> = issues.iter().map(|i| (i.id.get(), i)).collect();
        let missing_ids: Vec<TaskId> = thread_rooms
            .iter()
            .filter_map(|r| r.task)
            .filter(|tid| !issue_by_task.contains_key(&tid.get()))
            .collect();
        let missing_tasks: BTreeMap<TaskId, Task> = if missing_ids.is_empty() {
            BTreeMap::new()
        } else {
            self.inner
                .tasks_store
                .many(&missing_ids)
                .await?
                .into_iter()
                .map(|t| (t.id, t))
                .collect()
        };
        let mut out = BTreeMap::new();
        for r in thread_rooms {
            let Some(task_id) = r.task else { continue };
            let issue = issue_by_task.get(&task_id.get()).copied();
            let task_row = missing_tasks.get(&task_id);
            let st = stats.get(&r.id).copied().unwrap_or_default();
            let (done, total) = match issue.and_then(|i| i.plan.as_ref()) {
                Some(p) => (Some(p.done), Some(p.total)),
                None => (issue.and_then(|i| i.progress), issue.and_then(|i| i.total)),
            };
            out.insert(
                r.id,
                self.build_anchor(r, task_id, issue, task_row, st, done, total),
            );
        }
        Ok(out)
    }

    /// Populates [`ChatMessage::threads`] on anchored messages in `chat`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when querying thread rooms or stats fails.
    pub async fn fill_anchors(
        &self,
        chat: &mut [ChatMessage],
        issues: &[Issue],
    ) -> Result<(), DbError> {
        let msg_ids: Vec<MessageId> = chat.iter().map(|m| message_from_api(m.id)).collect();
        if msg_ids.is_empty() {
            return Ok(());
        }
        let anchored = self.inner.rooms.anchored_to(&msg_ids).await?;
        if anchored.is_empty() {
            return Ok(());
        }
        let summaries = self.anchor_summaries(&anchored, issues).await?;
        let mut by_anchor: BTreeMap<i64, Vec<AnchorThread>> = BTreeMap::new();
        for room in anchored {
            if let Some(anchor) = room.anchor
                && let Some(summary) = summaries.get(&room.id)
            {
                by_anchor
                    .entry(anchor.get())
                    .or_default()
                    .push(summary.clone());
            }
        }
        for line in chat {
            if let Some(threads) = by_anchor.remove(&line.id.get()) {
                line.threads = threads;
            }
        }
        Ok(())
    }

    /// Returns metadata for `room` when it is a task thread room.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn thread_meta(&self, room: RoomId) -> Result<Option<ThreadMeta>, DbError> {
        let Some(row) = self.inner.rooms.get(room).await? else {
            return Ok(None);
        };
        let Some(task_id) = row.task else {
            return Ok(None);
        };
        let parent_id = row.parent.unwrap_or(RoomId::MAIN);
        let parent_name = self
            .inner
            .rooms
            .get(parent_id)
            .await?
            .map_or_else(|| "Main".to_owned(), |p| p.name);
        let anchor_message = match row.anchor {
            Some(anchor_id) => {
                self.resolve_anchor_message(anchor_id, parent_id, &parent_name)
                    .await?
            }
            None => None,
        };
        let anchor_preview = anchor_message
            .as_ref()
            .map(|m| preview(&m.text, PREVIEW_CHARS))
            .filter(|s| !s.is_empty());
        let running = self.is_thread_running(room, task_id).await?;
        Ok(Some(ThreadMeta {
            room: room_to_api(room),
            parent: room_to_api(parent_id),
            parent_name,
            task: task_to_api(task_id),
            anchor: row.anchor.map(message_to_api),
            anchor_preview,
            anchor_message,
            running,
        }))
    }

    async fn is_thread_running(&self, room: RoomId, task_id: TaskId) -> Result<bool, DbError> {
        if self.inner.live.now(room).is_some() || self.inner.tasks.workers().is_starting(task_id) {
            return Ok(true);
        }
        let linked = self.inner.tasks.linked_sessions(task_id).await?;
        for sid in linked {
            if let Some(coding) = self.inner.runners.session(&sid).await?
                && matches!(
                    coding.status,
                    opensecond_core::thread::ThreadStatus::Running
                        | opensecond_core::thread::ThreadStatus::Queued
                )
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// All task thread summaries (for `State.task_threads`), newest first.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading thread rooms or stats fails.
    pub async fn all_anchor_threads(&self, issues: &[Issue]) -> Result<Vec<AnchorThread>, DbError> {
        let threads = self.inner.rooms.threads().await?;
        if threads.is_empty() {
            return Ok(Vec::new());
        }
        let stats = self.inner.rooms.all_task_thread_stats().await?;
        let issue_by_task: BTreeMap<i64, &Issue> = issues.iter().map(|i| (i.id.get(), i)).collect();
        let missing_ids: Vec<TaskId> = threads
            .iter()
            .filter_map(|r| r.task)
            .filter(|tid| !issue_by_task.contains_key(&tid.get()))
            .collect();
        let missing_statuses = self.inner.tasks_store.task_statuses(&missing_ids).await?;
        let mut out = Vec::with_capacity(threads.len());
        for r in &threads {
            let Some(task_id) = r.task else { continue };
            let issue = issue_by_task.get(&task_id.get()).copied();
            let status_title = missing_statuses.get(&task_id);
            let st = stats.get(&r.id).copied().unwrap_or_default();
            out.push(self.build_anchor_light(r, task_id, issue, status_title, st));
        }
        out.sort_by(|a, b| {
            b.last_at
                .cmp(&a.last_at)
                .then_with(|| b.room.get().cmp(&a.room.get()))
        });
        Ok(out)
    }

    /// Computes both the kept `taskThreads` (sorted newest first, filtered before querying missing
    /// task rows or running supervision projections) and root-room unread roll-ups from a single
    /// `all_task_thread_stats()` SQL aggregate over `all_rooms`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading thread stats or missing task statuses fails.
    pub async fn state_threads_and_rollups(
        &self,
        all_rooms: &[Room],
        issues: &[Issue],
        keep_limit: usize,
    ) -> Result<(Vec<AnchorThread>, BTreeMap<RoomId, u32>), DbError> {
        let has_threads = all_rooms.iter().any(|r| r.task.is_some());
        if !has_threads {
            return Ok((Vec::new(), BTreeMap::new()));
        }
        let stats = self.inner.rooms.all_task_thread_stats().await?;
        self.state_threads_and_rollups_with_stats(all_rooms, &stats, issues, keep_limit)
            .await
    }

    /// Like [`Self::state_threads_and_rollups`], reusing a pre-fetched `all_task_thread_stats()`
    /// map so callers can overlap the aggregate query with other state sections.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading missing task statuses fails.
    pub async fn state_threads_and_rollups_with_stats(
        &self,
        all_rooms: &[Room],
        stats: &BTreeMap<RoomId, ThreadStats>,
        issues: &[Issue],
        keep_limit: usize,
    ) -> Result<(Vec<AnchorThread>, BTreeMap<RoomId, u32>), DbError> {
        let has_threads = all_rooms.iter().any(|r| r.task.is_some());
        if !has_threads {
            return Ok((Vec::new(), BTreeMap::new()));
        }
        let room_info = room_tree_info(all_rooms);

        let mut rollups: BTreeMap<RoomId, u32> = BTreeMap::new();
        let mut candidates: Vec<(&Room, TaskId, ThreadStats)> = Vec::new();
        for r in all_rooms {
            let Some(task_id) = r.task else { continue };
            let st = stats.get(&r.id).copied().unwrap_or_default();
            if st.unread > 0 {
                let unread = u32::try_from(st.unread).unwrap_or(u32::MAX);
                let total = rollups.entry(root_room_of(&room_info, r.id)).or_default();
                *total = total.saturating_add(unread);
            }
            candidates.push((r, task_id, st));
        }

        candidates.sort_by(|(ra, _, sa), (rb, _, sb)| {
            sb.last_at
                .cmp(&sa.last_at)
                .then_with(|| rb.id.get().cmp(&ra.id.get()))
        });

        let issue_by_task: BTreeMap<i64, &Issue> = issues.iter().map(|i| (i.id.get(), i)).collect();
        let mut kept: Vec<(&Room, TaskId, ThreadStats)> = Vec::new();
        for (idx, item) in candidates.into_iter().enumerate() {
            if idx < keep_limit || item.2.unread > 0 || issue_by_task.contains_key(&item.1.get()) {
                kept.push(item);
            }
        }

        let missing_ids: Vec<TaskId> = kept
            .iter()
            .map(|(_, tid, _)| *tid)
            .filter(|tid| !issue_by_task.contains_key(&tid.get()))
            .collect();
        let missing_statuses = self.inner.tasks_store.task_statuses(&missing_ids).await?;

        let out = kept
            .into_iter()
            .map(|(r, task_id, st)| {
                let issue = issue_by_task.get(&task_id.get()).copied();
                let status_title = missing_statuses.get(&task_id);
                self.build_anchor_light(r, task_id, issue, status_title, st)
            })
            .collect();
        Ok((out, rollups))
    }

    fn build_anchor_light(
        &self,
        room: &Room,
        task_id: TaskId,
        issue: Option<&Issue>,
        status_title: Option<&(opensecond_core::task::Status, String)>,
        stats: ThreadStats,
    ) -> AnchorThread {
        let running_live = self.inner.live.now(room.id).is_some()
            || self.inner.tasks.workers().is_starting(task_id);
        let live = issue
            .and_then(|i| i.live.as_ref().map(|l| l.state.clone()))
            .or_else(|| running_live.then_some(LiveState::Running));
        let task_status = issue
            .map(|i| i.status.clone())
            .or_else(|| status_title.map(|(s, _)| TaskStatus::from(s.as_str())))
            .unwrap_or(TaskStatus::Todo);
        let title = issue
            .map(|i| i.title.clone())
            .or_else(|| status_title.map(|(_, t)| t.clone()))
            .unwrap_or_else(|| room.name.clone());
        let key = issue.map_or_else(|| task_id.key(), |i| i.key.clone());
        let (plan_done, plan_total) = match issue.and_then(|i| i.plan.as_ref()) {
            Some(p) => (Some(p.done), Some(p.total)),
            None => (issue.and_then(|i| i.progress), issue.and_then(|i| i.total)),
        };
        AnchorThread {
            room: room_to_api(room.id),
            task: task_to_api(task_id),
            key,
            title,
            status: task_status,
            live,
            plan_done,
            plan_total,
            replies: u32::try_from(stats.replies).unwrap_or(u32::MAX),
            unread: u32::try_from(stats.unread).unwrap_or(u32::MAX),
            last_at: stats.last_at.map(timestamp_to_api),
            thread_group: None,
            surface: None,
            status_summary: None,
            thread_status: None,
            execution_activity: None,
            phase: None,
        }
    }

    /// Rolls up unread assistant reply counts from all descendant task threads to their root
    /// top-level room for the room switcher.
    ///
    /// # Errors
    ///
    /// [`DbError`] when listing rooms or reading thread stats fails.
    pub async fn unread_rollup_by_root(&self) -> Result<BTreeMap<RoomId, u32>, DbError> {
        let rooms = self.inner.rooms.list().await?;
        if !rooms.iter().any(|r| r.task.is_some()) {
            return Ok(BTreeMap::new());
        }
        let stats = self.inner.rooms.all_task_thread_stats().await?;
        let room_info = room_tree_info(&rooms);
        let mut out: BTreeMap<RoomId, u32> = BTreeMap::new();
        for (tid, st) in stats {
            if st.unread > 0 {
                let root = root_room_of(&room_info, tid);
                let unread = u32::try_from(st.unread).unwrap_or(u32::MAX);
                let total = out.entry(root).or_default();
                *total = total.saturating_add(unread);
            }
        }
        Ok(out)
    }
}

fn room_tree_info(rooms: &[Room]) -> BTreeMap<RoomId, (Option<RoomId>, bool)> {
    rooms
        .iter()
        .map(|r| (r.id, (r.parent, r.task.is_some())))
        .collect()
}

fn root_room_of(room_info: &BTreeMap<RoomId, (Option<RoomId>, bool)>, start: RoomId) -> RoomId {
    let mut cur = start;
    let mut visited = BTreeSet::new();
    for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
        if !visited.insert(cur) {
            return RoomId::MAIN;
        }
        let Some(&(parent, is_thread)) = room_info.get(&cur) else {
            return RoomId::MAIN;
        };
        if cur == RoomId::MAIN || !is_thread {
            return cur;
        }
        cur = parent.unwrap_or(RoomId::MAIN);
    }
    RoomId::MAIN
}

fn title_from_message(text: &str) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Task");
    preview(first, PREVIEW_CHARS)
}

fn build_branch_brief(
    parent_name: &str,
    parent_card: Option<&str>,
    anchor_text: &str,
    extra: Option<&str>,
    fallback: &str,
) -> String {
    let mut sections = Vec::new();
    if let Some(card) = parent_card.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(format!("Parent node card ({parent_name}):\n{card}"));
    }
    let trimmed = anchor_text.trim();
    if !trimmed.is_empty() {
        sections.push(format!("Branched from {parent_name}:\n{trimmed}"));
    }
    if let Some(extra) = extra.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(extra.to_owned());
    }
    if sections.is_empty() {
        format!("Branched from {parent_name}: {fallback}")
    } else {
        sections.join("\n\n")
    }
}
