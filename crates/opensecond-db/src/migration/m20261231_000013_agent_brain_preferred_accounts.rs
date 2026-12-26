//! Adds `preferred_accounts_json` to `agent_brains` so agents persist per-Space preferred
//! provider accounts (or explicit Automatic balancing) independently per Space.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::text;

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
            .has_column("agent_brains", "preferred_accounts_json")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(AgentBrains::Table)
                        .add_column(text(AgentBrains::PreferredAccountsJson).default("[]"))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager
            .has_column("agent_brains", "preferred_accounts_json")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(AgentBrains::Table)
                        .drop_column(AgentBrains::PreferredAccountsJson)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum AgentBrains {
    Table,
    PreferredAccountsJson,
}
