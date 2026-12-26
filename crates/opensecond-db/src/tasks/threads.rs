//! Atomic creation of tasks alongside their Thread rooms (`BEGIN IMMEDIATE`).
//!
//! Under Phase 4 storage unification every work facet (`thread_work`) is keyed 1:1 on its
//! bounded Thread room (`rooms.id`). Title, creation time, and `space_id` live solely on `rooms`.

use jiff::Timestamp;
use opensecond_core::message::Author;
use opensecond_core::room::Room;
use opensecond_core::sync::{SyncEntityKind, SyncOp};
use opensecond_core::task::{Owner, ProjectId, Status, Task, TaskId, TaskRefusal, Who};
use opensecond_core::tree::TreeRefusal;
use opensecond_core::{MessageId, RoomId, SpaceId};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder, QuerySelect,
};

use super::{LineKind, NewTask, TaskStore, TaskStoreError, create, find, note_kind};
use crate::begin_write;
use crate::entity::{family_room, link, message, room, thread_work};
use crate::rooms::{NewThreadRoom, insert_thread, is_empty_thread, move_thread, thread_of_task};
use crate::time::millis;

/// Specification for creating a task's thread room in the same `BEGIN IMMEDIATE` transaction as
/// the task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTaskThread {
    /// The parent room or parent task thread this thread branches from.
    pub parent: RoomId,
    /// The anchor message inside `parent`, if anchored to a message.
    pub anchor: Option<MessageId>,
    /// Thread room name; falls back to the task's title when `None`.
    pub name: Option<String>,
}

/// Parameters for promoting an existing direct runner session into a tracked task and thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackedSessionTask {
    /// The room the user picked to anchor the thread inside.
    pub room: RoomId,
    /// Title for the task (and its thread room).
    pub title: String,
    /// Event text written to `room` as the anchor message (`"Started from a session on <hut>"`).
    pub anchor_text: String,
    /// Runner machine hosting the session.
    pub machine: String,
    /// Existing runner session id (`r-...`).
    pub session: String,
    /// An already-linked unthreaded task to promote instead of creating a duplicate task.
    pub existing_task: Option<TaskId>,
}

/// Result of [`TaskStore::create_tracked_session_task`].
#[derive(Clone, Debug, PartialEq)]
pub struct TrackedSessionCreated {
    /// The task linked to the session.
    pub task: Task,
    /// The newly created task thread room.
    pub room: Room,
    /// The anchor event message inserted in the chosen room.
    pub anchor: MessageId,
    /// Whether an existing auto-created session task was reused.
    pub reused_task: bool,
}

impl TaskStore {
    /// Creates a task and its bounded Scope (its Thread room) atomically in one
    /// `BEGIN IMMEDIATE` transaction. The room is always `Some`.
    ///
    /// # Errors
    ///
    /// Returns [`TaskStoreError::Refused`] for task-rule violations, [`TaskStoreError::Tree`] for
    /// room-tree invariant violations (rolling back the entire transaction), or
    /// [`TaskStoreError::Db`] for SQLite errors.
    pub async fn create_with_thread(
        &self,
        new: NewTask,
        by: Who,
        now: Timestamp,
    ) -> Result<(Task, Option<Room>), TaskStoreError> {
        let txn = begin_write(&self.conn).await?;
        let (task, thread_room) = Box::pin(create(&txn, new, by, now)).await?;
        txn.commit().await?;
        Ok((task, Some(thread_room)))
    }

    /// Atomically creates (or reuses) a tracked task for an existing direct runner session,
    /// writes the anchor event message into `new.room`, links the session, and ensures its Thread
    /// room is placed under `new.room` in one `BEGIN IMMEDIATE` transaction.
    ///
    /// # Errors
    ///
    /// Returns [`TaskStoreError::Tree`] when `new.room` is missing, is a family room, or the task
    /// already has a thread room; [`TaskStoreError::Refused`] for invalid task state; or
    /// [`TaskStoreError::Db`] on SQLite failures.
    pub async fn create_tracked_session_task(
        &self,
        new: TrackedSessionTask,
        now: Timestamp,
    ) -> Result<TrackedSessionCreated, TaskStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(target_room) = room::Entity::find_by_id(new.room.get()).one(&txn).await? else {
            return Err(TreeRefusal::MissingParent(new.room).into());
        };
        if family_room::Entity::find_by_id(new.room.get())
            .one(&txn)
            .await?
            .is_some()
        {
            return Err(TreeRefusal::FamilyRoom(new.room).into());
        }
        let rehome = adoptable_thread(&txn, new.existing_task).await?;

        let anchor_row = message::ActiveModel {
            room_id: Set(new.room.get()),
            author: Set(Author::Event.into()),
            text: Set(new.anchor_text.clone()),
            created_at: Set(millis(now)),
            reply_to_id: Set(None),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        let anchor = MessageId::new(anchor_row.id);
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                SyncEntityKind::Message,
                anchor.get().to_string(),
                Some(new.room),
                Some(SpaceId::new(target_room.space_id)),
                SyncOp::Upsert,
                now,
            ),
        )
        .await?;

        let parent_task = target_room.task.map(TaskId::new);
        let parent_task_thread = parent_task.map(|_| new.room);
        let (task, thread_room, reused_task) = ensure_tracked_session_task(
            &txn,
            &new,
            &target_room,
            anchor,
            target_room.project_id.map(ProjectId::new),
            parent_task,
            rehome,
            parent_task_thread,
            now,
        )
        .await?;

        link::Entity::insert(link::ActiveModel {
            thread_id: Set(thread_room.id.get()),
            issue: Set(Some(task.id.get())),
            kind: Set("thread".to_owned()),
            reference: Set(new.session.clone()),
            machine: Set(Some(new.machine.clone())),
        })
        .on_conflict(
            OnConflict::columns([
                link::Column::ThreadId,
                link::Column::Kind,
                link::Column::Reference,
            ])
            .update_columns([link::Column::Machine, link::Column::Issue])
            .to_owned(),
        )
        .exec(&txn)
        .await?;

        // Keep threads.thread_id aligned if the runner session row already exists.
        crate::entity::thread::Entity::update_many()
            .col_expr(
                crate::entity::thread::Column::ThreadId,
                Expr::value(thread_room.id.get()),
            )
            .filter(crate::entity::thread::Column::Machine.eq(new.machine.as_str()))
            .filter(crate::entity::thread::Column::Id.eq(new.session.as_str()))
            .exec(&txn)
            .await?;

        txn.commit().await?;
        Ok(TrackedSessionCreated {
            task,
            room: thread_room,
            anchor,
            reused_task,
        })
    }

    /// Returns the task's bounded Thread room id (always present under Phase 4).
    ///
    /// # Errors
    ///
    /// [`TaskStoreError::Refused`] when there is no such task, [`TaskStoreError::Db`] on SQLite
    /// errors.
    pub async fn ensure_thread(
        &self,
        id: TaskId,
        now: Timestamp,
    ) -> Result<Option<RoomId>, TaskStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(task) = find(&txn, id).await? else {
            return Ok(None);
        };
        if let Some(existing) = thread_of_task(&txn, id).await? {
            return Ok(Some(existing));
        }
        let parent_task_thread = match task.parent {
            Some(parent) => thread_of_task(&txn, parent).await?,
            None => None,
        };
        let room = insert_home_thread(&txn, &task, parent_task_thread, now).await?;
        txn.commit().await?;
        Ok(Some(room.id))
    }

    /// Gives every task without a bounded Scope its own, parents before their subtasks; how
    /// many were made (always 0 under Phase 4's 1:1 `thread_work` schema).
    ///
    /// # Errors
    ///
    /// [`TaskStoreError`] as [`TaskStore::ensure_thread`].
    pub async fn ensure_all_threads(&self, now: Timestamp) -> Result<usize, TaskStoreError> {
        let threaded: Vec<i64> = room::Entity::find()
            .select_only()
            .column(room::Column::Task)
            .filter(room::Column::Task.is_not_null())
            .into_tuple::<Option<i64>>()
            .all(&self.conn)
            .await?
            .into_iter()
            .flatten()
            .collect();
        let missing: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::TaskId)
            .filter(thread_work::Column::TaskId.is_not_in(threaded))
            .order_by_asc(thread_work::Column::TaskId)
            .into_tuple()
            .all(&self.conn)
            .await?;
        let mut made = 0;
        for id in missing {
            if self.ensure_thread(TaskId::new(id), now).await?.is_some() {
                made += 1;
            }
        }
        Ok(made)
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "transactionally updates or creates the tracked session work thread"
)]
async fn ensure_tracked_session_task(
    txn: &sea_orm::DatabaseTransaction,
    new: &TrackedSessionTask,
    target_room: &room::Model,
    anchor: MessageId,
    room_project: Option<ProjectId>,
    parent_task: Option<TaskId>,
    rehome: Option<RoomId>,
    parent_task_thread: Option<RoomId>,
    now: Timestamp,
) -> Result<(Task, Room, bool), TaskStoreError> {
    if let Some(existing_id) = new.existing_task {
        let tw = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.eq(existing_id.get()))
            .one(txn)
            .await?
            .ok_or(TaskRefusal::NoTask(existing_id))?;
        let mut active = tw.clone().into_active_model();
        let mut changed = false;
        if tw.pid.is_none()
            && let Some(pid) = room_project
        {
            active.pid = Set(Some(pid.get()));
            changed = true;
        }
        let title = new.title.trim();
        let existing_room = room::Entity::find_by_id(tw.room_id)
            .one(txn)
            .await?
            .ok_or(TaskRefusal::NoTask(existing_id))?;
        let next_name = if !title.is_empty() && existing_room.name != title {
            let mut r_active = existing_room.clone().into_active_model();
            r_active.name = Set(title.to_owned());
            r_active.update(txn).await?;
            changed = true;
            title.to_owned()
        } else {
            existing_room.name.clone()
        };
        if tw.made_for_session.is_none() {
            active.made_for_session = Set(Some(new.session.clone()));
            changed = true;
        }
        if changed {
            active.updated = Set(millis(now));
            active.update(txn).await?;
        }
        note_kind(
            txn,
            existing_id,
            Who::Person,
            &new.anchor_text,
            LineKind::Message,
            now,
        )
        .await?;
        let updated = find(txn, existing_id)
            .await?
            .ok_or(TaskRefusal::NoTask(existing_id))?;
        let thread = NewThreadRoom {
            parent: new.room,
            task: updated.id,
            anchor: Some(anchor),
            name: next_name,
            project: updated.pid,
        };
        let thread_room = match rehome {
            Some(room_id) => move_thread(txn, room_id, target_room, &thread).await?,
            None => insert_thread(txn, &thread, parent_task_thread, now).await?,
        };
        return Ok((updated, thread_room, true));
    }

    let (created, thread_room) = Box::pin(create(
        txn,
        NewTask {
            title: new.title.clone(),
            owner: Some(Owner::Person),
            pid: room_project,
            parent: parent_task,
            thread: Some(NewTaskThread {
                parent: new.room,
                anchor: Some(anchor),
                name: Some(new.title.clone()),
            }),
            ..NewTask::default()
        },
        Who::Person,
        now,
    ))
    .await?;
    thread_work::Entity::update_many()
        .col_expr(
            thread_work::Column::Status,
            Expr::value(Status::Working.as_str().to_owned()),
        )
        .col_expr(
            thread_work::Column::MadeForSession,
            Expr::value(Some(new.session.clone())),
        )
        .col_expr(thread_work::Column::Updated, Expr::value(millis(now)))
        .filter(thread_work::Column::TaskId.eq(created.id.get()))
        .exec(txn)
        .await?;
    note_kind(
        txn,
        created.id,
        Who::Person,
        &new.anchor_text,
        LineKind::Message,
        now,
    )
    .await?;
    let updated = find(txn, created.id)
        .await?
        .ok_or(TaskRefusal::NoTask(created.id))?;
    Ok((updated, thread_room, false))
}

/// Makes `task`'s bounded Scope under its home: its parent task's thread, else the room it was
/// made in (`origin_room`), else its project's room, else Main.
pub(crate) async fn insert_home_thread<C: sea_orm::ConnectionTrait>(
    conn: &C,
    task: &Task,
    parent_task_thread: Option<RoomId>,
    now: Timestamp,
) -> Result<Room, TaskStoreError> {
    let home = match parent_task_thread {
        Some(thread) => thread,
        None => home_room(conn, task.id, task.pid, task.room).await?,
    };
    let new = NewThreadRoom {
        parent: home,
        task: task.id,
        anchor: None,
        name: task.title.clone(),
        project: task.pid,
    };
    match insert_thread(conn, &new, parent_task_thread, now).await {
        Ok(room) => Ok(room),
        Err(crate::rooms::RoomStoreError::Tree(_)) if home != RoomId::MAIN => Ok(insert_thread(
            conn,
            &NewThreadRoom {
                parent: RoomId::MAIN,
                ..new
            },
            None,
            now,
        )
        .await?),
        Err(error) => Err(error.into()),
    }
}

pub(super) async fn home_room<C: sea_orm::ConnectionTrait>(
    conn: &C,
    _task_id: TaskId,
    pid: Option<ProjectId>,
    made_in: Option<RoomId>,
) -> Result<RoomId, TaskStoreError> {
    if let Some(made_in) = made_in
        && room::Entity::find_by_id(made_in.get())
            .one(conn)
            .await?
            .is_some()
        && family_room::Entity::find_by_id(made_in.get())
            .one(conn)
            .await?
            .is_none()
    {
        return Ok(made_in);
    }
    if let Some(pid) = pid {
        let agent_rooms: Vec<i64> = crate::entity::configured_agent::Entity::find()
            .select_only()
            .column(crate::entity::configured_agent::Column::DmRoomId)
            .filter(crate::entity::configured_agent::Column::DmRoomId.is_not_null())
            .into_tuple::<Option<i64>>()
            .all(conn)
            .await?
            .into_iter()
            .flatten()
            .collect();
        if let Some(row) = crate::rooms::owners_rows(conn)
            .await?
            .into_iter()
            .find(|row| {
                row.project_id == Some(pid.get())
                    && row.archived_at.is_none()
                    && row.id != RoomId::MAIN.get()
                    && !agent_rooms.contains(&row.id)
            })
        {
            return Ok(RoomId::new(row.id));
        }
    }
    Ok(RoomId::MAIN)
}

/// The bounded Scope of `existing` (a task being promoted) that may be moved: one nobody has
/// written in yet. One with a conversation in it is refused.
async fn adoptable_thread<C: sea_orm::ConnectionTrait>(
    conn: &C,
    existing: Option<TaskId>,
) -> Result<Option<RoomId>, TaskStoreError> {
    let Some(existing) = existing else {
        return Ok(None);
    };
    let Some(room) = thread_of_task(conn, existing).await? else {
        return Ok(None);
    };
    if !is_empty_thread(conn, room).await? {
        return Err(TreeRefusal::TaskAlreadyHasThread {
            task: existing,
            room,
        }
        .into());
    }
    Ok(Some(room))
}
