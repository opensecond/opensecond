//! End-to-end thread steering and stop checks over the unified runner dispatcher.

use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_api::task_message::MessageTo;
use opensecond_api::task_thread::{BranchTaskReply, ThreadSteerReply};
use opensecond_api::tasks::TaskStatus;
use opensecond_core::task::{TaskId, Who};
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::support::{create_room, send_room_turn, wait_until};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end steer, talk, and interrupt test over runner session"
)]
async fn steer_and_talk_route_to_runner_session_and_interrupt_clears_live_without_ask() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-steer1", "turn": "r-steer1:1", "cwd": "~", "model": "claude-sonnet-5-5" }),
    );
    app.runners.answer(
        "box",
        "/sessions/r-steer1/stop",
        json!({ "running": false }),
    );
    app.runners.answer(
        "box",
        "/sessions/r-steer1/send",
        json!({ "id": "r-steer1", "turn": "r-steer1:2" }),
    );
    app.state.runners().heard("box");

    let session = app.sign_in().await;
    let api_room = create_room(&app, "API").await;
    let anchor = send_room_turn(&app, &session, api_room.id, "Check auth timeout").await;

    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor.id))
                .token(&session)
                .json(&json!({ "title": "Fix timeout", "start": true })),
        )
        .await
        .read_as();
    let task = TaskId::new(branched.task.get());

    wait_until("runner session opened", || async {
        !app.runners.requests_to("/sessions").is_empty()
    })
    .await;

    // Steer routes to the runner session (never spawning a second worker).
    let steer: ThreadSteerReply = app
        .call(
            Call::post(&paths::room_steer(branched.room))
                .token(&session)
                .json(&json!({ "text": "Also check retry backoff" })),
        )
        .await
        .read_as();
    assert!(steer.ok);
    assert!(matches!(steer.to, MessageTo::Worker | MessageTo::Session));

    // Legacy POST /api/talk on a thread room routes cleanly into the thread.
    let talk_res = app
        .call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "room": branched.room.get(), "text": "Add timeout metric" })),
        )
        .await;
    assert_eq!(talk_res.status, 200, "{}", talk_res.text);

    // Stop button (POST /api/settings { interrupt: true, room }) clears live cleanly.
    let stop_res = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "interrupt": true, "room": branched.room.get() })),
        )
        .await;
    assert_eq!(stop_res.status, 200, "{}", stop_res.text);

    let state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(
        state
            .chat
            .iter()
            .any(|m| m.mine && m.text.contains("Also check retry backoff"))
    );
    assert!(
        state
            .chat
            .iter()
            .any(|m| m.mine && m.text.contains("Add timeout metric"))
    );

    // Completing task mirrors masked summary into thread cleanly.
    let secret = format!("ghp_{}", "a".repeat(36));
    app.state
        .tasks()
        .done(task, &format!("Done; rotated {secret}"), Who::Person)
        .await
        .unwrap();
    let done_state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    let issue = done_state
        .issues
        .iter()
        .find(|i| i.id.get() == task.get())
        .unwrap();
    assert_eq!(issue.status, TaskStatus::Done);
    assert!(done_state.chat.iter().all(|m| !m.text.contains(&secret)));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end verification of Stop queue preservation, Send now interrupt delivery, anchorMessage, brief suppression, and question close"
)]
async fn plain_stop_preserves_queued_messages_and_send_now_delivers_without_losing_them() {
    use opensecond_api::canonical_threads::{
        SendNowThreadReply, SendThreadMessageReply, ThreadDetail,
    };
    use opensecond_api::chat::{DecisionCardState, MessageBlock};
    use opensecond_core::message::Author;
    use opensecond_server::services::runner_api::by;

    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-cafe01", "turn": "r-cafe01:1", "cwd": "~", "model": "claude-sonnet-5-5" }),
    );
    app.runners.answer(
        "box",
        "/sessions/r-cafe01/send",
        json!({ "id": "r-cafe01", "turn": "r-cafe01:2", "queued": true }),
    );
    app.runners.answer(
        "box",
        "/sessions/r-cafe01/interrupt",
        json!({ "running": true }),
    );
    app.runners.answer(
        "box",
        "/sessions/r-cafe01/stop",
        json!({ "running": false }),
    );
    app.state.runners().heard("box");

    let session = app.sign_in().await;
    let channel = create_room(&app, "product-launch").await;
    let original_text =
        "Search on the store is broken again. People type winter boots and get nothing.";
    let anchor = send_room_turn(&app, &session, channel.id, original_text).await;

    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor.id))
                .token(&session)
                .json(&json!({ "title": "Pick a search vendor", "start": true })),
        )
        .await
        .read_as();
    let tid = branched.room.get();

    let task_id = TaskId::new(branched.task.get());
    wait_until("runner session opened", || async {
        !app.runners.requests_to("/sessions").is_empty()
    })
    .await;
    wait_until("runner session linked to task", || async {
        app.state
            .tasks()
            .linked_sessions(task_id)
            .await
            .is_ok_and(|ids| ids.iter().any(|id| id == "r-cafe01"))
            && app
                .state
                .runners()
                .session("r-cafe01")
                .await
                .ok()
                .flatten()
                .is_some()
    })
    .await;

    // Runner launch must be tagged `by: "runner"` so the internal brief is never mirrored into chat.
    let session_req = app.runners.requests_to("/sessions").pop().unwrap();
    assert_eq!(session_req.body.as_ref().unwrap()["by"], json!(by::RUNNER));

    // Even if a runner event posts an internal brief without `by: "runner"`, mirror ignores it.
    let brief_event = app
        .call(
            Call::post("/api/runner/events")
                .header("authorization", "Bearer tok-box")
                .json(&json!({
                    "machine": "box",
                    "kind": "turn_started",
                    "at": "2026-12-26T12:00:00Z",
                    "session": { "id": "r-cafe01", "title": "Pick a search vendor", "status": "running" },
                    "turn": {
                        "id": "r-cafe01:1",
                        "by": by::ASSISTANT,
                        "prompt": "# T-1: Pick a search vendor\n\nUpdate this task's state and plan only through the MCP task/plan tools. Do not post directly to chat rooms."
                    }
                })),
        )
        .await;
    assert_eq!(brief_event.status, 200, "{}", brief_event.text);

    // Emit an open runner question card to verify typed answers close it.
    let q_event = app
        .call(
            Call::post("/api/runner/events")
                .header("authorization", "Bearer tok-box")
                .json(&json!({
                    "machine": "box",
                    "kind": "question",
                    "id": "q-card-1",
                    "at": "2026-12-26T12:00:05Z",
                    "session": { "id": "r-cafe01", "title": "Pick a search vendor", "status": "waiting" },
                    "turn": { "id": "r-cafe01:1" },
                    "questions": [{
                        "header": "Vendor",
                        "question": "Which vendor should we use?",
                        "options": [{ "label": "Typesense" }, { "label": "Algolia" }]
                    }]
                })),
        )
        .await;
    assert_eq!(q_event.status, 200, "{}", q_event.text);

    // Queue a user message while the runner turn is busy.
    let sent_res = app
        .call(
            Call::post(&format!("/api/threads/{tid}/messages"))
                .token(&session)
                .json(&json!({ "text": "Can it handle typos too?" })),
        )
        .await;
    assert_eq!(sent_res.status, 200, "{}", sent_res.text);
    let sent: SendThreadMessageReply = sent_res.read_as();
    assert!(sent.queued, "message should be queued behind running turn");
    let queued_msg_id = sent.message_id.expect("queued message id");

    // Verify detail carries anchorMessage (full text), no internal brief, queued: true, and closed question card.
    let detail_before: ThreadDetail = app
        .call(Call::get(&format!("/api/threads/{tid}")).token(&session))
        .await
        .read_as();
    assert_eq!(
        detail_before
            .anchor_message
            .as_ref()
            .map(|a| a.text.as_str()),
        Some(original_text)
    );
    assert!(
        detail_before
            .messages
            .iter()
            .all(|m| !m.text.contains("MCP task/plan tools"))
    );
    assert!(
        detail_before
            .messages
            .iter()
            .any(|m| m.id == queued_msg_id && m.queued)
    );
    let closed_card = detail_before
        .messages
        .iter()
        .flat_map(|m| &m.blocks)
        .find_map(|b| match b {
            MessageBlock::Decision(card) => Some(card),
            _ => None,
        })
        .expect("mirrored decision card");
    assert_eq!(closed_card.state, Some(DecisionCardState::Answered));

    // Plain Stop MUST preserve the queued user message (never drop it).
    let stop_res = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "interrupt": true, "room": tid })),
        )
        .await;
    assert_eq!(stop_res.status, 200, "{}", stop_res.text);
    let after_stop: ThreadDetail = app
        .call(Call::get(&format!("/api/threads/{tid}")).token(&session))
        .await
        .read_as();
    assert!(
        after_stop
            .messages
            .iter()
            .any(|m| m.id == queued_msg_id && m.mine && m.queued),
        "plain Stop must keep queued message marked unread/queued"
    );

    // Send now re-delivers the held message (and does NOT post a Stopped message).
    app.runners.answer(
        "box",
        "/sessions/r-cafe01/send",
        json!({ "id": "r-cafe01", "turn": "r-cafe01:3", "queued": true }),
    );
    let send_now_res = app
        .call(
            Call::post(&paths::thread_send_now(tid))
                .token(&session)
                .json(&json!({ "messageId": queued_msg_id.get() })),
        )
        .await;
    assert_eq!(send_now_res.status, 200, "{}", send_now_res.text);
    let send_now: SendNowThreadReply = send_now_res.read_as();
    assert!(send_now.ok);
    assert!(send_now.interrupted);
    assert!(send_now.delivered);
    assert_eq!(
        app.runners
            .requests_to("/sessions/r-cafe01/interrupt")
            .len(),
        1,
        "Send now must hit /interrupt, preserving waiting turns"
    );

    // Calling Send now again on an already-delivered message is an idempotent no-op.
    let noop: SendNowThreadReply = app
        .call(
            Call::post(&paths::thread_send_now(tid))
                .token(&session)
                .json(&json!({ "messageId": queued_msg_id.get() })),
        )
        .await
        .read_as();
    assert!(!noop.delivered);
    assert!(!noop.interrupted);

    // Runner finishing the interrupted turn must NOT mirror "Stopped" into chat.
    let interrupted_end = app
        .call(
            Call::post("/api/runner/events")
                .header("authorization", "Bearer tok-box")
                .json(&json!({
                    "machine": "box",
                    "kind": "turn_finished",
                    "at": "2026-12-26T12:00:10Z",
                    "session": { "id": "r-cafe01", "title": "Pick a search vendor", "status": "running" },
                    "turn": { "id": "r-cafe01:1", "outcome": "interrupted", "last": "Stopped" }
                })),
        )
        .await;
    assert_eq!(interrupted_end.status, 200);

    // sendNow: true on POST /api/threads/{id}/messages interrupts and delivers immediately.
    let before_interrupts = app
        .runners
        .requests_to("/sessions/r-cafe01/interrupt")
        .len();
    let direct_now: SendThreadMessageReply = app
        .call(
            Call::post(&format!("/api/threads/{tid}/messages"))
                .token(&session)
                .json(&json!({ "text": "Keep it under $250", "sendNow": true })),
        )
        .await
        .read_as();
    assert!(direct_now.ok);
    assert!(!direct_now.queued);
    assert_eq!(
        app.runners
            .requests_to("/sessions/r-cafe01/interrupt")
            .len(),
        before_interrupts + 1
    );

    let final_detail: ThreadDetail = app
        .call(Call::get(&format!("/api/threads/{tid}")).token(&session))
        .await
        .read_as();
    assert!(
        final_detail
            .messages
            .iter()
            .filter(|m| m.author_agent_id.is_some() || (!m.mine && !m.event))
            .all(|m| m.text.trim() != "Stopped"),
        "interrupted turn must not emit a Stopped assistant bubble"
    );
    let stored = app
        .state
        .messages()
        .page(
            opensecond_core::RoomId::new(tid),
            opensecond_core::message::HistoryQuery::default(),
        )
        .await
        .unwrap();
    assert!(
        stored
            .iter()
            .filter(|m| m.author == Author::Assistant)
            .all(|m| !m.text.contains("MCP task/plan tools"))
    );

    // Clear queued flag on turn_started and verify sync_changes records Message update + queued: false.
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let seq_before = db.sync_changes().head_seq().await.unwrap();
    app.runners.answer(
        "box",
        "/sessions/r-cafe01/send",
        json!({ "id": "r-cafe01", "turn": "r-cafe01:10", "queued": true }),
    );
    let q1_res: SendThreadMessageReply = app
        .call(
            Call::post(&format!("/api/threads/{tid}/messages"))
                .token(&session)
                .json(&json!({ "text": "Queued first (Q1)" })),
        )
        .await
        .read_as();
    assert!(q1_res.queued);
    let q1_id = q1_res.message_id.expect("Q1 message id");

    // Sending Q2 with sendNow: true delivers Q1 first, leaving Q2 accurately queued: true.
    app.runners.answer(
        "box",
        "/sessions/r-cafe01/send",
        json!({ "id": "r-cafe01", "turn": "r-cafe01:11", "queued": true }),
    );
    let q2_res: SendThreadMessageReply = app
        .call(
            Call::post(&format!("/api/threads/{tid}/messages"))
                .token(&session)
                .json(&json!({ "text": "Queued second (Q2)", "sendNow": true })),
        )
        .await
        .read_as();
    assert!(
        q2_res.queued,
        "Q2 must stay queued when Q1 was the message popped by send_now"
    );
    let q2_id = q2_res.message_id.expect("Q2 message id");

    let after_q2: ThreadDetail = app
        .call(Call::get(&format!("/api/threads/{tid}")).token(&session))
        .await
        .read_as();
    assert!(
        after_q2.messages.iter().any(|m| m.id == q1_id && !m.queued),
        "Q1 should be cleared after send_now delivered it"
    );
    assert!(
        after_q2.messages.iter().any(|m| m.id == q2_id && m.queued),
        "Q2 should still be marked queued"
    );

    // Runner turn_started for Q2 clears Q2 and records a SyncEntityKind::Message upsert.
    let started = app
        .call(
            Call::post("/api/runner/events")
                .header("authorization", "Bearer tok-box")
                .json(&json!({
                    "machine": "box",
                    "kind": "turn_started",
                    "at": "2026-12-26T12:00:20Z",
                    "session": { "id": "r-cafe01", "title": "Pick a search vendor", "status": "running" },
                    "turn": { "id": "r-cafe01:11", "prompt": "Queued second (Q2)", "by": "runner" }
                })),
        )
        .await;
    assert_eq!(started.status, 200, "{}", started.text);

    let after_start: ThreadDetail = app
        .call(Call::get(&format!("/api/threads/{tid}")).token(&session))
        .await
        .read_as();
    assert!(
        after_start
            .messages
            .iter()
            .any(|m| m.id == q2_id && !m.queued),
        "turn_started must clear queued on Q2"
    );
    let changes = db.sync_changes().query_since(seq_before, 50).await.unwrap();
    for id in [q1_id, q2_id] {
        assert!(
            changes.iter().any(|c| {
                c.entity_kind == opensecond_core::sync::SyncEntityKind::Message
                    && c.entity_id == id.get().to_string()
            }),
            "sync_changes must record Message upsert for cleared queued msg {id}"
        );
    }

    // Plain Stop on a non-working standalone linked runner session calls /stop (halt(sid, true)).
    let task_id = db
        .rooms()
        .get(opensecond_core::RoomId::new(tid))
        .await
        .unwrap()
        .unwrap()
        .task
        .expect("task id");
    db.tasks()
        .update(
            task_id,
            opensecond_core::task::TaskChange {
                status: Some(opensecond_core::task::Status::Todo),
                ..Default::default()
            },
            Who::Person,
            None,
            jiff::Timestamp::from_second(1_770_000_050).unwrap(),
        )
        .await
        .unwrap();
    app.runners.answer(
        "box",
        "/sessions/r-cafe01/send",
        json!({ "id": "r-cafe01", "turn": "r-cafe01:12", "queued": true }),
    );
    let _q3: SendThreadMessageReply = app
        .call(
            Call::post(&format!("/api/threads/{tid}/messages"))
                .token(&session)
                .json(&json!({ "text": "Wait until stopped" })),
        )
        .await
        .read_as();
    let stops_before = app.runners.requests_to("/sessions/r-cafe01/stop").len();
    let stop_standalone = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "interrupt": true, "room": tid })),
        )
        .await;
    assert_eq!(stop_standalone.status, 200, "{}", stop_standalone.text);
    assert_eq!(
        app.runners.requests_to("/sessions/r-cafe01/stop").len(),
        stops_before + 1,
        "plain Stop with !had_worker_running must call /stop (halt(sid, true))"
    );
    let held_key: opensecond_db::SettingKey<Vec<serde_json::Value>> =
        opensecond_db::SettingKey::named(format!("threadQueued:{tid}"));
    let held = db
        .settings()
        .get(&held_key)
        .await
        .unwrap()
        .unwrap_or_default();
    assert!(
        held.iter()
            .any(|e| e.get("heldAfterStop").and_then(serde_json::Value::as_bool) == Some(true)),
        "queued entry must remain heldAfterStop"
    );

    // Security check: resolve_anchor_message rejects cross-room message ids.
    let other_room = create_room(&app, "Other").await;
    let foreign_msg = db
        .messages()
        .append(
            opensecond_core::message::NewMessage {
                room: other_room.id,
                author: Author::User,
                text: "secret from other room".to_owned(),
                reply_to: None,
            },
            jiff::Timestamp::from_second(1_770_000_061).unwrap(),
        )
        .await
        .unwrap();
    let resolved_foreign = app
        .state
        .task_threads()
        .resolve_anchor_message(foreign_msg.id, opensecond_core::RoomId::new(1), "Main")
        .await
        .unwrap();
    assert!(
        resolved_foreign.is_none(),
        "resolve_anchor_message must reject messages belonging to a different room"
    );
}

#[tokio::test]
async fn send_now_preserves_queued_entries_when_worker_resume_fails() {
    use opensecond_api::canonical_threads::{
        SendNowThreadReply, SendThreadMessageReply, ThreadDetail,
    };

    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let room = create_room(&app, "Ops").await;
    let anchor = send_room_turn(&app, &session, room.id, "Check backup job").await;
    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor.id))
                .token(&session)
                .json(&json!({ "title": "Check backup job", "start": false })),
        )
        .await
        .read_as();
    let tid = branched.room.get();
    let task_id = TaskId::new(branched.task.get());

    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    db.tasks()
        .update(
            task_id,
            opensecond_core::task::TaskChange {
                status: Some(opensecond_core::task::Status::Working),
                owner: Some(opensecond_core::task::Owner::Assistant),
                body: Some(Some("Verify backups".to_owned())),
                ..Default::default()
            },
            Who::Person,
            None,
            jiff::Timestamp::from_second(1_770_000_100).unwrap(),
        )
        .await
        .unwrap();
    db.tasks()
        .set_worker(task_id, Some("worker-1".to_owned()), None)
        .await
        .unwrap();

    let queued_reply: SendThreadMessageReply = app
        .call(
            Call::post(&format!("/api/threads/{tid}/messages"))
                .token(&session)
                .json(&json!({ "text": "Also verify retention" })),
        )
        .await
        .read_as();
    assert!(queued_reply.ok);
    assert!(
        queued_reply.queued,
        "message sent to Working task without runner session must queue"
    );
    let queued_msg_id = queued_reply.message_id.expect("queued message id");

    let send_now_res = app
        .call(
            Call::post(&paths::thread_send_now(tid))
                .token(&session)
                .json(&json!({ "messageId": queued_msg_id.get() })),
        )
        .await;
    assert_eq!(send_now_res.status, 200, "{}", send_now_res.text);
    let send_now: SendNowThreadReply = send_now_res.read_as();
    assert!(send_now.ok);
    assert!(
        !send_now.delivered,
        "send_now must report delivered: false when worker resume fails"
    );

    let held_key: opensecond_db::SettingKey<Vec<serde_json::Value>> =
        opensecond_db::SettingKey::named(format!("threadQueued:{tid}"));
    let held = db
        .settings()
        .get(&held_key)
        .await
        .unwrap()
        .unwrap_or_default();
    assert!(
        held.iter()
            .any(|e| e.get("messageId").and_then(serde_json::Value::as_i64)
                == Some(queued_msg_id.get())),
        "threadQueued must remain intact when worker resume fails"
    );

    let detail: ThreadDetail = app
        .call(Call::get(&format!("/api/threads/{tid}")).token(&session))
        .await
        .read_as();
    assert!(
        detail
            .messages
            .iter()
            .any(|m| m.id == queued_msg_id && m.queued),
        "GET /api/threads must still mark message queued after failed worker resume"
    );
}
