//! The tasks the assistant proposes with its answers, kept per answer as the JSON the chat
//! shows, each with an id of its own so the person can start or dismiss it.

use std::collections::BTreeMap;

use opensecond_core::MessageId;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
};

use crate::DbError;
use crate::entity::message_proposal;

/// One kept proposal: its id, the answer it came with, and its JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredProposal {
    /// Its id.
    pub id: i64,
    /// The answer it came with.
    pub message: MessageId,
    /// What it proposes and where it is, as JSON.
    pub body: String,
}

impl From<message_proposal::Model> for StoredProposal {
    fn from(row: message_proposal::Model) -> Self {
        Self {
            id: row.id,
            message: MessageId::new(row.message_id),
            body: row.body,
        }
    }
}

/// Writes and reads the proposals.
#[derive(Clone, Debug)]
pub struct MessageProposalStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl MessageProposalStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Keeps `body` (JSON) as a new proposal on `message`; its id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], also when the message does not exist.
    pub async fn add(&self, message: MessageId, body: String) -> Result<i64, DbError> {
        let made = message_proposal::Entity::insert(message_proposal::ActiveModel {
            message_id: Set(message.get()),
            body: Set(body),
            ..Default::default()
        })
        .exec(&self.conn)
        .await?;
        Ok(made.last_insert_id)
    }

    /// The proposal `id`, if there is one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn get(&self, id: i64) -> Result<Option<StoredProposal>, DbError> {
        Ok(message_proposal::Entity::find_by_id(id)
            .one(&self.read_conn)
            .await?
            .map(StoredProposal::from))
    }

    /// Writes `body` in place of proposal `id`'s; whether there was one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set(&self, id: i64, body: String) -> Result<bool, DbError> {
        let changed = message_proposal::Entity::update_many()
            .col_expr(
                message_proposal::Column::Body,
                sea_orm::sea_query::Expr::value(body),
            )
            .filter(message_proposal::Column::Id.eq(id))
            .exec(&self.conn)
            .await?;
        Ok(changed.rows_affected > 0)
    }

    /// The proposals of each of these messages that has some, in the order they were made.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn of_messages(
        &self,
        messages: &[MessageId],
    ) -> Result<BTreeMap<MessageId, Vec<StoredProposal>>, DbError> {
        let mut found: BTreeMap<MessageId, Vec<StoredProposal>> = BTreeMap::new();
        if messages.is_empty() {
            return Ok(found);
        }
        let rows = message_proposal::Entity::find()
            .filter(message_proposal::Column::MessageId.is_in(messages.iter().map(|id| id.get())))
            .order_by_asc(message_proposal::Column::Id)
            .all(&self.read_conn)
            .await?;
        for row in rows {
            let kept = StoredProposal::from(row);
            found.entry(kept.message).or_default().push(kept);
        }
        Ok(found)
    }
}
