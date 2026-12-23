//! Idempotent, zero-data-loss backfill of missing `messages.author_agent_id` for assistant rows.
//!
//! Resolves every row with `author = 'assistant' AND author_agent_id IS NULL` (including `ask`
//! and `checkpoint` `event_kind` rows) deterministically without touching `user`, `event`, or
//! already-attributed assistant rows:
//!
//! 1. `runs.agent_id` via `messages.run_id` when present in `configured_agents`.
//! 2. `configured_agents.id` matching `configured_agents.dm_room_id = messages.room_id`.
//! 3. `thread_work.assignee_agent_id` for `messages.room_id` when present in `configured_agents`.
//! 4. Sole enabled `configured_agents` member in `scope_agents` for `scope_id = messages.room_id`.
//! 5. Fallback to `'main'` when present in `configured_agents`, else the first agent id in
//!    `configured_agents` (preserving FK safety on minimal/test databases).
//!
//! `down` is a safe no-op that preserves repaired attribution data.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const BACKFILL_STATEMENTS: &[&str] = &[
    // 1. Run attribution via messages.run_id -> runs.agent_id.
    "UPDATE messages \
     SET author_agent_id = ( \
         SELECT r.agent_id \
         FROM runs r \
         JOIN configured_agents ca ON ca.id = r.agent_id \
         WHERE r.id = messages.run_id \
         LIMIT 1 \
     ) \
     WHERE author = 'assistant' \
       AND author_agent_id IS NULL \
       AND run_id IS NOT NULL \
       AND EXISTS ( \
           SELECT 1 \
           FROM runs r \
           JOIN configured_agents ca ON ca.id = r.agent_id \
           WHERE r.id = messages.run_id \
       )",
    // 2. Direct DM rooms -> owning configured agent.
    "UPDATE messages \
     SET author_agent_id = ( \
         SELECT ca.id \
         FROM configured_agents ca \
         WHERE ca.dm_room_id = messages.room_id \
         ORDER BY ca.id ASC \
         LIMIT 1 \
     ) \
     WHERE author = 'assistant' \
       AND author_agent_id IS NULL \
       AND EXISTS ( \
           SELECT 1 \
           FROM configured_agents ca \
           WHERE ca.dm_room_id = messages.room_id \
       )",
    // 3. Bounded thread work -> assigned agent (when present in configured_agents).
    "UPDATE messages \
     SET author_agent_id = ( \
         SELECT tw.assignee_agent_id \
         FROM thread_work tw \
         JOIN configured_agents ca ON ca.id = tw.assignee_agent_id \
         WHERE tw.room_id = messages.room_id \
         LIMIT 1 \
     ) \
     WHERE author = 'assistant' \
       AND author_agent_id IS NULL \
       AND EXISTS ( \
           SELECT 1 \
           FROM thread_work tw \
           JOIN configured_agents ca ON ca.id = tw.assignee_agent_id \
           WHERE tw.room_id = messages.room_id \
       )",
    // 4. Channels with a sole enabled configured agent in scope_agents.
    "UPDATE messages \
     SET author_agent_id = ( \
         SELECT MIN(ca.id) \
         FROM scope_agents sa \
         JOIN configured_agents ca ON ca.id = sa.agent \
         WHERE sa.scope_id = messages.room_id \
           AND ca.enabled = 1 \
     ) \
     WHERE author = 'assistant' \
       AND author_agent_id IS NULL \
       AND ( \
           SELECT COUNT(DISTINCT ca.id) \
           FROM scope_agents sa \
           JOIN configured_agents ca ON ca.id = sa.agent \
           WHERE sa.scope_id = messages.room_id \
             AND ca.enabled = 1 \
       ) = 1",
    // 5. Fallback to 'main', else the first agent row (FK-safe on minimal/test databases).
    "UPDATE messages \
     SET author_agent_id = COALESCE( \
         (SELECT id FROM configured_agents WHERE id = 'main'), \
         (SELECT id FROM configured_agents ORDER BY id ASC LIMIT 1) \
     ) \
     WHERE author = 'assistant' \
       AND author_agent_id IS NULL \
       AND EXISTS (SELECT 1 FROM configured_agents)",
];

#[async_trait::async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches MigrationTrait, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in BACKFILL_STATEMENTS {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // Safe no-op: preserves repaired attribution data with zero data loss.
        Ok(())
    }
}
