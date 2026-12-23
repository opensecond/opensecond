//! Immediate assistant task kickoff, concurrency queueing, idle/failure diagnostics, and
//! `taskStart` / `taskSet` integration tests over unified `RunnerTaskDispatcher`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use opensecond_api::paths;
use opensecond_api::settings::SettingsReply;
use opensecond_api::state::State;
use opensecond_api::task_live::{IdleCode, LiveState};
use opensecond_api::tasks::{NewTaskReply, TaskStatus};
use opensecond_core::session::Session;
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::tasks::NoWorkers;
use serde_json::{Value, json};

use crate::common::{Answer, Call, TestApp};

async fn runner_app(max_working: Option<usize>) -> TestApp {
    let app = TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        workers: None,
        max_working,
        ..deps
    })
    .await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    let seq = AtomicUsize::new(1);
    app.runners.answer(
        "box",
        "/sessions",
        json!({
            "id": format!("r-kick{}", seq.fetch_add(1, Ordering::SeqCst)),
            "turn": "r-kick1:1",
            "cwd": "~",
            "model": "claude-sonnet-5-5"
        }),
    );
    app.runners
        .answer("box", "/sessions/r-kick1/stop", json!({ "running": false }));
    app.state.runners().heard("box");
    app
}

async fn post_settings(app: &TestApp, session: &Session, body: Value) -> Answer {
    app.call(Call::post(paths::SETTINGS).token(session).json(&body))
        .await
}

#[tokio::test]
async fn task_create_kicks_off_assistant_tasks_immediately_and_diagnoses_missing_brief_and_owner_tasks()
 {
    let app = runner_app(None).await;
    let session = app.sign_in().await;

    let reply: SettingsReply = post_settings(
        &app,
        &session,
        json!({
            "taskCreate": "Audit billing logic",
            "owner": "assistant",
            "body": "Check invoice totals and edge cases.",
        }),
    )
    .await
    .read_as();
    let created = reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Audit billing logic")
        .expect("created assistant task");
    assert_eq!(created.status, TaskStatus::Working);
    let live = created.live.as_ref().expect("live status");
    assert_eq!(live.state, LiveState::Running);
    assert!(live.idle.is_none());
    assert_eq!(app.runners.requests_to("/sessions").len(), 1);

    let no_brief_reply: SettingsReply = post_settings(
        &app,
        &session,
        json!({
            "taskCreate": "Draft announcement",
            "owner": "assistant",
        }),
    )
    .await
    .read_as();
    let no_brief = no_brief_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Draft announcement")
        .expect("no-brief assistant task");
    assert_eq!(no_brief.status, TaskStatus::Todo);
    let no_brief_live = no_brief.live.as_ref().expect("no-brief live status");
    assert_eq!(no_brief_live.state, LiveState::Todo);
    assert_eq!(
        no_brief_live.idle.as_ref().map(|idle| &idle.code),
        Some(&IdleCode::NoBrief)
    );

    let owner_reply: SettingsReply = post_settings(
        &app,
        &session,
        json!({
            "taskCreate": "Buy coffee filters",
            "owner": "owner",
            "body": "Paper #4 filters.",
        }),
    )
    .await
    .read_as();
    let mine = owner_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Buy coffee filters")
        .expect("owner task");
    assert_eq!(mine.status, TaskStatus::Todo);
    assert_eq!(mine.live.as_ref().and_then(|l| l.idle.as_ref()), None);

    let default_reply: SettingsReply =
        post_settings(&app, &session, json!({ "taskCreate": "Call plumber" }))
            .await
            .read_as();
    let default_task = default_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Call plumber")
        .expect("default owner task");
    assert_eq!(default_task.owner, "owner");
    assert_eq!(app.runners.requests_to("/sessions").len(), 1);

    let stop = post_settings(&app, &session, json!({ "taskStop": created.id })).await;
    assert_eq!(stop.status, 200, "{}", stop.text);
}

#[tokio::test]
async fn task_create_queues_gracefully_behind_max_working_slots_and_task_start_respects_capacity() {
    let app = runner_app(Some(1)).await;
    let session = app.sign_in().await;

    let first_reply: SettingsReply = post_settings(
        &app,
        &session,
        json!({ "taskCreate": "First capped job", "owner": "assistant", "body": "Work slot one." }),
    )
    .await
    .read_as();
    let first = first_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "First capped job")
        .unwrap();
    assert_eq!(first.status, TaskStatus::Working);
    assert_eq!(first.live.as_ref().unwrap().state, LiveState::Running);

    let second_reply: SettingsReply = post_settings(
        &app,
        &session,
        json!({ "taskCreate": "Second capped job", "owner": "assistant", "body": "Wait for a free slot." }),
    )
    .await
    .read_as();
    let second = second_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Second capped job")
        .unwrap();
    assert_eq!(second.status, TaskStatus::Todo);
    assert_eq!(second.live.as_ref().unwrap().state, LiveState::Todo);
    assert_eq!(
        second
            .live
            .as_ref()
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::SlotsBusy)
    );

    let refused = post_settings(&app, &session, json!({ "taskStart": second.id })).await;
    assert_eq!(refused.status, 400, "{}", refused.text);
    assert!(
        refused.text.contains("Queued behind 1/1"),
        "{}",
        refused.text
    );
}

#[tokio::test]
async fn task_create_reports_no_agent_and_placement_failed_without_dropping_task() {
    let no_agent_app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: Some(Arc::new(NoWorkers)),
        ..deps
    })
    .await;
    let session = no_agent_app.sign_in().await;
    let no_agent_reply: SettingsReply = post_settings(
        &no_agent_app,
        &session,
        json!({
            "taskCreate": "Run without runtime",
            "owner": "assistant",
            "body": "Analyze diagnostics.",
        }),
    )
    .await
    .read_as();
    let created = no_agent_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Run without runtime")
        .unwrap();
    assert_eq!(created.status, TaskStatus::Todo);
    assert_eq!(
        created
            .live
            .as_ref()
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::NoAgent)
    );
    let start_refused =
        post_settings(&no_agent_app, &session, json!({ "taskStart": created.id })).await;
    assert_eq!(start_refused.status, 400);

    // Unified dispatcher with zero online runners fails fast with PlacementFailed (never ReadyToStart).
    let no_runner_app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    let session = no_runner_app.sign_in().await;
    let failed_reply: SettingsReply = post_settings(
        &no_runner_app,
        &session,
        json!({
            "taskCreate": "Run with no runners",
            "owner": "assistant",
            "body": "Draft summary.",
        }),
    )
    .await
    .read_as();
    let task = failed_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Run with no runners")
        .unwrap();
    assert_eq!(task.status, TaskStatus::Todo);
    assert_eq!(
        task.live
            .as_ref()
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::PlacementFailed)
    );
    assert_eq!(failed_reply.state.needs.as_ref().map(|n| n.tasks), Some(1));
}

#[tokio::test]
async fn task_set_adding_brief_or_switching_to_assistant_kicks_off_runner_and_task_start_validates()
{
    let app = runner_app(None).await;
    let session = app.sign_in().await;

    let blank_reply: SettingsReply = post_settings(
        &app,
        &session,
        json!({
            "taskCreate": "Needs brief first",
            "owner": "assistant",
        }),
    )
    .await
    .read_as();
    let blank = blank_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Needs brief first")
        .unwrap();
    let refused_blank = post_settings(&app, &session, json!({ "taskStart": blank.id })).await;
    assert_eq!(refused_blank.status, 400);

    let added_brief: SettingsReply = post_settings(
        &app,
        &session,
        json!({ "taskSet": { "id": blank.id, "body": "Start writing tests." } }),
    )
    .await
    .read_as();
    let started_from_brief = added_brief
        .state
        .issues
        .iter()
        .find(|i| i.id == blank.id)
        .unwrap();
    assert_eq!(started_from_brief.status, TaskStatus::Working);
    assert_eq!(app.runners.requests_to("/sessions").len(), 1);

    let mine_reply: SettingsReply = post_settings(
        &app,
        &session,
        json!({
            "taskCreate": "Switch owner to assistant",
            "owner": "owner",
            "body": "Run cleanup job.",
        }),
    )
    .await
    .read_as();
    let mine = mine_reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Switch owner to assistant")
        .unwrap();
    let refused_owner = post_settings(&app, &session, json!({ "taskStart": mine.id })).await;
    assert_eq!(refused_owner.status, 400);

    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-kick2", "turn": "r-kick2:1", "cwd": "~", "model": "claude-sonnet-5-5" }),
    );
    let handed_off: SettingsReply = post_settings(
        &app,
        &session,
        json!({ "taskSet": { "id": mine.id, "owner": "assistant" } }),
    )
    .await
    .read_as();
    let started_from_owner = handed_off
        .state
        .issues
        .iter()
        .find(|i| i.id == mine.id)
        .unwrap();
    assert_eq!(started_from_owner.status, TaskStatus::Working);
    assert_eq!(app.runners.requests_to("/sessions").len(), 2);
}

#[tokio::test]
async fn program_post_tasks_kicks_off_runner_immediately_when_ready_and_diagnoses_when_absent() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        program_key: Some("program-key-for-tests".to_owned()),
        ..deps
    })
    .await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-prog1", "turn": "r-prog1:1", "cwd": "~", "model": "claude-sonnet-5-5" }),
    );
    app.state.runners().heard("box");

    let reply: NewTaskReply = app
        .call(
            Call::post("/api/tasks")
                .header("authorization", "Bearer program-key-for-tests")
                .json(&json!({ "title": "Program job", "body": "Process webhook batch" })),
        )
        .await
        .read_as();
    assert!(reply.ok);
    assert_eq!(app.runners.requests_to("/sessions").len(), 1);

    let session = app.sign_in().await;
    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let issue = state.issues.iter().find(|i| i.id == reply.id).unwrap();
    assert_eq!(issue.status, TaskStatus::Working);
    assert_eq!(issue.live.as_ref().unwrap().state, LiveState::Running);

    let idle_app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        program_key: Some("program-key-for-tests".to_owned()),
        workers: Some(Arc::new(NoWorkers)),
        ..deps
    })
    .await;
    let idle_reply: NewTaskReply = idle_app
        .call(
            Call::post("/api/tasks")
                .header("authorization", "Bearer program-key-for-tests")
                .json(&json!({ "title": "Program job queued", "body": "Process later" })),
        )
        .await
        .read_as();
    assert!(idle_reply.ok);
    let idle_session = idle_app.sign_in().await;
    let idle_state: State = idle_app
        .call(Call::get("/api/state").token(&idle_session))
        .await
        .read_as();
    let idle_issue = idle_state
        .issues
        .iter()
        .find(|i| i.id == idle_reply.id)
        .unwrap();
    assert_eq!(idle_issue.status, TaskStatus::Todo);
    assert_eq!(
        idle_issue
            .live
            .as_ref()
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::NoAgent)
    );
}
