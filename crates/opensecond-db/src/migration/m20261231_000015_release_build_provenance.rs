// License: PolyForm-Noncommercial-1.0.0

//! Creates `release_builds` and `release_build_commits` for commit-to-build provenance tracking
//! with idempotent up/down DDL and `PRAGMA foreign_key_check` enforcement under
//! `PRAGMA foreign_keys = ON`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

async fn check_foreign_keys(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    let rows = conn
        .query_all_raw(sea_orm::Statement::from_string(
            conn.get_database_backend(),
            "PRAGMA foreign_key_check;",
        ))
        .await?;
    if !rows.is_empty() {
        return Err(DbErr::Custom(format!(
            "PRAGMA foreign_key_check failed with {} violation(s)",
            rows.len()
        )));
    }
    Ok(())
}

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS release_builds ( \
                 id                 INTEGER PRIMARY KEY AUTOINCREMENT, \
                 platform           TEXT    NOT NULL CHECK (platform IN ('ios', 'mac', 'server')), \
                 repo               TEXT    NOT NULL, \
                 build_number       TEXT    NOT NULL, \
                 version            TEXT    NULL, \
                 commit_sha         TEXT    NOT NULL, \
                 parent_commit_sha  TEXT    NULL, \
                 release_tag        TEXT    NULL, \
                 published_at_ms    INTEGER NOT NULL, \
                 source             TEXT    NOT NULL, \
                 UNIQUE (platform, repo, build_number) \
             ); \
             CREATE INDEX IF NOT EXISTS idx_rb_repo_commit \
                 ON release_builds (repo, commit_sha); \
             CREATE INDEX IF NOT EXISTS idx_rb_repo_published \
                 ON release_builds (repo, published_at_ms DESC, id DESC); \
             CREATE TABLE IF NOT EXISTS release_build_commits ( \
                 build_id    INTEGER NOT NULL REFERENCES release_builds (id) ON DELETE CASCADE, \
                 commit_sha  TEXT    NOT NULL, \
                 PRIMARY KEY (build_id, commit_sha) \
             ); \
             CREATE INDEX IF NOT EXISTS idx_rbc_commit_sha \
                 ON release_build_commits (commit_sha);",
        )
        .await?;
        check_foreign_keys(conn).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            "DROP INDEX IF EXISTS idx_rbc_commit_sha; \
             DROP TABLE IF EXISTS release_build_commits; \
             DROP INDEX IF EXISTS idx_rb_repo_published; \
             DROP INDEX IF EXISTS idx_rb_repo_commit; \
             DROP TABLE IF EXISTS release_builds;",
        )
        .await?;
        check_foreign_keys(conn).await
    }
}
