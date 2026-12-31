//! Creates `scheduled_messages` for messages scheduled for future delivery, indexed by
//! `(status, deliver_at)` for due sweeps and `(room_id, status, deliver_at)` for per-room lists.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, big_integer_null, big_pk_auto, text, text_null};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

async fn check_foreign_keys(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    let rows = conn
        .query_all_raw(sea_orm::Statement::from_string(
            conn.get_database_backend(),
            "PRAGMA foreign_key_check;",
        ))
        .await?;
    if !rows.is_empty() {
        return Err(DbErr::Custom(format!(
            "PRAGMA foreign_key_check failed with {} violation(s)",
            rows.len()
        )));
    }
    Ok(())
}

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
                    .table(ScheduledMessages::Table)
                    .if_not_exists()
                    .col(big_pk_auto(ScheduledMessages::Id))
                    .col(big_integer(ScheduledMessages::RoomId))
                    .col(text(ScheduledMessages::Text))
                    .col(text(ScheduledMessages::FilesJson).default("[]"))
                    .col(big_integer_null(ScheduledMessages::ReplyTo))
                    .col(text_null(ScheduledMessages::ReplyQuote))
                    .col(text(ScheduledMessages::QuotesJson).default("[]"))
                    .col(big_integer(ScheduledMessages::DeliverAt))
                    .col(text(ScheduledMessages::Status).default("pending"))
                    .col(big_integer(ScheduledMessages::CreatedAt))
                    .col(big_integer(ScheduledMessages::UpdatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .from(ScheduledMessages::Table, ScheduledMessages::RoomId)
                            .to(Rooms::Table, Rooms::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_scheduled_messages_due")
                    .table(ScheduledMessages::Table)
                    .col(ScheduledMessages::Status)
                    .col(ScheduledMessages::DeliverAt)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_scheduled_messages_room")
                    .table(ScheduledMessages::Table)
                    .col(ScheduledMessages::RoomId)
                    .col(ScheduledMessages::Status)
                    .col(ScheduledMessages::DeliverAt)
                    .to_owned(),
            )
            .await?;
        check_foreign_keys(manager.get_connection()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .if_exists()
                    .name("idx_scheduled_messages_room")
                    .table(ScheduledMessages::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .if_exists()
                    .name("idx_scheduled_messages_due")
                    .table(ScheduledMessages::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(
                Table::drop()
                    .table(ScheduledMessages::Table)
                    .if_exists()
                    .to_owned(),
            )
            .await?;
        check_foreign_keys(manager.get_connection()).await
    }
}

#[derive(DeriveIden)]
enum ScheduledMessages {
    Table,
    Id,
    RoomId,
    Text,
    FilesJson,
    ReplyTo,
    ReplyQuote,
    QuotesJson,
    DeliverAt,
    Status,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum Rooms {
    Table,
    Id,
}
