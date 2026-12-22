//! What waits on which connection (ADR 0046 Section 4), and the outages the server acts on.
//!
//! - `dependency_links`: one row per task, plan step or routine and the connection and
//!   capability it needs, `declared` by a routine or `observed` by the gate.
//! - `connection_outages`: each connection the server last saw out (auth expired, paused or
//!   down), since when, its name then and its Needs-you task: what the lifecycle compares
//!   against, so each change is acted on once.
//! - `plan_steps` gains `blocked_reason` (`connection:<id>` for a step the server blocked) and
//!   where the step was before (`pre_block_state`, `pre_block_note`), so recovery resumes
//!   exactly the steps it blocked.
//!
//! New tables and nullable columns only: every existing reader keeps working. Every step has
//! its reverse in `down`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const CREATE: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS dependency_links (
        subject_kind    TEXT    NOT NULL CHECK (subject_kind IN ('task','plan_step','routine')),
        subject_id      TEXT    NOT NULL,
        connection_id   TEXT    NOT NULL,
        capability      TEXT    NOT NULL,
        origin          TEXT    NOT NULL CHECK (origin IN ('declared','observed')),
        created_at_ms   INTEGER NOT NULL,
        last_used_at_ms INTEGER,
        PRIMARY KEY (subject_kind, subject_id, connection_id, capability)
    )",
    "CREATE INDEX IF NOT EXISTS dependency_links_by_connection ON dependency_links (connection_id)",
    "CREATE TABLE IF NOT EXISTS connection_outages (
        connection_id TEXT    NOT NULL PRIMARY KEY,
        reason        TEXT    NOT NULL CHECK (reason IN ('auth_expired','paused','down')),
        label         TEXT    NOT NULL,
        since_ms      INTEGER NOT NULL,
        alert_task    INTEGER,
        alert_snoozed INTEGER NOT NULL DEFAULT 0
    )",
];

const DROP: &[&str] = &[
    "DROP TABLE IF EXISTS connection_outages",
    "DROP INDEX IF EXISTS dependency_links_by_connection",
    "DROP TABLE IF EXISTS dependency_links",
];

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in [
            PlanSteps::BlockedReason,
            PlanSteps::PreBlockState,
            PlanSteps::PreBlockNote,
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table(PlanSteps::Table)
                        .add_column(ColumnDef::new(column).text().null())
                        .to_owned(),
                )
                .await?;
        }
        let conn = manager.get_connection();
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
        for column in [
            PlanSteps::PreBlockNote,
            PlanSteps::PreBlockState,
            PlanSteps::BlockedReason,
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table(PlanSteps::Table)
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum PlanSteps {
    Table,
    BlockedReason,
    PreBlockState,
    PreBlockNote,
}

#[cfg(test)]
mod tests {
    use sea_orm::Database;

    use super::*;
    use crate::migration::Migrator;

    #[tokio::test]
    async fn links_are_keyed_once_and_checked_and_down_takes_it_all_back() {
        let conn = Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("dependency_links").await.unwrap());
        assert!(manager.has_table("connection_outages").await.unwrap());
        assert!(
            manager
                .has_index("dependency_links", "dependency_links_by_connection")
                .await
                .unwrap()
        );
        assert!(
            manager
                .has_column("plan_steps", "blocked_reason")
                .await
                .unwrap()
        );
        conn.execute_unprepared(
            "INSERT INTO dependency_links (subject_kind, subject_id, connection_id, capability, \
             origin, created_at_ms) VALUES ('task', '7', 'gmail:work', 'read', 'observed', 1)",
        )
        .await
        .unwrap();
        for refused in [
            // The same subject, connection and capability twice.
            "INSERT INTO dependency_links (subject_kind, subject_id, connection_id, capability, \
             origin, created_at_ms) VALUES ('task', '7', 'gmail:work', 'read', 'declared', 2)",
            "INSERT INTO dependency_links (subject_kind, subject_id, connection_id, capability, \
             origin, created_at_ms) VALUES ('goal', '7', 'gmail:work', 'read', 'observed', 1)",
            "INSERT INTO dependency_links (subject_kind, subject_id, connection_id, capability, \
             origin, created_at_ms) VALUES ('task', '8', 'gmail:work', 'read', 'guessed', 1)",
            "INSERT INTO connection_outages (connection_id, reason, label, since_ms) \
             VALUES ('gmail:work', 'gone', 'Work', 1)",
        ] {
            assert!(conn.execute_unprepared(refused).await.is_err(), "{refused}");
        }
        Migrator::down(&conn, Some(11)).await.unwrap();
        assert!(!manager.has_table("dependency_links").await.unwrap());
        assert!(!manager.has_table("connection_outages").await.unwrap());
        assert!(
            !manager
                .has_column("plan_steps", "blocked_reason")
                .await
                .unwrap()
        );
        Migrator::up(&conn, None).await.unwrap();
        assert!(
            manager
                .has_column("plan_steps", "pre_block_note")
                .await
                .unwrap()
        );
    }
}
