//! Rooms and task threads.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use jiff::Timestamp;
use opensecond_core::agents::AgentId;
use opensecond_core::delegation::{DelegationState, RollupPolicy};
use opensecond_core::room::{Room, RoomThreadMeta};
use opensecond_core::scope::ScopeLifetime;
use opensecond_core::task::{Owner, ProjectId, TaskId, ThreadAssignee};
use opensecond_core::tree::{RoomTree, TreeNode, TreeRefusal};
use opensecond_core::{MessageId, RoomId, SpaceId};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait,
    DatabaseConnection, DbErr, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, QuerySelect,
};

use crate::entity::{
    approval_request, call, configured_agent, failover_event, family_room, live_activity, message,
    prefix_ledger, room, room_thread, scope_agent, setting, space, wa_chat, wa_sent,
};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// Why creating, updating, or deleting a room or task thread room was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RoomStoreError {
    /// Another top-level room already uses this name (case-insensitive).
    #[error("room \"{name}\" (#{existing_id}) already exists")]
    DuplicateName {
        /// The existing room's name.
        name: String,
        /// The existing room's id.
        existing_id: RoomId,
        /// Whether the existing room is archived.
        archived: bool,
    },
    /// No room exists with this id.
    #[error("no room #{0}")]
    NotFound(RoomId),
    /// The requested Space does not exist.
    #[error("no Space #{0}")]
    InvalidSpace(SpaceId),
    /// `Main` cannot be deleted.
    #[error("Main cannot be deleted")]
    MainProtected,
    /// A configured agent's primary room cannot be deleted directly.
    #[error("Configured agent rooms cannot be deleted")]
    AgentRoomProtected,
    /// A family member's room cannot be deleted directly.
    #[error("Family rooms cannot be deleted")]
    FamilyRoomProtected,
    /// A bounded task thread cannot be deleted via the channel delete operation.
    #[error("Task threads cannot be deleted directly")]
    TaskThreadNotChannel,
    /// Optimistic concurrency check failed on `rooms.group_brief_version`.
    #[error("group brief was updated elsewhere")]
    BriefVersionConflict {
        /// Authoritative current server brief text.
        current_brief: Option<String>,
        /// Authoritative current server version counter.
        current_version: i32,
        /// Author of the authoritative current server brief change.
        updated_by: Option<String>,
    },
    /// A conversation-tree invariant refused the operation.
    #[error(transparent)]
    Tree(#[from] TreeRefusal),
    /// The database failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

/// Partial update for a top-level owner room via [`RoomStore::update_owner_fields`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomOwnerUpdate {
    /// New display name, if renaming.
    pub name: Option<String>,
    /// Legacy linked project update (`Some(None)` clears).
    pub project: Option<Option<ProjectId>>,
    /// New owning Space id (cascades to bounded child threads).
    pub space: Option<SpaceId>,
    /// Archive timestamp update (`Some(None)` restores).
    pub archived_at: Option<Option<Timestamp>>,
}

/// Summary of a permanently deleted channel and any bounded descendant threads removed with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletedRoom {
    /// The channel that was deleted.
    pub room: Room,
    /// Every room id removed (the channel itself plus any bounded child task threads).
    pub removed_room_ids: Vec<RoomId>,
}

impl From<DbErr> for RoomStoreError {
    fn from(error: DbErr) -> Self {
        Self::Db(DbError::Query(error))
    }
}

/// Parameters for creating a task-free Core bounded thread room (`kind = "bounded"`, `task = None`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewBoundedThread {
    /// The parent channel or parent bounded thread.
    pub parent: RoomId,
    /// The message in `parent` this thread branched from, if anchored.
    pub anchor: Option<MessageId>,
    /// The thread's display title.
    pub name: String,
    /// Explicit DRI assignee (`human` or `agent`; defaults to `Agent(Main)`).
    pub assignee: ThreadAssignee,
    /// Optional explicit root bounded thread id (defaults to the newly created room id).
    pub root_thread_id: Option<RoomId>,
}

/// Parameters for creating a task thread room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewThreadRoom {
    /// The parent room or parent task thread.
    pub parent: RoomId,
    /// The task this thread belongs to.
    pub task: TaskId,
    /// The message in `parent` this thread branched from, if anchored.
    pub anchor: Option<MessageId>,
    /// The thread's display name (the task's title).
    pub name: String,
    /// Its project; none inherits `parent`'s project when it has one.
    pub project: Option<ProjectId>,
}

/// Summary counters for one task thread room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadStats {
    /// Non-event messages inside the thread.
    pub replies: u64,
    /// Assistant replies after the thread room's `seen_through` marker.
    pub unread: u64,
    /// Timestamp of the latest message in the thread.
    pub last_at: Option<Timestamp>,
}

/// Reads and writes rooms and task threads.
#[derive(Clone, Debug)]
pub struct RoomStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl RoomStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// The room with this id, if there is one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn get(&self, id: RoomId) -> Result<Option<Room>, DbError> {
        room::Entity::find_by_id(id.get())
            .one(&self.read_conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// Batch lookup of rooms by id, chunked for SQLite parameter limits.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn get_many(&self, ids: &[RoomId]) -> Result<Vec<Room>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let rows = room::Entity::find()
                .filter(room::Column::Id.is_in(chunk.iter().map(|id| id.get())))
                .all(&self.read_conn)
                .await?;
            for row in rows {
                out.push(from_row(row)?);
            }
        }
        Ok(out)
    }

    /// Every room (top-level rooms, family rooms, and task threads), oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn list(&self) -> Result<Vec<Room>, DbError> {
        room::Entity::find()
            .order_by_asc(room::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// The owner's top-level rooms: every non-thread room except family members' rooms, oldest
    /// first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn owners(&self) -> Result<Vec<Room>, DbError> {
        owners_rows(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Every bounded thread room (`kind = 'bounded'`), oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn threads(&self) -> Result<Vec<Room>, DbError> {
        room::Entity::find()
            .filter(
                Condition::any()
                    .add(room::Column::Kind.eq(ScopeLifetime::Bounded.as_str()))
                    .add(room::Column::Task.is_not_null()),
            )
            .order_by_asc(room::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Room ids of unarchived bounded threads, newest room creation first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] when the query fails.
    pub async fn open_thread_ids(&self) -> Result<Vec<RoomId>, DbError> {
        Ok(self
            .open_thread_rooms()
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect())
    }

    /// `(room_id, created_at_ms)` pairs of unarchived bounded threads, newest room creation first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] when the query fails.
    pub async fn open_thread_rooms(&self) -> Result<Vec<(RoomId, i64)>, DbError> {
        let sql = "SELECT id, created_at \
                   FROM rooms \
                   WHERE (kind = 'bounded' OR task IS NOT NULL) \
                     AND archived_at IS NULL \
                   ORDER BY created_at DESC, id DESC";
        let rows = self
            .read_conn
            .query_all_raw(sea_orm::Statement::from_string(
                sea_orm::DbBackend::Sqlite,
                sql,
            ))
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id: i64 = row.try_get("", "id")?;
            let created_at: i64 = row.try_get("", "created_at")?;
            out.push((RoomId::new(id), created_at));
        }
        Ok(out)
    }

    /// The task thread room belonging to `task`, if it has one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn of_task(&self, task: TaskId) -> Result<Option<Room>, DbError> {
        room::Entity::find()
            .filter(room::Column::Task.eq(task.get()))
            .one(&self.read_conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// Batch lookup of task thread rooms by task id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn of_tasks(&self, tasks: &[TaskId]) -> Result<BTreeMap<TaskId, Room>, DbError> {
        let mut out = BTreeMap::new();
        if tasks.is_empty() {
            return Ok(out);
        }
        for row in room::Entity::find()
            .filter(room::Column::Task.is_in(tasks.iter().map(|id| id.get())))
            .all(&self.read_conn)
            .await?
        {
            let room = from_row(row)?;
            if let Some(task) = room.task {
                out.insert(task, room);
            }
        }
        Ok(out)
    }

    /// Bounded thread rooms anchored to any of `messages`, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn anchored_to(&self, messages: &[MessageId]) -> Result<Vec<Room>, DbError> {
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        room::Entity::find()
            .filter(room::Column::Anchor.is_in(messages.iter().map(|id| id.get())))
            .filter(
                Condition::any()
                    .add(room::Column::Kind.eq(ScopeLifetime::Bounded.as_str()))
                    .add(room::Column::Task.is_not_null()),
            )
            .order_by_asc(room::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Direct children (rooms and task threads) whose `parent` is `parent`, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn children(&self, parent: RoomId) -> Result<Vec<Room>, DbError> {
        room::Entity::find()
            .filter(room::Column::Parent.eq(parent.get()))
            .order_by_asc(room::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Reply count, unread assistant replies, and latest activity timestamp per thread room,
    /// aggregated directly in SQLite.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn thread_stats(
        &self,
        rooms: &[RoomId],
    ) -> Result<BTreeMap<RoomId, ThreadStats>, DbError> {
        let mut stats: BTreeMap<RoomId, ThreadStats> = BTreeMap::new();
        if rooms.is_empty() {
            return Ok(stats);
        }
        for &room_id in rooms {
            stats.insert(room_id, ThreadStats::default());
        }
        for chunk in rooms.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT r.id, \
                        SUM(CASE WHEN m.author != 'event' THEN 1 ELSE 0 END) AS replies, \
                        SUM(CASE WHEN m.author = 'assistant' \
                                  AND (r.seen_through IS NULL OR m.id > r.seen_through) \
                                 THEN 1 ELSE 0 END) AS unread, \
                        COALESCE( \
                            MAX(CASE WHEN m.author != 'event' THEN m.created_at END), \
                            MAX(m.created_at) \
                        ) AS last_at \
                 FROM rooms r \
                 JOIN messages m ON m.room_id = r.id \
                 WHERE r.id IN ({placeholders}) \
                   AND (m.event_kind IS NULL OR m.event_kind != 'trace') \
                 GROUP BY r.id"
            );
            let values: Vec<sea_orm::Value> = chunk.iter().map(|r| r.get().into()).collect();
            let rows = self
                .read_conn
                .query_all_raw(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DbBackend::Sqlite,
                    sql,
                    values,
                ))
                .await?;
            for row in rows {
                let room_raw: i64 = row.try_get_by_index(0)?;
                let replies: i64 = row.try_get_by_index(1)?;
                let unread: i64 = row.try_get_by_index(2)?;
                let last_at: Option<i64> = row.try_get_by_index(3)?;
                stats.insert(
                    RoomId::new(room_id_val(room_raw)),
                    ThreadStats {
                        replies: u64::try_from(replies.max(0)).unwrap_or(0),
                        unread: u64::try_from(unread.max(0)).unwrap_or(0),
                        last_at: last_at.map(instant).transpose()?,
                    },
                );
            }
        }
        Ok(stats)
    }

    /// Reply count, unread assistant replies, and latest activity timestamp across every bounded
    /// thread room (`rooms.kind = 'bounded'`) in a single SQL aggregate query.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn all_task_thread_stats(&self) -> Result<BTreeMap<RoomId, ThreadStats>, DbError> {
        let rows = self
            .read_conn
            .query_all_raw(sea_orm::Statement::from_string(
                sea_orm::DbBackend::Sqlite,
                "SELECT r.id, \
                        SUM(CASE WHEN m.author != 'event' THEN 1 ELSE 0 END) AS replies, \
                        SUM(CASE WHEN m.author = 'assistant' \
                                  AND (r.seen_through IS NULL OR m.id > r.seen_through) \
                                 THEN 1 ELSE 0 END) AS unread, \
                        COALESCE( \
                            MAX(CASE WHEN m.author != 'event' THEN m.created_at END), \
                            MAX(m.created_at) \
                        ) AS last_at \
                 FROM rooms r \
                 JOIN messages m ON m.room_id = r.id \
                 WHERE (r.kind = 'bounded' OR r.task IS NOT NULL) \
                   AND (m.event_kind IS NULL OR m.event_kind != 'trace') \
                 GROUP BY r.id",
            ))
            .await?;
        let mut stats = BTreeMap::new();
        for row in rows {
            let room_raw: i64 = row.try_get_by_index(0)?;
            let replies: i64 = row.try_get_by_index(1)?;
            let unread: i64 = row.try_get_by_index(2)?;
            let last_at: Option<i64> = row.try_get_by_index(3)?;
            stats.insert(
                RoomId::new(room_id_val(room_raw)),
                ThreadStats {
                    replies: u64::try_from(replies.max(0)).unwrap_or(0),
                    unread: u64::try_from(unread.max(0)).unwrap_or(0),
                    last_at: last_at.map(instant).transpose()?,
                },
            );
        }
        Ok(stats)
    }

    /// Notes that the user looked at room `id` at `now`, seeing every message in it so far;
    /// `false` when there is no such room.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn mark_seen(&self, id: RoomId, now: Timestamp) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let newest = message::Entity::find()
            .select_only()
            .column_as(message::Column::Id.max(), "newest")
            .filter(message::Column::RoomId.eq(id.get()))
            .into_tuple::<Option<i64>>()
            .one(&txn)
            .await?
            .flatten();
        let updated = room::Entity::update_many()
            .col_expr(room::Column::SeenAt, Expr::value(millis(now)))
            .col_expr(room::Column::SeenThrough, Expr::value(newest))
            .filter(room::Column::Id.eq(id.get()))
            .exec(&txn)
            .await?;
        if updated.rows_affected > 0 {
            let space_id = crate::sync_changes::room_space_in_tx(&txn, id).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Room,
                    id.get().to_string(),
                    Some(id),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    now,
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(updated.rows_affected > 0)
    }

    /// Makes room `id` the room of `project` (none: no project's); `false` when there is no
    /// such room.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_project(
        &self,
        id: RoomId,
        project: Option<ProjectId>,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let updated = room::Entity::update_many()
            .col_expr(
                room::Column::ProjectId,
                Expr::value(project.map(ProjectId::get)),
            )
            .filter(room::Column::Id.eq(id.get()))
            .exec(&txn)
            .await?;
        if updated.rows_affected > 0 {
            let space_id = crate::sync_changes::room_space_in_tx(&txn, id).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Room,
                    id.get().to_string(),
                    Some(id),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    Timestamp::now(),
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(updated.rows_affected > 0)
    }

    /// Makes a room called `name` at `now`, parented to [`RoomId::MAIN`].
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn create(&self, name: &str, now: Timestamp) -> Result<Room, DbError> {
        let txn = begin_write(&self.conn).await?;
        let row = room::ActiveModel {
            name: Set(name.to_owned()),
            created_at: Set(millis(now)),
            parent: Set(Some(RoomId::MAIN.get())),
            task: Set(None),
            anchor: Set(None),
            archived_at: Set(None),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                row.id.to_string(),
                Some(RoomId::new(row.id)),
                Some(SpaceId::new(row.space_id)),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        from_row(row)
    }

    /// Creates a top-level owner room called `name` inside a write transaction after checking
    /// case-insensitive name uniqueness across owner rooms, optionally linking `project`.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::DuplicateName`] when another top-level room already uses `name`
    /// (case-insensitive), or [`RoomStoreError::Db`] on storage failures.
    pub async fn create_owner(
        &self,
        name: &str,
        project: Option<ProjectId>,
        now: Timestamp,
    ) -> Result<Room, RoomStoreError> {
        self.create_owner_in_space(name, project, SpaceId::PERSONAL, now)
            .await
    }

    /// Creates a top-level owner room called `name` inside `space_id` after verifying the Space
    /// exists and checking case-insensitive name uniqueness across owner rooms.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::InvalidSpace`] when `space_id` does not exist,
    /// [`RoomStoreError::DuplicateName`] when another top-level room already uses `name`
    /// (case-insensitive), or [`RoomStoreError::Db`] on storage failures.
    pub async fn create_owner_in_space(
        &self,
        name: &str,
        project: Option<ProjectId>,
        space_id: SpaceId,
        now: Timestamp,
    ) -> Result<Room, RoomStoreError> {
        let trimmed = name.trim();
        let key = trimmed.to_lowercase();
        let txn = begin_write(&self.conn).await?;
        if space::Entity::find_by_id(space_id.get())
            .one(&txn)
            .await?
            .is_none()
        {
            return Err(RoomStoreError::InvalidSpace(space_id));
        }
        if let Some(existing) = owners_rows(&txn)
            .await?
            .into_iter()
            .find(|row| row.name.trim().to_lowercase() == key)
        {
            return Err(RoomStoreError::DuplicateName {
                name: existing.name,
                existing_id: RoomId::new(existing.id),
                archived: existing.archived_at.is_some(),
            });
        }
        let inserted = room::ActiveModel {
            name: Set(trimmed.to_owned()),
            created_at: Set(millis(now)),
            project_id: Set(project.map(ProjectId::get)),
            parent: Set(Some(RoomId::MAIN.get())),
            task: Set(None),
            anchor: Set(None),
            archived_at: Set(None),
            space_id: Set(space_id.get()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                inserted.id.to_string(),
                Some(RoomId::new(inserted.id)),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(inserted)?)
    }

    /// Sets or clears a room's editable `group_brief`, incrementing `group_brief_version` and
    /// recording `updated_by`.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`] or [`RoomStoreError::Db`].
    pub async fn set_group_brief(
        &self,
        id: RoomId,
        brief: Option<&str>,
        updated_by: Option<&str>,
    ) -> Result<Room, RoomStoreError> {
        self.set_group_brief_checked(id, brief, updated_by, None, Timestamp::now())
            .await
    }

    /// Sets or clears a room's editable `group_brief` with optional optimistic concurrency check
    /// on `expected_version`, atomically recording a `room` change in `sync_changes`.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`], [`RoomStoreError::BriefVersionConflict`], or
    /// [`RoomStoreError::Db`].
    pub async fn set_group_brief_checked(
        &self,
        id: RoomId,
        brief: Option<&str>,
        updated_by: Option<&str>,
        expected_version: Option<i32>,
        now: Timestamp,
    ) -> Result<Room, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = room::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Err(RoomStoreError::NotFound(id));
        };
        if let Some(expected) = expected_version
            && row.group_brief_version != expected
        {
            return Err(RoomStoreError::BriefVersionConflict {
                current_brief: row.group_brief,
                current_version: row.group_brief_version,
                updated_by: row.group_brief_updated_by,
            });
        }
        let next_version = row.group_brief_version.saturating_add(1);
        let space_id = SpaceId::new(row.space_id);
        let mut active = row.into_active_model();
        active.group_brief = Set(brief.map(str::to_owned));
        active.group_brief_version = Set(next_version);
        active.group_brief_updated_by = Set(updated_by.map(str::to_owned));
        let updated = active.update(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                id.get().to_string(),
                Some(id),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(updated)?)
    }

    /// Sets or clears a room's designated `lead_agent_id` (separate from per-member mode).
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`] or [`RoomStoreError::Db`].
    pub async fn set_lead_agent(
        &self,
        id: RoomId,
        lead: Option<&AgentId>,
    ) -> Result<Room, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = room::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Err(RoomStoreError::NotFound(id));
        };
        let space_id = SpaceId::new(row.space_id);
        let mut active = row.into_active_model();
        active.lead_agent_id = Set(lead.map(|id| id.as_str().to_owned()));
        let updated = active.update(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                id.get().to_string(),
                Some(id),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                Timestamp::now(),
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(updated)?)
    }

    /// Returns the room's sticky `active_speaker_agent_id` for follow-up turns, if set.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn active_speaker(&self, id: RoomId) -> Result<Option<String>, DbError> {
        let row = room::Entity::find_by_id(id.get())
            .select_only()
            .column(room::Column::ActiveSpeakerAgentId)
            .into_tuple::<Option<String>>()
            .one(&self.read_conn)
            .await?;
        Ok(row.flatten())
    }

    /// Returns whether a durable device handover is pending for `id`, along with its optional note.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn handover(&self, id: RoomId) -> Result<(bool, Option<String>), DbError> {
        let row = room::Entity::find_by_id(id.get())
            .select_only()
            .column(room::Column::HandoverPending)
            .column(room::Column::HandoverNote)
            .into_tuple::<(bool, Option<String>)>()
            .one(&self.read_conn)
            .await?;
        Ok(row.unwrap_or((false, None)))
    }

    /// Sets or clears a room's sticky `active_speaker_agent_id` for follow-up turns.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`] or [`RoomStoreError::Db`].
    pub async fn set_active_speaker(
        &self,
        id: RoomId,
        agent_id: Option<&str>,
    ) -> Result<Room, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = room::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Err(RoomStoreError::NotFound(id));
        };
        let space_id = SpaceId::new(row.space_id);
        let mut active = row.into_active_model();
        active.active_speaker_agent_id = Set(agent_id.map(str::to_owned));
        let updated = active.update(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                id.get().to_string(),
                Some(id),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                Timestamp::now(),
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(updated)?)
    }

    /// Sets or clears a room's durable device handover flag and optional note.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`] or [`RoomStoreError::Db`].
    pub async fn set_handover(
        &self,
        id: RoomId,
        pending: bool,
        note: Option<&str>,
    ) -> Result<Room, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = room::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Err(RoomStoreError::NotFound(id));
        };
        let space_id = SpaceId::new(row.space_id);
        let mut active = row.into_active_model();
        active.handover_pending = Set(pending);
        active.handover_note = Set(note.map(str::to_owned));
        let updated = active.update(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                id.get().to_string(),
                Some(id),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                Timestamp::now(),
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(updated)?)
    }

    /// Counts non-archived bounded child Threads directly nested under `parent`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn count_bounded_children(&self, parent: RoomId) -> Result<u32, DbError> {
        use sea_orm::PaginatorTrait as _;

        let count = room::Entity::find()
            .filter(room::Column::Parent.eq(parent.get()))
            .filter(room::Column::Kind.eq(ScopeLifetime::Bounded.as_str()))
            .filter(room::Column::ArchivedAt.is_null())
            .count(&self.read_conn)
            .await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Returns the owning Space id for `id`, when that room exists.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn space_of(&self, id: RoomId) -> Result<Option<SpaceId>, DbError> {
        let space_id: Option<i64> = room::Entity::find_by_id(id.get())
            .select_only()
            .column(room::Column::SpaceId)
            .into_tuple()
            .one(&self.read_conn)
            .await?;
        Ok(space_id.map(SpaceId::new))
    }

    /// Updates a room's `name`, `project`, or `archived_at` inside a write transaction.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`] when `id` does not exist,
    /// [`RoomStoreError::DuplicateName`] when `name` matches another top-level room
    /// (case-insensitive), or [`RoomStoreError::Db`] on storage failures.
    pub async fn update_owner(
        &self,
        id: RoomId,
        name: Option<&str>,
        project: Option<Option<ProjectId>>,
        archived_at: Option<Option<Timestamp>>,
    ) -> Result<Room, RoomStoreError> {
        self.update_owner_fields(
            id,
            RoomOwnerUpdate {
                name: name.map(str::to_owned),
                project,
                space: None,
                archived_at,
            },
        )
        .await
    }

    /// Updates a room's `name`, legacy `project`, `space_id`, or `archived_at` inside a write
    /// transaction. When `space_id` changes, all bounded descendant rooms under `id` move to the
    /// same Space atomically so the Scope tree remains consistent.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`] when `id` does not exist,
    /// [`RoomStoreError::DuplicateName`] when `name` matches another top-level room
    /// (case-insensitive), or [`RoomStoreError::Db`] on storage failures.
    pub async fn update_owner_fields(
        &self,
        id: RoomId,
        patch: RoomOwnerUpdate,
    ) -> Result<Room, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = room::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Err(RoomStoreError::NotFound(id));
        };
        let old_space_id = row.space_id;
        let mut active = row.into_active_model();
        if let Some(next_name) = patch.name.as_deref() {
            let trimmed = next_name.trim();
            let key = trimmed.to_lowercase();
            if let Some(conflict) = owners_rows(&txn)
                .await?
                .into_iter()
                .find(|other| other.id != id.get() && other.name.trim().to_lowercase() == key)
            {
                return Err(RoomStoreError::DuplicateName {
                    name: conflict.name,
                    existing_id: RoomId::new(conflict.id),
                    archived: conflict.archived_at.is_some(),
                });
            }
            active.name = Set(trimmed.to_owned());
        }
        if let Some(project) = patch.project {
            active.project_id = Set(project.map(ProjectId::get));
        }
        if let Some(space) = patch.space {
            active.space_id = Set(space.get());
        }
        if let Some(archived_at) = patch.archived_at {
            active.archived_at = Set(archived_at.map(millis));
        }
        let saved = active.update(&txn).await?;
        if let Some(next_space) = patch.space
            && next_space.get() != old_space_id
        {
            let mut visited = BTreeSet::from([id.get()]);
            let mut queue = VecDeque::from([id.get()]);
            let mut descendants = Vec::new();
            while let Some(parent_id) = queue.pop_front() {
                let children = room::Entity::find()
                    .filter(room::Column::Parent.eq(parent_id))
                    .all(&txn)
                    .await?;
                for child in children {
                    if !visited.insert(child.id) {
                        continue;
                    }
                    let is_bounded =
                        child.task.is_some() || child.kind == ScopeLifetime::Bounded.as_str();
                    if is_bounded {
                        descendants.push(child.id);
                        queue.push_back(child.id);
                    }
                }
            }
            if !descendants.is_empty() {
                room::Entity::update_many()
                    .col_expr(room::Column::SpaceId, Expr::value(next_space.get()))
                    .filter(room::Column::Id.is_in(descendants.clone()))
                    .exec(&txn)
                    .await?;
                let now = Timestamp::now();
                for child_id in descendants {
                    crate::sync_changes::SyncChangeStore::record_in_tx(
                        &txn,
                        &crate::sync_changes::NewSyncChange::new(
                            opensecond_core::sync::SyncEntityKind::Room,
                            child_id.to_string(),
                            Some(RoomId::new(child_id)),
                            Some(next_space),
                            opensecond_core::sync::SyncOp::Upsert,
                            now,
                        ),
                    )
                    .await?;
                }
            }
        }
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                saved.id.to_string(),
                Some(RoomId::new(saved.id)),
                Some(SpaceId::new(saved.space_id)),
                opensecond_core::sync::SyncOp::Upsert,
                Timestamp::now(),
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(saved)?)
    }

    /// Archives (`Some(at)`) or restores (`None`) room `id`.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`] when `id` does not exist, or [`RoomStoreError::Db`] on
    /// storage failures.
    pub async fn set_archived(
        &self,
        id: RoomId,
        archived_at: Option<Timestamp>,
    ) -> Result<Room, RoomStoreError> {
        self.update_owner(id, None, None, Some(archived_at)).await
    }

    /// Renames room `id` to `name` without changing its tree placement, project, or archive state.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`] when `id` does not exist, or [`RoomStoreError::Db`] on
    /// storage failures.
    pub async fn rename(&self, id: RoomId, name: &str) -> Result<Room, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(existing) = room::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Err(RoomStoreError::NotFound(id));
        };
        let mut active: room::ActiveModel = existing.into();
        active.name = Set(name.to_owned());
        let saved = active.update(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                saved.id.to_string(),
                Some(RoomId::new(saved.id)),
                Some(SpaceId::new(saved.space_id)),
                opensecond_core::sync::SyncOp::Upsert,
                Timestamp::now(),
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(saved)?)
    }

    /// Validates that `id` is a deletable channel without mutating anything and returns all room
    /// ids that would be removed (`[id, ...bounded_descendants]`).
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`], [`RoomStoreError::MainProtected`],
    /// [`RoomStoreError::AgentRoomProtected`], [`RoomStoreError::FamilyRoomProtected`],
    /// [`RoomStoreError::TaskThreadNotChannel`], or [`RoomStoreError::Db`].
    pub async fn check_deletable(&self, id: RoomId) -> Result<Vec<RoomId>, RoomStoreError> {
        let row = check_delete_guards(&self.conn, id).await?;
        let descendants = collect_bounded_descendants(&self.conn, row.id).await?;
        let mut ids = Vec::with_capacity(1 + descendants.len());
        ids.push(RoomId::new(row.id));
        ids.extend(descendants.into_iter().map(RoomId::new));
        Ok(ids)
    }

    /// Permanently deletes channel `id`, its bounded child task-thread rooms, and all
    /// associated messages and room-scoped metadata in a single write transaction. Tasks in
    /// `issues` are preserved with `room = NULL`. Refuses `Main`, configured agent primary rooms,
    /// family rooms, and bounded task threads.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::NotFound`], [`RoomStoreError::MainProtected`],
    /// [`RoomStoreError::AgentRoomProtected`], [`RoomStoreError::FamilyRoomProtected`],
    /// [`RoomStoreError::TaskThreadNotChannel`], or [`RoomStoreError::Db`].
    #[expect(
        clippy::too_many_lines,
        reason = "transactionally cascades bounded children and clears surviving origin_room refs"
    )]
    pub async fn delete_channel(&self, id: RoomId) -> Result<DeletedRoom, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = check_delete_guards(&txn, id).await?;
        let deleted_room = from_row(row.clone())?;
        let descendants = collect_bounded_descendants(&txn, row.id).await?;

        let mut removed_ids = Vec::with_capacity(1 + descendants.len());
        removed_ids.push(row.id);
        removed_ids.extend(descendants.iter().copied());

        // Reparent any non-bounded child rooms to Main so no dangling `parent` links remain.
        room::Entity::update_many()
            .col_expr(room::Column::Parent, Expr::value(Some(RoomId::MAIN.get())))
            .filter(room::Column::Parent.is_in(removed_ids.clone()))
            .filter(room::Column::Id.is_not_in(removed_ids.clone()))
            .exec(&txn)
            .await?;

        // Clear non-FK room references on messaging and failover logs.
        wa_chat::Entity::update_many()
            .col_expr(wa_chat::Column::Room, Expr::value(Option::<i64>::None))
            .filter(wa_chat::Column::Room.is_in(removed_ids.clone()))
            .exec(&txn)
            .await?;
        wa_sent::Entity::update_many()
            .col_expr(wa_sent::Column::Room, Expr::value(Option::<i64>::None))
            .filter(wa_sent::Column::Room.is_in(removed_ids.clone()))
            .exec(&txn)
            .await?;
        failover_event::Entity::update_many()
            .col_expr(
                failover_event::Column::RoomId,
                Expr::value(Option::<i64>::None),
            )
            .filter(failover_event::Column::RoomId.is_in(removed_ids.clone()))
            .exec(&txn)
            .await?;

        // Remove call rows linked to deleted rooms (call_lines and call_hints cascade via FK).
        call::Entity::delete_many()
            .filter(call::Column::RoomId.is_in(removed_ids.clone()))
            .exec(&txn)
            .await?;

        // Remove live activities keyed to deleted rooms.
        let activity_keys: Vec<String> = removed_ids
            .iter()
            .map(|rid| format!("room-{rid}"))
            .collect();
        live_activity::Entity::delete_many()
            .filter(live_activity::Column::ActivityKey.is_in(activity_keys))
            .exec(&txn)
            .await?;

        // Clear anchors on any surviving rooms that pointed at messages in deleted rooms.
        let msg_ids: Vec<i64> = message::Entity::find()
            .select_only()
            .column(message::Column::Id)
            .filter(message::Column::RoomId.is_in(removed_ids.clone()))
            .into_tuple::<i64>()
            .all(&txn)
            .await?;
        if !msg_ids.is_empty() {
            room::Entity::update_many()
                .col_expr(room::Column::Anchor, Expr::value(Option::<i64>::None))
                .filter(room::Column::Anchor.is_in(msg_ids))
                .filter(room::Column::Id.is_not_in(removed_ids.clone()))
                .exec(&txn)
                .await?;
        }

        // Remove prefix ledger lanes and per-room settings keys.
        let mut ledger_cond = Condition::any();
        let mut setting_cond = Condition::any();
        for rid in &removed_ids {
            ledger_cond = ledger_cond
                .add(prefix_ledger::Column::Lane.eq(format!("room:{rid}")))
                .add(prefix_ledger::Column::Lane.starts_with(format!("scope:{rid}/")))
                .add(prefix_ledger::Column::Lane.starts_with(format!("task:{rid}/")));
            setting_cond = setting_cond
                .add(setting::Column::Key.eq(format!("roomTarget:{rid}")))
                .add(setting::Column::Key.eq(format!("agentSession:{rid}")))
                .add(setting::Column::Key.starts_with(format!("agentSession:scope:{rid}/")))
                .add(setting::Column::Key.starts_with(format!("agentSession:task:{rid}/")))
                .add(setting::Column::Key.eq(format!("stoppedThrough:{rid}")))
                .add(setting::Column::Key.eq(format!("threadMirroredTurn:{rid}")))
                .add(setting::Column::Key.eq(format!("picker:{rid}")))
                .add(setting::Column::Key.eq(format!("roomAccount:{rid}")));
        }
        prefix_ledger::Entity::delete_many()
            .filter(ledger_cond)
            .exec(&txn)
            .await?;
        setting::Entity::delete_many()
            .filter(setting_cond)
            .exec(&txn)
            .await?;

        // Delete deepest bounded descendants first, then the channel itself.
        let now = Timestamp::now();
        let space_id = Some(SpaceId::new(row.space_id));
        for rid in descendants.iter().rev() {
            room::Entity::delete_by_id(*rid).exec(&txn).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Thread,
                    rid.to_string(),
                    Some(RoomId::new(*rid)),
                    space_id,
                    opensecond_core::sync::SyncOp::Delete,
                    now,
                ),
            )
            .await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Room,
                    rid.to_string(),
                    Some(RoomId::new(*rid)),
                    space_id,
                    opensecond_core::sync::SyncOp::Delete,
                    now,
                ),
            )
            .await?;
        }
        room::Entity::delete_by_id(row.id).exec(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                row.id.to_string(),
                Some(RoomId::new(row.id)),
                space_id,
                opensecond_core::sync::SyncOp::Delete,
                now,
            ),
        )
        .await?;

        txn.commit().await?;
        Ok(DeletedRoom {
            room: deleted_room,
            removed_room_ids: removed_ids.into_iter().map(RoomId::new).collect(),
        })
    }

    /// Task `task`'s bounded Scope once it holds a conversation: it was branched from a message
    /// (it has an anchor) or the person wrote in it. A Scope made with its task that nobody
    /// has used yet is not one: what the task says still goes where it went before (the room
    /// it was made in, its project's room, or Main).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn live_thread_of(&self, task: TaskId) -> Result<Option<Room>, DbError> {
        let Some(room) = self.of_task(task).await? else {
            return Ok(None);
        };
        if room.anchor.is_some() {
            return Ok(Some(room));
        }
        let spoken = message::Entity::find()
            .filter(message::Column::RoomId.eq(room.id.get()))
            .filter(message::Column::Author.eq(message::Author::User))
            .one(&self.read_conn)
            .await?
            .is_some();
        Ok(spoken.then_some(room))
    }

    /// Creates a task thread room inside a `BEGIN IMMEDIATE` transaction after checking all
    /// [`opensecond_core::tree`] invariants.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::Tree`] when a tree invariant is violated, [`RoomStoreError::Db`] when a
    /// database operation fails.
    pub async fn create_thread(
        &self,
        new: NewThreadRoom,
        now: Timestamp,
    ) -> Result<Room, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let parent_task_thread = None;
        let room = insert_thread(&txn, &new, parent_task_thread, now).await?;
        txn.commit().await?;
        Ok(room)
    }

    /// Creates a task-free Core bounded thread room (`kind = 'bounded'`, `task = NULL`) together
    /// with its 1:1 `room_threads` metadata row in one `BEGIN IMMEDIATE` transaction.
    ///
    /// # Errors
    ///
    /// [`RoomStoreError::Tree`] when parent/anchor/depth invariants fail, or
    /// [`RoomStoreError::Db`] on SQLite failures.
    #[expect(
        clippy::too_many_lines,
        reason = "creates bounded room, room_threads metadata, scope_agents, and sync change in one txn"
    )]
    pub async fn create_bounded_thread(
        &self,
        new: NewBoundedThread,
        now: Timestamp,
    ) -> Result<Room, RoomStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(parent_row) = room::Entity::find_by_id(new.parent.get()).one(&txn).await? else {
            return Err(TreeRefusal::MissingParent(new.parent).into());
        };
        if family_room::Entity::find_by_id(new.parent.get())
            .one(&txn)
            .await?
            .is_some()
        {
            return Err(TreeRefusal::FamilyRoom(new.parent).into());
        }
        if let Some(anchor) = new.anchor {
            let Some(msg) = message::Entity::find_by_id(anchor.get()).one(&txn).await? else {
                return Err(TreeRefusal::MissingAnchor(anchor).into());
            };
            if msg.room_id != new.parent.get() {
                return Err(TreeRefusal::AnchorRoomMismatch {
                    anchor,
                    expected: new.parent,
                    actual: RoomId::new(msg.room_id),
                }
                .into());
            }
        }
        let tree = load_tree(&txn).await?;
        tree.validate_new_bounded_thread(new.parent)?;

        let ts = millis(now);
        let inserted = room::ActiveModel {
            name: Set(new.name.trim().to_owned()),
            created_at: Set(ts),
            project_id: Set(parent_row.project_id),
            parent: Set(Some(new.parent.get())),
            task: Set(None),
            anchor: Set(new.anchor.map(MessageId::get)),
            archived_at: Set(None),
            space_id: Set(parent_row.space_id),
            visibility: Set(parent_row.visibility.clone()),
            kind: Set(ScopeLifetime::Bounded.as_str().to_owned()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        let room_id = RoomId::new(inserted.id);

        let assignee_agent_id = match &new.assignee {
            ThreadAssignee::Human => None,
            ThreadAssignee::Agent(id) => {
                let exists = configured_agent::Entity::find_by_id(id.as_str())
                    .one(&txn)
                    .await?
                    .is_some();
                exists.then(|| id.as_str().to_owned())
            }
        };
        let root_thread_id = new.root_thread_id.map_or(inserted.id, RoomId::get);
        room_thread::ActiveModel {
            room_id: Set(inserted.id),
            assignee_kind: Set(new.assignee.kind_str().to_owned()),
            assignee_agent_id: Set(assignee_agent_id),
            fence_token: Set(1),
            settled_at: Set(None),
            delegated_by_agent_id: Set(None),
            root_thread_id: Set(Some(root_thread_id)),
            delegation_depth: Set(0),
            delegation_state: Set(None),
            fanout_group_id: Set(None),
            rollup_policy: Set(RollupPolicy::OnAllSiblingsTerminal.as_str().to_owned()),
            child_rollup_notified_at: Set(None),
            budget_allocated_cents: Set(None),
            budget_spent_cents: Set(0),
            updated_at: Set(ts),
        }
        .insert(&txn)
        .await?;

        if let ThreadAssignee::Agent(agent_id) = &new.assignee
            && !agent_id.is_main()
        {
            let existing =
                scope_agent::Entity::find_by_id((inserted.id, agent_id.as_str().to_owned()))
                    .one(&txn)
                    .await?;
            if existing.is_none() {
                scope_agent::ActiveModel {
                    scope_id: Set(inserted.id),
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
                    added_at: Set(ts),
                    added_by: Set(Some("owner".to_owned())),
                    share_past_messages: Set(true),
                    history_cutoff_message_id: Set(None),
                }
                .insert(&txn)
                .await?;
            }
        }

        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                inserted.id.to_string(),
                Some(room_id),
                Some(SpaceId::new(inserted.space_id)),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Thread,
                inserted.id.to_string(),
                Some(room_id),
                Some(SpaceId::new(inserted.space_id)),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(inserted)?)
    }

    /// Returns whether `room` is a bounded thread (`rooms.kind == "bounded"` or legacy `task` set).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn is_bounded(&self, id: RoomId) -> Result<bool, DbError> {
        let row = room::Entity::find_by_id(id.get())
            .select_only()
            .columns([room::Column::Kind, room::Column::Task])
            .into_tuple::<(String, Option<i64>)>()
            .one(&self.read_conn)
            .await?;
        Ok(row
            .is_some_and(|(kind, task)| kind == ScopeLifetime::Bounded.as_str() || task.is_some()))
    }

    /// Reads Core bounded-thread metadata (`room_threads`) for `room`, if present.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn thread_meta(&self, id: RoomId) -> Result<Option<RoomThreadMeta>, DbError> {
        room_thread::Entity::find_by_id(id.get())
            .one(&self.read_conn)
            .await?
            .map(thread_meta_from_row)
            .transpose()
    }

    /// Batch-reads Core bounded-thread metadata (`room_threads`) for `ids`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn thread_metas(
        &self,
        ids: &[RoomId],
    ) -> Result<BTreeMap<RoomId, RoomThreadMeta>, DbError> {
        let mut out = BTreeMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        for chunk in ids.chunks(500) {
            let rows = room_thread::Entity::find()
                .filter(room_thread::Column::RoomId.is_in(chunk.iter().map(|r| r.get())))
                .all(&self.read_conn)
                .await?;
            for row in rows {
                let meta = thread_meta_from_row(row)?;
                out.insert(meta.room_id, meta);
            }
        }
        Ok(out)
    }

    /// Reads all Core bounded-thread metadata rows (`room_threads`).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn all_thread_metas(&self) -> Result<BTreeMap<RoomId, RoomThreadMeta>, DbError> {
        let rows = room_thread::Entity::find().all(&self.read_conn).await?;
        let mut out = BTreeMap::new();
        for row in rows {
            let meta = thread_meta_from_row(row)?;
            out.insert(meta.room_id, meta);
        }
        Ok(out)
    }

    /// Reads the authoritative Core monotonic `fence_token` for bounded thread `room`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn fence_token_of(&self, id: RoomId) -> Result<Option<u64>, DbError> {
        let row = room_thread::Entity::find_by_id(id.get())
            .select_only()
            .column(room_thread::Column::FenceToken)
            .into_tuple::<i64>()
            .one(&self.read_conn)
            .await?;
        Ok(row.and_then(|v| u64::try_from(v).ok()))
    }

    /// Atomically increments `room_threads.fence_token` and returns the new fence value.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn bump_fence_token(&self, id: RoomId) -> Result<Option<u64>, DbError> {
        let txn = begin_write(&self.conn).await?;
        let row = txn
            .query_one_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Sqlite,
                "UPDATE room_threads SET fence_token = fence_token + 1 WHERE room_id = ? RETURNING fence_token",
                vec![id.get().into()],
            ))
            .await?;
        let next = row
            .map(|r| r.try_get_by_index::<i64>(0))
            .transpose()?
            .and_then(|v| u64::try_from(v).ok());
        txn.commit().await?;
        Ok(next)
    }

    /// Reads the explicit [`ThreadAssignee`] for bounded thread `room` from `room_threads`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn assignee_of_room(&self, id: RoomId) -> Result<Option<ThreadAssignee>, DbError> {
        let Some(row) = room_thread::Entity::find_by_id(id.get())
            .select_only()
            .columns([
                room_thread::Column::AssigneeKind,
                room_thread::Column::AssigneeAgentId,
            ])
            .into_tuple::<(String, Option<String>)>()
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        let fallback_owner = if row.0 == "human" {
            Owner::Person
        } else {
            Owner::Assistant
        };
        let parsed =
            ThreadAssignee::parse(&row.0, row.1.as_deref(), fallback_owner).map_err(|_| {
                DbError::CorruptValue {
                    column: "room_threads.assignee_agent_id",
                    value: row.1.unwrap_or_default(),
                }
            })?;
        Ok(Some(parsed))
    }

    /// Lists up to `limit` bounded thread room ids currently assigned to `agent_id`, newest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn bounded_rooms_for_assignee(
        &self,
        agent_id: &AgentId,
        limit: u64,
    ) -> Result<Vec<RoomId>, DbError> {
        let rows: Vec<i64> = room_thread::Entity::find()
            .select_only()
            .column(room_thread::Column::RoomId)
            .filter(room_thread::Column::AssigneeAgentId.eq(agent_id.as_str()))
            .order_by_desc(room_thread::Column::UpdatedAt)
            .limit(limit)
            .into_tuple()
            .all(&self.read_conn)
            .await?;
        Ok(rows.into_iter().map(RoomId::new).collect())
    }

    /// Sets or clears `room_threads.settled_at` and optional `delegation_state` for bounded thread
    /// `id`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn set_thread_state(
        &self,
        id: RoomId,
        settled_at: Option<Timestamp>,
        delegation_state: Option<DelegationState>,
        now: Timestamp,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let ts = millis(now);
        let updated = room_thread::Entity::update_many()
            .col_expr(
                room_thread::Column::SettledAt,
                Expr::value(settled_at.map(millis)),
            )
            .col_expr(
                room_thread::Column::DelegationState,
                Expr::value(delegation_state.map(|s| s.as_str().to_owned())),
            )
            .col_expr(room_thread::Column::UpdatedAt, Expr::value(ts))
            .filter(room_thread::Column::RoomId.eq(id.get()))
            .exec(&txn)
            .await?;
        if updated.rows_affected > 0 {
            let space_id = crate::sync_changes::room_space_in_tx(&txn, id).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Thread,
                    id.get().to_string(),
                    Some(id),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    now,
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(updated.rows_affected > 0)
    }

    /// Sets or clears `room_threads.settled_at` for bounded thread `id`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn set_settled_at(
        &self,
        id: RoomId,
        settled_at: Option<Timestamp>,
        now: Timestamp,
    ) -> Result<bool, DbError> {
        self.set_thread_state(id, settled_at, None, now).await
    }

    /// Atomically reassigns Core bounded thread `id` to `assignee`, bumps `fence_token` on
    /// `room_threads`, withdraws open `approval_requests` bound to `(id, old_fence)`, ensures
    /// `scope_agents` membership, and returns
    /// `(previous_agent_id, old_fence, new_fence, withdrawn_approvals)`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    #[expect(
        clippy::too_many_lines,
        reason = "thread reassignment, fence bump, approval withdrawal, and scope membership run in one txn"
    )]
    pub async fn assign_bounded_thread(
        &self,
        id: RoomId,
        assignee: &ThreadAssignee,
        now: Timestamp,
    ) -> Result<Option<(Option<AgentId>, u64, u64, u64)>, DbError> {
        let txn = begin_write(&self.conn).await?;
        let ts = millis(now);
        let rt_row = if let Some(row) = room_thread::Entity::find_by_id(id.get()).one(&txn).await? {
            row
        } else {
            let Some(room_row) = room::Entity::find_by_id(id.get()).one(&txn).await? else {
                return Ok(None);
            };
            if room_row.kind != ScopeLifetime::Bounded.as_str() && room_row.task.is_none() {
                return Ok(None);
            }
            room_thread::ActiveModel {
                room_id: Set(id.get()),
                assignee_kind: Set("agent".to_owned()),
                assignee_agent_id: Set(None),
                fence_token: Set(1),
                settled_at: Set(None),
                delegated_by_agent_id: Set(None),
                root_thread_id: Set(Some(id.get())),
                delegation_depth: Set(0),
                delegation_state: Set(None),
                fanout_group_id: Set(None),
                rollup_policy: Set(RollupPolicy::OnAllSiblingsTerminal.as_str().to_owned()),
                child_rollup_notified_at: Set(None),
                budget_allocated_cents: Set(None),
                budget_spent_cents: Set(0),
                updated_at: Set(ts),
            }
            .insert(&txn)
            .await?
        };

        let previous = rt_row
            .assignee_agent_id
            .as_deref()
            .and_then(|aid| AgentId::parse(aid).ok());
        let old_fence = u64::try_from(rt_row.fence_token).unwrap_or(1);
        let new_fence_i64 = rt_row.fence_token.saturating_add(1);
        let new_fence = u64::try_from(new_fence_i64).unwrap_or(old_fence.saturating_add(1));

        let next_agent_id = match assignee {
            ThreadAssignee::Human => None,
            ThreadAssignee::Agent(aid) => {
                let exists = configured_agent::Entity::find_by_id(aid.as_str())
                    .one(&txn)
                    .await?
                    .is_some();
                exists.then(|| aid.as_str().to_owned())
            }
        };

        let mut active = rt_row.into_active_model();
        active.assignee_kind = Set(assignee.kind_str().to_owned());
        active.assignee_agent_id = Set(next_agent_id);
        active.fence_token = Set(new_fence_i64);
        active.updated_at = Set(ts);
        active.update(&txn).await?;

        // Atomically withdraw open approvals bound to (thread_id, old_fence).
        let withdrawn = approval_request::Entity::update_many()
            .col_expr(approval_request::Column::State, Expr::value("withdrawn"))
            .col_expr(
                approval_request::Column::StateReason,
                Expr::value("thread_reassigned_or_canceled"),
            )
            .col_expr(approval_request::Column::ClosedAt, Expr::value(ts))
            .filter(approval_request::Column::ThreadId.eq(id.get()))
            .filter(
                approval_request::Column::FenceToken
                    .eq(i64::try_from(old_fence).unwrap_or(i64::MAX)),
            )
            .filter(approval_request::Column::State.is_in(["pending", "approved"]))
            .exec(&txn)
            .await?;

        // Ensure an assigned Agent appears in scope_agents (INSERT OR IGNORE).
        if let ThreadAssignee::Agent(agent_id) = assignee {
            let existing =
                scope_agent::Entity::find_by_id((id.get(), agent_id.as_str().to_owned()))
                    .one(&txn)
                    .await?;
            if existing.is_none() {
                scope_agent::ActiveModel {
                    scope_id: Set(id.get()),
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
                    added_at: Set(ts),
                    added_by: Set(Some("owner".to_owned())),
                    share_past_messages: Set(true),
                    history_cutoff_message_id: Set(None),
                }
                .insert(&txn)
                .await?;
            }
        }

        let space_id = crate::sync_changes::room_space_in_tx(&txn, id).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Thread,
                id.get().to_string(),
                Some(id),
                space_id,
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;

        txn.commit().await?;
        Ok(Some((
            previous,
            old_fence,
            new_fence,
            withdrawn.rows_affected,
        )))
    }
}

pub(crate) fn thread_meta_from_row(row: room_thread::Model) -> Result<RoomThreadMeta, DbError> {
    let fallback_owner = if row.assignee_kind == "human" {
        Owner::Person
    } else {
        Owner::Assistant
    };
    let assignee = ThreadAssignee::parse(
        &row.assignee_kind,
        row.assignee_agent_id.as_deref(),
        fallback_owner,
    )
    .map_err(|_| DbError::CorruptValue {
        column: "room_threads.assignee_agent_id",
        value: row.assignee_agent_id.clone().unwrap_or_default(),
    })?;
    Ok(RoomThreadMeta {
        room_id: RoomId::new(row.room_id),
        assignee,
        fence_token: u64::try_from(row.fence_token).unwrap_or(1).max(1),
        settled_at: row.settled_at.map(instant).transpose()?,
        delegated_by_agent_id: row
            .delegated_by_agent_id
            .as_deref()
            .and_then(|s| AgentId::parse(s).ok()),
        root_thread_id: row.root_thread_id.map(RoomId::new),
        delegation_depth: u8::try_from(row.delegation_depth).unwrap_or(0),
        delegation_state: row
            .delegation_state
            .as_deref()
            .and_then(DelegationState::parse),
        fanout_group_id: row.fanout_group_id,
        rollup_policy: RollupPolicy::parse(&row.rollup_policy)
            .unwrap_or(RollupPolicy::OnAllSiblingsTerminal),
        child_rollup_notified_at: row.child_rollup_notified_at.map(instant).transpose()?,
        budget_allocated_cents: row
            .budget_allocated_cents
            .and_then(|v| u64::try_from(v).ok()),
        budget_spent_cents: u64::try_from(row.budget_spent_cents).unwrap_or(0),
        updated_at: instant(row.updated_at)?,
    })
}

pub(crate) async fn ensure_room_thread_in_tx<C: ConnectionTrait>(
    conn: &C,
    room_id: RoomId,
    assignee: &ThreadAssignee,
    fence_token: i64,
    root_thread_id: Option<RoomId>,
    now: Timestamp,
) -> Result<(), DbError> {
    let ts = millis(now);
    let agent_id = match assignee {
        ThreadAssignee::Human => None,
        ThreadAssignee::Agent(id) => {
            let exists = configured_agent::Entity::find_by_id(id.as_str())
                .one(conn)
                .await?
                .is_some();
            exists.then(|| id.as_str().to_owned())
        }
    };
    if let Some(existing) = room_thread::Entity::find_by_id(room_id.get())
        .one(conn)
        .await?
    {
        let mut active = existing.into_active_model();
        active.assignee_kind = Set(assignee.kind_str().to_owned());
        active.assignee_agent_id = Set(agent_id);
        active.fence_token = Set(fence_token.max(1));
        if let Some(root) = root_thread_id {
            active.root_thread_id = Set(Some(root.get()));
        }
        active.updated_at = Set(ts);
        active.update(conn).await?;
    } else {
        room_thread::ActiveModel {
            room_id: Set(room_id.get()),
            assignee_kind: Set(assignee.kind_str().to_owned()),
            assignee_agent_id: Set(agent_id),
            fence_token: Set(fence_token.max(1)),
            settled_at: Set(None),
            delegated_by_agent_id: Set(None),
            root_thread_id: Set(Some(root_thread_id.map_or(room_id.get(), RoomId::get))),
            delegation_depth: Set(0),
            delegation_state: Set(None),
            fanout_group_id: Set(None),
            rollup_policy: Set(RollupPolicy::OnAllSiblingsTerminal.as_str().to_owned()),
            child_rollup_notified_at: Set(None),
            budget_allocated_cents: Set(None),
            budget_spent_cents: Set(0),
            updated_at: Set(ts),
        }
        .insert(conn)
        .await?;
    }
    Ok(())
}

const fn room_id_val(id: i64) -> i64 {
    id
}

pub(crate) async fn load_tree<C: ConnectionTrait>(conn: &C) -> Result<RoomTree, DbError> {
    let nodes = room::Entity::find()
        .order_by_asc(room::Column::Id)
        .all(conn)
        .await?
        .into_iter()
        .map(|row| TreeNode {
            id: RoomId::new(row.id),
            parent: row.parent.map(RoomId::new),
            task: row.task.map(TaskId::new),
            anchor: row.anchor.map(MessageId::new),
        });
    Ok(RoomTree::new(nodes))
}

pub(crate) async fn thread_of_task<C: ConnectionTrait>(
    conn: &C,
    task: TaskId,
) -> Result<Option<RoomId>, DbError> {
    Ok(room::Entity::find()
        .select_only()
        .column(room::Column::Id)
        .filter(room::Column::Task.eq(task.get()))
        .into_tuple::<i64>()
        .one(conn)
        .await?
        .map(RoomId::new))
}

pub(crate) async fn insert_thread<C: ConnectionTrait>(
    conn: &C,
    new: &NewThreadRoom,
    parent_task_thread: Option<RoomId>,
    now: Timestamp,
) -> Result<Room, RoomStoreError> {
    let Some(parent_row) = room::Entity::find_by_id(new.parent.get()).one(conn).await? else {
        return Err(TreeRefusal::MissingParent(new.parent).into());
    };
    if family_room::Entity::find_by_id(new.parent.get())
        .one(conn)
        .await?
        .is_some()
    {
        return Err(TreeRefusal::FamilyRoom(new.parent).into());
    }
    // The task owns an empty bounded Scope already (made with it, before anyone wrote there):
    // it is moved where this thread is asked for instead of refused.
    if let Some(existing) = thread_of_task(conn, new.task).await?
        && existing != new.parent
        && is_empty_thread(conn, existing).await?
    {
        if let Some(expected) = parent_task_thread
            && expected != new.parent
        {
            return Err(TreeRefusal::TaskAlreadyHasThread {
                task: new.task,
                room: existing,
            }
            .into());
        }
        check_anchor(conn, new).await?;
        return move_thread(conn, existing, &parent_row, new).await;
    }
    let tree = load_tree(conn).await?;
    tree.validate_new_thread(new.parent, new.task, parent_task_thread)?;
    check_anchor(conn, new).await?;
    let project_id = new.project.map(ProjectId::get).or(parent_row.project_id);
    // A task's room is a bounded Scope in its parent's Space, with its parent's audience.
    let inserted = room::ActiveModel {
        name: Set(new.name.clone()),
        created_at: Set(millis(now)),
        project_id: Set(project_id),
        parent: Set(Some(new.parent.get())),
        task: Set(Some(new.task.get())),
        anchor: Set(new.anchor.map(MessageId::get)),
        archived_at: Set(None),
        space_id: Set(parent_row.space_id),
        visibility: Set(parent_row.visibility.clone()),
        kind: Set(ScopeLifetime::Bounded.as_str().to_owned()),
        ..Default::default()
    }
    .insert(conn)
    .await?;
    crate::sync_changes::SyncChangeStore::record_in_tx(
        conn,
        &crate::sync_changes::NewSyncChange::new(
            opensecond_core::sync::SyncEntityKind::Room,
            inserted.id.to_string(),
            Some(RoomId::new(inserted.id)),
            Some(SpaceId::new(inserted.space_id)),
            opensecond_core::sync::SyncOp::Upsert,
            now,
        ),
    )
    .await?;
    crate::sync_changes::SyncChangeStore::record_in_tx(
        conn,
        &crate::sync_changes::NewSyncChange::new(
            opensecond_core::sync::SyncEntityKind::Thread,
            inserted.id.to_string(),
            Some(RoomId::new(inserted.id)),
            Some(SpaceId::new(inserted.space_id)),
            opensecond_core::sync::SyncOp::Upsert,
            now,
        ),
    )
    .await?;
    Ok(from_row(inserted)?)
}

async fn check_anchor<C: ConnectionTrait>(
    conn: &C,
    new: &NewThreadRoom,
) -> Result<(), RoomStoreError> {
    if let Some(anchor) = new.anchor {
        let Some(msg) = message::Entity::find_by_id(anchor.get()).one(conn).await? else {
            return Err(TreeRefusal::MissingAnchor(anchor).into());
        };
        if msg.room_id != new.parent.get() {
            return Err(TreeRefusal::AnchorRoomMismatch {
                anchor,
                expected: new.parent,
                actual: RoomId::new(msg.room_id),
            }
            .into());
        }
    }
    Ok(())
}

/// Whether the thread room `id` is a task's bounded Scope made with it that nobody has used
/// yet: not branched from a message (no anchor), no messages and no threads of its own.
pub(crate) async fn is_empty_thread<C: ConnectionTrait>(
    conn: &C,
    id: RoomId,
) -> Result<bool, DbError> {
    use sea_orm::PaginatorTrait as _;

    if room::Entity::find_by_id(id.get())
        .one(conn)
        .await?
        .is_none_or(|row| row.anchor.is_some())
    {
        return Ok(false);
    }

    let messages = message::Entity::find()
        .filter(message::Column::RoomId.eq(id.get()))
        .filter(
            Condition::any()
                .add(message::Column::EventKind.is_null())
                .add(message::Column::EventKind.ne("trace")),
        )
        .count(conn)
        .await?;
    let children = room::Entity::find()
        .filter(room::Column::Parent.eq(id.get()))
        .count(conn)
        .await?;
    Ok(messages == 0 && children == 0)
}

/// Moves the empty thread room `id` to where `new` asks for it, taking its parent's Space and
/// audience.
pub(crate) async fn move_thread<C: ConnectionTrait>(
    conn: &C,
    id: RoomId,
    parent: &room::Model,
    new: &NewThreadRoom,
) -> Result<Room, RoomStoreError> {
    let Some(row) = room::Entity::find_by_id(id.get()).one(conn).await? else {
        return Err(RoomStoreError::NotFound(id));
    };
    let mut active = row.into_active_model();
    active.parent = Set(Some(parent.id));
    active.anchor = Set(new.anchor.map(MessageId::get));
    active.name = Set(new.name.clone());
    active.space_id = Set(parent.space_id);
    active.visibility = Set(parent.visibility.clone());
    if let Some(project) = new.project.map(ProjectId::get).or(parent.project_id) {
        active.project_id = Set(Some(project));
    }
    let updated = active.update(conn).await?;
    crate::sync_changes::SyncChangeStore::record_in_tx(
        conn,
        &crate::sync_changes::NewSyncChange::new(
            opensecond_core::sync::SyncEntityKind::Room,
            updated.id.to_string(),
            Some(RoomId::new(updated.id)),
            Some(SpaceId::new(updated.space_id)),
            opensecond_core::sync::SyncOp::Upsert,
            Timestamp::now(),
        ),
    )
    .await?;
    Ok(from_row(updated)?)
}

pub(crate) fn from_row(row: room::Model) -> Result<Room, DbError> {
    Ok(Room {
        id: RoomId::new(row.id),
        name: row.name,
        created_at: instant(row.created_at)?,
        seen_at: row.seen_at.map(instant).transpose()?,
        seen_through: row.seen_through.map(MessageId::new),
        project: row.project_id.map(ProjectId::new),
        parent: row.parent.map(RoomId::new),
        task: row.task.map(TaskId::new),
        anchor: row.anchor.map(MessageId::new),
        archived_at: row.archived_at.map(instant).transpose()?,
        group_brief: row.group_brief,
        group_brief_version: row.group_brief_version,
        group_brief_updated_by: row.group_brief_updated_by,
        lead_agent_id: row
            .lead_agent_id
            .as_deref()
            .and_then(|s| AgentId::parse(s).ok()),
    })
}

/// Checks all delete-channel guards against `conn` without mutating state.
async fn check_delete_guards<C: ConnectionTrait>(
    conn: &C,
    id: RoomId,
) -> Result<room::Model, RoomStoreError> {
    let Some(row) = room::Entity::find_by_id(id.get()).one(conn).await? else {
        return Err(RoomStoreError::NotFound(id));
    };
    if id == RoomId::MAIN {
        return Err(RoomStoreError::MainProtected);
    }
    if row.kind == ScopeLifetime::Direct.as_str() {
        return Err(RoomStoreError::AgentRoomProtected);
    }
    if configured_agent::Entity::find()
        .filter(configured_agent::Column::DmRoomId.eq(id.get()))
        .one(conn)
        .await?
        .is_some()
    {
        return Err(RoomStoreError::AgentRoomProtected);
    }
    if family_room::Entity::find()
        .filter(family_room::Column::RoomId.eq(id.get()))
        .one(conn)
        .await?
        .is_some()
    {
        return Err(RoomStoreError::FamilyRoomProtected);
    }
    if row.task.is_some() || row.kind == "bounded" {
        return Err(RoomStoreError::TaskThreadNotChannel);
    }
    Ok(row)
}

/// Collects bounded descendant rooms under `root_id` in BFS order (shallowest first),
/// skipping any configured agent or family room.
async fn collect_bounded_descendants<C: ConnectionTrait>(
    conn: &C,
    root_id: i64,
) -> Result<Vec<i64>, DbError> {
    let agent_rooms: BTreeSet<i64> = configured_agent::Entity::find()
        .select_only()
        .column(configured_agent::Column::DmRoomId)
        .filter(configured_agent::Column::DmRoomId.is_not_null())
        .into_tuple::<Option<i64>>()
        .all(conn)
        .await?
        .into_iter()
        .flatten()
        .collect();
    let family_rooms: BTreeSet<i64> = family_room::Entity::find()
        .select_only()
        .column(family_room::Column::RoomId)
        .into_tuple::<i64>()
        .all(conn)
        .await?
        .into_iter()
        .collect();

    let mut visited = BTreeSet::from([root_id]);
    let mut queue = VecDeque::from([root_id]);
    let mut out = Vec::new();
    while let Some(parent_id) = queue.pop_front() {
        let children = room::Entity::find()
            .filter(room::Column::Parent.eq(parent_id))
            .order_by_asc(room::Column::Id)
            .all(conn)
            .await?;
        for child in children {
            if !visited.insert(child.id) {
                continue;
            }
            let is_bounded = child.task.is_some() || child.kind == "bounded";
            let is_direct = child.kind == ScopeLifetime::Direct.as_str();
            if !is_bounded
                || is_direct
                || agent_rooms.contains(&child.id)
                || family_rooms.contains(&child.id)
            {
                continue;
            }
            out.push(child.id);
            queue.push_back(child.id);
        }
    }
    Ok(out)
}

/// The rows of the owner's top-level rooms (every non-thread room except family members' own),
/// oldest first.
pub(crate) async fn owners_rows<C: ConnectionTrait>(conn: &C) -> Result<Vec<room::Model>, DbError> {
    let family: Vec<i64> = family_room::Entity::find()
        .select_only()
        .column(family_room::Column::RoomId)
        .into_tuple()
        .all(conn)
        .await?;
    Ok(room::Entity::find()
        .filter(room::Column::Id.is_not_in(family))
        .filter(room::Column::Task.is_null())
        .filter(room::Column::Kind.ne("bounded"))
        .order_by_asc(room::Column::Id)
        .all(conn)
        .await?)
}
