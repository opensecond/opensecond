//! The Lab's core store (developer mode).
//!
//! What the Lab owns in the core database is `lab_labels`, the owner's verdict on a receipt,
//! plus read counts over core `message` and `log_line` rows. Reads against any plugin's
//! namespaced `plugin_<id>_*` tables happen in the server adapter through
//! [`LabStore::plugin_store`].

use std::collections::BTreeMap;

use jiff::Timestamp;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect,
};

use crate::DbError;
use crate::entity::{lab_label, log_line, message};
use crate::plugins::{PluginStore, PluginStoreError};
use crate::time::{instant, millis};

/// The most labels read back at once.
pub const MAX_LAB_LABELS: u64 = 5_000;

/// One label: the owner's verdict on a receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabLabel {
    /// The receipt labeled.
    pub receipt_id: String,
    /// The verdict, as its wire name.
    pub verdict: String,
    /// A short note, if any.
    pub note: Option<String>,
    /// When it was labeled.
    pub at: Timestamp,
}

/// The event turns the assistant was woken for, and how many it let pass quietly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WakeCounts {
    /// Event lines put in the chats.
    pub event_turns: u64,
    /// Turns answered with nothing for the owner (`NO_REPLY`).
    pub quiet_turns: u64,
}

/// Keeps the Lab's labels, reads core wake counts, and exposes scoped plugin stores.
#[derive(Clone, Debug)]
pub struct LabStore {
    conn: DatabaseConnection,
}

impl LabStore {
    pub(crate) const fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Namespace-isolated SQL and settings store bound to `plugin_id`'s `plugin_<id>_*` tables.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError::InvalidPluginId`] when `plugin_id` violates `[a-z0-9][a-z0-9_-]*`.
    pub fn plugin_store(&self, plugin_id: &str) -> Result<PluginStore, PluginStoreError> {
        PluginStore::new(self.conn.clone(), plugin_id)
    }

    /// Keeps `verdict` (and `note`) for `receipt_id`, replacing any label it had.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn put_label(
        &self,
        receipt_id: &str,
        verdict: &str,
        note: Option<&str>,
        now: Timestamp,
    ) -> Result<LabLabel, DbError> {
        lab_label::Entity::insert(lab_label::ActiveModel {
            receipt_id: Set(receipt_id.to_owned()),
            verdict: Set(verdict.to_owned()),
            note: Set(note.map(str::to_owned)),
            labeled_at: Set(millis(now)),
        })
        .on_conflict(
            OnConflict::column(lab_label::Column::ReceiptId)
                .update_columns([
                    lab_label::Column::Verdict,
                    lab_label::Column::Note,
                    lab_label::Column::LabeledAt,
                ])
                .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(LabLabel {
            receipt_id: receipt_id.to_owned(),
            verdict: verdict.to_owned(),
            note: note.map(str::to_owned),
            at: instant(millis(now))?,
        })
    }

    /// The labels, newest first, at most `limit` (capped at [`MAX_LAB_LABELS`]).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn labels(&self, limit: u64) -> Result<Vec<LabLabel>, DbError> {
        lab_label::Entity::find()
            .order_by_desc(lab_label::Column::LabeledAt)
            .order_by_asc(lab_label::Column::ReceiptId)
            .limit(limit.min(MAX_LAB_LABELS))
            .all(&self.conn)
            .await?
            .into_iter()
            .map(|row| {
                Ok(LabLabel {
                    receipt_id: row.receipt_id,
                    verdict: row.verdict,
                    note: row.note,
                    at: instant(row.labeled_at)?,
                })
            })
            .collect()
    }

    /// Every label, by receipt (at most [`MAX_LAB_LABELS`], the newest).
    ///
    /// # Errors
    ///
    /// As [`Self::labels`].
    pub async fn label_map(&self) -> Result<BTreeMap<String, LabLabel>, DbError> {
        Ok(self
            .labels(MAX_LAB_LABELS)
            .await?
            .into_iter()
            .map(|label| (label.receipt_id.clone(), label))
            .collect())
    }

    /// The event turns put in the chats since `since`, and how many activity lines say a turn
    /// was answered with `quiet_line` (the assistant's `NO_REPLY`).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn wake_counts(
        &self,
        since: Timestamp,
        quiet_line: &str,
    ) -> Result<WakeCounts, DbError> {
        let event_turns = message::Entity::find()
            .filter(message::Column::Author.eq(message::Author::Event))
            .filter(message::Column::CreatedAt.gte(millis(since)))
            .count(&self.conn)
            .await?;
        let quiet_turns = log_line::Entity::find()
            .filter(log_line::Column::Text.eq(quiet_line))
            .filter(log_line::Column::At.gte(millis(since)))
            .count(&self.conn)
            .await?;
        Ok(WakeCounts {
            event_turns,
            quiet_turns,
        })
    }
}
