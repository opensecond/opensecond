//! Multi-account connector routing rules (`connector_routing_rules`).
//!
//! Stores per-connector account selection preferences: ordered `priority_order` (index 0 =
//! default), `reply_uses_original`, `project_defaults` map, and `when_unsure` (`ask` | `default`).

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const CREATE: &str = "CREATE TABLE IF NOT EXISTS connector_routing_rules (
    connector           TEXT    NOT NULL PRIMARY KEY,
    priority_order      TEXT    NOT NULL DEFAULT '[]',
    reply_uses_original INTEGER NOT NULL DEFAULT 1,
    project_defaults    TEXT    NOT NULL DEFAULT '{}',
    when_unsure         TEXT    NOT NULL DEFAULT 'ask' CHECK (when_unsure IN ('ask', 'default')),
    updated_at          INTEGER NOT NULL
)";

const DROP: &str = "DROP TABLE IF EXISTS connector_routing_rules";

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(CREATE).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(DROP).await?;
        Ok(())
    }
}
