//! The tool traces under the assistant's answers (ADR 0038): kept per answer as the JSON
//! summary read with the chat and the JSON list of steps fetched when the trace is opened.

use std::collections::BTreeMap;

use opensecond_core::MessageId;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QuerySelect,
};

use crate::DbError;
use crate::entity::message_trace;

/// One answer's trace row as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredTrace {
    /// The answer.
    pub message: MessageId,
    /// Its `TraceSummary` serialized as JSON.
    pub summary: String,
    /// Its steps (`Vec<LiveStep>`) serialized as JSON.
    pub steps: String,
    /// Whether the turn exceeded the trace limits.
    pub cut: bool,
    /// The runner session id when the turn ran on a hut.
    pub session: Option<String>,
}

/// Writes and reads the answers' tool traces.
#[derive(Clone, Debug)]
pub struct MessageTraceStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl MessageTraceStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Keeps `trace` for `trace.message`, replacing any trace it had.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], also when the message does not exist.
    pub async fn set(&self, trace: StoredTrace) -> Result<(), DbError> {
        message_trace::Entity::insert(message_trace::ActiveModel {
            message_id: Set(trace.message.get()),
            summary: Set(trace.summary),
            steps: Set(trace.steps),
            cut: Set(trace.cut),
            session: Set(trace.session),
        })
        .on_conflict(
            OnConflict::column(message_trace::Column::MessageId)
                .update_columns([
                    message_trace::Column::Summary,
                    message_trace::Column::Steps,
                    message_trace::Column::Cut,
                    message_trace::Column::Session,
                ])
                .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(())
    }

    /// The whole trace for `message`, if it has one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn get(&self, message: MessageId) -> Result<Option<StoredTrace>, DbError> {
        Ok(message_trace::Entity::find_by_id(message.get())
            .one(&self.read_conn)
            .await?
            .map(|row| StoredTrace {
                message: MessageId::new(row.message_id),
                summary: row.summary,
                steps: row.steps,
                cut: row.cut,
                session: row.session,
            }))
    }

    /// Reads only `(session, summary)` for `message`, skipping the larger `steps` JSON blob.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn session_and_summary(
        &self,
        message: MessageId,
    ) -> Result<Option<(Option<String>, String)>, DbError> {
        let row: Option<(Option<String>, String)> = message_trace::Entity::find()
            .select_only()
            .column(message_trace::Column::Session)
            .column(message_trace::Column::Summary)
            .filter(message_trace::Column::MessageId.eq(message.get()))
            .into_tuple()
            .one(&self.read_conn)
            .await?;
        Ok(row)
    }

    /// The trace summary JSON of each of `messages` that has a trace.
    ///
    /// Reads only `message_id` and `summary`, leaving the larger `steps` JSON untouched until the
    /// trace is opened.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn summaries_of(
        &self,
        messages: &[MessageId],
    ) -> Result<BTreeMap<MessageId, String>, DbError> {
        if messages.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows: Vec<(i64, String)> = message_trace::Entity::find()
            .select_only()
            .column(message_trace::Column::MessageId)
            .column(message_trace::Column::Summary)
            .filter(message_trace::Column::MessageId.is_in(messages.iter().map(|id| id.get())))
            .into_tuple()
            .all(&self.read_conn)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(id, summary)| (MessageId::new(id), summary))
            .collect())
    }
}
