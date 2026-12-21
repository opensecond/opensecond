//! iPhones' live activities: the token that starts them on each phone
//! (`live_activity_start_tokens`), and each activity with the token that updates it
//! (`live_activities`).

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const CREATE_START_TOKENS: &str = "CREATE TABLE IF NOT EXISTS live_activity_start_tokens (
    device_id     INTEGER NOT NULL PRIMARY KEY REFERENCES devices (id) ON DELETE CASCADE,
    token         TEXT    NOT NULL,
    env           TEXT    NOT NULL CHECK (env IN ('sandbox', 'production')),
    registered_at INTEGER NOT NULL
)";

const CREATE_ACTIVITIES: &str = "CREATE TABLE IF NOT EXISTS live_activities (
    device_id    INTEGER NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    activity_key TEXT    NOT NULL,
    token        TEXT,
    env          TEXT    NOT NULL CHECK (env IN ('sandbox', 'production')),
    closed       INTEGER NOT NULL DEFAULT 0,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (device_id, activity_key)
)";

const CREATE_INDEX: &str = "CREATE INDEX IF NOT EXISTS idx_live_activities_key
    ON live_activities (activity_key)";

const DROP_ACTIVITIES: &str = "DROP TABLE IF EXISTS live_activities";
const DROP_START_TOKENS: &str = "DROP TABLE IF EXISTS live_activity_start_tokens";

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for sql in [CREATE_START_TOKENS, CREATE_ACTIVITIES, CREATE_INDEX] {
            conn.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for sql in [DROP_ACTIVITIES, DROP_START_TOKENS] {
            conn.execute_unprepared(sql).await?;
        }
        Ok(())
    }
}
