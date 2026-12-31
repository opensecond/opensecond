//! Creates `room_compute_overrides` for per-room compute overrides (`device`, `instance_id`,
//! `driver`, `model`, `options_json`, `mode`) with cascade delete when a room is removed.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, text, text_null};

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
                    .table(RoomComputeOverrides::Table)
                    .if_not_exists()
                    .col(big_integer(RoomComputeOverrides::RoomId).primary_key())
                    .col(text(RoomComputeOverrides::Device))
                    .col(text(RoomComputeOverrides::InstanceId))
                    .col(text(RoomComputeOverrides::Driver))
                    .col(text(RoomComputeOverrides::Model))
                    .col(text(RoomComputeOverrides::OptionsJson).default("{}"))
                    .col(text_null(RoomComputeOverrides::Mode))
                    .col(big_integer(RoomComputeOverrides::UpdatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .from(RoomComputeOverrides::Table, RoomComputeOverrides::RoomId)
                            .to(Rooms::Table, Rooms::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        check_foreign_keys(manager.get_connection()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(RoomComputeOverrides::Table)
                    .if_exists()
                    .to_owned(),
            )
            .await?;
        check_foreign_keys(manager.get_connection()).await
    }
}

#[derive(DeriveIden)]
enum RoomComputeOverrides {
    Table,
    RoomId,
    Device,
    InstanceId,
    Driver,
    Model,
    OptionsJson,
    Mode,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum Rooms {
    Table,
    Id,
}
