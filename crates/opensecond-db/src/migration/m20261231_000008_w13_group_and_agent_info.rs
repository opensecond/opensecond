//! Schema additions for Group Info briefs, per-member history visibility cutoffs, cross-Space
//! channel guest roles, and Agent Info role/notification fields:
//!
//! - `rooms.group_brief`: nullable editable group brief text.
//! - `rooms.lead_agent_id`: nullable designated group Lead agent id (separate from per-member mode).
//! - `scope_agents.share_past_messages`: integer boolean (default `1` for same-Space members,
//!   backfilled to `0` for guest rows).
//! - `scope_agents.history_cutoff_message_id`: nullable message id captured on join.
//! - `configured_agents.role`: nullable concise role subtitle.
//! - `configured_agents.notification_mode`: `all` | `important` | `muted` (default `'all'`).

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer_null, integer, string, string_null};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !manager.has_column("rooms", "group_brief").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Rooms::Table)
                        .add_column(string_null(Rooms::GroupBrief))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("rooms", "lead_agent_id").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Rooms::Table)
                        .add_column(string_null(Rooms::LeadAgentId))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("scope_agents", "share_past_messages")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ScopeAgents::Table)
                        .add_column(integer(ScopeAgents::SharePastMessages).default(1_i32))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("scope_agents", "history_cutoff_message_id")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ScopeAgents::Table)
                        .add_column(big_integer_null(ScopeAgents::HistoryCutoffMessageId))
                        .to_owned(),
                )
                .await?;
        }
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE scope_agents \
                 SET share_past_messages = 0 \
                 WHERE role IN ('thread_guest', 'channel_guest') \
                   AND share_past_messages <> 0",
            )
            .await?;
        if !manager.has_column("configured_agents", "role").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(string_null(ConfiguredAgents::Role))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("configured_agents", "notification_mode")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(string(ConfiguredAgents::NotificationMode).default("all"))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (table, col, drop) in [
            (
                "configured_agents",
                "notification_mode",
                Table::alter()
                    .table(ConfiguredAgents::Table)
                    .drop_column(ConfiguredAgents::NotificationMode)
                    .to_owned(),
            ),
            (
                "configured_agents",
                "role",
                Table::alter()
                    .table(ConfiguredAgents::Table)
                    .drop_column(ConfiguredAgents::Role)
                    .to_owned(),
            ),
            (
                "scope_agents",
                "history_cutoff_message_id",
                Table::alter()
                    .table(ScopeAgents::Table)
                    .drop_column(ScopeAgents::HistoryCutoffMessageId)
                    .to_owned(),
            ),
            (
                "scope_agents",
                "share_past_messages",
                Table::alter()
                    .table(ScopeAgents::Table)
                    .drop_column(ScopeAgents::SharePastMessages)
                    .to_owned(),
            ),
            (
                "rooms",
                "lead_agent_id",
                Table::alter()
                    .table(Rooms::Table)
                    .drop_column(Rooms::LeadAgentId)
                    .to_owned(),
            ),
            (
                "rooms",
                "group_brief",
                Table::alter()
                    .table(Rooms::Table)
                    .drop_column(Rooms::GroupBrief)
                    .to_owned(),
            ),
        ] {
            if manager.has_column(table, col).await? {
                manager.alter_table(drop).await?;
            }
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Rooms {
    Table,
    GroupBrief,
    LeadAgentId,
}

#[derive(DeriveIden)]
enum ScopeAgents {
    Table,
    SharePastMessages,
    HistoryCutoffMessageId,
}

#[derive(DeriveIden)]
enum ConfiguredAgents {
    Table,
    Role,
    NotificationMode,
}
