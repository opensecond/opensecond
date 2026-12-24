//! What each finished turn cost in tokens (`room_turn_usage`).

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::room_context::TurnUsage;
use sea_orm::{
    ActiveValue::{NotSet, Set},
    ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
};

use crate::DbError;
use crate::entity::room_turn_usage;
use crate::time::{instant, millis};

/// One kept turn, as read back: the counts, with the tool results summed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnUsageRow {
    /// The room the turn ran in.
    pub room: RoomId,
    /// The agent session, when known.
    pub session_id: Option<String>,
    /// When the turn ended.
    pub at: Timestamp,
    /// Full-price input tokens.
    pub input_tokens: u64,
    /// Input tokens read from the prompt cache.
    pub cache_read_tokens: u64,
    /// Input tokens written to the prompt cache.
    pub cache_write_tokens: u64,
    /// The part of the cache writes with the one-hour lifetime.
    pub cache_write_1h_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Model calls in the turn.
    pub api_calls: u32,
    /// Context occupied after the last call.
    pub context_tokens: u64,
    /// Tool results the session read.
    pub tool_outputs: u32,
    /// Their estimated tokens.
    pub tool_output_tokens: u64,
    /// The model, when known.
    pub model: Option<String>,
    /// The agent compacted its transcript during the turn.
    pub compacted: bool,
    /// The turn started a new session.
    pub fresh_session: bool,
}

/// Keeps and reads per-turn token counts (`room_turn_usage`).
#[derive(Clone, Debug)]
pub struct TurnUsageStore {
    conn: DatabaseConnection,
}

impl TurnUsageStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Keeps one finished turn.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (including a foreign-key failure when the room does not exist).
    pub async fn insert(&self, turn: &TurnUsage) -> Result<(), DbError> {
        let model = room_turn_usage::ActiveModel {
            id: NotSet,
            room_id: Set(turn.room.get()),
            session_id: Set(turn.session_id.clone()),
            at: Set(millis(turn.at)),
            input_tokens: Set(to_db(turn.input_tokens)),
            cache_read_tokens: Set(to_db(turn.cache_read_tokens)),
            cache_write_tokens: Set(to_db(turn.cache_write_tokens)),
            cache_write_1h_tokens: Set(to_db(turn.cache_write_1h_tokens)),
            output_tokens: Set(to_db(turn.output_tokens)),
            api_calls: Set(i32::try_from(turn.api_calls).unwrap_or(i32::MAX)),
            context_tokens: Set(to_db(turn.context_tokens)),
            tool_outputs: Set(i32::try_from(turn.tool_outputs.len()).unwrap_or(i32::MAX)),
            tool_output_tokens: Set(to_db(turn.tool_output_tokens())),
            model: Set(turn.model.clone()),
            compacted: Set(turn.compacted),
            fresh_session: Set(turn.fresh_session),
        };
        room_turn_usage::Entity::insert(model)
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Every turn that ended at or after `since`, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn since(&self, since: Timestamp) -> Result<Vec<TurnUsageRow>, DbError> {
        room_turn_usage::Entity::find()
            .filter(room_turn_usage::Column::At.gte(millis(since)))
            .order_by_asc(room_turn_usage::Column::At)
            .order_by_asc(room_turn_usage::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Finds the turn usage row in `room` nearest to `at` within `±window_ms`.
    ///
    /// When `session_id` is supplied, rows matching that session are preferred over rows from a
    /// different session inside the same window.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn nearest_for_room(
        &self,
        room: RoomId,
        session_id: Option<&str>,
        at: Timestamp,
        window_ms: i64,
    ) -> Result<Option<TurnUsageRow>, DbError> {
        let target = millis(at);
        let lo = target.saturating_sub(window_ms.max(0));
        let hi = target.saturating_add(window_ms.max(0));
        let rows = room_turn_usage::Entity::find()
            .filter(room_turn_usage::Column::RoomId.eq(room.get()))
            .filter(room_turn_usage::Column::At.gte(lo))
            .filter(room_turn_usage::Column::At.lte(hi))
            .all(&self.conn)
            .await?;
        let best = rows.into_iter().min_by_key(|row| {
            let session_mismatch = match session_id {
                Some(wanted) => u8::from(row.session_id.as_deref() != Some(wanted)),
                None => 0,
            };
            let delta = row.at.abs_diff(target);
            (session_mismatch, delta, row.id)
        });
        best.map(from_row).transpose()
    }

    /// Removes turns that ended before `cutoff`; returns how many.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn prune_before(&self, cutoff: Timestamp) -> Result<u64, DbError> {
        let result = room_turn_usage::Entity::delete_many()
            .filter(room_turn_usage::Column::At.lt(millis(cutoff)))
            .exec(&self.conn)
            .await?;
        Ok(result.rows_affected)
    }
}

fn to_db(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn from_db(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn from_row(row: room_turn_usage::Model) -> Result<TurnUsageRow, DbError> {
    Ok(TurnUsageRow {
        room: RoomId::new(row.room_id),
        session_id: row.session_id,
        at: instant(row.at)?,
        input_tokens: from_db(row.input_tokens),
        cache_read_tokens: from_db(row.cache_read_tokens),
        cache_write_tokens: from_db(row.cache_write_tokens),
        cache_write_1h_tokens: from_db(row.cache_write_1h_tokens),
        output_tokens: from_db(row.output_tokens),
        api_calls: u32::try_from(row.api_calls).unwrap_or(0),
        context_tokens: from_db(row.context_tokens),
        tool_outputs: u32::try_from(row.tool_outputs).unwrap_or(0),
        tool_output_tokens: from_db(row.tool_output_tokens),
        model: row.model,
        compacted: row.compacted,
        fresh_session: row.fresh_session,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, DatabaseUrl, entity::room};

    fn turn(room: RoomId, at: Timestamp, read: u64) -> TurnUsage {
        TurnUsage {
            room,
            session_id: Some("s-1".to_owned()),
            at,
            input_tokens: 10,
            cache_read_tokens: read,
            cache_write_tokens: 500,
            cache_write_1h_tokens: 500,
            output_tokens: 80,
            api_calls: 3,
            context_tokens: 42_000,
            model: Some("claude-opus-5-5".to_owned()),
            compacted: false,
            fresh_session: false,
            tool_outputs: vec![1_200, 300],
        }
    }

    #[tokio::test]
    async fn turns_are_kept_read_back_in_order_and_pruned_by_age() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("turns.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let t0 = Timestamp::from_second(1_800_000_000).unwrap();
        let room = db.rooms().create("Scratch", t0).await.unwrap().id;
        let store = db.turn_usage();
        let t1 = Timestamp::from_second(1_800_000_600).unwrap();
        store.insert(&turn(room, t1, 30_000)).await.unwrap();
        store.insert(&turn(room, t0, 1_000)).await.unwrap();

        let rows = store.since(t0).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].at, t0);
        assert_eq!(rows[1].cache_read_tokens, 30_000);
        assert_eq!(rows[1].tool_outputs, 2);
        assert_eq!(rows[1].tool_output_tokens, 1_500);
        assert_eq!(rows[1].session_id.as_deref(), Some("s-1"));

        assert_eq!(store.prune_before(t1).await.unwrap(), 1);
        assert_eq!(store.since(t0).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn nearest_for_room_prefers_matching_session_within_window() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("turns_nearest.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let t0 = Timestamp::from_second(1_800_000_000).unwrap();
        let t_close = Timestamp::from_millisecond(1_800_000_002_000).unwrap();
        let t_far = Timestamp::from_millisecond(1_800_000_010_000).unwrap();
        let room = db.rooms().create("Scratch", t0).await.unwrap().id;
        let store = db.turn_usage();

        let mut other = turn(room, t_close, 0);
        other.session_id = Some("other-session".to_owned());
        other.model = Some("wrong-model".to_owned());
        store.insert(&other).await.unwrap();

        let mut matched = turn(room, t_far, 0);
        matched.session_id = Some("wanted-session".to_owned());
        matched.model = Some("right-model".to_owned());
        store.insert(&matched).await.unwrap();

        let hit = store
            .nearest_for_room(room, Some("wanted-session"), t0, 60_000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(hit.model.as_deref(), Some("right-model"));

        let closest = store
            .nearest_for_room(room, None, t0, 60_000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closest.model.as_deref(), Some("wrong-model"));

        let outside = store.nearest_for_room(room, None, t0, 500).await.unwrap();
        assert!(outside.is_none());
    }

    #[tokio::test]
    async fn deleting_the_room_removes_its_turns() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("turns.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let t0 = Timestamp::from_second(1_800_000_000).unwrap();
        let room = db.rooms().create("Scratch", t0).await.unwrap().id;
        let store = db.turn_usage();
        store.insert(&turn(room, t0, 0)).await.unwrap();
        room::Entity::delete_by_id(room.get())
            .exec(&store.conn)
            .await
            .unwrap();
        assert_eq!(store.since(t0).await.unwrap(), Vec::new());
    }
}
