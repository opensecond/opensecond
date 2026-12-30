//! Drops the Core→Plugin foreign key `configured_agents.project_id -> projects (id)`.
//!
//! Executes strictly under `PRAGMA foreign_keys = ON` (never toggling foreign keys off inside
//! `SeaORM`'s write transaction): snapshots every table with a foreign key referencing
//! `configured_agents` (plus `thread_work`, `messages`, `runs`, and `threads` column references),
//! rebuilds `configured_agents` with all 24 columns, constraints, indexes, and rows preserved
//! identically except `project_id INTEGER` has no `REFERENCES projects` constraint, restores all
//! dependent rows and `sqlite_sequence` entries losslessly, and verifies
//! `PRAGMA foreign_key_check` returns zero violations.

use sea_orm::{DbBackend, Statement, Value};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

/// All tables cleared and restored around rebuilding `configured_agents`, ordered topologically
/// for restore so every parent row exists before its children.
const SNAPSHOT_TABLES_RESTORE_ORDER: &[&str] = &[
    "approval_requests",
    "approval_files",
    "approval_slack_posts",
    "approval_link_nonces",
    "agent_spend",
    "agent_channels",
    "agent_tools",
    "agent_accounts",
    "agent_threads",
    "approval_policies",
    "trusted_requesters",
    "approval_exemptions",
    "thread_delegation_groups",
    "execution_token_leases",
    "execution_budget_reservations",
    "work_item_assignments",
];

/// Reverse topological delete order so `DROP TABLE configured_agents` runs cleanly under FK=ON.
const SNAPSHOT_TABLES_DELETE_ORDER: &[&str] = &[
    "approval_files",
    "approval_slack_posts",
    "approval_link_nonces",
    "agent_spend",
    "approval_requests",
    "agent_channels",
    "agent_tools",
    "agent_accounts",
    "agent_threads",
    "approval_policies",
    "trusted_requesters",
    "approval_exemptions",
    "thread_delegation_groups",
    "execution_token_leases",
    "execution_budget_reservations",
    "work_item_assignments",
];

const SEQUENCE_TABLES: &[&str] = &[
    "approval_requests",
    "approval_files",
    "agent_spend",
    "agent_channels",
    "agent_tools",
    "agent_accounts",
    "approval_policies",
    "trusted_requesters",
    "approval_exemptions",
    "work_item_assignments",
];

const AGENT_COLUMNS: &str = "\
    id, name, persona, principal, dm_room_id, project_id, spend_cap_cents, \
    spend_currency, enabled, worker_shell, created_at, updated_at, session_scope, \
    home_space, principal_kind, reports_to, budget_limit_cents, budget_spent_cents, \
    visibility_mode, escalation_policy, escalation_note, max_concurrent_threads, \
    role, notification_mode";

const AGENT_SELECT_PASS1: &str = "\
    id, name, persona, principal, dm_room_id, project_id, spend_cap_cents, \
    spend_currency, enabled, worker_shell, created_at, updated_at, session_scope, \
    home_space, principal_kind, NULL, budget_limit_cents, budget_spent_cents, \
    visibility_mode, escalation_policy, escalation_note, max_concurrent_threads, \
    role, notification_mode";

const AGENT_SELECT_PASS1_RESTORE_FK: &str = "\
    id, name, persona, principal, dm_room_id, \
    CASE WHEN project_id IN (SELECT id FROM projects) THEN project_id ELSE NULL END, \
    spend_cap_cents, spend_currency, enabled, worker_shell, created_at, updated_at, \
    session_scope, home_space, principal_kind, NULL, budget_limit_cents, budget_spent_cents, \
    visibility_mode, escalation_policy, escalation_note, max_concurrent_threads, \
    role, notification_mode";

fn sql(text: impl Into<String>) -> Statement {
    Statement::from_string(DbBackend::Sqlite, text.into())
}

fn sqlv(text: impl Into<String>, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Sqlite, text.into(), values)
}

async fn count_of(conn: &SchemaManagerConnection<'_>, query: &str) -> Result<i64, DbErr> {
    let row = conn.query_one_raw(sql(query)).await?;
    Ok(match row {
        Some(row) => row.try_get_by_index::<i64>(0)?,
        None => 0,
    })
}

async fn seq_of(conn: &SchemaManagerConnection<'_>, table: &str) -> Result<Option<i64>, DbErr> {
    let has_seq = count_of(
        conn,
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_sequence'",
    )
    .await?
        > 0;
    if !has_seq {
        return Ok(None);
    }
    let row = conn
        .query_one_raw(sqlv(
            "SELECT seq FROM sqlite_sequence WHERE name = ?",
            vec![table.into()],
        ))
        .await?;
    match row {
        Some(row) => Ok(Some(row.try_get_by_index::<i64>(0)?)),
        None => Ok(None),
    }
}

async fn restore_seq(
    conn: &SchemaManagerConnection<'_>,
    table: &str,
    saved: Option<i64>,
) -> Result<(), DbErr> {
    let Some(saved) = saved else {
        return Ok(());
    };
    let has_seq = count_of(
        conn,
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_sequence'",
    )
    .await?
        > 0;
    if !has_seq {
        return Ok(());
    }
    match seq_of(conn, table).await? {
        Some(cur) if saved > cur => {
            conn.execute_raw(sqlv(
                "UPDATE sqlite_sequence SET seq = ? WHERE name = ?",
                vec![saved.into(), table.into()],
            ))
            .await?;
        }
        Some(_) => {}
        None => {
            conn.execute_raw(sqlv(
                "INSERT INTO sqlite_sequence (name, seq) VALUES (?, ?)",
                vec![table.into(), saved.into()],
            ))
            .await?;
        }
    }
    Ok(())
}

async fn has_projects_fk(conn: &SchemaManagerConnection<'_>) -> Result<bool, DbErr> {
    let rows = conn
        .query_all_raw(sql("PRAGMA foreign_key_list(configured_agents)"))
        .await?;
    for row in rows {
        let table: String = row.try_get_by_index(2)?;
        if table.eq_ignore_ascii_case("projects") {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn check_foreign_keys(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    let violations = conn.query_all_raw(sql("PRAGMA foreign_key_check")).await?;
    if !violations.is_empty() {
        let mut details = Vec::new();
        for row in violations.into_iter().take(10) {
            let table: String = row.try_get_by_index(0).unwrap_or_default();
            let rowid: Option<i64> = row.try_get_by_index(1).ok();
            let parent: String = row.try_get_by_index(2).unwrap_or_default();
            let fkid: i64 = row.try_get_by_index(3).unwrap_or(-1);
            details.push(format!("{table}(rowid={rowid:?}) -> {parent} [fk={fkid}]"));
        }
        return Err(DbErr::Custom(format!(
            "PRAGMA foreign_key_check failed in drop_configured_agents_project_fk: {}",
            details.join(", ")
        )));
    }
    Ok(())
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "tracks presence of four independent optional SQLite tables during rebuild"
)]
struct SnapshotState {
    counts: Vec<(&'static str, i64)>,
    seqs: Vec<(&'static str, Option<i64>)>,
    has_thread_work: bool,
    has_messages: bool,
    has_runs: bool,
    has_threads: bool,
}

async fn snapshot_and_clear(manager: &SchemaManager<'_>) -> Result<SnapshotState, DbErr> {
    let conn = manager.get_connection();

    let has_thread_work = manager.has_table("thread_work").await?;
    if has_thread_work {
        conn.execute_raw(sql("DROP TABLE IF EXISTS temp._dpfk_thread_work"))
            .await?;
        conn.execute_raw(sql(
            "CREATE TEMP TABLE _dpfk_thread_work AS \
             SELECT room_id, owner, assignee_kind, assignee_agent_id, delegated_by_agent_id, fanout_group_id \
             FROM thread_work \
             WHERE assignee_agent_id IS NOT NULL \
                OR delegated_by_agent_id IS NOT NULL \
                OR fanout_group_id IS NOT NULL",
        ))
        .await?;
        // Clear FK pointers while preserving the assignee bijection trigger invariant.
        conn.execute_raw(sql("UPDATE thread_work \
             SET owner = 'owner', \
                 assignee_kind = 'human', \
                 assignee_agent_id = NULL, \
                 delegated_by_agent_id = NULL, \
                 fanout_group_id = NULL \
             WHERE assignee_agent_id IS NOT NULL \
                OR delegated_by_agent_id IS NOT NULL \
                OR fanout_group_id IS NOT NULL"))
            .await?;
    }

    let has_messages = manager.has_table("messages").await?
        && manager.has_column("messages", "author_agent_id").await?;
    if has_messages {
        conn.execute_raw(sql("DROP TABLE IF EXISTS temp._dpfk_messages"))
            .await?;
        conn.execute_raw(sql("CREATE TEMP TABLE _dpfk_messages AS \
             SELECT id, author_agent_id FROM messages WHERE author_agent_id IS NOT NULL"))
            .await?;
    }

    let has_runs =
        manager.has_table("runs").await? && manager.has_column("runs", "agent_id").await?;
    if has_runs {
        conn.execute_raw(sql("DROP TABLE IF EXISTS temp._dpfk_runs"))
            .await?;
        conn.execute_raw(sql("CREATE TEMP TABLE _dpfk_runs AS \
             SELECT id, agent_id FROM runs WHERE agent_id IS NOT NULL"))
            .await?;
    }

    let has_threads =
        manager.has_table("threads").await? && manager.has_column("threads", "agent_id").await?;
    if has_threads {
        conn.execute_raw(sql("DROP TABLE IF EXISTS temp._dpfk_threads"))
            .await?;
        conn.execute_raw(sql("CREATE TEMP TABLE _dpfk_threads AS \
             SELECT id, agent_id FROM threads WHERE agent_id IS NOT NULL"))
            .await?;
    }

    let mut counts = Vec::with_capacity(SNAPSHOT_TABLES_RESTORE_ORDER.len());
    for tbl in SNAPSHOT_TABLES_RESTORE_ORDER {
        if !manager.has_table(*tbl).await? {
            continue;
        }
        let count = count_of(conn, &format!("SELECT COUNT(*) FROM {tbl}")).await?;
        let tmp = format!("_dpfk_{tbl}");
        conn.execute_raw(sql(format!("DROP TABLE IF EXISTS temp.{tmp}")))
            .await?;
        conn.execute_raw(sql(format!(
            "CREATE TEMP TABLE {tmp} AS SELECT * FROM {tbl}"
        )))
        .await?;
        counts.push((*tbl, count));
    }

    let mut seqs = Vec::with_capacity(SEQUENCE_TABLES.len());
    for tbl in SEQUENCE_TABLES {
        if manager.has_table(*tbl).await? {
            seqs.push((*tbl, seq_of(conn, tbl).await?));
        }
    }

    for tbl in SNAPSHOT_TABLES_DELETE_ORDER {
        if manager.has_table(*tbl).await? {
            conn.execute_raw(sql(format!("DELETE FROM {tbl}"))).await?;
        }
    }

    Ok(SnapshotState {
        counts,
        seqs,
        has_thread_work,
        has_messages,
        has_runs,
        has_threads,
    })
}

async fn restore_all(
    conn: &SchemaManagerConnection<'_>,
    snapshot: SnapshotState,
) -> Result<(), DbErr> {
    for (tbl, expected) in snapshot.counts {
        let tmp = format!("_dpfk_{tbl}");
        conn.execute_raw(sql(format!("INSERT INTO {tbl} SELECT * FROM temp.{tmp}")))
            .await?;
        let restored = count_of(conn, &format!("SELECT COUNT(*) FROM {tbl}")).await?;
        if restored != expected {
            return Err(DbErr::Custom(format!(
                "{tbl} restoration mismatch: expected {expected}, got {restored}"
            )));
        }
        conn.execute_raw(sql(format!("DROP TABLE temp.{tmp}")))
            .await?;
    }
    for (tbl, saved) in snapshot.seqs {
        restore_seq(conn, tbl, saved).await?;
    }

    if snapshot.has_thread_work {
        conn.execute_raw(sql(
            "UPDATE thread_work \
             SET owner = (SELECT s.owner FROM temp._dpfk_thread_work s WHERE s.room_id = thread_work.room_id), \
                 assignee_kind = (SELECT s.assignee_kind FROM temp._dpfk_thread_work s WHERE s.room_id = thread_work.room_id), \
                 assignee_agent_id = (SELECT s.assignee_agent_id FROM temp._dpfk_thread_work s WHERE s.room_id = thread_work.room_id), \
                 delegated_by_agent_id = (SELECT s.delegated_by_agent_id FROM temp._dpfk_thread_work s WHERE s.room_id = thread_work.room_id), \
                 fanout_group_id = (SELECT s.fanout_group_id FROM temp._dpfk_thread_work s WHERE s.room_id = thread_work.room_id) \
             WHERE EXISTS (SELECT 1 FROM temp._dpfk_thread_work s WHERE s.room_id = thread_work.room_id)",
        ))
        .await?;
        conn.execute_raw(sql("DROP TABLE temp._dpfk_thread_work"))
            .await?;
    }

    if snapshot.has_messages {
        conn.execute_raw(sql(
            "UPDATE messages \
             SET author_agent_id = (SELECT s.author_agent_id FROM temp._dpfk_messages s WHERE s.id = messages.id) \
             WHERE EXISTS (SELECT 1 FROM temp._dpfk_messages s WHERE s.id = messages.id)",
        ))
        .await?;
        conn.execute_raw(sql("DROP TABLE temp._dpfk_messages"))
            .await?;
    }

    if snapshot.has_runs {
        conn.execute_raw(sql("UPDATE runs \
             SET agent_id = (SELECT s.agent_id FROM temp._dpfk_runs s WHERE s.id = runs.id) \
             WHERE EXISTS (SELECT 1 FROM temp._dpfk_runs s WHERE s.id = runs.id)"))
            .await?;
        conn.execute_raw(sql("DROP TABLE temp._dpfk_runs")).await?;
    }

    if snapshot.has_threads {
        conn.execute_raw(sql("UPDATE threads \
             SET agent_id = (SELECT s.agent_id FROM temp._dpfk_threads s WHERE s.id = threads.id) \
             WHERE EXISTS (SELECT 1 FROM temp._dpfk_threads s WHERE s.id = threads.id)"))
            .await?;
        conn.execute_raw(sql("DROP TABLE temp._dpfk_threads"))
            .await?;
    }

    Ok(())
}

async fn rebuild_configured_agents(
    manager: &SchemaManager<'_>,
    keep_projects_fk: bool,
) -> Result<(), DbErr> {
    let conn = manager.get_connection();
    let saved_agents = count_of(conn, "SELECT COUNT(*) FROM configured_agents").await?;
    let snapshot = snapshot_and_clear(manager).await?;

    let project_id_col = if keep_projects_fk {
        "project_id INTEGER REFERENCES projects (id) ON DELETE SET NULL"
    } else {
        "project_id INTEGER"
    };

    conn.execute_raw(sql("DROP TABLE IF EXISTS configured_agents_new"))
        .await?;
    conn.execute_raw(sql(format!(
        "CREATE TABLE configured_agents_new ( \
             id                      TEXT PRIMARY KEY NOT NULL, \
             name                    TEXT NOT NULL, \
             persona                 TEXT, \
             principal               TEXT NOT NULL, \
             dm_room_id              INTEGER UNIQUE REFERENCES rooms (id) ON DELETE SET NULL, \
             {project_id_col}, \
             spend_cap_cents         INTEGER CHECK (spend_cap_cents IS NULL OR spend_cap_cents >= 0), \
             spend_currency          TEXT, \
             enabled                 INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)), \
             worker_shell            INTEGER NOT NULL DEFAULT 0 CHECK (worker_shell IN (0, 1)), \
             created_at              INTEGER NOT NULL, \
             updated_at              INTEGER NOT NULL, \
             session_scope           TEXT NOT NULL DEFAULT 'per_channel' \
                                     CHECK (session_scope IN ('per_channel', 'per_agent')), \
             home_space              INTEGER NOT NULL DEFAULT 1 REFERENCES spaces (id), \
             principal_kind          TEXT NOT NULL DEFAULT 'internal_specialist' \
                                     CHECK (principal_kind IN ('internal_specialist', 'external_principal')), \
             reports_to              TEXT REFERENCES configured_agents_new (id) ON DELETE RESTRICT, \
             budget_limit_cents      INTEGER CHECK (budget_limit_cents IS NULL OR budget_limit_cents >= 0), \
             budget_spent_cents      INTEGER NOT NULL DEFAULT 0 CHECK (budget_spent_cents >= 0), \
             visibility_mode         TEXT NOT NULL DEFAULT 'auto' \
                                     CHECK (visibility_mode IN ('auto', 'home_direct', 'team_drawer')), \
             escalation_policy       TEXT NOT NULL DEFAULT 'one_hop' \
                                     CHECK (escalation_policy IN ('one_hop', 'direct_owner', 'manager_only')), \
             escalation_note         TEXT, \
             max_concurrent_threads  INTEGER NOT NULL DEFAULT 4 CHECK (max_concurrent_threads BETWEEN 1 AND 32), \
             role                    TEXT, \
             notification_mode       TEXT NOT NULL DEFAULT 'all', \
             CHECK (reports_to IS NULL OR reports_to <> id) \
         )"
    )))
    .await?;

    // Pass 1: insert every row with reports_to = NULL for order-independent self-FK safety.
    let select_pass1 = if keep_projects_fk {
        AGENT_SELECT_PASS1_RESTORE_FK
    } else {
        AGENT_SELECT_PASS1
    };
    conn.execute_raw(sql(format!(
        "INSERT INTO configured_agents_new ({AGENT_COLUMNS}) \
         SELECT {select_pass1} FROM configured_agents"
    )))
    .await?;

    // Pass 2: restore reports_to self-FK edges.
    conn.execute_raw(sql("UPDATE configured_agents_new \
         SET reports_to = ( \
             SELECT c.reports_to FROM configured_agents c \
             WHERE c.id = configured_agents_new.id \
         ) \
         WHERE EXISTS ( \
             SELECT 1 FROM configured_agents c \
             WHERE c.id = configured_agents_new.id AND c.reports_to IS NOT NULL \
         )"))
        .await?;

    let copied_agents = count_of(conn, "SELECT COUNT(*) FROM configured_agents_new").await?;
    if copied_agents != saved_agents {
        return Err(DbErr::Custom(format!(
            "configured_agents rebuild row mismatch: expected {saved_agents}, got {copied_agents}"
        )));
    }

    conn.execute_raw(sql("UPDATE configured_agents SET reports_to = NULL"))
        .await?;
    conn.execute_raw(sql("DROP TABLE configured_agents"))
        .await?;
    conn.execute_raw(sql(
        "ALTER TABLE configured_agents_new RENAME TO configured_agents",
    ))
    .await?;
    conn.execute_raw(sql(
        "CREATE INDEX IF NOT EXISTS idx_configured_agents_home_space \
         ON configured_agents (home_space)",
    ))
    .await?;
    conn.execute_raw(sql(
        "CREATE INDEX IF NOT EXISTS idx_configured_agents_reports_to \
         ON configured_agents (reports_to)",
    ))
    .await?;

    restore_all(conn, snapshot).await?;
    Ok(())
}

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        if !has_projects_fk(conn).await? {
            return Ok(());
        }
        rebuild_configured_agents(manager, false).await?;
        check_foreign_keys(conn).await?;
        if has_projects_fk(conn).await? {
            return Err(DbErr::Custom(
                "configured_agents still references projects after migration".to_owned(),
            ));
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        if has_projects_fk(conn).await? {
            return Ok(());
        }
        rebuild_configured_agents(manager, true).await?;
        check_foreign_keys(conn).await?;
        if !has_projects_fk(conn).await? {
            return Err(DbErr::Custom(
                "configured_agents failed to restore projects FK on down()".to_owned(),
            ));
        }
        Ok(())
    }
}
