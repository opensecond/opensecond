//! The prefix ledger (`prefix_ledger`, ADR 0045 Section 5): one row per live agent session,
//! keyed by the engine's own session id. It keeps the exact system prompt bytes the session
//! was started with (replayed on every resume, so the prompt cache survives restarts) and what
//! the session has been shown of the changing state (profile, rules, channels and cards), so
//! each change reaches it once, as a delta.
//!
//! A new table only: existing databases gain it empty, and sessions without a row are treated
//! as new to the ledger.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, string, text, text_null};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(PrefixLedger::Table)
                    .if_not_exists()
                    .col(string(PrefixLedger::SessionId).primary_key())
                    .col(string(PrefixLedger::Engine))
                    .col(string(PrefixLedger::Agent))
                    .col(string(PrefixLedger::Lane))
                    .col(big_integer(PrefixLedger::PrefixEpoch))
                    .col(string(PrefixLedger::PrefixSha256))
                    .col(text(PrefixLedger::PrefixText))
                    .col(text_null(PrefixLedger::SeenProfile))
                    .col(text_null(PrefixLedger::SeenRules))
                    .col(text_null(PrefixLedger::SeenChannels))
                    .col(text_null(PrefixLedger::SeenCards))
                    .col(big_integer(PrefixLedger::CreatedAt))
                    .col(big_integer(PrefixLedger::UpdatedAt))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_prefix_ledger_lane")
                    .table(PrefixLedger::Table)
                    .col(PrefixLedger::Lane)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("idx_prefix_ledger_lane")
                    .table(PrefixLedger::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(PrefixLedger::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum PrefixLedger {
    Table,
    SessionId,
    Engine,
    Agent,
    Lane,
    PrefixEpoch,
    #[sea_orm(iden = "prefix_sha256")]
    PrefixSha256,
    PrefixText,
    SeenProfile,
    SeenRules,
    SeenChannels,
    SeenCards,
    CreatedAt,
    UpdatedAt,
}
