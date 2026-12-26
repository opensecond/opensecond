// License: PolyForm-Noncommercial-1.0.0

//! Focused integration tests for the canonical work-item lifecycle: board endpoint, `ThreadSummary.workItem` /
//! `ThreadDetail.workItemDetail` serialization, `DoD` demotion & verified human acceptance,
//! 0-check manual close (grey tick), auth/Space/anti-IDOR isolation, relation cycles,
//! regressions, pre-ship revert lock, neutralized legacy `Done` write sites, `/api/sync`, and
//! Home SSE `v=5` `thread_updated` cascades.
#![expect(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::similar_names,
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
use opensecond_core::scope::{AgentMode, LanePolicy, RosterEntry, ScopeRole, Visibility};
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

#[expect(
    clippy::too_many_arguments,
    reason = "test helper constructs arbitrary policy/runtime execution tokens concisely"
)]
async fn issue_fresh_agent_token(
    app: &TestApp,
    agent_id: &str,
    space: SpaceId,
    scope: RoomId,
    thread_id: Option<RoomId>,
    fence: u64,
    policy: ExecutionPolicy,
    runtime_kind: RuntimeKind,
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
        runtime_kind,
        policy,
        lane,
        fence_token: fence,
        delegation: None,
        is_guest,
    };
    app.state
        .execution_tokens()
        .issue(identity, EndpointKind::Room, None, None, None)
        .await
        .unwrap()
        .as_str()
        .to_owned()
}

#[expect(
    clippy::too_many_arguments,
    reason = "test helper constructs arbitrary policy/runtime execution tokens concisely"
)]
fn issue_agent_token_with_policy(
    app: &TestApp,
    agent_id: &str,
    space: SpaceId,
    scope: RoomId,
    thread_id: Option<RoomId>,
    fence: u64,
    policy: ExecutionPolicy,
    runtime_kind: RuntimeKind,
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
        runtime_kind,
        policy,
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

fn issue_agent_token(
    app: &TestApp,
    agent_id: &str,
    space: SpaceId,
    scope: RoomId,
    thread_id: Option<RoomId>,
    fence: u64,
    is_guest: bool,
) -> String {
    issue_agent_token_with_policy(
        app,
        agent_id,
        space,
        scope,
        thread_id,
        fence,
        ExecutionPolicy::Interactive,
        RuntimeKind::ChatTurn,
        is_guest,
    )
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
    wi.upsert_assignment(
        UpsertAssignmentInput {
            thread_id: tid,
            principal_kind: PrincipalKind::Agent,
            agent_id: Some(peer.id.clone()),
            role: AssignmentRole::Contributor,
            assigned_by: Some("owner".to_owned()),
        },
        now,
    )
    .await
    .unwrap();
    db.scopes()
        .put_agent(
            tid,
            &RosterEntry {
                agent: peer.id.clone(),
                mode: AgentMode::Mention,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::Member,
                added_by: Some("owner".to_owned()),
                added_at: now,
                share_past_messages: true,
                history_cutoff_message_id: None,
            },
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
    assert_eq!(
        serde_json::from_str::<Value>(&peer_attempt.text).unwrap()["code"],
        "lead_or_owner_required"
    );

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

#[tokio::test]
async fn execution_gate_and_http_work_routes_enforce_policy_membership_and_guest_rules() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();

    let lead = make_agent(
        "gate-lead",
        "Gate Lead",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    let helper = make_agent(
        "gate-helper",
        "Gate Helper",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    let coder = make_agent(
        "gate-coder",
        "Gate Coder",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    let guest = make_agent(
        "gate-guest",
        "Gate Guest",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    let outsider = make_agent(
        "gate-outsider",
        "Gate Outsider",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    for a in [&lead, &helper, &coder, &guest, &outsider] {
        db.agents().create(a, now).await.unwrap();
    }

    let (_, room1) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Primary item".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let t1 = room1.unwrap().id;
    let t1_ref = format!("thread-{}", t1.get());

    let (_, room2) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Related item".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let t2 = room2.unwrap().id;
    let t2_ref = format!("thread-{}", t2.get());

    wi.upsert_assignment(
        UpsertAssignmentInput {
            thread_id: t1,
            principal_kind: PrincipalKind::Agent,
            agent_id: Some(lead.id.clone()),
            role: AssignmentRole::Lead,
            assigned_by: Some("owner".to_owned()),
        },
        now,
    )
    .await
    .unwrap();
    wi.upsert_assignment(
        UpsertAssignmentInput {
            thread_id: t1,
            principal_kind: PrincipalKind::Agent,
            agent_id: Some(coder.id.clone()),
            role: AssignmentRole::Contributor,
            assigned_by: Some("owner".to_owned()),
        },
        now,
    )
    .await
    .unwrap();
    db.scopes()
        .put_agent(
            t1,
            &RosterEntry {
                agent: coder.id.clone(),
                mode: AgentMode::Mention,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::Member,
                added_by: Some("owner".to_owned()),
                added_at: now,
                share_past_messages: true,
                history_cutoff_message_id: None,
            },
        )
        .await
        .unwrap();
    db.scopes()
        .put_agent(
            t1,
            &RosterEntry {
                agent: guest.id.clone(),
                mode: AgentMode::Mention,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::ThreadGuest,
                added_by: Some("owner".to_owned()),
                added_at: now,
                share_past_messages: false,
                history_cutoff_message_id: None,
            },
        )
        .await
        .unwrap();
    let fence = db.tasks().fence_token_of(t1).await.unwrap().unwrap();

    // 1. Configured Interactive/ChatTurn lead succeeds on all 4 new MCP work-item tools.
    let lead_tok = issue_agent_token(
        &app,
        "gate-lead",
        SpaceId::PERSONAL,
        t1,
        Some(t1),
        fence,
        false,
    );
    for (tool, args) in [
        (
            "thread_link_pr",
            json!({ "thread": t1_ref, "repo": "example/app", "number": 10 }),
        ),
        (
            "thread_add_check",
            json!({ "thread": t1_ref, "kind": "custom", "label": "Docs updated", "required": true }),
        ),
        (
            "thread_link_relation",
            json!({ "thread": t1_ref, "toThread": t2_ref, "kind": "relates_to" }),
        ),
        (
            "thread_assign_helper",
            json!({
                "thread": t1_ref,
                "principalKind": "agent",
                "agentId": "gate-helper",
                "role": "reviewer"
            }),
        ),
    ] {
        let rpc = call_mcp_as(&app, t1, &lead_tok, tool, args).await;
        assert_ne!(rpc["result"]["isError"], json!(true), "{tool}: {rpc}");
    }

    // 2. CodingRunner allows board + link-pr, denies stage/checks/assignments/relations/revert.
    let coder_tok = issue_agent_token_with_policy(
        &app,
        "gate-coder",
        SpaceId::PERSONAL,
        t1,
        Some(t1),
        fence,
        ExecutionPolicy::Coding,
        RuntimeKind::CodingRunner,
        false,
    );
    assert_eq!(
        app.call(bearer(
            Call::get(paths::ISSUES_BOARD).query("spaceId=1"),
            &coder_tok
        ))
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            bearer(Call::post(&paths::thread_work_link_pr(&t1_ref)), &coder_tok)
                .json(&json!({ "repo": "example/app", "number": 11 }))
        )
        .await
        .status,
        200
    );
    for call in [
        Call::post(&paths::thread_work_stage(&t1_ref)).json(&json!({ "stage": "working" })),
        Call::post(&paths::thread_work_checks(&t1_ref))
            .json(&json!({ "kind": "custom", "label": "No" })),
        Call::post(&paths::thread_work_assignments(&t1_ref)).json(&json!({
            "principalKind": "agent", "agentId": "gate-helper", "role": "reviewer"
        })),
        Call::post(&paths::thread_work_relations(&t1_ref))
            .json(&json!({ "toThreadId": t2.get(), "kind": "relates_to" })),
        Call::post(&paths::thread_work_revert_before_ship(&t1_ref))
            .json(&json!({ "reason": "No" })),
    ] {
        let res = app.call(bearer(call, &coder_tok)).await;
        assert_eq!(res.status, 403, "{}", res.text);
        assert_eq!(
            serde_json::from_str::<Value>(&res.text).unwrap()["code"],
            "tool_denied"
        );
    }

    // 3. ExecutionPolicy::Direct is rejected on every HTTP work route.
    let direct_tok = issue_fresh_agent_token(
        &app,
        "gate-lead",
        SpaceId::PERSONAL,
        t1,
        Some(t1),
        fence,
        ExecutionPolicy::Direct,
        RuntimeKind::ChatTurn,
        false,
    )
    .await;
    for call in [
        Call::get(paths::ISSUES_BOARD).query("spaceId=1"),
        Call::post(&paths::thread_work_stage(&t1_ref)).json(&json!({ "stage": "working" })),
        Call::post(&paths::thread_work_checks(&t1_ref))
            .json(&json!({ "kind": "custom", "label": "No" })),
        Call::post(&paths::thread_work_assignments(&t1_ref)).json(&json!({
            "principalKind": "agent", "agentId": "gate-helper", "role": "reviewer"
        })),
        Call::post(&paths::thread_work_relations(&t1_ref))
            .json(&json!({ "toThreadId": t2.get(), "kind": "relates_to" })),
        Call::post(&paths::thread_work_revert_before_ship(&t1_ref))
            .json(&json!({ "reason": "No" })),
        Call::post(&paths::thread_work_link_pr(&t1_ref))
            .json(&json!({ "repo": "example/app", "number": 12 })),
    ] {
        let res = app.call(bearer(call, &direct_tok)).await;
        assert_eq!(res.status, 403, "{}", res.text);
        assert_eq!(
            serde_json::from_str::<Value>(&res.text).unwrap()["code"],
            "tool_denied"
        );
    }

    // 4. Guest tokens (explicit is_guest AND stale is_guest=false with live ThreadGuest role)
    // and revoked/non-member tokens are rejected on HTTP work routes and MCP tools.
    let guest_tok = issue_fresh_agent_token(
        &app,
        "gate-guest",
        SpaceId::PERSONAL,
        t1,
        Some(t1),
        fence,
        ExecutionPolicy::Interactive,
        RuntimeKind::ChatTurn,
        true,
    )
    .await;
    let stale_guest_tok = issue_fresh_agent_token(
        &app,
        "gate-guest",
        SpaceId::PERSONAL,
        t1,
        Some(t1),
        fence,
        ExecutionPolicy::Interactive,
        RuntimeKind::ChatTurn,
        false,
    )
    .await;
    let outsider_tok = issue_agent_token(
        &app,
        "gate-outsider",
        SpaceId::PERSONAL,
        t1,
        Some(t1),
        fence,
        false,
    );
    for tok in [&guest_tok, &stale_guest_tok] {
        for call in [
            Call::get(paths::ISSUES_BOARD).query("spaceId=1"),
            Call::post(&paths::thread_work_link_pr(&t1_ref))
                .json(&json!({ "repo": "example/app", "number": 13 })),
            Call::post(&paths::thread_work_checks(&t1_ref))
                .json(&json!({ "kind": "custom", "label": "No" })),
        ] {
            assert_eq!(app.call(bearer(call, tok)).await.status, 403);
        }
        for (tool, args) in [
            (
                "thread_link_pr",
                json!({ "thread": t1_ref, "repo": "example/app", "number": 14 }),
            ),
            (
                "thread_add_check",
                json!({ "thread": t1_ref, "kind": "custom", "label": "No" }),
            ),
            (
                "thread_link_relation",
                json!({ "thread": t1_ref, "toThread": t2_ref, "kind": "relates_to" }),
            ),
            (
                "thread_assign_helper",
                json!({
                    "thread": t1_ref,
                    "principalKind": "agent",
                    "agentId": "gate-helper",
                    "role": "reviewer"
                }),
            ),
        ] {
            let rpc = call_mcp_as(&app, t1, tok, tool, args).await;
            assert_eq!(rpc["result"]["isError"], json!(true), "{tool}: {rpc}");
        }
    }
    let revoked_res = app
        .call(
            bearer(
                Call::post(&paths::thread_work_link_pr(&t1_ref)),
                &outsider_tok,
            )
            .json(&json!({ "repo": "example/app", "number": 15 })),
        )
        .await;
    assert_eq!(revoked_res.status, 403, "{}", revoked_res.text);
    assert_eq!(
        serde_json::from_str::<Value>(&revoked_res.text).unwrap()["code"],
        "membership_revoked"
    );
}

#[tokio::test]
async fn shipped_done_blocks_reopen_cancel_and_preserves_done_on_archive() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();
    let session = app.sign_in().await;

    let (task, room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Shipped release".to_owned(),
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

    wi.transition_stage(
        TransitionStageInput {
            thread_id: tid,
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
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: tid,
            kind: EvidenceKind::InBuild,
            external_uri: "ci://build/100".to_owned(),
            external_id: Some("build:100".to_owned()),
            commit_sha: Some("deadbeef".to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "ci".to_owned(),
            payload_json: json!({
                "platform": "server",
                "buildNumber": "100",
                "version": "1.0.0",
                "commitSha": "deadbeef"
            }),
            observed_at: now,
            idempotency_key: Some("ev-build-100".to_owned()),
            auto_advance: false,
        },
        now,
    )
    .await
    .unwrap();

    // PATCH /api/threads/{id} active -> 409 cannot_revert_shipped_item.
    let reopen_res = app
        .call(
            Call::patch(&paths::thread(&tref))
                .token(&session)
                .json(&json!({ "status": "active" })),
        )
        .await;
    assert_eq!(reopen_res.status, 409, "{}", reopen_res.text);
    assert_eq!(
        serde_json::from_str::<Value>(&reopen_res.text).unwrap()["code"],
        "cannot_revert_shipped_item"
    );
    assert_eq!(
        wi.get(tid).await.unwrap().unwrap().stage,
        CoreWorkStatus::Done
    );

    // PATCH /api/threads/{id}/work taskStatus -> todo / canceled both 409 cannot_revert_shipped_item.
    for next in ["todo", "canceled"] {
        let res = app
            .call(
                Call::patch(&paths::thread_work(&tref))
                    .token(&session)
                    .json(&json!({ "taskStatus": next })),
            )
            .await;
        assert_eq!(res.status, 409, "{next}: {}", res.text);
        assert_eq!(
            serde_json::from_str::<Value>(&res.text).unwrap()["code"],
            "cannot_revert_shipped_item"
        );
        assert_eq!(
            wi.get(tid).await.unwrap().unwrap().stage,
            CoreWorkStatus::Done
        );
    }

    // MCP task_update & thread_update cannot reopen or cancel Done items.
    let main_tok = issue_agent_token(
        &app,
        AgentId::MAIN.as_str(),
        SpaceId::PERSONAL,
        RoomId::MAIN,
        None,
        1,
        false,
    );
    for status in ["todo", "canceled"] {
        let tu = call_mcp_as(
            &app,
            tid,
            &main_tok,
            "task_update",
            json!({ "id": task.id.get(), "status": status }),
        )
        .await;
        assert_eq!(
            tu["result"]["isError"],
            json!(true),
            "task_update {status}: {tu}"
        );
        let th = call_mcp_as(
            &app,
            tid,
            &main_tok,
            "thread_update",
            json!({ "thread": tref, "status": status }),
        )
        .await;
        assert_eq!(
            th["result"]["isError"],
            json!(true),
            "thread_update {status}: {th}"
        );
    }
    assert_eq!(
        wi.get(tid).await.unwrap().unwrap().stage,
        CoreWorkStatus::Done
    );

    // Archiving via PATCH /api/threads/{id} preserves work_status = done.
    let archive1 = app
        .call(
            Call::patch(&paths::thread(&tref))
                .token(&session)
                .json(&json!({ "status": "archived" })),
        )
        .await;
    assert_eq!(archive1.status, 200, "{}", archive1.text);
    assert!(db.rooms().get(tid).await.unwrap().unwrap().is_archived());
    assert_eq!(
        wi.get(tid).await.unwrap().unwrap().stage,
        CoreWorkStatus::Done
    );

    // Archiving via PATCH /api/threads/{id}/work also preserves work_status = done.
    let archive2 = app
        .call(
            Call::patch(&paths::thread_work(&tref))
                .token(&session)
                .json(&json!({ "status": "archived" })),
        )
        .await;
    assert_eq!(archive2.status, 200, "{}", archive2.text);
    assert!(db.rooms().get(tid).await.unwrap().unwrap().is_archived());
    assert_eq!(
        wi.get(tid).await.unwrap().unwrap().stage,
        CoreWorkStatus::Done
    );

    // Direct TaskService::update refuses unshipped Done -> Todo on an Issue, allows PersonalTodo.
    let (unshipped_issue, unshipped_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Unshipped issue".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let unshipped_tid = unshipped_room.unwrap().id;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: unshipped_tid,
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
    assert!(
        app.state
            .tasks()
            .update(
                unshipped_issue.id,
                TaskChange::status(opensecond_core::task::Status::Todo),
                Who::Person,
                None,
            )
            .await
            .is_err()
    );

    let (personal, personal_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Personal errand".to_owned(),
                owner: Some(Owner::Person),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let personal_tid = personal_room.unwrap().id;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: personal_tid,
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
    assert!(
        app.state
            .tasks()
            .update(
                personal.id,
                TaskChange::status(opensecond_core::task::Status::Todo),
                Who::Person,
                None,
            )
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn mcp_task_done_task_update_and_runner_done_enforce_space_bound_thread_and_actor() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();

    let space2 = db
        .spaces()
        .create(
            &NewSpace {
                name: "Space Two".to_owned(),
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
                name: "space2-main".to_owned(),
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            now,
        )
        .await
        .unwrap();

    let (t1_task, t1_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Space1 A".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let t1 = t1_room.unwrap().id;

    let (t2_task, t2_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Space1 B".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let t2 = t2_room.unwrap().id;

    let (s2_task, s2_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Space2 Task".to_owned(),
                space: Some(space2.id),
                room: Some(scope2.id),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let _s2_tid = s2_room.unwrap().id;

    // 1. Space-1 room token cannot call task_done or task_update on Space-2 task.
    let space1_tok = issue_agent_token(
        &app,
        AgentId::MAIN.as_str(),
        SpaceId::PERSONAL,
        RoomId::MAIN,
        None,
        1,
        false,
    );
    let cross_done = call_mcp_as(
        &app,
        RoomId::MAIN,
        &space1_tok,
        "task_done",
        json!({ "id": s2_task.id.get(), "summary": "Cross-space close" }),
    )
    .await;
    assert_eq!(cross_done["result"]["isError"], json!(true), "{cross_done}");
    let cross_upd = call_mcp_as(
        &app,
        RoomId::MAIN,
        &space1_tok,
        "task_update",
        json!({ "id": s2_task.id.get(), "title": "Tampered" }),
    )
    .await;
    assert_eq!(cross_upd["result"]["isError"], json!(true), "{cross_upd}");
    assert_eq!(
        db.tasks().get(s2_task.id).await.unwrap().unwrap().title,
        "Space2 Task"
    );

    // 2. Thread-bound token (bound to t1) cannot mutate t2 via task_done or task_update.
    let fence1 = db.tasks().fence_token_of(t1).await.unwrap().unwrap();
    let bound_tok = issue_agent_token(
        &app,
        AgentId::MAIN.as_str(),
        SpaceId::PERSONAL,
        t1,
        Some(t1),
        fence1,
        false,
    );
    let bound_done = call_mcp_as(
        &app,
        t1,
        &bound_tok,
        "task_done",
        json!({ "id": t2_task.id.get(), "summary": "Wrong thread" }),
    )
    .await;
    assert_eq!(bound_done["result"]["isError"], json!(true), "{bound_done}");
    let bound_upd = call_mcp_as(
        &app,
        t1,
        &bound_tok,
        "task_update",
        json!({ "id": t2_task.id.get(), "title": "Wrong thread" }),
    )
    .await;
    assert_eq!(bound_upd["result"]["isError"], json!(true), "{bound_upd}");
    assert_eq!(
        db.tasks().get(t2_task.id).await.unwrap().unwrap().title,
        "Space1 B"
    );

    // 3. RunnerDone refuses cross-Space and mismatched bound_thread_id targets.
    let runner_s1 = app
        .state
        .execution_tokens()
        .issue(
            ExecutionIdentity {
                actor_agent_id: AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::CodingRunner,
                policy: ExecutionPolicy::Coding,
                lane: ExecutionLaneKey::Channel {
                    scope_id: RoomId::MAIN,
                    agent_id: AgentId::MAIN,
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Runner,
            None,
            Some("box".to_owned()),
            None,
        )
        .await
        .unwrap();
    let runner_cross = app
        .call(
            bearer(Call::post(paths::MCP_RUNNER), runner_s1.as_str()).json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "task_done", "arguments": { "task": s2_task.id.get(), "summary": "x" } }
            })),
        )
        .await;
    assert_eq!(runner_cross.status, 200, "{}", runner_cross.text);
    let rc_json: Value = serde_json::from_str(&runner_cross.text).unwrap();
    assert_eq!(rc_json["result"]["isError"], json!(true), "{rc_json}");

    let runner_bound = app
        .state
        .execution_tokens()
        .issue(
            ExecutionIdentity {
                actor_agent_id: AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
                scope_id: t1,
                thread_id: Some(t1),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::CodingRunner,
                policy: ExecutionPolicy::Coding,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: t1,
                    agent_id: AgentId::MAIN,
                },
                fence_token: fence1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Runner,
            None,
            Some("box".to_owned()),
            None,
        )
        .await
        .unwrap();
    let runner_wrong_thread = app
        .call(
            bearer(Call::post(paths::MCP_RUNNER), runner_bound.as_str())
                .header("x-opensecond-thread", &t1.get().to_string())
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": "task_done", "arguments": { "task": t2_task.id.get(), "summary": "x" } }
                })),
        )
        .await;
    assert_eq!(
        runner_wrong_thread.status, 200,
        "{}",
        runner_wrong_thread.text
    );
    let rwt_json: Value = serde_json::from_str(&runner_wrong_thread.text).unwrap();
    assert_eq!(rwt_json["result"]["isError"], json!(true), "{rwt_json}");

    // 4. Direct TaskService::update(..., Status::Done, Who::Assistant, None) records System actor
    // (never hardcoded `agent:main`).
    wi.add_check(
        opensecond_db::NewWorkCheck {
            thread_id: t1,
            kind: opensecond_core::work_item::CheckKind::OwnerAccepted,
            label: "Needs owner".to_owned(),
            target_ref: None,
            required: true,
        },
        now,
    )
    .await
    .unwrap();
    app.state
        .tasks()
        .update(
            t1_task.id,
            TaskChange::status(opensecond_core::task::Status::Done),
            Who::Assistant,
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        wi.get(t1).await.unwrap().unwrap().stage,
        CoreWorkStatus::InReview
    );
    let events = wi.list_events(t1).await.unwrap();
    let demote = events
        .iter()
        .rfind(|e| e.to_status == Some(CoreWorkStatus::InReview))
        .expect("expected in_review transition event");
    assert_eq!(
        demote.actor_kind,
        opensecond_core::work_item::ActorKind::System
    );
    assert_ne!(demote.actor_id.as_deref(), Some(AgentId::MAIN.as_str()));

    // 5. Guest token calling task_done / task_update is refused.
    let guest_tok = issue_agent_token(
        &app,
        AgentId::MAIN.as_str(),
        SpaceId::PERSONAL,
        RoomId::MAIN,
        None,
        1,
        true,
    );
    for (tool, args) in [
        (
            "task_done",
            json!({ "id": t2_task.id.get(), "summary": "guest" }),
        ),
        (
            "task_update",
            json!({ "id": t2_task.id.get(), "title": "guest" }),
        ),
    ] {
        let rpc = call_mcp_as(&app, RoomId::MAIN, &guest_tok, tool, args).await;
        assert_eq!(rpc["result"]["isError"], json!(true), "{tool}: {rpc}");
    }
    let _ = t2;
}

#[tokio::test]
async fn legacy_kernel_auto_done_enforces_strict_work_kind_allowlists() {
    use opensecond_server::services::connections::{AlertTaskUpdate, KernelConnectionHost};
    use opensecond_server::services::health_data::WalkTasks;
    use opensecond_server::services::messaging::hooks::{ServerTasks, Tasks as _};
    use opensecond_server::services::personal_tasks::PersonalTasks;

    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();

    let (issue_t, issue_r) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Issue".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let issue_tid = issue_r.unwrap().id;
    let (sub_t, sub_r) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Subtask".to_owned(),
                parent: Some(issue_t.id),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let _ = sub_r.unwrap().id;
    let (finding_t, finding_r) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Finding".to_owned(),
                parent: Some(issue_t.id),
                finding: true,
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let _ = finding_r.unwrap().id;
    let (personal_t, personal_r) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Personal".to_owned(),
                owner: Some(Owner::Person),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let _ = personal_r.unwrap().id;
    let (session_t, session_r) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Session".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let session_tid = session_r.unwrap().id;
    wi.set_work_kind(session_tid, WorkKind::SessionTask, now)
        .await
        .unwrap();

    // 1. Connection alert auto-done allows SessionTask ONLY.
    for blocked in [issue_t.id, sub_t.id, finding_t.id, personal_t.id] {
        assert!(
            Box::pin(KernelConnectionHost::update_alert_task_for_app(
                &app.state,
                blocked,
                AlertTaskUpdate {
                    done: true,
                    action: None,
                    parked_until: None,
                },
            ))
            .await
            .is_err(),
            "connection alert should reject task {}",
            blocked.get()
        );
    }
    assert!(
        Box::pin(KernelConnectionHost::update_alert_task_for_app(
            &app.state,
            session_t.id,
            AlertTaskUpdate {
                done: true,
                action: None,
                parked_until: None,
            },
        ))
        .await
        .is_ok()
    );
    assert_eq!(
        wi.get(session_tid).await.unwrap().unwrap().stage,
        CoreWorkStatus::Done
    );

    // 2. Messaging hook auto-done allows PersonalTodo | SessionTask ONLY.
    let msg_tasks = ServerTasks::new(
        app.state.tasks().clone(),
        db.rooms(),
        db.events(),
        app.state.push().clone(),
        std::sync::Arc::clone(&app.clock) as std::sync::Arc<dyn opensecond_core::Clock>,
    );
    for blocked in [issue_t.id, sub_t.id, finding_t.id] {
        assert!(
            msg_tasks.done(blocked.get()).await.is_err(),
            "messaging hook should reject task {}",
            blocked.get()
        );
    }
    assert!(msg_tasks.done(personal_t.id.get()).await.is_ok());
    let (session2_t, session2_r) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Session 2".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    wi.set_work_kind(session2_r.unwrap().id, WorkKind::SessionTask, now)
        .await
        .unwrap();
    assert!(msg_tasks.done(session2_t.id.get()).await.is_ok());

    // 3. Health walk auto-done allows PersonalTodo | SessionTask ONLY.
    let walk = PersonalTasks::new(app.state.tasks().clone());
    for blocked in [issue_t.id, sub_t.id, finding_t.id] {
        assert!(
            walk.close(blocked.get(), "walk proof".to_owned(), now)
                .await
                .is_err(),
            "health walk should reject task {}",
            blocked.get()
        );
    }
    let (personal2_t, _) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Personal 2".to_owned(),
                owner: Some(Owner::Person),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let (session3_t, session3_r) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Session 3".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    wi.set_work_kind(session3_r.unwrap().id, WorkKind::SessionTask, now)
        .await
        .unwrap();
    assert!(
        walk.close(personal2_t.id.get(), "walk proof".to_owned(), now)
            .await
            .is_ok()
    );
    assert!(
        walk.close(session3_t.id.get(), "walk proof".to_owned(), now)
            .await
            .is_ok()
    );
    assert_ne!(
        wi.get(issue_tid).await.unwrap().unwrap().stage,
        CoreWorkStatus::Done
    );
}

#[tokio::test]
async fn batch_summaries_for_threads_and_remove_relation_assign_sse_cascades() {
    use std::collections::BTreeSet;

    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let session = app.sign_in().await;

    let agent = make_agent(
        "cascade-bot",
        "Cascade Bot",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
    );
    db.agents().create(&agent, now).await.unwrap();

    let (parent_a_task, parent_a_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Parent A".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let parent_a = parent_a_room.unwrap().id;
    let (_, child_a_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Child A".to_owned(),
                parent: Some(parent_a_task.id),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let child_a = child_a_room.unwrap().id;
    let child_a_ref = format!("thread-{}", child_a.get());

    let (parent_b_task, parent_b_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Parent B".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let parent_b = parent_b_room.unwrap().id;
    let (_, child_b_room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Child B".to_owned(),
                parent: Some(parent_b_task.id),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let child_b = child_b_room.unwrap().id;

    let add_rel = app
        .call(
            Call::post(&paths::thread_work_relations(&child_a_ref))
                .token(&session)
                .json(&json!({ "toThreadId": child_b.get(), "kind": "depends_on" })),
        )
        .await;
    assert_eq!(add_rel.status, 200, "{}", add_rel.text);
    let rel_id = serde_json::from_str::<Value>(&add_rel.text).unwrap()["relation"]["id"]
        .as_i64()
        .unwrap();

    // Batch summaries_for_threads returns empty on empty input and deduplicates cleanly.
    assert!(
        app.state
            .work_items()
            .summaries_for_threads(&[])
            .await
            .is_empty()
    );
    let batch = app
        .state
        .work_items()
        .summaries_for_threads(&[child_a, child_b, child_a])
        .await;
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[&child_a].starts_after.len(), 1);
    assert_eq!(batch[&child_b].blocks.len(), 1);

    // Deleting a relation cascades SSE `thread_updated` (changeKind = "relation") to both
    // endpoints AND both parents.
    let mut rx = app.state.sync().subscribe();
    let del_rel = app
        .call(Call::delete(&paths::thread_work_relation(&child_a_ref, rel_id)).token(&session))
        .await;
    assert_eq!(del_rel.status, 200, "{}", del_rel.text);
    let mut relation_targets = BTreeSet::new();
    while let Ok(ev) = rx.try_recv() {
        if let SyncLiveEvent::ThreadUpdated { payload, .. } = ev
            && payload.change_kind.as_deref() == Some("relation")
        {
            relation_targets.insert(payload.thread_id.get());
        }
    }
    let expected_rel: BTreeSet<i64> = [child_a, child_b, parent_a, parent_b]
        .into_iter()
        .map(RoomId::get)
        .collect();
    assert_eq!(relation_targets, expected_rel);

    // Assigning a thread cascades SSE `thread_updated` (changeKind = "assignment") to child and parent.
    let assign_res = app
        .call(
            Call::post(&paths::thread_assign(&child_a_ref))
                .token(&session)
                .json(&json!({ "assigneeKind": "agent", "assigneeAgentId": "cascade-bot" })),
        )
        .await;
    assert_eq!(assign_res.status, 200, "{}", assign_res.text);
    let mut assign_targets = BTreeSet::new();
    while let Ok(ev) = rx.try_recv() {
        if let SyncLiveEvent::ThreadUpdated { payload, .. } = ev
            && payload.change_kind.as_deref() == Some("assignment")
        {
            assign_targets.insert(payload.thread_id.get());
        }
    }
    let expected_assign: BTreeSet<i64> = [child_a, parent_a].into_iter().map(RoomId::get).collect();
    assert_eq!(assign_targets, expected_assign);
}
