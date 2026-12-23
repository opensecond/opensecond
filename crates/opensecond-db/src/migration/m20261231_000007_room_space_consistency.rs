//! Idempotent data-alignment migration enforcing room Space consistency:
//!
//! 1. Aligns every configured agent's `dm_room_id` room so `rooms.space_id` equals
//!    `configured_agents.home_space` (without creating duplicate rooms).
//! 2. Repairs any room whose `space_id` does not reference an existing row in `spaces` (falling
//!    back to its parent room's valid `space_id`, else `1` / Personal Space).
//! 3. Aligns bounded child thread rooms (`rooms.kind = 'bounded' AND parent IS NOT NULL AND
//!    parent <> 1`) so `rooms.space_id` matches their parent room's `space_id`. Ongoing top-level
//!    channels historically share `parent = 1` across Spaces and are intentionally untouched.
//!
//! `down` is an idempotent no-op preserving repaired Space alignment.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const ALIGN_STATEMENTS: &[&str] = &[
    // 1. Align agent DM rooms with their owning agent's home_space.
    "UPDATE rooms \
     SET space_id = ( \
         SELECT ca.home_space \
         FROM configured_agents ca \
         WHERE ca.dm_room_id = rooms.id \
         LIMIT 1 \
     ) \
     WHERE EXISTS ( \
         SELECT 1 \
         FROM configured_agents ca \
         JOIN spaces s ON s.id = ca.home_space \
         WHERE ca.dm_room_id = rooms.id \
           AND rooms.space_id <> ca.home_space \
     )",
    // 2. Repair rooms with missing/invalid space_id using parent's valid space_id, else Personal.
    "UPDATE rooms \
     SET space_id = COALESCE( \
         ( \
             SELECT p.space_id \
             FROM rooms p \
             JOIN spaces ps ON ps.id = p.space_id \
             WHERE p.id = rooms.parent \
             LIMIT 1 \
         ), \
         (SELECT id FROM spaces WHERE id = 1 LIMIT 1), \
         (SELECT id FROM spaces ORDER BY id ASC LIMIT 1) \
     ) \
     WHERE NOT EXISTS (SELECT 1 FROM spaces s WHERE s.id = rooms.space_id) \
       AND EXISTS (SELECT 1 FROM spaces)",
    // 3. Align bounded child threads to their non-Main parent room's Space.
    "UPDATE rooms \
     SET space_id = ( \
         SELECT p.space_id \
         FROM rooms p \
         WHERE p.id = rooms.parent \
         LIMIT 1 \
     ) \
     WHERE kind = 'bounded' \
       AND parent IS NOT NULL \
       AND parent <> 1 \
       AND EXISTS ( \
           SELECT 1 \
           FROM rooms p \
           JOIN spaces s ON s.id = p.space_id \
           WHERE p.id = rooms.parent \
             AND p.space_id <> rooms.space_id \
       )",
];

#[async_trait::async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in ALIGN_STATEMENTS {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
