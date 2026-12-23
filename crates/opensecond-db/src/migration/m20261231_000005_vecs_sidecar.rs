//! Sidecar vector index schema (`vecs.db` beside the server's database), applied by
//! [`super::VecsMigrator`] rather than the main database migrator.
//!
//! Keeping vectors in a dedicated SQLite file isolates large blob I/O, page cache, mmap, and
//! `VACUUM` operations from hot operational tables in `opensecond.db`, while `idx_vecs_id` lets
//! id-only scans (`vector_ids`, `count`) traverse a compact covering index instead of blob pages.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, blob};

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
                    .table(Vecs::Table)
                    .if_not_exists()
                    .col(big_integer(Vecs::Id).primary_key())
                    .col(blob(Vecs::V))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_vecs_id")
                    .table(Vecs::Table)
                    .if_not_exists()
                    .col(Vecs::Id)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("idx_vecs_id")
                    .table(Vecs::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(Vecs::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Vecs {
    Table,
    Id,
    V,
}
