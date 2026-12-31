//! Adds columns for sticky `@Bot` speaker, durable device handover, bot appearance, and
//! structured memory provenance attributions:
//! - `configured_agents.avatar` (`TEXT NULL`)
//! - `configured_agents.accent` (`TEXT NULL`)
//! - `rooms.active_speaker_agent_id` (`TEXT NULL`)
//! - `rooms.handover_pending` (`BOOLEAN NOT NULL DEFAULT 0`)
//! - `rooms.handover_note` (`TEXT NULL`)
//! - `messages.recalled_from_json` (`TEXT NULL`)
//!
//! All additions are idempotent (`has_column` checks before `ALTER TABLE`) and reversible in
//! `down()`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{boolean, text_null};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !manager.has_column("configured_agents", "avatar").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(text_null(ConfiguredAgents::Avatar))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("configured_agents", "accent").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(ConfiguredAgents::Table)
                        .add_column(text_null(ConfiguredAgents::Accent))
                        .to_owned(),
                )
                .await?;
        }
        if !manager
            .has_column("rooms", "active_speaker_agent_id")
            .await?
        {
            manager
                .alter_table(
                    Table::alter()
                        .table(Rooms::Table)
                        .add_column(text_null(Rooms::ActiveSpeakerAgentId))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("rooms", "handover_pending").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Rooms::Table)
                        .add_column(boolean(Rooms::HandoverPending).default(false))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("rooms", "handover_note").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Rooms::Table)
                        .add_column(text_null(Rooms::HandoverNote))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("messages", "recalled_from_json").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Messages::Table)
                        .add_column(text_null(Messages::RecalledFromJson))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.has_column("messages", "recalled_from_json").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Messages::Table)
                        .drop_column(Messages::RecalledFromJson)
                        .to_owned(),
                )
                .await?;
        }
        for (col, drop) in [
            (
                "handover_note",
                Table::alter()
                    .table(Rooms::Table)
                    .drop_column(Rooms::HandoverNote)
                    .to_owned(),
            ),
            (
                "handover_pending",
                Table::alter()
                    .table(Rooms::Table)
                    .drop_column(Rooms::HandoverPending)
                    .to_owned(),
            ),
            (
                "active_speaker_agent_id",
                Table::alter()
                    .table(Rooms::Table)
                    .drop_column(Rooms::ActiveSpeakerAgentId)
                    .to_owned(),
            ),
        ] {
            if manager.has_column("rooms", col).await? {
                manager.alter_table(drop).await?;
            }
        }
        for (col, drop) in [
            (
                "accent",
                Table::alter()
                    .table(ConfiguredAgents::Table)
                    .drop_column(ConfiguredAgents::Accent)
                    .to_owned(),
            ),
            (
                "avatar",
                Table::alter()
                    .table(ConfiguredAgents::Table)
                    .drop_column(ConfiguredAgents::Avatar)
                    .to_owned(),
            ),
        ] {
            if manager.has_column("configured_agents", col).await? {
                manager.alter_table(drop).await?;
            }
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum ConfiguredAgents {
    Table,
    Avatar,
    Accent,
}

#[derive(DeriveIden)]
enum Rooms {
    Table,
    ActiveSpeakerAgentId,
    HandoverPending,
    HandoverNote,
}

#[derive(DeriveIden)]
enum Messages {
    Table,
    RecalledFromJson,
}
