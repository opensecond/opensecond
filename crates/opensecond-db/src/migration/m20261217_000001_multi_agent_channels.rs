//! Multi-agent Channels (ADR 0045, Phase 5).
//!
//! - `rooms` gains `space_id` (every existing room is backfilled to the Personal Space),
//!   `visibility` (`public` or `private`; Main and each configured agent's own room are
//!   private, as ADR 0045 Section 1 maps them) and `kind` (`ongoing`, or `bounded` for every
//!   room with a task). The table keeps its name; its `parent` and `task` columns already link a
//!   bounded Scope to its parent and its task.
//! - `scope_agents`: a Scope's roster, each Agent with its participation mode (`active`,
//!   `listen` or `mention`), its lane policy and its role (`member`, or `thread_guest` in one
//!   bounded Scope).
//! - `agent_cursors`: the last message each Agent's session was shown in each Scope.
//! - `message_hops`: which Agent wrote a message and its hop count, for the loop guard.
//! - `scope_stars`: each user's starred Scopes.
//! - `external_connections`: people from outside a Space let into one of its Scopes.
//! - `configured_agents.session_scope`: `per_channel` (the default) or `per_agent`.
//!
//! Every step has its reverse in `down`, so the migration goes down and up again cleanly.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{
    big_integer, big_integer_null, big_pk_auto, integer, string, string_null,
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
        rooms_up(manager).await?;
        manager
            .alter_table(
                Table::alter()
                    .table(ConfiguredAgents::Table)
                    .add_column(string(ConfiguredAgents::SessionScope).default("per_channel"))
                    .to_owned(),
            )
            .await?;
        tables_up(manager).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (table, index) in INDEXES.iter().rev() {
            manager
                .drop_index(
                    Index::drop()
                        .name(*index)
                        .table(Alias::new(*table))
                        .to_owned(),
                )
                .await?;
        }
        for table in [
            Alias::new("external_connections"),
            Alias::new("scope_stars"),
            Alias::new("message_hops"),
            Alias::new("agent_cursors"),
            Alias::new("scope_agents"),
        ] {
            manager
                .drop_table(Table::drop().table(table).to_owned())
                .await?;
        }
        manager
            .alter_table(
                Table::alter()
                    .table(ConfiguredAgents::Table)
                    .drop_column(ConfiguredAgents::SessionScope)
                    .to_owned(),
            )
            .await?;
        // SQLite takes one column change per statement.
        for column in [Rooms::Kind, Rooms::Visibility, Rooms::SpaceId] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Rooms::Table)
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}

/// Every index the migration makes, as `(table, name)`, in the order `up` makes them.
const INDEXES: [(&str, &str); 4] = [
    ("rooms", "idx_rooms_space"),
    ("scope_agents", "idx_scope_agents_agent"),
    ("scope_stars", "idx_scope_stars_scope"),
    ("external_connections", "idx_external_connections_scope"),
];

async fn rooms_up(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    // SQLite takes one column change per statement. Each column has a default, so existing rows
    // are filled: every room is in the Personal Space (1), public and ongoing.
    for column in [
        big_integer(Rooms::SpaceId).default(1),
        string(Rooms::Visibility).default("public"),
        string(Rooms::Kind).default("ongoing"),
    ] {
        manager
            .alter_table(
                Table::alter()
                    .table(Rooms::Table)
                    .add_column(column)
                    .to_owned(),
            )
            .await?;
    }
    // A room with a task is that task's bounded Scope.
    manager
        .exec_stmt(
            Query::update()
                .table(Rooms::Table)
                .value(Rooms::Kind, "bounded")
                .and_where(Expr::col(Rooms::Task).is_not_null())
                .to_owned(),
        )
        .await?;
    // Main is the Personal Space's private home Channel; a configured agent's own room is its
    // private direct Channel.
    manager
        .exec_stmt(
            Query::update()
                .table(Rooms::Table)
                .value(Rooms::Visibility, "private")
                .cond_where(
                    Cond::any().add(Expr::col(Rooms::Id).eq(1)).add(
                        Expr::col(Rooms::Id).in_subquery(
                            Query::select()
                                .column(ConfiguredAgents::RoomId)
                                .from(ConfiguredAgents::Table)
                                .to_owned(),
                        ),
                    ),
                )
                .to_owned(),
        )
        .await?;
    manager
        .create_index(
            Index::create()
                .name(INDEXES[0].1)
                .table(Rooms::Table)
                .col(Rooms::SpaceId)
                .to_owned(),
        )
        .await
}

#[expect(
    clippy::too_many_lines,
    reason = "the five new tables and their indexes, each spelled out once"
)]
async fn tables_up(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    manager
        .create_table(
            Table::create()
                .table(ScopeAgents::Table)
                .col(big_integer(ScopeAgents::ScopeId))
                .col(string(ScopeAgents::Agent))
                .col(string(ScopeAgents::Mode))
                .col(string(ScopeAgents::LanePolicy).default("per_channel"))
                .col(string(ScopeAgents::Role).default("member"))
                .col(string_null(ScopeAgents::AddedBy))
                .col(big_integer(ScopeAgents::AddedAt))
                .primary_key(
                    Index::create()
                        .col(ScopeAgents::ScopeId)
                        .col(ScopeAgents::Agent),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(ScopeAgents::Table, ScopeAgents::ScopeId)
                        .to(Rooms::Table, Rooms::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
    manager
        .create_index(
            Index::create()
                .name(INDEXES[1].1)
                .table(ScopeAgents::Table)
                .col(ScopeAgents::Agent)
                .to_owned(),
        )
        .await?;
    manager
        .create_table(
            Table::create()
                .table(AgentCursors::Table)
                .col(big_integer(AgentCursors::ScopeId))
                .col(string(AgentCursors::Agent))
                .col(big_integer(AgentCursors::LastSeenMsgId))
                .col(big_integer(AgentCursors::UpdatedAt))
                .primary_key(
                    Index::create()
                        .col(AgentCursors::ScopeId)
                        .col(AgentCursors::Agent),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(AgentCursors::Table, AgentCursors::ScopeId)
                        .to(Rooms::Table, Rooms::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
    manager
        .create_table(
            Table::create()
                .table(MessageHops::Table)
                .col(big_integer(MessageHops::MessageId).primary_key())
                .col(string(MessageHops::Agent))
                .col(integer(MessageHops::Hop))
                .foreign_key(
                    ForeignKey::create()
                        .from(MessageHops::Table, MessageHops::MessageId)
                        .to(Messages::Table, Messages::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
    manager
        .create_table(
            Table::create()
                .table(ScopeStars::Table)
                .col(string(ScopeStars::User))
                .col(big_integer(ScopeStars::ScopeId))
                .col(big_integer(ScopeStars::StarredAt))
                .primary_key(
                    Index::create()
                        .col(ScopeStars::User)
                        .col(ScopeStars::ScopeId),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(ScopeStars::Table, ScopeStars::ScopeId)
                        .to(Rooms::Table, Rooms::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
    manager
        .create_index(
            Index::create()
                .name(INDEXES[2].1)
                .table(ScopeStars::Table)
                .col(ScopeStars::ScopeId)
                .to_owned(),
        )
        .await?;
    manager
        .create_table(
            Table::create()
                .table(ExternalConnections::Table)
                .col(big_pk_auto(ExternalConnections::Id))
                .col(big_integer(ExternalConnections::SpaceId))
                .col(big_integer(ExternalConnections::ScopeId))
                .col(string(ExternalConnections::Address))
                .col(string_null(ExternalConnections::Name))
                .col(string(ExternalConnections::Role))
                .col(string_null(ExternalConnections::InvitedBy))
                .col(big_integer(ExternalConnections::CreatedAt))
                .col(big_integer_null(ExternalConnections::RevokedAt))
                .foreign_key(
                    ForeignKey::create()
                        .from(ExternalConnections::Table, ExternalConnections::ScopeId)
                        .to(Rooms::Table, Rooms::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
    manager
        .create_index(
            Index::create()
                .name(INDEXES[3].1)
                .table(ExternalConnections::Table)
                .col(ExternalConnections::ScopeId)
                .to_owned(),
        )
        .await
}

#[derive(DeriveIden)]
enum Rooms {
    Table,
    Id,
    Task,
    SpaceId,
    Visibility,
    Kind,
}

#[derive(DeriveIden)]
enum Messages {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum ConfiguredAgents {
    Table,
    RoomId,
    SessionScope,
}

#[derive(DeriveIden)]
enum ScopeAgents {
    Table,
    ScopeId,
    Agent,
    Mode,
    LanePolicy,
    Role,
    AddedBy,
    AddedAt,
}

#[derive(DeriveIden)]
enum AgentCursors {
    Table,
    ScopeId,
    Agent,
    LastSeenMsgId,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum MessageHops {
    Table,
    MessageId,
    Agent,
    Hop,
}

#[derive(DeriveIden)]
enum ScopeStars {
    Table,
    User,
    ScopeId,
    StarredAt,
}

#[derive(DeriveIden)]
enum ExternalConnections {
    Table,
    Id,
    SpaceId,
    ScopeId,
    Address,
    Name,
    Role,
    InvitedBy,
    CreatedAt,
    RevokedAt,
}
