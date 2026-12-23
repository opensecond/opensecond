//! `taskStop`: the owner stops a task's runner session from its page; starting a task the owner
//! just answered hands its follow-up answer straight into the dispatched runner brief.

use opensecond_core::task::ask::OptionIn;
use opensecond_core::task::{Owner, Status, TaskId, Who};
use opensecond_db::NewTask;
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::tasks::AskInput;
use serde_json::json;

use crate::common::{Call, TestApp};

async fn runner_app() -> TestApp {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-1001", "turn": "r-1001:1", "cwd": "~", "model": "claude-sonnet-5-5" }),
    );
    app.runners
        .answer("box", "/sessions/r-1001/stop", json!({ "running": false }));
    app.state.runners().heard("box");
    app
}

#[expect(clippy::unwrap_used, reason = "test helper")]
async fn assistant_task(app: &TestApp, title: &str) -> TaskId {
    app.state
        .tasks()
        .create(
            NewTask {
                title: title.to_owned(),
                body: Some(format!("Do {title} end to end.")),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn task_stop_stops_the_task_s_runner_session() {
    let app = runner_app().await;
    let task = assistant_task(&app, "a long job").await;
    app.state.tasks().start_worker(task).await.unwrap();
    assert_eq!(app.runners.requests_to("/sessions").len(), 1);
    assert_eq!(
        app.state.tasks().status_of(task).await.unwrap(),
        Some(Status::Working)
    );

    let session = app.sign_in().await;
    for body in [
        json!({ "taskStop": "x" }),
        json!({ "taskStop": task.get() }),
    ] {
        let answer = app
            .call(Call::post("/api/settings").token(&session).json(&body))
            .await;
        assert_eq!(answer.status, 200, "{}", answer.text);
    }
    assert_eq!(
        app.state.tasks().status_of(task).await.unwrap(),
        Some(Status::Todo)
    );

    let missing = app
        .call(
            Call::post("/api/settings")
                .token(&session)
                .json(&json!({ "taskStop": 999 })),
        )
        .await;
    assert_eq!(missing.status, 400, "no such task: {}", missing.text);
}

#[tokio::test]
async fn starting_a_task_the_owner_just_answered_hands_its_session_the_answer() {
    let app = runner_app().await;
    let task = assistant_task(&app, "the blog redesign").await;
    app.state
        .tasks()
        .ask(
            task,
            AskInput {
                question: "Which accent colour?".to_owned(),
                options: vec![
                    OptionIn::Plain("Saffron".to_owned()),
                    OptionIn::Plain("Lapis".to_owned()),
                ],
                action: Some("Pick the accent".to_owned()),
                ..AskInput::default()
            },
            Who::Worker,
        )
        .await
        .unwrap();
    app.state.tasks().decide(task, "Saffron").await.unwrap();

    app.state.tasks().start_worker(task).await.unwrap();
    let reqs = app.runners.requests_to("/sessions");
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    let body = reqs[0].body.as_ref().unwrap();
    let msg = body["prompt"].as_str().unwrap_or_default();
    assert!(
        msg.contains("The person answered \"Which accent colour?\""),
        "{msg}"
    );
    assert!(
        msg.contains("Do not post directly to chat rooms."),
        "runner brief must forbid direct chat posts: {msg}"
    );
}
