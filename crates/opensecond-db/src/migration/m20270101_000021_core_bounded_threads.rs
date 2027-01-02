//! Promotes Core bounded-thread DRI, lease fence, settlement, and delegation metadata into a
//! 1:1 `room_threads` table (`room_id -> rooms(id) ON DELETE CASCADE`) so bounded Threads
//! (`POST /api/threads`) operate independently of `thread_work` / `tasks`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, big_integer_null, integer, text, text_null};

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
#[expect(
    clippy::too_many_lines,
    reason = "creates room_threads table, indexes, and idempotent backfill in one migration"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(RoomThreads::Table)
                    .if_not_exists()
                    .col(big_integer(RoomThreads::RoomId).primary_key())
                    .col(text(RoomThreads::AssigneeKind).default("agent"))
                    .col(text_null(RoomThreads::AssigneeAgentId))
                    .col(big_integer(RoomThreads::FenceToken).default(1))
                    .col(big_integer_null(RoomThreads::SettledAt))
                    .col(text_null(RoomThreads::DelegatedByAgentId))
                    .col(big_integer_null(RoomThreads::RootThreadId))
                    .col(integer(RoomThreads::DelegationDepth).default(0))
                    .col(text_null(RoomThreads::DelegationState))
                    .col(text_null(RoomThreads::FanoutGroupId))
                    .col(text(RoomThreads::RollupPolicy).default("on_all_siblings_terminal"))
                    .col(big_integer_null(RoomThreads::ChildRollupNotifiedAt))
                    .col(big_integer_null(RoomThreads::BudgetAllocatedCents))
                    .col(big_integer(RoomThreads::BudgetSpentCents).default(0))
                    .col(big_integer(RoomThreads::UpdatedAt).default(0))
                    .foreign_key(
                        ForeignKey::create()
                            .from(RoomThreads::Table, RoomThreads::RoomId)
                            .to(Rooms::Table, Rooms::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(RoomThreads::Table, RoomThreads::AssigneeAgentId)
                            .to(ConfiguredAgents::Table, ConfiguredAgents::Id)
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(RoomThreads::Table, RoomThreads::RootThreadId)
                            .to(Rooms::Table, Rooms::Id)
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_room_threads_assignee")
                    .table(RoomThreads::Table)
                    .col(RoomThreads::AssigneeAgentId)
                    .col(RoomThreads::DelegationState)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_room_threads_root")
                    .table(RoomThreads::Table)
                    .col(RoomThreads::RootThreadId)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_room_threads_fanout")
                    .table(RoomThreads::Table)
                    .col(RoomThreads::FanoutGroupId)
                    .to_owned(),
            )
            .await?;

        let conn = manager.get_connection();
        let backend = conn.get_database_backend();

        // Backfill from existing `thread_work` rows when the legacy table exists.
        if manager.has_table("thread_work").await? {
            conn.execute_raw(sea_orm::Statement::from_string(
                backend,
                "INSERT OR IGNORE INTO room_threads (
                    room_id,
                    assignee_kind,
                    assignee_agent_id,
                    fence_token,
                    settled_at,
                    delegated_by_agent_id,
                    root_thread_id,
                    delegation_depth,
                    delegation_state,
                    fanout_group_id,
                    rollup_policy,
                    child_rollup_notified_at,
                    budget_allocated_cents,
                    budget_spent_cents,
                    updated_at
                )
                SELECT
                    tw.room_id,
                    tw.assignee_kind,
                    CASE
                        WHEN tw.assignee_agent_id IS NOT NULL
                         AND EXISTS (SELECT 1 FROM configured_agents ca WHERE ca.id = tw.assignee_agent_id)
                        THEN tw.assignee_agent_id
                        ELSE NULL
                    END,
                    CASE WHEN tw.fence_token >= 1 THEN tw.fence_token ELSE 1 END,
                    tw.done_at,
                    tw.delegated_by_agent_id,
                    CASE
                        WHEN tw.root_thread_id IS NOT NULL
                         AND EXISTS (SELECT 1 FROM rooms r2 WHERE r2.id = tw.root_thread_id)
                        THEN tw.root_thread_id
                        ELSE tw.room_id
                    END,
                    tw.delegation_depth,
                    tw.delegation_state,
                    tw.fanout_group_id,
                    tw.rollup_policy,
                    tw.child_rollup_notified_at,
                    tw.budget_allocated_cents,
                    tw.budget_spent_cents,
                    tw.updated
                FROM thread_work tw
                WHERE EXISTS (SELECT 1 FROM rooms r WHERE r.id = tw.room_id);",
            ))
            .await?;
        }

        // Ensure every bounded room has a `room_threads` row even if it had no `thread_work` row.
        conn.execute_raw(sea_orm::Statement::from_string(
            backend,
            "INSERT OR IGNORE INTO room_threads (
                room_id,
                assignee_kind,
                assignee_agent_id,
                fence_token,
                root_thread_id,
                updated_at
            )
            SELECT
                r.id,
                'agent',
                CASE
                    WHEN EXISTS (SELECT 1 FROM configured_agents ca WHERE ca.id = 'main')
                    THEN 'main'
                    ELSE NULL
                END,
                1,
                r.id,
                r.created_at
            FROM rooms r
            WHERE r.kind = 'bounded';",
        ))
        .await?;

        check_foreign_keys(conn).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for index in [
            "idx_room_threads_fanout",
            "idx_room_threads_root",
            "idx_room_threads_assignee",
        ] {
            manager
                .drop_index(
                    Index::drop()
                        .if_exists()
                        .name(index)
                        .table(RoomThreads::Table)
                        .to_owned(),
                )
                .await?;
        }
        manager
            .drop_table(
                Table::drop()
                    .table(RoomThreads::Table)
                    .if_exists()
                    .to_owned(),
            )
            .await?;
        check_foreign_keys(manager.get_connection()).await
    }
}

#[derive(DeriveIden)]
enum RoomThreads {
    Table,
    RoomId,
    AssigneeKind,
    AssigneeAgentId,
    FenceToken,
    SettledAt,
    DelegatedByAgentId,
    RootThreadId,
    DelegationDepth,
    DelegationState,
    FanoutGroupId,
    RollupPolicy,
    ChildRollupNotifiedAt,
    BudgetAllocatedCents,
    BudgetSpentCents,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum Rooms {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum ConfiguredAgents {
    Table,
    Id,
}
