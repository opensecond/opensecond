//! Messages scheduled for future delivery (`scheduled_messages`).

use jiff::Timestamp;
use opensecond_core::{MessageId, RoomId};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect,
};

use crate::DbError;
use crate::entity::scheduled_message;
use crate::time::{instant, millis};

/// A new message to schedule for future delivery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewScheduledMessage {
    /// Target room.
    pub room_id: RoomId,
    /// Message text to deliver.
    pub text: String,
    /// Serialized JSON array of attached files.
    pub files_json: String,
    /// Optional target message id this message replies to.
    pub reply_to: Option<MessageId>,
    /// Optional excerpt quoted from `reply_to`.
    pub reply_quote: Option<String>,
    /// Serialized JSON array of structured quotes.
    pub quotes_json: String,
    /// Scheduled delivery instant.
    pub deliver_at: Timestamp,
}

/// A persisted scheduled message row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredScheduledMessage {
    /// Primary key.
    pub id: i64,
    /// Target room.
    pub room_id: RoomId,
    /// Message text to deliver.
    pub text: String,
    /// Serialized JSON array of attached files.
    pub files_json: String,
    /// Optional target message id this message replies to.
    pub reply_to: Option<MessageId>,
    /// Optional excerpt quoted from `reply_to`.
    pub reply_quote: Option<String>,
    /// Serialized JSON array of structured quotes.
    pub quotes_json: String,
    /// Scheduled delivery instant.
    pub deliver_at: Timestamp,
    /// Lifecycle status (`"pending"`, `"delivering"`, `"delivered"`, `"cancelled"`).
    pub status: String,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
}

/// Reads, schedules, claims, completes, and cancels scheduled messages.
#[derive(Clone, Debug)]
pub struct ScheduledMessageStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl ScheduledMessageStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Inserts a new pending scheduled message created and updated at `now`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (including foreign-key violations when `room_id` does not exist), or
    /// [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn create(
        &self,
        new: NewScheduledMessage,
        now: Timestamp,
    ) -> Result<StoredScheduledMessage, DbError> {
        let now_ms = millis(now);
        let row = scheduled_message::ActiveModel {
            room_id: Set(new.room_id.get()),
            text: Set(new.text),
            files_json: Set(new.files_json),
            reply_to: Set(new.reply_to.map(MessageId::get)),
            reply_quote: Set(new.reply_quote),
            quotes_json: Set(new.quotes_json),
            deliver_at: Set(millis(new.deliver_at)),
            status: Set("pending".to_owned()),
            created_at: Set(now_ms),
            updated_at: Set(now_ms),
            ..Default::default()
        }
        .insert(&self.conn)
        .await?;
        from_row(row)
    }

    /// Loads a scheduled message by primary key, regardless of status.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn get(&self, id: i64) -> Result<Option<StoredScheduledMessage>, DbError> {
        scheduled_message::Entity::find_by_id(id)
            .one(&self.read_conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// Lists all pending scheduled messages for `room_id`, ordered by `deliver_at ASC, id ASC`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn list_pending_for_room(
        &self,
        room_id: RoomId,
    ) -> Result<Vec<StoredScheduledMessage>, DbError> {
        scheduled_message::Entity::find()
            .filter(scheduled_message::Column::RoomId.eq(room_id.get()))
            .filter(scheduled_message::Column::Status.eq("pending"))
            .order_by_asc(scheduled_message::Column::DeliverAt)
            .order_by_asc(scheduled_message::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Returns up to `limit` pending scheduled messages with `deliver_at <= now`, ordered by
    /// `deliver_at ASC, id ASC`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn due_before(
        &self,
        now: Timestamp,
        limit: u64,
    ) -> Result<Vec<StoredScheduledMessage>, DbError> {
        scheduled_message::Entity::find()
            .filter(scheduled_message::Column::Status.eq("pending"))
            .filter(scheduled_message::Column::DeliverAt.lte(millis(now)))
            .order_by_asc(scheduled_message::Column::DeliverAt)
            .order_by_asc(scheduled_message::Column::Id)
            .limit(limit)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Atomically transitions a message from `"pending"` to `"delivering"` so concurrent ticks
    /// cannot double-send it. Returns `true` iff exactly one row was updated.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn claim_due(&self, id: i64, now: Timestamp) -> Result<bool, DbError> {
        let updated = scheduled_message::Entity::update_many()
            .col_expr(scheduled_message::Column::Status, Expr::value("delivering"))
            .col_expr(
                scheduled_message::Column::UpdatedAt,
                Expr::value(millis(now)),
            )
            .filter(scheduled_message::Column::Id.eq(id))
            .filter(scheduled_message::Column::Status.eq("pending"))
            .exec(&self.conn)
            .await?;
        Ok(updated.rows_affected == 1)
    }

    /// Marks a `"pending"` or `"delivering"` scheduled message as `"delivered"`. Returns `true`
    /// iff exactly one row was updated.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn mark_delivered(&self, id: i64, now: Timestamp) -> Result<bool, DbError> {
        let updated = scheduled_message::Entity::update_many()
            .col_expr(scheduled_message::Column::Status, Expr::value("delivered"))
            .col_expr(
                scheduled_message::Column::UpdatedAt,
                Expr::value(millis(now)),
            )
            .filter(scheduled_message::Column::Id.eq(id))
            .filter(scheduled_message::Column::Status.is_in(["pending", "delivering"]))
            .exec(&self.conn)
            .await?;
        Ok(updated.rows_affected == 1)
    }

    /// Reverts a `"delivering"` scheduled message back to `"pending"` after a transient failure.
    /// Returns `true` iff exactly one row was updated.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn mark_pending(&self, id: i64, now: Timestamp) -> Result<bool, DbError> {
        let updated = scheduled_message::Entity::update_many()
            .col_expr(scheduled_message::Column::Status, Expr::value("pending"))
            .col_expr(
                scheduled_message::Column::UpdatedAt,
                Expr::value(millis(now)),
            )
            .filter(scheduled_message::Column::Id.eq(id))
            .filter(scheduled_message::Column::Status.eq("delivering"))
            .exec(&self.conn)
            .await?;
        Ok(updated.rows_affected == 1)
    }

    /// Transitions a `"pending"` scheduled message to `"cancelled"`. Returns `true` iff exactly
    /// one row was updated.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn cancel(&self, id: i64, now: Timestamp) -> Result<bool, DbError> {
        let updated = scheduled_message::Entity::update_many()
            .col_expr(scheduled_message::Column::Status, Expr::value("cancelled"))
            .col_expr(
                scheduled_message::Column::UpdatedAt,
                Expr::value(millis(now)),
            )
            .filter(scheduled_message::Column::Id.eq(id))
            .filter(scheduled_message::Column::Status.eq("pending"))
            .exec(&self.conn)
            .await?;
        Ok(updated.rows_affected == 1)
    }
}

fn from_row(row: scheduled_message::Model) -> Result<StoredScheduledMessage, DbError> {
    Ok(StoredScheduledMessage {
        id: row.id,
        room_id: RoomId::new(row.room_id),
        text: row.text,
        files_json: row.files_json,
        reply_to: row.reply_to.map(MessageId::new),
        reply_quote: row.reply_quote,
        quotes_json: row.quotes_json,
        deliver_at: instant(row.deliver_at)?,
        status: row.status,
        created_at: instant(row.created_at)?,
        updated_at: instant(row.updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use sea_orm::ConnectionTrait as _;

    use super::*;
    use crate::{Database, DatabaseUrl};

    fn sample(room_id: RoomId, text: &str, deliver_at: Timestamp) -> NewScheduledMessage {
        NewScheduledMessage {
            room_id,
            text: text.to_owned(),
            files_json: "[]".to_owned(),
            reply_to: None,
            reply_quote: None,
            quotes_json: "[]".to_owned(),
            deliver_at,
        }
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "single lifecycle test covering CRUD, due ordering, claim, revert, deliver, and cancel"
    )]
    async fn crud_due_claim_revert_deliver_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("scheduled.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        db.conn
            .execute_unprepared(
                "INSERT INTO rooms (id, name, created_at, space_id, visibility, kind) \
                 VALUES (2, 'Side', 1, 1, 'private', 'ongoing')",
            )
            .await
            .unwrap();

        let store = db.scheduled_messages();
        let base = Timestamp::from_millisecond(1_800_000_000_000).unwrap();
        let t1 = base + SignedDuration::from_secs(60);
        let t2 = base + SignedDuration::from_secs(120);
        let t3 = base + SignedDuration::from_secs(300);

        assert_eq!(store.get(999).await.unwrap(), None);

        let late = store
            .create(sample(RoomId::MAIN, "late", t2), base)
            .await
            .unwrap();
        let first = store
            .create(
                NewScheduledMessage {
                    files_json: r#"[{"name":"a.txt"}]"#.to_owned(),
                    reply_to: Some(MessageId::new(10)),
                    reply_quote: Some("quote".to_owned()),
                    quotes_json: r#"[{"messageId":10}]"#.to_owned(),
                    ..sample(RoomId::MAIN, "first", t1)
                },
                base,
            )
            .await
            .unwrap();
        let tie = store
            .create(sample(RoomId::MAIN, "tie", t1), base)
            .await
            .unwrap();
        let other_room = store
            .create(sample(RoomId::new(2), "other", t1), base)
            .await
            .unwrap();
        let future = store
            .create(sample(RoomId::MAIN, "future", t3), base)
            .await
            .unwrap();

        let loaded = store.get(first.id).await.unwrap().unwrap();
        assert_eq!(loaded, first);
        assert_eq!(loaded.status, "pending");
        assert_eq!(loaded.files_json, r#"[{"name":"a.txt"}]"#);
        assert_eq!(loaded.reply_to, Some(MessageId::new(10)));
        assert_eq!(loaded.reply_quote.as_deref(), Some("quote"));
        assert_eq!(loaded.quotes_json, r#"[{"messageId":10}]"#);

        // Room list ordered by (deliver_at ASC, id ASC).
        let pending_main: Vec<i64> = store
            .list_pending_for_room(RoomId::MAIN)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(pending_main, vec![first.id, tie.id, late.id, future.id]);

        // due_before filters by deliver_at <= now and respects limit.
        let due_two: Vec<i64> = store
            .due_before(t2, 2)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(due_two, vec![first.id, tie.id]);

        let due_all: Vec<i64> = store
            .due_before(t2, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(due_all, vec![first.id, tie.id, other_room.id, late.id]);

        // claim_due is atomic and idempotent.
        assert!(store.claim_due(first.id, t1).await.unwrap());
        assert!(!store.claim_due(first.id, t1).await.unwrap());
        assert_eq!(
            store.get(first.id).await.unwrap().unwrap().status,
            "delivering"
        );
        // Cannot cancel a row currently being delivered.
        assert!(!store.cancel(first.id, t1).await.unwrap());
        // Cannot appear in due_before or list_pending_for_room while delivering.
        assert!(
            store
                .list_pending_for_room(RoomId::MAIN)
                .await
                .unwrap()
                .iter()
                .all(|r| r.id != first.id)
        );

        // mark_pending reverts delivering -> pending on transient error.
        assert!(store.mark_pending(first.id, t1).await.unwrap());
        assert!(!store.mark_pending(first.id, t1).await.unwrap());
        assert_eq!(
            store.get(first.id).await.unwrap().unwrap().status,
            "pending"
        );

        // Re-claim and mark delivered.
        assert!(store.claim_due(first.id, t1).await.unwrap());
        assert!(store.mark_delivered(first.id, t1).await.unwrap());
        assert!(!store.mark_delivered(first.id, t1).await.unwrap());
        assert_eq!(
            store.get(first.id).await.unwrap().unwrap().status,
            "delivered"
        );

        // Cancel transitions pending -> cancelled only once.
        assert!(store.cancel(late.id, t2).await.unwrap());
        assert!(!store.cancel(late.id, t2).await.unwrap());
        assert!(!store.cancel(999, t2).await.unwrap());
        assert!(!store.claim_due(late.id, t2).await.unwrap());
        assert!(!store.mark_delivered(late.id, t2).await.unwrap());
        assert_eq!(
            store.get(late.id).await.unwrap().unwrap().status,
            "cancelled"
        );

        db.close().await.unwrap();
    }
}
