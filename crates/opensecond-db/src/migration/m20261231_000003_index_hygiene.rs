//! Index hygiene: drop redundant indexes and add covering/lookup indexes for hot reads.
//!
//! - Drops `idx_thread_work_parent` (`thread_work (parent_thread_id)`): child lookups
//!   (`parent_thread_id = ?` and `IN (...)`) are covered by the smaller partial index
//!   `idx_thread_work_parent_thread` (`WHERE parent_thread_id IS NOT NULL`), and top-level
//!   `parent_thread_id IS NULL` queries use `idx_thread_work_status_done_at`,
//!   `idx_thread_work_pid`, or `idx_thread_work_kind_status`.
//! - Drops `idx_rooms_task_id` (`rooms (task, id) WHERE task IS NOT NULL`): strictly covered
//!   by the `UNIQUE` index `rooms_task` (`rooms (task)`) because `rooms.id` is the
//!   `INTEGER PRIMARY KEY` (`rowid`) stored implicitly in every SQLite secondary index.
//! - Adds `idx_message_traces_message_summary` on `message_traces (message_id, summary)` and
//!   runs `ANALYZE message_traces` so batch summary reads avoid traversing the large `steps`
//!   JSON blobs in the main table B-tree.
//! - Adds `idx_log_text_at` on `log (text, at)` (covering `wake_counts`) and `idx_log_at` on
//!   `log (at)` (time-range queries and pruning).
//! - Leaves `message_refs` without a secondary index: it is a two-column
//!   `(message_id INTEGER PRIMARY KEY, refs TEXT)` table queried exclusively by `message_id`,
//!   so SQLite already uses the clustered `INTEGER PRIMARY KEY` (`rowid=?`) B-tree.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait::async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches MigrationTrait, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "DROP INDEX IF EXISTS idx_thread_work_parent",
            "DROP INDEX IF EXISTS idx_rooms_task_id",
            "CREATE INDEX IF NOT EXISTS idx_message_traces_message_summary \
             ON message_traces (message_id, summary)",
            "CREATE INDEX IF NOT EXISTS idx_log_text_at \
             ON log (text, at)",
            "CREATE INDEX IF NOT EXISTS idx_log_at \
             ON log (at)",
            "ANALYZE message_traces",
        ] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "DROP INDEX IF EXISTS idx_log_at",
            "DROP INDEX IF EXISTS idx_log_text_at",
            "DROP INDEX IF EXISTS idx_message_traces_message_summary",
            "CREATE INDEX IF NOT EXISTS idx_thread_work_parent \
             ON thread_work (parent_thread_id)",
            "CREATE INDEX IF NOT EXISTS idx_rooms_task_id \
             ON rooms (task, id) WHERE task IS NOT NULL",
        ] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }
}
