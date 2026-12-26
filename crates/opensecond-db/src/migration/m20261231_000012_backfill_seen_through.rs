//! Backfill `rooms.seen_through` for rooms where the owner has already replied.
//!
//! Rooms whose `seen_through` stayed `NULL` or lagged behind the owner's latest message are
//! advanced to the highest `messages.id` with `author = 'user'` in that room (and `seen_at`
//! is filled with that message's `created_at` when null). Existing `seen_at` values and
//! `seen_through` values already at or beyond the latest owner message are preserved.
//!
//! `down` is a safe no-op that preserves repaired read cursors with zero data loss.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const BACKFILL_SEEN_THROUGH_SQL: &str = "\
UPDATE rooms \
SET seen_through = ( \
        SELECT MAX(m.id) \
        FROM messages m \
        WHERE m.room_id = rooms.id \
          AND m.author = 'user' \
    ), \
    seen_at = COALESCE( \
        seen_at, \
        ( \
            SELECT m.created_at \
            FROM messages m \
            WHERE m.room_id = rooms.id \
              AND m.author = 'user' \
            ORDER BY m.id DESC \
            LIMIT 1 \
        ) \
    ) \
WHERE EXISTS ( \
        SELECT 1 \
        FROM messages m \
        WHERE m.room_id = rooms.id \
          AND m.author = 'user' \
    ) \
  AND ( \
        seen_through IS NULL \
        OR seen_through < ( \
            SELECT MAX(m.id) \
            FROM messages m \
            WHERE m.room_id = rooms.id \
              AND m.author = 'user' \
        ) \
    )";

#[async_trait::async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches MigrationTrait, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(BACKFILL_SEEN_THROUGH_SQL)
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // Safe no-op: preserves repaired read cursors with zero data loss.
        Ok(())
    }
}
