//! The Channel a work thread was made in (`NewTask::room` -> `thread_work.origin_room`), when
//! that isn't its project's: an agent's work threads are those made in its room.

use opensecond_core::RoomId;
use opensecond_core::task::{Task, TaskId};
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
