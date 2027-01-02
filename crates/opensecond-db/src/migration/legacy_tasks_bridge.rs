//! One-time, idempotent lossless migration copying rows from legacy Core task/work-item/project/
//! area/plan/view/proposal/worker tables into `opensecond-plugin-tasks`'s `plugin_tasks_*` tables.
//!
//! Invoked once by `PluginRegistry::boot` immediately after `opensecond-plugin-tasks` applies its
//! plugin migrations (`0001` + `0002`). On 0-plugin boots (`plugin_tasks_thread_work` absent) or
//! subsequent boots (`plugin:tasks:legacy_migrated == "1"`), this helper is a zero-cost no-op.

use sea_orm::{ConnectionTrait as _, DatabaseConnection, DbBackend, Statement};

use crate::{DbError, begin_write};

/// Setting key recorded once legacy task rows have been losslessly copied into `plugin_tasks_*`.
pub(crate) const LEGACY_MIGRATED_KEY: &str = "plugin:tasks:legacy_migrated";

/// Summary returned by [`crate::Database::migrate_legacy_tasks_to_plugin_tables`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyTasksMigrationReport {
    /// `true` when the migration had already completed on an earlier boot.
    pub already_migrated: bool,
    /// `true` when `plugin_tasks_*` tables do not exist (for example, 0-plugin boot).
    pub plugin_tables_absent: bool,
    /// Total rows copied across all legacy tables during this run.
    pub rows_copied: u64,
}

async fn table_exists(conn: &impl sea_orm::ConnectionTrait, name: &str) -> Result<bool, DbError> {
    let row = conn
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?",
            vec![name.into()],
        ))
        .await?;
    Ok(row.is_some())
}

async fn copy_if_both_exist(
    conn: &impl sea_orm::ConnectionTrait,
    legacy_table: &str,
    plugin_table: &str,
    sql: &str,
) -> Result<u64, DbError> {
    if !table_exists(conn, legacy_table).await? || !table_exists(conn, plugin_table).await? {
        return Ok(0);
    }
    let res = conn
        .execute_raw(Statement::from_string(DbBackend::Sqlite, sql.to_owned()))
        .await?;
    Ok(res.rows_affected())
}

/// Copies any existing rows from legacy task/work-item/project/area/plan/view/proposal/worker
/// tables into `plugin_tasks_*` once in a single `BEGIN IMMEDIATE` transaction.
///
/// # Errors
///
/// [`DbError`] if SQLite fails.
#[expect(
    clippy::too_many_lines,
    reason = "single atomic transaction copying all 19 legacy tables into plugin_tasks_*"
)]
pub(crate) async fn migrate_legacy_tasks_to_plugin_tables(
    conn: &DatabaseConnection,
) -> Result<LegacyTasksMigrationReport, DbError> {
    // 1. Fast path: already migrated.
    if table_exists(conn, "settings").await? {
        let marker = conn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "SELECT value FROM settings WHERE key = ?",
                vec![LEGACY_MIGRATED_KEY.into()],
            ))
            .await?;
        if let Some(row) = marker {
            let val: String = row.try_get_by_index(0).unwrap_or_default();
            if val == "1" || val == "\"1\"" {
                return Ok(LegacyTasksMigrationReport {
                    already_migrated: true,
                    plugin_tables_absent: false,
                    rows_copied: 0,
                });
            }
        }
    }

    // 2. Skip cleanly when `opensecond-plugin-tasks` is not active (0-plugin boot).
    if !table_exists(conn, "plugin_tasks_thread_work").await? {
        return Ok(LegacyTasksMigrationReport {
            already_migrated: false,
            plugin_tables_absent: true,
            rows_copied: 0,
        });
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = 0_u64;

    rows_copied += copy_if_both_exist(
        &txn,
        "thread_work",
        "plugin_tasks_thread_work",
        "INSERT OR IGNORE INTO plugin_tasks_thread_work (
            room_id, task_id, title, space_id, body, owner, status, goal, project, pid,
            hard, size, priority, due, today, parked_until, decide_by, decision, last_ask,
            action, created, updated, done_at, last_note, parent_thread_id, progress, total,
            count_unit, tracked, eta, ultra, ultra_parallel, ultra_budget, model, area,
            kind, landed, fixed_by_thread_id, runner, next, unit, session, requested,
            origin_room, ultra_run, turn_file, requested_by, verified_requester,
            plan_updated, plan_last_step, unplanned_turn, made_for_session,
            assignee_kind, assignee_agent_id, delegated_by_agent_id, root_thread_id,
            delegation_depth, delegation_state, fanout_group_id, rollup_policy,
            child_rollup_notified_at, budget_allocated_cents, budget_spent_cents,
            fence_token, work_status, first_done_at, child_required, work_kind, closure_kind
        )
        SELECT
            tw.room_id,
            tw.task_id,
            COALESCE(r.name, ''),
            COALESCE(r.space_id, 1),
            tw.body, tw.owner, tw.status, tw.goal, tw.project, tw.pid,
            tw.hard, tw.size, tw.priority, tw.due, tw.today, tw.parked_until,
            tw.decide_by, tw.decision, tw.last_ask, tw.action,
            COALESCE(r.created_at, tw.updated),
            tw.updated, tw.done_at, tw.last_note, tw.parent_thread_id, tw.progress, tw.total,
            tw.count_unit, tw.tracked, tw.eta, tw.ultra, tw.ultra_parallel, tw.ultra_budget,
            tw.model, tw.area, tw.kind, tw.landed, tw.fixed_by_thread_id, tw.runner,
            tw.next, tw.unit, tw.session, tw.requested, tw.origin_room, tw.ultra_run,
            tw.turn_file, tw.requested_by, tw.verified_requester, tw.plan_updated,
            tw.plan_last_step, tw.unplanned_turn, tw.made_for_session,
            tw.assignee_kind, tw.assignee_agent_id, tw.delegated_by_agent_id,
            tw.root_thread_id, tw.delegation_depth, tw.delegation_state, tw.fanout_group_id,
            tw.rollup_policy, tw.child_rollup_notified_at, tw.budget_allocated_cents,
            tw.budget_spent_cents, tw.fence_token, tw.work_status, tw.first_done_at,
            tw.child_required, tw.work_kind, tw.closure_kind
        FROM thread_work tw
        LEFT JOIN rooms r ON r.id = tw.room_id",
    )
    .await?;

    // Preserve monotonic sequence allocator above max(legacy seq, max(task_id) + 1).
    if table_exists(&txn, "plugin_tasks_seq").await? {
        let seq_from_legacy: i64 = if table_exists(&txn, "thread_work_seq").await? {
            txn.query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT COALESCE(MAX(next_task_id), 1) FROM thread_work_seq".to_owned(),
            ))
            .await?
            .and_then(|r| r.try_get_by_index::<i64>(0).ok())
            .unwrap_or(1)
        } else {
            1
        };
        let max_task_id: i64 = txn
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT COALESCE(MAX(task_id), 0) FROM plugin_tasks_thread_work".to_owned(),
            ))
            .await?
            .and_then(|r| r.try_get_by_index::<i64>(0).ok())
            .unwrap_or(0);
        let next_id = seq_from_legacy.max(max_task_id.saturating_add(1)).max(1);
        txn.execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT OR REPLACE INTO plugin_tasks_seq (id, next_task_id) VALUES (1, ?)",
            vec![next_id.into()],
        ))
        .await?;
    }

    rows_copied += copy_if_both_exist(
        &txn,
        "plan_steps",
        "plugin_tasks_plan_steps",
        "INSERT OR IGNORE INTO plugin_tasks_plan_steps (
            id, thread_id, issue, step, parent, position, title, state, note, link,
            started, finished, created, updated, blocked_reason, pre_block_state, pre_block_note
        )
        SELECT
            id, thread_id, issue, step, parent, position, title, state, note, link,
            started, finished, created, updated, blocked_reason, pre_block_state, pre_block_note
        FROM plan_steps",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "artifacts",
        "plugin_tasks_artifacts",
        "INSERT OR IGNORE INTO plugin_tasks_artifacts (
            id, thread_id, issue, ref, kind, caption, at, data, round, round_label, position
        )
        SELECT
            id, thread_id, issue, ref, kind, caption, at, data, round, round_label, position
        FROM artifacts",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "links",
        "plugin_tasks_links",
        "INSERT OR IGNORE INTO plugin_tasks_links (thread_id, issue, kind, ref, machine)
        SELECT thread_id, issue, kind, ref, machine FROM links",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "task_views",
        "plugin_tasks_saved_views",
        "INSERT OR IGNORE INTO plugin_tasks_saved_views (
            id, name, filter, sort, pinned, position, created, updated
        )
        SELECT id, name, filter, sort, pinned, position, created, updated FROM task_views",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "projects",
        "plugin_tasks_projects",
        "INSERT OR IGNORE INTO plugin_tasks_projects (
            id, name, goal, priority, kind, deadline, hard, status, paused_until, created, updated
        )
        SELECT
            id, name, goal, priority, kind, deadline, hard, status, paused_until, created, updated
        FROM projects",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "areas",
        "plugin_tasks_areas",
        "INSERT OR IGNORE INTO plugin_tasks_areas (
            id, pid, name, status, goal, about, created, updated
        )
        SELECT id, pid, name, status, goal, about, created, updated FROM areas",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "goal_links",
        "plugin_tasks_goal_links",
        "INSERT OR IGNORE INTO plugin_tasks_goal_links (
            goal_id, target_kind, target_id, thread_id, created_at_ms
        )
        SELECT goal_id, target_kind, target_id, thread_id, created_at_ms FROM goal_links",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "message_proposals",
        "plugin_tasks_message_proposals",
        "INSERT OR IGNORE INTO plugin_tasks_message_proposals (id, message_id, body)
        SELECT id, message_id, body FROM message_proposals",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "work_item_assignments",
        "plugin_tasks_work_assignments",
        "INSERT OR IGNORE INTO plugin_tasks_work_assignments (
            id, thread_id, principal_kind, agent_id, role, assigned_by, assigned_at_ms
        )
        SELECT
            id, thread_id, principal_kind, agent_id, role, assigned_by, assigned_at_ms
        FROM work_item_assignments",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "work_item_evidence",
        "plugin_tasks_work_evidence",
        "INSERT OR IGNORE INTO plugin_tasks_work_evidence (
            id, thread_id, kind, external_uri, external_id, commit_sha, state,
            trust_level, source_plugin, payload_json, observed_at_ms, updated_at_ms
        )
        SELECT
            id, thread_id, kind, external_uri, external_id, commit_sha, state,
            trust_level, source_plugin, payload_json, observed_at_ms, updated_at_ms
        FROM work_item_evidence",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "work_item_checks",
        "plugin_tasks_work_checks",
        "INSERT OR IGNORE INTO plugin_tasks_work_checks (
            id, thread_id, kind, label, target_ref, required, status,
            satisfied_by_evidence_id, satisfied_by_actor_kind, satisfied_by_actor_id,
            satisfied_at_ms, waive_reason, created_at_ms, updated_at_ms
        )
        SELECT
            id, thread_id, kind, label, target_ref, required, status,
            satisfied_by_evidence_id, satisfied_by_actor_kind, satisfied_by_actor_id,
            satisfied_at_ms, waive_reason, created_at_ms, updated_at_ms
        FROM work_item_checks",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "work_item_relations",
        "plugin_tasks_work_relations",
        "INSERT OR IGNORE INTO plugin_tasks_work_relations (
            id, from_thread_id, to_thread_id, kind, note, created_by, created_at_ms
        )
        SELECT
            id, from_thread_id, to_thread_id, kind, note, created_by, created_at_ms
        FROM work_item_relations",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "work_item_events",
        "plugin_tasks_work_events",
        "INSERT OR IGNORE INTO plugin_tasks_work_events (
            id, thread_id, kind, from_status, to_status, actor_kind, actor_id,
            reason, evidence_id, payload_json, idempotency_key, at_ms
        )
        SELECT
            id, thread_id, kind, from_status, to_status, actor_kind, actor_id,
            reason, evidence_id, payload_json, idempotency_key, at_ms
        FROM work_item_events",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "agents",
        "plugin_tasks_workers",
        "INSERT OR IGNORE INTO plugin_tasks_workers (
            id, task, run, key, tool_use, source, kind, name, part, state,
            last, tokens, tools, account, machine, started, ended
        )
        SELECT
            id, task, run, key, tool_use, source, kind, name, part, state,
            last, tokens, tools, account, machine, started, ended
        FROM agents",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "streams",
        "plugin_tasks_streams",
        "INSERT OR IGNORE INTO plugin_tasks_streams (file, offset, task, doing, tokens)
        SELECT file, offset, task, doing, tokens FROM streams",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "chrome_tasks",
        "plugin_tasks_chrome_tasks",
        "INSERT OR IGNORE INTO plugin_tasks_chrome_tasks (task, device, at, thread_id)
        SELECT task, device, at, thread_id FROM chrome_tasks",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "dependency_links",
        "plugin_tasks_dependencies",
        "INSERT OR IGNORE INTO plugin_tasks_dependencies (
            subject_kind, subject_id, connection_id, capability, origin,
            thread_id, created_at_ms, last_used_at_ms
        )
        SELECT
            subject_kind, subject_id, connection_id, capability, origin,
            thread_id, created_at_ms, last_used_at_ms
        FROM dependency_links
        WHERE subject_kind IN ('task', 'thread', 'plan_step')",
    )
    .await?;

    if table_exists(&txn, "settings").await? {
        txn.execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
            vec![LEGACY_MIGRATED_KEY.into(), "1".into()],
        ))
        .await?;
    }

    txn.commit().await?;

    Ok(LegacyTasksMigrationReport {
        already_migrated: false,
        plugin_tables_absent: false,
        rows_copied,
    })
}

#[cfg(test)]
mod tests {
    use sea_orm::{DatabaseConnection, DbBackend, Statement};
    use sea_orm_migration::MigratorTrait as _;

    use super::*;
    use crate::migration::Migrator;

    async fn scalar_i64(conn: &DatabaseConnection, sql: &str) -> i64 {
        conn.query_one_raw(Statement::from_string(DbBackend::Sqlite, sql.to_owned()))
            .await
            .unwrap()
            .unwrap()
            .try_get_by_index(0)
            .unwrap()
    }

    async fn exec_all(conn: &DatabaseConnection, stmts: &[&str]) {
        for sql in stmts {
            conn.execute_unprepared(sql)
                .await
                .unwrap_or_else(|e| panic!("SQL failed:\n{sql}\nerror: {e}"));
        }
    }

    #[tokio::test]
    async fn zero_plugin_boot_returns_plugin_tables_absent_cleanly() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();

        let report = migrate_legacy_tasks_to_plugin_tables(&conn).await.unwrap();
        assert_eq!(
            report,
            LegacyTasksMigrationReport {
                already_migrated: false,
                plugin_tables_absent: true,
                rows_copied: 0,
            }
        );

        // Must NOT stamp the migrated marker when plugin tables were absent.
        let marker = conn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "SELECT value FROM settings WHERE key = ?",
                vec![LEGACY_MIGRATED_KEY.into()],
            ))
            .await
            .unwrap();
        assert!(marker.is_none());
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "seeds and verifies lossless copy across all 19 legacy tables and idempotency"
    )]
    async fn migrates_all_19_legacy_tables_losslessly_and_is_idempotent() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();

        // 1. Seed legacy Core rooms + messages + all 19 legacy task/work-item tables.
        exec_all(
            &conn,
            &[
                "INSERT INTO rooms (id, name, created_at, parent, task, space_id, visibility, kind)
                 VALUES (10, 'Primary Task', 1000, 1, 42, 1, 'private', 'bounded'),
                        (11, 'Followup Task', 1100, 10, 43, 1, 'private', 'bounded')",
                "INSERT INTO messages (id, room_id, author, text, created_at)
                 VALUES (50, 1, 'user', 'Create task please', 900)",
                "INSERT INTO projects (id, name, goal, priority, kind, deadline, hard, status, paused_until, created, updated)
                 VALUES (7, 'Core Cleanup', 1, 1, 'deliverable', '2027-02-01', 1, 'active', NULL, 100, 200)",
                "INSERT INTO areas (id, pid, name, status, goal, about, created, updated)
                 VALUES (9, 7, 'Database', 'active', 'Decouple tasks', 'Core DB', 100, 200)",
                "INSERT INTO thread_work (room_id, task_id, body, owner, status, project, pid, priority, updated, parent_thread_id, area, origin_room, assignee_kind, assignee_agent_id, root_thread_id, fence_token, work_status, child_required, work_kind)
                 VALUES (10, 42, 'Body 42', 'assistant', 'working', 'Core Cleanup', 7, 1, 1500, NULL, 9, 1, 'agent', 'main', 10, 3, 'working', 1, 'issue'),
                        (11, 43, 'Body 43', 'owner', 'todo', 'Core Cleanup', 7, 2, 1600, 10, 9, 1, 'human', NULL, 10, 1, 'todo', 1, 'subtask')",
                "INSERT OR REPLACE INTO thread_work_seq (id, next_task_id) VALUES (1, 100)",
                "INSERT INTO plan_steps (id, thread_id, issue, step, parent, position, title, state, note, link, started, finished, created, updated, blocked_reason, pre_block_state, pre_block_note)
                 VALUES (1, 10, 42, 1, NULL, 0, 'Step one', 'done', 'ok', NULL, 1000, 1200, 1000, 1200, NULL, NULL, NULL)",
                "INSERT INTO artifacts (id, thread_id, issue, ref, kind, caption, at, data, round, round_label, position)
                 VALUES (1, 10, 42, '/tmp/out.png', 'image', 'Shot', 1200, '{}', 1, 'r1', 0)",
                "INSERT INTO links (thread_id, issue, kind, ref, machine)
                 VALUES (10, 42, 'thread', 'sess-1', 'box-a')",
                "INSERT INTO task_views (id, name, filter, sort, pinned, position, created, updated)
                 VALUES (1, 'My View', '{}', 'priority', 1, 0, 100, 200)",
                "INSERT INTO goal_links (goal_id, target_kind, target_id, thread_id, created_at_ms)
                 VALUES (1, 'task', '42', 10, 1000)",
                "INSERT INTO message_proposals (id, message_id, body)
                 VALUES (1, 50, '{\"title\":\"Proposed\"}')",
                "INSERT INTO work_item_assignments (id, thread_id, principal_kind, agent_id, role, assigned_by, assigned_at_ms)
                 VALUES (1, 10, 'agent', 'main', 'lead', 'owner', 1000)",
                "INSERT INTO work_item_evidence (id, thread_id, kind, external_uri, external_id, commit_sha, state, trust_level, source_plugin, payload_json, observed_at_ms, updated_at_ms)
                 VALUES (1, 10, 'pr', 'https://github.com/org/repo/pull/1', 'github:org/repo#1', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'merged', 'verified_external', 'github', '{}', 1300, 1300)",
                "INSERT INTO work_item_checks (id, thread_id, kind, label, target_ref, required, status, satisfied_by_evidence_id, satisfied_by_actor_kind, satisfied_by_actor_id, satisfied_at_ms, waive_reason, created_at_ms, updated_at_ms)
                 VALUES (1, 10, 'pr_merged', 'PR merged', 'github:org/repo#1', 1, 'passed', 1, 'system', 'github', 1300, NULL, 1000, 1300)",
                "INSERT INTO work_item_relations (id, from_thread_id, to_thread_id, kind, note, created_by, created_at_ms)
                 VALUES (1, 11, 10, 'depends_on', 'needs primary', 'owner', 1100)",
                "INSERT INTO work_item_events (id, thread_id, kind, from_status, to_status, actor_kind, actor_id, reason, evidence_id, payload_json, idempotency_key, at_ms)
                 VALUES (1, 10, 'created', NULL, 'working', 'agent', 'main', NULL, NULL, '{}', 'ev-1', 1000)",
                "INSERT INTO agents (id, task, run, key, tool_use, source, kind, name, part, state, last, tokens, tools, account, machine, started, ended)
                 VALUES (1, 42, 'run-1', 'k1', NULL, 'worker', 'coder', 'w1', NULL, 'done', 'ok', 500, 3, 'acct', 'box-a', 1000, 1200)",
                "INSERT INTO streams (file, offset, task, doing, tokens)
                 VALUES ('/tmp/s.log', 128, 42, 'coding', 250)",
                "INSERT INTO chrome_tasks (task, device, at, thread_id)
                 VALUES (42, 0, 1050, 10)",
                "INSERT INTO dependency_links (subject_kind, subject_id, connection_id, capability, origin, thread_id, created_at_ms, last_used_at_ms)
                 VALUES ('task', '42', 'github:work', 'write', 'observed', 10, 1000, 1100),
                        ('routine', 'morning_brief', 'mail:work', 'read', 'declared', NULL, 1000, NULL)",
            ],
        )
        .await;

        // 2. Create all 19 plugin_tasks_* target tables (mirroring opensecond-plugin-tasks schema).
        exec_all(
            &conn,
            &[
                "CREATE TABLE plugin_tasks_thread_work (
                    room_id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL UNIQUE, title TEXT NOT NULL,
                    space_id INTEGER NOT NULL, body TEXT, owner TEXT NOT NULL, status TEXT NOT NULL,
                    goal INTEGER, project TEXT, pid INTEGER, hard INTEGER NOT NULL DEFAULT 0,
                    size TEXT, priority INTEGER NOT NULL DEFAULT 3, due TEXT, today INTEGER NOT NULL DEFAULT 0,
                    parked_until TEXT, decide_by TEXT, decision TEXT, last_ask INTEGER, action TEXT,
                    created INTEGER NOT NULL, updated INTEGER NOT NULL, done_at INTEGER, last_note TEXT,
                    parent_thread_id INTEGER, progress INTEGER, total INTEGER, count_unit TEXT,
                    tracked INTEGER NOT NULL DEFAULT 0, eta TEXT, ultra INTEGER NOT NULL DEFAULT 0,
                    ultra_parallel INTEGER, ultra_budget INTEGER, model TEXT, area INTEGER, kind TEXT,
                    landed TEXT, fixed_by_thread_id INTEGER, runner TEXT, next TEXT, unit TEXT,
                    session TEXT, requested TEXT, origin_room INTEGER, ultra_run TEXT, turn_file TEXT,
                    requested_by TEXT, verified_requester TEXT, plan_updated INTEGER, plan_last_step INTEGER,
                    unplanned_turn INTEGER, made_for_session TEXT, assignee_kind TEXT NOT NULL,
                    assignee_agent_id TEXT, delegated_by_agent_id TEXT, root_thread_id INTEGER,
                    delegation_depth INTEGER NOT NULL DEFAULT 0, delegation_state TEXT, fanout_group_id TEXT,
                    rollup_policy TEXT NOT NULL DEFAULT 'on_all_siblings_terminal',
                    child_rollup_notified_at INTEGER, budget_allocated_cents INTEGER,
                    budget_spent_cents INTEGER NOT NULL DEFAULT 0, fence_token INTEGER NOT NULL DEFAULT 1,
                    work_status TEXT, first_done_at INTEGER, child_required INTEGER NOT NULL DEFAULT 1,
                    work_kind TEXT NOT NULL DEFAULT 'issue', closure_kind TEXT
                )",
                "CREATE TABLE plugin_tasks_seq (id INTEGER PRIMARY KEY, next_task_id INTEGER NOT NULL)",
                "CREATE TABLE plugin_tasks_plan_steps (
                    id INTEGER PRIMARY KEY, thread_id INTEGER, issue INTEGER NOT NULL, step INTEGER NOT NULL,
                    parent INTEGER, position INTEGER NOT NULL, title TEXT NOT NULL, state TEXT NOT NULL,
                    note TEXT, link TEXT, started INTEGER, finished INTEGER, created INTEGER NOT NULL,
                    updated INTEGER NOT NULL, blocked_reason TEXT, pre_block_state TEXT, pre_block_note TEXT
                )",
                "CREATE TABLE plugin_tasks_artifacts (
                    id INTEGER PRIMARY KEY, thread_id INTEGER, issue INTEGER NOT NULL, ref TEXT NOT NULL,
                    kind TEXT NOT NULL, caption TEXT, at INTEGER NOT NULL, data TEXT, round INTEGER,
                    round_label TEXT, position INTEGER NOT NULL DEFAULT 0
                )",
                "CREATE TABLE plugin_tasks_links (
                    thread_id INTEGER, issue INTEGER, kind TEXT NOT NULL, ref TEXT NOT NULL, machine TEXT
                )",
                "CREATE TABLE plugin_tasks_saved_views (
                    id INTEGER PRIMARY KEY, name TEXT NOT NULL, filter TEXT NOT NULL, sort TEXT,
                    pinned INTEGER NOT NULL DEFAULT 0, position INTEGER NOT NULL DEFAULT 0,
                    created INTEGER NOT NULL, updated INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_tasks_projects (
                    id INTEGER PRIMARY KEY, name TEXT NOT NULL, goal INTEGER, priority INTEGER NOT NULL,
                    kind TEXT NOT NULL, deadline TEXT, hard INTEGER NOT NULL, status TEXT NOT NULL,
                    paused_until TEXT, created INTEGER NOT NULL, updated INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_tasks_areas (
                    id INTEGER PRIMARY KEY, pid INTEGER NOT NULL, name TEXT NOT NULL, status TEXT NOT NULL,
                    goal TEXT, about TEXT, created INTEGER NOT NULL, updated INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_tasks_goal_links (
                    goal_id INTEGER NOT NULL, target_kind TEXT NOT NULL, target_id TEXT NOT NULL,
                    thread_id INTEGER, created_at_ms INTEGER NOT NULL,
                    PRIMARY KEY (goal_id, target_kind, target_id)
                )",
                "CREATE TABLE plugin_tasks_message_proposals (
                    id INTEGER PRIMARY KEY, message_id INTEGER NOT NULL, body TEXT NOT NULL
                )",
                "CREATE TABLE plugin_tasks_work_assignments (
                    id INTEGER PRIMARY KEY, thread_id INTEGER NOT NULL, principal_kind TEXT NOT NULL,
                    agent_id TEXT, role TEXT NOT NULL, assigned_by TEXT, assigned_at_ms INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_tasks_work_evidence (
                    id INTEGER PRIMARY KEY, thread_id INTEGER NOT NULL, kind TEXT NOT NULL,
                    external_uri TEXT NOT NULL, external_id TEXT, commit_sha TEXT, state TEXT NOT NULL,
                    trust_level TEXT NOT NULL, source_plugin TEXT NOT NULL, payload_json TEXT NOT NULL,
                    observed_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_tasks_work_checks (
                    id INTEGER PRIMARY KEY, thread_id INTEGER NOT NULL, kind TEXT NOT NULL,
                    label TEXT NOT NULL, target_ref TEXT, required INTEGER NOT NULL, status TEXT NOT NULL,
                    satisfied_by_evidence_id INTEGER, satisfied_by_actor_kind TEXT,
                    satisfied_by_actor_id TEXT, satisfied_at_ms INTEGER, waive_reason TEXT,
                    created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_tasks_work_relations (
                    id INTEGER PRIMARY KEY, from_thread_id INTEGER NOT NULL, to_thread_id INTEGER NOT NULL,
                    kind TEXT NOT NULL, note TEXT, created_by TEXT NOT NULL, created_at_ms INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_tasks_work_events (
                    id INTEGER PRIMARY KEY, thread_id INTEGER NOT NULL, kind TEXT NOT NULL,
                    from_status TEXT, to_status TEXT, actor_kind TEXT NOT NULL, actor_id TEXT,
                    reason TEXT, evidence_id INTEGER, payload_json TEXT NOT NULL,
                    idempotency_key TEXT, at_ms INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_tasks_workers (
                    id INTEGER PRIMARY KEY, task INTEGER, run TEXT, key TEXT, tool_use TEXT,
                    source TEXT, kind TEXT, name TEXT, part TEXT, state TEXT, last TEXT,
                    tokens INTEGER, tools INTEGER, account TEXT, machine TEXT,
                    started INTEGER, ended INTEGER
                )",
                "CREATE TABLE plugin_tasks_streams (
                    file TEXT PRIMARY KEY, offset INTEGER NOT NULL, task INTEGER,
                    doing TEXT, tokens INTEGER
                )",
                "CREATE TABLE plugin_tasks_chrome_tasks (
                    task INTEGER PRIMARY KEY, device INTEGER NOT NULL, at INTEGER NOT NULL, thread_id INTEGER
                )",
                "CREATE TABLE plugin_tasks_dependencies (
                    subject_kind TEXT NOT NULL, subject_id TEXT NOT NULL, connection_id TEXT NOT NULL,
                    capability TEXT NOT NULL, origin TEXT NOT NULL, thread_id INTEGER,
                    created_at_ms INTEGER NOT NULL, last_used_at_ms INTEGER,
                    PRIMARY KEY (subject_kind, subject_id, connection_id, capability)
                )",
            ],
        )
        .await;

        // 3. Run bridge migration once and verify 100% lossless copy.
        let first = migrate_legacy_tasks_to_plugin_tables(&conn).await.unwrap();
        assert!(!first.already_migrated);
        assert!(!first.plugin_tables_absent);
        // 2 thread_work + 17 other legacy rows (routine dependency excluded) = 19 rows copied.
        assert_eq!(first.rows_copied, 19);

        // Verify exact counts across all 19 target tables.
        for (table, expected) in [
            ("plugin_tasks_thread_work", 2_i64),
            ("plugin_tasks_plan_steps", 1),
            ("plugin_tasks_artifacts", 1),
            ("plugin_tasks_links", 1),
            ("plugin_tasks_saved_views", 1),
            ("plugin_tasks_projects", 1),
            ("plugin_tasks_areas", 1),
            ("plugin_tasks_goal_links", 1),
            ("plugin_tasks_message_proposals", 1),
            ("plugin_tasks_work_assignments", 1),
            ("plugin_tasks_work_evidence", 1),
            ("plugin_tasks_work_checks", 1),
            ("plugin_tasks_work_relations", 1),
            ("plugin_tasks_work_events", 1),
            ("plugin_tasks_workers", 1),
            ("plugin_tasks_streams", 1),
            ("plugin_tasks_chrome_tasks", 1),
            ("plugin_tasks_dependencies", 1),
        ] {
            assert_eq!(
                scalar_i64(&conn, &format!("SELECT COUNT(*) FROM {table}")).await,
                expected,
                "table {table}"
            );
        }

        // Verify task_id, room_id, title join, and monotonic seq preservation.
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT task_id FROM plugin_tasks_thread_work WHERE room_id = 10"
            )
            .await,
            42
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT task_id FROM plugin_tasks_thread_work WHERE room_id = 11"
            )
            .await,
            43
        );
        let title_10: String = conn
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT title FROM plugin_tasks_thread_work WHERE room_id = 10".to_owned(),
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get_by_index(0)
            .unwrap();
        assert_eq!(title_10, "Primary Task");
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT next_task_id FROM plugin_tasks_seq WHERE id = 1"
            )
            .await,
            100
        );

        // Verify settings marker was recorded.
        let marker: String = conn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "SELECT value FROM settings WHERE key = ?",
                vec![LEGACY_MIGRATED_KEY.into()],
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get_by_index(0)
            .unwrap();
        assert_eq!(marker, "1");

        // 4. Second invocation must be an idempotent no-op.
        let second = migrate_legacy_tasks_to_plugin_tables(&conn).await.unwrap();
        assert_eq!(
            second,
            LegacyTasksMigrationReport {
                already_migrated: true,
                plugin_tables_absent: false,
                rows_copied: 0,
            }
        );
    }
}
