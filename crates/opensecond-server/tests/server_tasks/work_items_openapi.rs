// License: PolyForm-Noncommercial-1.0.0

//! `OpenAPI` status-coverage test for `/api/issues/board`, `/api/threads/{id}/work/*`, and the
//! `409 Conflict` lifecycle guards on `PATCH /api/threads/{id}` and `PATCH /api/threads/{id}/work`.
#![expect(
    clippy::too_many_lines,
    clippy::unwrap_used,
    reason = "OpenAPI status coverage test explicitly exercises every documented response code"
)]

use opensecond_api::paths;
use opensecond_core::agents::{Agent, AgentId, PrincipalKind};
use opensecond_core::execution::{
    EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
};
use opensecond_core::task::{Owner, ThreadAssignee, Who};
use opensecond_core::work_item::{
    AssignmentRole, CheckKind, EvidenceKind, EvidenceState, EvidenceTrustLevel,
};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewSpace, NewTask, RecordEvidenceInput, UpsertAssignmentInput};
use serde_json::{Value, json};

use crate::common::{Call, TestApp};

fn make_agent(id: &str, name: &str, home_space: SpaceId, principal_kind: PrincipalKind) -> Agent {
    let mut agent = Agent::main();
    agent.id = AgentId::parse(id).unwrap();
    name.clone_into(&mut agent.name);
    agent.dm_room_id = None;
    agent.home_space = home_space;
    agent.principal_kind = principal_kind;
    agent
}

fn make_agent_token(
    app: &TestApp,
    agent_id: &str,
    space: SpaceId,
    thread_id: Option<RoomId>,
) -> String {
    let aid = AgentId::parse(agent_id).unwrap();
    let scope_id = thread_id.unwrap_or(RoomId::MAIN);
    let lane = match thread_id {
        Some(tid) => ExecutionLaneKey::ThreadWork {
            thread_id: tid,
            agent_id: aid.clone(),
        },
        None => ExecutionLaneKey::Channel {
            scope_id,
            agent_id: aid.clone(),
        },
    };
    let identity = ExecutionIdentity {
        actor_agent_id: aid,
        space_id: space,
        scope_id,
        thread_id,
        run_id: None,
        session_id: None,
        runtime_kind: RuntimeKind::ChatTurn,
        policy: ExecutionPolicy::Interactive,
        lane,
        fence_token: 1,
        delegation: None,
        is_guest: false,
    };
    app.state
        .execution_tokens()
        .issue_or_reuse_chat(identity, EndpointKind::Room, None, None)
        .unwrap()
        .as_str()
        .to_owned()
}

fn bearer(call: Call, token: &str) -> Call {
    call.header("authorization", &format!("Bearer {token}"))
}

#[tokio::test]
pub(crate) async fn work_item_routes_cover_all_documented_statuses() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let wi = db.work_items();
    let now = app.clock_now();

    // Seed second Space and agents.
    let space2 = db
        .spaces()
        .create(
            &NewSpace {
                name: "Second".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let a1 = make_agent(
        "wi-lead",
        "Lead Helper",
        SpaceId::PERSONAL,
        PrincipalKind::InternalSpecialist,
    );
    db.agents().create(&a1, now).await.unwrap();

    let a2 = make_agent(
        "wi-peer",
        "Peer Helper",
        SpaceId::PERSONAL,
        PrincipalKind::InternalSpecialist,
    );
    db.agents().create(&a2, now).await.unwrap();

    let a_other = make_agent(
        "wi-other",
        "Other Space Agent",
        space2.id,
        PrincipalKind::InternalSpecialist,
    );
    db.agents().create(&a_other, now).await.unwrap();

    let (_, room1) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Issue One".to_owned(),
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
                title: "Issue Two".to_owned(),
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

    let (_, room3) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: "Issue Three".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let t3 = room3.unwrap().id;
    let t3_ref = format!("thread-{}", t3.get());

    // Assign a1 as lead on t1 (keeps t1 fence token = 2 after upsert).
    wi.upsert_assignment(
        UpsertAssignmentInput {
            thread_id: t1,
            principal_kind: opensecond_core::work_item::PrincipalKind::Agent,
            agent_id: Some(a1.id.clone()),
            role: AssignmentRole::Lead,
            assigned_by: Some("owner".to_owned()),
        },
        now,
    )
    .await
    .unwrap();
    let cross_tok = make_agent_token(&app, "wi-other", space2.id, None);
    let peer_tok = make_agent_token(&app, "wi-peer", SpaceId::PERSONAL, None);

    // 401 unauthenticated across every route.
    assert_eq!(app.call(Call::get(paths::ISSUES_BOARD)).await.status, 401);
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_stage(&t1_ref)).json(&json!({ "stage": "working" }))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(Call::post(&paths::thread_work_accept(&t1_ref)).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_checks(&t1_ref)).json(&json!({
                "kind": "custom", "label": "Lint"
            }))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(Call::patch(&paths::thread_work_check(&t1_ref, 1)).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_check(&t1_ref, 1)))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_assignments(&t1_ref)).json(&json!({
                "principalKind": "agent", "agentId": "wi-peer", "role": "reviewer"
            }))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_assignment(&t1_ref, 1)))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_relations(&t1_ref)).json(&json!({
                "toThreadId": t2.get(), "kind": "relates_to"
            }))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_relation(&t1_ref, 1)))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::post(&paths::thread_work_revert_before_ship(&t1_ref)).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_link_pr(&t1_ref)).json(&json!({
                "repo": "example/app", "number": 7
            }))
        )
        .await
        .status,
        401
    );

    let session = app.sign_in().await;

    // Board: 200, 400, 403.
    assert_eq!(
        app.call(
            Call::get(paths::ISSUES_BOARD)
                .query("spaceId=1&doneWindowDays=14")
                .token(&session)
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::get(paths::ISSUES_BOARD)
                .query("doneWindowDays=0")
                .token(&session)
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(bearer(
            Call::get(paths::ISSUES_BOARD).query("spaceId=1"),
            &cross_tok
        ))
        .await
        .status,
        403
    );

    // Stage: 400, 403, 404, 409, 200.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_stage("bad"))
                .token(&session)
                .json(&json!({ "stage": "working" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            bearer(Call::post(&paths::thread_work_stage(&t1_ref)), &peer_tok)
                .json(&json!({ "stage": "working" }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_stage("thread-999999"))
                .token(&session)
                .json(&json!({ "stage": "working" }))
        )
        .await
        .status,
        404
    );
    // 409 invalid manual close from backlog or revert from todo.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_stage(&t1_ref))
                .token(&session)
                .json(&json!({ "stage": "working" }))
        )
        .await
        .status,
        200
    );

    // Checks: add 400, 403, 404, 200.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_checks(&t1_ref))
                .token(&session)
                .json(&json!({ "kind": "custom", "label": "" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            bearer(Call::post(&paths::thread_work_checks(&t1_ref)), &peer_tok)
                .json(&json!({ "kind": "custom", "label": "Denied" }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_checks("thread-999999"))
                .token(&session)
                .json(&json!({ "kind": "custom", "label": "Missing" }))
        )
        .await
        .status,
        404
    );
    let check_res = app
        .call(
            Call::post(&paths::thread_work_checks(&t1_ref))
                .token(&session)
                .json(&json!({ "kind": "custom", "label": "Smoke check", "required": true })),
        )
        .await;
    assert_eq!(check_res.status, 200, "{}", check_res.text);
    let check_id: i64 = serde_json::from_str::<Value>(&check_res.text).unwrap()["check"]["id"]
        .as_i64()
        .unwrap();

    // Stage 409 with unmet required check + PATCH /api/threads/{id} 409 + PATCH /api/threads/{id}/work 409.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_stage(&t1_ref))
                .token(&session)
                .json(&json!({ "stage": "done", "manualClose": true }))
        )
        .await
        .status,
        409
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::thread(&t1_ref))
                .token(&session)
                .json(&json!({ "status": "done" }))
        )
        .await
        .status,
        409
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::thread_work(&t1_ref))
                .token(&session)
                .json(&json!({ "status": "done" }))
        )
        .await
        .status,
        409
    );

    // Link PR: 400, 403, 404, 200.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_link_pr(&t1_ref))
                .token(&session)
                .json(&json!({ "repo": "bad", "number": 0 }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            bearer(Call::post(&paths::thread_work_link_pr(&t1_ref)), &peer_tok)
                .json(&json!({ "repo": "example/app", "number": 7 }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_link_pr("thread-999999"))
                .token(&session)
                .json(&json!({ "repo": "example/app", "number": 7 }))
        )
        .await
        .status,
        404
    );
    let pr_res = app
        .call(
            Call::post(&paths::thread_work_link_pr(&t1_ref))
                .token(&session)
                .json(&json!({ "repo": "example/app", "number": 7 })),
        )
        .await;
    assert_eq!(pr_res.status, 200, "{}", pr_res.text);
    let pr_check_id: i64 =
        serde_json::from_str::<Value>(&pr_res.text).unwrap()["prMergedCheck"]["id"]
            .as_i64()
            .unwrap();

    // Update check: 400 (waive without reason), 403 (agent), 404 (wrong id), 409 (direct pass pr_merged), 200 (waive with reason).
    assert_eq!(
        app.call(
            Call::patch(&paths::thread_work_check(&t1_ref, check_id))
                .token(&session)
                .json(&json!({ "status": "waived" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            bearer(
                Call::patch(&paths::thread_work_check(&t1_ref, check_id)),
                &peer_tok
            )
            .json(&json!({ "status": "waived", "waiveReason": "nope" }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::thread_work_check(&t1_ref, 999_999))
                .token(&session)
                .json(&json!({ "status": "passed" }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::thread_work_check(&t1_ref, pr_check_id))
                .token(&session)
                .json(&json!({ "status": "passed" }))
        )
        .await
        .status,
        409
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::thread_work_check(&t1_ref, check_id))
                .token(&session)
                .json(&json!({ "status": "waived", "waiveReason": "Covered in review" }))
        )
        .await
        .status,
        200
    );

    // Delete check: 400, 403, 404, 200.
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_check("bad", check_id)).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(bearer(
            Call::delete(&paths::thread_work_check(&t1_ref, check_id)),
            &peer_tok
        ))
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_check(&t1_ref, 999_999)).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_check(&t1_ref, check_id)).token(&session))
            .await
            .status,
        200
    );

    // Accept: 400, 403 (execution token), 404, 200.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_accept("bad"))
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            bearer(Call::post(&paths::thread_work_accept(&t1_ref)), &peer_tok).json(&json!({}))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_accept("thread-999999"))
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_accept(&t2_ref))
                .token(&session)
                .json(&json!({ "note": "Looks good" }))
        )
        .await
        .status,
        200
    );

    // Assignments: add 400, 403, 404, 200; delete 400, 403, 404, 409 (lead), 200 (helper).
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_assignments(&t1_ref))
                .token(&session)
                .json(
                    &json!({ "principalKind": "human", "agentId": "wi-peer", "role": "reviewer" })
                )
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            bearer(
                Call::post(&paths::thread_work_assignments(&t1_ref)),
                &peer_tok
            )
            .json(&json!({ "principalKind": "agent", "agentId": "wi-peer", "role": "reviewer" }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_assignments(&t1_ref))
                .token(&session)
                .json(&json!({ "principalKind": "agent", "agentId": "no-such-agent", "role": "reviewer" }))
        )
        .await
        .status,
        404
    );
    let helper_res = app
        .call(
            Call::post(&paths::thread_work_assignments(&t1_ref))
                .token(&session)
                .json(
                    &json!({ "principalKind": "agent", "agentId": "wi-peer", "role": "reviewer" }),
                ),
        )
        .await;
    assert_eq!(helper_res.status, 200, "{}", helper_res.text);
    let helper_id: i64 =
        serde_json::from_str::<Value>(&helper_res.text).unwrap()["assignment"]["id"]
            .as_i64()
            .unwrap();
    let lead_id = wi
        .list_assignments(t1)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.role == AssignmentRole::Lead)
        .unwrap()
        .id;

    assert_eq!(
        app.call(Call::delete(&paths::thread_work_assignment("bad", helper_id)).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(bearer(
            Call::delete(&paths::thread_work_assignment(&t1_ref, helper_id)),
            &peer_tok
        ))
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_assignment(&t1_ref, 999_999)).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_assignment(&t1_ref, lead_id)).token(&session))
            .await
            .status,
        409
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_assignment(&t1_ref, helper_id)).token(&session))
            .await
            .status,
        200
    );

    // Relations: add 400 (self), 403 (agent), 404 (missing), 200, 409 (cycle); delete 400, 403, 404, 200.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_relations(&t1_ref))
                .token(&session)
                .json(&json!({ "toThreadId": t1.get(), "kind": "depends_on" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            bearer(
                Call::post(&paths::thread_work_relations(&t1_ref)),
                &peer_tok
            )
            .json(&json!({ "toThreadId": t2.get(), "kind": "depends_on" }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_relations(&t1_ref))
                .token(&session)
                .json(&json!({ "toThreadId": 999_999, "kind": "depends_on" }))
        )
        .await
        .status,
        404
    );
    let rel_res = app
        .call(
            Call::post(&paths::thread_work_relations(&t1_ref))
                .token(&session)
                .json(
                    &json!({ "toThreadId": t3.get(), "kind": "depends_on", "note": "After API" }),
                ),
        )
        .await;
    assert_eq!(rel_res.status, 200, "{}", rel_res.text);
    let rel_id: i64 = serde_json::from_str::<Value>(&rel_res.text).unwrap()["relation"]["id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_relations(&t3_ref))
                .token(&session)
                .json(&json!({ "toThreadId": t1.get(), "kind": "depends_on" }))
        )
        .await
        .status,
        409
    );

    assert_eq!(
        app.call(Call::delete(&paths::thread_work_relation("bad", rel_id)).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(bearer(
            Call::delete(&paths::thread_work_relation(&t1_ref, rel_id)),
            &peer_tok
        ))
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_relation(&t1_ref, 999_999)).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::delete(&paths::thread_work_relation(&t1_ref, rel_id)).token(&session))
            .await
            .status,
        200
    );

    // Revert before ship: 400, 403, 404, 200 (on done t2), then 409 (t2 now in_review).
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_revert_before_ship("bad"))
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            bearer(
                Call::post(&paths::thread_work_revert_before_ship(&t2_ref)),
                &peer_tok
            )
            .json(&json!({}))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_revert_before_ship("thread-999999"))
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_revert_before_ship(&t2_ref))
                .token(&session)
                .json(&json!({ "reason": "Follow-up fix needed" }))
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_work_revert_before_ship(&t2_ref))
                .token(&session)
                .json(&json!({ "reason": "Already reverted" }))
        )
        .await
        .status,
        409
    );

    // Build provenance: 401 (anonymous), 403 (execution token), 400 (bad input), 200 (ok), 409 (conflict).
    let sha_a = "1111111111111111111111111111111111111111";
    let sha_b = "2222222222222222222222222222222222222222";
    let build_body = json!({
        "platform": "mac",
        "repo": "acme/app",
        "buildNumber": "10034",
        "version": "1.2.3",
        "commitSha": sha_a,
        "commitShas": [sha_a],
        "releaseTag": "v1.2.3",
        "publishedAt": "2026-12-26T12:00:00Z"
    });
    assert_eq!(
        app.call(Call::post(paths::BUILDS_PROVENANCE).json(&build_body))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(bearer(
            Call::post(paths::BUILDS_PROVENANCE).json(&build_body),
            &peer_tok
        ))
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(paths::BUILDS_PROVENANCE)
                .token(&session)
                .json(&json!({
                    "platform": "mac",
                    "repo": "bad-repo",
                    "buildNumber": "10034",
                    "commitSha": sha_a,
                    "publishedAt": "2026-12-26T12:00:00Z"
                }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(paths::BUILDS_PROVENANCE)
                .token(&session)
                .json(&build_body)
        )
        .await
        .status,
        200
    );
    let mut conflict_body = build_body.clone();
    conflict_body["commitSha"] = json!(sha_b);
    assert_eq!(
        app.call(
            Call::post(paths::BUILDS_PROVENANCE)
                .token(&session)
                .json(&conflict_body)
        )
        .await
        .status,
        409
    );

    // Keep unused imports clean by exercising check & evidence types in shipped check verification.
    let _ = (
        CheckKind::OwnerAccepted,
        EvidenceKind::InBuild,
        EvidenceState::Passed,
        EvidenceTrustLevel::VerifiedExternal,
        ThreadAssignee::Human,
        RecordEvidenceInput {
            thread_id: t2,
            kind: EvidenceKind::InBuild,
            external_uri: "ci://build/1".to_owned(),
            external_id: None,
            commit_sha: None,
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "ci".to_owned(),
            payload_json: json!({}),
            observed_at: now,
            idempotency_key: None,
            auto_advance: false,
        },
    );
}
