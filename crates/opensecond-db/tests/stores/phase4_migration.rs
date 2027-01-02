//! Pre-Phase-4 zero-loss SQLite migration tests: verifies backfill of orphan tasks and direct
//! runner sessions into bounded Thread rooms, `issue_events` -> `messages` merge (exact
//! timestamps, Phase-1 checkpoint dedup, `event_answers` & `last_ask` remapping), `thread_work`
//! narrowing, preservation of all four `approval_requests` child tables, foreign-key integrity,
//! idempotency, and monotonic post-migration writes.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end migration verification covers every pre-Phase-4 table and invariant"
)]

use opensecond_core::RoomId;
use opensecond_core::agents::AgentId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::task::ThreadAssignee;
use opensecond_db::{Database, DatabaseUrl, NewBoundedThread};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};

async fn scalar_i64(conn: &DatabaseConnection, sql: &str) -> i64 {
    conn.query_one_raw(Statement::from_string(
        DatabaseBackend::Sqlite,
        sql.to_owned(),
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get_by_index(0)
    .unwrap()
}

async fn scalar_str(conn: &DatabaseConnection, sql: &str) -> String {
    conn.query_one_raw(Statement::from_string(
        DatabaseBackend::Sqlite,
        sql.to_owned(),
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get_by_index(0)
    .unwrap()
}

async fn has_table(conn: &DatabaseConnection, name: &str) -> bool {
    scalar_i64(
        conn,
        &format!("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '{name}'"),
    )
    .await
        > 0
}

async fn fk_violation_count(conn: &DatabaseConnection) -> usize {
    conn.query_all_raw(Statement::from_string(
        DatabaseBackend::Sqlite,
        "PRAGMA foreign_key_check".to_owned(),
    ))
    .await
    .unwrap()
    .len()
}

async fn exec_all(conn: &DatabaseConnection, statements: &[&str]) {
    for stmt in statements {
        let res = conn.execute_unprepared(stmt).await;
        assert!(res.is_ok(), "failed SQL:\n{stmt}\nerr: {res:?}");
    }
}

#[tokio::test]
async fn pre_phase4_migration_preserves_all_rows_links_and_invariants_idempotently() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("opensecond.db");
    let url = DatabaseUrl::from_path(&db_path).unwrap();

    // 1. Migrate to the exact schema right before Phase 4 unification.
    opensecond_db::migrate_pre_phase4_for_test(&url)
        .await
        .unwrap();

    let raw = sea_orm::Database::connect(url.as_str()).await.unwrap();
    raw.execute_unprepared("PRAGMA foreign_keys = ON")
        .await
        .unwrap();
    assert!(has_table(&raw, "issues").await);
    assert!(has_table(&raw, "issue_events").await);
    assert!(!has_table(&raw, "thread_work").await);

    // 2. Seed realistic pre-Phase-4 data across Spaces, Channels, Projects, Areas, Agents,
    //    orphan & linked issues, direct/linked/sub runner sessions, every event kind, and all
    //    child/relation tables including all 4 ON DELETE CASCADE approval_requests children.
    exec_all(
        &raw,
        &[
            // Spaces: Personal (1) already seeded; add Work (2).
            "INSERT INTO spaces (id, name, kind, created_at) VALUES (2, 'Work', 'shared', 1000)",
            // Channels: public Work (2), private Work (3), Agent room (4).
            "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
             VALUES (2, 'eng', 1000, NULL, 2, 'public', 'ongoing')",
            "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
             VALUES (3, 'secret-ops', 1000, NULL, 2, 'private', 'ongoing')",
            "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
             VALUES (4, 'Helper', 1000, 1, 2, 'private', 'ongoing')",
            // Existing thread room already linked to issue 104.
            "INSERT INTO rooms (id, name, created_at, parent, task, space_id, visibility, kind) \
             VALUES (10, 'Already linked task', 5000, 2, 104, 2, 'public', 'bounded')",
            // Project & Area & Configured Agent & Approver.
            "INSERT INTO projects (id, name, priority, kind, hard, status, created, updated) \
             VALUES (7, 'Core Release', 1, 'deliverable', 0, 'active', 1000, 1000)",
            "INSERT INTO areas (id, pid, name, status, created, updated) \
             VALUES (9, 7, 'Storage', 'active', 1000, 1000)",
            "INSERT INTO configured_agents (id, name, principal, room_id, home_space, enabled, created_at, updated_at) \
             VALUES ('helper', 'Helper', 'Work Team', 4, 2, 1, 1000, 1000)",
            "INSERT INTO approvers (id, name, link, created_at, updated_at) \
             VALUES ('lead', 'Ops Lead', 1, 1000, 1000)",
            // Orphan issues:
            //  101: channel-anchored in Work public channel 2, has decision + last_ask = 205
            "INSERT INTO issues (id, title, body, owner, status, goal, pid, area, priority, created, updated, room, space_id, decide_by, decision, action, last_ask) \
             VALUES (101, 'Ship storage migration', 'Move off legacy tables', 'assistant', 'waiting', 42, 7, 9, 1, 2000, 2600, 2, 2, '2026-12-30', '{\"question\":\"Ship now?\",\"options\":[\"Yes\",\"Hold\"]}', 'Approve release', 205)",
            //  102: project-anchored subtask under 101
            "INSERT INTO issues (id, title, owner, status, pid, priority, created, updated, parent, space_id) \
             VALUES (102, 'Write verification checks', 'assistant', 'working', 7, 2, 3000, 3100, 101, 2)",
            //  103: unanchored Personal task
            "INSERT INTO issues (id, title, owner, status, priority, created, updated, space_id) \
             VALUES (103, 'Renew domain', 'person', 'todo', 3, 4000, 4000, 1)",
            //  104: already linked to room 10
            "INSERT INTO issues (id, title, owner, status, priority, created, updated, room, space_id) \
             VALUES (104, 'Already linked task', 'assistant', 'working', 2, 5000, 5500, 10, 2)",
            //  105: finding fixed_by 102
            "INSERT INTO issues (id, title, owner, status, priority, created, updated, parent, kind, fixed_by, space_id) \
             VALUES (105, 'Missing index finding', 'assistant', 'done', 3, 6000, 6200, 101, 'finding', 102, 2)",
            // Existing messages on room 10 including a Phase-1 mirrored checkpoint matching event 203.
            "INSERT INTO messages (id, room_id, author, text, created_at) \
             VALUES (50, 10, 'user', 'Kick off please', 5010)",
            "INSERT INTO messages (id, room_id, author, text, created_at) \
             VALUES (51, 10, 'assistant', 'Mirrored checkpoint text', 5210)",
            // Runner sessions in threads:
            //  r-orphan: standalone direct session (no link)
            "INSERT INTO threads (machine, id, title, project, status, updated_at, direct) \
             VALUES ('box-a', 'r-orphan', 'Standalone check', 'core', 'completed', 7000, 1)",
            //  r-linked: linked to issue 104 via links
            "INSERT INTO threads (machine, id, title, project, status, updated_at, direct) \
             VALUES ('box-a', 'r-linked', 'Linked run', 'core', 'running', 7100, 0)",
            //  r-sub: sub-session parented to r-orphan
            "INSERT INTO threads (machine, id, title, project, status, updated_at, parent, direct) \
             VALUES ('box-a', 'r-sub', 'Helper sub-session', 'core', 'completed', 7200, 'r-orphan', 0)",
            // issue_events covering every kind:
            //  201: NULL kind legacy bookkeeping
            "INSERT INTO issue_events (id, issue, at, who, text, kind) \
             VALUES (201, 101, 2001, 'assistant', 'Created', NULL)",
            //  202: NULL kind pre-kinds human note
            "INSERT INTO issue_events (id, issue, at, who, text, kind) \
             VALUES (202, 101, 2050, 'person', 'Keep timestamps exact', NULL)",
            //  203: checkpoint duplicated in room 10 message 51 (within 60s window)
            "INSERT INTO issue_events (id, issue, at, who, text, kind) \
             VALUES (203, 104, 5200, 'assistant', 'Mirrored checkpoint text', 'checkpoint')",
            //  204: unique unmirrored checkpoint with round
            "INSERT INTO issue_events (id, issue, at, who, text, kind, round) \
             VALUES (204, 104, 5300, 'assistant', 'Unique round update', 'checkpoint', 2)",
            //  205: ask event referenced by issue 101 last_ask
            "INSERT INTO issue_events (id, issue, at, who, text, kind) \
             VALUES (205, 101, 2500, 'assistant', 'Ship now?', 'ask')",
            //  206: trace event
            "INSERT INTO issue_events (id, issue, at, who, text, kind) \
             VALUES (206, 101, 2550, 'assistant', 'Moved to waiting', 'trace')",
            //  207: message event answering ask 205
            "INSERT INTO issue_events (id, issue, at, who, text, answers, kind) \
             VALUES (207, 101, 2600, 'person', 'Approved to ship', 205, 'message')",
            // Child/relation tables:
            "INSERT INTO plan_steps (id, issue, step, position, title, state, created, updated) \
             VALUES (301, 101, 1, 0, 'Audit schema', 'done', 2010, 2100)",
            "INSERT INTO plan_steps (id, issue, step, position, title, state, created, updated) \
             VALUES (302, 101, 2, 1, 'Run migration', 'doing', 2110, 2200)",
            "INSERT INTO artifacts (id, issue, ref, kind, caption, at, round, round_label, position) \
             VALUES (401, 104, '/tmp/preview.png', 'image', 'Preview', 5305, 2, 'v2', 0)",
            "INSERT INTO links (issue, kind, ref, machine) \
             VALUES (104, 'thread', 'r-linked', 'box-a')",
            "INSERT INTO runs (id, task, machine, thread, turn, kind, asked, started) \
             VALUES (501, 104, 'box-a', 'r-linked', 'turn-1', 'thread', 'Run tests', 5100)",
            // approval_requests + ALL 4 ON DELETE CASCADE child tables
            "INSERT INTO approval_requests (id, agent_id, kind, target, summary, payload_hash, approver, task_id, state, created_at) \
             VALUES (601, 'helper', 'send', '#launch-ops', 'Send launch note', X'01020304', 'lead', 101, 'pending', 2580)",
            "INSERT INTO approval_files (id, request_id, position, name, size, sha256) \
             VALUES (611, 601, 0, 'report.pdf', 1024, X'05060708')",
            "INSERT INTO approval_slack_posts (request_id, approver_id, channel, ts) \
             VALUES (601, 'lead', 'C123', '1700000000.000100')",
            "INSERT INTO approval_link_nonces (nonce_hash, request_id, approver_id) \
             VALUES (X'090A0B0C', 601, 'lead')",
            "INSERT INTO agent_spend (id, agent_id, request_id, amount_cents, month, at) \
             VALUES (621, 'helper', 601, 1500, '2026-12', 2590)",
            // goal_links, dependency_links, connection_outages, chrome_tasks
            "INSERT INTO goal_links (goal_id, target_kind, target_id, created_at_ms) \
             VALUES (42, 'space', '2', 1100), (42, 'channel', '2', 1110), (42, 'task', '101', 1120)",
            "INSERT INTO dependency_links (subject_kind, subject_id, connection_id, capability, origin, created_at_ms) \
             VALUES ('task', '101', 'mail:work', 'send', 'declared', 1200), \
                    ('plan_step', '101:2', 'mail:work', 'read', 'observed', 1210), \
                    ('routine', 'nightly', 'mail:work', 'read', 'declared', 1220)",
            "INSERT INTO connection_outages (connection_id, reason, label, since_ms, alert_task, alert_snoozed) \
             VALUES ('mail:work', 'auth_expired', 'Work Mail', 2400, 101, 0)",
            "INSERT INTO chrome_tasks (task, device, at) VALUES (101, 0, 2450)",
        ],
    )
    .await;
    raw.close().await.unwrap();

    // 3. Boot Database::connect (runs the real Phase 4 startup migration transactionally).
    let db = Database::connect(&url).await.unwrap();
    let check = sea_orm::Database::connect(url.as_str()).await.unwrap();

    // Legacy tables dropped; canonical tables present.
    assert!(!has_table(&check, "issues").await);
    assert!(!has_table(&check, "issue_events").await);
    assert!(has_table(&check, "thread_work").await);
    assert!(has_table(&check, "thread_work_seq").await);

    // Zero lost rows across every migrated table.
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM thread_work").await,
        5
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM plan_steps").await,
        2
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM artifacts").await,
        1
    );
    assert_eq!(scalar_i64(&check, "SELECT COUNT(*) FROM links").await, 1);
    assert_eq!(scalar_i64(&check, "SELECT COUNT(*) FROM runs").await, 1);
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM approval_requests").await,
        1
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM approval_files").await,
        1
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM approval_slack_posts").await,
        1
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM approval_link_nonces").await,
        1
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM agent_spend").await,
        1
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM goal_links").await,
        3
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM dependency_links").await,
        3
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM connection_outages").await,
        1
    );
    assert_eq!(
        scalar_i64(&check, "SELECT COUNT(*) FROM chrome_tasks").await,
        1
    );

    // 100% issue_events coverage with exact timestamps, dedup on event 203 -> message 51,
    // and remapped event_answers + thread_work.last_ask.
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT COUNT(*) FROM messages WHERE legacy_event_id IN (201,202,203,204,205,206,207)"
        )
        .await,
        7
    );
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT COUNT(*) FROM messages WHERE room_id = 10 AND text = 'Mirrored checkpoint text'"
        )
        .await,
        1,
        "Phase-1 mirrored checkpoint must deduplicate onto message 51"
    );
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT id FROM messages WHERE legacy_event_id = 203"
        )
        .await,
        51
    );
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT created_at FROM messages WHERE legacy_event_id = 202"
        )
        .await,
        2050
    );
    let ask_msg_id = scalar_i64(
        &check,
        "SELECT id FROM messages WHERE legacy_event_id = 205",
    )
    .await;
    let answer_target = scalar_i64(
        &check,
        "SELECT event_answers FROM messages WHERE legacy_event_id = 207",
    )
    .await;
    let work_last_ask = scalar_i64(
        &check,
        "SELECT last_ask FROM thread_work WHERE task_id = 101",
    )
    .await;
    assert_eq!(answer_target, ask_msg_id);
    assert_eq!(work_last_ask, ask_msg_id);
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT event_round FROM messages WHERE legacy_event_id = 204"
        )
        .await,
        2
    );

    // 100% of thread_work rows and threads rows point to valid bounded rooms.
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT COUNT(*) FROM thread_work tw \
             JOIN rooms r ON r.id = tw.room_id WHERE r.kind = 'bounded'"
        )
        .await,
        5
    );
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT COUNT(*) FROM threads t \
             JOIN rooms r ON r.id = t.thread_id WHERE r.kind = 'bounded'"
        )
        .await,
        3
    );
    // Linked session r-linked points to existing room 10.
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT thread_id FROM threads WHERE machine = 'box-a' AND id = 'r-linked'"
        )
        .await,
        10
    );
    // Subtask parent_thread_id and finding fixed_by_thread_id point to valid rooms.
    let room_101 = scalar_i64(
        &check,
        "SELECT room_id FROM thread_work WHERE task_id = 101",
    )
    .await;
    let room_102 = scalar_i64(
        &check,
        "SELECT room_id FROM thread_work WHERE task_id = 102",
    )
    .await;
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT parent_thread_id FROM thread_work WHERE task_id = 102"
        )
        .await,
        room_101
    );
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT fixed_by_thread_id FROM thread_work WHERE task_id = 105"
        )
        .await,
        room_102
    );
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT alert_thread_id FROM connection_outages WHERE connection_id = 'mail:work'"
        )
        .await,
        room_101
    );
    assert_eq!(
        scalar_i64(
            &check,
            "SELECT thread_id FROM chrome_tasks WHERE task = 101"
        )
        .await,
        room_101
    );

    // SQLite integrity & foreign-key checks.
    assert_eq!(fk_violation_count(&check).await, 0);
    assert_eq!(scalar_str(&check, "PRAGMA integrity_check").await, "ok");

    // 4. Idempotency: re-running Phase 4 up() directly leaves counts and FKs unchanged.
    check.close().await.unwrap();
    opensecond_db::run_phase4_up_again_for_test(&url)
        .await
        .unwrap();
    let check2 = sea_orm::Database::connect(url.as_str()).await.unwrap();
    assert_eq!(
        scalar_i64(&check2, "SELECT COUNT(*) FROM thread_work").await,
        5
    );
    assert_eq!(
        scalar_i64(&check2, "SELECT COUNT(*) FROM messages").await,
        8
    );
    assert_eq!(
        scalar_i64(&check2, "SELECT COUNT(*) FROM approval_files").await,
        1
    );
    assert_eq!(fk_violation_count(&check2).await, 0);

    // 5. Post-migration writes: Core bounded threads, room_threads backfill, and messages work cleanly.
    assert!(
        db.rooms()
            .thread_meta(RoomId::new(room_101))
            .await
            .unwrap()
            .is_some(),
        "room_threads must be backfilled for migrated bounded rooms"
    );
    let created = db
        .rooms()
        .create_bounded_thread(
            NewBoundedThread {
                parent: RoomId::new(2),
                anchor: None,
                name: "Post-migration thread".to_owned(),
                assignee: ThreadAssignee::Agent(AgentId::MAIN),
                root_thread_id: None,
            },
            jiff::Timestamp::from_second(1_800_000_000).unwrap(),
        )
        .await
        .unwrap();
    assert!(db.rooms().is_bounded(created.id).await.unwrap());
    db.messages()
        .append_attributed(
            NewMessage {
                room: RoomId::new(room_101),
                author: Author::Assistant,
                text: "Verified post-migration note".to_owned(),
                reply_to: None,
            },
            Some(&AgentId::MAIN),
            0,
            None,
            jiff::Timestamp::from_second(1_800_000_060).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fk_violation_count(&check2).await, 0);
    check2.close().await.unwrap();
    db.close().await.unwrap();
}
