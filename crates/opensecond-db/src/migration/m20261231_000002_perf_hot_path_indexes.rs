//! Hot-path indexes for `/api/state`, task board queries, run lookups, and idempotent
//! `seen_through` backfill on already-closed task threads so they do not appear unread.

use sea_orm_migration::prelude::*;

const INDEXES: [&str; 5] = [
    "idx_messages_room_author_event_id",
    "idx_thread_work_status_done_at",
    "idx_thread_work_kind_status",
    "idx_runs_task_ended",
    "idx_rooms_task_id",
];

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
            "CREATE INDEX IF NOT EXISTS idx_messages_room_author_event_id \
             ON messages (room_id, event_kind, author, id, created_at)",
            "CREATE INDEX IF NOT EXISTS idx_thread_work_status_done_at \
             ON thread_work (status, done_at, kind)",
            "CREATE INDEX IF NOT EXISTS idx_thread_work_kind_status \
             ON thread_work (kind, status)",
            "CREATE INDEX IF NOT EXISTS idx_runs_task_ended \
             ON runs (task, ended DESC, id DESC)",
            "CREATE INDEX IF NOT EXISTS idx_rooms_task_id \
             ON rooms (task, id) WHERE task IS NOT NULL",
            "UPDATE rooms \
             SET seen_through = (SELECT MAX(m.id) FROM messages m WHERE m.room_id = rooms.id) \
             WHERE task IS NOT NULL \
               AND seen_through IS NULL \
               AND EXISTS ( \
                   SELECT 1 FROM thread_work tw \
                   WHERE tw.room_id = rooms.id AND tw.status IN ('done', 'canceled') \
               ) \
               AND EXISTS (SELECT 1 FROM messages m WHERE m.room_id = rooms.id)",
        ] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for index in INDEXES {
            db.execute_unprepared(&format!("DROP INDEX IF EXISTS {index}"))
                .await?;
        }
        Ok(())
    }
}
