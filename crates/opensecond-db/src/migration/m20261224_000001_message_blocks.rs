//! Structured interactive cards attached to chat messages: `message_blocks` stores each
//! message's ordered blocks (`position`) with JSON payloads (`payload_json`) and cascades on
//! message deletion.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, big_pk_auto, integer, string, text};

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
                    .table(MessageBlocks::Table)
                    .col(big_pk_auto(MessageBlocks::Id))
                    .col(big_integer(MessageBlocks::MessageId))
                    .col(integer(MessageBlocks::Position))
                    .col(string(MessageBlocks::Kind))
                    .col(text(MessageBlocks::PayloadJson))
                    .col(big_integer(MessageBlocks::CreatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .from(MessageBlocks::Table, MessageBlocks::MessageId)
                            .to(Messages::Table, Messages::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_message_blocks_message_pos")
                    .table(MessageBlocks::Table)
                    .col(MessageBlocks::MessageId)
                    .col(MessageBlocks::Position)
                    .unique()
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("idx_message_blocks_message_pos")
                    .table(MessageBlocks::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(MessageBlocks::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum MessageBlocks {
    Table,
    Id,
    MessageId,
    Position,
    Kind,
    PayloadJson,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Messages {
    Table,
    Id,
}
