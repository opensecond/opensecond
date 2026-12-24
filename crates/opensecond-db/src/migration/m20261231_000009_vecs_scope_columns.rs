//! Adds `(space_id, room_id)` ownership columns and a composite index to `vecs` in the
//! sidecar `vecs.db` database so vector similarity searches pre-filter by scope before top-k
//! scoring and ranking.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::big_integer_null;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !manager.has_column("vecs", "space_id").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Vecs::Table)
                        .add_column(big_integer_null(Vecs::SpaceId))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("vecs", "room_id").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Vecs::Table)
                        .add_column(big_integer_null(Vecs::RoomId))
                        .to_owned(),
                )
                .await?;
        }
        manager
            .create_index(
                Index::create()
                    .name("idx_vecs_space_room")
                    .table(Vecs::Table)
                    .if_not_exists()
                    .col(Vecs::SpaceId)
                    .col(Vecs::RoomId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.has_index("vecs", "idx_vecs_space_room").await? {
            manager
                .drop_index(
                    Index::drop()
                        .name("idx_vecs_space_room")
                        .table(Vecs::Table)
                        .to_owned(),
                )
                .await?;
        }
        for (col, drop) in [
            (
                "room_id",
                Table::alter()
                    .table(Vecs::Table)
                    .drop_column(Vecs::RoomId)
                    .to_owned(),
            ),
            (
                "space_id",
                Table::alter()
                    .table(Vecs::Table)
                    .drop_column(Vecs::SpaceId)
                    .to_owned(),
            ),
        ] {
            if manager.has_column("vecs", col).await? {
                manager.alter_table(drop).await?;
            }
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Vecs {
    Table,
    SpaceId,
    RoomId,
}
