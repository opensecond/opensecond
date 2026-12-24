//! Structured interactive cards persisted per chat message (`message_blocks`), ordered by
//! `position`.

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_core::MessageId;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect,
};

use crate::entity::message_block;
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// Input block to persist for a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewMessageBlock {
    /// Wire kind discriminator (`"first_steps"`, ...).
    pub kind: String,
    /// Serialized payload JSON.
    pub payload_json: String,
}

/// Stored block loaded from `message_blocks`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredMessageBlock {
    /// Row id.
    pub id: i64,
    /// Owning message id.
    pub message_id: MessageId,
    /// Zero-based position within the message.
    pub position: i32,
    /// Wire kind discriminator.
    pub kind: String,
    /// Serialized payload JSON.
    pub payload_json: String,
    /// Creation timestamp.
    pub created_at: Timestamp,
}

impl StoredMessageBlock {
    fn from_row(row: message_block::Model) -> Result<Self, DbError> {
        Ok(Self {
            id: row.id,
            message_id: MessageId::new(row.message_id),
            position: row.position,
            kind: row.kind,
            payload_json: row.payload_json,
            created_at: instant(row.created_at)?,
        })
    }
}

/// Reads and writes `message_blocks` rows.
#[derive(Clone, Debug)]
pub struct MessageBlockStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl MessageBlockStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Replaces `message`'s stored blocks with `blocks` in order (`0..len`).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] if the message does not exist or the write fails.
    pub async fn set(
        &self,
        message: MessageId,
        blocks: &[NewMessageBlock],
        now: Timestamp,
    ) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        message_block::Entity::delete_many()
            .filter(message_block::Column::MessageId.eq(message.get()))
            .exec(&txn)
            .await?;
        let created_at = millis(now);
        for (idx, block) in blocks.iter().enumerate() {
            let position = i32::try_from(idx).unwrap_or(i32::MAX);
            message_block::Entity::insert(message_block::ActiveModel {
                message_id: Set(message.get()),
                position: Set(position),
                kind: Set(block.kind.clone()),
                payload_json: Set(block.payload_json.clone()),
                created_at: Set(created_at),
                ..Default::default()
            })
            .exec(&txn)
            .await?;
        }
        txn.commit().await?;
        Ok(())
    }

    /// Appends `blocks` after any existing blocks on `message`, preserving order.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] if the message does not exist or the write fails.
    pub async fn append(
        &self,
        message: MessageId,
        blocks: &[NewMessageBlock],
        now: Timestamp,
    ) -> Result<(), DbError> {
        if blocks.is_empty() {
            return Ok(());
        }
        let txn = begin_write(&self.conn).await?;
        let last_pos: Option<i32> = message_block::Entity::find()
            .select_only()
            .column(message_block::Column::Position)
            .filter(message_block::Column::MessageId.eq(message.get()))
            .order_by_desc(message_block::Column::Position)
            .into_tuple()
            .one(&txn)
            .await?;
        let start = last_pos.map_or(0, |pos| pos.saturating_add(1));
        let created_at = millis(now);
        for (offset, block) in blocks.iter().enumerate() {
            let position = start.saturating_add(i32::try_from(offset).unwrap_or(i32::MAX));
            message_block::Entity::insert(message_block::ActiveModel {
                message_id: Set(message.get()),
                position: Set(position),
                kind: Set(block.kind.clone()),
                payload_json: Set(block.payload_json.clone()),
                created_at: Set(created_at),
                ..Default::default()
            })
            .exec(&txn)
            .await?;
        }
        txn.commit().await?;
        Ok(())
    }

    /// Reads all stored blocks for `messages`, ordered by `(message_id, position, id)`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn of_messages(
        &self,
        messages: &[MessageId],
    ) -> Result<BTreeMap<MessageId, Vec<StoredMessageBlock>>, DbError> {
        let mut grouped: BTreeMap<MessageId, Vec<StoredMessageBlock>> = BTreeMap::new();
        if messages.is_empty() {
            return Ok(grouped);
        }
        let rows = message_block::Entity::find()
            .filter(message_block::Column::MessageId.is_in(messages.iter().map(|id| id.get())))
            .order_by_asc(message_block::Column::MessageId)
            .order_by_asc(message_block::Column::Position)
            .order_by_asc(message_block::Column::Id)
            .all(&self.read_conn)
            .await?;
        for row in rows {
            let block = StoredMessageBlock::from_row(row)?;
            grouped.entry(block.message_id).or_default().push(block);
        }
        Ok(grouped)
    }
}
