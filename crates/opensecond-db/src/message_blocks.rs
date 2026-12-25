//! Structured interactive cards persisted per chat message (`message_blocks`), ordered by
//! `position`.

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_core::MessageId;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, QuerySelect,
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

    /// Upserts a single block matching `(message, kind)` (updating the latest matching row in place
    /// if present, otherwise appending at the next position).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] if the write fails.
    pub async fn upsert_by_kind(
        &self,
        message: MessageId,
        kind: &str,
        payload_json: &str,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        upsert_one_by_kind(&txn, message, kind, payload_json, now).await?;
        txn.commit().await?;
        Ok(())
    }

    /// Atomically upserts two `(message, kind, payload_json)` blocks inside ONE write transaction
    /// (for example updating an `#ops` incident card and its source message receipt together).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] if either write fails (rolling back both).
    pub async fn upsert_block_pair_by_kind(
        &self,
        first: (MessageId, &str, &str),
        second: (MessageId, &str, &str),
        now: Timestamp,
    ) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        upsert_one_by_kind(&txn, first.0, first.1, first.2, now).await?;
        upsert_one_by_kind(&txn, second.0, second.1, second.2, now).await?;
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

    /// Replaces the `payload_json` of the first block matching `(message, kind)`. Returns `true`
    /// when a row was updated.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn update_payload(
        &self,
        message: MessageId,
        kind: &str,
        payload_json: &str,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = message_block::Entity::find()
            .filter(message_block::Column::MessageId.eq(message.get()))
            .filter(message_block::Column::Kind.eq(kind))
            .order_by_asc(message_block::Column::Position)
            .one(&txn)
            .await?
        else {
            return Ok(false);
        };
        let id = row.id;
        message_block::Entity::update(message_block::ActiveModel {
            id: Set(id),
            payload_json: Set(payload_json.to_owned()),
            ..Default::default()
        })
        .exec(&txn)
        .await?;
        txn.commit().await?;
        Ok(true)
    }
}

async fn upsert_one_by_kind(
    conn: &impl ConnectionTrait,
    message: MessageId,
    kind: &str,
    payload_json: &str,
    now: Timestamp,
) -> Result<(), DbError> {
    if let Some(existing) = message_block::Entity::find()
        .filter(message_block::Column::MessageId.eq(message.get()))
        .filter(message_block::Column::Kind.eq(kind))
        .order_by_desc(message_block::Column::Position)
        .order_by_desc(message_block::Column::Id)
        .one(conn)
        .await?
    {
        let mut active = existing.into_active_model();
        active.payload_json = Set(payload_json.to_owned());
        active.update(conn).await?;
        return Ok(());
    }
    let last_pos: Option<i32> = message_block::Entity::find()
        .select_only()
        .column(message_block::Column::Position)
        .filter(message_block::Column::MessageId.eq(message.get()))
        .order_by_desc(message_block::Column::Position)
        .into_tuple()
        .one(conn)
        .await?;
    let position = last_pos.map_or(0, |pos| pos.saturating_add(1));
    message_block::Entity::insert(message_block::ActiveModel {
        message_id: Set(message.get()),
        position: Set(position),
        kind: Set(kind.to_owned()),
        payload_json: Set(payload_json.to_owned()),
        created_at: Set(millis(now)),
        ..Default::default()
    })
    .exec(conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use opensecond_core::message::{Author, NewMessage};

    use super::*;
    use crate::{Database, DatabaseUrl};

    #[tokio::test]
    async fn upsert_block_pair_updates_both_atomically_and_rolls_back_on_missing_message() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("blocks.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_800_000_000).unwrap();
        let room = db.rooms().create("OpsTest", now).await.unwrap().id;
        let m1 = db
            .messages()
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text: "incident".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap()
            .id;
        let m2 = db
            .messages()
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: "source".to_owned(),
                    reply_to: None,
                },
                Some(&opensecond_core::agents::AgentId::MAIN),
                0,
                None,
                now,
            )
            .await
            .unwrap()
            .id;
        let store = db.message_blocks();

        // Missing second message rolls back the first insert.
        let err = store
            .upsert_block_pair_by_kind(
                (m1, "incident_report", r#"{"status":"open"}"#),
                (
                    MessageId::new(999_999),
                    "ops_report_receipt",
                    r#"{"status":"open"}"#,
                ),
                now,
            )
            .await;
        assert!(err.is_err());
        assert!(store.of_messages(&[m1]).await.unwrap().is_empty());

        // Valid pair inserts both, then updates both in place.
        store
            .upsert_block_pair_by_kind(
                (m1, "incident_report", r#"{"status":"open"}"#),
                (m2, "ops_report_receipt", r#"{"status":"open"}"#),
                now,
            )
            .await
            .unwrap();
        store
            .upsert_block_pair_by_kind(
                (m1, "incident_report", r#"{"status":"resolved"}"#),
                (m2, "ops_report_receipt", r#"{"status":"resolved"}"#),
                now,
            )
            .await
            .unwrap();
        let loaded = store.of_messages(&[m1, m2]).await.unwrap();
        assert_eq!(loaded[&m1].len(), 1);
        assert_eq!(loaded[&m1][0].payload_json, r#"{"status":"resolved"}"#);
        assert_eq!(loaded[&m2].len(), 1);
        assert_eq!(loaded[&m2][0].payload_json, r#"{"status":"resolved"}"#);
    }
}
