//! Signed primary-role handover records (`primary_handovers`), so paired clients follow an
//! account's promoted primary seamlessly without re-pairing.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, blob, string};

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
                    .table(PrimaryHandovers::Table)
                    .col(string(PrimaryHandovers::OldMachineId).primary_key())
                    .col(string(PrimaryHandovers::NewMachineId))
                    .col(string(PrimaryHandovers::Account))
                    .col(blob(PrimaryHandovers::OldPublicKey))
                    .col(blob(PrimaryHandovers::NewPublicKey))
                    .col(blob(PrimaryHandovers::OldSignature))
                    .col(blob(PrimaryHandovers::NewSignature))
                    .col(big_integer(PrimaryHandovers::HandoverAt))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("primary_handovers_account")
                    .table(PrimaryHandovers::Table)
                    .col(PrimaryHandovers::Account)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("primary_handovers_new_machine_id")
                    .table(PrimaryHandovers::Table)
                    .col(PrimaryHandovers::NewMachineId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(PrimaryHandovers::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum PrimaryHandovers {
    Table,
    OldMachineId,
    NewMachineId,
    Account,
    OldPublicKey,
    NewPublicKey,
    OldSignature,
    NewSignature,
    HandoverAt,
}
