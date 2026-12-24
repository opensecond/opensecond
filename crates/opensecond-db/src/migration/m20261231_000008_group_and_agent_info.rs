//! Schema additions for Group Info briefs (versioned + author-tracked), per-member history
//! visibility cutoffs, cross-Space channel guest roles, durable guest lease flags, and Agent Info
//! role/notification fields:
//!
//! - `rooms.group_brief`: nullable editable group brief text.
//! - `rooms.group_brief_version`: integer version counter (default `0`, incremented on edit).
//! - `rooms.group_brief_updated_by`: nullable author id of the last brief edit.
//! - `rooms.lead_agent_id`: nullable designated group Lead agent id (separate from per-member mode).
//! - `scope_agents.share_past_messages`: integer boolean (default `1` for same-Space members,
//!   backfilled once when adding the column to `0` for pre-existing guest rows).
//! - `scope_agents.history_cutoff_message_id`: nullable message id captured on join.
//! - `configured_agents.role`: nullable concise role subtitle.
//! - `configured_agents.notification_mode`: `all` | `important` | `muted` (default `'all'`).
//! - `execution_token_leases.is_guest`: integer boolean (default `0`) preserving guest status
//!   across server restarts.
//! - `messages.author_is_guest`: integer boolean (default `0`) preserving guest authorship
//!   provenance even after a guest is removed from the room roster.
//!
//! On `down()`, any `scope_agents.role = 'channel_guest'` rows are mapped losslessly to
//! `'thread_guest'` so pre-migration `ScopeRole::parse` continues to parse every roster row.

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
    #[expect(
        clippy::too_many_lines,
        reason = "sequential idempotent additive schema alterations with guarded guest backfill"
    )]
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
        if !manager.has_column("rooms", "group_brief_version").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Rooms::Table)
                        .add_column(integer(Rooms::GroupBriefVersion).default(0_i32))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("rooms", "group_brief_updated_by")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(Rooms::Table)
                        .add_column(string_null(Rooms::GroupBriefUpdatedBy))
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
            // Backfill ONLY once when the column is first created so re-running up() never
            // resets host-approved share_past_messages = 1 back to 0.
            manager
                .get_connection()
                .execute_unprepared(
                    "UPDATE scope_agents \
                     SET share_past_messages = 0 \
                     WHERE role IN ('thread_guest', 'channel_guest') \
                       AND share_past_messages <> 0",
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
        if !manager
            .has_column("execution_token_leases", "is_guest")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(ExecutionTokenLeases::Table)
                        .add_column(integer(ExecutionTokenLeases::IsGuest).default(0_i32))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("messages", "author_is_guest").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Messages::Table)
                        .add_column(integer(Messages::AuthorIsGuest).default(0_i32))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Keep roster rows parseable by pre-migration ScopeRole::parse without dropping members.
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE scope_agents SET role = 'thread_guest' WHERE role = 'channel_guest'",
            )
            .await?;
        for (table, col, drop) in [
            (
                "messages",
                "author_is_guest",
                Table::alter()
                    .table(Messages::Table)
                    .drop_column(Messages::AuthorIsGuest)
                    .to_owned(),
            ),
            (
                "execution_token_leases",
                "is_guest",
                Table::alter()
                    .table(ExecutionTokenLeases::Table)
                    .drop_column(ExecutionTokenLeases::IsGuest)
                    .to_owned(),
            ),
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
                "group_brief_updated_by",
                Table::alter()
                    .table(Rooms::Table)
                    .drop_column(Rooms::GroupBriefUpdatedBy)
                    .to_owned(),
            ),
            (
                "rooms",
                "group_brief_version",
                Table::alter()
                    .table(Rooms::Table)
                    .drop_column(Rooms::GroupBriefVersion)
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
    GroupBriefVersion,
    GroupBriefUpdatedBy,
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

#[derive(DeriveIden)]
enum ExecutionTokenLeases {
    Table,
    IsGuest,
}

#[derive(DeriveIden)]
enum Messages {
    Table,
    AuthorIsGuest,
}
