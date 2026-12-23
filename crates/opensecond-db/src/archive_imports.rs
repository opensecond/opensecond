//! Cold archive export for `import_rows` and `import_files`.
//!
//! Copies `import_rows` and `import_files` (tables and secondary indexes) into a standalone SQLite
//! database with owner-only (`0600`) permissions on Unix, verifies SQLite integrity, schema
//! indexes, exact row counts, and deterministic streaming SHA-256 digests across source and
//! archive before optionally dropping the source tables and running `VACUUM`.

use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sea_orm::sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};
use sea_orm::{ConnectOptions, ConnectionTrait, DatabaseConnection, DbErr, Statement};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::{DatabaseUrl, DbError, begin_write};

/// Rows read per keyset-paginated batch while computing deterministic digests.
const DIGEST_BATCH: i64 = 2_000;

/// How long the source connection waits on concurrent writers.
const SOURCE_BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the staging archive connection waits on locks.
const ARCHIVE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Canonical schema for `import_rows` when archiving a source DB that already dropped it.
const CANONICAL_IMPORT_ROWS_DDL: &str = "\
CREATE TABLE IF NOT EXISTS \"import_rows\" (
    \"source\" varchar NOT NULL,
    \"tbl\" varchar NOT NULL,
    \"ordinal\" bigint NOT NULL,
    \"rowid\" bigint NOT NULL,
    \"key\" text,
    \"row\" text NOT NULL,
    PRIMARY KEY (\"source\", \"tbl\", \"ordinal\")
)";

/// Canonical unique rowid index for `import_rows`.
const CANONICAL_IMPORT_ROWS_ROWID_INDEX: &str = "\
CREATE UNIQUE INDEX IF NOT EXISTS \"import_rows_rowid\" \
ON \"import_rows\" (\"source\", \"tbl\", \"rowid\")";

/// Canonical key index for `import_rows`.
const CANONICAL_IMPORT_ROWS_KEY_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"import_rows_key\" \
ON \"import_rows\" (\"source\", \"tbl\", \"key\")";

/// Canonical schema for `import_files` when archiving a source DB that already dropped it.
const CANONICAL_IMPORT_FILES_DDL: &str = "\
CREATE TABLE IF NOT EXISTS \"import_files\" (
    \"tree\" varchar NOT NULL,
    \"path\" text NOT NULL,
    \"bytes\" bigint NOT NULL,
    \"sha256\" varchar NOT NULL,
    PRIMARY KEY (\"tree\", \"path\")
)";

/// Options controlling [`archive_imports`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveImportsOptions {
    /// Path to the source OpenSecond SQLite database.
    pub db_path: PathBuf,
    /// Destination path for the standalone cold archive SQLite database.
    pub out_path: PathBuf,
    /// Drop `import_rows` and `import_files` from the source database only after verification.
    pub drop_after_verify: bool,
    /// Run `VACUUM` on the source database after dropping (requires `drop_after_verify`).
    pub vacuum: bool,
    /// Replace an existing file at `out_path` atomically after verification succeeds.
    pub force: bool,
}

/// Concise JSON-serializable summary emitted by [`archive_imports`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ArchiveImportsSummary {
    /// Destination path of the verified cold archive database.
    pub archive_path: String,
    /// Exact number of `import_rows` rows verified in both source and archive.
    pub import_rows: u64,
    /// Exact number of `import_files` rows verified in both source and archive.
    pub import_files: u64,
    /// Combined deterministic SHA-256 hex digest covering rows, files, and counts.
    pub sha256: String,
    /// Always `true` on success: integrity, indexes, row counts, and SHA-256 matched.
    pub verified: bool,
    /// Whether `import_rows` or `import_files` were dropped from the source database.
    pub dropped: bool,
    /// Source database file size in bytes before archiving.
    pub before_bytes: u64,
    /// Source database file size in bytes after archiving (and optional drop/vacuum).
    pub after_bytes: u64,
}

/// Why [`archive_imports`] refused or failed to complete.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ArchiveImportsError {
    /// The source database file does not exist or is not a regular file.
    #[error("source database not found at {}", .0.display())]
    MissingSource(PathBuf),
    /// The archive destination resolves to the same path as the source database.
    #[error("archive destination {} must differ from the source database", .0.display())]
    SamePath(PathBuf),
    /// The archive destination already exists and `force` was not enabled.
    #[error("archive destination {} already exists (pass --force to replace)", .0.display())]
    OutputExists(PathBuf),
    /// `vacuum` was requested without `drop_after_verify`.
    #[error("--vacuum requires --drop-after-verify")]
    VacuumRequiresDrop,
    /// Source and archive row counts or SHA-256 digests did not match.
    #[error("archive verification failed: {detail}")]
    VerificationMismatch {
        /// Human-readable description of the mismatch.
        detail: String,
    },
    /// SQLite integrity check failed on the staged archive database.
    #[error("archive SQLite integrity check failed: {0}")]
    IntegrityCheck(String),
    /// Source database failed `PRAGMA foreign_key_check` after drop.
    #[error("source database reported {0} foreign key violation(s) after drop")]
    ForeignKeyCheck(usize),
    /// The provided archive path has no usable file name or cannot be encoded.
    #[error("invalid archive path {}", .0.display())]
    InvalidPath(PathBuf),
    /// Filesystem I/O failed while preparing or publishing the archive.
    #[error("archive filesystem error")]
    Io(#[from] std::io::Error),
    /// A SQLite or database operation failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TableDigests {
    import_rows: u64,
    import_files: u64,
    import_rows_sha256: String,
    import_files_sha256: String,
    combined_sha256: String,
}

#[derive(Debug, Default)]
struct SourceImportSchema {
    has_import_rows: bool,
    has_import_files: bool,
    table_ddls: Vec<String>,
    indexes: Vec<(String, String)>,
}

struct StagingGuard {
    path: PathBuf,
    active: bool,
}

impl StagingGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    fn defuse(&mut self) {
        self.active = false;
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        remove_sqlite_with_sidecars(&self.path);
    }
}

/// Exports `import_rows` and `import_files` from `options.db_path` to a standalone cold SQLite
/// archive at `options.out_path`, verifies integrity, indexes, row counts, and deterministic
/// SHA-256 checksums, and optionally drops those tables (and runs `VACUUM`) only after
/// verification passes.
///
/// # Errors
///
/// Returns [`ArchiveImportsError`] when inputs are invalid, the destination exists without
/// `force`, verification detects any mismatch or corruption, or SQLite/filesystem operations fail.
pub async fn archive_imports(
    options: &ArchiveImportsOptions,
) -> Result<ArchiveImportsSummary, ArchiveImportsError> {
    if options.vacuum && !options.drop_after_verify {
        return Err(ArchiveImportsError::VacuumRequiresDrop);
    }
    if !options.db_path.is_file() {
        return Err(ArchiveImportsError::MissingSource(options.db_path.clone()));
    }

    let abs_db = std::fs::canonicalize(&options.db_path)?;
    let (staging_parent, resolved_out) = resolve_output_path(&options.out_path)?;
    if resolved_out == abs_db {
        return Err(ArchiveImportsError::SamePath(options.out_path.clone()));
    }
    if std::fs::symlink_metadata(&options.out_path).is_ok() && !options.force {
        return Err(ArchiveImportsError::OutputExists(options.out_path.clone()));
    }

    let before_bytes = std::fs::metadata(&abs_db)?.len();
    let src_conn = connect_source(&abs_db, !options.drop_after_verify).await?;
    let initial_data_version = read_data_version(&src_conn).await?;
    let schema = read_source_import_schema(&src_conn).await?;

    let staging_path = create_staging_file(&staging_parent, &options.out_path)?;
    let mut staging_guard = StagingGuard::new(staging_path.clone());

    let arc_conn = connect_archive(&staging_path).await?;
    let arc_digest = match build_and_verify_archive(&arc_conn, &src_conn, &abs_db, &schema).await {
        Ok(digest) => digest,
        Err(error) => {
            drop(arc_conn.close().await);
            drop(src_conn.close().await);
            return Err(error);
        }
    };

    arc_conn.close().await.map_err(DbError::Query)?;
    remove_sqlite_sidecars(&staging_path);
    set_owner_only_permissions(&staging_path)?;
    File::open(&staging_path)?.sync_all()?;

    publish_archive(&staging_path, &options.out_path, options.force)?;
    staging_guard.defuse();
    set_owner_only_permissions(&options.out_path)?;

    let dropped = if options.drop_after_verify {
        drop_verified_source_tables(
            &src_conn,
            &schema,
            initial_data_version,
            &arc_digest,
            options.vacuum,
        )
        .await?
    } else {
        false
    };

    src_conn.close().await.map_err(DbError::Query)?;
    let after_bytes = std::fs::metadata(&abs_db)?.len();

    Ok(ArchiveImportsSummary {
        archive_path: options.out_path.display().to_string(),
        import_rows: arc_digest.import_rows,
        import_files: arc_digest.import_files,
        sha256: arc_digest.combined_sha256,
        verified: true,
        dropped,
        before_bytes,
        after_bytes,
    })
}

async fn build_and_verify_archive(
    arc_conn: &DatabaseConnection,
    src_conn: &DatabaseConnection,
    abs_db: &Path,
    schema: &SourceImportSchema,
) -> Result<TableDigests, ArchiveImportsError> {
    create_archive_tables(arc_conn, schema).await?;

    if schema.has_import_rows || schema.has_import_files {
        let attach_uri = format!("file:{}?mode=ro", uri_path(abs_db));
        arc_conn
            .execute_raw(Statement::from_sql_and_values(
                arc_conn.get_database_backend(),
                "ATTACH DATABASE ? AS src",
                [attach_uri.into()],
            ))
            .await
            .map_err(DbError::Query)?;

        let copy_res = copy_import_tables(arc_conn, schema).await;
        let detach_res = arc_conn
            .execute_unprepared("DETACH DATABASE src")
            .await
            .map_err(DbError::Query);
        copy_res?;
        detach_res?;
    }

    let expected_indexes = create_archive_indexes(arc_conn, schema).await?;
    check_archive_integrity(arc_conn).await?;
    verify_archive_indexes(arc_conn, &expected_indexes).await?;

    let src_digest =
        compute_tables_digest(src_conn, schema.has_import_rows, schema.has_import_files).await?;
    let arc_digest = compute_tables_digest(arc_conn, true, true).await?;
    verify_digests(&src_digest, &arc_digest)?;
    Ok(arc_digest)
}

async fn create_archive_tables(
    arc_conn: &DatabaseConnection,
    schema: &SourceImportSchema,
) -> Result<(), ArchiveImportsError> {
    for ddl in &schema.table_ddls {
        arc_conn
            .execute_unprepared(ddl)
            .await
            .map_err(DbError::Query)?;
    }
    if !schema.has_import_rows {
        arc_conn
            .execute_unprepared(CANONICAL_IMPORT_ROWS_DDL)
            .await
            .map_err(DbError::Query)?;
    }
    if !schema.has_import_files {
        arc_conn
            .execute_unprepared(CANONICAL_IMPORT_FILES_DDL)
            .await
            .map_err(DbError::Query)?;
    }
    Ok(())
}

async fn copy_import_tables(
    arc_conn: &DatabaseConnection,
    schema: &SourceImportSchema,
) -> Result<(), ArchiveImportsError> {
    let txn = begin_write(arc_conn).await.map_err(DbError::Query)?;
    if schema.has_import_rows {
        txn.execute_unprepared(
            "INSERT INTO main.import_rows (source, tbl, ordinal, rowid, key, row) \
             SELECT source, tbl, ordinal, rowid, key, row \
             FROM src.import_rows \
             ORDER BY source ASC, tbl ASC, ordinal ASC",
        )
        .await
        .map_err(DbError::Query)?;
    }
    if schema.has_import_files {
        txn.execute_unprepared(
            "INSERT INTO main.import_files (tree, path, bytes, sha256) \
             SELECT tree, path, bytes, sha256 \
             FROM src.import_files \
             ORDER BY tree ASC, path ASC",
        )
        .await
        .map_err(DbError::Query)?;
    }
    txn.commit().await.map_err(DbError::Query)?;
    Ok(())
}

async fn create_archive_indexes(
    arc_conn: &DatabaseConnection,
    schema: &SourceImportSchema,
) -> Result<Vec<String>, ArchiveImportsError> {
    let mut expected_indexes = Vec::new();
    for (name, ddl) in &schema.indexes {
        arc_conn
            .execute_unprepared(ddl)
            .await
            .map_err(DbError::Query)?;
        expected_indexes.push(name.clone());
    }
    if !schema.has_import_rows {
        arc_conn
            .execute_unprepared(CANONICAL_IMPORT_ROWS_ROWID_INDEX)
            .await
            .map_err(DbError::Query)?;
        arc_conn
            .execute_unprepared(CANONICAL_IMPORT_ROWS_KEY_INDEX)
            .await
            .map_err(DbError::Query)?;
        expected_indexes.push("import_rows_rowid".to_owned());
        expected_indexes.push("import_rows_key".to_owned());
    }
    Ok(expected_indexes)
}

async fn check_archive_integrity(conn: &DatabaseConnection) -> Result<(), ArchiveImportsError> {
    let rows = conn
        .query_all_raw(Statement::from_string(
            conn.get_database_backend(),
            "PRAGMA integrity_check;",
        ))
        .await
        .map_err(DbError::Query)?;
    if rows.is_empty() {
        return Err(ArchiveImportsError::IntegrityCheck(
            "PRAGMA integrity_check returned no rows".to_owned(),
        ));
    }
    let mut problems = Vec::new();
    for row in rows {
        let line: String = row.try_get_by_index(0).map_err(DbError::Query)?;
        if !line.eq_ignore_ascii_case("ok") {
            problems.push(line);
        }
    }
    if !problems.is_empty() {
        return Err(ArchiveImportsError::IntegrityCheck(problems.join("; ")));
    }
    Ok(())
}

async fn verify_archive_indexes(
    arc_conn: &DatabaseConnection,
    expected_indexes: &[String],
) -> Result<(), ArchiveImportsError> {
    let rows = arc_conn
        .query_all_raw(Statement::from_string(
            arc_conn.get_database_backend(),
            "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name IN ('import_rows', 'import_files')",
        ))
        .await
        .map_err(DbError::Query)?;
    let mut present = Vec::with_capacity(rows.len());
    for row in rows {
        let name: String = row.try_get_by_index(0).map_err(DbError::Query)?;
        present.push(name);
    }
    for expected in expected_indexes {
        if !present.iter().any(|name| name == expected) {
            return Err(ArchiveImportsError::VerificationMismatch {
                detail: format!("archive is missing expected index {expected}"),
            });
        }
    }
    Ok(())
}

async fn drop_verified_source_tables(
    src_conn: &DatabaseConnection,
    schema: &SourceImportSchema,
    initial_data_version: i64,
    arc_digest: &TableDigests,
    vacuum: bool,
) -> Result<bool, ArchiveImportsError> {
    let mut dropped = false;
    if schema.has_import_rows || schema.has_import_files {
        let txn = begin_write(src_conn).await.map_err(DbError::Query)?;
        let current_data_version = read_data_version(&txn).await?;
        if current_data_version != initial_data_version {
            let latest_digest =
                compute_tables_digest(&txn, schema.has_import_rows, schema.has_import_files)
                    .await?;
            verify_digests(&latest_digest, arc_digest)?;
        }
        txn.execute_unprepared("DROP TABLE IF EXISTS import_rows")
            .await
            .map_err(DbError::Query)?;
        txn.execute_unprepared("DROP TABLE IF EXISTS import_files")
            .await
            .map_err(DbError::Query)?;
        txn.commit().await.map_err(DbError::Query)?;
        dropped = true;
    }

    let fk_rows = src_conn
        .query_all_raw(Statement::from_string(
            src_conn.get_database_backend(),
            "PRAGMA foreign_key_check;",
        ))
        .await
        .map_err(DbError::Query)?;
    if !fk_rows.is_empty() {
        return Err(ArchiveImportsError::ForeignKeyCheck(fk_rows.len()));
    }

    if vacuum {
        src_conn
            .execute_unprepared("VACUUM;")
            .await
            .map_err(DbError::Query)?;
        src_conn
            .execute_unprepared("PRAGMA wal_checkpoint(TRUNCATE);")
            .await
            .map_err(DbError::Query)?;
    } else if dropped {
        src_conn
            .execute_unprepared("PRAGMA wal_checkpoint(TRUNCATE);")
            .await
            .map_err(DbError::Query)?;
    }

    Ok(dropped)
}

async fn read_data_version(conn: &impl ConnectionTrait) -> Result<i64, ArchiveImportsError> {
    let row = conn
        .query_one_raw(Statement::from_string(
            conn.get_database_backend(),
            "PRAGMA data_version;",
        ))
        .await
        .map_err(DbError::Query)?
        .ok_or_else(|| {
            ArchiveImportsError::Db(DbError::Query(DbErr::Custom(
                "PRAGMA data_version returned no row".to_owned(),
            )))
        })?;
    Ok(row.try_get_by_index(0).map_err(DbError::Query)?)
}

async fn read_source_import_schema(
    src_conn: &DatabaseConnection,
) -> Result<SourceImportSchema, ArchiveImportsError> {
    let rows = src_conn
        .query_all_raw(Statement::from_string(
            src_conn.get_database_backend(),
            "SELECT type, name, tbl_name, sql \
             FROM sqlite_master \
             WHERE tbl_name IN ('import_rows', 'import_files') \
               AND type IN ('table', 'index') \
               AND sql IS NOT NULL \
             ORDER BY CASE type WHEN 'table' THEN 0 ELSE 1 END, name ASC",
        ))
        .await
        .map_err(DbError::Query)?;

    let mut schema = SourceImportSchema::default();
    for row in rows {
        let obj_type: String = row.try_get_by_index(0).map_err(DbError::Query)?;
        let name: String = row.try_get_by_index(1).map_err(DbError::Query)?;
        let tbl_name: String = row.try_get_by_index(2).map_err(DbError::Query)?;
        let sql: String = row.try_get_by_index(3).map_err(DbError::Query)?;
        if obj_type == "table" {
            if tbl_name == "import_rows" {
                schema.has_import_rows = true;
            } else if tbl_name == "import_files" {
                schema.has_import_files = true;
            }
            schema.table_ddls.push(sql);
        } else if obj_type == "index" {
            schema.indexes.push((name, sql));
        }
    }
    Ok(schema)
}

async fn compute_tables_digest(
    conn: &impl ConnectionTrait,
    has_import_rows: bool,
    has_import_files: bool,
) -> Result<TableDigests, ArchiveImportsError> {
    let mut combined_hasher = Sha256::new();
    let (import_rows_count, import_rows_sha256) = if has_import_rows {
        digest_import_rows(conn, &mut combined_hasher).await?
    } else {
        (0_u64, hex_lower(&Sha256::new().finalize()))
    };
    let (import_files_count, import_files_sha256) = if has_import_files {
        digest_import_files(conn, &mut combined_hasher).await?
    } else {
        (0_u64, hex_lower(&Sha256::new().finalize()))
    };

    combined_hasher.update(b"counts\0");
    combined_hasher.update(import_rows_count.to_le_bytes());
    combined_hasher.update(import_files_count.to_le_bytes());

    Ok(TableDigests {
        import_rows: import_rows_count,
        import_files: import_files_count,
        import_rows_sha256,
        import_files_sha256,
        combined_sha256: hex_lower(&combined_hasher.finalize()),
    })
}

async fn digest_import_rows(
    conn: &impl ConnectionTrait,
    combined_hasher: &mut Sha256,
) -> Result<(u64, String), ArchiveImportsError> {
    let mut rows_hasher = Sha256::new();
    let mut count = 0_u64;
    let mut cursor: Option<(String, String, i64)> = None;
    loop {
        let statement = match &cursor {
            None => Statement::from_sql_and_values(
                conn.get_database_backend(),
                "SELECT source, tbl, ordinal, rowid, key, row \
                 FROM import_rows \
                 ORDER BY source ASC, tbl ASC, ordinal ASC \
                 LIMIT ?",
                [DIGEST_BATCH.into()],
            ),
            Some((source, tbl, ordinal)) => Statement::from_sql_and_values(
                conn.get_database_backend(),
                "SELECT source, tbl, ordinal, rowid, key, row \
                 FROM import_rows \
                 WHERE (source, tbl, ordinal) > (?, ?, ?) \
                 ORDER BY source ASC, tbl ASC, ordinal ASC \
                 LIMIT ?",
                [
                    source.clone().into(),
                    tbl.clone().into(),
                    (*ordinal).into(),
                    DIGEST_BATCH.into(),
                ],
            ),
        };
        let batch = conn
            .query_all_raw(statement)
            .await
            .map_err(DbError::Query)?;
        if batch.is_empty() {
            break;
        }
        let batch_len = batch.len();
        for row in batch {
            let source: String = row.try_get_by_index(0).map_err(DbError::Query)?;
            let tbl: String = row.try_get_by_index(1).map_err(DbError::Query)?;
            let ordinal: i64 = row.try_get_by_index(2).map_err(DbError::Query)?;
            let rowid: i64 = row.try_get_by_index(3).map_err(DbError::Query)?;
            let key: Option<String> = row.try_get_by_index(4).map_err(DbError::Query)?;
            let payload: String = row.try_get_by_index(5).map_err(DbError::Query)?;

            hash_import_row(
                &mut rows_hasher,
                &source,
                &tbl,
                ordinal,
                rowid,
                key.as_deref(),
                &payload,
            );
            hash_import_row(
                combined_hasher,
                &source,
                &tbl,
                ordinal,
                rowid,
                key.as_deref(),
                &payload,
            );
            count = count.saturating_add(1);
            cursor = Some((source, tbl, ordinal));
        }
        if i64::try_from(batch_len).unwrap_or(DIGEST_BATCH) < DIGEST_BATCH {
            break;
        }
    }
    Ok((count, hex_lower(&rows_hasher.finalize())))
}

async fn digest_import_files(
    conn: &impl ConnectionTrait,
    combined_hasher: &mut Sha256,
) -> Result<(u64, String), ArchiveImportsError> {
    let mut files_hasher = Sha256::new();
    let mut count = 0_u64;
    let mut cursor: Option<(String, String)> = None;
    loop {
        let statement = match &cursor {
            None => Statement::from_sql_and_values(
                conn.get_database_backend(),
                "SELECT tree, path, bytes, sha256 \
                 FROM import_files \
                 ORDER BY tree ASC, path ASC \
                 LIMIT ?",
                [DIGEST_BATCH.into()],
            ),
            Some((tree, path)) => Statement::from_sql_and_values(
                conn.get_database_backend(),
                "SELECT tree, path, bytes, sha256 \
                 FROM import_files \
                 WHERE (tree, path) > (?, ?) \
                 ORDER BY tree ASC, path ASC \
                 LIMIT ?",
                [
                    tree.clone().into(),
                    path.clone().into(),
                    DIGEST_BATCH.into(),
                ],
            ),
        };
        let batch = conn
            .query_all_raw(statement)
            .await
            .map_err(DbError::Query)?;
        if batch.is_empty() {
            break;
        }
        let batch_len = batch.len();
        for row in batch {
            let tree: String = row.try_get_by_index(0).map_err(DbError::Query)?;
            let path: String = row.try_get_by_index(1).map_err(DbError::Query)?;
            let bytes: i64 = row.try_get_by_index(2).map_err(DbError::Query)?;
            let sha256: String = row.try_get_by_index(3).map_err(DbError::Query)?;

            hash_import_file(&mut files_hasher, &tree, &path, bytes, &sha256);
            hash_import_file(combined_hasher, &tree, &path, bytes, &sha256);
            count = count.saturating_add(1);
            cursor = Some((tree, path));
        }
        if i64::try_from(batch_len).unwrap_or(DIGEST_BATCH) < DIGEST_BATCH {
            break;
        }
    }
    Ok((count, hex_lower(&files_hasher.finalize())))
}

fn hash_import_row(
    hasher: &mut Sha256,
    source: &str,
    tbl: &str,
    ordinal: i64,
    rowid: i64,
    key: Option<&str>,
    row: &str,
) {
    hasher.update(b"import_rows\0");
    hash_len_str(hasher, source);
    hash_len_str(hasher, tbl);
    hasher.update(ordinal.to_le_bytes());
    hasher.update(rowid.to_le_bytes());
    match key {
        None => hasher.update([0_u8]),
        Some(value) => {
            hasher.update([1_u8]);
            hash_len_str(hasher, value);
        }
    }
    hash_len_str(hasher, row);
}

fn hash_import_file(hasher: &mut Sha256, tree: &str, path: &str, bytes: i64, sha256: &str) {
    hasher.update(b"import_files\0");
    hash_len_str(hasher, tree);
    hash_len_str(hasher, path);
    hasher.update(bytes.to_le_bytes());
    hash_len_str(hasher, sha256);
}

fn hash_len_str(hasher: &mut Sha256, value: &str) {
    let bytes = value.as_bytes();
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn verify_digests(
    source: &TableDigests,
    archive: &TableDigests,
) -> Result<(), ArchiveImportsError> {
    if source.import_rows != archive.import_rows {
        return Err(ArchiveImportsError::VerificationMismatch {
            detail: format!(
                "import_rows count mismatch (source={}, archive={})",
                source.import_rows, archive.import_rows
            ),
        });
    }
    if source.import_files != archive.import_files {
        return Err(ArchiveImportsError::VerificationMismatch {
            detail: format!(
                "import_files count mismatch (source={}, archive={})",
                source.import_files, archive.import_files
            ),
        });
    }
    if source.import_rows_sha256 != archive.import_rows_sha256 {
        return Err(ArchiveImportsError::VerificationMismatch {
            detail: format!(
                "import_rows sha256 mismatch (source={}, archive={})",
                source.import_rows_sha256, archive.import_rows_sha256
            ),
        });
    }
    if source.import_files_sha256 != archive.import_files_sha256 {
        return Err(ArchiveImportsError::VerificationMismatch {
            detail: format!(
                "import_files sha256 mismatch (source={}, archive={})",
                source.import_files_sha256, archive.import_files_sha256
            ),
        });
    }
    if source.combined_sha256 != archive.combined_sha256 {
        return Err(ArchiveImportsError::VerificationMismatch {
            detail: format!(
                "combined sha256 mismatch (source={}, archive={})",
                source.combined_sha256, archive.combined_sha256
            ),
        });
    }
    Ok(())
}

fn resolve_output_path(out_path: &Path) -> Result<(PathBuf, PathBuf), ArchiveImportsError> {
    let file_name = out_path
        .file_name()
        .ok_or_else(|| ArchiveImportsError::InvalidPath(out_path.to_path_buf()))?;
    let parent = match out_path.parent() {
        Some(path) if !path.as_os_str().is_empty() => path,
        _ => Path::new("."),
    };
    if !parent.exists() {
        std::fs::create_dir_all(parent)?;
    }
    let abs_parent = std::fs::canonicalize(parent)?;
    let resolved = abs_parent.join(file_name);
    Ok((abs_parent, resolved))
}

fn create_staging_file(parent: &Path, out_path: &Path) -> Result<PathBuf, ArchiveImportsError> {
    let base = out_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ArchiveImportsError::InvalidPath(out_path.to_path_buf()))?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let pid = std::process::id();

    for attempt in 0_u32..16 {
        let staging = parent.join(format!(".{base}.archive-tmp.{pid}.{nanos}.{attempt}"));
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        match opts.open(&staging) {
            Ok(file) => {
                drop(file);
                return Ok(staging);
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        }
    }

    Err(ArchiveImportsError::Io(std::io::Error::new(
        ErrorKind::AlreadyExists,
        "could not allocate unique staging archive file",
    )))
}

fn publish_archive(
    staging: &Path,
    out_path: &Path,
    force: bool,
) -> Result<(), ArchiveImportsError> {
    if force {
        std::fs::rename(staging, out_path)?;
        return Ok(());
    }
    match std::fs::hard_link(staging, out_path) {
        Ok(()) => {
            std::fs::remove_file(staging)?;
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            Err(ArchiveImportsError::OutputExists(out_path.to_path_buf()))
        }
        Err(err) => Err(err.into()),
    }
}

fn set_owner_only_permissions(path: &Path) -> Result<(), std::io::Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn remove_sqlite_sidecars(path: &Path) {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        drop(std::fs::remove_file(PathBuf::from(name)));
    }
}

fn remove_sqlite_with_sidecars(path: &Path) {
    drop(std::fs::remove_file(path));
    remove_sqlite_sidecars(path);
}

async fn connect_source(
    path: &Path,
    read_only: bool,
) -> Result<DatabaseConnection, ArchiveImportsError> {
    let url = DatabaseUrl::from_path(path)
        .map_err(|_| ArchiveImportsError::InvalidPath(path.to_path_buf()))?;
    let filename = path.to_path_buf();
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(1)
        .min_connections(1)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(move |sqlite| {
            sqlite
                .filename(&filename)
                .create_if_missing(false)
                .read_only(read_only)
                .foreign_keys(true)
                .busy_timeout(SOURCE_BUSY_TIMEOUT)
        });
    Ok(sea_orm::Database::connect(options)
        .await
        .map_err(DbError::Connect)?)
}

async fn connect_archive(path: &Path) -> Result<DatabaseConnection, ArchiveImportsError> {
    let url = DatabaseUrl::from_path(path)
        .map_err(|_| ArchiveImportsError::InvalidPath(path.to_path_buf()))?;
    let filename = path.to_path_buf();
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(1)
        .min_connections(1)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(move |sqlite| {
            sqlite
                .filename(&filename)
                .create_if_missing(false)
                .foreign_keys(true)
                .journal_mode(SqliteJournalMode::Delete)
                .synchronous(SqliteSynchronous::Full)
                .busy_timeout(ARCHIVE_BUSY_TIMEOUT)
                .pragma("temp_store", "FILE")
        });
    Ok(sea_orm::Database::connect(options)
        .await
        .map_err(DbError::Connect)?)
}

fn uri_path(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let text = path.to_string_lossy();
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0F)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    async fn seed_sample_imports(db_path: &Path, row_count: i64, file_count: i64) {
        let url = DatabaseUrl::from_path(db_path).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let conn = &db.conn;
        for ordinal in 0..row_count {
            let key = if ordinal % 3 == 0 {
                None
            } else {
                Some(format!("k-{ordinal}"))
            };
            let payload = format!(r#"{{"id":{ordinal},"pad":"{}"}}"#, "x".repeat(256));
            conn.execute_raw(Statement::from_sql_and_values(
                conn.get_database_backend(),
                "INSERT INTO import_rows (source, tbl, ordinal, rowid, key, row) VALUES (?, ?, ?, ?, ?, ?)",
                [
                    "legacy".into(),
                    "events".into(),
                    ordinal.into(),
                    (ordinal + 100).into(),
                    key.into(),
                    payload.into(),
                ],
            ))
            .await
            .unwrap();
        }
        for i in 0..file_count {
            conn.execute_raw(Statement::from_sql_and_values(
                conn.get_database_backend(),
                "INSERT INTO import_files (tree, path, bytes, sha256) VALUES (?, ?, ?, ?)",
                [
                    "uploads".into(),
                    format!("dir/file-{i}.bin").into(),
                    (i * 17 + 1).into(),
                    format!("{i:064x}").into(),
                ],
            ))
            .await
            .unwrap();
        }
        db.close().await.unwrap();
    }

    async fn table_names(path: &Path) -> Vec<String> {
        let conn = connect_source(path, true).await.unwrap();
        let rows = conn
            .query_all_raw(Statement::from_string(
                conn.get_database_backend(),
                "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
            ))
            .await
            .unwrap();
        let names = rows
            .into_iter()
            .map(|r| r.try_get_by_index::<String>(0).unwrap())
            .collect();
        conn.close().await.unwrap();
        names
    }

    async fn index_names(path: &Path) -> Vec<String> {
        let conn = connect_source(path, true).await.unwrap();
        let rows = conn
            .query_all_raw(Statement::from_string(
                conn.get_database_backend(),
                "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name IN ('import_rows', 'import_files') ORDER BY name",
            ))
            .await
            .unwrap();
        let names = rows
            .into_iter()
            .map(|r| r.try_get_by_index::<String>(0).unwrap())
            .collect();
        conn.close().await.unwrap();
        names
    }

    #[tokio::test]
    async fn archive_without_drop_verifies_copies_indexes_and_sets_0600() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("source.db");
        let out_path = dir.path().join("archive.db");
        seed_sample_imports(&db_path, 25, 7).await;

        let summary = archive_imports(&ArchiveImportsOptions {
            db_path: db_path.clone(),
            out_path: out_path.clone(),
            drop_after_verify: false,
            vacuum: false,
            force: false,
        })
        .await
        .unwrap();

        assert_eq!(summary.import_rows, 25);
        assert_eq!(summary.import_files, 7);
        assert_eq!(summary.sha256.len(), 64);
        assert!(summary.verified);
        assert!(!summary.dropped);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&out_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let src_tables = table_names(&db_path).await;
        assert!(src_tables.iter().any(|t| t == "import_rows"));
        assert!(src_tables.iter().any(|t| t == "import_files"));

        let arc_indexes = index_names(&out_path).await;
        assert!(arc_indexes.iter().any(|i| i == "import_rows_rowid"));
        assert!(arc_indexes.iter().any(|i| i == "import_rows_key"));
    }

    #[tokio::test]
    async fn rejects_existing_output_same_path_missing_source_and_vacuum_without_drop() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("source.db");
        let out_path = dir.path().join("archive.db");
        let missing = dir.path().join("missing.db");
        seed_sample_imports(&db_path, 2, 1).await;

        assert!(matches!(
            archive_imports(&ArchiveImportsOptions {
                db_path: db_path.clone(),
                out_path: out_path.clone(),
                drop_after_verify: false,
                vacuum: true,
                force: false,
            })
            .await,
            Err(ArchiveImportsError::VacuumRequiresDrop)
        ));

        assert!(matches!(
            archive_imports(&ArchiveImportsOptions {
                db_path: missing,
                out_path: out_path.clone(),
                drop_after_verify: false,
                vacuum: false,
                force: false,
            })
            .await,
            Err(ArchiveImportsError::MissingSource(_))
        ));

        assert!(matches!(
            archive_imports(&ArchiveImportsOptions {
                db_path: db_path.clone(),
                out_path: db_path.clone(),
                drop_after_verify: false,
                vacuum: false,
                force: false,
            })
            .await,
            Err(ArchiveImportsError::SamePath(_))
        ));

        std::fs::write(&out_path, b"existing").unwrap();
        assert!(matches!(
            archive_imports(&ArchiveImportsOptions {
                db_path: db_path.clone(),
                out_path: out_path.clone(),
                drop_after_verify: false,
                vacuum: false,
                force: false,
            })
            .await,
            Err(ArchiveImportsError::OutputExists(_))
        ));

        let forced = archive_imports(&ArchiveImportsOptions {
            db_path,
            out_path,
            drop_after_verify: false,
            vacuum: false,
            force: true,
        })
        .await
        .unwrap();
        assert!(forced.verified);
        assert_eq!(forced.import_rows, 2);
        assert_eq!(forced.import_files, 1);
    }

    #[tokio::test]
    async fn drop_after_verify_and_vacuum_shrinks_db_and_rerun_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("source.db");
        let out_path = dir.path().join("archive.db");
        seed_sample_imports(&db_path, 400, 20).await;

        let first = archive_imports(&ArchiveImportsOptions {
            db_path: db_path.clone(),
            out_path: out_path.clone(),
            drop_after_verify: true,
            vacuum: true,
            force: false,
        })
        .await
        .unwrap();

        assert_eq!(first.import_rows, 400);
        assert_eq!(first.import_files, 20);
        assert!(first.verified);
        assert!(first.dropped);
        assert!(
            first.after_bytes < first.before_bytes,
            "expected vacuum to shrink DB: before={}, after={}",
            first.before_bytes,
            first.after_bytes
        );

        let src_tables = table_names(&db_path).await;
        assert!(!src_tables.iter().any(|t| t == "import_rows"));
        assert!(!src_tables.iter().any(|t| t == "import_files"));

        let arc_conn = connect_source(&out_path, true).await.unwrap();
        let arc_digest = compute_tables_digest(&arc_conn, true, true).await.unwrap();
        arc_conn.close().await.unwrap();
        assert_eq!(arc_digest.import_rows, 400);
        assert_eq!(arc_digest.import_files, 20);
        assert_eq!(arc_digest.combined_sha256, first.sha256);

        let second_out = dir.path().join("archive-2.db");
        let second = archive_imports(&ArchiveImportsOptions {
            db_path,
            out_path: second_out,
            drop_after_verify: true,
            vacuum: false,
            force: false,
        })
        .await
        .unwrap();
        assert_eq!(second.import_rows, 0);
        assert_eq!(second.import_files, 0);
        assert!(second.verified);
        assert!(!second.dropped);
    }

    #[tokio::test]
    async fn uncheckpointed_wal_rows_are_archived_and_tampering_fails_verification() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("wal-source.db");
        let out_path = dir.path().join("wal-archive.db");
        seed_sample_imports(&db_path, 5, 2).await;

        // Keep a WAL writer connection open with newly committed rows not yet checkpointed.
        let writer = connect_source(&db_path, false).await.unwrap();
        writer
            .execute_unprepared(
                "INSERT INTO import_rows (source, tbl, ordinal, rowid, key, row) \
                 VALUES ('legacy', 'events', 99, 199, 'k-99', '{\"wal\":true}')",
            )
            .await
            .unwrap();

        let summary = archive_imports(&ArchiveImportsOptions {
            db_path: db_path.clone(),
            out_path: out_path.clone(),
            drop_after_verify: false,
            vacuum: false,
            force: false,
        })
        .await
        .unwrap();
        assert_eq!(summary.import_rows, 6);
        assert_eq!(summary.import_files, 2);

        // Tamper with a single byte in the archive and verify digest comparison fails closed.
        let arc_rw = connect_source(&out_path, false).await.unwrap();
        arc_rw
            .execute_unprepared(
                "UPDATE import_rows SET row = '{\"wal\":false}' WHERE source = 'legacy' AND tbl = 'events' AND ordinal = 99",
            )
            .await
            .unwrap();
        let src_digest = compute_tables_digest(&writer, true, true).await.unwrap();
        let bad_digest = compute_tables_digest(&arc_rw, true, true).await.unwrap();
        assert!(matches!(
            verify_digests(&src_digest, &bad_digest),
            Err(ArchiveImportsError::VerificationMismatch { .. })
        ));

        // Count mismatch also fails closed.
        arc_rw
            .execute_unprepared("DELETE FROM import_files WHERE path = 'dir/file-0.bin'")
            .await
            .unwrap();
        let short_digest = compute_tables_digest(&arc_rw, true, true).await.unwrap();
        assert!(matches!(
            verify_digests(&src_digest, &short_digest),
            Err(ArchiveImportsError::VerificationMismatch { .. })
        ));

        arc_rw.close().await.unwrap();
        writer.close().await.unwrap();
    }

    #[tokio::test]
    async fn run_store_imported_returns_empty_after_import_rows_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("after-drop.db");
        let out_path = dir.path().join("after-drop-archive.db");
        seed_sample_imports(&db_path, 1, 0).await;

        let url = DatabaseUrl::from_path(&db_path).unwrap();
        let db = Database::connect(&url).await.unwrap();
        db.conn
            .execute_unprepared(
                "INSERT INTO import_tables (source, tbl, rows_read, rows_archived, rows_mapped, rows_dropped, scrubbed) \
                 VALUES ('legacy', 'runs', 1, 1, 1, 0, '[]')",
            )
            .await
            .unwrap();
        let room = opensecond_core::RoomId::MAIN;
        let task = db
            .tasks()
            .create(
                crate::NewTask {
                    title: "Archived run check".to_owned(),
                    body: None,
                    owner: Some(opensecond_core::task::Owner::Person),
                    goal: None,
                    project: None,
                    priority: None,
                    due: None,
                    today: false,
                    parked_until: None,
                    pid: None,
                    hard: false,
                    size: None,
                    parent: None,
                    progress: None,
                    total: None,
                    unit: None,
                    tracked: false,
                    area: None,
                    finding: false,
                    landed: None,
                    fixed_by: None,
                    requested: None,
                    room: Some(room),
                    requested_by: None,
                    verified_requester: None,
                    thread: None,
                    space: None,
                },
                opensecond_core::task::Who::Person,
                jiff::Timestamp::UNIX_EPOCH,
            )
            .await
            .unwrap();
        let run = db
            .runs()
            .open(
                opensecond_core::task::live::NewRun {
                    task: task.id,
                    machine: "local".to_owned(),
                    thread: "worker-1".to_owned(),
                    kind: opensecond_core::task::live::RunKind::Worker,
                    asked: Some("check".to_owned()),
                    started: true,
                },
                jiff::Timestamp::UNIX_EPOCH,
            )
            .await
            .unwrap();
        db.close().await.unwrap();

        archive_imports(&ArchiveImportsOptions {
            db_path: db_path.clone(),
            out_path,
            drop_after_verify: true,
            vacuum: false,
            force: false,
        })
        .await
        .unwrap();

        let db = Database::open_existing(&url).await.unwrap();
        let imported = db.runs().imported(&[run]).await.unwrap();
        assert!(imported.is_empty());
        db.close().await.unwrap();
    }
}
