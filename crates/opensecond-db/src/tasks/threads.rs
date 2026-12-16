//! Atomic creation of tasks alongside their task thread rooms (`BEGIN IMMEDIATE`).

use jiff::Timestamp;
use opensecond_core::message::Author;
use opensecond_core::room::Room;
use opensecond_core::task::{Owner, ProjectId, Status, Task, TaskId, TaskRefusal, Who};
use opensecond_core::tree::TreeRefusal;
use opensecond_core::{MessageId, RoomId};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};

use super::{LineKind, NewTask, TaskStore, TaskStoreError, create, find, note_kind};
use crate::begin_write;
use crate::entity::{family_room, link, message, room};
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
    /// Creates a task and its bounded Scope (its task thread room) in the same `BEGIN IMMEDIATE`
    /// transaction: the thread `new.thread` asks for, else one under its parent task's thread,
    /// the room it was made in, its project's room, or Main ([`TaskStore::ensure_thread`] has
    /// the rule). The room is always `Some`.
    ///
    /// # Errors
    ///
    /// Returns [`TaskStoreError::Refused`] for task-rule violations, [`TaskStoreError::Tree`] for
    /// room-tree invariant violations (rolling back the entire transaction), or
    /// [`TaskStoreError::Db`] for SQLite errors.
    pub async fn create_with_thread(
        &self,
        mut new: NewTask,
        by: Who,
        now: Timestamp,
    ) -> Result<(Task, Option<Room>), TaskStoreError> {
        let requested_thread = new.thread.take();
        let txn = begin_write(&self.conn).await?;
        let task = create(&txn, new, by, now).await?;

        let parent_task_thread = match task.parent {
            Some(parent_id) => thread_of_task(&txn, parent_id).await?,
            None => None,
        };

        // Every task owns a bounded Scope (ADR 0045): the one asked for, else one under its
        // parent task's, the room it was made in, its project's room, or Main.
        let thread_room = match requested_thread {
            Some(spec) => {
                insert_thread(
                    &txn,
                    &NewThreadRoom {
                        parent: spec.parent,
                        task: task.id,
                        anchor: spec.anchor,
                        name: spec.name.unwrap_or_else(|| task.title.clone()),
                        project: task.pid,
                    },
                    parent_task_thread,
                    now,
                )
                .await?
            }
            None => insert_home_thread(&txn, &task, parent_task_thread, now).await?,
        };

        txn.commit().await?;
        Ok((task, Some(thread_room)))
    }

    /// Atomically creates (or reuses) a tracked task for an existing direct runner session,
    /// writes the anchor event message into `new.room`, links the session, and creates the task
    /// thread room in one `BEGIN IMMEDIATE` transaction.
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

        let parent_task = target_room.task.map(TaskId::new);
        let parent_task_thread = parent_task.map(|_| new.room);
        let (task, reused_task) = ensure_tracked_session_task(
            &txn,
            &new,
            target_room.project_id.map(ProjectId::new),
            parent_task,
            now,
        )
        .await?;

        link::Entity::insert(link::ActiveModel {
            issue: Set(task.id.get()),
            kind: Set("thread".to_owned()),
            reference: Set(new.session.clone()),
            machine: Set(Some(new.machine.clone())),
        })
        .on_conflict(
            OnConflict::columns([
                link::Column::Issue,
                link::Column::Kind,
                link::Column::Reference,
            ])
            .update_column(link::Column::Machine)
            .to_owned(),
        )
        .exec(&txn)
        .await?;

        let thread = NewThreadRoom {
            parent: new.room,
            task: task.id,
            anchor: Some(anchor),
            name: task.title.clone(),
            project: task.pid,
        };
        let thread_room = match rehome {
            Some(room_id) => move_thread(&txn, room_id, &target_room, &thread).await?,
            None => insert_thread(&txn, &thread, parent_task_thread, now).await?,
        };

        txn.commit().await?;
        Ok(TrackedSessionCreated {
            task,
            room: thread_room,
            anchor,
            reused_task,
        })
    }
}

async fn ensure_tracked_session_task(
    txn: &sea_orm::DatabaseTransaction,
    new: &TrackedSessionTask,
    room_project: Option<ProjectId>,
    parent_task: Option<TaskId>,
    now: Timestamp,
) -> Result<(Task, bool), TaskStoreError> {
    if let Some(existing_id) = new.existing_task {
        let existing_row = crate::entity::issue::Entity::find_by_id(existing_id.get())
            .one(txn)
            .await?
            .ok_or(TaskRefusal::NoTask(existing_id))?;
        let mut active = existing_row.clone().into_active_model();
        let mut changed = false;
        if existing_row.pid.is_none()
            && let Some(pid) = room_project
        {
            active.pid = Set(Some(pid.get()));
            changed = true;
        }
        let title = new.title.trim();
        if !title.is_empty() && existing_row.title != title {
            active.title = Set(title.to_owned());
            changed = true;
        }
        if existing_row.made_for_session.is_none() {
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
        return Ok((updated, true));
    }

    let created = create(
        txn,
        NewTask {
            title: new.title.clone(),
            owner: Some(Owner::Person),
            pid: room_project,
            parent: parent_task,
            ..NewTask::default()
        },
        Who::Person,
        now,
    )
    .await?;
    let row = crate::entity::issue::Entity::find_by_id(created.id.get())
        .one(txn)
        .await?
        .ok_or(TaskRefusal::NoTask(created.id))?;
    let mut active = row.into_active_model();
    active.status = Set(Status::Working.as_str().to_owned());
    active.made_for_session = Set(Some(new.session.clone()));
    active.updated = Set(millis(now));
    active.update(txn).await?;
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
    Ok((updated, false))
}

impl TaskStore {
    /// The bounded Scope of task `id`, made now under the room `insert_home_thread` picks when
    /// the task has none (a task made before every task had one). `None` when there is no such
    /// task.
    ///
    /// # Errors
    ///
    /// [`TaskStoreError::Tree`] when no room can take the thread, or [`TaskStoreError::Db`].
    pub async fn ensure_thread(
        &self,
        id: TaskId,
        now: Timestamp,
    ) -> Result<Option<RoomId>, TaskStoreError> {
        if let Some(room) = thread_of_task(&self.conn, id).await? {
            return Ok(Some(room));
        }
        let txn = begin_write(&self.conn).await?;
        let Some(task) = find(&txn, id).await? else {
            return Ok(None);
        };
        if let Some(room) = thread_of_task(&txn, id).await? {
            return Ok(Some(room));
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
    /// many were made.
    ///
    /// # Errors
    ///
    /// [`TaskStoreError`] as [`TaskStore::ensure_thread`].
    pub async fn ensure_all_threads(&self, now: Timestamp) -> Result<usize, TaskStoreError> {
        use sea_orm::{ColumnTrait as _, QueryFilter as _, QueryOrder as _, QuerySelect as _};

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
        let missing: Vec<i64> = crate::entity::issue::Entity::find()
            .select_only()
            .column(crate::entity::issue::Column::Id)
            .filter(crate::entity::issue::Column::Id.is_not_in(threaded))
            .order_by_asc(crate::entity::issue::Column::Id)
            .into_tuple()
            .all(&self.conn)
            .await?;
        let mut made = 0;
        for id in missing {
            // A subtask's parent is older (a smaller id), so it has its thread by now.
            if self.ensure_thread(TaskId::new(id), now).await?.is_some() {
                made += 1;
            }
        }
        Ok(made)
    }
}

/// Makes `task`'s bounded Scope under its home: its parent task's thread, else the room it was
/// made in (`issues.room`), else its project's room (the oldest top-level room of the project
/// that is not archived, not Main and not an Agent's own room), else Main. A home a tree rule
/// refuses (a family room, a tree too deep) falls back to Main.
pub(crate) async fn insert_home_thread<C: sea_orm::ConnectionTrait>(
    conn: &C,
    task: &Task,
    parent_task_thread: Option<RoomId>,
    now: Timestamp,
) -> Result<Room, TaskStoreError> {
    let home = match parent_task_thread {
        Some(thread) => thread,
        None => home_room(conn, task).await?,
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

async fn home_room<C: sea_orm::ConnectionTrait>(
    conn: &C,
    task: &Task,
) -> Result<RoomId, TaskStoreError> {
    use sea_orm::QuerySelect as _;

    let made_in = crate::entity::issue::Entity::find_by_id(task.id.get())
        .one(conn)
        .await?
        .and_then(|row| row.room);
    if let Some(made_in) = made_in
        && room::Entity::find_by_id(made_in).one(conn).await?.is_some()
    {
        return Ok(RoomId::new(made_in));
    }
    if let Some(pid) = task.pid {
        let agent_rooms: Vec<i64> = crate::entity::configured_agent::Entity::find()
            .select_only()
            .column(crate::entity::configured_agent::Column::RoomId)
            .into_tuple()
            .all(conn)
            .await?;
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
