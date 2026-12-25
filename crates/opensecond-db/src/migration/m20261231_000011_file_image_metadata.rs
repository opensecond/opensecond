//! Adds nullable image metadata columns (`width`, `height`, `thumbhash`) to `files` so uploaded
//! images carry intrinsic dimensions and compact placeholders for instant frame-0 layout.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{integer_null, string_null};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !manager.has_column("files", "width").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Files::Table)
                        .add_column(integer_null(Files::Width))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("files", "height").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Files::Table)
                        .add_column(integer_null(Files::Height))
                        .to_owned(),
                )
                .await?;
        }
        if !manager.has_column("files", "thumbhash").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Files::Table)
                        .add_column(string_null(Files::Thumbhash))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (col, drop) in [
            (
                "thumbhash",
                Table::alter()
                    .table(Files::Table)
                    .drop_column(Files::Thumbhash)
                    .to_owned(),
            ),
            (
                "height",
                Table::alter()
                    .table(Files::Table)
                    .drop_column(Files::Height)
                    .to_owned(),
            ),
            (
                "width",
                Table::alter()
                    .table(Files::Table)
                    .drop_column(Files::Width)
                    .to_owned(),
            ),
        ] {
            if manager.has_column("files", col).await? {
                manager.alter_table(drop).await?;
            }
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Files {
    Table,
    Width,
    Height,
    Thumbhash,
}
