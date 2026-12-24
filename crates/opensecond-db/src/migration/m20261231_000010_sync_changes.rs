//! Additive delta-sync schema migration:
//!
//! - Creates `sync_changes` (monotonic change log with composite lookup indexes).
//! - Creates single-row `sync_metadata` (`min_retained_seq`, `schema_epoch`, `updated_at`).
//! - Adds nullable `messages.client_id` and partial unique index
//!   `idx_messages_room_client_id` for idempotent optimistic message deduplication.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::string_null;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS sync_changes ( \
                seq          INTEGER PRIMARY KEY AUTOINCREMENT, \
                entity_kind  TEXT    NOT NULL, \
                entity_id    TEXT    NOT NULL, \
                room_id      INTEGER, \
                space_id     INTEGER, \
                op           TEXT    NOT NULL CHECK (op IN ('upsert', 'delete')), \
                payload_json TEXT, \
                created_at   INTEGER NOT NULL \
            ); \
            CREATE INDEX IF NOT EXISTS idx_sync_changes_room_seq \
                ON sync_changes (room_id, seq); \
            CREATE INDEX IF NOT EXISTS idx_sync_changes_space_seq \
                ON sync_changes (space_id, seq); \
            CREATE INDEX IF NOT EXISTS idx_sync_changes_entity_seq \
                ON sync_changes (entity_kind, entity_id, seq); \
            CREATE INDEX IF NOT EXISTS idx_sync_changes_created_at \
                ON sync_changes (created_at, seq); \
            CREATE TABLE IF NOT EXISTS sync_metadata ( \
                id               INTEGER PRIMARY KEY CHECK (id = 1), \
                min_retained_seq INTEGER NOT NULL DEFAULT 0, \
                schema_epoch     TEXT    NOT NULL DEFAULT 'v1', \
                updated_at       INTEGER NOT NULL \
            ); \
            INSERT OR IGNORE INTO sync_metadata (id, min_retained_seq, schema_epoch, updated_at) \
                VALUES (1, 0, 'v1', 0);",
        )
        .await?;

        if !manager.has_column("messages", "client_id").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Messages::Table)
                        .add_column(string_null(Messages::ClientId))
                        .to_owned(),
                )
                .await?;
        }
        conn.execute_unprepared(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_room_client_id \
                ON messages (room_id, client_id) \
                WHERE client_id IS NOT NULL;",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("DROP INDEX IF EXISTS idx_messages_room_client_id;")
            .await?;
        if manager.has_column("messages", "client_id").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Messages::Table)
                        .drop_column(Messages::ClientId)
                        .to_owned(),
                )
                .await?;
        }
        conn.execute_unprepared(
            "DROP INDEX IF EXISTS idx_sync_changes_created_at; \
            DROP INDEX IF EXISTS idx_sync_changes_entity_seq; \
            DROP INDEX IF EXISTS idx_sync_changes_space_seq; \
            DROP INDEX IF EXISTS idx_sync_changes_room_seq; \
            DROP TABLE IF EXISTS sync_changes; \
            DROP TABLE IF EXISTS sync_metadata;",
        )
        .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Messages {
    Table,
    ClientId,
}
