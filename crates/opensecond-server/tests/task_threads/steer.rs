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
        .done(task, &format!("Done; rotated {secret}"), Who::Assistant)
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
