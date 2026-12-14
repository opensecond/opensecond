//! Spaces (ADR 0045): `spaces`, each with an optional home Channel, seeded with the Personal
//! Space (id 1), whose home Channel is Main (room 1).

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, big_integer_null, big_pk_auto, string};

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
                    .table(Spaces::Table)
                    .col(big_pk_auto(Spaces::Id))
                    .col(string(Spaces::Name))
                    .col(string(Spaces::Kind))
                    .col(big_integer_null(Spaces::HomeRoomId))
                    .col(big_integer(Spaces::CreatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .from(Spaces::Table, Spaces::HomeRoomId)
                            .to(Rooms::Table, Rooms::Id)
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await?;
        // A Channel is the home of one Space at most.
        manager
            .create_index(
                Index::create()
                    .name("idx_spaces_home_room")
                    .table(Spaces::Table)
                    .col(Spaces::HomeRoomId)
                    .unique()
                    .to_owned(),
            )
            .await?;
        let now = jiff::Timestamp::now().as_millisecond();
        manager
            .exec_stmt(
                Query::insert()
                    .into_table(Spaces::Table)
                    .columns([
                        Spaces::Id,
                        Spaces::Name,
                        Spaces::Kind,
                        Spaces::HomeRoomId,
                        Spaces::CreatedAt,
                    ])
                    .values([
                        1.into(),
                        "Personal".into(),
                        "personal".into(),
                        1.into(),
                        now.into(),
                    ])
                    .map_err(|error| DbErr::Migration(error.to_string()))?
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("idx_spaces_home_room")
                    .table(Spaces::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(Spaces::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Spaces {
    Table,
    Id,
    Name,
    Kind,
    HomeRoomId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Rooms {
    Table,
    Id,
}
