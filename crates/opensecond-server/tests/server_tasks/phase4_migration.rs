//! End-to-end server verification on a pre-Phase-4 SQLite database upgraded on startup.
//!
//! Seeds a realistic pre-Phase-4 database file on disk (Work Space + private Channel, Personal
//! orphan task with plan steps, artifacts, events, and a pending ask, Work Space task in the
//! private Channel, a Goal with `goal_links`, a pending approval request, and an orphan direct
//! runner session), boots `TestApp::in_dir(dir)`, and verifies canonical `/api/threads/*`,
//! legacy `/api/tasks/*`, Goals/Compass, Needs You & Approvals, Live Plans (MCP), and `ReBAC`
//! Space/Scope isolation.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "single end-to-end flow verifies all Phase 4 invariants on one migrated database"
)]

use opensecond_api::canonical_threads::{SendThreadMessageReply, ThreadDetail, ThreadListResponse};
use opensecond_api::goals::GoalCompass;
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use opensecond_db::DatabaseUrl;
use opensecond_server::services::canonical_threads::CALLER_SCOPE_HEADER;
use sea_orm::{ConnectionTrait, DatabaseConnection};
use serde_json::{Value, json};

use crate::common::{Call, TestApp};

async fn exec_all(conn: &DatabaseConnection, statements: &[&str]) {
    for stmt in statements {
        let res = conn.execute_unprepared(stmt).await;
        assert!(res.is_ok(), "failed SQL:\n{stmt}\nerr: {res:?}");
    }
}

async fn room_mcp(app: &TestApp, room: RoomId, thread: &str, tool: &str, args: Value) -> Value {
    let token = app.state.agent_tokens().for_room(room).unwrap();
    let res = app
        .call(
            Call::post(paths::MCP_ROOM)
                .header("authorization", &format!("Bearer {}", token.as_str()))
                .header("x-opensecond-thread", thread)
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": tool, "arguments": args }
                })),
        )
        .await;
    assert_eq!(res.status, 200, "{}: {}", tool, res.text);
    let rpc: RpcResponse = res.read_as();
    let result: CallToolResult = serde_json::from_value(rpc.result.unwrap()).unwrap();
    assert_ne!(result.is_error, Some(true), "{tool}: {result:?}");
    let text = result
        .content
        .iter()
        .find_map(|c| match c {
            opensecond_api::mcp::Content::Text { text } => Some(text.clone()),
            opensecond_api::mcp::Content::Image { .. } => None,
        })
        .unwrap_or_default();
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

#[tokio::test]
pub(crate) async fn migrated_pre_phase4_db_serves_threads_goals_needs_plans_and_rebac() {
    let dir = tempfile::tempdir().unwrap();
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();

    opensecond_db::migrate_pre_phase4_for_test(&url)
        .await
        .unwrap();

    let raw = sea_orm::Database::connect(url.as_str()).await.unwrap();
    raw.execute_unprepared("PRAGMA foreign_keys = ON")
        .await
        .unwrap();

    let now_ms = jiff::Timestamp::now().as_millisecond();
    let now_rfc3339 = jiff::Timestamp::now().to_string();
    let audit_img = dir.path().join("audit.png");
    std::fs::write(&audit_img, b"png").unwrap();
    let goals_json = json!([{
        "id": 1,
        "title": "Finish storage unification",
        "why": "Single thread record across clients",
        "rank": 1,
        "at": now_rfc3339,
        "since": now_rfc3339,
    }])
    .to_string();

    let statements = vec![
        "INSERT INTO spaces (id, name, kind, created_at) VALUES (2, 'Work', 'shared', 1000)"
            .to_owned(),
        "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
         VALUES (2, 'work-private', 1000, NULL, 2, 'private', 'ongoing')"
            .to_owned(),
        "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
         VALUES (3, 'Helper', 1000, 1, 2, 'private', 'ongoing')"
            .to_owned(),
        "INSERT INTO configured_agents (id, name, principal, room_id, home_space, enabled, created_at, updated_at) \
         VALUES ('helper', 'Helper', 'Work Team', 3, 2, 1, 1000, 1000)"
            .to_owned(),
        "INSERT INTO approvers (id, name, link, created_at, updated_at) \
         VALUES ('lead', 'Ops Lead', 1, 1000, 1000)"
            .to_owned(),
        format!(
            "INSERT INTO settings (key, value) VALUES ('goals', '{}')",
            goals_json.replace('\'', "''")
        ),
        // Orphan Personal task 101 with plan steps, artifact, event history, and pending ask 202.
        format!(
            "INSERT INTO issues (id, title, body, owner, status, goal, priority, created, updated, decide_by, decision, action, last_ask, space_id) \
             VALUES (101, 'Personal migration task', 'Verify every migrated route', 'assistant', 'waiting', 1, 1, {}, {}, '2026-12-30', '{{\"question\":\"Proceed with rollout?\",\"options\":[\"Yes\",\"Hold\"]}}', 'Approve rollout', 202, 1)",
            now_ms - 60_000,
            now_ms - 5_000
        ),
        // Work Space task 102 anchored to private Channel 2.
        format!(
            "INSERT INTO issues (id, title, body, owner, status, priority, created, updated, room, space_id) \
             VALUES (102, 'Private work task', 'Scoped to Work Space', 'assistant', 'working', 2, {}, {}, 2, 2)",
            now_ms - 50_000,
            now_ms - 4_000
        ),
        format!(
            "INSERT INTO issue_events (id, issue, at, who, text, kind) \
             VALUES (201, 101, {}, 'assistant', 'Created', NULL)",
            now_ms - 60_000
        ),
        format!(
            "INSERT INTO issue_events (id, issue, at, who, text, kind) \
             VALUES (202, 101, {}, 'assistant', 'Proceed with rollout?', 'ask')",
            now_ms - 10_000
        ),
        format!(
            "INSERT INTO plan_steps (id, issue, step, position, title, state, created, updated) \
             VALUES (301, 101, 1, 0, 'Audit schema', 'done', {}, {})",
            now_ms - 55_000,
            now_ms - 30_000
        ),
        format!(
            "INSERT INTO plan_steps (id, issue, step, position, title, state, created, updated) \
             VALUES (302, 101, 2, 1, 'Verify routes', 'doing', {}, {})",
            now_ms - 29_000,
            now_ms - 5_000
        ),
        format!(
            "INSERT INTO artifacts (id, issue, ref, kind, caption, at, round, round_label, position) \
             VALUES (401, 101, '{}', 'image', 'Audit snapshot', {}, 1, 'v1', 0)",
            audit_img.to_string_lossy().replace('\'', "''"),
            now_ms - 15_000
        ),
        format!(
            "INSERT INTO goal_links (goal_id, target_kind, target_id, created_at_ms) \
             VALUES (1, 'task', '101', {}), (1, 'space', '2', {})",
            now_ms - 40_000,
            now_ms - 39_000
        ),
        format!(
            "INSERT INTO approval_requests (id, agent_id, kind, target, summary, payload_hash, approver, task_id, state, created_at) \
             VALUES (601, 'helper', 'post', '#launch-ops', 'Send rollout memo', X'0102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F20', 'owner', 102, 'pending', {})",
            now_ms - 8_000
        ),
        // Orphan direct runner session.
        format!(
            "INSERT INTO threads (machine, id, title, project, status, updated_at, direct) \
             VALUES ('box-a', 'r-abc123', 'Direct check', 'core', 'completed', {}, 1)",
            now_ms - 20_000
        ),
    ];
    let refs: Vec<&str> = statements.iter().map(String::as_str).collect();
    exec_all(&raw, &refs).await;
    raw.close().await.unwrap();

    // Boot real server on the pre-Phase-4 file (runs Phase 4 migration automatically) with task
    // plans enabled, matching production.
    let app =
        TestApp::in_dir_with_dependencies(dir, |deps, _| opensecond_server::app::Dependencies {
            task_plans: true,
            ..deps
        })
        .await;
    let owner = app.sign_in().await;

    // 1. Canonical /api/threads list & lookup by room_id, task:{id}, and session:{id}.
    let list_res = app.call(Call::get(paths::THREADS).token(&owner)).await;
    assert_eq!(list_res.status, 200, "{}", list_res.text);
    let list: ThreadListResponse = list_res.read_as();
    assert!(
        list.threads.len() >= 3,
        "expected >=3 migrated threads (2 tasks + 1 session), got {}",
        list.threads.len()
    );

    let by_task_res = app
        .call(Call::get(&paths::thread("task:101")).token(&owner))
        .await;
    assert_eq!(by_task_res.status, 200, "{}", by_task_res.text);
    let by_task: ThreadDetail = by_task_res.read_as();
    let thread_101_room = by_task.summary.id;

    let by_room_res = app
        .call(Call::get(&paths::thread(&thread_101_room.get().to_string())).token(&owner))
        .await;
    assert_eq!(by_room_res.status, 200, "{}", by_room_res.text);

    let by_session_res = app
        .call(Call::get(&paths::thread("session:r-abc123")).token(&owner))
        .await;
    assert_eq!(by_session_res.status, 200, "{}", by_session_res.text);
    let by_session: ThreadDetail = by_session_res.read_as();
    assert_eq!(by_session.summary.title, "Direct check");

    // 2. Legacy /api/tasks/101 returns migrated history, plan steps, artifacts, and threadRoom.
    let task_page_res = app
        .call(Call::get(&paths::task(opensecond_api::ids::TaskId::new(101))).token(&owner))
        .await;
    assert_eq!(task_page_res.status, 200, "{}", task_page_res.text);
    let task_page = task_page_res.json();
    assert_eq!(
        task_page["threadRoom"].as_i64(),
        Some(thread_101_room.get())
    );
    assert_eq!(task_page["fullPlan"]["steps"].as_array().unwrap().len(), 2);
    assert_eq!(task_page["artifacts"].as_array().unwrap().len(), 1);
    assert!(
        task_page["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["text"].as_str() == Some("Proceed with rollout?"))
    );

    // 3. Goals & Compass preserve migrated goal links.
    let compass_res = app
        .call(Call::get(paths::GOALS_COMPASS).token(&owner))
        .await;
    assert_eq!(compass_res.status, 200, "{}", compass_res.text);
    let compass: GoalCompass = compass_res.read_as();
    assert!(
        compass
            .goals
            .iter()
            .any(|g| g.id == opensecond_api::ids::GoalId::new(1) && !g.links.is_empty()),
        "expected migrated goal 1 links in compass: {compass:?}"
    );

    // 4. Needs You & Approvals, plus answering the migrated ask and checking answers_to.
    let state_res = app.call(Call::get(paths::STATE).token(&owner)).await;
    assert_eq!(state_res.status, 200, "{}", state_res.text);
    let state: State = state_res.read_as();
    assert!(
        state
            .issues
            .iter()
            .any(|i| i.id == opensecond_api::ids::TaskId::new(101) && i.decision.is_some()),
        "expected migrated waiting ask on task 101; got {:?}",
        state.issues
    );

    let approvals_res = app.call(Call::get(paths::APPROVALS).token(&owner)).await;
    assert_eq!(approvals_res.status, 200, "{}", approvals_res.text);
    assert!(
        approvals_res.json()["approvals"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["id"].as_i64() == Some(601))),
        "expected migrated pending approval 601: {}",
        approvals_res.text
    );

    let ask_id = app
        .state
        .tasks()
        .last_ask(TaskId::new(101))
        .await
        .unwrap()
        .expect("migrated last_ask preserved on task 101");
    app.state
        .tasks()
        .decide(TaskId::new(101), "Yes")
        .await
        .unwrap();
    let answers = app
        .state
        .tasks()
        .answers_to(TaskId::new(101), ask_id)
        .await
        .unwrap();
    assert!(
        answers.iter().any(|a| a.text.contains("Yes")),
        "expected migrated ask answer recorded cleanly: {answers:?}"
    );

    // Canonical message send after checking/answering the migrated waiting ask.
    let sent_res = app
        .call(
            Call::post(&format!("/api/threads/{}/messages", thread_101_room.get()))
                .token(&owner)
                .json(&json!({ "text": "Confirmed post-migration reply" })),
        )
        .await;
    assert_eq!(sent_res.status, 200, "{}", sent_res.text);
    let _sent: SendThreadMessageReply = sent_res.read_as();

    // 5. Live Plans (MCP plan_read & plan_step on migrated task 101).
    let handle = format!("thread-{}", thread_101_room.get());
    let plan_before = room_mcp(&app, RoomId::MAIN, &handle, "plan_read", json!({})).await;
    assert!(
        plan_before.to_string().contains("Verify routes"),
        "{plan_before}"
    );
    let _plan_after = room_mcp(
        &app,
        RoomId::MAIN,
        &handle,
        "plan_step",
        json!({ "step": "Verify routes", "state": "done" }),
    )
    .await;
    let plan_check = room_mcp(&app, RoomId::MAIN, &handle, "plan_read", json!({})).await;
    assert!(
        plan_check.to_string().contains("done"),
        "expected plan_step update persisted: {plan_check}"
    );

    // 6. ReBAC Space/Scope isolation: Personal Main scope cannot read Work Space private thread 102.
    let cross_space_res = app
        .call(
            Call::get(&paths::thread("task:102"))
                .header(CALLER_SCOPE_HEADER, "1")
                .token(&owner),
        )
        .await;
    assert_eq!(
        cross_space_res.status, 403,
        "expected 403 for cross-Space read, got {}: {}",
        cross_space_res.status, cross_space_res.text
    );

    // Cleanly settle background turns.
    app.settle().await;
}
