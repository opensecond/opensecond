//! Monotonic delta-sync change log (`sync_changes`) and retention metadata (`sync_metadata`).

use jiff::Timestamp;
use opensecond_core::sync::{
    RetentionPolicy, SERVER_SCHEMA_EPOCH, SyncChangeMeta, SyncCursor, SyncEntityKind, SyncOp,
    plan_retention_prune,
};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    DbBackend, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Statement,
};

use crate::entity::{sync_change, sync_metadata};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// Input row passed to [`SyncChangeStore::record_in_tx`] inside a domain mutation transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSyncChange {
    /// Entity family being mutated.
    pub entity_kind: SyncEntityKind,
    /// Stable entity identifier string within `entity_kind`.
    pub entity_id: String,
    /// Owning room id, when room-scoped.
    pub room_id: Option<RoomId>,
    /// Owning Space id, when Space-scoped.
    pub space_id: Option<SpaceId>,
    /// Operation (`upsert` or `delete`).
    pub op: SyncOp,
    /// Optional lightweight JSON payload hint.
    pub payload_json: Option<String>,
    /// Commit timestamp.
    pub created_at: Timestamp,
}

impl NewSyncChange {
    /// Builds a change record with no lightweight JSON payload hint.
    #[must_use]
    pub fn new(
        entity_kind: SyncEntityKind,
        entity_id: impl Into<String>,
        room_id: Option<RoomId>,
        space_id: Option<SpaceId>,
        op: SyncOp,
        created_at: Timestamp,
    ) -> Self {
        Self {
            entity_kind,
            entity_id: entity_id.into(),
            room_id,
            space_id,
            op,
            payload_json: None,
            created_at,
        }
    }

    /// Attaches a lightweight JSON payload hint.
    #[must_use]
    pub fn with_payload_json(mut self, payload_json: impl Into<String>) -> Self {
        self.payload_json = Some(payload_json.into());
        self
    }
}

/// Persisted change log row read back from `sync_changes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredSyncChange {
    /// Strictly monotonic change sequence number.
    pub seq: u64,
    /// Entity family.
    pub entity_kind: SyncEntityKind,
    /// Stable entity identifier string.
    pub entity_id: String,
    /// Owning room id, when room-scoped.
    pub room_id: Option<RoomId>,
    /// Owning Space id, when Space-scoped.
    pub space_id: Option<SpaceId>,
    /// Operation (`upsert` or `delete`).
    pub op: SyncOp,
    /// Optional lightweight JSON payload hint.
    pub payload_json: Option<String>,
    /// Commit timestamp.
    pub created_at: Timestamp,
}

impl StoredSyncChange {
    /// Converts this stored row into pure [`SyncChangeMeta`] for scope/filter evaluation.
    #[must_use]
    pub fn meta(&self) -> SyncChangeMeta {
        SyncChangeMeta {
            seq: SyncCursor::new(self.seq),
            entity_kind: self.entity_kind,
            entity_id: self.entity_id.clone(),
            room_id: self.room_id,
            space_id: self.space_id,
            op: self.op,
            created_at: self.created_at,
        }
    }
}

/// Singleton retention metadata row from `sync_metadata`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncMetadata {
    /// Highest pruned `sync_changes.seq`.
    pub min_retained_seq: u64,
    /// Server sync schema epoch string.
    pub schema_epoch: String,
    /// Timestamp of the last metadata update.
    pub updated_at: Timestamp,
}

/// Result of running [`SyncChangeStore::prune`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PruneOutcome {
    /// Number of rows deleted from `sync_changes`.
    pub deleted_rows: u64,
    /// Resulting monotonic `sync_metadata.min_retained_seq`.
    pub min_retained_seq: u64,
}

/// Reads, appends, and prunes the server's monotonic `sync_changes` log.
#[derive(Clone, Debug)]
pub struct SyncChangeStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl SyncChangeStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Appends one change row inside the caller's active SQLite write transaction and returns its
    /// assigned monotonic `seq`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] if inserting into `sync_changes` fails.
    pub async fn record_in_tx<C: ConnectionTrait>(
        conn: &C,
        change: &NewSyncChange,
    ) -> Result<u64, DbError> {
        let inserted = sync_change::ActiveModel {
            entity_kind: Set(change.entity_kind.as_str().to_owned()),
            entity_id: Set(change.entity_id.clone()),
            room_id: Set(change.room_id.map(RoomId::get)),
            space_id: Set(change.space_id.map(SpaceId::get)),
            op: Set(change.op.as_str().to_owned()),
            payload_json: Set(change.payload_json.clone()),
            created_at: Set(millis(change.created_at)),
            ..Default::default()
        }
        .insert(conn)
        .await?;
        Ok(u64::try_from(inserted.seq.max(0)).unwrap_or(0))
    }

    /// Records a standalone change in its own `BEGIN IMMEDIATE` transaction.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] if the write fails.
    pub async fn record(&self, change: &NewSyncChange) -> Result<u64, DbError> {
        let txn = begin_write(&self.conn).await?;
        let seq = Self::record_in_tx(&txn, change).await?;
        txn.commit().await?;
        Ok(seq)
    }

    /// Fetches up to `limit` change rows strictly after `since`, ordered by `seq ASC`.
    /// Pass `requested_limit + 1` when pairing with `slice_change_page`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn query_since(
        &self,
        since: u64,
        limit: usize,
    ) -> Result<Vec<StoredSyncChange>, DbError> {
        let since_i64 = i64::try_from(since).unwrap_or(i64::MAX);
        let limit_u64 = u64::try_from(limit.max(1)).unwrap_or(u64::MAX);
        sync_change::Entity::find()
            .filter(sync_change::Column::Seq.gt(since_i64))
            .order_by_asc(sync_change::Column::Seq)
            .limit(limit_u64)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Fetches up to `limit` change rows scoped to `room` strictly after `since`, ordered by
    /// `seq ASC`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn query_since_for_room(
        &self,
        room: RoomId,
        since: u64,
        limit: usize,
    ) -> Result<Vec<StoredSyncChange>, DbError> {
        let since_i64 = i64::try_from(since).unwrap_or(i64::MAX);
        let limit_u64 = u64::try_from(limit.max(1)).unwrap_or(u64::MAX);
        sync_change::Entity::find()
            .filter(sync_change::Column::RoomId.eq(room.get()))
            .filter(sync_change::Column::Seq.gt(since_i64))
            .order_by_asc(sync_change::Column::Seq)
            .limit(limit_u64)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Returns the monotonic head sequence number across `sync_changes`, `sync_metadata`, and
    /// `sqlite_sequence` so `head_seq` never regresses even after full pruning.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn head_seq(&self) -> Result<u64, DbError> {
        let max_change = sync_change::Entity::find()
            .select_only()
            .column_as(sync_change::Column::Seq.max(), "max_seq")
            .into_tuple::<Option<i64>>()
            .one(&self.read_conn)
            .await?
            .flatten()
            .and_then(|v| u64::try_from(v.max(0)).ok())
            .unwrap_or(0);
        let min_retained = self.min_retained_seq().await?;
        let sqlite_seq = self
            .read_conn
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT seq FROM sqlite_sequence WHERE name = 'sync_changes'",
            ))
            .await?
            .and_then(|row| row.try_get_by_index::<Option<i64>>(0).ok().flatten())
            .and_then(|v| u64::try_from(v.max(0)).ok())
            .unwrap_or(0);
        Ok(max_change.max(min_retained).max(sqlite_seq))
    }

    /// Returns the singleton `sync_metadata` row (falling back to defaults if absent).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn metadata(&self) -> Result<SyncMetadata, DbError> {
        match sync_metadata::Entity::find_by_id(1)
            .one(&self.read_conn)
            .await?
        {
            Some(row) => Ok(SyncMetadata {
                min_retained_seq: u64::try_from(row.min_retained_seq.max(0)).unwrap_or(0),
                schema_epoch: row.schema_epoch,
                updated_at: instant(row.updated_at)?,
            }),
            None => Ok(SyncMetadata {
                min_retained_seq: 0,
                schema_epoch: SERVER_SCHEMA_EPOCH.to_owned(),
                updated_at: Timestamp::UNIX_EPOCH,
            }),
        }
    }

    /// Returns `sync_metadata.min_retained_seq`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn min_retained_seq(&self) -> Result<u64, DbError> {
        let value = sync_metadata::Entity::find_by_id(1)
            .select_only()
            .column(sync_metadata::Column::MinRetainedSeq)
            .into_tuple::<i64>()
            .one(&self.read_conn)
            .await?
            .unwrap_or(0);
        Ok(u64::try_from(value.max(0)).unwrap_or(0))
    }

    /// Returns the latest `seq` recorded for `(entity_kind, entity_id)`, if any.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn latest_seq_for_entity(
        &self,
        entity_kind: SyncEntityKind,
        entity_id: &str,
    ) -> Result<Option<u64>, DbError> {
        let seq = sync_change::Entity::find()
            .select_only()
            .column(sync_change::Column::Seq)
            .filter(sync_change::Column::EntityKind.eq(entity_kind.as_str()))
            .filter(sync_change::Column::EntityId.eq(entity_id))
            .order_by_desc(sync_change::Column::Seq)
            .into_tuple::<i64>()
            .one(&self.read_conn)
            .await?;
        Ok(seq.and_then(|v| u64::try_from(v.max(0)).ok()))
    }

    /// Prunes rows exceeding `policy.max_rows` or older than `policy.max_age_ms` at `now`,
    /// advancing `sync_metadata.min_retained_seq` monotonically inside one write transaction.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn prune(
        &self,
        now: Timestamp,
        policy: RetentionPolicy,
    ) -> Result<PruneOutcome, DbError> {
        let txn = begin_write(&self.conn).await?;
        let current_min = sync_metadata::Entity::find_by_id(1)
            .select_only()
            .column(sync_metadata::Column::MinRetainedSeq)
            .into_tuple::<i64>()
            .one(&txn)
            .await?
            .map_or(0, |v| u64::try_from(v.max(0)).unwrap_or(0));

        let total_rows = sync_change::Entity::find().count(&txn).await?;
        let row_cap_cutoff = if total_rows > policy.max_rows {
            let excess = total_rows.saturating_sub(policy.max_rows);
            let offset = excess.saturating_sub(1);
            sync_change::Entity::find()
                .select_only()
                .column(sync_change::Column::Seq)
                .order_by_asc(sync_change::Column::Seq)
                .offset(offset)
                .into_tuple::<i64>()
                .one(&txn)
                .await?
                .and_then(|v| u64::try_from(v.max(0)).ok())
        } else {
            None
        };

        let age_threshold_ms = millis(now).saturating_sub(policy.max_age_ms);
        let age_cutoff = sync_change::Entity::find()
            .select_only()
            .column_as(sync_change::Column::Seq.max(), "max_old_seq")
            .filter(sync_change::Column::CreatedAt.lt(age_threshold_ms))
            .into_tuple::<Option<i64>>()
            .one(&txn)
            .await?
            .flatten()
            .and_then(|v| u64::try_from(v.max(0)).ok());

        let plan = plan_retention_prune(current_min, row_cap_cutoff, age_cutoff);
        let deleted_rows = if let Some(through) = plan.prune_through_seq {
            let through_i64 = i64::try_from(through).unwrap_or(i64::MAX);
            sync_change::Entity::delete_many()
                .filter(sync_change::Column::Seq.lte(through_i64))
                .exec(&txn)
                .await?
                .rows_affected
        } else {
            0
        };

        if plan.next_min_retained_seq > current_min {
            let next_i64 = i64::try_from(plan.next_min_retained_seq).unwrap_or(i64::MAX);
            let updated = sync_metadata::Entity::update_many()
                .col_expr(sync_metadata::Column::MinRetainedSeq, Expr::value(next_i64))
                .col_expr(sync_metadata::Column::UpdatedAt, Expr::value(millis(now)))
                .filter(sync_metadata::Column::Id.eq(1))
                .exec(&txn)
                .await?;
            if updated.rows_affected == 0 {
                sync_metadata::ActiveModel {
                    id: Set(1),
                    min_retained_seq: Set(next_i64),
                    schema_epoch: Set(SERVER_SCHEMA_EPOCH.to_owned()),
                    updated_at: Set(millis(now)),
                }
                .insert(&txn)
                .await?;
            }
        }
        txn.commit().await?;
        Ok(PruneOutcome {
            deleted_rows,
            min_retained_seq: plan.next_min_retained_seq,
        })
    }
}

fn from_row(row: sync_change::Model) -> Result<StoredSyncChange, DbError> {
    let entity_kind = SyncEntityKind::parse(&row.entity_kind).ok_or(DbError::CorruptValue {
        column: "sync_changes.entity_kind",
        value: row.entity_kind,
    })?;
    let op = SyncOp::parse(&row.op).ok_or(DbError::CorruptValue {
        column: "sync_changes.op",
        value: row.op,
    })?;
    Ok(StoredSyncChange {
        seq: u64::try_from(row.seq.max(0)).unwrap_or(0),
        entity_kind,
        entity_id: row.entity_id,
        room_id: row.room_id.map(RoomId::new),
        space_id: row.space_id.map(SpaceId::new),
        op,
        payload_json: row.payload_json,
        created_at: instant(row.created_at)?,
    })
}

/// Convenience helper returning `room.space_id` for a room inside `conn`.
pub(crate) async fn room_space_in_tx<C: ConnectionTrait>(
    conn: &C,
    room: RoomId,
) -> Result<Option<SpaceId>, DbError> {
    let space_id = crate::entity::room::Entity::find_by_id(room.get())
        .select_only()
        .column(crate::entity::room::Column::SpaceId)
        .into_tuple::<i64>()
        .one(conn)
        .await?;
    Ok(space_id.map(SpaceId::new))
}

#[cfg(test)]
mod tests {
    use opensecond_core::message::{Author, NewMessage};

    use super::*;
    use crate::{Database, DatabaseUrl};

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies transaction rollback atomicity, retention pruning, and monotonic floor updates"
    )]
    async fn rollback_rolls_back_sync_changes_and_prune_advances_floor_monotonically() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("sync.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let store = db.sync_changes();
        let base = Timestamp::from_second(1_800_000_000).unwrap();

        // Rolled-back transaction leaves zero change rows behind.
        {
            let txn = begin_write(&store.conn).await.unwrap();
            let seq = SyncChangeStore::record_in_tx(
                &txn,
                &NewSyncChange::new(
                    SyncEntityKind::Room,
                    "999",
                    Some(RoomId::new(999)),
                    Some(SpaceId::PERSONAL),
                    SyncOp::Upsert,
                    base,
                ),
            )
            .await
            .unwrap();
            assert!(seq > 0);
            txn.rollback().await.unwrap();
        }
        assert_eq!(store.query_since(0, 10).await.unwrap(), []);

        // Record 5 rows; prune with max_rows = 2 -> deletes first 3, head_seq stays >= last seq.
        let mut seqs = Vec::new();
        for i in 0..5_i64 {
            let s = store
                .record(&NewSyncChange::new(
                    SyncEntityKind::Space,
                    format!("{i}"),
                    None,
                    Some(SpaceId::PERSONAL),
                    SyncOp::Upsert,
                    Timestamp::from_second(base.as_second() + i).unwrap(),
                ))
                .await
                .unwrap();
            seqs.push(s);
        }
        let outcome = store
            .prune(
                Timestamp::from_second(base.as_second() + 10).unwrap(),
                RetentionPolicy {
                    max_rows: 2,
                    max_age_ms: 14 * 24 * 60 * 60 * 1_000,
                },
            )
            .await
            .unwrap();
        assert_eq!(outcome.deleted_rows, 3);
        assert_eq!(outcome.min_retained_seq, seqs[2]);
        assert!(store.head_seq().await.unwrap() >= seqs[4]);

        // Age-based prune removes remaining old rows while head_seq still does not regress.
        let aged = store
            .prune(
                Timestamp::from_second(base.as_second() + 15 * 24 * 60 * 60).unwrap(),
                RetentionPolicy {
                    max_rows: 50_000,
                    max_age_ms: 14 * 24 * 60 * 60 * 1_000,
                },
            )
            .await
            .unwrap();
        assert_eq!(aged.deleted_rows, 2);
        assert_eq!(aged.min_retained_seq, seqs[4]);
        assert_eq!(store.head_seq().await.unwrap(), seqs[4]);

        // Message client_id deduplicates idempotently inside the same write transaction.
        let (first, created_first) = db
            .messages()
            .append_with_files_quotes_and_client_id(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "hello once".to_owned(),
                    reply_to: None,
                },
                &[],
                &[],
                Some("cid-1"),
                base,
            )
            .await
            .unwrap();
        assert!(created_first);
        let (second, created_second) = db
            .messages()
            .append_with_files_quotes_and_client_id(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "hello retry".to_owned(),
                    reply_to: None,
                },
                &[],
                &[],
                Some("cid-1"),
                base,
            )
            .await
            .unwrap();
        assert!(!created_second);
        assert_eq!(first.id, second.id);
        assert_eq!(first.client_id.as_deref(), Some("cid-1"));
        assert!(
            store
                .latest_seq_for_entity(SyncEntityKind::Message, &first.id.get().to_string())
                .await
                .unwrap()
                .is_some()
        );
    }
}
