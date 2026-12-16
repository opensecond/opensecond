//! Result rounds and history-line kinds.
//!
//! - `artifacts` gains `round` (the numbered batch of results it came in, from 1; none for a
//!   result attached before rounds, or one that is not a picture or a video batch),
//!   `round_label` (a short name for its round) and `position` (its place in its batch, from 0,
//!   in the order the work gave them).
//! - `issue_events` gains `kind` (`trace`, `checkpoint`, `message` or `ask`: where the apps show
//!   the line; none for a line written before kinds) and `round` (the result round the line
//!   published).
//!
//! Every column is nullable or has a default, so existing rows keep reading as before. Every
//! step has its reverse in `down`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer_null, integer, text_null};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // SQLite takes one column change per statement.
        manager
            .alter_table(
                Table::alter()
                    .table(Artifacts::Table)
                    .add_column(big_integer_null(Artifacts::Round))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Artifacts::Table)
                    .add_column(text_null(Artifacts::RoundLabel))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Artifacts::Table)
                    .add_column(integer(Artifacts::Position).default(0))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(IssueEvents::Table)
                    .add_column(text_null(IssueEvents::Kind))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(IssueEvents::Table)
                    .add_column(big_integer_null(IssueEvents::Round))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in [IssueEvents::Round, IssueEvents::Kind] {
            manager
                .alter_table(
                    Table::alter()
                        .table(IssueEvents::Table)
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        for column in [Artifacts::Position, Artifacts::RoundLabel, Artifacts::Round] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Artifacts::Table)
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Artifacts {
    Table,
    Round,
    RoundLabel,
    Position,
}

#[derive(DeriveIden)]
enum IssueEvents {
    Table,
    Kind,
    Round,
}
