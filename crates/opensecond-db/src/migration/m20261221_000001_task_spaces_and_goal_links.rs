//! Tasks owned by Spaces, and goals linked to what serves them.
//!
//! - `issues` gains `space_id`: the Space each task belongs to, indexed. Existing rows are
//!   filled in from the Channel they were made in (`issues.room`), else from their project's
//!   room, else from their parent task, else the Personal Space. `area` and `pid` stay as they
//!   are for the callers that still read them.
//! - `goal_links`: one row per link of a goal (kept in `settings`) to a Space, a Channel or a
//!   task subtree whose finished work counts toward it.
//!
//! A nullable column and a new table only: every existing reader keeps working. Every step has
//! its reverse in `down`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

/// How many levels of subtasks the backfill walks down from a task with a Space.
const BACKFILL_DEPTH: usize = 64;

const BACKFILL_FROM_ROOM: &str = "UPDATE issues SET space_id = \
     (SELECT r.space_id FROM rooms r WHERE r.id = issues.room) \
     WHERE space_id IS NULL AND room IS NOT NULL";

const BACKFILL_FROM_PROJECT: &str = "UPDATE issues SET space_id = \
     (SELECT r.space_id FROM rooms r WHERE r.project_id = issues.pid ORDER BY r.id LIMIT 1) \
     WHERE space_id IS NULL AND pid IS NOT NULL";

const BACKFILL_FROM_PARENT: &str = "UPDATE issues SET space_id = \
     (SELECT p.space_id FROM issues p WHERE p.id = issues.parent) \
     WHERE space_id IS NULL AND parent IS NOT NULL AND EXISTS \
     (SELECT 1 FROM issues p WHERE p.id = issues.parent AND p.space_id IS NOT NULL)";

const BACKFILL_PERSONAL: &str = "UPDATE issues SET space_id = COALESCE( \
     (SELECT MIN(id) FROM spaces WHERE kind = 'personal'), 1) WHERE space_id IS NULL";

const CREATE: &[&str] = &[
    "CREATE INDEX IF NOT EXISTS idx_issues_space ON issues (space_id)",
    "CREATE TABLE IF NOT EXISTS goal_links (
        goal_id       INTEGER NOT NULL,
        target_kind   TEXT    NOT NULL CHECK (target_kind IN ('space','channel','task')),
        target_id     TEXT    NOT NULL,
        created_at_ms INTEGER NOT NULL,
        PRIMARY KEY (goal_id, target_kind, target_id)
    )",
    "CREATE INDEX IF NOT EXISTS idx_goal_links_target ON goal_links (target_kind, target_id)",
];

const DROP: &[&str] = &[
    "DROP INDEX IF EXISTS idx_goal_links_target",
    "DROP TABLE IF EXISTS goal_links",
    "DROP INDEX IF EXISTS idx_issues_space",
];

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Issues::Table)
                    .add_column(ColumnDef::new(Issues::SpaceId).big_integer().null())
                    .to_owned(),
            )
            .await?;
        let conn = manager.get_connection();
        conn.execute_unprepared(BACKFILL_FROM_ROOM).await?;
        conn.execute_unprepared(BACKFILL_FROM_PROJECT).await?;
        for _ in 0..BACKFILL_DEPTH {
            if conn
                .execute_unprepared(BACKFILL_FROM_PARENT)
                .await?
                .rows_affected()
                == 0
            {
                break;
            }
        }
        conn.execute_unprepared(BACKFILL_PERSONAL).await?;
        for statement in CREATE {
            conn.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for statement in DROP {
            conn.execute_unprepared(statement).await?;
        }
        manager
            .alter_table(
                Table::alter()
                    .table(Issues::Table)
                    .drop_column(Issues::SpaceId)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Issues {
    Table,
    SpaceId,
}
