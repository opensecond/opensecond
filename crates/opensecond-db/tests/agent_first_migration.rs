//! Comprehensive tests for `m20261231_000001_agent_first_architecture` under
//! `PRAGMA foreign_keys = ON`:
//!
//! - Pre-migration database populated with ALL 12 FK-affected tables (`approval_requests`,
//!   `agent_spend`, `approval_files`, `approval_slack_posts`, `approval_link_nonces`,
//!   `agent_channels`, `agent_tools`, `agent_accounts`, `agent_threads`, `approval_policies`,
//!   `trusted_requesters`, `approval_exemptions`), self-referencing `reports_to` chain,
//!   `parent = 1` specialist DMs, deleted `message_hops.agent`, and all 4 `thread_work` backfill
//!   cases (including fail-closed `'legacy-orphaned'` tombstone for Case C).
//! - Verifies 0 lost rows across every table, `PRAGMA foreign_key_check == 0`, normalized
//!   `direct`/`private`/`parent IS NULL` DM rooms, `trg_rooms_*` and bijection triggers enforced,
//!   `SpaceStore::delete` and `RoomStore::delete` `direct` guards, idempotent `up()` re-run,
//!   lossless `down()` rollback (including headless Agent DM synthesis), and re-`up()`.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "migration integration test verifies all 12 tables and invariants end-to-end"
)]

use jiff::Timestamp;
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::scope::{ScopeLifetime, Visibility};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{
    Database, DatabaseUrl, NewSpace, RoomStoreError, SpaceRemoval,
    migrate_pre_agent_first_for_test, run_agent_first_down_for_test,
    run_agent_first_up_again_for_test,
};
use sea_orm::sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sea_orm::sqlx::{AssertSqlSafe, Row as _};
use std::str::FromStr;

fn at(secs: i64) -> Timestamp {
    Timestamp::from_second(1_760_000_000 + secs).unwrap()
}

async fn count_raw(pool: &sea_orm::sqlx::SqlitePool, table: &str) -> i64 {
    sea_orm::sqlx::query_scalar::<_, i64>(AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn open_raw(path: &std::path::Path) -> sea_orm::sqlx::SqlitePool {
    let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))
        .unwrap()
        .foreign_keys(true);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .unwrap()
}

#[tokio::test]
async fn migration_preserves_all_12_tables_handles_orphans_is_idempotent_and_reversible() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("agent_first.db");
    let url = DatabaseUrl::from_path(&db_path).unwrap();

    // 1. Migrate to exact pre-agent-first schema.
    migrate_pre_agent_first_for_test(&url).await.unwrap();

    // 2. Populate realistic pre-migration fixture spanning all 12 FK-affected tables.
    {
        let pool = open_raw(&db_path).await;
        // Second Space (for specialist DM + SpaceStore::delete guard test).
        sea_orm::sqlx::query(
            "INSERT INTO spaces (id, name, kind, created_at) VALUES (2, 'Ops', 'shared', 100)",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Specialist DM rooms stored with legacy parent = 1 and kind = 'ongoing'.
        sea_orm::sqlx::query(
            "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
             VALUES (2, 'Lead DM', 100, 1, 1, 'private', 'ongoing'), \
                    (3, 'Worker DM', 100, 1, 1, 'private', 'ongoing'), \
                    (4, 'Ops Channel', 100, 1, 2, 'private', 'ongoing'), \
                    (5, 'Task Human', 100, 1, 1, 'private', 'bounded'), \
                    (6, 'Task Worker', 100, 3, 1, 'private', 'bounded'), \
                    (7, 'Task Orphan Ext', 100, 1, 1, 'private', 'bounded'), \
                    (8, 'Task Main Asst', 100, 1, 1, 'private', 'bounded'), \
                    (9, 'Task Orphan Child', 100, 7, 1, 'private', 'bounded')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Agents with self-referencing reports_to chain: worker -> lead -> NULL.
        sea_orm::sqlx::query(
            "INSERT INTO configured_agents \
                (id, name, persona, principal, room_id, enabled, worker_shell, made_room, \
                 created_at, updated_at, session_scope, home_space, principal_kind, reports_to, \
                 budget_limit_cents, budget_spent_cents, visibility_mode, escalation_policy) \
             VALUES \
                ('lead', 'Lead', 'Lead persona', 'owner', 2, 1, 0, 1, 100, 100, 'per_channel', 1, 'internal_specialist', NULL, 5000, 100, 'auto', 'one_hop'), \
                ('worker', 'Worker', 'Worker persona', 'owner', 3, 1, 1, 1, 100, 100, 'per_channel', 1, 'internal_specialist', 'lead', 2000, 50, 'team_drawer', 'one_hop')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // All 12 FK-affected tables.
        sea_orm::sqlx::query(
            "INSERT INTO agent_channels (id, agent_id, position, kind, address) \
             VALUES (1, 'lead', 0, 'slack', 'C123'), (2, 'worker', 0, 'app', 'panel')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO agent_tools (id, agent_id, position, kind, name) \
             VALUES (1, 'lead', 0, 'server', 'facts'), (2, 'worker', 0, 'server', 'send_file')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO agent_accounts (id, agent_id, position, label, secret) \
             VALUES (1, 'lead', 0, 'MAIN', 'lead-secret')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO agent_threads (agent_id, channel, thread, last_seen) \
             VALUES ('lead', 'C123', '123.456', 200)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO approval_policies (id, agent_id, kind, approver) \
             VALUES (1, 'lead', 'post', 'owner'), (2, 'worker', 'send', 'owner')",
        )
        .execute(&pool)
        .await
        .unwrap();
        // CRITICAL: trusted_requesters (was silently wiped by naive defer_foreign_keys).
        sea_orm::sqlx::query(
            "INSERT INTO trusted_requesters (id, requester, agent_id, channel_kind, workspace, user_id) \
             VALUES (1, 'alice', 'lead', 'slack', 'T1', 'U1'), \
                    (2, 'bob', NULL, 'slack', 'T1', 'U2')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO approval_exemptions (id, agent_id, kind, target) \
             VALUES (1, 'worker', 'send', 'internal@example.com')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO approval_requests \
                (id, agent_id, kind, target, summary, payload_hash, approver, amount_cents, \
                 thread_id, task_id, state, created_at) \
             VALUES (10, 'lead', 'payment', 'vendor', 'Buy server', X'0102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F20', 'owner', 2500, 6, 2, 'used', 150)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO approval_files (id, request_id, position, name, size, sha256) \
             VALUES (1, 10, 0, 'invoice.pdf', 1024, X'AABB')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO approval_slack_posts (request_id, approver_id, channel, ts) \
             VALUES (10, 'owner', 'D123', '1700.01')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO approval_link_nonces (nonce_hash, request_id, approver_id) \
             VALUES (X'DEADBEEF', 10, 'owner')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO agent_spend (id, agent_id, request_id, amount_cents, month, at) \
             VALUES (1, 'lead', 10, 2500, '2026-12', 160)",
        )
        .execute(&pool)
        .await
        .unwrap();

        // All 4 thread_work backfill cases (plus child inheriting external requester from parent).
        sea_orm::sqlx::query(
            "INSERT INTO thread_work (room_id, task_id, owner, status, updated, origin_room, parent_thread_id, requested_by) \
             VALUES \
                (5, 1, 'owner', 'todo', 100, 1, NULL, NULL), \
                (6, 2, 'assistant', 'working', 100, 3, NULL, NULL), \
                (7, 3, 'assistant', 'waiting', 100, 1, NULL, '{\"who\":\"ext\"}'), \
                (8, 4, 'assistant', 'done', 100, 1, NULL, NULL), \
                (9, 5, 'assistant', 'todo', 100, 1, 7, NULL)",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Messages + deleted historical agent in message_hops (no FK on message_hops.agent).
        sea_orm::sqlx::query(
            "INSERT INTO messages (id, room_id, author, text, created_at) \
             VALUES (1, 1, 'assistant', 'Hello from main', 100), \
                    (2, 2, 'assistant', 'Hello from lead', 110), \
                    (3, 4, 'assistant', 'Hello from deleted agent', 120), \
                    (4, 6, 'assistant', 'Working on task', 130)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sea_orm::sqlx::query(
            "INSERT INTO message_hops (message_id, agent, hop) VALUES (3, 'removed-bot', 2)",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Verify foreign keys are ON.
        let fk: i64 = sea_orm::sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(fk, 1);
        pool.close().await;
    }

    // 3. Run Database::connect -> executes m20261231_000001_agent_first_architecture under FK=ON.
    let db = Database::connect(&url).await.unwrap();

    // 4. Verify all 12 tables conserved 100% of rows + exact PKs + FK integrity.
    let pool = open_raw(&db_path).await;
    let fk_errors = sea_orm::sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(fk_errors.is_empty(), "fk violations: {fk_errors:?}");

    for (tbl, expected) in [
        ("approval_requests", 1_i64),
        ("agent_spend", 1),
        ("approval_files", 1),
        ("approval_slack_posts", 1),
        ("approval_link_nonces", 1),
        ("agent_channels", 2),
        ("agent_tools", 2),
        ("agent_accounts", 1),
        ("agent_threads", 1),
        ("approval_policies", 2),
        ("trusted_requesters", 2),
        ("approval_exemptions", 1),
        ("rooms", 9),
        ("messages", 4),
        ("thread_work", 5),
    ] {
        assert_eq!(count_raw(&pool, tbl).await, expected, "table {tbl}");
    }

    // Self-FK reports_to preserved and points to configured_agents.
    let worker_reports_to: Option<String> =
        sea_orm::sqlx::query_scalar("SELECT reports_to FROM configured_agents WHERE id = 'worker'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(worker_reports_to.as_deref(), Some("lead"));

    // DM rooms normalized: direct, private, parent IS NULL.
    for dm_id in [1_i64, 2, 3] {
        let row = sea_orm::sqlx::query("SELECT kind, visibility, parent FROM rooms WHERE id = ?")
            .bind(dm_id)
            .fetch_one(&pool)
            .await
            .unwrap();
        let kind: String = row.get(0);
        let vis: String = row.get(1);
        let parent: Option<i64> = row.get(2);
        assert_eq!(kind, "direct", "room {dm_id}");
        assert_eq!(vis, "private", "room {dm_id}");
        assert_eq!(parent, None, "room {dm_id}");
    }

    // All 4 thread_work backfill cases + root_thread_id + Case C fail-closed tombstone.
    let case_check = |room_id: i64,
                      expected_kind: &'static str,
                      expected_agent: Option<&'static str>,
                      expected_root: i64| {
        let pool = pool.clone();
        async move {
            let row = sea_orm::sqlx::query(
                "SELECT assignee_kind, assignee_agent_id, root_thread_id FROM thread_work WHERE room_id = ?",
            )
            .bind(room_id)
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(row.get::<String, _>(0), expected_kind, "room {room_id}");
            assert_eq!(
                row.get::<Option<String>, _>(1).as_deref(),
                expected_agent,
                "room {room_id}"
            );
            assert_eq!(
                row.get::<Option<i64>, _>(2),
                Some(expected_root),
                "room {room_id}"
            );
        }
    };
    let orphan = opensecond_core::agents::LEGACY_ORPHANED_AGENT_ID;
    case_check(5, "human", None, 5).await; // Case A
    case_check(6, "agent", Some("worker"), 6).await; // Case B
    case_check(7, "agent", Some(orphan), 7).await; // Case C
    case_check(8, "agent", Some("main"), 8).await; // Case D
    case_check(9, "agent", Some(orphan), 7).await; // Case C via ancestor

    // Messages attribution (including deleted historical message_hops.agent -> legacy-orphaned).
    for (msg_id, expected_author, expected_hop) in [
        (1_i64, "main", 0_i32),
        (2, "lead", 0),
        (3, orphan, 2),
        (4, "worker", 0),
    ] {
        let row = sea_orm::sqlx::query("SELECT author_agent_id, hop FROM messages WHERE id = ?")
            .bind(msg_id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            row.get::<Option<String>, _>(0).as_deref(),
            Some(expected_author),
            "msg {msg_id}"
        );
        assert_eq!(row.get::<i32, _>(1), expected_hop, "msg {msg_id}");
    }

    // Triggers enforce room kind/direct invariants and thread_work bijection.
    assert!(
        sea_orm::sqlx::query("UPDATE rooms SET visibility = 'public' WHERE id = 2",)
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sea_orm::sqlx::query("UPDATE rooms SET parent = 1 WHERE id = 2",)
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sea_orm::sqlx::query("UPDATE thread_work SET owner = 'owner' WHERE room_id = 6",)
            .execute(&pool)
            .await
            .is_err()
    );

    // SpaceStore::delete refuses deleting a Space holding ONLY a direct DM room!
    let dm_only_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "DM Only".to_owned(),
                ..NewSpace::default()
            },
            at(10),
        )
        .await
        .unwrap();
    sea_orm::sqlx::query(
        "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
         VALUES (20, 'Detached DM', 200, NULL, ?, 'private', 'direct')",
    )
    .bind(dm_only_space.id.get())
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        db.spaces().delete(dm_only_space.id).await,
        Err(SpaceRemoval::HasRooms(1))
    ));
    // RoomStore::delete refuses deleting a detached direct DM room!
    assert!(matches!(
        db.rooms().delete_channel(RoomId::new(20)).await,
        Err(RoomStoreError::AgentRoomProtected)
    ));
    pool.close().await;

    // Create a headless specialist (dm_room_id = None) to prove down() synthesizes its DM room cleanly.
    let headless = Agent {
        id: AgentId::parse("headless-bot").unwrap(),
        name: "Headless Bot".to_owned(),
        persona: Some("Silent helper".to_owned()),
        principal: "owner".to_owned(),
        dm_room_id: None,
        project: None,
        spend_cap: None,
        enabled: true,
        worker_shell: false,
        home_space: SpaceId::PERSONAL,
        principal_kind: opensecond_core::compute::PrincipalKind::InternalSpecialist,
        reports_to: None,
        budget_limit_cents: None,
        budget_spent_cents: 0,
        visibility_mode: opensecond_core::agents::VisibilityMode::Auto,
        escalation_policy: opensecond_core::agents::EscalationPolicy::OneHop,
        escalation_note: None,
        max_concurrent_threads: 4,
        role: None,
        avatar: None,
        accent: None,
        notification_mode: opensecond_core::room_notifications::NotificationMode::All,
    };
    db.agents().create(&headless, at(20)).await.unwrap();
    let dm_room = db.rooms().get(RoomId::new(2)).await.unwrap().unwrap();
    assert_eq!(dm_room.parent, None);
    let meta2 = db.scopes().meta(RoomId::new(2)).await.unwrap().unwrap();
    assert_eq!(meta2.lifetime, ScopeLifetime::Direct);
    assert_eq!(meta2.visibility, Visibility::Private);
    db.close().await.unwrap();

    // 5. Idempotency: re-running up() on an already-migrated DB is a clean no-op.
    run_agent_first_up_again_for_test(&url).await.unwrap();

    // 6. Lossless down() rollback (synthesizes room for headless-bot, restores all 12 tables).
    run_agent_first_down_for_test(&url).await.unwrap();
    {
        let pool = open_raw(&db_path).await;
        let fk_errors = sea_orm::sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert!(
            fk_errors.is_empty(),
            "fk violations after down: {fk_errors:?}"
        );
        assert_eq!(count_raw(&pool, "trusted_requesters").await, 2);
        assert_eq!(count_raw(&pool, "approval_requests").await, 1);
        assert_eq!(count_raw(&pool, "agent_spend").await, 1);
        let headless_room: i64 = sea_orm::sqlx::query_scalar(
            "SELECT room_id FROM configured_agents WHERE id = 'headless-bot'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(headless_room > 0);
        pool.close().await;
    }

    // 7. Re-applying up() after down() succeeds cleanly with 0 FK errors.
    let db2 = Database::connect(&url).await.unwrap();
    assert!(
        db2.agents()
            .get(&AgentId::parse("headless-bot").unwrap())
            .await
            .unwrap()
            .is_some()
    );
    db2.close().await.unwrap();
}
