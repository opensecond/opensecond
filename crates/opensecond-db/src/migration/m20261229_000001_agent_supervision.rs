//! Persisted agent supervision hierarchy, budgets, visibility, and escalation policy:
//!
//! - `configured_agents.reports_to`: nullable manager agent id (`NULL` = reports to owner / Home).
//! - `configured_agents.budget_limit_cents`: nullable USD cents cap (`NULL` = uncapped).
//! - `configured_agents.budget_spent_cents`: accumulated own spend in USD cents (default `0`).
//! - `configured_agents.visibility_mode`: `auto` | `home_direct` | `team_drawer` (default `auto`).
//! - `configured_agents.escalation_policy`: `one_hop` | `direct_owner` | `manager_only`
//!   (default `one_hop`).
//! - `configured_agents.escalation_note`: nullable concise escalation summary awaiting owner review.
//! - `idx_configured_agents_reports_to`: index for hierarchy lookups and delete guards.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, big_integer_null, string, string_null};

const INDEX_REPORTS_TO: &str = "idx_configured_agents_reports_to";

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
            .has_column("configured_agents", "reports_to")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(string_null(ConfiguredAgents::ReportsTo))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("configured_agents", "budget_limit_cents")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(big_integer_null(ConfiguredAgents::BudgetLimitCents))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("configured_agents", "budget_spent_cents")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(big_integer(ConfiguredAgents::BudgetSpentCents).default(0_i64))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("configured_agents", "visibility_mode")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(string(ConfiguredAgents::VisibilityMode).default("auto"))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("configured_agents", "escalation_policy")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(string(ConfiguredAgents::EscalationPolicy).default("one_hop"))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("configured_agents", "escalation_note")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(string_null(ConfiguredAgents::EscalationNote))
                        .to_owned(),
                )
                .await?;
        }

        manager
            .create_index(
                Index::create()
                    .name(INDEX_REPORTS_TO)
                    .if_not_exists()
                    .table(ConfiguredAgents::Table)
                    .col(ConfiguredAgents::ReportsTo)
                    .to_owned(),
            )
            .await?;

        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE configured_agents \
                 SET reports_to = NULL, visibility_mode = 'auto', escalation_policy = 'one_hop', \
                     escalation_note = NULL \
                 WHERE id = 'main'",
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .if_exists()
                    .name(INDEX_REPORTS_TO)
                    .table(ConfiguredAgents::Table)
                    .to_owned(),
            )
            .await?;

        for (col, iden) in [
            ("escalation_note", ConfiguredAgents::EscalationNote),
            ("escalation_policy", ConfiguredAgents::EscalationPolicy),
            ("visibility_mode", ConfiguredAgents::VisibilityMode),
            ("budget_spent_cents", ConfiguredAgents::BudgetSpentCents),
            ("budget_limit_cents", ConfiguredAgents::BudgetLimitCents),
            ("reports_to", ConfiguredAgents::ReportsTo),
        ] {
            if manager.has_column("configured_agents", col).await? {
                manager
                    .alter_table(
                        Table::alter()
                            .table(ConfiguredAgents::Table)
                            .drop_column(iden)
                            .to_owned(),
                    )
                    .await?;
            }
        }

        Ok(())
    }
}

#[derive(DeriveIden)]
enum ConfiguredAgents {
    Table,
    ReportsTo,
    BudgetLimitCents,
    BudgetSpentCents,
    VisibilityMode,
    EscalationPolicy,
    EscalationNote,
}
