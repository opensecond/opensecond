//! `agent_brains` keeps a second target: the one of the threads and task runs an agent starts
//! (`work_json`, `work_options_json`), whether a turn the server's own event started runs at
//! low effort (`low_effort_events`), and whether the agent stays locked to its selected provider
//! (`strict_provider`). A row from before has none and behaves as it did.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const UP: [&str; 4] = [
    "ALTER TABLE agent_brains ADD COLUMN work_json TEXT",
    "ALTER TABLE agent_brains ADD COLUMN work_options_json TEXT NOT NULL DEFAULT '{}'",
    "ALTER TABLE agent_brains ADD COLUMN low_effort_events INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE agent_brains ADD COLUMN strict_provider INTEGER NOT NULL DEFAULT 0",
];

const DOWN: [&str; 4] = [
    "ALTER TABLE agent_brains DROP COLUMN strict_provider",
    "ALTER TABLE agent_brains DROP COLUMN low_effort_events",
    "ALTER TABLE agent_brains DROP COLUMN work_options_json",
    "ALTER TABLE agent_brains DROP COLUMN work_json",
];

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for sql in UP {
            manager.get_connection().execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for sql in DOWN {
            manager.get_connection().execute_unprepared(sql).await?;
        }
        Ok(())
    }
}
