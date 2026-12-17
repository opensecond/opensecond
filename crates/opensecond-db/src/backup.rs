//! Consistent copies of the live database, for the server's backup.
//!
//! A copy of the database file's bytes taken while the server writes is torn: the main file and
//! its write-ahead log change under it, and recent commits are only in the log. So the copy is
//! made by SQLite itself, with `VACUUM INTO`, on one of the server's own pooled connections. It
//! reads in one transaction, so it sees one moment of the database, the log's commits included,
//! while writers go on; and no new connection to the file is opened and closed, which could
//! upset the locks the pool holds.
//! `VACUUM INTO` is this module's one statement outside `SeaORM`'s builders, as ADR 0012
//! allows.

use std::path::{Path, PathBuf};

use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};
use sea_orm_migration::MigratorTrait as _;

use crate::{DatabaseUrl, DbError};

/// Makes consistent copies of the database.
#[derive(Clone, Debug)]
pub struct BackupStore {
    conn: DatabaseConnection,
    file: PathBuf,
}

impl BackupStore {
    pub(crate) fn new(conn: DatabaseConnection, file: PathBuf) -> Self {
        Self { conn, file }
    }

    /// The database's own file: the folder it is in is the server's data folder.
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Writes a consistent copy of the whole database to `dest`, a new file (it must not exist,
    /// or be empty). The copy is a complete database of its own, with no write-ahead log to
    /// carry along.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] when SQLite cannot make the copy (`dest` exists, its folder is
    /// missing, the disk is full) or `dest` is not a UTF-8 path.
    pub async fn snapshot_into(&self, dest: &Path) -> Result<(), DbError> {
        let Some(dest) = dest.to_str() else {
            return Err(DbErr::Custom(format!(
                "the snapshot's path is not UTF-8: {}",
                dest.display()
            ))
            .into());
        };
        let statement = Statement::from_sql_and_values(
            self.conn.get_database_backend(),
            "VACUUM INTO ?",
            [dest.into()],
        );
        self.conn.execute_raw(statement).await?;
        Ok(())
    }
}

/// Opens a staged SQLite file read-only and verifies both `PRAGMA integrity_check` and that it
/// carries OpenSecond's `settings` table and initial schema migration.
///
/// # Errors
///
/// [`DbError::Missing`] if `path` is not a file, [`DbError::NotOpenSecond`] if the database is
/// not an OpenSecond database, or [`DbError::Connect`] / [`DbError::Query`] when SQLite
/// integrity verification fails.
pub async fn verify_sqlite_integrity(path: &Path) -> Result<(), DbError> {
    if !path.is_file() {
        return Err(DbError::Missing(path.to_path_buf()));
    }
    let url = DatabaseUrl::from_path(path)
        .map_err(|error| DbError::Connect(DbErr::Custom(error.to_string())))?;
    let conn = sea_orm::Database::connect(crate::probe_options(&url))
        .await
        .map_err(DbError::Connect)?;
    let checked = check_staged_sqlite(&conn, path).await;
    conn.close().await?;
    checked
}

async fn check_staged_sqlite(conn: &DatabaseConnection, path: &Path) -> Result<(), DbError> {
    let backend = conn.get_database_backend();
    let rows = conn
        .query_all_raw(Statement::from_string(backend, "PRAGMA integrity_check;"))
        .await?;
    if rows.is_empty() {
        return Err(DbError::Query(DbErr::Custom(
            "SQLite integrity check returned no rows".to_owned(),
        )));
    }
    let mut problems = Vec::new();
    for row in rows {
        let line: String = row.try_get_by_index(0)?;
        if !line.eq_ignore_ascii_case("ok") {
            problems.push(line);
        }
    }
    if !problems.is_empty() {
        return Err(DbError::Query(DbErr::Custom(format!(
            "SQLite integrity check failed: {}",
            problems.join("; ")
        ))));
    }
    let has_settings = conn
        .query_one_raw(Statement::from_string(
            backend,
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'settings';",
        ))
        .await?
        .is_some();
    if !has_settings {
        return Err(DbError::NotOpenSecond(path.to_path_buf()));
    }
    let applied = crate::migration::Migrator::get_applied_migrations_read_only(conn)
        .await
        .map_err(|_| DbError::NotOpenSecond(path.to_path_buf()))?;
    let first = crate::migration::Migrator::migrations()
        .first()
        .map(|migration| migration.name().to_owned());
    if !applied
        .iter()
        .any(|done| Some(done.name()) == first.as_deref())
    {
        return Err(DbError::NotOpenSecond(path.to_path_buf()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, MACHINE_ID};

    #[tokio::test]
    async fn snapshot_passes_integrity_check() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("live.db");
        let url = DatabaseUrl::from_path(&db_path).unwrap();
        let db = Database::connect(&url).await.unwrap();
        db.settings()
            .set(&MACHINE_ID, &"machine-1".to_owned())
            .await
            .unwrap();

        let snap = dir.path().join("snapshot.db");
        db.backups().snapshot_into(&snap).await.unwrap();
        verify_sqlite_integrity(&snap).await.unwrap();
        db.close().await.unwrap();
    }

    #[tokio::test]
    async fn corrupt_and_non_opensecond_databases_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.db");
        assert!(matches!(
            verify_sqlite_integrity(&missing).await,
            Err(DbError::Missing(_))
        ));

        let garbage = dir.path().join("garbage.db");
        std::fs::write(&garbage, b"not a sqlite database at all").unwrap();
        assert!(verify_sqlite_integrity(&garbage).await.is_err());

        // Valid SQLite database that is not an OpenSecond workspace database.
        let alien = dir.path().join("alien.db");
        std::fs::File::create(&alien).unwrap();
        let alien_url = DatabaseUrl::from_path(&alien).unwrap();
        let alien_conn = sea_orm::Database::connect(alien_url.as_str())
            .await
            .unwrap();
        alien_conn
            .execute_unprepared("CREATE TABLE other (id INTEGER PRIMARY KEY);")
            .await
            .unwrap();
        alien_conn.close().await.unwrap();
        assert!(matches!(
            verify_sqlite_integrity(&alien).await,
            Err(DbError::NotOpenSecond(_))
        ));
    }
}
