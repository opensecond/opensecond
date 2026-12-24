//! The one-tap answers the assistant offers with an answer, kept per answer as the JSON the chat
//! shows. They are short-lived: the person's next message in the room drops the room's.

use std::collections::BTreeMap;

use opensecond_core::{MessageId, RoomId};
use sea_orm::sea_query::{OnConflict, Query};
use sea_orm::{ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::DbError;
use crate::entity::{message, message_suggested_reply};

/// Writes, reads and drops the one-tap answers.
#[derive(Clone, Debug)]
pub struct SuggestedReplyStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl SuggestedReplyStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Keeps `body` (JSON) as `message`'s one-tap answers, in place of any it had.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], also when the message does not exist.
    pub async fn set(&self, message: MessageId, body: String) -> Result<(), DbError> {
        message_suggested_reply::Entity::insert(message_suggested_reply::ActiveModel {
            message_id: Set(message.get()),
            body: Set(body),
        })
        .on_conflict(
            OnConflict::column(message_suggested_reply::Column::MessageId)
                .update_column(message_suggested_reply::Column::Body)
                .to_owned(),
        )
        .exec(&self.conn)
        .await?;
        Ok(())
    }

    /// The one-tap answers (JSON) of each of these messages that has some.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn of_messages(
        &self,
        messages: &[MessageId],
    ) -> Result<BTreeMap<MessageId, String>, DbError> {
        if messages.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows = message_suggested_reply::Entity::find()
            .filter(
                message_suggested_reply::Column::MessageId
                    .is_in(messages.iter().map(|id| id.get())),
            )
            .all(&self.read_conn)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| (MessageId::new(row.message_id), row.body))
            .collect())
    }

    /// Drops the one-tap answers of every message in `room`; how many answers had some.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn clear_room(&self, room: RoomId) -> Result<u64, DbError> {
        let dropped = message_suggested_reply::Entity::delete_many()
            .filter(
                message_suggested_reply::Column::MessageId.in_subquery(
                    Query::select()
                        .column(message::Column::Id)
                        .from(message::Entity)
                        .and_where(message::Column::RoomId.eq(room.get()))
                        .to_owned(),
                ),
            )
            .exec(&self.conn)
            .await?;
        Ok(dropped.rows_affected)
    }
}
