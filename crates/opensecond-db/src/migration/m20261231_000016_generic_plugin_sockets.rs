// License: PolyForm-Noncommercial-1.0.0

//! Creates `search_docs` (with external-content FTS5 virtual table `search_docs_fts` and sync
//! triggers) and `room_badges` for generic microkernel extension host sockets.
//!
//! `search_docs_fts` follows the same SQLite FTS5 trigger pattern as `docs_fts` in
//! `m20261126_000009_memory`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const TABLES_UP: &str = "\
    CREATE TABLE IF NOT EXISTS search_docs ( \
        plugin_id   TEXT    NOT NULL, \
        doc_id      TEXT    NOT NULL, \
        space_id    INTEGER NULL, \
        room_id     INTEGER NULL, \
        kind        TEXT    NOT NULL, \
        title       TEXT    NOT NULL, \
        body        TEXT    NOT NULL, \
        updated_at  TEXT    NOT NULL, \
        PRIMARY KEY (plugin_id, doc_id) \
    ); \
    CREATE INDEX IF NOT EXISTS idx_search_docs_space_id \
        ON search_docs (space_id); \
    CREATE INDEX IF NOT EXISTS idx_search_docs_room_id \
        ON search_docs (room_id); \
    CREATE TABLE IF NOT EXISTS room_badges ( \
        plugin_id   TEXT    NOT NULL, \
        room_id     INTEGER NOT NULL, \
        kind        TEXT    NOT NULL, \
        label       TEXT    NOT NULL, \
        count       INTEGER NOT NULL DEFAULT 0, \
        tone        TEXT    NOT NULL DEFAULT 'neutral', \
        updated_at  TEXT    NOT NULL, \
        PRIMARY KEY (plugin_id, room_id, kind) \
    ); \
    CREATE INDEX IF NOT EXISTS idx_room_badges_room_id \
        ON room_badges (room_id);";

const FULL_TEXT_UP: &[&str] = &[
    "CREATE VIRTUAL TABLE IF NOT EXISTS search_docs_fts USING fts5(\
        title, body, plugin_id UNINDEXED, doc_id UNINDEXED, \
        content='search_docs', content_rowid='rowid', \
        tokenize='porter unicode61 remove_diacritics 2'\
    )",
    "CREATE TRIGGER IF NOT EXISTS search_docs_ai AFTER INSERT ON search_docs BEGIN \
        INSERT INTO search_docs_fts(rowid, title, body, plugin_id, doc_id) \
        VALUES (new.rowid, new.title, new.body, new.plugin_id, new.doc_id); \
     END",
    "CREATE TRIGGER IF NOT EXISTS search_docs_ad AFTER DELETE ON search_docs BEGIN \
        INSERT INTO search_docs_fts(search_docs_fts, rowid, title, body, plugin_id, doc_id) \
        VALUES ('delete', old.rowid, old.title, old.body, old.plugin_id, old.doc_id); \
     END",
    "CREATE TRIGGER IF NOT EXISTS search_docs_au AFTER UPDATE OF title, body, plugin_id, doc_id ON search_docs BEGIN \
        INSERT INTO search_docs_fts(search_docs_fts, rowid, title, body, plugin_id, doc_id) \
        VALUES ('delete', old.rowid, old.title, old.body, old.plugin_id, old.doc_id); \
        INSERT INTO search_docs_fts(rowid, title, body, plugin_id, doc_id) \
        VALUES (new.rowid, new.title, new.body, new.plugin_id, new.doc_id); \
     END",
];

const FULL_TEXT_DOWN: &[&str] = &[
    "DROP TRIGGER IF EXISTS search_docs_au",
    "DROP TRIGGER IF EXISTS search_docs_ad",
    "DROP TRIGGER IF EXISTS search_docs_ai",
    "DROP TABLE IF EXISTS search_docs_fts",
];

const TABLES_DOWN: &str = "\
    DROP INDEX IF EXISTS idx_room_badges_room_id; \
    DROP TABLE IF EXISTS room_badges; \
    DROP INDEX IF EXISTS idx_search_docs_room_id; \
    DROP INDEX IF EXISTS idx_search_docs_space_id; \
    DROP TABLE IF EXISTS search_docs;";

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
        conn.execute_unprepared(TABLES_UP).await?;
        for statement in FULL_TEXT_UP {
            conn.execute_unprepared(statement).await?;
        }
        check_foreign_keys(conn).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for statement in FULL_TEXT_DOWN {
            conn.execute_unprepared(statement).await?;
        }
        conn.execute_unprepared(TABLES_DOWN).await?;
        check_foreign_keys(conn).await
    }
}
