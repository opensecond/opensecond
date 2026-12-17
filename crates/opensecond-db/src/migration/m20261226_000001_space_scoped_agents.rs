//! Space-scoped Agents (ADR 0047 Pillar 1):
//!
//! - `configured_agents.home_space`: owning Space id (`1` = Personal Space by default).
//! - `configured_agents.principal_kind`: `internal_specialist` (default) or `external_principal`.
//! - `idx_configured_agents_home_space`: index for Space-filtered Agent queries.
//! - Idempotent backfill for pre-existing Agents:
//!   - derive `home_space` from their room's `rooms.space_id` (falling back to `1`);
//!   - keep `main` pinned to Personal Space (`1`) and `internal_specialist`;
//!   - classify non-`main` Agents residing in an `agent`-kind Space as `external_principal`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, string};

const INDEX_HOME_SPACE: &str = "idx_configured_agents_home_space";

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !manager
            .has_column("configured_agents", "home_space")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(big_integer(ConfiguredAgents::HomeSpace).default(1_i64))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("configured_agents", "principal_kind")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(
                            string(ConfiguredAgents::PrincipalKind).default("internal_specialist"),
                        )
                        .to_owned(),
                )
                .await?;
        }

        manager
            .create_index(
                Index::create()
                    .name(INDEX_HOME_SPACE)
                    .if_not_exists()
                    .table(ConfiguredAgents::Table)
                    .col(ConfiguredAgents::HomeSpace)
                    .to_owned(),
            )
            .await?;

        let conn = manager.get_connection();
        for sql in [
            "UPDATE configured_agents \
             SET home_space = COALESCE( \
                 (SELECT s.id \
                  FROM rooms r \
                  JOIN spaces s ON s.id = r.space_id \
                  WHERE r.id = configured_agents.room_id), \
                 1 \
             ) \
             WHERE id <> 'main'",
            "UPDATE configured_agents \
             SET home_space = 1, principal_kind = 'internal_specialist' \
             WHERE id = 'main'",
            "UPDATE configured_agents \
             SET principal_kind = 'external_principal' \
             WHERE id <> 'main' \
               AND home_space IN (SELECT id FROM spaces WHERE kind = 'agent')",
        ] {
            conn.execute_unprepared(sql).await?;
        }

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .if_exists()
                    .name(INDEX_HOME_SPACE)
                    .table(ConfiguredAgents::Table)
                    .to_owned(),
            )
            .await?;

        if manager
            .has_column("configured_agents", "principal_kind")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .drop_column(ConfiguredAgents::PrincipalKind)
                        .to_owned(),
                )
                .await?;
        }

        if manager
            .has_column("configured_agents", "home_space")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .drop_column(ConfiguredAgents::HomeSpace)
                        .to_owned(),
                )
                .await?;
        }

        Ok(())
    }
}

#[derive(DeriveIden)]
enum ConfiguredAgents {
    Table,
    HomeSpace,
    PrincipalKind,
}
