//! Pinned messages per room: pinning, unpinning, and querying a room's pinned items.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use jiff::Timestamp;
use opensecond_core::message::{Message, PinnedMessage};
use opensecond_core::upload::StoredFile;
use opensecond_core::{MessageId, RoomId};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, QueryFilter, QueryOrder, QuerySelect, TransactionTrait,
};

use crate::entity::{message, pinned_message};
use crate::time::{instant, millis};
use crate::{DbError, begin_write, files, messages};

/// Why pinning or unpinning a message failed or was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PinError {
    /// No message exists with that id.
    #[error("no such message")]
    NotFound,
    /// Server event messages cannot be pinned.
    #[error("event messages cannot be pinned")]
    EventNotPinnable,
    /// A database operation failed.
    #[error(transparent)]
    Database(#[from] DbError),
}

impl From<sea_orm::DbErr> for PinError {
    fn from(error: sea_orm::DbErr) -> Self {
        Self::Database(DbError::from(error))
    }
}

/// Reads and writes pinned messages.
#[derive(Clone, Debug)]
pub struct PinnedMessageStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl PinnedMessageStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Pins `message` in its room at `now`, returning the room it belongs to.
    ///
    /// Pinning an already-pinned message is idempotent and preserves its original pin timestamp.
    ///
    /// # Errors
    ///
    /// [`PinError::NotFound`] when `message` does not exist, [`PinError::EventNotPinnable`] when
    /// it is a server event message, or [`PinError::Database`] when a query fails.
    pub async fn pin(&self, message: MessageId, now: Timestamp) -> Result<RoomId, PinError> {
        let txn = begin_write(&self.conn).await.map_err(DbError::from)?;
        let Some(row) = message::Entity::find_by_id(message.get()).one(&txn).await? else {
            return Err(PinError::NotFound);
        };
        if row.author == message::Author::Event {
            return Err(PinError::EventNotPinnable);
        }
        let existing = pinned_message::Entity::find_by_id(message.get())
            .one(&txn)
            .await?;
        let room = RoomId::new(row.room_id);
        if existing.is_none() {
            pinned_message::ActiveModel {
                message_id: Set(row.id),
                room_id: Set(row.room_id),
                pinned_at: Set(millis(now)),
            }
            .insert(&txn)
            .await?;
            let space_id = crate::sync_changes::room_space_in_tx(&txn, room).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::EntityCache,
                    format!("pinned_messages:{}", room.get()),
                    Some(room),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    now,
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(room)
    }

    /// Unpins `message` from its room, returning the room it belongs to.
    ///
    /// Unpinning a message that is not pinned is idempotent.
    ///
    /// # Errors
    ///
    /// [`PinError::NotFound`] when `message` does not exist, [`PinError::EventNotPinnable`] when
    /// it is a server event message, or [`PinError::Database`] when a query fails.
    pub async fn unpin(&self, message: MessageId) -> Result<RoomId, PinError> {
        let txn = begin_write(&self.conn).await.map_err(DbError::from)?;
        let Some(row) = message::Entity::find_by_id(message.get()).one(&txn).await? else {
            return Err(PinError::NotFound);
        };
        if row.author == message::Author::Event {
            return Err(PinError::EventNotPinnable);
        }
        let deleted = pinned_message::Entity::delete_by_id(message.get())
            .exec(&txn)
            .await?
            .rows_affected;
        let room = RoomId::new(row.room_id);
        if deleted > 0 {
            let space_id = crate::sync_changes::room_space_in_tx(&txn, room).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::EntityCache,
                    format!("pinned_messages:{}", room.get()),
                    Some(room),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    Timestamp::now(),
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(room)
    }

    /// Every pinned message in `room`, newest-pinned first, along with their attached files.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn list_for_room(
        &self,
        room: RoomId,
    ) -> Result<(Vec<PinnedMessage>, BTreeMap<MessageId, Vec<StoredFile>>), DbError> {
        let txn = self.read_conn.begin().await?;
        let pinned = list_in_txn(&txn, room).await?;
        let ids: Vec<MessageId> = pinned.iter().map(|entry| entry.message.id).collect();
        let files = files::of_messages(&txn, &ids).await?;
        txn.commit().await?;
        Ok((pinned, files))
    }

    /// The subset of `ids` that are currently pinned.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn pinned_ids_in(&self, ids: &[MessageId]) -> Result<BTreeSet<MessageId>, DbError> {
        pinned_ids_in_txn(&self.read_conn, ids).await
    }

    /// Counts pinned messages inside `room`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn count_in_room(&self, room: RoomId) -> Result<u32, DbError> {
        use sea_orm::PaginatorTrait as _;

        let count = pinned_message::Entity::find()
            .filter(pinned_message::Column::RoomId.eq(room.get()))
            .count(&self.read_conn)
            .await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }
}

/// [`PinnedMessageStore::list_for_room`]'s pinned list on `conn`, newest-pinned first.
pub(crate) async fn list_in_txn(
    conn: &impl ConnectionTrait,
    room: RoomId,
) -> Result<Vec<PinnedMessage>, DbError> {
    let rows = pinned_message::Entity::find()
        .filter(pinned_message::Column::RoomId.eq(room.get()))
        .order_by_desc(pinned_message::Column::PinnedAt)
        .order_by_desc(pinned_message::Column::MessageId)
        .all(conn)
        .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<MessageId> = rows
        .iter()
        .map(|row| MessageId::new(row.message_id))
        .collect();
    let by_id: HashMap<MessageId, Message> = messages::get_many(conn, &ids)
        .await?
        .into_iter()
        .map(|message| (message.id, message))
        .collect();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let id = MessageId::new(row.message_id);
        if let Some(message) = by_id.get(&id).cloned() {
            out.push(PinnedMessage {
                message,
                pinned_at: instant(row.pinned_at)?,
            });
        }
    }
    Ok(out)
}

/// [`PinnedMessageStore::pinned_ids_in`] on `conn`.
pub(crate) async fn pinned_ids_in_txn(
    conn: &impl ConnectionTrait,
    ids: &[MessageId],
) -> Result<BTreeSet<MessageId>, DbError> {
    if ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let rows: Vec<i64> = pinned_message::Entity::find()
        .select_only()
        .column(pinned_message::Column::MessageId)
        .filter(pinned_message::Column::MessageId.is_in(ids.iter().map(|id| id.get())))
        .into_tuple()
        .all(conn)
        .await?;
    Ok(rows.into_iter().map(MessageId::new).collect())
}

#[cfg(test)]
mod tests {
    use opensecond_core::RoomId;
    use opensecond_core::message::{Author, NewMessage};
    use sea_orm::EntityTrait;

    use super::*;
    use crate::{Database, DatabaseUrl};

    #[tokio::test]
    async fn deleting_message_cascades_to_pinned_messages() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("pins.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_800_000_000).unwrap();
        let msg = db
            .messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "Cascade target".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        db.pinned_messages().pin(msg.id, now).await.unwrap();

        message::Entity::delete_by_id(msg.id.get())
            .exec(&db.pinned_messages().conn)
            .await
            .unwrap();

        let residual = pinned_message::Entity::find_by_id(msg.id.get())
            .one(&db.pinned_messages().conn)
            .await
            .unwrap();
        assert!(residual.is_none());
        let (listed, _) = db
            .pinned_messages()
            .list_for_room(RoomId::MAIN)
            .await
            .unwrap();
        assert_eq!(listed, []);
    }
}
