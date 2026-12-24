//! Dedicated sidecar SQLite database for recall embedding vectors (`vecs.db`).
//!
//! Using a separate pooled connection (instead of `ATTACH DATABASE`) avoids per-connection attach
//! pitfalls across pooled SQLite handles, prevents cross-database lock contention with hot chat
//! writes, keeps embedding writes from advancing `opensecond.db`'s `PRAGMA data_version`, allows
//! independent cache/mmap sizing and `VACUUM`, and preserves `:memory:` test isolation.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use opensecond_core::memory::recall::{
    VectorEncoding, VectorScope, Vectors, decode_vector_to_f32, reencode_vector_blob,
};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::sea_query::{OnConflict, Query};
use sea_orm::sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};
use sea_orm::{
    ColumnTrait, ConnectOptions, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
};
use sea_orm_migration::MigratorTrait;
use tokio::sync::OnceCell;

use crate::entity::{doc_vector, sidecar_vector};
use crate::migration::VecsMigrator;
use crate::{DatabaseUrl, DbError, RETRY_OPEN_AFTER, Timing, begin_write, is_busy, migrate};

/// Sidecar file name for the default `opensecond.db` database.
pub const VECS_FILE: &str = "vecs.db";

/// Connections in the sidecar vector pool.
const VECS_MAX_CONNECTIONS: u32 = 4;

/// Rows per batch statement when inserting or updating blobs (2 params/row -> <= 800 params).
const WRITE_CHUNK: usize = 400;

/// Rows fetched per keyset page when streaming vectors out of SQLite.
const READ_PAGE: u64 = 4_096;

/// Rows copied and committed per batch during legacy `main.vecs` migration.
const MIGRATION_PAGE: u64 = 2_000;

/// Returns the sidecar vector database path for `main_path`.
///
/// For `opensecond.db`, this returns sibling `vecs.db`. For other database file names (such as
/// multi-database test directories holding `old.db` and `copy.db`), this returns
/// `<stem>.vecs.db` so distinct databases in the same directory never collide.
#[must_use]
pub fn vecs_path_for(main_path: &Path) -> PathBuf {
    let parent = match main_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let file_name = main_path.file_name().and_then(|name| name.to_str());
    match file_name {
        None | Some("opensecond.db") => parent.join(VECS_FILE),
        Some(_) => {
            let stem = main_path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("opensecond");
            parent.join(format!("{stem}.{VECS_FILE}"))
        }
    }
}

/// Summary of an idempotent migration from legacy `main.vecs` into sidecar `vecs.db`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VecMigrationReport {
    /// Legacy rows found in `main.vecs` when migration started.
    pub legacy_rows: u64,
    /// Rows newly inserted into sidecar `vecs.db` during this run.
    pub copied_rows: u64,
    /// Legacy ids verified present in sidecar `vecs.db` before clearing `main.vecs`.
    pub verified_rows: u64,
    /// Legacy rows deleted from `main.vecs` after parity verification passed.
    pub cleared_legacy_rows: u64,
}

/// Dedicated pooled SQLite handle for the externalized `vecs` sidecar database.
#[derive(Clone, Debug)]
pub struct VecDatabase {
    conn: DatabaseConnection,
    path: Option<PathBuf>,
}

impl VecDatabase {
    /// Opens (creating if missing) an on-disk vector sidecar database at `path` with WAL mode,
    /// `secure_delete`, expanded page cache/mmap, and its covering `idx_vecs_id` index.
    ///
    /// # Errors
    ///
    /// [`DbError::Connect`] or [`DbError::Migrate`].
    pub async fn open(path: &Path) -> Result<Self, DbError> {
        let url = DatabaseUrl::from_path(path)
            .map_err(|error| DbError::Connect(DbErr::Custom(error.to_string())))?;
        let timing = Timing::SERVER;
        let deadline = tokio::time::Instant::now() + timing.startup;
        let conn = loop {
            match sea_orm::Database::connect(sidecar_options(&url, timing)).await {
                Err(error) if is_busy(&error) && tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(RETRY_OPEN_AFTER).await;
                }
                result => break result.map_err(DbError::Connect)?,
            }
        };
        migrate::<VecsMigrator>(&conn, deadline)
            .await
            .map_err(DbError::Migrate)?;
        Ok(Self {
            conn,
            path: Some(path.to_path_buf()),
        })
    }

    /// Opens an isolated in-memory vector sidecar database for `:memory:` tests.
    ///
    /// # Errors
    ///
    /// [`DbError::Connect`] or [`DbError::Migrate`].
    pub async fn in_memory() -> Result<Self, DbError> {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options
            .max_connections(1)
            .min_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .sqlx_logging(false)
            .map_sqlx_sqlite_opts(|sqlite| sqlite.foreign_keys(true));
        let conn = sea_orm::Database::connect(options)
            .await
            .map_err(DbError::Connect)?;
        VecsMigrator::up(&conn, None)
            .await
            .map_err(DbError::Migrate)?;
        Ok(Self { conn, path: None })
    }

    /// The sidecar file path, or `None` for an in-memory sidecar.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Returns the number of stored vectors (using the `idx_vecs_id` covering index).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn count(&self) -> Result<u64, DbError> {
        Ok(doc_vector::Entity::find().count(&self.conn).await?)
    }

    /// Returns all stored piece ids (using the `idx_vecs_id` covering index).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn vector_ids(&self) -> Result<HashSet<i64>, DbError> {
        Ok(doc_vector::Entity::find()
            .select_only()
            .column(doc_vector::Column::Id)
            .into_tuple::<i64>()
            .all(&self.conn)
            .await?
            .into_iter()
            .collect())
    }

    /// Upserts pre-encoded `(id, blob)` rows inside one immediate write transaction (unscoped).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn upsert_blobs(&self, rows: &[(i64, Vec<u8>)]) -> Result<(), DbError> {
        let scoped: Vec<(i64, VectorScope, Vec<u8>)> = rows
            .iter()
            .map(|(id, blob)| (*id, VectorScope::default(), blob.clone()))
            .collect();
        self.upsert_scoped_blobs(&scoped).await
    }

    /// Upserts pre-encoded `(id, scope, blob)` rows carrying `(space_id, room_id)` ownership tags.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn upsert_scoped_blobs(
        &self,
        rows: &[(i64, VectorScope, Vec<u8>)],
    ) -> Result<(), DbError> {
        if rows.is_empty() {
            return Ok(());
        }
        let txn = begin_write(&self.conn).await?;
        for chunk in rows.chunks(200) {
            let mut query = Query::insert();
            query.into_table(sidecar_vector::Entity).columns([
                sidecar_vector::Column::Id,
                sidecar_vector::Column::V,
                sidecar_vector::Column::SpaceId,
                sidecar_vector::Column::RoomId,
            ]);
            for (id, scope, blob) in chunk {
                query.values_panic([
                    (*id).into(),
                    blob.clone().into(),
                    scope.space.map(SpaceId::get).into(),
                    scope.room.map(RoomId::get).into(),
                ]);
            }
            query.on_conflict(
                OnConflict::column(sidecar_vector::Column::Id)
                    .update_columns([
                        sidecar_vector::Column::V,
                        sidecar_vector::Column::SpaceId,
                        sidecar_vector::Column::RoomId,
                    ])
                    .to_owned(),
            );
            txn.execute(&query).await?;
        }
        txn.commit().await?;
        Ok(())
    }

    /// Inserts pre-encoded `(id, blob)` rows, skipping any ids already present.
    ///
    /// Returns the number of rows newly inserted.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn insert_missing_blobs(&self, rows: &[(i64, Vec<u8>)]) -> Result<u64, DbError> {
        if rows.is_empty() {
            return Ok(0);
        }
        let txn = begin_write(&self.conn).await?;
        let mut inserted = 0_u64;
        for chunk in rows.chunks(WRITE_CHUNK) {
            let mut query = Query::insert();
            query
                .into_table(doc_vector::Entity)
                .columns([doc_vector::Column::Id, doc_vector::Column::V]);
            for (id, blob) in chunk {
                query.values_panic([(*id).into(), blob.clone().into()]);
            }
            query.on_conflict(
                OnConflict::column(doc_vector::Column::Id)
                    .do_nothing()
                    .to_owned(),
            );
            inserted += txn.execute(&query).await?.rows_affected();
        }
        txn.commit().await?;
        Ok(inserted)
    }

    /// Deletes the given piece ids from the sidecar database; returns how many rows were removed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_ids(&self, ids: &[i64]) -> Result<u64, DbError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let txn = begin_write(&self.conn).await?;
        let mut removed = 0_u64;
        for chunk in ids.chunks(WRITE_CHUNK) {
            removed += doc_vector::Entity::delete_many()
                .filter(doc_vector::Column::Id.is_in(chunk.iter().copied()))
                .exec(&txn)
                .await?
                .rows_affected;
        }
        txn.commit().await?;
        Ok(removed)
    }

    /// Deletes every vector from the sidecar database.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_all(&self) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        doc_vector::Entity::delete_many().exec(&txn).await?;
        txn.commit().await?;
        Ok(())
    }

    /// Loads every vector decoded to `f32`, ordered by ascending id, using keyset pagination.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn load_all_f32(&self) -> Result<Vec<(i64, Vec<f32>)>, DbError> {
        load_all_f32_from_conn(&self.conn).await
    }

    /// Streams every stored vector directly into a flat quantized [`Vectors`] block together
    /// with `(space_id, room_id)` ownership tags for pre-top-k filtering.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn load_vectors_block(&self) -> Result<Vectors, DbError> {
        load_scoped_vectors_block_from_conn(&self.conn).await
    }

    /// Reclaims freed pages inside the sidecar vector database.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn vacuum(&self) -> Result<(), DbError> {
        self.conn.execute_unprepared("VACUUM").await?;
        Ok(())
    }

    /// Closes all pooled connections cleanly.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn close(self) -> Result<(), DbError> {
        Ok(self.conn.close().await?)
    }
}

#[derive(Clone, Debug)]
enum VecsLocation {
    OnDisk(PathBuf),
    InMemory,
}

/// Lazily opened, cheaply cloneable handle to the sidecar [`VecDatabase`].
#[derive(Clone, Debug)]
pub(crate) struct VecsHandle {
    location: VecsLocation,
    cell: Arc<OnceCell<VecDatabase>>,
}

impl VecsHandle {
    pub(crate) fn new_on_disk(path: PathBuf) -> Self {
        Self {
            location: VecsLocation::OnDisk(path),
            cell: Arc::new(OnceCell::new()),
        }
    }

    pub(crate) fn from_open(db: VecDatabase) -> Self {
        let location = match db.path() {
            Some(path) => VecsLocation::OnDisk(path.to_path_buf()),
            None => VecsLocation::InMemory,
        };
        let cell = Arc::new(OnceCell::from(db));
        Self { location, cell }
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        match &self.location {
            VecsLocation::OnDisk(path) => Some(path.as_path()),
            VecsLocation::InMemory => None,
        }
    }

    pub(crate) fn exists_or_initialized(&self) -> bool {
        self.cell.initialized()
            || matches!(&self.location, VecsLocation::OnDisk(path) if path.is_file())
    }

    pub(crate) async fn get_or_open(&self) -> Result<&VecDatabase, DbError> {
        self.cell
            .get_or_try_init(|| async {
                match &self.location {
                    VecsLocation::OnDisk(path) => VecDatabase::open(path).await,
                    VecsLocation::InMemory => VecDatabase::in_memory().await,
                }
            })
            .await
    }

    pub(crate) async fn close_if_open(&self) -> Result<(), DbError> {
        if let Some(db) = self.cell.get() {
            db.conn.clone().close().await?;
        }
        Ok(())
    }
}

fn sidecar_options(url: &DatabaseUrl, timing: Timing) -> ConnectOptions {
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(VECS_MAX_CONNECTIONS)
        .sqlx_logging(true)
        .sqlx_logging_level(log::LevelFilter::Debug)
        .sqlx_slow_statements_logging_settings(log::LevelFilter::Warn, Duration::from_secs(1))
        .map_sqlx_sqlite_opts(move |sqlite| {
            sqlite
                .create_if_missing(true)
                .foreign_keys(false)
                // Set 8 KiB pages before WAL creation so 1,540-byte F16 blobs pack ~5 per page
                // with minimal intra-page slack instead of 2 per 4 KiB page.
                .pragma("page_size", "8192")
                .journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Normal)
                .pragma("secure_delete", "on")
                .pragma("cache_size", "-32768")
                .pragma("temp_store", "memory")
                .pragma("mmap_size", "536870912")
                .busy_timeout(timing.busy)
        });
    options
}

pub(crate) async fn has_legacy_vecs(main_conn: &DatabaseConnection) -> Result<bool, DbError> {
    Ok(doc_vector::Entity::find()
        .select_only()
        .column(doc_vector::Column::Id)
        .limit(1)
        .into_tuple::<i64>()
        .one(main_conn)
        .await?
        .is_some())
}

pub(crate) async fn load_all_f32_from_conn(
    conn: &DatabaseConnection,
) -> Result<Vec<(i64, Vec<f32>)>, DbError> {
    let total = usize::try_from(doc_vector::Entity::find().count(conn).await?).unwrap_or(0);
    let mut out = Vec::with_capacity(total);
    let mut last_id = i64::MIN;
    let mut first = true;
    loop {
        let mut query = doc_vector::Entity::find()
            .order_by_asc(doc_vector::Column::Id)
            .limit(READ_PAGE);
        if !first {
            query = query.filter(doc_vector::Column::Id.gt(last_id));
        }
        let rows = query.all(conn).await?;
        if rows.is_empty() {
            break;
        }
        first = false;
        for row in rows {
            last_id = row.id;
            let vec = decode_vector_to_f32(&row.v).map_err(|error| DbError::CorruptValue {
                column: "vecs.v",
                value: format!("id {}: {error}", row.id),
            })?;
            out.push((row.id, vec));
        }
    }
    Ok(out)
}

pub(crate) async fn load_scoped_vectors_block_from_conn(
    conn: &DatabaseConnection,
) -> Result<Vectors, DbError> {
    let total = usize::try_from(sidecar_vector::Entity::find().count(conn).await?).unwrap_or(0);
    let mut block = Vectors::default();
    let mut preallocated = false;
    let mut last_id = i64::MIN;
    let mut first = true;
    loop {
        let mut query = sidecar_vector::Entity::find()
            .order_by_asc(sidecar_vector::Column::Id)
            .limit(READ_PAGE);
        if !first {
            query = query.filter(sidecar_vector::Column::Id.gt(last_id));
        }
        let rows = query.all(conn).await?;
        if rows.is_empty() {
            break;
        }
        first = false;
        for row in rows {
            last_id = row.id;
            if !preallocated && total > 0 {
                let first_dim =
                    match opensecond_core::memory::recall::detect_vector_encoding(&row.v) {
                        Ok(VectorEncoding::Int8) => row.v.len().saturating_sub(8),
                        Ok(VectorEncoding::F16) => row.v.len().saturating_sub(4) / 2,
                        Ok(VectorEncoding::F32) => row.v.len() / 4,
                        Err(error) => {
                            return Err(DbError::CorruptValue {
                                column: "vecs.v",
                                value: format!("id {}: {error}", row.id),
                            });
                        }
                    };
                if first_dim > 0 {
                    block = Vectors::with_capacity(total, first_dim);
                    preallocated = true;
                }
            }
            let scope = VectorScope {
                space: row.space_id.map(SpaceId::new),
                room: row.room_id.map(RoomId::new),
            };
            block
                .push_scoped_blob(row.id, scope, &row.v)
                .map_err(|error| DbError::CorruptValue {
                    column: "vecs.v",
                    value: format!("id {}: {error}", row.id),
                })?;
        }
    }
    Ok(block)
}

pub(crate) async fn load_vectors_block_from_conn(
    conn: &DatabaseConnection,
) -> Result<Vectors, DbError> {
    let total = usize::try_from(doc_vector::Entity::find().count(conn).await?).unwrap_or(0);
    let mut block = Vectors::default();
    let mut preallocated = false;
    let mut last_id = i64::MIN;
    let mut first = true;
    loop {
        let mut query = doc_vector::Entity::find()
            .order_by_asc(doc_vector::Column::Id)
            .limit(READ_PAGE);
        if !first {
            query = query.filter(doc_vector::Column::Id.gt(last_id));
        }
        let rows = query.all(conn).await?;
        if rows.is_empty() {
            break;
        }
        first = false;
        for row in rows {
            last_id = row.id;
            if !preallocated && total > 0 {
                let first_dim =
                    match opensecond_core::memory::recall::detect_vector_encoding(&row.v) {
                        Ok(VectorEncoding::Int8) => row.v.len().saturating_sub(8),
                        Ok(VectorEncoding::F16) => row.v.len().saturating_sub(4) / 2,
                        Ok(VectorEncoding::F32) => row.v.len() / 4,
                        Err(error) => {
                            return Err(DbError::CorruptValue {
                                column: "vecs.v",
                                value: format!("id {}: {error}", row.id),
                            });
                        }
                    };
                if first_dim > 0 {
                    block = Vectors::with_capacity(total, first_dim);
                    preallocated = true;
                }
            }
            block
                .push_encoded_blob(row.id, &row.v)
                .map_err(|error| DbError::CorruptValue {
                    column: "vecs.v",
                    value: format!("id {}: {error}", row.id),
                })?;
        }
    }
    Ok(block)
}

/// Copies and re-encodes every row in legacy `main.vecs` into `vecs_db`, verifies exact count and
/// id parity, and only then empties `main.vecs` (preserving its schema and triggers).
///
/// Safe to resume and re-run after any interruption: rows are copied with `ON CONFLICT DO NOTHING`
/// and `main.vecs` is never cleared unless every legacy id is confirmed present in `vecs_db` and
/// the legacy row count has not changed before deletion.
///
/// # Errors
///
/// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::CopyMismatch`].
pub async fn migrate_legacy_vecs(
    main_conn: &DatabaseConnection,
    vecs_db: &VecDatabase,
    encoding: VectorEncoding,
) -> Result<VecMigrationReport, DbError> {
    let legacy_rows = doc_vector::Entity::find().count(main_conn).await?;
    if legacy_rows == 0 {
        return Ok(VecMigrationReport::default());
    }

    let mut legacy_ids = HashSet::with_capacity(usize::try_from(legacy_rows).unwrap_or(0));
    let mut copied_rows = 0_u64;
    let mut last_id = i64::MIN;
    let mut first = true;
    loop {
        let mut query = doc_vector::Entity::find()
            .order_by_asc(doc_vector::Column::Id)
            .limit(MIGRATION_PAGE);
        if !first {
            query = query.filter(doc_vector::Column::Id.gt(last_id));
        }
        let rows = query.all(main_conn).await?;
        if rows.is_empty() {
            break;
        }
        first = false;
        let mut encoded = Vec::with_capacity(rows.len());
        for row in rows {
            last_id = row.id;
            legacy_ids.insert(row.id);
            let blob =
                reencode_vector_blob(&row.v, encoding).map_err(|error| DbError::CorruptValue {
                    column: "vecs.v",
                    value: format!("id {}: {error}", row.id),
                })?;
            encoded.push((row.id, blob));
        }
        copied_rows += vecs_db.insert_missing_blobs(&encoded).await?;
    }

    let cleared_legacy_rows = verify_and_clear_legacy_vecs(main_conn, vecs_db, &legacy_ids).await?;
    Ok(VecMigrationReport {
        legacy_rows,
        copied_rows,
        verified_rows: legacy_ids.len() as u64,
        cleared_legacy_rows,
    })
}

/// Verifies that every id in `expected_ids` exists in `vecs_db` and that `vecs_db` holds at least
/// as many rows as `expected_ids`, then clears `main.vecs` inside an immediate transaction only
/// if its row count still matches `expected_ids.len()`.
///
/// # Errors
///
/// [`DbError::Query`] or [`DbError::CopyMismatch`] (leaving `main.vecs` untouched).
pub async fn verify_and_clear_legacy_vecs<S: std::hash::BuildHasher + Sync>(
    main_conn: &DatabaseConnection,
    vecs_db: &VecDatabase,
    expected_ids: &HashSet<i64, S>,
) -> Result<u64, DbError> {
    let sidecar_ids = vecs_db.vector_ids().await?;
    let expected = expected_ids.len() as u64;
    let missing = expected_ids
        .iter()
        .filter(|id| !sidecar_ids.contains(id))
        .count() as u64;
    if missing > 0 || (sidecar_ids.len() as u64) < expected {
        return Err(DbError::CopyMismatch {
            table: "vecs",
            expected,
            found: expected.saturating_sub(missing),
        });
    }

    let txn = begin_write(main_conn).await?;
    let current_legacy = doc_vector::Entity::find().count(&txn).await?;
    if current_legacy != expected {
        return Err(DbError::CopyMismatch {
            table: "vecs",
            expected,
            found: current_legacy,
        });
    }
    let cleared = doc_vector::Entity::delete_many()
        .exec(&txn)
        .await?
        .rows_affected;
    txn.commit().await?;
    Ok(cleared)
}

#[cfg(test)]
mod tests {
    use sea_orm::Statement;

    use super::*;

    #[tokio::test]
    async fn sidecar_connections_apply_expected_pragmas() {
        let dir = tempfile::tempdir().unwrap();
        let db = VecDatabase::open(&dir.path().join(VECS_FILE))
            .await
            .unwrap();
        for (pragma, expected) in [
            ("page_size", "8192"),
            ("journal_mode", "wal"),
            ("synchronous", "1"),
            ("foreign_keys", "0"),
            ("busy_timeout", "5000"),
            ("secure_delete", "1"),
            ("cache_size", "-32768"),
            ("temp_store", "2"),
        ] {
            let row = db
                .conn
                .query_one_raw(Statement::from_string(
                    db.conn.get_database_backend(),
                    format!("PRAGMA {pragma}"),
                ))
                .await
                .unwrap()
                .unwrap();
            let value = row
                .try_get_by_index::<String>(0)
                .or_else(|_| row.try_get_by_index::<i64>(0).map(|n| n.to_string()))
                .unwrap();
            assert_eq!(value, expected, "{pragma}");
        }
        db.close().await.unwrap();
    }
}
