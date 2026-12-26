// License: PolyForm-Noncommercial-1.0.0

//! Focused integration tests for the canonical work-item lifecycle: board endpoint, `ThreadSummary.workItem` /
//! `ThreadDetail.workItemDetail` serialization, `DoD` demotion & verified human acceptance,
//! 0-check manual close (grey tick), auth/Space/anti-IDOR isolation, relation cycles,
//! regressions, pre-ship revert lock, neutralized legacy `Done` write sites, `/api/sync`, and
//! Home SSE `v=5` `thread_updated` cascades.
#![expect(
    clippy::too_many_lines,
    clippy::unwrap_used,
    reason = "end-to-end work-item lifecycle integration tests assert full wire flows"
)]

#[expect(dead_code, reason = "shared test harness")]
#[path = "server/common.rs"]
mod common;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_browser.rs"]
mod fake_browser;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_cli.rs"]
mod fake_cli;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_family.rs"]
mod fake_family;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_mac.rs"]
mod fake_mac;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_model.rs"]
mod fake_model;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_personal.rs"]
mod fake_personal;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_runner.rs"]
mod fake_runner;
#[expect(dead_code, reason = "shared test harness")]
#[path = "server/fake_workers.rs"]
mod fake_workers;

use common::{Call, TestApp};
use jiff::SignedDuration;
use opensecond_api::canonical_threads::{ThreadDetail, ThreadListResponse};
use opensecond_api::paths;
use opensecond_api::sync::SyncResponse;
use opensecond_api::work_items::{ClosureKind, IssuesBoardResponse, WorkStatus};
use opensecond_core::agents::{Agent, AgentId, PrincipalKind as AgentPrincipalKind};
use opensecond_core::execution::{
    EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
};
use opensecond_core::scope::Visibility;
use opensecond_core::task::{Landed, Owner, TaskChange, Who};
use opensecond_core::work_item::{
    AssignmentRole, EvidenceKind, EvidenceState, EvidenceTrustLevel, PrincipalKind, WorkActor,
    WorkKind, WorkStatus as CoreWorkStatus,
};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{
    Database, NewChannel, NewSpace, NewTask, RecordEvidenceInput, TransitionStageInput,
    UpsertAssignmentInput,
};
use opensecond_server::services::sync::SyncLiveEvent;
use serde_json::{Value, json};

fn make_agent(
    id: &str,
    name: &str,
    home_space: SpaceId,
    principal_kind: AgentPrincipalKind,
) -> Agent {
    let mut agent = Agent::main();
    agent.id = AgentId::parse(id).unwrap();
    name.clone_into(&mut agent.name);
    agent.dm_room_id = None;
    agent.home_space = home_space;
    agent.principal_kind = principal_kind;
    agent
}

fn bearer(call: Call, token: &str) -> Call {
    call.header("authorization", &format!("Bearer {token}"))
}

fn issue_agent_token(
    app: &TestApp,
    agent_id: &str,
    space: SpaceId,
    scope: RoomId,
    thread_id: Option<RoomId>,
    fence: u64,
    is_guest: bool,
) -> String {
    let aid = AgentId::parse(agent_id).unwrap();
    let lane = match thread_id {
        Some(tid) => ExecutionLaneKey::ThreadWork {
            thread_id: tid,
            agent_id: aid.clone(),
        },
        None => ExecutionLaneKey::Channel {
            scope_id: scope,
            agent_id: aid.clone(),
        },
    };
    let identity = ExecutionIdentity {
        actor_agent_id: aid,
        space_id: space,
        scope_id: scope,
        thread_id,
        run_id: None,
        session_id: None,
        runtime_kind: RuntimeKind::ChatTurn,
        policy: ExecutionPolicy::Interactive,
        lane,
        fence_token: fence,
        delegation: None,
        is_guest,
    };
    app.state
        .execution_tokens()
        .issue_or_reuse_chat(identity, EndpointKind::Room, None, None)
        .unwrap()
        .as_str()
        .to_owned()
}

async fn call_mcp_as(app: &TestApp, _room: RoomId, token: &str, tool: &str, args: Value) -> Value {
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool, "arguments": args }
    });
    let res = app
        .call(bearer(Call::post(paths::MCP_ROOM), token).json(&body))
        .await;
    assert_eq!(res.status, 200, "mcp {tool} failed: {}", res.text);
    serde_json::from_str(&res.text).unwrap()
}

fn tool_text(rpc: &Value) -> String {
    rpc["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn board_filters_work_kinds_windows_done_and_serializes_thread_projections() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();
    let session = app.sign_in().await;

    let (issue_task, issue_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Top issue".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let issue_tid = issue_room.unwrap().id;

    let (_, backlog_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Untriaged intake".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let backlog_tid = backlog_room.unwrap().id;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: backlog_tid,
            to: CoreWorkStatus::Backlog,
            actor: WorkActor::human_owner("owner"),
            reason: None,
            manual_close: false,
            idempotency_key: None,
        },
        now,
    )
    .await
    .unwrap();

    // Child subtask, personal todo, finding, and session task must stay off the board.
    let (_, sub_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Child deliverable".to_owned(),
                parent: Some(issue_task.id),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let _sub_tid = sub_room.unwrap().id;

    let (_, _personal_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Buy milk".to_owned(),
                owner: Some(Owner::Person),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();

    let (_, session_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Internal runner alert".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    wi.set_work_kind(session_room.unwrap().id, WorkKind::SessionTask, now)
        .await
        .unwrap();

    // Old Done item (> 14 days ago) should increment `olderDoneCount` and still be findable with
    // larger `doneWindowDays` and `GET /api/threads?status=done`.
    let old_time = now - SignedDuration::from_hours(24 * 20);
    let (_, old_done_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Old finished issue".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            old_time,
        )
        .await
        .unwrap();
    let old_done_tid = old_done_room.unwrap().id;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: old_done_tid,
            to: CoreWorkStatus::Done,
            actor: WorkActor::human_owner("owner"),
            reason: None,
            manual_close: true,
            idempotency_key: None,
        },
        old_time,
    )
    .await
    .unwrap();

    let board_res = app
        .call(
            Call::get(paths::ISSUES_BOARD)
                .query("spaceId=1&doneWindowDays=14")
                .token(&session),
        )
        .await;
    assert_eq!(board_res.status, 200, "{}", board_res.text);
    let board: IssuesBoardResponse = board_res.read_as();
    assert_eq!(board.done_window_days, 14);
    assert_eq!(board.columns.backlog.len(), 0);
    assert_eq!(board.columns.todo.len(), 1);
    assert_eq!(board.columns.todo[0].thread_id.get(), issue_tid.get());
    assert_eq!(board.columns.done.len(), 0);
    assert_eq!(board.older_done_count, 1);
    assert!(board.sync_seq >= 1);

    // Expanding doneWindowDays=30 and includeBacklog=true surfaces both cleanly.
    let wide_board: IssuesBoardResponse = app
        .call(
            Call::get(paths::ISSUES_BOARD)
                .query("spaceId=1&includeBacklog=true&doneWindowDays=30")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(wide_board.columns.backlog.len(), 1);
    assert_eq!(
        wide_board.columns.backlog[0].thread_id.get(),
        backlog_tid.get()
    );
    assert_eq!(wide_board.columns.done.len(), 1);
    assert_eq!(
        wide_board.columns.done[0].thread_id.get(),
        old_done_tid.get()
    );
    assert_eq!(
        wide_board.columns.done[0].closure_kind,
        Some(ClosureKind::Manual)
    );
    assert_eq!(wide_board.older_done_count, 0);

    // Thread list carries `workItem`; thread detail carries `workItemDetail` with sorted children.
    let list: ThreadListResponse = app
        .call(
            Call::get(paths::THREADS)
                .query("status=done")
                .token(&session),
        )
        .await
        .read_as();
    let old_summary = list
        .threads
        .iter()
        .find(|t| t.id.get() == old_done_tid.get())
        .expect("older done item remains findable via /api/threads?status=done");
    assert_eq!(
        old_summary.work_item.as_ref().map(|w| w.stage),
        Some(WorkStatus::Done)
    );

    let detail: ThreadDetail = app
        .call(Call::get(&paths::thread(&format!("thread-{}", issue_tid.get()))).token(&session))
        .await
        .read_as();
    let wi_detail = detail
        .work_item_detail
        .expect("ThreadDetail must include workItemDetail");
    assert_eq!(wi_detail.summary.thread_id.get(), issue_tid.get());
    assert_eq!(wi_detail.children.len(), 1);
    assert_eq!(wi_detail.children[0].title, "Child deliverable");
    assert_eq!(
        detail.summary.work_item.as_ref().map(|w| w.thread_id.get()),
        Some(issue_tid.get())
    );
}

#[tokio::test]
async fn agent_done_demotes_to_in_review_and_owner_accept_verifies_to_done() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();
    let session = app.sign_in().await;

    let agent = make_agent(
        "builder",
        "Builder",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    db.agents().create(&agent, now).await.unwrap();

    let (task, room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Verify PR flow".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let tid = room.unwrap().id;
    let tref = format!("thread-{}", tid.get());

    wi.upsert_assignment(
        UpsertAssignmentInput {
            thread_id: tid,
            principal_kind: PrincipalKind::Agent,
            agent_id: Some(agent.id.clone()),
            role: AssignmentRole::Lead,
            assigned_by: Some("owner".to_owned()),
        },
        now,
    )
    .await
    .unwrap();
    let fence = db.tasks().fence_token_of(tid).await.unwrap().unwrap();
    let agent_tok = issue_agent_token(
        &app,
        "builder",
        SpaceId::PERSONAL,
        tid,
        Some(tid),
        fence,
        false,
    );

    // Agent adds required owner_accepted check + links PR (unverified placeholder).
    let add_check_rpc = call_mcp_as(
        &app,
        tid,
        &agent_tok,
        "thread_add_check",
        json!({ "thread": tref, "kind": "owner_accepted", "label": "Owner sign-off", "required": true }),
    )
    .await;
    assert_ne!(
        add_check_rpc["result"]["isError"],
        json!(true),
        "{add_check_rpc}"
    );

    let link_pr_rpc = call_mcp_as(
        &app,
        tid,
        &agent_tok,
        "thread_link_pr",
        json!({ "thread": tref, "repo": "example/repo", "number": 42 }),
    )
    .await;
    assert_ne!(
        link_pr_rpc["result"]["isError"],
        json!(true),
        "{link_pr_rpc}"
    );
    let link_json: Value = serde_json::from_str(&tool_text(&link_pr_rpc)).unwrap();
    assert_eq!(link_json["trustLevel"], "unverified_claim");

    // Agent calls `task_done` (as main on room MCP) -> demotes to in_review with structured unmetChecks.
    let main_tok = issue_agent_token(
        &app,
        AgentId::MAIN.as_str(),
        SpaceId::PERSONAL,
        RoomId::MAIN,
        None,
        1,
        false,
    );
    let task_done_rpc = call_mcp_as(
        &app,
        tid,
        &main_tok,
        "task_done",
        json!({ "id": task.id.get(), "summary": "Ready for review" }),
    )
    .await;
    assert_ne!(
        task_done_rpc["result"]["isError"],
        json!(true),
        "{task_done_rpc}"
    );
    let td_body: Value = serde_json::from_str(&tool_text(&task_done_rpc)).unwrap();
    assert_eq!(td_body["status"], "in_review");
    assert_eq!(td_body["unmetChecks"].as_array().unwrap().len(), 3);

    // Agent calls `thread_update(status="done")` -> stays in_review.
    let tu_rpc = call_mcp_as(
        &app,
        tid,
        &main_tok,
        "thread_update",
        json!({ "thread": tref, "status": "done", "summary": "Still trying", "manualClose": true }),
    )
    .await;
    assert_ne!(tu_rpc["result"]["isError"], json!(true), "{tu_rpc}");
    let update_body: Value = serde_json::from_str(&tool_text(&tu_rpc)).unwrap();
    assert_eq!(update_body["status"], "in_review");

    // Agent execution token cannot call human-only `/work/accept`.
    assert_eq!(
        app.call(
            bearer(Call::post(&paths::thread_work_accept(&tref)), &agent_tok)
                .json(&json!({ "note": "Self approve" }))
        )
        .await
        .status,
        403
    );

    // Verify PR & CI checks via store (as connector would), then human owner accepts.
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: tid,
            kind: EvidenceKind::Pr,
            external_uri: "https://github.com/example/repo/pull/42".to_owned(),
            external_id: Some("github:example/repo#42".to_owned()),
            commit_sha: Some("abc123def456".to_owned()),
            state: EvidenceState::Merged,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({ "repo": "example/repo", "number": 42, "mergeState": "merged", "confirmedBy": "github" }),
            observed_at: now,
            idempotency_key: Some("ev-pr-42-merged".to_owned()),
            auto_advance: true,
        },
        now,
    )
    .await
    .unwrap();
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: tid,
            kind: EvidenceKind::CiSuite,
            external_uri: "https://github.com/example/repo/actions/runs/9".to_owned(),
            external_id: Some("github:example/repo#42".to_owned()),
            commit_sha: Some("abc123def456".to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({ "repo": "example/repo", "headSha": "abc123def456", "passedCount": 5, "failedCount": 0, "pendingCount": 0, "totalCount": 5 }),
            observed_at: now,
            idempotency_key: Some("ev-ci-42-pass".to_owned()),
            auto_advance: true,
        },
        now,
    )
    .await
    .unwrap();
    // Still waiting on owner_accepted.
    assert_eq!(
        wi.get(tid).await.unwrap().unwrap().stage,
        CoreWorkStatus::InReview
    );

    let accept_res = app
        .call(
            Call::post(&paths::thread_work_accept(&tref))
                .token(&session)
                .json(&json!({ "note": "Shipped cleanly" })),
        )
        .await;
    assert_eq!(accept_res.status, 200, "{}", accept_res.text);
    let accepted: Value = serde_json::from_str(&accept_res.text).unwrap();
    assert_eq!(accepted["evidence"]["trustLevel"], "verified_human");
    assert_eq!(accepted["workItem"]["stage"], "done");
    assert_eq!(accepted["workItem"]["closureKind"], "verified");
    assert!(accepted["workItem"]["firstDoneAt"].is_string());
}

#[tokio::test]
async fn zero_check_manual_close_requires_lead_or_owner_and_records_manual_closure() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();
    let session = app.sign_in().await;

    let lead = make_agent(
        "lead-a",
        "Lead A",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    db.agents().create(&lead, now).await.unwrap();

    let peer = make_agent(
        "peer-b",
        "Peer B",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    db.agents().create(&peer, now).await.unwrap();

    let (_, room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Zero check issue".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let tid = room.unwrap().id;
    let tref = format!("thread-{}", tid.get());

    wi.upsert_assignment(
        UpsertAssignmentInput {
            thread_id: tid,
            principal_kind: PrincipalKind::Agent,
            agent_id: Some(lead.id.clone()),
            role: AssignmentRole::Lead,
            assigned_by: Some("owner".to_owned()),
        },
        now,
    )
    .await
    .unwrap();
    let fence = db.tasks().fence_token_of(tid).await.unwrap().unwrap();
    let lead_tok = issue_agent_token(
        &app,
        "lead-a",
        SpaceId::PERSONAL,
        tid,
        Some(tid),
        fence,
        false,
    );
    let peer_tok = issue_agent_token(
        &app,
        "peer-b",
        SpaceId::PERSONAL,
        tid,
        Some(tid),
        fence,
        false,
    );

    // Caller claiming `is_lead: true` in body is never trusted for non-lead agent.
    let peer_attempt = app
        .call(
            bearer(Call::post(&paths::thread_work_stage(&tref)), &peer_tok).json(
                &json!({ "stage": "done", "manualClose": true, "reason": "done", "is_lead": true }),
            ),
        )
        .await;
    assert_eq!(peer_attempt.status, 403, "{}", peer_attempt.text);

    // Assigned lead without `manualClose: true` is refused (409).
    let no_manual = app
        .call(
            bearer(Call::post(&paths::thread_work_stage(&tref)), &lead_tok)
                .json(&json!({ "stage": "done", "reason": "done" })),
        )
        .await;
    assert_eq!(no_manual.status, 409, "{}", no_manual.text);

    // Assigned lead with `manualClose: true` + reason succeeds with grey tick (`manual`).
    let lead_close = app
        .call(
            bearer(Call::post(&paths::thread_work_stage(&tref)), &lead_tok)
                .json(&json!({ "stage": "done", "manualClose": true, "reason": "No code needed" })),
        )
        .await;
    assert_eq!(lead_close.status, 200, "{}", lead_close.text);
    let closed: Value = serde_json::from_str(&lead_close.text).unwrap();
    assert_eq!(closed["workItem"]["stage"], "done");
    assert_eq!(closed["workItem"]["closureKind"], "manual");
    assert_eq!(closed["event"]["kind"], "manual_close");

    // Pre-ship revert keeps `firstDoneAt` immutable.
    let first_done = closed["workItem"]["firstDoneAt"]
        .as_str()
        .unwrap()
        .to_owned();
    let revert = app
        .call(
            Call::post(&paths::thread_work_revert_before_ship(&tref))
                .token(&session)
                .json(&json!({ "reason": "Needs tweak" })),
        )
        .await;
    assert_eq!(revert.status, 200, "{}", revert.text);
    let reverted: Value = serde_json::from_str(&revert.text).unwrap();
    assert_eq!(reverted["workItem"]["stage"], "in_review");
    assert_eq!(reverted["workItem"]["firstDoneAt"], first_done);
}

#[tokio::test]
async fn space_isolation_anti_idor_legacy_guards_and_sync_sse_cascade() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();
    let session = app.sign_in().await;

    let space2 = db
        .spaces()
        .create(
            &NewSpace {
                name: "Ops".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let scope2 = db
        .scopes()
        .create_channel(
            NewChannel {
                space: space2.id,
                name: "ops-room".to_owned(),
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            now,
        )
        .await
        .unwrap();

    let other_agent = make_agent(
        "ops-bot",
        "Ops Bot",
        space2.id,
        AgentPrincipalKind::InternalSpecialist,
    );
    db.agents().create(&other_agent, now).await.unwrap();
    let cross_tok = issue_agent_token(&app, "ops-bot", space2.id, scope2.id, None, 1, false);

    let (parent_task, parent_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Parent issue".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let parent_tid = parent_room.unwrap().id;
    let parent_ref = format!("thread-{}", parent_tid.get());

    let (child_task, child_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Child task".to_owned(),
                parent: Some(parent_task.id),
                owner: Some(Owner::Assistant),
                total: Some(3),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let child_tid = child_room.unwrap().id;
    let child_ref = format!("thread-{}", child_tid.get());

    // Cross-Space agent and cross-Space header are rejected with 403.
    assert_eq!(
        app.call(
            bearer(
                Call::post(&paths::thread_work_stage(&parent_ref)),
                &cross_tok
            )
            .json(&json!({ "stage": "working" }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_stage(&parent_ref))
                .token(&session)
                .header("x-opensecond-scope", &scope2.id.get().to_string())
                .json(&json!({ "stage": "working" }))
        )
        .await
        .status,
        403
    );

    // Subscribe to Home SSE v=5 live events BEFORE adding check on child.
    let mut rx = app.state.sync().subscribe();
    let check_res = app
        .call(
            Call::post(&paths::thread_work_checks(&child_ref))
                .token(&session)
                .json(
                    &json!({ "kind": "owner_accepted", "label": "Check child", "required": true }),
                ),
        )
        .await;
    assert_eq!(check_res.status, 200);
    let check_id = serde_json::from_str::<Value>(&check_res.text).unwrap()["check"]["id"]
        .as_i64()
        .unwrap();

    // Verify cascade published both child AND parent with changeKind = "check".
    let mut saw_child = false;
    let mut saw_parent = false;
    for _ in 0..4 {
        if let Ok(SyncLiveEvent::ThreadUpdated { payload, .. }) = rx.try_recv() {
            if payload.thread_id.get() == child_tid.get()
                && payload.change_kind.as_deref() == Some("check")
            {
                saw_child = true;
            }
            if payload.thread_id.get() == parent_tid.get()
                && payload.change_kind.as_deref() == Some("check")
            {
                saw_parent = true;
            }
        }
    }
    assert!(
        saw_child && saw_parent,
        "expected SSE cascade to child and parent"
    );

    // Anti-IDOR: deleting child's check via parent thread URL returns 404.
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_check(&parent_ref, check_id)).token(&session))
            .await
            .status,
        404
    );

    // Neutralized legacy progress >= total auto-Done keeps child open.
    app.state
        .tasks()
        .update(
            child_task.id,
            TaskChange {
                progress: Some(3),
                ..TaskChange::default()
            },
            Who::Assistant,
            None,
        )
        .await
        .unwrap();
    assert_ne!(
        wi.get(child_tid).await.unwrap().unwrap().stage,
        CoreWorkStatus::Done
    );

    // Neutralized legacy finding landed auto-Done keeps finding open.
    let finding = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Scan finding".to_owned(),
                parent: Some(parent_task.id),
                finding: true,
                landed: Some(Landed::Unchecked),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .update(
            finding.id,
            TaskChange {
                landed: Some(Landed::Landed),
                ..TaskChange::default()
            },
            Who::Assistant,
            None,
        )
        .await
        .unwrap();
    let f_room = app.state.tasks().scope_of(finding.id).await.unwrap();
    assert_ne!(
        wi.get(f_room).await.unwrap().unwrap().stage,
        CoreWorkStatus::Done
    );

    // Neutralized legacy todoDone refuses an issue with unmet required checks.
    assert!(
        app.state
            .tasks()
            .todo_done(child_task.id, true)
            .await
            .is_err()
    );

    // /api/sync delivers updated ThreadSummary.workItem via SyncEntityKind::Thread.
    let sync_res = app.call(Call::get("/api/sync").token(&session)).await;
    assert_eq!(sync_res.status, 200, "{}", sync_res.text);
    let sync_body: SyncResponse = sync_res.read_as();
    let synced_child = sync_body
        .threads
        .iter()
        .find(|t| t.id.get() == child_tid.get())
        .expect("child thread in /api/sync");
    assert!(synced_child.work_item.is_some());
    assert_eq!(
        synced_child
            .work_item
            .as_ref()
            .unwrap()
            .proof_summary
            .required_total,
        1
    );

    // Regression link keeps original `Done` and derives `regressionFound = true`.
    let (_, orig_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Original shipped".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let orig_tid = orig_room.unwrap().id;
    let orig_ref = format!("thread-{}", orig_tid.get());
    wi.transition_stage(
        TransitionStageInput {
            thread_id: orig_tid,
            to: CoreWorkStatus::Done,
            actor: WorkActor::human_owner("owner"),
            reason: None,
            manual_close: true,
            idempotency_key: None,
        },
        now,
    )
    .await
    .unwrap();
    let reg_res = app
        .call(
            Call::post(&paths::thread_work_relations(&parent_ref))
                .token(&session)
                .json(&json!({ "toThreadId": orig_tid.get(), "kind": "regression_of" })),
        )
        .await;
    assert_eq!(reg_res.status, 200, "{}", reg_res.text);
    let orig_detail: ThreadDetail = app
        .call(Call::get(&paths::thread(&orig_ref)).token(&session))
        .await
        .read_as();
    let orig_wi = orig_detail.work_item_detail.unwrap();
    assert_eq!(orig_wi.summary.stage, WorkStatus::Done);
    assert!(orig_wi.summary.regression_found);
}
