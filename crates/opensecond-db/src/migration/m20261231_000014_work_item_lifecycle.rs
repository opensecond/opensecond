// License: PolyForm-Noncommercial-1.0.0

//! Adds canonical work-item lifecycle columns to `thread_work` and creates the five additive
//! `work_item_*` tables (`assignments`, `evidence`, `checks`, `relations`, `events`) with
//! idempotent, zero-loss backfills and FK-safe rollback under `PRAGMA foreign_keys = ON`.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const THREAD_WORK_ADD_COLUMNS: [(&str, &str); 5] = [
    (
        "work_status",
        "ALTER TABLE thread_work ADD COLUMN work_status TEXT NULL \
         CHECK (work_status IS NULL OR work_status IN ('backlog','todo','working','in_review','done','canceled'))",
    ),
    (
        "first_done_at",
        "ALTER TABLE thread_work ADD COLUMN first_done_at INTEGER NULL",
    ),
    (
        "child_required",
        "ALTER TABLE thread_work ADD COLUMN child_required INTEGER NOT NULL DEFAULT 1 \
         CHECK (child_required IN (0, 1))",
    ),
    (
        "work_kind",
        "ALTER TABLE thread_work ADD COLUMN work_kind TEXT NOT NULL DEFAULT 'issue' \
         CHECK (work_kind IN ('issue','subtask','personal_todo','finding','session_task'))",
    ),
    (
        "closure_kind",
        "ALTER TABLE thread_work ADD COLUMN closure_kind TEXT NULL \
         CHECK (closure_kind IS NULL OR closure_kind IN ('verified','manual'))",
    ),
];

const THREAD_WORK_DROP_COLUMNS: [&str; 5] = [
    "closure_kind",
    "work_kind",
    "child_required",
    "first_done_at",
    "work_status",
];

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
    reason = "migration DDL and idempotent zero-loss backfills execute sequentially in one up() method"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();

        for (col, ddl) in THREAD_WORK_ADD_COLUMNS {
            if !manager.has_column("thread_work", col).await? {
                conn.execute_unprepared(ddl).await?;
            }
        }

        conn.execute_unprepared(
            "CREATE INDEX IF NOT EXISTS idx_tw_board_lookup \
                 ON thread_work (work_kind, work_status, parent_thread_id); \
             CREATE TABLE IF NOT EXISTS work_item_assignments ( \
                 id              INTEGER PRIMARY KEY AUTOINCREMENT, \
                 thread_id       INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
                 principal_kind  TEXT    NOT NULL CHECK (principal_kind IN ('human', 'agent')), \
                 agent_id        TEXT    NULL     REFERENCES configured_agents (id) ON DELETE RESTRICT, \
                 role            TEXT    NOT NULL CHECK (role IN ('lead', 'contributor', 'reviewer', 'approver')), \
                 assigned_by     TEXT    NULL, \
                 assigned_at_ms  INTEGER NOT NULL, \
                 CHECK ( \
                     (principal_kind = 'human' AND agent_id IS NULL) \
                     OR (principal_kind = 'agent' AND agent_id IS NOT NULL) \
                 ) \
             ); \
             CREATE UNIQUE INDEX IF NOT EXISTS idx_wia_unique_member_role \
                 ON work_item_assignments (thread_id, principal_kind, COALESCE(agent_id, ''), role); \
             CREATE UNIQUE INDEX IF NOT EXISTS idx_wia_single_lead \
                 ON work_item_assignments (thread_id) WHERE role = 'lead'; \
             CREATE INDEX IF NOT EXISTS idx_wia_agent_lookup \
                 ON work_item_assignments (agent_id, role) WHERE agent_id IS NOT NULL; \
             CREATE TABLE IF NOT EXISTS work_item_evidence ( \
                 id              INTEGER PRIMARY KEY AUTOINCREMENT, \
                 thread_id       INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
                 kind            TEXT    NOT NULL CHECK (kind IN ('pr','ci_suite','commit','in_build','deployed','approval','artifact')), \
                 external_uri    TEXT    NOT NULL, \
                 external_id     TEXT    NULL, \
                 commit_sha      TEXT    NULL, \
                 state           TEXT    NOT NULL CHECK (state IN ('open','pending','passed','failed','merged','closed','reverted')), \
                 trust_level     TEXT    NOT NULL DEFAULT 'verified_external' \
                                         CHECK (trust_level IN ('verified_external','verified_human','kernel_observed','unverified_claim')), \
                 source_plugin   TEXT    NOT NULL, \
                 payload_json    TEXT    NOT NULL DEFAULT '{}', \
                 observed_at_ms  INTEGER NOT NULL, \
                 updated_at_ms   INTEGER NOT NULL \
             ); \
             CREATE UNIQUE INDEX IF NOT EXISTS idx_wie_dedup \
                 ON work_item_evidence (thread_id, kind, external_uri); \
             CREATE INDEX IF NOT EXISTS idx_wie_lookup_external \
                 ON work_item_evidence (kind, external_id) WHERE external_id IS NOT NULL; \
             CREATE INDEX IF NOT EXISTS idx_wie_commit_sha \
                 ON work_item_evidence (commit_sha) WHERE commit_sha IS NOT NULL; \
             CREATE TABLE IF NOT EXISTS work_item_checks ( \
                 id                        INTEGER PRIMARY KEY AUTOINCREMENT, \
                 thread_id                 INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
                 kind                      TEXT    NOT NULL CHECK (kind IN ('children_done','pr_merged','ci_green','owner_accepted','artifact_attached','custom')), \
                 label                     TEXT    NOT NULL, \
                 target_ref                TEXT    NULL, \
                 required                  INTEGER NOT NULL DEFAULT 1 CHECK (required IN (0, 1)), \
                 status                    TEXT    NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','passed','failed','waived')), \
                 satisfied_by_evidence_id  INTEGER NULL REFERENCES work_item_evidence (id) ON DELETE SET NULL, \
                 satisfied_by_actor_kind   TEXT    NULL CHECK (satisfied_by_actor_kind IS NULL OR satisfied_by_actor_kind IN ('human','agent','plugin','system')), \
                 satisfied_by_actor_id     TEXT    NULL, \
                 satisfied_at_ms           INTEGER NULL, \
                 waive_reason              TEXT    NULL, \
                 created_at_ms             INTEGER NOT NULL, \
                 updated_at_ms             INTEGER NOT NULL \
             ); \
             CREATE UNIQUE INDEX IF NOT EXISTS idx_wic_unique_spec \
                 ON work_item_checks (thread_id, kind, COALESCE(target_ref, '')); \
             CREATE INDEX IF NOT EXISTS idx_wic_thread_status \
                 ON work_item_checks (thread_id, required, status); \
             CREATE TABLE IF NOT EXISTS work_item_relations ( \
                 id              INTEGER PRIMARY KEY AUTOINCREMENT, \
                 from_thread_id  INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
                 to_thread_id    INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
                 kind            TEXT    NOT NULL CHECK (kind IN ('blocks','depends_on','regression_of','duplicates','relates_to')), \
                 note            TEXT    NULL, \
                 created_by      TEXT    NOT NULL, \
                 created_at_ms   INTEGER NOT NULL, \
                 CHECK (from_thread_id != to_thread_id) \
             ); \
             CREATE UNIQUE INDEX IF NOT EXISTS idx_wir_unique_edge \
                 ON work_item_relations (from_thread_id, to_thread_id, kind); \
             CREATE INDEX IF NOT EXISTS idx_wir_to_kind \
                 ON work_item_relations (to_thread_id, kind); \
             CREATE TABLE IF NOT EXISTS work_item_events ( \
                 id               INTEGER PRIMARY KEY AUTOINCREMENT, \
                 thread_id        INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
                 kind             TEXT    NOT NULL CHECK (kind IN ( \
                                      'created','status_changed','manual_close','reverted_before_ship', \
                                      'regression_linked','assignee_changed','check_updated','check_waived', \
                                      'owner_accepted','evidence_recorded' \
                                  )), \
                 from_status      TEXT    NULL, \
                 to_status        TEXT    NULL, \
                 actor_kind       TEXT    NOT NULL CHECK (actor_kind IN ('human','agent','plugin','system')), \
                 actor_id         TEXT    NULL, \
                 reason           TEXT    NULL, \
                 evidence_id      INTEGER NULL REFERENCES work_item_evidence (id) ON DELETE SET NULL, \
                 payload_json     TEXT    NOT NULL DEFAULT '{}', \
                 idempotency_key  TEXT    NULL UNIQUE, \
                 at_ms            INTEGER NOT NULL \
             ); \
             CREATE INDEX IF NOT EXISTS idx_wiev_thread_time \
                 ON work_item_events (thread_id, at_ms, id);",
        )
        .await?;

        // Classify work_kind BEFORE backfilling work_status so re-running up() never overwrites
        // any row whose work_kind was subsequently customized.
        conn.execute_unprepared(
            "UPDATE thread_work \
                SET work_kind = CASE \
                    WHEN kind = 'finding' THEN 'finding' \
                    WHEN made_for_session IS NOT NULL THEN 'session_task' \
                    WHEN parent_thread_id IS NOT NULL THEN 'subtask' \
                    WHEN assignee_kind = 'agent' \
                         OR origin_room IN ( \
                             SELECT id FROM rooms \
                              WHERE task IS NULL AND lower(trim(name)) = 'issues' \
                         ) THEN 'issue' \
                    ELSE 'personal_todo' \
                END \
              WHERE work_status IS NULL; \
             UPDATE thread_work \
                SET work_status = CASE status \
                    WHEN 'todo'     THEN 'todo' \
                    WHEN 'working'  THEN 'working' \
                    WHEN 'waiting'  THEN 'working' \
                    WHEN 'done'     THEN 'done' \
                    WHEN 'canceled' THEN 'canceled' \
                    ELSE 'todo' \
                END \
              WHERE work_status IS NULL; \
             UPDATE thread_work \
                SET first_done_at = COALESCE(done_at, updated) \
              WHERE work_status = 'done' AND first_done_at IS NULL; \
             UPDATE thread_work \
                SET closure_kind = 'manual' \
              WHERE work_status = 'done' AND closure_kind IS NULL; \
             INSERT OR IGNORE INTO work_item_assignments \
                 (thread_id, principal_kind, agent_id, role, assigned_by, assigned_at_ms) \
             SELECT tw.room_id, tw.assignee_kind, tw.assignee_agent_id, 'lead', 'migration', tw.updated \
               FROM thread_work tw; \
             INSERT OR IGNORE INTO work_item_relations \
                 (from_thread_id, to_thread_id, kind, note, created_by, created_at_ms) \
             SELECT rl.from_room_id, rl.to_room_id, rl.kind, rl.note, rl.created_by, rl.created_at \
               FROM room_links rl \
               JOIN thread_work f ON f.room_id = rl.from_room_id \
               JOIN thread_work t ON t.room_id = rl.to_room_id \
              WHERE rl.kind IN ('depends_on', 'relates_to') \
                AND rl.from_room_id != rl.to_room_id; \
             INSERT OR IGNORE INTO work_item_events \
                 (thread_id, kind, from_status, to_status, actor_kind, actor_id, reason, idempotency_key, at_ms) \
             SELECT tw.room_id, 'created', NULL, tw.work_status, 'system', 'migration', \
                    'Backfilled initial work item state', 'backfill:init:' || tw.room_id, r.created_at \
               FROM thread_work tw \
               JOIN rooms r ON r.id = tw.room_id; \
             INSERT OR IGNORE INTO work_item_events \
                 (thread_id, kind, from_status, to_status, actor_kind, actor_id, reason, idempotency_key, at_ms) \
             SELECT tw.room_id, 'status_changed', NULL, 'done', 'system', 'migration', \
                    'Backfilled historical completion (pre-evidence)', 'backfill:done:' || tw.room_id, tw.first_done_at \
               FROM thread_work tw \
              WHERE tw.first_done_at IS NOT NULL;",
        )
        .await?;

        check_foreign_keys(conn).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();

        conn.execute_unprepared(
            "DROP TABLE IF EXISTS work_item_events; \
             DROP TABLE IF EXISTS work_item_checks; \
             DROP TABLE IF EXISTS work_item_evidence; \
             DROP TABLE IF EXISTS work_item_assignments; \
             DROP TABLE IF EXISTS work_item_relations; \
             DROP INDEX IF EXISTS idx_tw_board_lookup;",
        )
        .await?;

        for col in THREAD_WORK_DROP_COLUMNS {
            if manager.has_column("thread_work", col).await? {
                conn.execute_unprepared(&format!("ALTER TABLE thread_work DROP COLUMN {col};"))
                    .await?;
            }
        }

        check_foreign_keys(conn).await
    }
}
