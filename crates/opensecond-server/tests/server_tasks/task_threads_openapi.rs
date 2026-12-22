//! `OpenAPI` coverage tests for ADR 0038 Phase 2 routes: branch message as task, track runner
//! session as task thread, and steer task thread composer.
#![expect(
    clippy::too_many_lines,
    reason = "exercises 200/400/401/404 status codes explicitly"
)]

use opensecond_api::paths;
use opensecond_api::task_thread::{BranchTaskReply, ThreadSteerReply, TrackSessionReply};
use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_db::Database;
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn task_thread_routes_cover_branch_steer_and_track_statuses() {
    let app = TestApp::new().await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.state.runners().heard("box");

    let db = Database::connect(&app.url).await.unwrap();
    let msg = db
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Ship thread support".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();

    // 401 when unauthenticated.
    assert_eq!(
        app.call(Call::post(&paths::message_branch(msg.id.get().into())).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::post(&paths::room_steer(1.into())).json(&json!({ "text": "go" })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::post("/api/runner/sessions/r-a1b2/track").json(&json!({ "room": 1 })))
            .await
            .status,
        401
    );

    let session = app.sign_in().await;

    // 400 and 404 on branch.
    assert_eq!(
        app.call(
            Call::post("/api/messages/0/branch")
                .token(&session)
                .json(&json!({})),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/messages/999999/branch")
                .token(&session)
                .json(&json!({})),
        )
        .await
        .status,
        404
    );

    // 200 on branch.
    let branched_res = app
        .call(
            Call::post(&paths::message_branch(msg.id.get().into()))
                .token(&session)
                .json(&json!({ "start": false })),
        )
        .await;
    assert_eq!(branched_res.status, 200, "{}", branched_res.text);
    let branched: BranchTaskReply = branched_res.read_as();

    // 400 and 404 on steer.
    assert_eq!(
        app.call(
            Call::post("/api/rooms/0/steer")
                .token(&session)
                .json(&json!({ "text": "ping" })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(&paths::room_steer(1.into()))
                .token(&session)
                .json(&json!({ "text": "not a thread" })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/rooms/999999/steer")
                .token(&session)
                .json(&json!({ "text": "missing" })),
        )
        .await
        .status,
        404
    );

    // 200 on steer.
    let steered_res = app
        .call(
            Call::post(&paths::room_steer(branched.room))
                .token(&session)
                .json(&json!({ "text": "please also check tests" })),
        )
        .await;
    assert_eq!(steered_res.status, 200, "{}", steered_res.text);
    let steered: ThreadSteerReply = steered_res.read_as();
    assert!(steered.ok);

    let second_steer_res = app
        .call(
            Call::post(&paths::room_steer(branched.room))
                .token(&session)
                .json(&json!({ "text": "follow up details" })),
        )
        .await;
    assert_eq!(second_steer_res.status, 200, "{}", second_steer_res.text);
    let second_steer: ThreadSteerReply = second_steer_res.read_as();

    // 400 on steer with >8 quotes; 200 on multi-quote steer preserving order in state.
    let too_many: Vec<_> = (0..=opensecond_api::talk::MAX_REPLY_QUOTES)
        .map(|i| json!({ "messageId": steered.message, "excerpt": format!("q{i}") }))
        .collect();
    assert_eq!(
        app.call(
            Call::post(&paths::room_steer(branched.room))
                .token(&session)
                .json(&json!({ "text": "too many", "quotes": too_many })),
        )
        .await
        .status,
        400
    );
    let multi_steer_res = app
        .call(
            Call::post(&paths::room_steer(branched.room))
                .token(&session)
                .json(&json!({
                    "text": "check both quoted parts",
                    "quotes": [
                        { "messageId": steered.message, "excerpt": "please also" },
                        { "messageId": second_steer.message }
                    ]
                })),
        )
        .await;
    assert_eq!(multi_steer_res.status, 200, "{}", multi_steer_res.text);
    let thread_state: opensecond_api::state::State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    let multi_msg = thread_state
        .chat
        .iter()
        .find(|m| m.text == "check both quoted parts")
        .unwrap();
    assert_eq!(multi_msg.quotes.len(), 2);
    assert_eq!(multi_msg.quotes[0].id, steered.message);
    assert_eq!(multi_msg.quotes[0].text, "please also");
    assert!(multi_msg.quotes[0].quoted);
    assert_eq!(multi_msg.quotes[1].id, second_steer.message);
    assert_eq!(multi_msg.quotes[1].text, "follow up details");
    assert!(!multi_msg.quotes[1].quoted);
    assert_eq!(multi_msg.reply.as_ref(), Some(&multi_msg.quotes[0]));

    // Seed a direct runner session r-a1b2.
    assert_eq!(
        app.call(
            Call::post("/api/runner/events")
                .header("authorization", "Bearer tok-box")
                .json(&json!({
                    "machine": "box",
                    "kind": "session",
                    "at": "2026-11-30T06:00:00Z",
                    "session": {
                        "id": "r-a1b2",
                        "title": "Direct session",
                        "project": "opensecond",
                        "status": "idle",
                        "cwd": "/work/opensecond",
                        "meta": { "direct": true }
                    }
                })),
        )
        .await
        .status,
        200
    );

    // 404 and 400 on track.
    assert_eq!(
        app.call(
            Call::post("/api/runner/sessions/r-dead/track")
                .token(&session)
                .json(&json!({ "room": 1 })),
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post("/api/runner/sessions/r-a1b2/track")
                .token(&session)
                .json(&json!({ "room": 0 })),
        )
        .await
        .status,
        400
    );

    // 200 on track.
    let tracked_res = app
        .call(
            Call::post("/api/runner/sessions/r-a1b2/track")
                .token(&session)
                .json(&json!({ "room": 1 })),
        )
        .await;
    assert_eq!(tracked_res.status, 200, "{}", tracked_res.text);
    let tracked: TrackSessionReply = tracked_res.read_as();
    assert_eq!(tracked.session.as_str(), "r-a1b2");

    // 400 when trying to track the already-tracked session again.
    assert_eq!(
        app.call(
            Call::post("/api/runner/sessions/r-a1b2/track")
                .token(&session)
                .json(&json!({ "room": 1 })),
        )
        .await
        .status,
        400
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "exercises all documented 200/400/401/403/404/409 statuses for POST /api/threads/{id}/assign"
)]
pub(crate) async fn thread_assign_covers_all_documented_statuses() {
    use opensecond_core::agents::AgentId;
    use opensecond_core::task::Who;
    use opensecond_db::{Database, NewTask};

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    for (id, name) in [("lead-a", "Lead A"), ("lead-b", "Lead B")] {
        assert_eq!(
            app.call(Call::post(paths::AGENTS).token(&session).json(&json!({
                "id": id,
                "name": name,
                "principal": "owner",
                "createDmRoom": false
            })))
            .await
            .status,
            200
        );
    }
    let parent_task = db
        .tasks()
        .create(
            NewTask {
                title: "Parent assign".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();
    let parent_room = db
        .rooms()
        .of_task(parent_task.id)
        .await
        .unwrap()
        .unwrap()
        .id;
    let child_task = db
        .tasks()
        .create(
            NewTask {
                title: "Child assign".to_owned(),
                parent: Some(parent_task.id),
                ..NewTask::default()
            },
            Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();
    let child_room = db.rooms().of_task(child_task.id).await.unwrap().unwrap().id;
    let parent_path = paths::thread_assign(&format!("thread-{}", parent_room.get()));
    let child_path = paths::thread_assign(&format!("thread-{}", child_room.get()));

    // 401 unauthenticated.
    assert_eq!(
        app.call(Call::post(&parent_path).json(&json!({ "assigneeKind": "human" })))
            .await
            .status,
        401
    );
    // 404 missing thread.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_assign("thread-999999"))
                .token(&session)
                .json(&json!({ "assigneeKind": "human" }))
        )
        .await
        .status,
        404
    );
    // 400 invalid assignee payload (human with agent id).
    assert_eq!(
        app.call(
            Call::post(&parent_path)
                .token(&session)
                .json(&json!({ "assigneeKind": "human", "assigneeAgentId": "lead-a" }))
        )
        .await
        .status,
        400
    );
    // 200 assign parent to lead-a.
    assert_eq!(
        app.call(
            Call::post(&parent_path)
                .token(&session)
                .json(&json!({ "assigneeKind": "agent", "assigneeAgentId": "lead-a" }))
        )
        .await
        .status,
        200
    );
    // 409 cycle assigning child to lead-a.
    assert_eq!(
        app.call(
            Call::post(&child_path)
                .token(&session)
                .json(&json!({ "assigneeKind": "agent", "assigneeAgentId": "lead-a" }))
        )
        .await
        .status,
        409
    );
    // 403 assigning child to disabled lead-b.
    let mut lead_b = db
        .agents()
        .get(&AgentId::parse("lead-b").unwrap())
        .await
        .unwrap()
        .unwrap();
    lead_b.enabled = false;
    db.agents().update(&lead_b, app.clock_now()).await.unwrap();
    assert_eq!(
        app.call(
            Call::post(&child_path)
                .token(&session)
                .json(&json!({ "assigneeKind": "agent", "assigneeAgentId": "lead-b" }))
        )
        .await
        .status,
        403
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "exercises all documented statuses for delegate, delegations list, and delegation/cancel"
)]
pub(crate) async fn thread_delegation_covers_all_documented_statuses() {
    use opensecond_core::task::Who;
    use opensecond_db::{Database, NewTask};

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    for id in ["del-a", "del-b", "del-off"] {
        assert_eq!(
            app.call(Call::post(paths::AGENTS).token(&session).json(&json!({
                "id": id,
                "name": id,
                "principal": "owner",
                "createDmRoom": false
            })))
            .await
            .status,
            200
        );
    }
    assert_eq!(
        app.call(
            Call::patch(&format!("{}/del-off", paths::AGENTS))
                .token(&session)
                .json(&json!({ "enabled": false }))
        )
        .await
        .status,
        200
    );

    let parent_task = db
        .tasks()
        .create(
            NewTask {
                title: "Delegate root".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let parent_room = db
        .rooms()
        .of_task(parent_task.id)
        .await
        .unwrap()
        .unwrap()
        .id;
    let delegate_path = paths::thread_delegate(&format!("thread-{}", parent_room.get()));
    let list_path = paths::thread_delegations(&format!("thread-{}", parent_room.get()));
    let cancel_path = paths::thread_cancel_delegation(&format!("thread-{}", parent_room.get()));

    // 401 unauthenticated.
    assert_eq!(
        app.call(Call::post(&delegate_path).json(&json!({ "children": [] })))
            .await
            .status,
        401
    );
    assert_eq!(app.call(Call::get(&list_path)).await.status, 401);
    assert_eq!(
        app.call(Call::post(&cancel_path).json(&json!({ "mode": "cascade" })))
            .await
            .status,
        401
    );

    // 404 missing thread.
    assert_eq!(
        app.call(
            Call::post(&paths::thread_delegate("thread-999999"))
                .token(&session)
                .json(&json!({ "children": [{ "title": "C", "assigneeAgentId": "del-a" }] }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(Call::get(&paths::thread_delegations("thread-999999")).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_cancel_delegation("thread-999999"))
                .token(&session)
                .json(&json!({ "mode": "cascade" }))
        )
        .await
        .status,
        404
    );

    // 400 invalid ref / empty batch.
    assert_eq!(
        app.call(
            Call::post(&delegate_path)
                .token(&session)
                .json(&json!({ "children": [] }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(Call::get(&paths::thread_delegations("bad-id")).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_cancel_delegation("bad-id"))
                .token(&session)
                .json(&json!({ "mode": "cascade" }))
        )
        .await
        .status,
        400
    );

    // 403 disabled target agent.
    assert_eq!(
        app.call(
            Call::post(&delegate_path)
                .token(&session)
                .json(&json!({ "children": [{ "title": "Off", "assigneeAgentId": "del-off" }] }))
        )
        .await
        .status,
        403
    );

    // 422 fan-out limit exceeded (7 > 6).
    let seven: Vec<_> = (0..7)
        .map(|i| json!({ "title": format!("S{i}"), "assigneeAgentId": "del-a" }))
        .collect();
    assert_eq!(
        app.call(
            Call::post(&delegate_path)
                .token(&session)
                .json(&json!({ "children": seven }))
        )
        .await
        .status,
        422
    );

    // 200 delegate valid child.
    let ok = app
        .call(Call::post(&delegate_path).token(&session).json(&json!({
            "children": [{ "title": "Child 1", "assigneeAgentId": "del-a" }],
            "suspendParent": true
        })))
        .await;
    assert_eq!(ok.status, 200, "delegate ok: {}", ok.text);

    // 409 parent is now waiting_children (cannot re-suspend into waiting_children? Actually
    // self-delegate non-reentry or cycle triggers 409).
    let child_id =
        serde_json::from_str::<serde_json::Value>(&ok.text).unwrap()["children"][0]["threadId"]
            .as_i64()
            .unwrap();
    let child_delegate_path = paths::thread_delegate(&format!("thread-{child_id}"));
    assert_eq!(
        app.call(
            Call::post(&child_delegate_path)
                .token(&session)
                .json(&json!({
                    "children": [{ "title": "Cycle", "assigneeAgentId": "del-a" }],
                    "suspendParent": false
                })),
        )
        .await
        .status,
        409
    );

    // 200 list delegations.
    assert_eq!(
        app.call(Call::get(&list_path).token(&session)).await.status,
        200
    );

    // 200 cancel delegation cascade.
    assert_eq!(
        app.call(
            Call::post(&cancel_path)
                .token(&session)
                .json(&json!({ "mode": "cascade" }))
        )
        .await
        .status,
        200
    );
}
