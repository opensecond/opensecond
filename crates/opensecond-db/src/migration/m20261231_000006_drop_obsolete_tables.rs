//! Drops verified obsolete 0-row tables with zero active runtime callers:
//!
//! - `party_messages` and `parties` (built-in Parties feature removed);
//! - `plugin_parties_activity` and `plugin_parties_presets` (left over from the deleted
//!   Parties plugin; never created by `SeaORM` migrations, so `down` does not recreate them);
//! - `prefs` (retired after `PrefStore` was replaced by `SettingStore`);
//! - orphaned `plugin_migrations` rows for `plugin_id = 'parties'`.
//!
//! Active tables (`paired_runners`, `runner_codes`, `latest_builds`) are intentionally kept.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{
    big_integer, big_pk_auto, boolean, double, integer, string, string_null, text, text_null,
};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "DROP TABLE IF EXISTS party_messages",
            "DROP TABLE IF EXISTS parties",
            "DROP TABLE IF EXISTS plugin_parties_activity",
            "DROP TABLE IF EXISTS plugin_parties_presets",
            "DROP TABLE IF EXISTS prefs",
            "DELETE FROM plugin_migrations WHERE plugin_id = 'parties'",
        ] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Prefs::Table)
                    .if_not_exists()
                    .col(string(Prefs::Key).primary_key())
                    .col(text(Prefs::Value))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(Parties::Table)
                    .if_not_exists()
                    .col(big_pk_auto(Parties::Id))
                    .col(text(Parties::Title))
                    .col(text(Parties::Topic))
                    .col(string(Parties::Status))
                    .col(text_null(Parties::Why))
                    .col(text(Parties::Personas))
                    .col(integer(Parties::Turns).default(0))
                    .col(integer(Parties::MaxTurns))
                    .col(big_integer(Parties::Tokens).default(0))
                    .col(big_integer(Parties::MaxTokens))
                    .col(double(Parties::Cost).default(0.0))
                    .col(big_integer(Parties::Created))
                    .col(big_integer(Parties::Updated))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(PartyMessages::Table)
                    .if_not_exists()
                    .col(big_pk_auto(PartyMessages::Id))
                    .col(big_integer(PartyMessages::Party))
                    .col(string(PartyMessages::Who))
                    .col(text(PartyMessages::Name))
                    .col(string(PartyMessages::Kind))
                    .col(text(PartyMessages::Text))
                    .col(string_null(PartyMessages::Model))
                    .col(big_integer(PartyMessages::Tokens).default(0))
                    .col(double(PartyMessages::Cost).default(0.0))
                    .col(boolean(PartyMessages::Cut).default(false))
                    .col(big_integer(PartyMessages::At))
                    .foreign_key(
                        ForeignKey::create()
                            .from(PartyMessages::Table, PartyMessages::Party)
                            .to(Parties::Table, Parties::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("party_messages_party")
                    .if_not_exists()
                    .table(PartyMessages::Table)
                    .col(PartyMessages::Party)
                    .col(PartyMessages::Id)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Prefs {
    Table,
    Key,
    Value,
}

#[derive(DeriveIden)]
enum Parties {
    Table,
    Id,
    Title,
    Topic,
    Status,
    Why,
    Personas,
    Turns,
    MaxTurns,
    Tokens,
    MaxTokens,
    Cost,
    Created,
    Updated,
}

#[derive(DeriveIden)]
enum PartyMessages {
    Table,
    Id,
    Party,
    Who,
    Name,
    Kind,
    Text,
    Model,
    Tokens,
    Cost,
    Cut,
    At,
}
