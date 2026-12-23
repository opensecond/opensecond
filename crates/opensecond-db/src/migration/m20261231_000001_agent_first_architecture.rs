//! Agent-first ontology, durable execution token leases, and USD execution budget reservations.
//!
//! Executes strictly under `PRAGMA foreign_keys = ON` (never toggling foreign keys off or
//! relying on `defer_foreign_keys` inside `SeaORM`'s write transaction):
//!
//! 1. Snapshots all 12 FK-affected tables (`approval_requests`, `agent_spend`,
//!    `approval_files`, `approval_slack_posts`, `approval_link_nonces`, `agent_channels`,
//!    `agent_tools`, `agent_accounts`, `agent_threads`, `approval_policies`,
//!    `trusted_requesters`, `approval_exemptions`) into `temp.*` with row counts and
//!    `sqlite_sequence` values, clears blockers in reverse topological order, rebuilds
//!    `configured_agents` (`room_id` -> nullable `dm_room_id`, drops `made_room`, adds
//!    `max_concurrent_threads`, 2-pass self-FK `reports_to`), and restores all 12 tables in
//!    topological order verifying exact row counts.
//! 2. Normalizes `kind = 'direct'`, `visibility = 'private'`, `parent = NULL` on all Agent DM
//!    rooms and `RoomId::MAIN` (`id = 1`) BEFORE installing `trg_rooms_*` triggers.
//! 3. Creates `thread_delegation_groups`, `execution_token_leases`, and
//!    `execution_budget_reservations` (`thread_id ON DELETE SET NULL`).
//! 4. Adds attribution/delegation/fence columns (each guarded by `has_column`) to `thread_work`,
//!    `messages`, `runs`, `threads`, and `approval_requests`.
//! 5. Backfills `thread_work` (4 fail-closed cases + `root_thread_id` + `delegation_state`),
//!    installs bijection triggers, backfills `messages.author_agent_id` FK-safely (mapping
//!    deleted `message_hops.agent` ids to disabled tombstone `'legacy-orphaned'`), and backfills
//!    `scope_agents`, `runs.agent_id`, and `threads.agent_id`.
//! 6. Asserts `PRAGMA foreign_key_check == 0`, exact row conservation, 0 bijection violations,
//!    and 0 unattributed assistant messages before returning.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::agents::LEGACY_ORPHANED_AGENT_ID as TOMBSTONE_AGENT_ID;
use sea_orm::{DbBackend, Statement, Value};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const MAX_BACKFILL_HOPS: usize = 8;

/// All 12 tables affected by rebuilding `configured_agents`, ordered topologically for restore.
const SNAPSHOT_TABLES_RESTORE_ORDER: &[&str] = &[
    // 1. RESTRICT parent of the 3 approval grandchildren.
    "approval_requests",
    // 2. Grandchildren of approval_requests + second RESTRICT child of configured_agents.
    "approval_files",
    "approval_slack_posts",
    "approval_link_nonces",
    "agent_spend",
    // 3. CASCADE config children of configured_agents (all 7).
    "agent_channels",
    "agent_tools",
    "agent_accounts",
    "agent_threads",
    "approval_policies",
    "trusted_requesters",
    "approval_exemptions",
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
];

const TRIGGERS: &[&str] = &[
    "trg_thread_work_assignee_bijection_insert",
    "trg_thread_work_assignee_bijection_update",
    "trg_rooms_direct_private_insert",
    "trg_rooms_direct_private_update",
    "trg_rooms_kind_insert",
    "trg_rooms_kind_update",
];

const NEW_INDEXES_ON_ALTERED_TABLES: &[&str] = &[
    "idx_thread_work_assignee",
    "idx_thread_work_fanout_group",
    "idx_thread_work_parent_thread",
    "idx_thread_work_root_active",
    "idx_messages_author_agent",
    "idx_runs_agent_runtime",
    "idx_threads_agent",
];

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
            "PRAGMA foreign_key_check failed in agent_first_architecture migration: {}",
            details.join(", ")
        )));
    }
    Ok(())
}

struct SnapshotState {
    counts: Vec<(&'static str, i64)>,
    seqs: Vec<(&'static str, Option<i64>)>,
}

async fn snapshot_and_clear_12_tables(
    conn: &SchemaManagerConnection<'_>,
) -> Result<SnapshotState, DbErr> {
    let mut counts = Vec::with_capacity(SNAPSHOT_TABLES_RESTORE_ORDER.len());
    for tbl in SNAPSHOT_TABLES_RESTORE_ORDER {
        let count = count_of(conn, &format!("SELECT COUNT(*) FROM {tbl}")).await?;
        let tmp = format!("_afa_{tbl}");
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
        seqs.push((*tbl, seq_of(conn, tbl).await?));
    }
    for tbl in SNAPSHOT_TABLES_DELETE_ORDER {
        conn.execute_raw(sql(format!("DELETE FROM {tbl}"))).await?;
    }
    Ok(SnapshotState { counts, seqs })
}

async fn restore_12_tables(
    conn: &SchemaManagerConnection<'_>,
    snapshot: SnapshotState,
) -> Result<(), DbErr> {
    for (tbl, expected) in snapshot.counts {
        let tmp = format!("_afa_{tbl}");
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
    Ok(())
}

async fn add_col_if_missing(
    manager: &SchemaManager<'_>,
    table: &str,
    column: &str,
    alter_sql: &str,
) -> Result<(), DbErr> {
    if !manager.has_column(table, column).await? {
        manager.get_connection().execute_raw(sql(alter_sql)).await?;
    }
    Ok(())
}

async fn rebuild_configured_agents_up(conn: &SchemaManagerConnection<'_>) -> Result<i64, DbErr> {
    let saved_agents = count_of(conn, "SELECT COUNT(*) FROM configured_agents").await?;
    let snapshot = snapshot_and_clear_12_tables(conn).await?;

    conn.execute_raw(sql("DROP TABLE IF EXISTS configured_agents_new"))
        .await?;
    conn.execute_raw(sql(
        "CREATE TABLE configured_agents_new ( \
             id                      TEXT PRIMARY KEY NOT NULL, \
             name                    TEXT NOT NULL, \
             persona                 TEXT, \
             principal               TEXT NOT NULL, \
             dm_room_id              INTEGER UNIQUE REFERENCES rooms (id) ON DELETE SET NULL, \
             project_id              INTEGER REFERENCES projects (id) ON DELETE SET NULL, \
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
             CHECK (reports_to IS NULL OR reports_to <> id) \
         )",
    ))
    .await?;

    // Pass 1: insert every row with reports_to = NULL for order-independent self-FK safety.
    conn.execute_raw(sql("INSERT INTO configured_agents_new ( \
             id, name, persona, principal, dm_room_id, project_id, spend_cap_cents, \
             spend_currency, enabled, worker_shell, created_at, updated_at, session_scope, \
             home_space, principal_kind, reports_to, budget_limit_cents, budget_spent_cents, \
             visibility_mode, escalation_policy, escalation_note, max_concurrent_threads \
         ) \
         SELECT \
             id, name, persona, principal, room_id, project_id, spend_cap_cents, \
             spend_currency, enabled, worker_shell, created_at, updated_at, session_scope, \
             home_space, principal_kind, NULL, budget_limit_cents, budget_spent_cents, \
             visibility_mode, escalation_policy, escalation_note, 4 \
         FROM configured_agents"))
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

    restore_12_tables(conn, snapshot).await?;
    Ok(saved_agents)
}

async fn ensure_tombstone_agent(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    let exists = count_of(
        conn,
        &format!("SELECT COUNT(*) FROM configured_agents WHERE id = '{TOMBSTONE_AGENT_ID}'"),
    )
    .await?;
    if exists == 0 {
        let now_ms = count_of(
            conn,
            "SELECT COALESCE(MAX(updated_at), 0) FROM configured_agents",
        )
        .await?;
        conn.execute_raw(sqlv(
            "INSERT INTO configured_agents ( \
                 id, name, persona, principal, dm_room_id, project_id, spend_cap_cents, \
                 spend_currency, enabled, worker_shell, created_at, updated_at, session_scope, \
                 home_space, principal_kind, reports_to, budget_limit_cents, budget_spent_cents, \
                 visibility_mode, escalation_policy, escalation_note, max_concurrent_threads \
             ) VALUES (?, 'Orphaned Legacy Agent', NULL, 'unassigned', NULL, NULL, NULL, \
                 NULL, 0, 0, ?, ?, 'per_channel', 1, 'external_principal', NULL, NULL, 0, \
                 'team_drawer', 'direct_owner', NULL, 1)",
            vec![TOMBSTONE_AGENT_ID.into(), now_ms.into(), now_ms.into()],
        ))
        .await?;
    }
    Ok(())
}

struct TwRow {
    room_id: i64,
    owner: String,
    status: String,
    has_decision: bool,
    origin_room: Option<i64>,
}

type TwUpdate = (
    i64,
    &'static str,
    &'static str,
    Option<String>,
    Option<i64>,
    Option<&'static str>,
);

#[expect(
    clippy::too_many_lines,
    reason = "single cohesive thread_work backfill keeping FK and attribution invariants together"
)]
async fn backfill_thread_work(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    let dm_rows = conn
        .query_all_raw(sql(
            "SELECT id, dm_room_id FROM configured_agents WHERE dm_room_id IS NOT NULL AND id <> 'main'",
        ))
        .await?;
    let mut non_main_dm_to_agent: BTreeMap<i64, String> = BTreeMap::new();
    for row in dm_rows {
        let id: String = row.try_get_by_index(0)?;
        let room_id: i64 = row.try_get_by_index(1)?;
        non_main_dm_to_agent.insert(room_id, id);
    }

    let space_rows = conn.query_all_raw(sql("SELECT id FROM spaces")).await?;
    let valid_spaces: BTreeSet<i64> = space_rows
        .into_iter()
        .filter_map(|r| r.try_get_by_index::<i64>(0).ok())
        .collect();

    let room_rows = conn
        .query_all_raw(sql("SELECT id, parent, space_id, kind FROM rooms"))
        .await?;
    let mut room_parent: BTreeMap<i64, Option<i64>> = BTreeMap::new();
    let mut room_space: BTreeMap<i64, i64> = BTreeMap::new();
    let mut room_kind: BTreeMap<i64, String> = BTreeMap::new();
    for row in room_rows {
        let id: i64 = row.try_get_by_index(0)?;
        let parent: Option<i64> = row.try_get_by_index(1)?;
        let space_id: i64 = row.try_get_by_index(2)?;
        let kind: String = row.try_get_by_index(3)?;
        room_parent.insert(id, parent);
        room_space.insert(id, space_id);
        room_kind.insert(id, kind);
    }

    let active_run_rows = conn
        .query_all_raw(sql(
            "SELECT DISTINCT thread_id FROM runs WHERE thread_id IS NOT NULL AND ended IS NULL",
        ))
        .await?;
    let active_run_threads: BTreeSet<i64> = active_run_rows
        .into_iter()
        .filter_map(|r| r.try_get_by_index::<i64>(0).ok())
        .collect();

    let tw_rows = conn
        .query_all_raw(sql(
            "SELECT room_id, owner, status, decision, origin_room, parent_thread_id, \
                    requested_by, verified_requester \
             FROM thread_work",
        ))
        .await?;

    let mut parent_thread_map: BTreeMap<i64, Option<i64>> = BTreeMap::new();
    let mut external_map: BTreeMap<i64, bool> = BTreeMap::new();
    let mut rows = Vec::with_capacity(tw_rows.len());
    for row in tw_rows {
        let room_id: i64 = row.try_get_by_index(0)?;
        let owner: String = row.try_get_by_index(1)?;
        let status: String = row.try_get_by_index(2)?;
        let decision: Option<String> = row.try_get_by_index(3)?;
        let origin_room: Option<i64> = row.try_get_by_index(4)?;
        let parent_thread_id: Option<i64> = row.try_get_by_index(5)?;
        let requested_by: Option<String> = row.try_get_by_index(6)?;
        let verified_requester: Option<String> = row.try_get_by_index(7)?;
        parent_thread_map.insert(room_id, parent_thread_id);
        external_map.insert(
            room_id,
            requested_by.is_some() || verified_requester.is_some(),
        );
        rows.push(TwRow {
            room_id,
            owner,
            status,
            has_decision: decision.is_some(),
            origin_room,
        });
    }

    let mut need_tombstone = false;
    let mut updates: Vec<TwUpdate> = Vec::with_capacity(rows.len());

    for tw in rows {
        // Compute root_thread_id along parent_thread_id.
        let mut root = tw.room_id;
        let mut visited = BTreeSet::from([tw.room_id]);
        for _ in 0..MAX_BACKFILL_HOPS {
            match parent_thread_map.get(&root).copied().flatten() {
                Some(parent)
                    if parent_thread_map.contains_key(&parent) && visited.insert(parent) =>
                {
                    root = parent;
                }
                _ => break,
            }
        }
        let root_thread_id = Some(root);

        if tw.owner != "assistant" {
            // Case A: Human task (normalizes legacy 'person' rows to canonical 'owner').
            updates.push((tw.room_id, "owner", "human", None, root_thread_id, None));
            continue;
        }

        // Case B: origin_room or nearest top-level ancestor matches non-main dm_room_id.
        let mut matched_agent = tw
            .origin_room
            .and_then(|r| non_main_dm_to_agent.get(&r).cloned());
        if matched_agent.is_none() {
            let mut cur = tw.room_id;
            let mut seen = BTreeSet::new();
            for _ in 0..=MAX_BACKFILL_HOPS {
                if !seen.insert(cur) {
                    break;
                }
                if let Some(agent) = non_main_dm_to_agent.get(&cur) {
                    matched_agent = Some(agent.clone());
                    break;
                }
                let kind = room_kind.get(&cur).map(String::as_str);
                if kind.is_some_and(|k| k == "ongoing" || k == "direct") {
                    break;
                }
                match room_parent.get(&cur).copied().flatten() {
                    Some(p) => cur = p,
                    None => break,
                }
            }
        }

        let assignee_id = if let Some(agent) = matched_agent {
            agent
        } else {
            // Case C: external requester on self/ancestor within 8 hops, or missing space_id.
            let mut has_ext = false;
            let mut cur = Some(tw.room_id);
            let mut seen = BTreeSet::new();
            for _ in 0..=MAX_BACKFILL_HOPS {
                let Some(id) = cur else { break };
                if !seen.insert(id) {
                    break;
                }
                if external_map.get(&id).copied().unwrap_or(false) {
                    has_ext = true;
                    break;
                }
                cur = parent_thread_map.get(&id).copied().flatten();
            }
            let space_missing = room_space
                .get(&tw.room_id)
                .is_none_or(|sid| !valid_spaces.contains(sid));
            if has_ext || space_missing {
                need_tombstone = true;
                TOMBSTONE_AGENT_ID.to_owned()
            } else {
                // Case D: owner's assistant task.
                "main".to_owned()
            }
        };

        let delegation_state = if tw.status == "done" {
            "completed"
        } else if tw.status == "canceled" {
            "canceled"
        } else if tw.has_decision || tw.status == "waiting" {
            "waiting_approval"
        } else if active_run_threads.contains(&tw.room_id) {
            "running"
        } else {
            "queued"
        };

        updates.push((
            tw.room_id,
            "assistant",
            "agent",
            Some(assignee_id),
            root_thread_id,
            Some(delegation_state),
        ));
    }

    if need_tombstone {
        ensure_tombstone_agent(conn).await?;
    }

    for (room_id, owner, kind, agent_id, root_thread_id, delegation_state) in updates {
        conn.execute_raw(sqlv(
            "UPDATE thread_work \
             SET owner = ?, assignee_kind = ?, assignee_agent_id = ?, root_thread_id = ?, delegation_state = ? \
             WHERE room_id = ?",
            vec![
                owner.into(),
                kind.into(),
                agent_id.into(),
                root_thread_id.into(),
                delegation_state.into(),
                room_id.into(),
            ],
        ))
        .await?;
    }

    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "single cohesive message attribution and roster normalization pass"
)]
async fn backfill_messages_and_rosters(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    // Check if any message_hops.agent refers to a deleted Agent not in configured_agents.
    let missing_hop_agents = count_of(
        conn,
        "SELECT COUNT(*) FROM message_hops mh \
         WHERE NOT EXISTS (SELECT 1 FROM configured_agents ca WHERE ca.id = mh.agent)",
    )
    .await?;
    if missing_hop_agents > 0 {
        ensure_tombstone_agent(conn).await?;
    }

    // 1. From message_hops (FK-safe for deleted historical agents).
    conn.execute_raw(sqlv(
        "UPDATE messages \
         SET author_agent_id = COALESCE( \
                 (SELECT ca.id FROM configured_agents ca \
                  JOIN message_hops mh ON mh.agent = ca.id \
                  WHERE mh.message_id = messages.id), \
                 ? \
             ), \
             hop = COALESCE( \
                 (SELECT MAX(mh.hop, 0) FROM message_hops mh WHERE mh.message_id = messages.id), \
                 0 \
             ) \
         WHERE author = 'assistant' \
           AND author_agent_id IS NULL \
           AND EXISTS (SELECT 1 FROM message_hops mh WHERE mh.message_id = messages.id)",
        vec![TOMBSTONE_AGENT_ID.into()],
    ))
    .await?;

    // 2. Remaining assistant messages in direct DM rooms -> room's Agent.
    conn.execute_raw(sql("UPDATE messages \
         SET author_agent_id = ( \
             SELECT ca.id FROM configured_agents ca WHERE ca.dm_room_id = messages.room_id \
         ) \
         WHERE author = 'assistant' \
           AND author_agent_id IS NULL \
           AND EXISTS ( \
               SELECT 1 FROM rooms r \
               JOIN configured_agents ca ON ca.dm_room_id = r.id \
               WHERE r.id = messages.room_id AND r.kind = 'direct' \
           )"))
        .await?;

    // 3. Remaining assistant messages in bounded Threads with assignee_agent_id -> assignee.
    conn.execute_raw(sql("UPDATE messages \
         SET author_agent_id = ( \
             SELECT tw.assignee_agent_id FROM thread_work tw WHERE tw.room_id = messages.room_id \
         ) \
         WHERE author = 'assistant' \
           AND author_agent_id IS NULL \
           AND EXISTS ( \
               SELECT 1 FROM thread_work tw \
               WHERE tw.room_id = messages.room_id AND tw.assignee_agent_id IS NOT NULL \
           )"))
        .await?;

    // 4. Remaining assistant messages -> 'main'.
    conn.execute_raw(sql("UPDATE messages \
         SET author_agent_id = 'main' \
         WHERE author = 'assistant' AND author_agent_id IS NULL"))
        .await?;

    // Backfill scope_agents for DM rooms and assigned bounded Threads.
    conn.execute_raw(sql(
        "INSERT OR IGNORE INTO scope_agents (scope_id, agent, mode, lane_policy, role, added_by, added_at) \
         SELECT dm_room_id, id, 'active', 'per_channel', 'member', 'migration', updated_at \
         FROM configured_agents \
         WHERE dm_room_id IS NOT NULL",
    ))
    .await?;
    conn.execute_raw(sql(
        "INSERT OR IGNORE INTO scope_agents (scope_id, agent, mode, lane_policy, role, added_by, added_at) \
         SELECT room_id, assignee_agent_id, 'mention', 'per_channel', 'member', 'migration', updated \
         FROM thread_work \
         WHERE assignee_agent_id IS NOT NULL",
    ))
    .await?;

    // Backfill runs.agent_id and threads.agent_id.
    conn.execute_raw(sql("UPDATE runs \
         SET agent_id = ( \
             SELECT tw.assignee_agent_id FROM thread_work tw \
             WHERE tw.room_id = runs.thread_id AND tw.assignee_agent_id IS NOT NULL \
         ) \
         WHERE agent_id IS NULL AND thread_id IS NOT NULL \
           AND EXISTS ( \
               SELECT 1 FROM thread_work tw \
               WHERE tw.room_id = runs.thread_id AND tw.assignee_agent_id IS NOT NULL \
           )"))
        .await?;
    conn.execute_raw(sql("UPDATE runs \
         SET agent_id = ( \
             SELECT ca.id FROM configured_agents ca WHERE ca.dm_room_id = runs.thread_id \
         ) \
         WHERE agent_id IS NULL AND thread_id IS NOT NULL \
           AND EXISTS (SELECT 1 FROM configured_agents ca WHERE ca.dm_room_id = runs.thread_id)"))
        .await?;

    conn.execute_raw(sql("UPDATE threads \
         SET agent_id = ( \
             SELECT tw.assignee_agent_id FROM thread_work tw \
             WHERE tw.room_id = threads.thread_id AND tw.assignee_agent_id IS NOT NULL \
         ) \
         WHERE direct = 0 AND agent_id IS NULL AND thread_id IS NOT NULL \
           AND EXISTS ( \
               SELECT 1 FROM thread_work tw \
               WHERE tw.room_id = threads.thread_id AND tw.assignee_agent_id IS NOT NULL \
           )"))
        .await?;
    conn.execute_raw(sql(
        "UPDATE threads \
         SET agent_id = ( \
             SELECT ca.id FROM configured_agents ca WHERE ca.dm_room_id = threads.thread_id \
         ) \
         WHERE direct = 0 AND agent_id IS NULL AND thread_id IS NOT NULL \
           AND EXISTS (SELECT 1 FROM configured_agents ca WHERE ca.dm_room_id = threads.thread_id)",
    ))
    .await?;

    Ok(())
}

async fn install_room_triggers(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    for stmt in [
        "CREATE TRIGGER IF NOT EXISTS trg_rooms_kind_insert \
         BEFORE INSERT ON rooms \
         WHEN NEW.kind NOT IN ('ongoing', 'direct', 'bounded') \
         BEGIN \
             SELECT RAISE(ABORT, 'rooms.kind must be ongoing, direct, or bounded'); \
         END",
        "CREATE TRIGGER IF NOT EXISTS trg_rooms_kind_update \
         BEFORE UPDATE OF kind ON rooms \
         WHEN NEW.kind NOT IN ('ongoing', 'direct', 'bounded') \
         BEGIN \
             SELECT RAISE(ABORT, 'rooms.kind must be ongoing, direct, or bounded'); \
         END",
        "CREATE TRIGGER IF NOT EXISTS trg_rooms_direct_private_insert \
         BEFORE INSERT ON rooms \
         WHEN NEW.kind = 'direct' AND (NEW.visibility <> 'private' OR NEW.parent IS NOT NULL) \
         BEGIN \
             SELECT RAISE(ABORT, 'direct DM rooms must be private and top-level (parent IS NULL)'); \
         END",
        "CREATE TRIGGER IF NOT EXISTS trg_rooms_direct_private_update \
         BEFORE UPDATE OF kind, visibility, parent ON rooms \
         WHEN NEW.kind = 'direct' AND (NEW.visibility <> 'private' OR NEW.parent IS NOT NULL) \
         BEGIN \
             SELECT RAISE(ABORT, 'direct DM rooms must be private and top-level (parent IS NULL)'); \
         END",
    ] {
        conn.execute_raw(sql(stmt)).await?;
    }
    Ok(())
}

async fn install_bijection_triggers(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    for stmt in [
        "CREATE TRIGGER IF NOT EXISTS trg_thread_work_assignee_bijection_insert \
         BEFORE INSERT ON thread_work \
         WHEN NOT ( \
             (NEW.assignee_kind = 'human' AND NEW.assignee_agent_id IS NULL AND NEW.owner = 'owner') \
             OR \
             (NEW.assignee_kind = 'agent' AND NEW.assignee_agent_id IS NOT NULL AND NEW.owner = 'assistant') \
         ) \
         BEGIN \
             SELECT RAISE(ABORT, 'thread_work assignee_kind/assignee_agent_id/owner bijection violated'); \
         END",
        "CREATE TRIGGER IF NOT EXISTS trg_thread_work_assignee_bijection_update \
         BEFORE UPDATE OF assignee_kind, assignee_agent_id, owner ON thread_work \
         WHEN NOT ( \
             (NEW.assignee_kind = 'human' AND NEW.assignee_agent_id IS NULL AND NEW.owner = 'owner') \
             OR \
             (NEW.assignee_kind = 'agent' AND NEW.assignee_agent_id IS NOT NULL AND NEW.owner = 'assistant') \
         ) \
         BEGIN \
             SELECT RAISE(ABORT, 'thread_work assignee_kind/assignee_agent_id/owner bijection violated'); \
         END",
    ] {
        conn.execute_raw(sql(stmt)).await?;
    }
    Ok(())
}

async fn verify_postconditions(
    conn: &SchemaManagerConnection<'_>,
    expected_rooms: i64,
    expected_messages: i64,
    expected_thread_work: i64,
    min_agents: i64,
) -> Result<(), DbErr> {
    let rooms = count_of(conn, "SELECT COUNT(*) FROM rooms").await?;
    let messages = count_of(conn, "SELECT COUNT(*) FROM messages").await?;
    let tw = count_of(conn, "SELECT COUNT(*) FROM thread_work").await?;
    let agents = count_of(conn, "SELECT COUNT(*) FROM configured_agents").await?;
    if rooms != expected_rooms || messages != expected_messages || tw != expected_thread_work {
        return Err(DbErr::Custom(format!(
            "row conservation failed: rooms {expected_rooms}->{rooms}, messages {expected_messages}->{messages}, thread_work {expected_thread_work}->{tw}"
        )));
    }
    if agents < min_agents {
        return Err(DbErr::Custom(format!(
            "configured_agents lost rows: expected >= {min_agents}, got {agents}"
        )));
    }
    let bad_bijection = count_of(
        conn,
        "SELECT COUNT(*) FROM thread_work WHERE NOT ( \
             (assignee_kind = 'human' AND assignee_agent_id IS NULL AND owner = 'owner') \
             OR \
             (assignee_kind = 'agent' AND assignee_agent_id IS NOT NULL AND owner = 'assistant') \
         )",
    )
    .await?;
    if bad_bijection != 0 {
        return Err(DbErr::Custom(format!(
            "{bad_bijection} thread_work rows violate assignee bijection"
        )));
    }
    let bad_direct = count_of(
        conn,
        "SELECT COUNT(*) FROM rooms WHERE kind = 'direct' AND (visibility <> 'private' OR parent IS NOT NULL)",
    )
    .await?;
    if bad_direct != 0 {
        return Err(DbErr::Custom(format!(
            "{bad_direct} direct DM rooms are not private and top-level"
        )));
    }
    let unattributed = count_of(
        conn,
        "SELECT COUNT(*) FROM messages WHERE author = 'assistant' AND author_agent_id IS NULL",
    )
    .await?;
    if unattributed != 0 {
        return Err(DbErr::Custom(format!(
            "{unattributed} assistant messages have NULL author_agent_id"
        )));
    }
    check_foreign_keys(conn).await
}

async fn drop_col_if_present(
    manager: &SchemaManager<'_>,
    table: &str,
    column: &str,
) -> Result<(), DbErr> {
    if manager.has_column(table, column).await? {
        manager
            .get_connection()
            .execute_raw(sql(format!("ALTER TABLE {table} DROP COLUMN {column}")))
            .await?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "ordered FK-safe rollback rebuilding configured_agents and all 12 dependent tables"
)]
async fn rebuild_configured_agents_down(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    conn.execute_raw(sql("DROP TABLE IF EXISTS temp._afa_down_made_rooms"))
        .await?;
    conn.execute_raw(sql(
        "CREATE TEMP TABLE _afa_down_made_rooms (agent_id TEXT PRIMARY KEY NOT NULL, room_id INTEGER NOT NULL)",
    ))
    .await?;

    // Synthesize private DM rooms for any headless Agents (dm_room_id IS NULL).
    let headless = conn
        .query_all_raw(sql(
            "SELECT id, name, home_space, updated_at FROM configured_agents WHERE dm_room_id IS NULL",
        ))
        .await?;
    for row in headless {
        let id: String = row.try_get_by_index(0)?;
        let name: String = row.try_get_by_index(1)?;
        let home_space: i64 = row.try_get_by_index(2)?;
        let updated_at: i64 = row.try_get_by_index(3)?;
        conn.execute_raw(sqlv(
            "INSERT INTO rooms (name, created_at, parent, space_id, visibility, kind) \
             VALUES (?, ?, 1, ?, 'private', 'ongoing')",
            vec![name.into(), updated_at.into(), home_space.into()],
        ))
        .await?;
        let new_room_id = count_of(conn, "SELECT last_insert_rowid()").await?;
        conn.execute_raw(sqlv(
            "UPDATE configured_agents SET dm_room_id = ? WHERE id = ?",
            vec![new_room_id.into(), id.clone().into()],
        ))
        .await?;
        conn.execute_raw(sqlv(
            "INSERT INTO temp._afa_down_made_rooms (agent_id, room_id) VALUES (?, ?)",
            vec![id.into(), new_room_id.into()],
        ))
        .await?;
    }

    let saved_agents = count_of(conn, "SELECT COUNT(*) FROM configured_agents").await?;
    let snapshot = snapshot_and_clear_12_tables(conn).await?;

    conn.execute_raw(sql("DROP TABLE IF EXISTS configured_agents_old"))
        .await?;
    conn.execute_raw(sql("CREATE TABLE configured_agents_old ( \
             id                  TEXT PRIMARY KEY NOT NULL, \
             name                TEXT NOT NULL, \
             persona             TEXT, \
             principal           TEXT NOT NULL, \
             room_id             INTEGER NOT NULL UNIQUE, \
             project_id          INTEGER, \
             spend_cap_cents     INTEGER, \
             spend_currency      TEXT, \
             enabled             INTEGER NOT NULL DEFAULT 1, \
             created_at          INTEGER NOT NULL, \
             updated_at          INTEGER NOT NULL, \
             worker_shell        INTEGER NOT NULL DEFAULT 0, \
             made_room           INTEGER NOT NULL DEFAULT 0, \
             session_scope       TEXT NOT NULL DEFAULT 'per_channel', \
             home_space          INTEGER NOT NULL DEFAULT 1, \
             principal_kind      TEXT NOT NULL DEFAULT 'internal_specialist', \
             reports_to          TEXT, \
             budget_limit_cents  INTEGER, \
             budget_spent_cents  INTEGER NOT NULL DEFAULT 0, \
             visibility_mode     TEXT NOT NULL DEFAULT 'auto', \
             escalation_policy   TEXT NOT NULL DEFAULT 'one_hop', \
             escalation_note     TEXT \
         )"))
        .await?;

    conn.execute_raw(sql("INSERT INTO configured_agents_old ( \
             id, name, persona, principal, room_id, project_id, spend_cap_cents, \
             spend_currency, enabled, created_at, updated_at, worker_shell, made_room, \
             session_scope, home_space, principal_kind, reports_to, budget_limit_cents, \
             budget_spent_cents, visibility_mode, escalation_policy, escalation_note \
         ) \
         SELECT \
             c.id, c.name, c.persona, c.principal, c.dm_room_id, c.project_id, c.spend_cap_cents, \
             c.spend_currency, c.enabled, c.created_at, c.updated_at, c.worker_shell, \
             CASE WHEN m.agent_id IS NOT NULL THEN 1 ELSE 0 END, \
             c.session_scope, c.home_space, c.principal_kind, c.reports_to, c.budget_limit_cents, \
             c.budget_spent_cents, c.visibility_mode, c.escalation_policy, c.escalation_note \
         FROM configured_agents c \
         LEFT JOIN temp._afa_down_made_rooms m ON m.agent_id = c.id"))
        .await?;

    let copied_agents = count_of(conn, "SELECT COUNT(*) FROM configured_agents_old").await?;
    if copied_agents != saved_agents {
        return Err(DbErr::Custom(format!(
            "configured_agents rollback mismatch: expected {saved_agents}, got {copied_agents}"
        )));
    }

    conn.execute_raw(sql("UPDATE configured_agents SET reports_to = NULL"))
        .await?;
    conn.execute_raw(sql("DROP TABLE configured_agents"))
        .await?;
    conn.execute_raw(sql(
        "ALTER TABLE configured_agents_old RENAME TO configured_agents",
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

    restore_12_tables(conn, snapshot).await?;
    conn.execute_raw(sql("DROP TABLE IF EXISTS temp._afa_down_made_rooms"))
        .await?;
    Ok(())
}

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    clippy::too_many_lines,
    reason = "async_trait elides SchemaManager's lifetime and up()/down() orchestrate ordered migration steps"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let expected_rooms = count_of(conn, "SELECT COUNT(*) FROM rooms").await?;
        let expected_messages = count_of(conn, "SELECT COUNT(*) FROM messages").await?;
        let expected_thread_work = count_of(conn, "SELECT COUNT(*) FROM thread_work").await?;

        // Step 1-5: Rebuild configured_agents only if not yet migrated (idempotent re-run).
        let min_agents = if manager
            .has_column("configured_agents", "dm_room_id")
            .await?
        {
            count_of(conn, "SELECT COUNT(*) FROM configured_agents").await?
        } else {
            rebuild_configured_agents_up(conn).await?
        };

        // Step 6: Normalize direct DM rooms AND parent = NULL BEFORE installing triggers.
        conn.execute_raw(sql("UPDATE rooms \
             SET kind = 'direct', visibility = 'private', parent = NULL \
             WHERE id IN (SELECT dm_room_id FROM configured_agents WHERE dm_room_id IS NOT NULL)"))
            .await?;
        conn.execute_raw(sql(
            "UPDATE rooms SET kind = 'direct', visibility = 'private', parent = NULL WHERE id = 1",
        ))
        .await?;
        conn.execute_raw(sql(
            "UPDATE configured_agents SET dm_room_id = 1 WHERE id = 'main' AND dm_room_id IS NULL",
        ))
        .await?;
        install_room_triggers(conn).await?;

        // Step 7: Create new tables & add columns (has_column-guarded).
        conn.execute_raw(sql(
            "CREATE TABLE IF NOT EXISTS thread_delegation_groups ( \
                 id                          TEXT PRIMARY KEY NOT NULL, \
                 parent_thread_id            INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
                 delegated_by_agent_id       TEXT NOT NULL REFERENCES configured_agents (id) ON DELETE RESTRICT, \
                 rollup_policy               TEXT NOT NULL DEFAULT 'on_all_siblings_terminal' \
                                             CHECK (rollup_policy IN ('on_all_siblings_terminal', 'on_each_terminal', 'manual')), \
                 dependency_failure_policy   TEXT NOT NULL DEFAULT 'cancel_dependents' \
                                             CHECK (dependency_failure_policy IN ('cancel_dependents', 'block_dependents')), \
                 fail_fast                   INTEGER NOT NULL DEFAULT 0 CHECK (fail_fast IN (0, 1)), \
                 expected_count              INTEGER NOT NULL CHECK (expected_count BETWEEN 1 AND 12), \
                 summary_title               TEXT, \
                 total_reserved_cents        INTEGER NOT NULL DEFAULT 0 CHECK (total_reserved_cents >= 0), \
                 rollup_claimed_at           INTEGER, \
                 rollup_message_id           INTEGER REFERENCES messages (id) ON DELETE SET NULL, \
                 rollup_wake_acked_at        INTEGER, \
                 created_at                  INTEGER NOT NULL, \
                 closed_at                   INTEGER \
             )",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS idx_delegation_groups_parent \
             ON thread_delegation_groups (parent_thread_id)",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS idx_delegation_groups_unclaimed \
             ON thread_delegation_groups (parent_thread_id) WHERE rollup_claimed_at IS NULL",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS idx_delegation_groups_unacked \
             ON thread_delegation_groups (id) \
             WHERE rollup_message_id IS NOT NULL AND rollup_wake_acked_at IS NULL",
        ))
        .await?;

        conn.execute_raw(sql(
            "CREATE TABLE IF NOT EXISTS execution_token_leases ( \
                 token_hash          BLOB PRIMARY KEY NOT NULL CHECK (length(token_hash) = 32), \
                 actor_agent_id      TEXT NOT NULL REFERENCES configured_agents (id) ON DELETE RESTRICT, \
                 space_id            INTEGER NOT NULL REFERENCES spaces (id), \
                 scope_id            INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
                 thread_id           INTEGER REFERENCES rooms (id) ON DELETE SET NULL, \
                 run_id              INTEGER REFERENCES runs (id) ON DELETE SET NULL, \
                 session_id          TEXT, \
                 runtime_kind        TEXT NOT NULL CHECK (runtime_kind IN ('coding_runner', 'cloud_vm')), \
                 policy              TEXT NOT NULL CHECK (policy IN ('guarded', 'coding')), \
                 allowed_endpoint    TEXT NOT NULL CHECK (allowed_endpoint IN ('runner', 'hut', 'vm')), \
                 fence_token         INTEGER NOT NULL CHECK (fence_token >= 1), \
                 issued_at_ms        INTEGER NOT NULL, \
                 expires_at_ms       INTEGER, \
                 revoked_at_ms       INTEGER \
             )",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS idx_token_leases_agent_active \
             ON execution_token_leases (actor_agent_id) WHERE revoked_at_ms IS NULL",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS idx_token_leases_thread_fence \
             ON execution_token_leases (thread_id, fence_token) WHERE revoked_at_ms IS NULL",
        ))
        .await?;

        conn.execute_raw(sql(
            "CREATE TABLE IF NOT EXISTS execution_budget_reservations ( \
                 id                  TEXT PRIMARY KEY NOT NULL, \
                 agent_id            TEXT NOT NULL REFERENCES configured_agents (id) ON DELETE RESTRICT, \
                 thread_id           INTEGER REFERENCES rooms (id) ON DELETE SET NULL, \
                 run_id              INTEGER REFERENCES runs (id) ON DELETE SET NULL, \
                 kind                TEXT NOT NULL CHECK (kind IN ('execution_turn', 'delegation_hold')), \
                 period_month        TEXT NOT NULL, \
                 reserved_cents      INTEGER NOT NULL CHECK (reserved_cents >= 0), \
                 settled_cents       INTEGER NOT NULL DEFAULT 0 CHECK (settled_cents >= 0), \
                 state               TEXT NOT NULL CHECK (state IN ('reserved', 'settled', 'released')), \
                 fence_token         INTEGER NOT NULL CHECK (fence_token >= 1), \
                 created_at          INTEGER NOT NULL, \
                 updated_at          INTEGER NOT NULL \
             )",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS idx_budget_res_agent_month \
             ON execution_budget_reservations (agent_id, period_month, state)",
        ))
        .await?;
        conn.execute_raw(sql("CREATE INDEX IF NOT EXISTS idx_budget_res_thread \
             ON execution_budget_reservations (thread_id, state) WHERE thread_id IS NOT NULL"))
            .await?;

        let need_thread_work_backfill = !manager.has_column("thread_work", "assignee_kind").await?;

        for (col, ddl) in [
            (
                "assignee_kind",
                "ALTER TABLE thread_work ADD COLUMN assignee_kind TEXT NOT NULL DEFAULT 'human' CHECK (assignee_kind IN ('human', 'agent'))",
            ),
            (
                "assignee_agent_id",
                "ALTER TABLE thread_work ADD COLUMN assignee_agent_id TEXT NULL REFERENCES configured_agents (id) ON DELETE RESTRICT",
            ),
            (
                "delegated_by_agent_id",
                "ALTER TABLE thread_work ADD COLUMN delegated_by_agent_id TEXT NULL REFERENCES configured_agents (id) ON DELETE RESTRICT",
            ),
            (
                "root_thread_id",
                "ALTER TABLE thread_work ADD COLUMN root_thread_id INTEGER NULL REFERENCES rooms (id) ON DELETE SET NULL",
            ),
            (
                "delegation_depth",
                "ALTER TABLE thread_work ADD COLUMN delegation_depth INTEGER NOT NULL DEFAULT 0 CHECK (delegation_depth BETWEEN 0 AND 4)",
            ),
            (
                "delegation_state",
                "ALTER TABLE thread_work ADD COLUMN delegation_state TEXT NULL CHECK (delegation_state IS NULL OR delegation_state IN ('queued', 'running', 'waiting_approval', 'waiting_children', 'blocked', 'completed', 'failed', 'canceled'))",
            ),
            (
                "fanout_group_id",
                "ALTER TABLE thread_work ADD COLUMN fanout_group_id TEXT NULL REFERENCES thread_delegation_groups (id) ON DELETE SET NULL",
            ),
            (
                "rollup_policy",
                "ALTER TABLE thread_work ADD COLUMN rollup_policy TEXT NOT NULL DEFAULT 'on_all_siblings_terminal' CHECK (rollup_policy IN ('on_all_siblings_terminal', 'on_each_terminal', 'manual'))",
            ),
            (
                "child_rollup_notified_at",
                "ALTER TABLE thread_work ADD COLUMN child_rollup_notified_at INTEGER NULL",
            ),
            (
                "budget_allocated_cents",
                "ALTER TABLE thread_work ADD COLUMN budget_allocated_cents INTEGER NULL CHECK (budget_allocated_cents IS NULL OR budget_allocated_cents >= 0)",
            ),
            (
                "budget_spent_cents",
                "ALTER TABLE thread_work ADD COLUMN budget_spent_cents INTEGER NOT NULL DEFAULT 0 CHECK (budget_spent_cents >= 0)",
            ),
            (
                "fence_token",
                "ALTER TABLE thread_work ADD COLUMN fence_token INTEGER NOT NULL DEFAULT 1 CHECK (fence_token >= 1)",
            ),
        ] {
            add_col_if_missing(manager, "thread_work", col, ddl).await?;
        }

        for (col, ddl) in [
            (
                "author_agent_id",
                "ALTER TABLE messages ADD COLUMN author_agent_id TEXT NULL REFERENCES configured_agents (id) ON DELETE SET NULL",
            ),
            (
                "hop",
                "ALTER TABLE messages ADD COLUMN hop INTEGER NOT NULL DEFAULT 0 CHECK (hop >= 0)",
            ),
            (
                "run_id",
                "ALTER TABLE messages ADD COLUMN run_id INTEGER NULL REFERENCES runs (id) ON DELETE SET NULL",
            ),
        ] {
            add_col_if_missing(manager, "messages", col, ddl).await?;
        }

        for (col, ddl) in [
            (
                "agent_id",
                "ALTER TABLE runs ADD COLUMN agent_id TEXT NULL REFERENCES configured_agents (id) ON DELETE SET NULL",
            ),
            (
                "runtime_kind",
                "ALTER TABLE runs ADD COLUMN runtime_kind TEXT NOT NULL DEFAULT 'chat_turn' CHECK (runtime_kind IN ('chat_turn', 'guarded_worker', 'coding_runner', 'cloud_vm'))",
            ),
            (
                "fence_token",
                "ALTER TABLE runs ADD COLUMN fence_token INTEGER NOT NULL DEFAULT 1 CHECK (fence_token >= 1)",
            ),
        ] {
            add_col_if_missing(manager, "runs", col, ddl).await?;
        }

        for (col, ddl) in [
            (
                "agent_id",
                "ALTER TABLE threads ADD COLUMN agent_id TEXT NULL REFERENCES configured_agents (id) ON DELETE SET NULL",
            ),
            (
                "fence_token",
                "ALTER TABLE threads ADD COLUMN fence_token INTEGER NOT NULL DEFAULT 1 CHECK (fence_token >= 1)",
            ),
        ] {
            add_col_if_missing(manager, "threads", col, ddl).await?;
        }

        for (col, ddl) in [
            (
                "run_id",
                "ALTER TABLE approval_requests ADD COLUMN run_id INTEGER NULL REFERENCES runs (id) ON DELETE SET NULL",
            ),
            (
                "runtime_kind",
                "ALTER TABLE approval_requests ADD COLUMN runtime_kind TEXT NULL",
            ),
            (
                "fence_token",
                "ALTER TABLE approval_requests ADD COLUMN fence_token INTEGER NULL",
            ),
        ] {
            add_col_if_missing(manager, "approval_requests", col, ddl).await?;
        }

        for idx in [
            "CREATE INDEX IF NOT EXISTS idx_thread_work_assignee ON thread_work (assignee_agent_id, delegation_state) WHERE assignee_agent_id IS NOT NULL",
            "CREATE INDEX IF NOT EXISTS idx_thread_work_fanout_group ON thread_work (fanout_group_id) WHERE fanout_group_id IS NOT NULL",
            "CREATE INDEX IF NOT EXISTS idx_thread_work_parent_thread ON thread_work (parent_thread_id) WHERE parent_thread_id IS NOT NULL",
            "CREATE INDEX IF NOT EXISTS idx_thread_work_root_active ON thread_work (root_thread_id, delegation_state) WHERE root_thread_id IS NOT NULL",
            "CREATE INDEX IF NOT EXISTS idx_messages_author_agent ON messages (author_agent_id) WHERE author_agent_id IS NOT NULL",
            "CREATE INDEX IF NOT EXISTS idx_runs_agent_runtime ON runs (agent_id, runtime_kind)",
            "CREATE INDEX IF NOT EXISTS idx_threads_agent ON threads (agent_id) WHERE agent_id IS NOT NULL",
        ] {
            conn.execute_raw(sql(idx)).await?;
        }

        // Step 8: Backfill thread_work (4 fail-closed cases + root_thread_id), then install bijection triggers.
        if need_thread_work_backfill {
            backfill_thread_work(conn).await?;
        }
        install_bijection_triggers(conn).await?;

        // Step 9 & 10: Backfill messages, scope_agents, runs, and threads.
        backfill_messages_and_rosters(conn).await?;

        // Step 11: Final commit assertions.
        verify_postconditions(
            conn,
            expected_rooms,
            expected_messages,
            expected_thread_work,
            min_agents,
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();

        // 1. Drop all triggers first.
        for trg in TRIGGERS {
            conn.execute_raw(sql(format!("DROP TRIGGER IF EXISTS {trg}")))
                .await?;
        }

        // 2. Drop all new indexes referencing columns to be dropped.
        for idx in NEW_INDEXES_ON_ALTERED_TABLES {
            conn.execute_raw(sql(format!("DROP INDEX IF EXISTS {idx}")))
                .await?;
        }

        // 3. Drop new tables.
        for tbl in [
            "execution_token_leases",
            "execution_budget_reservations",
            "thread_delegation_groups",
        ] {
            conn.execute_raw(sql(format!("DROP TABLE IF EXISTS {tbl}")))
                .await?;
        }

        // 4. Drop added columns from altered tables.
        for col in ["fence_token", "runtime_kind", "run_id"] {
            drop_col_if_present(manager, "approval_requests", col).await?;
        }
        for col in ["fence_token", "agent_id"] {
            drop_col_if_present(manager, "threads", col).await?;
        }
        for col in ["fence_token", "runtime_kind", "agent_id"] {
            drop_col_if_present(manager, "runs", col).await?;
        }
        for col in ["run_id", "hop", "author_agent_id"] {
            drop_col_if_present(manager, "messages", col).await?;
        }
        for col in [
            "fence_token",
            "budget_spent_cents",
            "budget_allocated_cents",
            "child_rollup_notified_at",
            "rollup_policy",
            "fanout_group_id",
            "delegation_state",
            "delegation_depth",
            "root_thread_id",
            "delegated_by_agent_id",
            "assignee_agent_id",
            "assignee_kind",
        ] {
            drop_col_if_present(manager, "thread_work", col).await?;
        }

        // 5. Rebuild configured_agents back to room_id NOT NULL UNIQUE + made_room.
        if manager
            .has_column("configured_agents", "dm_room_id")
            .await?
        {
            rebuild_configured_agents_down(conn).await?;
        }

        // 6. Revert direct DM rooms to 'ongoing'.
        conn.execute_raw(sql(
            "UPDATE rooms SET kind = 'ongoing' WHERE kind = 'direct'",
        ))
        .await?;

        // 7. Assert FK integrity.
        check_foreign_keys(conn).await
    }
}
