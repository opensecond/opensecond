//! The activity log.

use jiff::Timestamp;
use opensecond_core::LogLineId;
use opensecond_core::log::LogLine;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
};

use crate::DbError;
use crate::entity::{log_line, message};
use crate::time::{instant, millis};

/// The event turns the assistant was woken for, and how many it let pass quietly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WakeCounts {
    /// Event lines put in the chats.
    pub event_turns: u64,
    /// Turns answered with nothing for the owner (`NO_REPLY`).
    pub quiet_turns: u64,
}

/// Writes and reads the activity log.
#[derive(Clone, Debug)]
pub struct LogStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl LogStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Writes `text` as done at `at`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn add(&self, text: impl Into<String>, at: Timestamp) -> Result<LogLine, DbError> {
        let row = log_line::ActiveModel {
            at: Set(millis(at)),
            text: Set(text.into()),
            ..Default::default()
        }
        .insert(&self.conn)
        .await?;
        from_row(row)
    }

    /// The newest `limit` lines, newest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn recent(&self, limit: u64) -> Result<Vec<LogLine>, DbError> {
        log_line::Entity::find()
            .order_by_desc(log_line::Column::Id)
            .limit(limit)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// The event turns put in the chats at or after `since`, and how many activity lines say a
    /// turn was answered with `quiet_line` (the assistant's `NO_REPLY`).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn wake_counts_since(
        &self,
        since: Timestamp,
        quiet_line: &str,
    ) -> Result<WakeCounts, DbError> {
        let since_ms = millis(since);
        let event_turns = message::Entity::find()
            .filter(message::Column::Author.eq(message::Author::Event))
            .filter(message::Column::CreatedAt.gte(since_ms))
            .count(&self.read_conn)
            .await?;
        let quiet_turns = log_line::Entity::find()
            .filter(log_line::Column::Text.eq(quiet_line))
            .filter(log_line::Column::At.gte(since_ms))
            .count(&self.read_conn)
            .await?;
        Ok(WakeCounts {
            event_turns,
            quiet_turns,
        })
    }
}

fn from_row(row: log_line::Model) -> Result<LogLine, DbError> {
    Ok(LogLine {
        id: LogLineId::new(row.id),
        at: instant(row.at)?,
        text: row.text,
    })
}
