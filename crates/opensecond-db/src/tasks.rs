//! Tasks, their history and their tree, unified on `rooms` (identity, title, creation time,
//! `space_id`), `thread_work` (1:1 optional work facet keyed on `room_id`), and `messages`
//! (unified timeline & structured event history).
//!
//! Every change goes through `opensecond-core`'s rules and, with all that follows from it (its
//! subtree's area and project, its parent's rollup, the asks that only pointed at it), runs in
//! one transaction.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;

use jiff::Timestamp;
use jiff::civil::Date;
use opensecond_core::message::{Author, Message};
use opensecond_core::room::Room;
use opensecond_core::task::rollup::{Family, Light};
use opensecond_core::task::search::TaskSearch;
use opensecond_core::task::{
    AreaId, AskId, GoalId, Landed, MAX_DEPTH, Owner, PARKED_BY_ARCHIVE, Patch, ProjectId, Size,
    Status, Task, TaskChange, TaskId, TaskRefusal, Who, settle_change,
};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr,
    EntityTrait, IntoActiveModel, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
};

use crate::entity::{area, message, room, space, thread_work, thread_work_seq};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

mod plan;
mod rooms;
mod threads;

pub use plan::StoredPlan;
pub use threads::{NewTaskThread, TrackedSessionCreated, TrackedSessionTask};

/// Why a task could not be made or changed: one of the rules said no, or the database failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TaskStoreError {
    /// A rule refused it; the text is for the caller.
    #[error(transparent)]
    Refused(#[from] TaskRefusal),
    /// A plan rule refused it; the text is for the caller.
    #[error(transparent)]
    Plan(#[from] opensecond_core::task::plan::PlanRefusal),
    /// A conversation-tree rule refused it; the text is for the caller.
    #[error(transparent)]
    Tree(#[from] opensecond_core::tree::TreeRefusal),
    /// The database failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<crate::rooms::RoomStoreError> for TaskStoreError {
    fn from(error: crate::rooms::RoomStoreError) -> Self {
        match error {
            crate::rooms::RoomStoreError::Tree(refusal) => Self::Tree(refusal),
            crate::rooms::RoomStoreError::Db(error) => Self::Db(error),
            other @ (crate::rooms::RoomStoreError::DuplicateName { .. }
            | crate::rooms::RoomStoreError::NotFound(_)
            | crate::rooms::RoomStoreError::MainProtected
            | crate::rooms::RoomStoreError::AgentRoomProtected
            | crate::rooms::RoomStoreError::FamilyRoomProtected
            | crate::rooms::RoomStoreError::TaskThreadNotChannel
            | crate::rooms::RoomStoreError::InvalidSpace(_)
            | crate::rooms::RoomStoreError::BriefVersionConflict { .. }) => {
                Self::Db(DbError::Query(DbErr::Custom(other.to_string())))
            }
        }
    }
}

impl From<DbErr> for TaskStoreError {
    fn from(error: DbErr) -> Self {
        Self::Db(DbError::Query(error))
    }
}

/// A task to make.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a column the new task starts with"
)]
pub struct NewTask {
    /// Its title.
    pub title: String,
    /// Its brief.
    pub body: Option<String>,
    /// Whose it is (none: the person's, or its parent's owner).
    pub owner: Option<Owner>,
    /// Its goal.
    pub goal: Option<GoalId>,
    /// Its project's name, as given.
    pub project: Option<String>,
    /// 0 none, 1 urgent ... 4 low (none: 3).
    pub priority: Option<i32>,
    /// Its own deadline.
    pub due: Option<Date>,
    /// Pinned to Today.
    pub today: bool,
    /// Out of sight until then.
    pub parked_until: Option<String>,
    /// Its project.
    pub pid: Option<ProjectId>,
    /// Its deadline is someone else's.
    pub hard: bool,
    /// Its rough size.
    pub size: Option<Size>,
    /// Its parent (a finding's scan).
    pub parent: Option<TaskId>,
    /// Its count so far (a subtask's).
    pub progress: Option<i64>,
    /// What its count goes to.
    pub total: Option<i64>,
    /// What it counts.
    pub unit: Option<String>,
    /// Done elsewhere.
    pub tracked: bool,
    /// Its area (a top-level task's; a subtask takes its parent's).
    pub area: Option<AreaId>,
    /// It is a finding.
    pub finding: bool,
    /// A finding's state (none: unchecked).
    pub landed: Option<Landed>,
    /// A finding's fixing task.
    pub fixed_by: Option<TaskId>,
    /// The person's own request for it, as JSON: the person's add is their request.
    pub requested: Option<String>,
    /// The room it is made in, when that isn't its project's: a configured agent's room makes
    /// the task that agent's, from the insert on. None for a subtask or a finding: its
    /// parent's.
    pub room: Option<RoomId>,
    /// Who asked for it when it was not the owner, as JSON (`who`, `at`, `how`); shown, never a
    /// grant by itself.
    pub requested_by: Option<String>,
    /// Server-verified inbound bridge identity (`kind`, optional `workspace`, `user` as JSON).
    pub verified_requester: Option<String>,
    /// Task thread room to create atomically in the same transaction as this task (used when
    /// branching from a message or creating a subtask under a threaded task).
    pub thread: Option<NewTaskThread>,
    /// Its Space. None: its Channel's (`room`), else its parent's, else its project's room's,
    /// else the Personal Space.
    pub space: Option<SpaceId>,
}

/// A line of a task's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryLine {
    /// When.
    pub at: Timestamp,
    /// Who wrote it.
    pub who: Who,
    /// What happened.
    pub text: String,
    /// Where the apps show it; none for a line written before kinds.
    pub kind: Option<LineKind>,
    /// The result round it published.
    pub round: Option<i64>,
}

/// What a line of a task's history is, so the apps know where to show it: the conversation
/// (people and checkpoints) or the activity log (everything else).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineKind {
    /// Bookkeeping and progress: lifecycle, plan, notes on the work. The activity log.
    Trace,
    /// A short update for the person, often with a result round. The conversation.
    Checkpoint,
    /// The person's own words on the task. The conversation.
    Message,
    /// A decision put to the person (it shows on its own card). The activity log.
    Ask,
}

impl LineKind {
    /// Its wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Checkpoint => "checkpoint",
            Self::Message => "message",
            Self::Ask => "ask",
        }
    }

    /// The kind `word` names; none for an unknown word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "trace" => Some(Self::Trace),
            "checkpoint" => Some(Self::Checkpoint),
            "message" => Some(Self::Message),
            "ask" => Some(Self::Ask),
            _ => None,
        }
    }
}

fn history_line(row: message::Model) -> Result<HistoryLine, DbError> {
    Ok(HistoryLine {
        at: instant(row.created_at)?,
        who: Who::parse(row.event_who.as_deref().unwrap_or("assistant")),
        kind: row.event_kind.as_deref().and_then(LineKind::parse),
        round: row.event_round,
        text: row.text,
    })
}

/// A line of a task's history, with its place in every task's history and its task's title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskLine {
    /// Its id: lines are numbered across every task, in the order they were written.
    pub id: i64,
    /// Its task.
    pub task: TaskId,
    /// The task's title.
    pub title: String,
    /// The line.
    pub line: HistoryLine,
}

/// Minimal task ask state needed to hydrate ask-linked `DecisionCardBlock`s on read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskHydrationRow {
    /// The task id.
    pub task_id: TaskId,
    /// Current task status.
    pub status: Status,
    /// Current open ask decision JSON, if any.
    pub decision: Option<String>,
    /// Current ask headline, if any.
    pub action: Option<String>,
    /// Message id of the latest ask on this task, kept even after answered or cleared.
    pub last_ask: Option<AskId>,
    /// Last updated timestamp.
    pub updated: Timestamp,
}

/// Reads and writes tasks.
#[derive(Clone, Debug)]
pub struct TaskStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T, TaskStoreError>> + Send + 'a>>;

impl TaskStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Which of `ids` name tasks still open (to do, working or waiting), in id order.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_among(&self, ids: &[TaskId]) -> Result<Vec<TaskId>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let open: Vec<&str> = [Status::Todo, Status::Working, Status::Waiting]
            .iter()
            .map(|s| s.as_str())
            .collect();
        let rows: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::TaskId)
            .filter(thread_work::Column::TaskId.is_in(ids.iter().map(|id| id.get())))
            .filter(thread_work::Column::Status.is_in(open))
            .order_by_asc(thread_work::Column::TaskId)
            .into_tuple()
            .all(&self.read_conn)
            .await?;
        Ok(rows.into_iter().map(TaskId::new).collect())
    }

    /// Total number of tasks stored in the workspace (open, waiting, done, or canceled).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn count_all(&self) -> Result<u64, DbError> {
        Ok(thread_work::Entity::find().count(&self.read_conn).await?)
    }

    /// The task `id`, if there is one.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn get(&self, id: TaskId) -> Result<Option<Task>, DbError> {
        find(&self.read_conn, id).await
    }

    /// Reads the authoritative monotonic `fence_token` for bounded Thread `room`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn fence_token_of(&self, room: RoomId) -> Result<Option<u64>, DbError> {
        let row = thread_work::Entity::find_by_id(room.get())
            .select_only()
            .column(thread_work::Column::FenceToken)
            .into_tuple::<i64>()
            .one(&self.read_conn)
            .await?;
        Ok(row.and_then(|v| u64::try_from(v).ok()))
    }

    /// Reads the authoritative monotonic `fence_token` for legacy `task`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn fence_token_of_task(&self, task: TaskId) -> Result<Option<u64>, DbError> {
        let row = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::FenceToken)
            .filter(thread_work::Column::TaskId.eq(task.get()))
            .into_tuple::<i64>()
            .one(&self.read_conn)
            .await?;
        Ok(row.and_then(|v| u64::try_from(v).ok()))
    }

    /// Atomically increments `thread_work.fence_token` for `room` and returns the new value.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn bump_fence_token(&self, room: RoomId) -> Result<Option<u64>, DbError> {
        let txn = begin_write(&self.conn).await?;
        let row = txn
            .query_one_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Sqlite,
                "UPDATE thread_work SET fence_token = fence_token + 1 WHERE room_id = ? RETURNING fence_token",
                vec![room.get().into()],
            ))
            .await?;
        let next = row
            .map(|r| r.try_get_by_index::<i64>(0))
            .transpose()?
            .and_then(|v| u64::try_from(v).ok());
        if let Some(new_fence) = next {
            drop(
                txn.execute_raw(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DbBackend::Sqlite,
                    "UPDATE room_threads SET fence_token = ? WHERE room_id = ?",
                    vec![
                        i64::try_from(new_fence).unwrap_or(i64::MAX).into(),
                        room.get().into(),
                    ],
                ))
                .await,
            );
        }
        txn.commit().await?;
        Ok(next)
    }

    /// Atomically increments `thread_work.fence_token` for `task` and returns `(room_id, fence)`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn bump_fence_token_for_task(
        &self,
        task: TaskId,
    ) -> Result<Option<(RoomId, u64)>, DbError> {
        let txn = begin_write(&self.conn).await?;
        let row = txn
            .query_one_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Sqlite,
                "UPDATE thread_work SET fence_token = fence_token + 1 WHERE task_id = ? RETURNING room_id, fence_token",
                vec![task.get().into()],
            ))
            .await?;
        let pair = match row {
            Some(r) => {
                let room_id: i64 = r.try_get_by_index(0)?;
                let fence: i64 = r.try_get_by_index(1)?;
                drop(
                    txn.execute_raw(sea_orm::Statement::from_sql_and_values(
                        sea_orm::DbBackend::Sqlite,
                        "UPDATE room_threads SET fence_token = ? WHERE room_id = ?",
                        vec![fence.into(), room_id.into()],
                    ))
                    .await,
                );
                Some((RoomId::new(room_id), u64::try_from(fence).unwrap_or(1)))
            }
            None => None,
        };
        txn.commit().await?;
        Ok(pair)
    }

    /// Reads the explicit [`opensecond_core::task::ThreadAssignee`] for bounded Thread `room`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn assignee_of_room(
        &self,
        room: RoomId,
    ) -> Result<Option<opensecond_core::task::ThreadAssignee>, DbError> {
        let Some(row) = thread_work::Entity::find_by_id(room.get())
            .select_only()
            .columns([
                thread_work::Column::AssigneeKind,
                thread_work::Column::AssigneeAgentId,
                thread_work::Column::Owner,
            ])
            .into_tuple::<(String, Option<String>, String)>()
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        let owner = Owner::parse(&row.2).unwrap_or(Owner::Person);
        let parsed = opensecond_core::task::ThreadAssignee::parse(&row.0, row.1.as_deref(), owner)
            .map_err(|_| DbError::CorruptValue {
                column: "thread_work.assignee_agent_id",
                value: row.1.unwrap_or_default(),
            })?;
        Ok(Some(parsed))
    }

    /// Reads the explicit [`opensecond_core::task::ThreadAssignee`] for legacy `task`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn assignee_of_task(
        &self,
        task: TaskId,
    ) -> Result<Option<(RoomId, opensecond_core::task::ThreadAssignee)>, DbError> {
        let Some(row) = thread_work::Entity::find()
            .select_only()
            .columns([
                thread_work::Column::RoomId,
                thread_work::Column::AssigneeKind,
                thread_work::Column::AssigneeAgentId,
                thread_work::Column::Owner,
            ])
            .filter(thread_work::Column::TaskId.eq(task.get()))
            .into_tuple::<(i64, String, Option<String>, String)>()
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        let owner = Owner::parse(&row.3).unwrap_or(Owner::Person);
        let parsed = opensecond_core::task::ThreadAssignee::parse(&row.1, row.2.as_deref(), owner)
            .map_err(|_| DbError::CorruptValue {
                column: "thread_work.assignee_agent_id",
                value: row.2.unwrap_or_default(),
            })?;
        Ok(Some((RoomId::new(row.0), parsed)))
    }

    /// Atomically reassigns bounded Thread `room` to `assignee`, bumps `fence_token`, withdraws
    /// open `approval_requests` bound to `(thread_id = room, fence_token = old_fence)`, and
    /// returns `(previous_agent_id, old_fence, new_fence, withdrawn_approvals)`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the transaction fails or the Thread has no `thread_work` row.
    #[expect(
        clippy::too_many_lines,
        reason = "thread reassignment, lead sync, approval withdrawal, and event append run in one txn"
    )]
    pub async fn assign_thread(
        &self,
        room: RoomId,
        assignee: &opensecond_core::task::ThreadAssignee,
        now: Timestamp,
    ) -> Result<Option<(Option<opensecond_core::agents::AgentId>, u64, u64, u64)>, DbError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = thread_work::Entity::find_by_id(room.get())
            .one(&txn)
            .await?
        else {
            return Ok(None);
        };
        let previous = row
            .assignee_agent_id
            .as_deref()
            .and_then(|id| opensecond_core::agents::AgentId::parse(id).ok());
        let old_fence = u64::try_from(row.fence_token).unwrap_or(1);
        let new_fence_i64 = row.fence_token.saturating_add(1);
        let new_fence = u64::try_from(new_fence_i64).unwrap_or(old_fence.saturating_add(1));

        let mut active = row.into_active_model();
        apply_assignee_to_active_model(&mut active, assignee);
        active.fence_token = Set(new_fence_i64);
        active.updated = Set(millis(now));
        active.update(&txn).await?;
        crate::rooms::ensure_room_thread_in_tx(&txn, room, assignee, new_fence_i64, None, now)
            .await?;

        let _ = Box::pin(crate::work_items::sync_lead_assignment_in_tx(
            &txn,
            room,
            assignee,
            Some("owner"),
            now,
        ))
        .await?;
        let _ = Box::pin(crate::work_items::append_event_in_tx(
            &txn,
            &crate::work_items::NewWorkEvent {
                thread_id: room,
                kind: opensecond_core::work_item::WorkEventKind::AssigneeChanged,
                from_status: None,
                to_status: None,
                actor_kind: opensecond_core::work_item::ActorKind::Human,
                actor_id: Some("owner".to_owned()),
                reason: None,
                evidence_id: None,
                payload_json: serde_json::json!({
                    "role": "lead",
                    "principalKind": assignee.kind_str(),
                    "agentId": assignee.agent_id().map(opensecond_core::agents::AgentId::as_str),
                })
                .to_string(),
                idempotency_key: None,
                at: now,
            },
        ))
        .await?;

        // Atomically withdraw open approvals bound to (thread_id, old_fence).
        let withdrawn = crate::entity::approval_request::Entity::update_many()
            .col_expr(
                crate::entity::approval_request::Column::State,
                Expr::value("withdrawn"),
            )
            .col_expr(
                crate::entity::approval_request::Column::StateReason,
                Expr::value("thread_reassigned_or_canceled"),
            )
            .col_expr(
                crate::entity::approval_request::Column::ClosedAt,
                Expr::value(millis(now)),
            )
            .filter(crate::entity::approval_request::Column::ThreadId.eq(room.get()))
            .filter(
                crate::entity::approval_request::Column::FenceToken
                    .eq(i64::try_from(old_fence).unwrap_or(i64::MAX)),
            )
            .filter(crate::entity::approval_request::Column::State.is_in(["pending", "approved"]))
            .exec(&txn)
            .await?;

        // Ensure an assigned Agent appears in scope_agents (INSERT OR IGNORE).
        if let opensecond_core::task::ThreadAssignee::Agent(agent_id) = assignee {
            let existing = crate::entity::scope_agent::Entity::find_by_id((
                room.get(),
                agent_id.as_str().to_owned(),
            ))
            .one(&txn)
            .await?;
            if existing.is_none() {
                crate::entity::scope_agent::ActiveModel {
                    scope_id: Set(room.get()),
                    agent: Set(agent_id.as_str().to_owned()),
                    mode: Set(opensecond_core::scope::AgentMode::Mention
                        .as_str()
                        .to_owned()),
                    lane_policy: Set(opensecond_core::scope::LanePolicy::PerChannel
                        .as_str()
                        .to_owned()),
                    role: Set(opensecond_core::scope::ScopeRole::Member
                        .as_str()
                        .to_owned()),
                    added_by: Set(Some("owner".to_owned())),
                    added_at: Set(millis(now)),
                    share_past_messages: Set(true),
                    history_cutoff_message_id: Set(None),
                }
                .insert(&txn)
                .await?;
            }
        }

        txn.commit().await?;
        Ok(Some((
            previous,
            old_fence,
            new_fence,
            withdrawn.rows_affected,
        )))
    }

    /// Mirrors a Core bounded-thread reassignment (`room_threads`) onto legacy `thread_work` and
    /// `work_items` when a legacy work facet exists for `room`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn mirror_thread_assignment(
        &self,
        room: RoomId,
        assignee: &opensecond_core::task::ThreadAssignee,
        new_fence: u64,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        if let Some(tw_row) = thread_work::Entity::find_by_id(room.get())
            .one(&txn)
            .await?
        {
            let mut tw_active = tw_row.into_active_model();
            apply_assignee_to_active_model(&mut tw_active, assignee);
            tw_active.fence_token = Set(i64::try_from(new_fence).unwrap_or(i64::MAX));
            tw_active.updated = Set(millis(now));
            tw_active.update(&txn).await?;

            let _ = Box::pin(crate::work_items::sync_lead_assignment_in_tx(
                &txn,
                room,
                assignee,
                Some("owner"),
                now,
            ))
            .await?;
            let _ = Box::pin(crate::work_items::append_event_in_tx(
                &txn,
                &crate::work_items::NewWorkEvent {
                    thread_id: room,
                    kind: opensecond_core::work_item::WorkEventKind::AssigneeChanged,
                    from_status: None,
                    to_status: None,
                    actor_kind: opensecond_core::work_item::ActorKind::Human,
                    actor_id: Some("owner".to_owned()),
                    reason: None,
                    evidence_id: None,
                    payload_json: serde_json::json!({
                        "role": "lead",
                        "principalKind": assignee.kind_str(),
                        "agentId": assignee.agent_id().map(opensecond_core::agents::AgentId::as_str),
                    })
                    .to_string(),
                    idempotency_key: None,
                    at: now,
                },
            ))
            .await?;
        }
        txn.commit().await?;
        Ok(())
    }

    /// Mirrors a bumped Core fence token onto legacy `thread_work` if a row exists for `room`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn mirror_fence_token(&self, room: RoomId, new_fence: u64) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        let _ = txn
            .execute_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Sqlite,
                "UPDATE thread_work SET fence_token = ? WHERE room_id = ?",
                vec![
                    i64::try_from(new_fence).unwrap_or(i64::MAX).into(),
                    room.get().into(),
                ],
            ))
            .await?;
        txn.commit().await?;
        Ok(())
    }

    /// The task linked to Thread room `room`, if any.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn get_by_thread(&self, room: RoomId) -> Result<Option<Task>, DbError> {
        let Some(tw) = thread_work::Entity::find_by_id(room.get())
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        materialize_one(&self.read_conn, tw).await.map(Some)
    }

    /// The tasks `ids` that exist, by id.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn many(&self, ids: &[TaskId]) -> Result<Vec<Task>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.is_in(ids.iter().map(|id| id.get())))
            .order_by_asc(thread_work::Column::TaskId)
            .all(&self.read_conn)
            .await?;
        materialize(&self.read_conn, rows).await
    }

    /// Lightweight `(status, title)` lookup for `ids`, omitting `body` and other heavy columns.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn task_statuses(
        &self,
        ids: &[TaskId],
    ) -> Result<BTreeMap<TaskId, (Status, String)>, DbError> {
        let mut out = BTreeMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        for chunk in ids.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT tw.task_id, tw.status, r.name \
                 FROM thread_work tw \
                 JOIN rooms r ON r.id = tw.room_id \
                 WHERE tw.task_id IN ({placeholders})"
            );
            let values: Vec<sea_orm::Value> = chunk.iter().map(|id| id.get().into()).collect();
            let rows = self
                .read_conn
                .query_all_raw(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DbBackend::Sqlite,
                    sql,
                    values,
                ))
                .await?;
            for row in rows {
                let tid: i64 = row.try_get_by_index(0)?;
                let status: String = row.try_get_by_index(1)?;
                let title: String = row.try_get_by_index(2)?;
                out.insert(
                    TaskId::new(tid),
                    (Status::parse(&status).unwrap_or(Status::Todo), title),
                );
            }
        }
        Ok(out)
    }

    /// Every task and finding across `areas` in one query, omitting `body` (`None`).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn in_areas_light(
        &self,
        areas: &[AreaId],
    ) -> Result<BTreeMap<AreaId, Vec<Task>>, DbError> {
        let mut grouped: BTreeMap<AreaId, Vec<Task>> = BTreeMap::new();
        if areas.is_empty() {
            return Ok(grouped);
        }
        let placeholders = std::iter::repeat_n("?", areas.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT tw.room_id, tw.task_id, tw.owner, tw.status, tw.area, tw.kind, tw.landed, \
                    tw.parent_thread_id, tw.fixed_by_thread_id, tw.action, tw.due, tw.done_at, \
                    tw.updated, r.name, r.created_at, r.space_id, \
                    p.task_id AS parent_task_id, f.task_id AS fixed_by_task_id \
             FROM thread_work tw \
             JOIN rooms r ON r.id = tw.room_id \
             LEFT JOIN thread_work p ON p.room_id = tw.parent_thread_id \
             LEFT JOIN thread_work f ON f.room_id = tw.fixed_by_thread_id \
             WHERE tw.area IN ({placeholders}) \
             ORDER BY tw.task_id ASC"
        );
        let values: Vec<sea_orm::Value> = areas.iter().map(|id| id.get().into()).collect();
        let rows = self
            .read_conn
            .query_all_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Sqlite,
                sql,
                values,
            ))
            .await?;
        for row in rows {
            let area_raw: i64 = row.try_get_by_index(4)?;
            let area_id = AreaId::new(area_raw);
            let status_str: String = row.try_get_by_index(3)?;
            let kind_opt: Option<String> = row.try_get_by_index(5)?;
            let landed_opt: Option<String> = row.try_get_by_index(6)?;
            let owner_str: String = row.try_get_by_index(2)?;
            let due_opt: Option<String> = row.try_get_by_index(10)?;
            let done_at_opt: Option<i64> = row.try_get_by_index(11)?;
            let updated_ms: i64 = row.try_get_by_index(12)?;
            let created_ms: i64 = row.try_get_by_index(14)?;
            let space_id: i64 = row.try_get_by_index(15)?;
            let parent_tid: Option<i64> = row.try_get_by_index(16)?;
            let fixed_tid: Option<i64> = row.try_get_by_index(17)?;
            grouped.entry(area_id).or_default().push(Task {
                id: TaskId::new(row.try_get_by_index(1)?),
                owner: Owner::parse(&owner_str).unwrap_or(Owner::Person),
                status: Status::parse(&status_str).unwrap_or(Status::Todo),
                goal: None,
                pid: None,
                size: None,
                due: date(due_opt.as_deref()),
                decide_by: None,
                created: instant(created_ms)?,
                updated: instant(updated_ms)?,
                done_at: done_at_opt.map(instant).transpose()?,
                parent: parent_tid.map(TaskId::new),
                area: Some(area_id),
                finding: kind_opt.as_deref() == Some(FINDING),
                landed: landed_opt.as_deref().and_then(Landed::parse),
                fixed_by: fixed_tid.map(TaskId::new),
                title: row.try_get_by_index(13)?,
                body: None,
                project: None,
                hard: false,
                priority: 3,
                today: false,
                parked_until: None,
                decision: None,
                action: row.try_get_by_index(9)?,
                last: None,
                progress: None,
                total: None,
                unit: None,
                tracked: false,
                eta: None,
                ultra: false,
                model: None,
                runner: None,
                next: None,
                worker: None,
                session: None,
                requested: None,
                requested_by: None,
                verified_requester: None,
                space: Some(SpaceId::new(space_id)),
                room: None,
                assignee_agent_id: None,
                fence_token: 1,
            });
        }
        Ok(grouped)
    }

    /// Every task's place in the tree.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn family(&self) -> Result<Family, DbError> {
        family(&self.read_conn).await
    }

    /// What the board lists: open tasks (unless parked until later, or their parent is open),
    /// tasks done since `since`, and findings never.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn listed(&self, since: Timestamp, now: Timestamp) -> Result<Vec<Task>, DbError> {
        let open = [Status::Todo, Status::Working, Status::Waiting].map(Status::as_str);
        let now_text = now.to_string();
        let open_rooms: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::RoomId)
            .filter(thread_work::Column::Status.is_in(open))
            .into_tuple()
            .all(&self.read_conn)
            .await?;
        let shown = thread_work::Column::Status.is_in(open).and(
            thread_work::Column::ParkedUntil
                .is_null()
                .or(thread_work::Column::ParkedUntil.lte(now_text)),
        );
        let done = thread_work::Column::Status
            .eq(Status::Done.as_str())
            .and(thread_work::Column::DoneAt.gte(millis(since)));
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::Kind.is_null())
            .filter(
                shown
                    .or(done)
                    .or(thread_work::Column::ParentThreadId.is_in(open_rooms)),
            )
            .all(&self.read_conn)
            .await?;
        let mut tasks = materialize(&self.read_conn, rows).await?;
        tasks.sort_by(|a, b| {
            let order = |s: Status| match s {
                Status::Waiting => 0,
                Status::Working => 1,
                Status::Todo => 2,
                Status::Done => 3,
                Status::Canceled => 4,
            };
            order(a.status)
                .cmp(&order(b.status))
                .then_with(|| a.priority.cmp(&b.priority))
                .then_with(|| match (a.due, b.due) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(tasks)
    }

    /// The top-level tasks the Tasks list's filters look at besides those it lists: open ones
    /// parked until later, and those finished or put away since `since`. Findings never.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn filter_extra(
        &self,
        since: Timestamp,
        now: Timestamp,
    ) -> Result<Vec<Task>, DbError> {
        let open = [Status::Todo, Status::Working, Status::Waiting].map(Status::as_str);
        let parked = thread_work::Column::Status
            .is_in(open)
            .and(thread_work::Column::ParkedUntil.gt(now.to_string()));
        let finished = Expr::expr(sea_orm::sea_query::Func::coalesce([
            Expr::col(thread_work::Column::DoneAt),
            Expr::col(thread_work::Column::Updated),
        ]));
        let closed = thread_work::Column::Status
            .is_in([Status::Done.as_str(), Status::Canceled.as_str()])
            .and(finished.gte(millis(since)));
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::Kind.is_null())
            .filter(thread_work::Column::ParentThreadId.is_null())
            .filter(parked.or(closed))
            .all(&self.read_conn)
            .await?;
        materialize(&self.read_conn, rows).await
    }

    /// Any task, done and canceled ones too: a key that matches first, then tasks with every
    /// word in their title, then the newest (finished, else last touched). A list with no
    /// words leaves findings out; a search finds them too.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn search(&self, s: &TaskSearch) -> Result<Vec<Task>, DbError> {
        let all_rows = thread_work::Entity::find().all(&self.read_conn).await?;
        let mut tasks = materialize(&self.read_conn, all_rows).await?;

        let words_lower: Vec<String> = s.words.iter().map(|w| w.to_lowercase()).collect();
        tasks.retain(|t| {
            let key_hit = s.key.is_some_and(|key| t.id == key);
            if !key_hit {
                if let Some(_key) = s.key
                    && words_lower.is_empty()
                {
                    return false;
                }
                if !words_lower.is_empty() {
                    let hay_title = t.title.to_lowercase();
                    let hay_body = t.body.as_deref().unwrap_or_default().to_lowercase();
                    if !words_lower
                        .iter()
                        .all(|w| hay_title.contains(w) || hay_body.contains(w))
                    {
                        return false;
                    }
                }
            }
            if let Some(project) = s.project {
                match project {
                    None if t.pid.is_some() => return false,
                    Some(pid) if t.pid != Some(pid) => return false,
                    _ => {}
                }
            }
            if let Some(area) = s.area
                && t.area.map(AreaId::get) != Some(area)
            {
                return false;
            }
            if let Some(space) = s.space
                && t.space != Some(space)
            {
                return false;
            }
            if let Some(room) = s.room
                && t.room != Some(room)
            {
                return false;
            }
            if !s.statuses.is_empty() && !s.statuses.contains(&t.status) {
                return false;
            }
            if let Some(owner) = s.owner
                && t.owner != owner
            {
                return false;
            }
            if s.is_list() && t.finding {
                return false;
            }
            if s.closed && !t.status.is_closed() {
                return false;
            }
            if s.archived && t.status != Status::Canceled {
                return false;
            }
            true
        });

        tasks.sort_by(|a, b| {
            let key_rank = |t: &Task| i32::from(s.key == Some(t.id));
            let title_rank = |t: &Task| {
                if words_lower.is_empty() {
                    0
                } else {
                    let title = t.title.to_lowercase();
                    i32::from(words_lower.iter().all(|w| title.contains(w)))
                }
            };
            key_rank(b)
                .cmp(&key_rank(a))
                .then_with(|| title_rank(b).cmp(&title_rank(a)))
                .then_with(|| {
                    let a_ts = a.done_at.unwrap_or(a.updated);
                    let b_ts = b.done_at.unwrap_or(b.updated);
                    b_ts.cmp(&a_ts)
                })
                .then_with(|| b.id.cmp(&a.id))
        });
        tasks.truncate(usize::try_from(s.limit).unwrap_or(usize::MAX));
        Ok(tasks)
    }

    /// Its subtasks (not its findings), by id.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn subtasks(&self, id: TaskId) -> Result<Vec<Task>, DbError> {
        under(&self.read_conn, id, false).await
    }

    /// The findings filed under a scan, by id.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn findings(&self, id: TaskId) -> Result<Vec<Task>, DbError> {
        under(&self.read_conn, id, true).await
    }

    /// Every task and finding in `area`, canceled ones too.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn in_area(&self, area: AreaId) -> Result<Vec<Task>, DbError> {
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::Area.eq(area.get()))
            .order_by_asc(thread_work::Column::TaskId)
            .all(&self.read_conn)
            .await?;
        materialize(&self.read_conn, rows).await
    }

    /// The findings filed under any of `scans`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn findings_of(&self, scans: &[TaskId]) -> Result<Vec<Task>, DbError> {
        if scans.is_empty() {
            return Ok(Vec::new());
        }
        let parent_rooms: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::RoomId)
            .filter(thread_work::Column::TaskId.is_in(scans.iter().map(|id| id.get())))
            .into_tuple()
            .all(&self.read_conn)
            .await?;
        if parent_rooms.is_empty() {
            return Ok(Vec::new());
        }
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::Kind.eq(FINDING))
            .filter(thread_work::Column::ParentThreadId.is_in(parent_rooms))
            .all(&self.read_conn)
            .await?;
        materialize(&self.read_conn, rows).await
    }

    /// Every open task (to do, working or waiting), findings left out.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open(&self) -> Result<Vec<Task>, DbError> {
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::Kind.is_null())
            .filter(
                thread_work::Column::Status
                    .is_in([Status::Todo, Status::Working, Status::Waiting].map(Status::as_str)),
            )
            .order_by_asc(thread_work::Column::TaskId)
            .all(&self.read_conn)
            .await?;
        materialize(&self.read_conn, rows).await
    }

    /// Open, unparked, top-level non-finding tasks in `pid` as `(task_id, title)` ordered by id.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_top_in_project(
        &self,
        pid: ProjectId,
        now: Timestamp,
    ) -> Result<Vec<(TaskId, String)>, DbError> {
        let now_text = now.to_string();
        let rows = self
            .read_conn
            .query_all_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Sqlite,
                "SELECT tw.task_id, r.name \
                 FROM thread_work tw \
                 JOIN rooms r ON r.id = tw.room_id \
                 WHERE tw.pid = ? \
                   AND tw.parent_thread_id IS NULL \
                   AND tw.kind IS NULL \
                   AND tw.status IN ('todo', 'working', 'waiting') \
                   AND (tw.parked_until IS NULL OR tw.parked_until <= ?) \
                 ORDER BY tw.task_id ASC",
                vec![pid.get().into(), now_text.into()],
            ))
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let tid: i64 = row.try_get_by_index(0)?;
            let title: String = row.try_get_by_index(1)?;
            out.push((TaskId::new(tid), title));
        }
        Ok(out)
    }

    /// Tasks (findings too) changed after `after` (every one without it), the least recently
    /// changed first, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn changed_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> Result<Vec<Task>, DbError> {
        let mut query = thread_work::Entity::find();
        if let Some(after) = after {
            query = query.filter(thread_work::Column::Updated.gt(millis(after)));
        }
        let rows = query
            .order_by_asc(thread_work::Column::Updated)
            .order_by_asc(thread_work::Column::TaskId)
            .limit(limit)
            .all(&self.read_conn)
            .await?;
        materialize(&self.read_conn, rows).await
    }

    /// Every task's history lines after line `after`, oldest first, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn lines_after(&self, after: i64, limit: u64) -> Result<Vec<TaskLine>, DbError> {
        let lines = message::Entity::find()
            .filter(message::Column::EventWho.is_not_null())
            .filter(message::Column::Id.gt(after))
            .order_by_asc(message::Column::Id)
            .limit(limit)
            .all(&self.read_conn)
            .await?;
        let room_ids: Vec<i64> = lines.iter().map(|line| line.room_id).collect();
        if room_ids.is_empty() {
            return Ok(Vec::new());
        }
        let meta: HashMap<i64, (i64, String)> = {
            let tw_rows: Vec<(i64, i64)> = thread_work::Entity::find()
                .select_only()
                .columns([thread_work::Column::RoomId, thread_work::Column::TaskId])
                .filter(thread_work::Column::RoomId.is_in(room_ids.clone()))
                .into_tuple()
                .all(&self.read_conn)
                .await?;
            let names: HashMap<i64, String> = room::Entity::find()
                .select_only()
                .columns([room::Column::Id, room::Column::Name])
                .filter(room::Column::Id.is_in(room_ids))
                .into_tuple::<(i64, String)>()
                .all(&self.read_conn)
                .await?
                .into_iter()
                .collect();
            tw_rows
                .into_iter()
                .map(|(rid, tid)| (rid, (tid, names.get(&rid).cloned().unwrap_or_default())))
                .collect()
        };
        let mut out = Vec::with_capacity(lines.len());
        for row in lines {
            let Some((task_id, title)) = meta.get(&row.room_id).cloned() else {
                continue;
            };
            out.push(TaskLine {
                id: row.id,
                task: TaskId::new(task_id),
                title,
                line: history_line(row)?,
            });
        }
        Ok(out)
    }

    /// When the assistant or a worker last changed each of `ids` that they did: the time of its
    /// last history line of theirs, the server's own bookkeeping lines
    /// ([`opensecond_core::task::session::is_bookkeeping`]) left out.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn last_worked(
        &self,
        ids: &[TaskId],
    ) -> Result<BTreeMap<TaskId, Timestamp>, DbError> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let room_map: HashMap<i64, TaskId> = thread_work::Entity::find()
            .select_only()
            .columns([thread_work::Column::RoomId, thread_work::Column::TaskId])
            .filter(thread_work::Column::TaskId.is_in(ids.iter().map(|id| id.get())))
            .into_tuple::<(i64, i64)>()
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(|(rid, tid)| (rid, TaskId::new(tid)))
            .collect();
        if room_map.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut query = message::Entity::find()
            .select_only()
            .column(message::Column::RoomId)
            .column_as(message::Column::CreatedAt.max(), "at")
            .filter(message::Column::RoomId.is_in(room_map.keys().copied()))
            .filter(
                message::Column::EventWho.is_in([Who::Assistant.as_str(), Who::Worker.as_str()]),
            );
        for pattern in opensecond_core::task::session::bookkeeping_patterns() {
            query = query.filter(message::Column::Text.not_like(pattern));
        }
        let rows = query
            .group_by(message::Column::RoomId)
            .into_tuple::<(i64, Option<i64>)>()
            .all(&self.read_conn)
            .await?;
        let mut out = BTreeMap::new();
        for (room_id, at) in rows {
            if let (Some(&task_id), Some(at)) = (room_map.get(&room_id), at) {
                out.insert(task_id, instant(at)?);
            }
        }
        Ok(out)
    }

    /// Its history, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn history(&self, id: TaskId) -> Result<Vec<HistoryLine>, DbError> {
        let Some(room_id) = opt_thread_room_of(&self.read_conn, id).await? else {
            return Ok(Vec::new());
        };
        message::Entity::find()
            .filter(message::Column::RoomId.eq(room_id))
            .filter(message::Column::EventWho.is_not_null())
            .order_by_asc(message::Column::CreatedAt)
            .order_by_asc(message::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(history_line)
            .collect()
    }

    /// Adds a line to its history (and makes it the task's last line); `false` when there is
    /// no such task.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn note(
        &self,
        id: TaskId,
        who: Who,
        text: &str,
        now: Timestamp,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        if find(&txn, id).await?.is_none() {
            return Ok(false);
        }
        note(&txn, id, who, text, now).await?;
        txn.commit().await?;
        Ok(true)
    }

    /// [`Self::note`], of `kind` and with the result round it published.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn note_as(
        &self,
        id: TaskId,
        who: Who,
        text: &str,
        kind: LineKind,
        round: Option<i64>,
        now: Timestamp,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        if find(&txn, id).await?.is_none() {
            return Ok(false);
        }
        note_answering(&txn, id, who, text, None, (kind, round), now).await?;
        txn.commit().await?;
        Ok(true)
    }

    /// [`Self::note_as`], returning the inserted unified `messages` row so callers can broadcast
    /// it over `LiveHub` without appending a duplicate message.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn note_as_returning_message(
        &self,
        id: TaskId,
        who: Who,
        text: &str,
        kind: LineKind,
        round: Option<i64>,
        now: Timestamp,
    ) -> Result<Option<Message>, DbError> {
        let txn = begin_write(&self.conn).await?;
        if find(&txn, id).await?.is_none() {
            return Ok(None);
        }
        let msg = note_answering_row(&txn, id, who, text, None, (kind, round), now).await?;
        txn.commit().await?;
        Ok(Some(crate::messages::from_row(msg)?))
    }

    /// Dates a done task's finish `at` (the day it really happened, for its week): false when
    /// there is no such task or it isn't done.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn done_on(&self, id: TaskId, at: Timestamp) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let ts = millis(at);
        let done = thread_work::Entity::update_many()
            .col_expr(thread_work::Column::DoneAt, Expr::value(ts))
            .col_expr(
                thread_work::Column::FirstDoneAt,
                Expr::cust_with_values("COALESCE(first_done_at, ?)", [ts]),
            )
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .filter(thread_work::Column::Status.eq(Status::Done.as_str()))
            .exec(&txn)
            .await?;
        if done.rows_affected > 0
            && let Some(room_id) = opt_thread_room_of(&txn, id).await?
        {
            let rid = RoomId::new(room_id);
            let space_id = crate::sync_changes::room_space_in_tx(&txn, rid).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Thread,
                    room_id.to_string(),
                    Some(rid),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    at,
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(done.rows_affected > 0)
    }

    /// Makes a task (and its bounded Thread room atomically), as `by` asked.
    ///
    /// # Errors
    ///
    /// [`TaskStoreError::Refused`] when a rule says no, [`TaskStoreError::Tree`] when creating a
    /// thread violates tree invariants, [`TaskStoreError::Db`] when the database fails.
    pub async fn create(
        &self,
        new: NewTask,
        by: Who,
        now: Timestamp,
    ) -> Result<Task, TaskStoreError> {
        self.create_with_thread(new, by, now)
            .await
            .map(|(task, _)| task)
    }

    /// Changes a task, as `by` asked (`said`: the history line for a status change, in place of
    /// the usual one), with everything that follows from it.
    ///
    /// # Errors
    ///
    /// [`TaskStoreError::Refused`] when a rule says no, [`TaskStoreError::Db`] when the
    /// database fails.
    pub async fn update(
        &self,
        id: TaskId,
        change: TaskChange,
        by: Who,
        said: Option<&str>,
        now: Timestamp,
    ) -> Result<Task, TaskStoreError> {
        let txn = begin_write(&self.conn).await?;
        let task = update(&txn, id, change, by, said, now, 0).await?;
        if let Some(room_id) = opt_thread_room_of(&txn, id).await? {
            let rid = RoomId::new(room_id);
            let space_id = crate::sync_changes::room_space_in_tx(&txn, rid).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Thread,
                    room_id.to_string(),
                    Some(rid),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    now,
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(task)
    }

    /// Puts the ask in front of the person: the task waits, with its decision (JSON), its
    /// action and its decide-by day, and comes back from an archive's park; `line` goes to its
    /// thread's unified `messages` stream, and that message's id is the ask's id.
    ///
    /// # Errors
    ///
    /// [`TaskStoreError::Refused`] when there is no such task, [`TaskStoreError::Db`].
    #[expect(clippy::too_many_arguments, reason = "an ask's parts, each a column")]
    pub async fn ask(
        &self,
        id: TaskId,
        decision: String,
        action: String,
        decide_by: Option<Date>,
        line: &str,
        by: Who,
        now: Timestamp,
    ) -> Result<(Task, AskId), TaskStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .one(&txn)
            .await?
            .ok_or(TaskRefusal::NoTask(id))?;
        let mut active = row.clone().into_active_model();
        let next_work_status = if row.work_status.as_deref() == Some("in_review") {
            "in_review"
        } else {
            "working"
        };
        active.status = Set(Status::Waiting.as_str().to_owned());
        active.work_status = Set(Some(next_work_status.to_owned()));
        active.decision = Set(Some(decision));
        active.action = Set(Some(action));
        active.decide_by = Set(decide_by.map(|d| d.to_string()));
        active.updated = Set(millis(now));
        if row.parked_until.as_deref() == Some(PARKED_BY_ARCHIVE) {
            active.parked_until = Set(None);
        }
        active.update(&txn).await?;
        let ask = note_kind(&txn, id, by, line, LineKind::Ask, now).await?;
        thread_work::Entity::update_many()
            .col_expr(thread_work::Column::LastAsk, Expr::value(ask))
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .exec(&txn)
            .await?;
        plan::reconcile_for_status(&txn, id, Status::Waiting, now).await?;
        let task = find(&txn, id).await?.ok_or(TaskRefusal::NoTask(id))?;
        let rid = RoomId::new(row.room_id);
        let space_id = crate::sync_changes::room_space_in_tx(&txn, rid).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Thread,
                row.room_id.to_string(),
                Some(rid),
                space_id,
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok((task, AskId::new(ask)))
    }

    /// Updates an open ask's decision record in place on an unchanged re-check without inserting
    /// a new message row or changing `last_ask` or `last_note`. Returns `Ok(None)` when the task
    /// is not waiting, has no prior ask record, or its current `last_ask` does not match
    /// `expected_ask` so the caller allocates a new ask instead.
    ///
    /// # Errors
    ///
    /// [`TaskStoreError::Refused`] when there is no such task, [`TaskStoreError::Db`].
    pub async fn recheck_ask(
        &self,
        id: TaskId,
        expected_ask: AskId,
        decision: String,
        action: String,
        decide_by: Option<Date>,
        now: Timestamp,
    ) -> Result<Option<(Task, AskId)>, TaskStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .one(&txn)
            .await?
            .ok_or(TaskRefusal::NoTask(id))?;
        if row.status != Status::Waiting.as_str() || row.last_ask != Some(expected_ask.get()) {
            return Ok(None);
        }
        if let Some(room_id) = opt_thread_room_of(&txn, id).await?
            && message::Entity::find()
                .filter(message::Column::RoomId.eq(room_id))
                .filter(message::Column::EventAnswers.eq(expected_ask.get()))
                .one(&txn)
                .await?
                .is_some()
        {
            return Ok(None);
        }
        let mut active = row.clone().into_active_model();
        let next_work_status = if row.work_status.as_deref() == Some("in_review") {
            "in_review"
        } else {
            "working"
        };
        active.status = Set(Status::Waiting.as_str().to_owned());
        active.work_status = Set(Some(next_work_status.to_owned()));
        active.decision = Set(Some(decision));
        active.action = Set(Some(action));
        active.decide_by = Set(decide_by.map(|d| d.to_string()));
        active.updated = Set(millis(now));
        if row.parked_until.as_deref() == Some(PARKED_BY_ARCHIVE) {
            active.parked_until = Set(None);
        }
        active.update(&txn).await?;
        plan::reconcile_for_status(&txn, id, Status::Waiting, now).await?;
        let task = find(&txn, id).await?.ok_or(TaskRefusal::NoTask(id))?;
        txn.commit().await?;
        Ok(Some((task, expected_ask)))
    }

    /// Reads minimal ask state for `task_ids` in one query to hydrate inline decision blocks.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn ask_hydration_rows(
        &self,
        task_ids: &[TaskId],
    ) -> Result<BTreeMap<TaskId, AskHydrationRow>, DbError> {
        let mut out = BTreeMap::new();
        if task_ids.is_empty() {
            return Ok(out);
        }
        let rows = thread_work::Entity::find()
            .select_only()
            .columns([
                thread_work::Column::TaskId,
                thread_work::Column::Status,
                thread_work::Column::Decision,
                thread_work::Column::Action,
                thread_work::Column::LastAsk,
                thread_work::Column::Updated,
            ])
            .filter(thread_work::Column::TaskId.is_in(task_ids.iter().map(|id| id.get())))
            .into_tuple::<(
                i64,
                String,
                Option<String>,
                Option<String>,
                Option<i64>,
                i64,
            )>()
            .all(&self.conn)
            .await?;
        for (task_id, status, decision, action, last_ask, updated) in rows {
            let tid = TaskId::new(task_id);
            out.insert(
                tid,
                AskHydrationRow {
                    task_id: tid,
                    status: Status::parse(&status).unwrap_or(Status::Todo),
                    decision,
                    action,
                    last_ask: last_ask.map(AskId::new),
                    updated: instant(updated)?,
                },
            );
        }
        Ok(out)
    }

    /// Reads the latest answer message for each ask in `ask_ids` in one query.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn answers_for_asks(
        &self,
        ask_ids: &[AskId],
    ) -> Result<BTreeMap<AskId, HistoryLine>, DbError> {
        let mut out = BTreeMap::new();
        if ask_ids.is_empty() {
            return Ok(out);
        }
        let rows = message::Entity::find()
            .filter(message::Column::EventAnswers.is_in(ask_ids.iter().map(|id| id.get())))
            .order_by_asc(message::Column::CreatedAt)
            .order_by_asc(message::Column::Id)
            .all(&self.conn)
            .await?;
        for row in rows {
            if let Some(ask_id) = row.event_answers.map(AskId::new) {
                out.insert(ask_id, history_line(row)?);
            }
        }
        Ok(out)
    }

    /// The person's answer `text` to the task's latest ask goes to its history, naming that
    /// ask, read in the same transaction; `false` when there is no such task.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn answer(
        &self,
        id: TaskId,
        who: Who,
        text: &str,
        now: Timestamp,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .one(&txn)
            .await?
        else {
            return Ok(false);
        };
        let ask = row.last_ask.map(AskId::new);
        note_answering(&txn, id, who, text, ask, (LineKind::Message, None), now).await?;
        let rid = RoomId::new(row.room_id);
        let space_id = crate::sync_changes::room_space_in_tx(&txn, rid).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Thread,
                row.room_id.to_string(),
                Some(rid),
                space_id,
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(true)
    }

    /// The task's latest ask; none when it was never asked anything, or there is no such task.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn last_ask(&self, id: TaskId) -> Result<Option<AskId>, DbError> {
        Ok(thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::LastAsk)
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .into_tuple::<Option<i64>>()
            .one(&self.conn)
            .await?
            .flatten()
            .map(AskId::new))
    }

    /// The person's answers to the ask `ask` of the task, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn answers_to(&self, id: TaskId, ask: AskId) -> Result<Vec<HistoryLine>, DbError> {
        let Some(room_id) = opt_thread_room_of(&self.conn, id).await? else {
            return Ok(Vec::new());
        };
        message::Entity::find()
            .filter(message::Column::RoomId.eq(room_id))
            .filter(message::Column::EventAnswers.eq(ask.get()))
            .order_by_asc(message::Column::CreatedAt)
            .order_by_asc(message::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(history_line)
            .collect()
    }

    /// Sets what its worker carries on with: `text` after what it has, and the task back to to
    /// do (its ask cleared) unless `keep_status`.
    ///
    /// # Errors
    ///
    /// [`TaskStoreError::Refused`] when there is no such task, [`TaskStoreError::Db`].
    pub async fn queue_next(
        &self,
        id: TaskId,
        text: &str,
        reopen: bool,
        now: Timestamp,
    ) -> Result<(), TaskStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .one(&txn)
            .await?
            .ok_or(TaskRefusal::NoTask(id))?;
        let next = match row.next.as_deref() {
            Some(was) if !was.is_empty() => format!("{was}\n\n{text}"),
            _ => text.to_owned(),
        };
        let mut active = row.into_active_model();
        active.next = Set(Some(next));
        if reopen {
            active.status = Set(Status::Todo.as_str().to_owned());
            active.decision = Set(None);
            active.action = Set(None);
            active.decide_by = Set(None);
        }
        active.updated = Set(millis(now));
        active.update(&txn).await?;
        if reopen {
            plan::reconcile_for_status(&txn, id, Status::Todo, now).await?;
        }
        txn.commit().await?;
        Ok(())
    }

    /// Top-level tasks done from `from` to just before `to`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn count_done(&self, from: Timestamp, to: Timestamp) -> Result<u64, DbError> {
        Ok(thread_work::Entity::find()
            .filter(thread_work::Column::Status.eq(Status::Done.as_str()))
            .filter(thread_work::Column::ParentThreadId.is_null())
            .filter(thread_work::Column::DoneAt.gte(millis(from)))
            .filter(thread_work::Column::DoneAt.lt(millis(to)))
            .count(&self.conn)
            .await?)
    }

    /// Completion timestamps for top-level tasks finished in `[from, to)`, allowing callers to
    /// bucket multiple weeks from a single index scan.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn done_timestamps_between(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<Vec<Timestamp>, DbError> {
        let rows: Vec<Option<i64>> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::DoneAt)
            .filter(thread_work::Column::Status.eq(Status::Done.as_str()))
            .filter(thread_work::Column::ParentThreadId.is_null())
            .filter(thread_work::Column::DoneAt.gte(millis(from)))
            .filter(thread_work::Column::DoneAt.lt(millis(to)))
            .into_tuple()
            .all(&self.conn)
            .await?;
        rows.into_iter().flatten().map(instant).collect()
    }

    /// Top-level tasks done since `since`, newest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn done_since(&self, since: Timestamp) -> Result<Vec<Task>, DbError> {
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::Status.eq(Status::Done.as_str()))
            .filter(thread_work::Column::ParentThreadId.is_null())
            .filter(thread_work::Column::DoneAt.gte(millis(since)))
            .order_by_desc(thread_work::Column::DoneAt)
            .all(&self.conn)
            .await?;
        materialize(&self.conn, rows).await
    }

    /// Every task (subtasks too, findings never) done from `from` to just before `to`, oldest
    /// first: the steps the goals' momentum counts.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn done_between(&self, from: Timestamp, to: Timestamp) -> Result<Vec<Task>, DbError> {
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::Status.eq(Status::Done.as_str()))
            .filter(thread_work::Column::Kind.is_null())
            .filter(thread_work::Column::DoneAt.gte(millis(from)))
            .filter(thread_work::Column::DoneAt.lt(millis(to)))
            .order_by_asc(thread_work::Column::DoneAt)
            .all(&self.conn)
            .await?;
        materialize(&self.conn, rows).await
    }

    /// Ensures every work thread's `rooms.space_id` is populated (no-op when already set).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn fill_spaces(&self) -> Result<u64, DbError> {
        fill_task_spaces(&self.conn).await
    }

    /// The Space of the Channel (room) `room`, when there is such a room.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn space_of_room(&self, room: RoomId) -> Result<Option<SpaceId>, DbError> {
        room_space(&self.read_conn, room).await
    }

    /// When the first task was made.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn first_created(&self) -> Result<Option<Timestamp>, DbError> {
        let room_ids: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::RoomId)
            .into_tuple()
            .all(&self.conn)
            .await?;
        if room_ids.is_empty() {
            return Ok(None);
        }
        let first: Option<i64> = room::Entity::find()
            .select_only()
            .column(room::Column::CreatedAt)
            .filter(room::Column::Id.is_in(room_ids))
            .order_by_asc(room::Column::CreatedAt)
            .into_tuple()
            .one(&self.conn)
            .await?;
        first.map(instant).transpose()
    }

    /// The tasks waiting on the person with a decision.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn asking(&self) -> Result<Vec<Task>, DbError> {
        let rows = thread_work::Entity::find()
            .filter(thread_work::Column::Status.eq(Status::Waiting.as_str()))
            .filter(thread_work::Column::Decision.is_not_null())
            .all(&self.conn)
            .await?;
        materialize(&self.conn, rows).await
    }

    /// Writes its worker's columns as the worker area keeps them: its unit while one runs, and
    /// its session once one ran.
    ///
    /// # Errors
    ///
    /// [`TaskStoreError::Refused`] when there is no such task, [`TaskStoreError::Db`].
    pub async fn set_worker(
        &self,
        id: TaskId,
        unit: Option<String>,
        session: Option<String>,
    ) -> Result<(), TaskStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .one(&txn)
            .await?
            .ok_or(TaskRefusal::NoTask(id))?;
        let room_id = row.room_id;
        let mut active = row.into_active_model();
        active.unit = Set(unit);
        if session.is_some() {
            active.session = Set(session);
        }
        active.update(&txn).await?;
        let rid = RoomId::new(room_id);
        let space_id = crate::sync_changes::room_space_in_tx(&txn, rid).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Thread,
                room_id.to_string(),
                Some(rid),
                space_id,
                opensecond_core::sync::SyncOp::Upsert,
                Timestamp::now(),
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(())
    }

    /// Marks the task as made automatically for the runner session `session`; `false` when
    /// there is no such task.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn set_made_for_session(&self, id: TaskId, session: &str) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let updated = thread_work::Entity::update_many()
            .col_expr(
                thread_work::Column::MadeForSession,
                Expr::value(session.to_owned()),
            )
            .col_expr(
                thread_work::Column::WorkKind,
                Expr::cust("CASE WHEN kind = 'finding' THEN 'finding' ELSE 'session_task' END"),
            )
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .exec(&txn)
            .await?;
        txn.commit().await?;
        Ok(updated.rows_affected > 0)
    }

    /// The runner session the task was made for automatically, if it was.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn made_for_session(&self, id: TaskId) -> Result<Option<String>, DbError> {
        Ok(thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::MadeForSession)
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .into_tuple::<Option<String>>()
            .one(&self.conn)
            .await?
            .flatten())
    }
}

/// The `kind` of a finding's row.
const FINDING: &str = "finding";

pub(crate) fn date(text: Option<&str>) -> Option<Date> {
    text.and_then(|text| text.parse::<Date>().ok())
}

pub(super) async fn opt_thread_room_of(
    conn: &impl ConnectionTrait,
    id: TaskId,
) -> Result<Option<i64>, DbError> {
    thread_work::Entity::find()
        .select_only()
        .column(thread_work::Column::RoomId)
        .filter(thread_work::Column::TaskId.eq(id.get()))
        .into_tuple::<i64>()
        .one(conn)
        .await
        .map_err(Into::into)
}

pub(super) async fn thread_room_and_assignee_of(
    conn: &impl ConnectionTrait,
    id: TaskId,
) -> Result<(i64, Option<String>), DbError> {
    thread_work::Entity::find()
        .select_only()
        .columns([
            thread_work::Column::RoomId,
            thread_work::Column::AssigneeAgentId,
        ])
        .filter(thread_work::Column::TaskId.eq(id.get()))
        .into_tuple::<(i64, Option<String>)>()
        .one(conn)
        .await?
        .ok_or_else(|| {
            DbError::Query(DbErr::RecordNotFound(format!(
                "no thread_work for task {}",
                id.get()
            )))
        })
}

pub(super) async fn thread_room_of(
    conn: &impl ConnectionTrait,
    id: TaskId,
) -> Result<i64, DbError> {
    opt_thread_room_of(conn, id).await?.ok_or_else(|| {
        DbError::Query(DbErr::RecordNotFound(format!(
            "no thread_work for task {}",
            id.get()
        )))
    })
}

pub(super) async fn next_task_id(conn: &impl ConnectionTrait) -> Result<TaskId, DbError> {
    let max_existing: Option<i64> = thread_work::Entity::find()
        .select_only()
        .column_as(thread_work::Column::TaskId.max(), "max_id")
        .into_tuple::<Option<i64>>()
        .one(conn)
        .await?
        .flatten();
    let min_next = Ord::max(max_existing.unwrap_or(0).saturating_add(1), 1);
    let seq_row = thread_work_seq::Entity::find_by_id(1).one(conn).await?;
    let next = if let Some(row) = seq_row {
        let chosen = Ord::max(row.next_task_id, min_next);
        let mut active = row.into_active_model();
        active.next_task_id = Set(chosen.saturating_add(1));
        active.update(conn).await?;
        chosen
    } else {
        thread_work_seq::Entity::insert(thread_work_seq::ActiveModel {
            id: Set(1),
            next_task_id: Set(min_next.saturating_add(1)),
        })
        .exec(conn)
        .await?;
        min_next
    };
    Ok(TaskId::new(next))
}

async fn materialize_one(
    conn: &impl ConnectionTrait,
    tw: thread_work::Model,
) -> Result<Task, DbError> {
    let mut list = materialize(conn, vec![tw]).await?;
    list.pop()
        .ok_or_else(|| DbError::Query(DbErr::RecordNotFound("thread room missing".to_owned())))
}

#[expect(
    clippy::too_many_lines,
    reason = "joins thread_work rows with room identity, space, and timestamp fields"
)]
async fn materialize(
    conn: &impl ConnectionTrait,
    rows: Vec<thread_work::Model>,
) -> Result<Vec<Task>, DbError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut room_ids: Vec<i64> = rows.iter().map(|r| r.room_id).collect();
    for r in &rows {
        if let Some(p) = r.parent_thread_id {
            room_ids.push(p);
        }
        if let Some(f) = r.fixed_by_thread_id {
            room_ids.push(f);
        }
    }
    room_ids.sort_unstable();
    room_ids.dedup();

    let rooms_meta: HashMap<i64, (String, i64, i64)> = room::Entity::find()
        .select_only()
        .columns([
            room::Column::Id,
            room::Column::Name,
            room::Column::CreatedAt,
            room::Column::SpaceId,
        ])
        .filter(room::Column::Id.is_in(room_ids.clone()))
        .into_tuple::<(i64, String, i64, i64)>()
        .all(conn)
        .await?
        .into_iter()
        .map(|(id, name, created, space_id)| (id, (name, created, space_id)))
        .collect();

    let mut ref_rooms: Vec<i64> = rows
        .iter()
        .flat_map(|r| {
            [r.parent_thread_id, r.fixed_by_thread_id]
                .into_iter()
                .flatten()
        })
        .collect();
    ref_rooms.sort_unstable();
    ref_rooms.dedup();
    let room_to_task: HashMap<i64, TaskId> = if ref_rooms.is_empty() {
        HashMap::new()
    } else {
        thread_work::Entity::find()
            .select_only()
            .columns([thread_work::Column::RoomId, thread_work::Column::TaskId])
            .filter(thread_work::Column::RoomId.is_in(ref_rooms))
            .into_tuple::<(i64, i64)>()
            .all(conn)
            .await?
            .into_iter()
            .map(|(rid, tid)| (rid, TaskId::new(tid)))
            .collect()
    };

    rows.into_iter()
        .map(|row| {
            let (title, created, space_id) =
                rooms_meta.get(&row.room_id).cloned().ok_or_else(|| {
                    DbError::Query(DbErr::RecordNotFound(format!(
                        "missing room {} for thread_work task {}",
                        row.room_id, row.task_id
                    )))
                })?;
            Ok(Task {
                id: TaskId::new(row.task_id),
                owner: Owner::parse(&row.owner).unwrap_or(Owner::Person),
                status: Status::parse(&row.status).unwrap_or(Status::Todo),
                goal: row.goal.map(GoalId::new),
                pid: row.pid.map(ProjectId::new),
                size: row.size.as_deref().and_then(Size::parse),
                due: date(row.due.as_deref()),
                decide_by: date(row.decide_by.as_deref()),
                created: instant(created)?,
                updated: instant(row.updated)?,
                done_at: row.done_at.map(instant).transpose()?,
                parent: row
                    .parent_thread_id
                    .and_then(|rid| room_to_task.get(&rid).copied()),
                area: row.area.map(AreaId::new),
                finding: row.kind.as_deref() == Some(FINDING),
                landed: row.landed.as_deref().and_then(Landed::parse),
                fixed_by: row
                    .fixed_by_thread_id
                    .and_then(|rid| room_to_task.get(&rid).copied()),
                title,
                body: row.body,
                project: row.project,
                hard: row.hard,
                priority: row.priority,
                today: row.today,
                parked_until: row.parked_until,
                decision: row.decision,
                action: row.action,
                last: row.last_note,
                progress: row.progress,
                total: row.total,
                unit: row.count_unit,
                tracked: row.tracked,
                eta: row.eta,
                ultra: row.ultra,
                model: row.model,
                runner: row.runner,
                next: row.next,
                worker: row.unit,
                session: row.session,
                requested: row.requested,
                requested_by: row.requested_by,
                verified_requester: row.verified_requester,
                space: Some(SpaceId::new(space_id)),
                room: row.origin_room.map(RoomId::new),
                assignee_agent_id: row
                    .assignee_agent_id
                    .as_deref()
                    .and_then(|raw| opensecond_core::agents::AgentId::parse(raw).ok()),
                fence_token: u64::try_from(row.fence_token).unwrap_or(1),
            })
        })
        .collect()
}

pub(super) async fn find_many_ordered(
    conn: &impl ConnectionTrait,
    ordered_ids: &[i64],
) -> Result<Vec<Task>, DbError> {
    if ordered_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = thread_work::Entity::find()
        .filter(thread_work::Column::TaskId.is_in(ordered_ids.iter().copied()))
        .all(conn)
        .await?;
    let mut by_id: HashMap<i64, Task> = materialize(conn, rows)
        .await?
        .into_iter()
        .map(|t| (t.id.get(), t))
        .collect();
    Ok(ordered_ids
        .iter()
        .filter_map(|id| by_id.remove(id))
        .collect())
}

async fn find(conn: &impl ConnectionTrait, id: TaskId) -> Result<Option<Task>, DbError> {
    let Some(tw) = thread_work::Entity::find()
        .filter(thread_work::Column::TaskId.eq(id.get()))
        .one(conn)
        .await?
    else {
        return Ok(None);
    };
    materialize_one(conn, tw).await.map(Some)
}

async fn under(
    conn: &impl ConnectionTrait,
    id: TaskId,
    findings: bool,
) -> Result<Vec<Task>, DbError> {
    let Some(parent_room) = opt_thread_room_of(conn, id).await? else {
        return Ok(Vec::new());
    };
    let kind = if findings {
        thread_work::Column::Kind.eq(FINDING)
    } else {
        thread_work::Column::Kind.is_null()
    };
    let rows = thread_work::Entity::find()
        .filter(thread_work::Column::ParentThreadId.eq(parent_room))
        .filter(kind)
        .order_by_asc(thread_work::Column::TaskId)
        .all(conn)
        .await?;
    materialize(conn, rows).await
}

type LightRow = (
    i64,
    i64,
    Option<i64>,
    String,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
);

async fn family(conn: &impl ConnectionTrait) -> Result<Family, DbError> {
    let rows: Vec<LightRow> = thread_work::Entity::find()
        .select_only()
        .columns([
            thread_work::Column::RoomId,
            thread_work::Column::TaskId,
            thread_work::Column::ParentThreadId,
            thread_work::Column::Status,
            thread_work::Column::Progress,
            thread_work::Column::Total,
            thread_work::Column::CountUnit,
            thread_work::Column::Kind,
        ])
        .into_tuple()
        .all(conn)
        .await?;
    let room_to_task: HashMap<i64, TaskId> = rows
        .iter()
        .map(|(rid, tid, ..)| (*rid, TaskId::new(*tid)))
        .collect();
    Ok(Family::new(rows.into_iter().map(
        |(_rid, id, parent_room, status, progress, total, unit, kind)| Light {
            id: TaskId::new(id),
            parent: parent_room.and_then(|pr| room_to_task.get(&pr).copied()),
            status: Status::parse(&status).unwrap_or(Status::Todo),
            progress,
            total,
            unit,
            finding: kind.as_deref() == Some(FINDING),
        },
    )))
}

/// Adds a trace line to a task's history (and makes it the task's last line); its message id.
async fn note(
    conn: &impl ConnectionTrait,
    id: TaskId,
    who: Who,
    text: &str,
    now: Timestamp,
) -> Result<i64, DbError> {
    note_answering(conn, id, who, text, None, (LineKind::Trace, None), now).await
}

/// [`note`], of `kind`.
async fn note_kind(
    conn: &impl ConnectionTrait,
    id: TaskId,
    who: Who,
    text: &str,
    kind: LineKind,
    now: Timestamp,
) -> Result<i64, DbError> {
    note_answering(conn, id, who, text, None, (kind, None), now).await
}

async fn note_answering(
    conn: &impl ConnectionTrait,
    id: TaskId,
    who: Who,
    text: &str,
    answers: Option<AskId>,
    kind_round: (LineKind, Option<i64>),
    now: Timestamp,
) -> Result<i64, DbError> {
    let row = note_answering_row(conn, id, who, text, answers, kind_round, now).await?;
    Ok(row.id)
}

/// Inserts a unified history/event row into `messages` on the task's Thread room and updates
/// `thread_work.updated` + `thread_work.last_note`.
async fn note_answering_row(
    conn: &impl ConnectionTrait,
    id: TaskId,
    who: Who,
    text: &str,
    answers: Option<AskId>,
    (kind, round): (LineKind, Option<i64>),
    now: Timestamp,
) -> Result<message::Model, DbError> {
    let (room_id, assignee_agent_id) = thread_room_and_assignee_of(conn, id).await?;
    let author = match kind {
        LineKind::Trace => Author::Event,
        LineKind::Checkpoint | LineKind::Message | LineKind::Ask => match who {
            Who::Person => Author::User,
            Who::Assistant | Who::Worker => Author::Assistant,
        },
    };
    let author_agent_id = match author {
        Author::Assistant => Some(assignee_agent_id.unwrap_or_else(|| "main".to_owned())),
        Author::User | Author::Event => None,
    };
    let author_is_guest = match author_agent_id.as_deref() {
        Some(agent_id) => {
            crate::messages::resolve_author_is_guest(conn, RoomId::new(room_id), agent_id).await?
        }
        None => false,
    };
    let line = message::ActiveModel {
        room_id: Set(room_id),
        author: Set(author.into()),
        text: Set(text.to_owned()),
        created_at: Set(millis(now)),
        reply_to_id: Set(None),
        turn: Set(None),
        event_kind: Set(Some(kind.as_str().to_owned())),
        event_who: Set(Some(who.as_str().to_owned())),
        event_answers: Set(answers.map(AskId::get)),
        event_round: Set(round),
        legacy_event_id: Set(None),
        author_agent_id: Set(author_agent_id),
        author_is_guest: Set(author_is_guest),
        hop: Set(0),
        ..Default::default()
    }
    .insert(conn)
    .await?;
    thread_work::Entity::update_many()
        .col_expr(thread_work::Column::Updated, Expr::value(millis(now)))
        .col_expr(thread_work::Column::LastNote, Expr::value(text.to_owned()))
        .filter(thread_work::Column::TaskId.eq(id.get()))
        .exec(conn)
        .await?;
    Ok(line)
}

async fn touch(conn: &impl ConnectionTrait, id: TaskId, now: Timestamp) -> Result<(), DbError> {
    thread_work::Entity::update_many()
        .col_expr(thread_work::Column::Updated, Expr::value(millis(now)))
        .filter(thread_work::Column::TaskId.eq(id.get()))
        .exec(conn)
        .await?;
    Ok(())
}

async fn area_pid(conn: &impl ConnectionTrait, id: AreaId) -> Result<Option<ProjectId>, DbError> {
    Ok(area::Entity::find_by_id(id.get())
        .one(conn)
        .await?
        .map(|row| ProjectId::new(row.pid)))
}

#[expect(
    clippy::unused_async,
    reason = "kept async for callers inside the migration transaction helper"
)]
pub(crate) async fn fill_task_spaces(_conn: &impl ConnectionTrait) -> Result<u64, DbError> {
    // Under Phase 4, `space_id` lives exclusively on `rooms` and is non-null by schema.
    Ok(0)
}

async fn room_space(conn: &impl ConnectionTrait, id: RoomId) -> Result<Option<SpaceId>, DbError> {
    Ok(room::Entity::find_by_id(id.get())
        .one(conn)
        .await?
        .map(|row| SpaceId::new(row.space_id)))
}

async fn space_exists(conn: &impl ConnectionTrait, id: SpaceId) -> Result<bool, DbError> {
    Ok(space::Entity::find_by_id(id.get())
        .one(conn)
        .await?
        .is_some())
}

async fn project_space(
    conn: &impl ConnectionTrait,
    pid: ProjectId,
) -> Result<Option<SpaceId>, DbError> {
    Ok(room::Entity::find()
        .filter(room::Column::ProjectId.eq(pid.get()))
        .order_by_asc(room::Column::Id)
        .one(conn)
        .await?
        .map(|row| SpaceId::new(row.space_id)))
}

async fn new_space(
    conn: &impl ConnectionTrait,
    given: Option<SpaceId>,
    channel: Option<RoomId>,
    parent: Option<&Task>,
    pid: Option<ProjectId>,
) -> Result<SpaceId, TaskStoreError> {
    if let Some(space) = given.filter(|s| s.get() != 0) {
        if !space_exists(conn, space).await? {
            return Err(TaskRefusal::NoSpace(space).into());
        }
        return Ok(space);
    }
    if let Some(room) = channel
        && let Some(space) = room_space(conn, room).await?
    {
        return Ok(space);
    }
    if let Some(space) = parent.and_then(|p| p.space) {
        return Ok(space);
    }
    if let Some(pid) = pid
        && let Some(space) = project_space(conn, pid).await?
    {
        return Ok(space);
    }
    Ok(SpaceId::PERSONAL)
}

async fn parent_of(
    conn: &impl ConnectionTrait,
    parent: Option<TaskId>,
    me: Option<TaskId>,
    finding: bool,
) -> Result<Option<Task>, TaskStoreError> {
    let Some(parent) = parent.filter(|id| id.get() != 0) else {
        return Ok(None);
    };
    let p = find(conn, parent)
        .await?
        .ok_or(TaskRefusal::NoTask(parent))?;
    if p.finding {
        return Err(TaskRefusal::UnderAFinding(parent).into());
    }
    let tree = family(conn).await?;
    let ancestors = tree.ancestors(parent);
    if let Some(me) = me {
        if me == parent {
            return Err(TaskRefusal::OwnParent(parent).into());
        }
        if ancestors.contains(&me) {
            return Err(TaskRefusal::Loop { task: me, parent }.into());
        }
    }
    let depth = ancestors.len() + 2 + me.map_or(0, |me| tree.height(me));
    if depth > MAX_DEPTH && !finding {
        return Err(TaskRefusal::TooDeep.into());
    }
    Ok(Some(p))
}

#[expect(
    clippy::too_many_lines,
    reason = "creates bounded room, thread_work row, and Created trace in one transaction"
)]
async fn create(
    txn: &impl ConnectionTrait,
    mut new: NewTask,
    by: Who,
    now: Timestamp,
) -> Result<(Task, Room), TaskStoreError> {
    let requested_thread = new.thread.take();
    let title = new.title.trim().to_owned();
    if title.is_empty() {
        return Err(TaskRefusal::NoTitle.into());
    }
    if new.finding && new.parent.is_none_or(|p| p.get() == 0) {
        return Err(TaskRefusal::FindingWithoutScan.into());
    }
    if !new.finding && (new.landed.is_some() || new.fixed_by.is_some()) {
        return Err(TaskRefusal::FindingFieldsOnTask.into());
    }
    let fixed_by_thread_id = match new.fixed_by {
        Some(fix) => Some(
            opt_thread_room_of(txn, fix)
                .await?
                .ok_or(TaskRefusal::NoFix(fix))?,
        ),
        None => None,
    };
    let parent = parent_of(txn, new.parent, None, new.finding).await?;
    let parent_thread_id = match &parent {
        Some(p) => Some(thread_room_of(txn, p.id).await?),
        None => None,
    };
    let channel = new.room;
    if let Some(p) = &parent {
        new.owner = Some(if new.finding {
            Owner::Assistant
        } else {
            new.owner.unwrap_or(p.owner)
        });
        new.pid = new.pid.or(p.pid);
        new.goal = new.goal.or(p.goal);
        new.area = p.area;
        new.tracked = new.tracked || p.tracked;
        if new.room.is_none() {
            new.room = p.room;
        }
    } else if let Some(area) = new.area.filter(|a| a.get() != 0) {
        let pid = area_pid(txn, area)
            .await?
            .ok_or(TaskRefusal::NoArea(area))?;
        if new
            .pid
            .is_some_and(|given| given.get() != 0 && given != pid)
        {
            return Err(TaskRefusal::AreaElsewhere(area).into());
        }
        new.pid = Some(pid);
    }
    let space = new_space(txn, new.space, channel, parent.as_ref(), new.pid).await?;
    let landed = new.finding.then(|| new.landed.unwrap_or(Landed::Unchecked));
    let status = landed.map_or(Status::Todo, Landed::status);

    let id = next_task_id(txn).await?;

    // Allocate the bounded Thread room FIRST (so thread_work.room_id FK is satisfied immediately).
    let thread_room = if let Some(spec) = requested_thread {
        crate::rooms::insert_thread(
            txn,
            &crate::rooms::NewThreadRoom {
                parent: spec.parent,
                task: id,
                anchor: spec.anchor,
                name: spec.name.unwrap_or_else(|| title.clone()),
                project: new.pid,
            },
            parent_thread_id.map(RoomId::new),
            now,
        )
        .await?
    } else {
        let home = match parent_thread_id {
            Some(pr) => RoomId::new(pr),
            None => threads::home_room(txn, id, new.pid, new.room).await?,
        };
        let spec = crate::rooms::NewThreadRoom {
            parent: home,
            task: id,
            anchor: None,
            name: title.clone(),
            project: new.pid,
        };
        match crate::rooms::insert_thread(txn, &spec, parent_thread_id.map(RoomId::new), now).await
        {
            Ok(r) => r,
            Err(crate::rooms::RoomStoreError::Tree(_)) if home != RoomId::MAIN => {
                crate::rooms::insert_thread(
                    txn,
                    &crate::rooms::NewThreadRoom {
                        parent: RoomId::MAIN,
                        ..spec
                    },
                    None,
                    now,
                )
                .await?
            }
            Err(e) => return Err(e.into()),
        }
    };

    // Align the Thread room's space_id when an explicit space was given or differs from `space`.
    let current_space = room::Entity::find_by_id(thread_room.id.get())
        .select_only()
        .column(room::Column::SpaceId)
        .into_tuple::<i64>()
        .one(txn)
        .await?;
    if new.space.is_some() || current_space != Some(space.get()) {
        room::Entity::update_many()
            .col_expr(room::Column::SpaceId, Expr::value(space.get()))
            .filter(room::Column::Id.eq(thread_room.id.get()))
            .exec(txn)
            .await?;
    }

    let initial_assignee = if let Some(origin_room) = new.room
        && let Some(agent_row) = crate::entity::configured_agent::Entity::find()
            .filter(crate::entity::configured_agent::Column::DmRoomId.eq(origin_room.get()))
            .filter(crate::entity::configured_agent::Column::Id.ne("main"))
            .one(txn)
            .await?
        && let Ok(agent_id) = opensecond_core::agents::AgentId::parse(&agent_row.id)
    {
        opensecond_core::task::ThreadAssignee::Agent(agent_id)
    } else if let Some(parent_agent_id) = parent
        .as_ref()
        .and_then(|p| p.assignee_agent_id.as_ref())
        .filter(|id| !id.is_main())
    {
        opensecond_core::task::ThreadAssignee::Agent(parent_agent_id.clone())
    } else if new.room.is_some_and(|r| r != RoomId::MAIN)
        && (new.requested_by.is_some() || new.verified_requester.is_some())
    {
        // Externally requested work in an unmapped non-Main room fails closed to the disabled
        // archived-agent tombstone until an agent is mapped onto that room.
        ensure_legacy_orphaned_tombstone(txn, now).await?;
        opensecond_core::task::ThreadAssignee::Agent(
            opensecond_core::agents::AgentId::LEGACY_ORPHANED,
        )
    } else {
        match new.owner.unwrap_or(Owner::Person) {
            Owner::Person => opensecond_core::task::ThreadAssignee::Human,
            Owner::Assistant => {
                opensecond_core::task::ThreadAssignee::Agent(opensecond_core::agents::AgentId::MAIN)
            }
        }
    };
    let is_issues_channel = match new.room {
        Some(origin) => room::Entity::find_by_id(origin.get())
            .one(txn)
            .await?
            .is_some_and(|r| r.task.is_none() && r.name.trim().eq_ignore_ascii_case("issues")),
        None => false,
    };
    let initial_work_kind = if new.finding {
        opensecond_core::work_item::WorkKind::Finding
    } else if parent_thread_id.is_some() {
        opensecond_core::work_item::WorkKind::Subtask
    } else if initial_assignee.agent_id().is_some() || is_issues_channel {
        opensecond_core::work_item::WorkKind::Issue
    } else {
        opensecond_core::work_item::WorkKind::PersonalTodo
    };
    let initial_work_status =
        opensecond_core::work_item::WorkStatus::from_legacy_status(status, false);
    let initial_first_done =
        (initial_work_status == opensecond_core::work_item::WorkStatus::Done).then(|| millis(now));
    let initial_closure_kind =
        (initial_work_status == opensecond_core::work_item::WorkStatus::Done).then(|| {
            opensecond_core::work_item::ClosureKind::Manual
                .as_str()
                .to_owned()
        });
    let mut work = thread_work::ActiveModel {
        room_id: Set(thread_room.id.get()),
        task_id: Set(id.get()),
        body: Set(new.body),
        owner: Set(initial_assignee.legacy_owner().as_str().to_owned()),
        status: Set(status.as_str().to_owned()),
        goal: Set(new.goal.map(GoalId::get)),
        project: Set(new.project),
        pid: Set(new.pid.map(ProjectId::get)),
        hard: Set(new.hard),
        size: Set(new.size.map(|s| s.as_str().to_owned())),
        priority: Set(new.priority.unwrap_or(3)),
        due: Set(new.due.map(|d| d.to_string())),
        today: Set(new.today),
        parked_until: Set(new.parked_until),
        decide_by: Set(None),
        decision: Set(None),
        last_ask: Set(None),
        action: Set(None),
        updated: Set(millis(now)),
        done_at: Set((status == Status::Done).then(|| millis(now))),
        last_note: Set(None),
        parent_thread_id: Set(parent_thread_id),
        progress: Set(parent.as_ref().and(new.progress)),
        total: Set(parent.as_ref().and(new.total)),
        count_unit: Set(parent.as_ref().and(new.unit)),
        tracked: Set(new.tracked || new.finding),
        eta: Set(None),
        ultra: Set(false),
        ultra_parallel: Set(None),
        ultra_budget: Set(None),
        model: Set(None),
        area: Set(new.area.filter(|a| a.get() != 0).map(AreaId::get)),
        kind: Set(new.finding.then(|| FINDING.to_owned())),
        landed: Set(landed.map(|l| l.as_str().to_owned())),
        fixed_by_thread_id: Set(fixed_by_thread_id),
        runner: Set(None),
        next: Set(None),
        unit: Set(None),
        session: Set(None),
        requested: Set(if by == Who::Person && !new.finding {
            new.requested
        } else {
            None
        }),
        origin_room: Set(new.room.map(RoomId::get)),
        ultra_run: Set(None),
        turn_file: Set(None),
        requested_by: Set(new.requested_by),
        verified_requester: Set(new.verified_requester),
        plan_updated: Set(None),
        plan_last_step: Set(None),
        unplanned_turn: Set(None),
        made_for_session: Set(None),
        assignee_kind: Set(initial_assignee.kind_str().to_owned()),
        assignee_agent_id: Set(initial_assignee.agent_id().map(|a| a.as_str().to_owned())),
        delegated_by_agent_id: Set(None),
        root_thread_id: Set(Some(thread_room.id.get())),
        delegation_depth: Set(0),
        delegation_state: Set(None),
        fanout_group_id: Set(None),
        rollup_policy: Set("on_all_siblings_terminal".to_owned()),
        child_rollup_notified_at: Set(None),
        budget_allocated_cents: Set(None),
        budget_spent_cents: Set(0),
        fence_token: Set(1),
        work_status: Set(Some(initial_work_status.as_str().to_owned())),
        first_done_at: Set(initial_first_done),
        child_required: Set(true),
        work_kind: Set(initial_work_kind.as_str().to_owned()),
        closure_kind: Set(initial_closure_kind),
    };
    apply_assignee_to_active_model(&mut work, &initial_assignee);
    work.insert(txn).await?;
    crate::rooms::ensure_room_thread_in_tx(
        txn,
        thread_room.id,
        &initial_assignee,
        1,
        Some(thread_room.id),
        now,
    )
    .await?;

    let _ = Box::pin(crate::work_items::sync_lead_assignment_in_tx(
        txn,
        thread_room.id,
        &initial_assignee,
        Some(by.as_str()),
        now,
    ))
    .await?;
    let _ = Box::pin(crate::work_items::append_event_in_tx(
        txn,
        &crate::work_items::NewWorkEvent {
            thread_id: thread_room.id,
            kind: opensecond_core::work_item::WorkEventKind::Created,
            from_status: None,
            to_status: Some(initial_work_status),
            actor_kind: match by {
                Who::Person => opensecond_core::work_item::ActorKind::Human,
                Who::Assistant | Who::Worker => opensecond_core::work_item::ActorKind::Agent,
            },
            actor_id: Some(by.as_str().to_owned()),
            reason: None,
            evidence_id: None,
            payload_json: "{}".to_owned(),
            idempotency_key: None,
            at: now,
        },
    ))
    .await?;

    let line = match (&parent, landed) {
        (Some(p), Some(landed)) => {
            format!("Filed as a finding of {}: {}", p.id.key(), landed.words())
        }
        _ if by == Who::Person => "Created".to_owned(),
        _ => "Created by the assistant".to_owned(),
    };
    note(txn, id, by, &line, now).await?;
    if let Some(parent_rid) = parent_thread_id
        && !new.finding
    {
        Box::pin(crate::work_items::reconcile_parent_in_tx(
            txn,
            RoomId::new(parent_rid),
            now,
            0,
        ))
        .await
        .map_err(|e| DbError::Query(DbErr::Custom(e.to_string())))?;
    }
    let task = find(txn, id).await?.ok_or(TaskRefusal::NoTask(id))?;
    let final_room = crate::rooms::from_row(
        room::Entity::find_by_id(thread_room.id.get())
            .one(txn)
            .await?
            .ok_or(TaskRefusal::NoTask(id))?,
    )?;
    Ok((task, final_room))
}

/// Inserts the disabled archived-agent tombstone row if absent so foreign keys stay valid when
/// externally requested work in an unmapped non-Main room fails closed.
async fn ensure_legacy_orphaned_tombstone(
    txn: &impl ConnectionTrait,
    now: Timestamp,
) -> Result<(), DbErr> {
    let now_ms = millis(now);
    txn.execute_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Sqlite,
        "INSERT OR IGNORE INTO configured_agents \
            (id, name, principal, dm_room_id, home_space, principal_kind, enabled, \
             worker_shell, max_concurrent_threads, created_at, updated_at) \
         VALUES (?, 'Removed Agent (Legacy)', 'system', NULL, 1, \
                 'internal_specialist', 0, 0, 1, ?, ?)",
        [
            opensecond_core::agents::LEGACY_ORPHANED_AGENT_ID.into(),
            now_ms.into(),
            now_ms.into(),
        ],
    ))
    .await?;
    Ok(())
}

fn put<T>(field: Patch<T>, column: &mut sea_orm::ActiveValue<Option<T>>)
where
    T: Into<sea_orm::Value>,
    Option<T>: Into<sea_orm::Value>,
{
    if let Some(value) = field {
        *column = Set(value);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "a change and everything that follows from it, in order"
)]
fn update<'a, C: ConnectionTrait>(
    txn: &'a C,
    id: TaskId,
    change: TaskChange,
    by: Who,
    said: Option<&'a str>,
    now: Timestamp,
    depth: usize,
) -> Boxed<'a, Task> {
    Box::pin(async move {
        let before = find(txn, id).await?.ok_or(TaskRefusal::NoTask(id))?;
        let fixed_by_thread_id_patch = match change.fixed_by {
            Some(Some(fix)) => {
                if fix == id {
                    return Err(TaskRefusal::NoFix(fix).into());
                }
                let rid = opt_thread_room_of(txn, fix)
                    .await?
                    .ok_or(TaskRefusal::NoFix(fix))?;
                Some(Some(rid))
            }
            Some(None) => Some(None),
            None => None,
        };
        let new_parent = match change.parent {
            Some(parent) => parent_of(txn, parent, Some(id), before.finding).await?,
            None => None,
        };
        let parent_thread_id_patch = match change.parent {
            Some(Some(_)) => match &new_parent {
                Some(p) => Some(Some(thread_room_of(txn, p.id).await?)),
                None => Some(None),
            },
            Some(None) => Some(None),
            None => None,
        };
        if let (Some(area), None, Some(parent)) = (change.area, change.parent, before.parent)
            && area != before.area
        {
            return Err(TaskRefusal::SubtaskArea { task: id, parent }.into());
        }
        if let Some(Some(area)) = change.area
            && area_pid(txn, area).await?.is_none()
        {
            return Err(TaskRefusal::NoArea(area).into());
        }
        if let Some(space) = change.space
            && !space_exists(txn, space).await?
        {
            return Err(TaskRefusal::NoSpace(space).into());
        }
        let channel_space = match change.room {
            Some(Some(room)) => room_space(txn, room).await?,
            _ => None,
        };
        let moved_to = change
            .space
            .or(channel_space)
            .or_else(|| new_parent.as_ref().and_then(|p| p.space));
        let leaves_channel = match (change.space, change.room, before.room) {
            (Some(space), None, Some(room)) => {
                room_space(txn, room).await?.is_some_and(|at| at != space)
            }
            _ => false,
        };
        let change = settle_change(&before, change)?;
        let row = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .one(txn)
            .await?
            .ok_or(TaskRefusal::NoTask(id))?;
        let my_room_id = row.room_id;
        let before_parent_room_id = row.parent_thread_id;
        let before_first_done_at = row.first_done_at;
        let before_done_at = row.done_at;
        let before_closure_kind = row.closure_kind.clone();
        let before_work_status = row
            .work_status
            .as_deref()
            .and_then(opensecond_core::work_item::WorkStatus::parse)
            .unwrap_or_else(|| {
                opensecond_core::work_item::WorkStatus::from_legacy_status(before.status, false)
            });
        let before_work_kind = row.work_kind.clone();
        let mut active = row.into_active_model();
        if let Some(title) = change.title.clone() {
            room::Entity::update_many()
                .col_expr(room::Column::Name, Expr::value(title))
                .filter(room::Column::Id.eq(my_room_id))
                .exec(txn)
                .await?;
        }
        put(change.body.clone(), &mut active.body);
        let existing_agent = active.assignee_agent_id.clone();
        let owner_changed_assignee = if let Some(owner) = change.owner {
            let assignee = match owner {
                Owner::Person => opensecond_core::task::ThreadAssignee::Human,
                Owner::Assistant => {
                    let keep = existing_agent
                        .try_as_ref()
                        .and_then(|v| v.as_deref())
                        .and_then(|s| opensecond_core::agents::AgentId::parse(s).ok())
                        .unwrap_or(opensecond_core::agents::AgentId::MAIN);
                    opensecond_core::task::ThreadAssignee::Agent(keep)
                }
            };
            apply_assignee_to_active_model(&mut active, &assignee);
            Some(assignee)
        } else {
            None
        };
        if let Some(status) = change.status {
            active.status = Set(status.as_str().to_owned());
        }
        put(change.goal.map(|g| g.map(GoalId::get)), &mut active.goal);
        if let Some(priority) = change.priority {
            active.priority = Set(priority);
        }
        put(
            change.due.map(|d| d.map(|d| d.to_string())),
            &mut active.due,
        );
        if let Some(today) = change.today {
            active.today = Set(today);
        }
        put(change.parked_until.clone(), &mut active.parked_until);
        put(change.pid.map(|p| p.map(ProjectId::get)), &mut active.pid);
        if let Some(hard) = change.hard {
            active.hard = Set(hard);
        }
        put(
            change.size.map(|s| s.map(|s| s.as_str().to_owned())),
            &mut active.size,
        );
        put(parent_thread_id_patch, &mut active.parent_thread_id);
        if let Some(progress) = change.progress {
            active.progress = Set(Some(progress));
        }
        if let Some(total) = change.total {
            active.total = Set(Some(total));
        }
        if let Some(unit) = change.unit.clone() {
            active.count_unit = Set(Some(unit));
        }
        if let Some(tracked) = change.tracked {
            active.tracked = Set(tracked);
        }
        put(change.eta.clone(), &mut active.eta);
        put(change.action.clone(), &mut active.action);
        put(change.runner.clone(), &mut active.runner);
        put(
            change.decide_by.map(|d| d.map(|d| d.to_string())),
            &mut active.decide_by,
        );
        if let Some(ultra) = change.ultra {
            active.ultra = Set(ultra);
        }
        put(change.model.clone(), &mut active.model);
        put(change.area.map(|a| a.map(AreaId::get)), &mut active.area);
        if let Some(landed) = change.landed {
            active.landed = Set(Some(landed.as_str().to_owned()));
        }
        put(fixed_by_thread_id_patch, &mut active.fixed_by_thread_id);
        put(
            change.room.map(|r| r.map(RoomId::get)),
            &mut active.origin_room,
        );
        if leaves_channel {
            active.origin_room = Set(None);
        }
        if !before.finding
            && let Some(parent_patch) = parent_thread_id_patch
        {
            if parent_patch.is_some() {
                active.work_kind = Set(opensecond_core::work_item::WorkKind::Subtask
                    .as_str()
                    .to_owned());
            } else if before_work_kind == opensecond_core::work_item::WorkKind::Subtask.as_str() {
                let promoted = if active
                    .assignee_agent_id
                    .try_as_ref()
                    .and_then(Option::as_deref)
                    .is_some()
                {
                    opensecond_core::work_item::WorkKind::Issue
                } else {
                    opensecond_core::work_item::WorkKind::PersonalTodo
                };
                active.work_kind = Set(promoted.as_str().to_owned());
            }
        }
        let moved = change.status.filter(|status| *status != before.status);
        let mut logged_work_status = None;
        if let Some(status) = moved {
            let ts = millis(now);
            let mapped_work_status = match status {
                Status::Waiting
                    if before_work_status == opensecond_core::work_item::WorkStatus::InReview =>
                {
                    opensecond_core::work_item::WorkStatus::InReview
                }
                _ => opensecond_core::work_item::WorkStatus::from_legacy_status(status, false),
            };
            active.work_status = Set(Some(mapped_work_status.as_str().to_owned()));
            // Preserve first_done_at and done_at immutably across reopens/status changes.
            active.first_done_at = Set(opensecond_core::work_item::resolve_first_done_at(
                before_first_done_at,
                mapped_work_status,
                ts,
            ));
            if status == Status::Done {
                active.done_at = Set(before_done_at.or(Some(ts)));
                active.closure_kind = Set(Some(before_closure_kind.unwrap_or_else(|| {
                    opensecond_core::work_item::ClosureKind::Manual
                        .as_str()
                        .to_owned()
                })));
                active.today = Set(false);
            } else {
                active.done_at = Set(before_done_at);
                if before.status == Status::Done {
                    active.closure_kind = Set(None);
                }
            }
            if status.is_closed() {
                active.eta = Set(None);
            }
            if status != Status::Waiting {
                active.decision = Set(None);
                active.action = Set(None);
                active.decide_by = Set(None);
            }
            if mapped_work_status != before_work_status {
                logged_work_status = Some((before_work_status, mapped_work_status));
            }
        }
        active.update(txn).await?;
        if let Some(ref assignee) = owner_changed_assignee {
            let _ = Box::pin(crate::work_items::sync_lead_assignment_in_tx(
                txn,
                RoomId::new(my_room_id),
                assignee,
                Some(by.as_str()),
                now,
            ))
            .await?;
            let _ = Box::pin(crate::work_items::append_event_in_tx(
                txn,
                &crate::work_items::NewWorkEvent {
                    thread_id: RoomId::new(my_room_id),
                    kind: opensecond_core::work_item::WorkEventKind::AssigneeChanged,
                    from_status: None,
                    to_status: None,
                    actor_kind: match by {
                        Who::Person => opensecond_core::work_item::ActorKind::Human,
                        Who::Assistant | Who::Worker => opensecond_core::work_item::ActorKind::Agent,
                    },
                    actor_id: Some(by.as_str().to_owned()),
                    reason: None,
                    evidence_id: None,
                    payload_json: serde_json::json!({
                        "role": "lead",
                        "principalKind": assignee.kind_str(),
                        "agentId": assignee.agent_id().map(opensecond_core::agents::AgentId::as_str),
                    })
                    .to_string(),
                    idempotency_key: None,
                    at: now,
                },
            ))
            .await?;
        }
        if let Some((from_ws, to_ws)) = logged_work_status {
            let _ = Box::pin(crate::work_items::append_event_in_tx(
                txn,
                &crate::work_items::NewWorkEvent {
                    thread_id: RoomId::new(my_room_id),
                    kind: opensecond_core::work_item::WorkEventKind::StatusChanged,
                    from_status: Some(from_ws),
                    to_status: Some(to_ws),
                    actor_kind: match by {
                        Who::Person => opensecond_core::work_item::ActorKind::Human,
                        Who::Assistant | Who::Worker => {
                            opensecond_core::work_item::ActorKind::Agent
                        }
                    },
                    actor_id: Some(by.as_str().to_owned()),
                    reason: said.map(str::to_owned),
                    evidence_id: None,
                    payload_json: "{}".to_owned(),
                    idempotency_key: None,
                    at: now,
                },
            ))
            .await?;
        }
        let reconcile_status = moved.or_else(|| {
            change.status.filter(|s| {
                matches!(
                    s,
                    Status::Done | Status::Canceled | Status::Waiting | Status::Todo
                )
            })
        });
        if let Some(status) = reconcile_status {
            plan::reconcile_for_status(txn, id, status, now).await?;
        }
        if let Some(status) = moved {
            note(txn, id, by, said.unwrap_or(status.note()), now).await?;
            if status == Status::Waiting {
                thread_work::Entity::update_many()
                    .col_expr(
                        thread_work::Column::ParkedUntil,
                        Expr::value(Option::<String>::None),
                    )
                    .filter(thread_work::Column::TaskId.eq(id.get()))
                    .filter(thread_work::Column::ParkedUntil.eq(PARKED_BY_ARCHIVE))
                    .exec(txn)
                    .await?;
            }
        }
        let tree = family(txn).await?;
        let below = tree.descendants(id);
        if let Some(tracked) = change.tracked {
            thread_work::Entity::update_many()
                .col_expr(thread_work::Column::Tracked, Expr::value(tracked))
                .filter(thread_work::Column::TaskId.is_in(below.iter().map(|d| d.get())))
                .filter(thread_work::Column::Kind.is_null())
                .exec(txn)
                .await?;
        }
        if before.finding
            && let Some(landed) = change.landed
            && Some(landed) != before.landed
        {
            let fixed = match change.fixed_by {
                Some(Some(fix)) => format!(" (fixed by {})", fix.key()),
                _ => String::new(),
            };
            note(txn, id, by, &format!("Now {}{fixed}", landed.words()), now).await?;
        }
        let subtree: Vec<i64> = std::iter::once(id).chain(below).map(TaskId::get).collect();
        if let Some(space) = moved_to
            && Some(space) != before.space
        {
            let subtree_rooms: Vec<i64> = thread_work::Entity::find()
                .select_only()
                .column(thread_work::Column::RoomId)
                .filter(thread_work::Column::TaskId.is_in(subtree.clone()))
                .into_tuple()
                .all(txn)
                .await?;
            if !subtree_rooms.is_empty() {
                room::Entity::update_many()
                    .col_expr(room::Column::SpaceId, Expr::value(space.get()))
                    .filter(room::Column::Id.is_in(subtree_rooms))
                    .exec(txn)
                    .await?;
            }
            let here: Vec<i64> = room::Entity::find()
                .select_only()
                .column(room::Column::Id)
                .filter(room::Column::SpaceId.eq(space.get()))
                .into_tuple()
                .all(txn)
                .await?;
            thread_work::Entity::update_many()
                .col_expr(
                    thread_work::Column::OriginRoom,
                    Expr::value(Option::<i64>::None),
                )
                .filter(thread_work::Column::TaskId.is_in(subtree.clone()))
                .filter(thread_work::Column::OriginRoom.is_not_null())
                .filter(thread_work::Column::OriginRoom.is_not_in(here))
                .exec(txn)
                .await?;
        }
        let area_given = change.area.is_some();
        if new_parent.is_some()
            || (area_given && before.parent.is_none())
            || (matches!(change.parent, Some(None)) && area_given)
        {
            let area = match &new_parent {
                Some(p) => p.area,
                None => change.area.flatten().filter(|a| a.get() != 0),
            };
            let pid = match (&new_parent, area) {
                (Some(p), _) => p.pid,
                (None, Some(area)) => area_pid(txn, area).await?,
                (None, None) => None,
            };
            let mut query = thread_work::Entity::update_many().col_expr(
                thread_work::Column::Area,
                Expr::value(area.map(AreaId::get)),
            );
            if let Some(pid) = pid {
                query = query.col_expr(thread_work::Column::Pid, Expr::value(pid.get()));
            }
            query
                .filter(thread_work::Column::TaskId.is_in(subtree.clone()))
                .exec(txn)
                .await?;
        } else if let Some(pid) = change.pid
            && pid != before.pid
        {
            let keep = match before.area {
                Some(area) => area_pid(txn, area).await? == pid,
                None => true,
            };
            let mut query = thread_work::Entity::update_many().col_expr(
                thread_work::Column::Pid,
                Expr::value(pid.map(ProjectId::get)),
            );
            if !keep {
                query = query.col_expr(thread_work::Column::Area, Expr::value(Option::<i64>::None));
            }
            query
                .filter(thread_work::Column::TaskId.is_in(subtree.clone()))
                .exec(txn)
                .await?;
        }
        let after = find(txn, id).await?.ok_or(TaskRefusal::NoTask(id))?;
        let mut fix = thread_work::Entity::update_many();
        let mut fixing = false;
        if after.decide_by.is_some() && after.status != Status::Waiting {
            fix = fix.col_expr(
                thread_work::Column::DecideBy,
                Expr::value(Option::<String>::None),
            );
            fixing = true;
        }
        let brief = match &change.body {
            Some(Some(body)) => body.trim(),
            _ => "",
        };
        if !brief.is_empty()
            && brief != before.body.as_deref().unwrap_or_default().trim()
            && after.session.is_some()
            && after.owner == Owner::Assistant
            && !after.tracked
        {
            let line = format!("Your brief changed. New brief: {brief}");
            let next = match after.next.as_deref() {
                Some(was) if !was.is_empty() => format!("{was}\n\n{line}"),
                _ => line,
            };
            fix = fix.col_expr(thread_work::Column::Next, Expr::value(next));
            fixing = true;
        }
        if fixing {
            fix.filter(thread_work::Column::TaskId.eq(id.get()))
                .exec(txn)
                .await?;
        }
        touch(txn, id, now).await?;
        if depth < 50 {
            let mut parent_rooms: Vec<i64> = before_parent_room_id
                .into_iter()
                .chain(parent_thread_id_patch.flatten())
                .collect();
            parent_rooms.dedup();
            for parent_room in parent_rooms {
                Box::pin(crate::work_items::reconcile_parent_in_tx(
                    txn,
                    RoomId::new(parent_room),
                    now,
                    depth + 1,
                ))
                .await
                .map_err(|e| DbError::Query(DbErr::Custom(e.to_string())))?;
            }
            if before.status == Status::Waiting && after.status != Status::Waiting {
                let key = id.key();
                let pointing = thread_work::Entity::find()
                    .filter(thread_work::Column::Status.eq(Status::Waiting.as_str()))
                    .filter(thread_work::Column::Decision.is_null())
                    .filter(thread_work::Column::Action.contains(&key))
                    .all(txn)
                    .await?;
                for row in pointing {
                    if names_key(row.action.as_deref().unwrap_or_default(), &key) {
                        let clear = TaskChange {
                            action: Some(None),
                            ..TaskChange::default()
                        };
                        update(
                            txn,
                            TaskId::new(row.task_id),
                            clear,
                            by,
                            None,
                            now,
                            depth + 1,
                        )
                        .await?;
                    }
                }
            }
        }
        Ok(find(txn, id).await?.ok_or(TaskRefusal::NoTask(id))?)
    })
}

/// Whether `text` names the task `key` as a whole word (task 12's key, not task 123's).
fn names_key(text: &str, key: &str) -> bool {
    text.match_indices(key).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + key.len()..].chars().next();
        before.is_none_or(|c| !c.is_alphanumeric() && c != '_')
            && after.is_none_or(|c| !c.is_alphanumeric() && c != '_')
    })
}

/// Single write helper locking `assignee_kind`, `assignee_agent_id`, and legacy `owner`
/// bijectively on every `thread_work` mutation.
pub(crate) fn apply_assignee_to_active_model(
    active: &mut thread_work::ActiveModel,
    assignee: &opensecond_core::task::ThreadAssignee,
) {
    active.assignee_kind = Set(assignee.kind_str().to_owned());
    active.assignee_agent_id = Set(assignee.agent_id().map(|a| a.as_str().to_owned()));
    active.owner = Set(assignee.legacy_owner().as_str().to_owned());
}

#[cfg(test)]
mod tests {
    use opensecond_core::task::wire::KEY_PREFIX;

    use super::*;

    fn key(n: u32) -> String {
        format!("{KEY_PREFIX}{n}")
    }

    #[test]
    fn a_key_is_named_only_as_a_whole_word() {
        assert!(names_key(
            &format!("One yes on {} covers it", key(12)),
            &key(12)
        ));
        assert!(names_key(&key(12), &key(12)));
        assert!(!names_key(&format!("see {}", key(123)), &key(12)));
        assert!(!names_key(&format!("x{}", key(12)), &key(12)));
    }
}
