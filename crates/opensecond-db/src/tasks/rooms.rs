//! The Channel a work thread was made in (`NewTask::room` -> `thread_work.origin_room`), when
//! that isn't its project's: an agent's work threads are those made in its room.

use std::collections::HashMap;

use opensecond_core::RoomId;
use opensecond_core::task::{Status, Task, TaskId};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};

use super::{TaskStore, find_many_ordered};
use crate::DbError;
use crate::entity::thread_work;

impl TaskStore {
    /// The Channel the task `id` was made in, when one was recorded.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn room_of(&self, id: TaskId) -> Result<Option<RoomId>, DbError> {
        Ok(thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::OriginRoom)
            .filter(thread_work::Column::TaskId.eq(id.get()))
            .into_tuple::<Option<i64>>()
            .one(&self.conn)
            .await?
            .flatten()
            .map(RoomId::new))
    }

    /// The tasks made in any of `rooms`, each with the room it was made in.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn made_in(
        &self,
        rooms: &[RoomId],
    ) -> Result<std::collections::BTreeMap<TaskId, RoomId>, DbError> {
        if rooms.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }
        let found: Vec<(i64, Option<i64>)> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::TaskId)
            .column(thread_work::Column::OriginRoom)
            .filter(thread_work::Column::OriginRoom.is_in(rooms.iter().map(|room| room.get())))
            .into_tuple()
            .all(&self.conn)
            .await?;
        Ok(found
            .into_iter()
            .filter_map(|(id, room)| Some((TaskId::new(id), RoomId::new(room?))))
            .collect())
    }

    /// The tasks made in `room`, the most recently changed first, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn in_room(&self, room: RoomId, limit: u64) -> Result<Vec<Task>, DbError> {
        let ids: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::TaskId)
            .filter(thread_work::Column::OriginRoom.eq(room.get()))
            .order_by_desc(thread_work::Column::Updated)
            .order_by_desc(thread_work::Column::TaskId)
            .limit(limit)
            .into_tuple()
            .all(&self.conn)
            .await?;
        find_many_ordered(&self.conn, &ids).await
    }

    /// Filters `open_rooms` (`(room_id, created_at_ms)` pairs) down to threads whose work facet
    /// is missing or actively `working` / `waiting`, ordered by `COALESCE(updated, created_at)`
    /// descending, then `room_id` descending.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn filter_active_thread_ids(
        &self,
        open_rooms: &[(RoomId, i64)],
    ) -> Result<Vec<RoomId>, DbError> {
        const CHUNK_SIZE: usize = 500;
        if open_rooms.is_empty() {
            return Ok(Vec::new());
        }
        let working = Status::Working.as_str();
        let waiting = Status::Waiting.as_str();
        let mut by_room: HashMap<i64, (String, i64)> = HashMap::with_capacity(open_rooms.len());
        for chunk in open_rooms.chunks(CHUNK_SIZE) {
            let ids: Vec<i64> = chunk.iter().map(|(id, _)| id.get()).collect();
            let rows: Vec<(i64, String, i64)> = thread_work::Entity::find()
                .select_only()
                .column(thread_work::Column::RoomId)
                .column(thread_work::Column::Status)
                .column(thread_work::Column::Updated)
                .filter(thread_work::Column::RoomId.is_in(ids))
                .into_tuple()
                .all(&self.conn)
                .await?;
            for (room_id, status, updated) in rows {
                by_room.insert(room_id, (status, updated));
            }
        }
        let mut active: Vec<(i64, i64)> = open_rooms
            .iter()
            .filter_map(|&(room_id, created_at)| {
                let raw_id = room_id.get();
                match by_room.get(&raw_id) {
                    None => Some((created_at, raw_id)),
                    Some((status, updated)) if status == working || status == waiting => {
                        Some((*updated, raw_id))
                    }
                    Some(_) => None,
                }
            })
            .collect();
        active.sort_unstable_by(|a, b| b.cmp(a));
        Ok(active.into_iter().map(|(_, id)| RoomId::new(id)).collect())
    }

    /// Clears `origin_room` pointers for any work threads that originated in `room_id`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn clear_origin_room(&self, room_id: RoomId) -> Result<(), DbError> {
        thread_work::Entity::update_many()
            .col_expr(
                thread_work::Column::OriginRoom,
                Expr::value(Option::<i64>::None),
            )
            .filter(thread_work::Column::OriginRoom.eq(room_id.get()))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// The tasks assigned to `agent_id` (via `thread_work.assignee_agent_id`), newest first, at
    /// most `limit`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn of_assignee(
        &self,
        agent_id: &opensecond_core::agents::AgentId,
        limit: u64,
    ) -> Result<Vec<Task>, DbError> {
        let ids: Vec<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::TaskId)
            .filter(thread_work::Column::AssigneeAgentId.eq(agent_id.as_str()))
            .order_by_desc(thread_work::Column::Updated)
            .order_by_desc(thread_work::Column::TaskId)
            .limit(limit)
            .into_tuple()
            .all(&self.conn)
            .await?;
        find_many_ordered(&self.conn, &ids).await
    }
}
