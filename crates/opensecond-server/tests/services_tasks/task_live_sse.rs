//! Integration test verifying `event: task_live` frames over `GET /api/live` across worker start,
//! live activity step, plan update, and worker stop.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::expect_used,
    reason = "SSE stream test helpers unwrap frames and panic immediately on timeout or missing event"
)]

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use http_body_util::BodyExt as _;
use opensecond_api::settings::SettingsReply;
use opensecond_api::task_live::{LiveState, TASK_LIVE_EVENT, TaskLiveEvent};
use opensecond_api::tasks::TaskStatus;
use opensecond_core::task::plan::{NewStep, StepState};
use opensecond_core::task::{TaskId, Who};
use opensecond_server::app::{Dependencies, WorkerSetup};
use opensecond_server::config::AuthMode;
use opensecond_server::services::workers::WorkerRuntime;
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, init, is_user, step};
use crate::worker_common::{until_ended, worker_config};

struct Events {
    body: Body,
    buffer: String,
}

impl Events {
    async fn next_named(&mut self) -> (Option<String>, String) {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let mut event_name = None;
                let mut data = Vec::new();
                for line in block.lines() {
                    if let Some(name) = line.strip_prefix("event: ") {
                        event_name = Some(name.to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data.push(d);
                    }
                }
                if data.is_empty() {
                    continue;
                }
                return (event_name, data.join("\n"));
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), self.body.frame())
                .await
                .expect("an event within 5 s")
                .expect("the stream is open")
                .expect("a frame");
            if let Ok(chunk) = frame.into_data() {
                self.buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    }
}

async fn open(app: &TestApp, call: Call) -> Events {
    let response = app.send(call.request()).await;
    assert_eq!(response.status(), 200);
    Events {
        body: response.into_body(),
        buffer: String::new(),
    }
}

async fn next_task_live(events: &mut Events, task_id: i64) -> TaskLiveEvent {
    for _ in 0..32 {
        let (name, data) = events.next_named().await;
        if name.as_deref() != Some(TASK_LIVE_EVENT) {
            continue;
        }
        let parsed: TaskLiveEvent = serde_json::from_str(&data).expect("valid TaskLiveEvent json");
        if parsed.task_id.get() == task_id {
            return parsed;
        }
    }
    panic!("did not receive {TASK_LIVE_EVENT} event for task {task_id}");
}

async fn wait_task_live(
    events: &mut Events,
    task_id: i64,
    label: &str,
    pred: impl Fn(&TaskLiveEvent) -> bool,
) -> TaskLiveEvent {
    for _ in 0..8 {
        let ev = next_task_live(events, task_id).await;
        if pred(&ev) {
            return ev;
        }
    }
    panic!("did not observe {label} event for task {task_id}");
}

#[tokio::test]
async fn live_stream_emits_task_live_events_for_worker_start_activity_plan_and_stop() {
    let cli = FakeCli::new(|_, line| {
        if is_user(line) {
            vec![init("s-live"), step("Inspecting files", "Bash")]
        } else {
            Vec::new()
        }
    });
    let spawner = Arc::clone(&cli);
    let app = TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        task_plans: true,
        worker_setup: WorkerSetup {
            runtime: Some(WorkerRuntime {
                spawner,
                config: worker_config(),
            }),
            ..WorkerSetup::default()
        },
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let mut events = open(&app, Call::get("/api/live").token(&session)).await;
    let _ = events.next_named().await;

    let reply: SettingsReply = app
        .call(Call::post("/api/settings").token(&session).json(&json!({
            "taskCreate": "Stream live task",
            "owner": "assistant",
            "body": "Inspect repository state.",
        })))
        .await
        .read_as();
    let created = reply
        .state
        .issues
        .iter()
        .find(|i| i.title == "Stream live task")
        .unwrap();

    wait_task_live(&mut events, created.id.get(), "running with doing", |ev| {
        ev.state == LiveState::Running
            && ev.status == TaskStatus::Working
            && ev.doing.as_deref().is_some_and(|d| !d.is_empty())
    })
    .await;

    let task_id = TaskId::new(created.id.get());
    app.state
        .tasks()
        .set_plan(
            task_id,
            vec![NewStep {
                title: "Verify live stream".to_owned(),
                state: Some(StepState::Doing),
                ..NewStep::default()
            }],
            None,
            Who::Worker,
        )
        .await
        .unwrap();

    wait_task_live(&mut events, created.id.get(), "active plan_step", |ev| {
        ev.plan_step.as_deref() == Some("Verify live stream")
    })
    .await;

    let stopped = app
        .call(
            Call::post("/api/settings")
                .token(&session)
                .json(&json!({ "taskStop": created.id })),
        )
        .await;
    assert_eq!(stopped.status, 200, "{}", stopped.text);
    until_ended(&app, task_id).await;

    wait_task_live(&mut events, created.id.get(), "stopped non-running", |ev| {
        ev.state != LiveState::Running && ev.status == TaskStatus::Todo
    })
    .await;
}

#[expect(
    clippy::too_many_lines,
    reason = "end-to-end thread_start SSE, /api/state, and post-turn idle check in one scenario"
)]
#[tokio::test]
async fn thread_start_on_no_body_task_emits_live_sse_shows_running_and_clears_no_brief_after_run() {
    use opensecond_api::execution::ExecutionState;
    use opensecond_api::state::State;
    use opensecond_api::task_live::IdleCode;
    use opensecond_core::task::Owner;
    use opensecond_db::NewTask;
    use opensecond_server::services::runner_api::by;

    const RUNNER_TOKEN: &str = "tok-runner-live";
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        task_plans: true,
        workers: Arc::new(opensecond_server::services::tasks::NoWorkers),
        ..deps
    })
    .await;
    app.runners.on(&[("build", "Build box", RUNNER_TOKEN)]);
    app.runners.answer(
        "build",
        "/sessions",
        json!({ "id": "r-start1", "turn": "r-start1:1", "cwd": "/work/repo", "model": "model-a" }),
    );
    let session = app.sign_in().await;
    let mut events = open(&app, Call::get("/api/live").token(&session)).await;
    let _ = events.next_named().await;

    let task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "No body coding task".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();

    let before: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let before_issue = before
        .issues
        .iter()
        .find(|i| i.id.get() == task.id.get())
        .unwrap();
    assert_eq!(before_issue.status, TaskStatus::Todo);
    assert_eq!(
        before_issue
            .live
            .as_ref()
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::NoBrief)
    );

    let started = app
        .call_tool(
            "thread_start",
            json!({
                "task_id": task.id.get(),
                "title": "Start without brief",
                "message": "Implement the requested fix.",
                "cwd": "/work/repo",
            }),
        )
        .await;
    assert!(
        crate::common::text(&started).starts_with("Session r-start1 started"),
        "{}",
        crate::common::text(&started)
    );

    wait_task_live(
        &mut events,
        task.id.get(),
        "running after thread_start",
        |ev| {
            ev.status == TaskStatus::Working && ev.state == LiveState::Running && ev.idle.is_none()
        },
    )
    .await;

    // Immediately after thread_start (before any /api/runner/events callback arrives):
    let live_state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let live_issue = live_state
        .issues
        .iter()
        .find(|i| i.id.get() == task.id.get())
        .unwrap();
    assert_eq!(live_issue.status, TaskStatus::Working);
    let live = live_issue.live.as_ref().unwrap();
    assert_eq!(live.state, LiveState::Running);
    assert!(live.run.is_some());
    assert!(live.idle.is_none());
    assert!(
        live_state
            .sessions
            .iter()
            .any(|s| s.id.as_ref() == "r-start1")
    );
    assert!(
        live_state.executions.iter().any(
            |e| e.id == format!("task:{}", task.id.get()) && e.state == ExecutionState::Running
        )
    );

    // Complete the runner turn and confirm no misleading todo / no_brief idle state returns.
    let finished = app
        .call(
            Call::post("/api/runner/events")
                .header("authorization", &format!("Bearer {RUNNER_TOKEN}"))
                .json(&json!({
                    "machine": "build",
                    "kind": "turn_finished",
                    "at": "2026-12-09T10:05:00.000Z",
                    "session": { "id": "r-start1", "title": "Start without brief", "project": "", "status": "completed", "meta": { "task": task.id.key() } },
                    "turn": { "id": "r-start1:1", "n": 1, "by": by::ASSISTANT, "outcome": "completed", "last": "Done.\nSTATUS: done" },
                })),
        )
        .await;
    assert_eq!(finished.status, 200, "{}", finished.text);

    wait_task_live(
        &mut events,
        task.id.get(),
        "non-running after turn_finished",
        |ev| ev.state != LiveState::Running,
    )
    .await;

    let after: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let after_issue = after
        .issues
        .iter()
        .find(|i| i.id.get() == task.id.get())
        .unwrap();
    assert_ne!(after_issue.status, TaskStatus::Todo);
    assert_ne!(
        after_issue
            .live
            .as_ref()
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::NoBrief)
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "checks active watch, detached unit, and expired watch projections together"
)]
#[tokio::test]
async fn active_watch_and_unit_runners_project_as_running_in_state_and_expired_watch_stays_quiet() {
    use opensecond_api::execution::ExecutionState;
    use opensecond_api::state::State;
    use opensecond_api::wake::Watch;
    use opensecond_core::RoomId;
    use opensecond_core::task::{Owner, Status, TaskChange};
    use opensecond_db::{Database, NewTask, SettingKey};
    use opensecond_server::services::wake::NewWatch;

    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        task_plans: true,
        workers: Arc::new(opensecond_server::services::tasks::NoWorkers),
        ..deps
    })
    .await;
    let session = app.sign_in().await;

    let active_watch_id = app
        .state
        .wake()
        .add_watch(
            NewWatch {
                title: "CI checks".to_owned(),
                thread: None,
                what: "Wait for CI checks to pass".to_owned(),
                every_minutes: 5.0,
                hours: 2.0,
                note: "running integration tests".to_owned(),
            },
            RoomId::MAIN,
        )
        .await
        .unwrap();

    // Insert an expired watch directly into settings.
    let db = Database::connect(&app.url).await.unwrap();
    let watches_key: SettingKey<Vec<Watch>> = SettingKey::new("watches");
    let mut watches = db.settings().get(&watches_key).await.unwrap().unwrap();
    let expired_watch_id = active_watch_id + 1;
    watches.push(Watch {
        id: expired_watch_id,
        title: Some("Old watch".to_owned()),
        thread: None,
        what: "Already expired".to_owned(),
        every: 5.0,
        until: "2000-01-01T00:00:00Z".into(),
        next_at: "2000-01-01T00:00:00Z".into(),
        note: "expired".to_owned(),
        note_at: None,
        fails: 0,
        room: None,
        check_at: None,
    });
    db.settings().set(&watches_key, &watches).await.unwrap();

    let make_working = async |title: &str, runner: &str| {
        let task = app
            .state
            .tasks()
            .create(
                NewTask {
                    title: title.to_owned(),
                    owner: Some(Owner::Assistant),
                    ..NewTask::default()
                },
                Who::Assistant,
            )
            .await
            .unwrap();
        app.state
            .tasks()
            .update(
                task.id,
                TaskChange {
                    status: Some(Status::Working),
                    runner: Some(Some(runner.to_owned())),
                    ..TaskChange::default()
                },
                Who::Assistant,
                None,
            )
            .await
            .unwrap();
        task.id
    };

    let active_task = make_working("Watched task", &format!("watch:{active_watch_id}")).await;
    let expired_task =
        make_working("Expired watch task", &format!("watch:{expired_watch_id}")).await;
    let unit_task = make_working("Detached unit task", "unit:deploy-job").await;

    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();

    let issue_of = |id: TaskId| {
        state
            .issues
            .iter()
            .find(|i| i.id.get() == id.get())
            .unwrap()
    };

    let active_live = issue_of(active_task).live.as_ref().unwrap();
    assert!(active_live.watch.is_some());
    assert!(
        active_live
            .doing
            .as_deref()
            .is_some_and(|d| d.starts_with("Watching:") && d.contains("CI checks"))
    );
    assert!(active_live.idle.is_none());
    let active_exec = state
        .executions
        .iter()
        .find(|e| e.id == format!("task:{}", active_task.get()))
        .expect("active watch execution");
    assert_eq!(active_exec.state, ExecutionState::Running);
    assert_eq!(active_exec.step, active_live.doing);

    let unit_live = issue_of(unit_task).live.as_ref().unwrap();
    assert_eq!(unit_live.doing.as_deref(), Some("Unit: deploy-job"));
    assert!(unit_live.idle.is_none());
    let unit_exec = state
        .executions
        .iter()
        .find(|e| e.id == format!("task:{}", unit_task.get()))
        .expect("active unit execution");
    assert_eq!(unit_exec.state, ExecutionState::Running);
    assert_eq!(unit_exec.step.as_deref(), Some("Unit: deploy-job"));

    let expired_live = issue_of(expired_task).live.as_ref().unwrap();
    assert!(expired_live.watch.is_none());
    assert!(
        !state
            .executions
            .iter()
            .any(|e| e.id == format!("task:{}", expired_task.get())
                && e.state == ExecutionState::Running)
    );
}
