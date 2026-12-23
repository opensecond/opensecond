//! Running, between turns and stalled (`--task-plans`): a task is running only while a turn of
//! its own runs, and says which session it is; between turns it waits on what its last
//! `STATUS: working` line said; with nothing run for the stall time it is stalled and wakes its
//! room once per stall via level-triggered reconciliation (including un-notified stalls across
//! restarts, with persistent idempotency so repeated ticks/restarts never duplicate wakes); and a
//! session briefed for another task is not started on this one. Every task at work shows under
//! Running, a subtask or one with a blocked plan too. With the flag off, none of it.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use opensecond_api::state::State;
use opensecond_api::task_live::{LiveState, TaskLive};
use opensecond_api::work::WorkState;
use opensecond_core::RoomId;
use opensecond_core::event::Event;
use opensecond_core::task::{Owner, Status, TaskChange, TaskId, Who};
use opensecond_db::{Database, NewTask};
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, text};

/// The build runner's token.
const BUILD: &str = "token-of-build";

async fn app(task_plans: bool) -> TestApp {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |dependencies, _| Dependencies {
        task_plans,
        ..dependencies
    })
    .await;
    app.runners.on(&[("build", "Build box", BUILD)]);
    app
}

/// An assistant's task, marked working.
async fn working_task(app: &TestApp, title: &str) -> TaskId {
    let tasks = app.state.tasks();
    let id = tasks
        .create(
            NewTask {
                title: title.to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id;
    tasks
        .update(
            id,
            TaskChange::status(Status::Working),
            Who::Assistant,
            None,
        )
        .await
        .unwrap();
    id
}

/// Reports a runner event about the session `session` ("The lexer") working on `task`.
async fn report(app: &TestApp, task: TaskId, session: &str, kind: &str, status: &str, turn: Value) {
    let body = json!({
        "machine": "build", "kind": kind, "at": "2026-11-25T10:00:00.000Z",
        "session": { "id": session, "title": "The lexer", "project": "", "status": status,
                     "meta": { "task": task.key() } },
        "turn": turn,
    });
    let answer = app
        .call(
            Call::post("/api/runner/events")
                .header("authorization", &format!("Bearer {BUILD}"))
                .json(&body),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
}

/// A turn `n` of `session` on `task` starts.
async fn turn_starts(app: &TestApp, task: TaskId, session: &str, n: u32) {
    report(
        app,
        task,
        session,
        "turn_started",
        "running",
        json!({ "id": format!("{session}:{n}") }),
    )
    .await;
}

/// Turn `n` of `session` on `task` ends with `last`.
async fn turn_ends(app: &TestApp, task: TaskId, session: &str, n: u32, last: &str) {
    report(
        app,
        task,
        session,
        "turn_finished",
        "idle",
        json!({ "id": format!("{session}:{n}"), "outcome": "completed", "last": last }),
    )
    .await;
}

async fn state(app: &TestApp) -> State {
    let session = app.sign_in().await;
    app.call(Call::get("/api/state").token(&session))
        .await
        .read_as()
}

/// The task's live state, as the state lists it.
async fn live(app: &TestApp, task: TaskId) -> TaskLive {
    state(app)
        .await
        .issues
        .into_iter()
        .find(|issue| issue.id.get() == task.get())
        .unwrap()
        .live
        .unwrap()
}

/// Main's stalled-task events not read yet: the wakes (a stall recorded as told is read).
async fn stalled_events(app: &TestApp) -> Vec<Event> {
    let db = Database::connect(&app.url).await.unwrap();
    db.events()
        .waiting(RoomId::MAIN, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "stalled")
        .collect()
}

/// The texts of Main's stalled-task events about `task`.
async fn woken_for(app: &TestApp, task: TaskId) -> Vec<String> {
    let prefix = format!("stalled:{}:", task.get());
    stalled_events(app)
        .await
        .into_iter()
        .filter(|event| event.key.as_deref().is_some_and(|k| k.starts_with(&prefix)))
        .map(|event| event.text)
        .collect()
}

/// Whether a stalled-task event with `key` was ever stored.
async fn stall_recorded(app: &TestApp, key: &str) -> bool {
    let db = Database::connect(&app.url).await.unwrap();
    db.events().exists(key).await.unwrap()
}

#[tokio::test]
pub(crate) async fn a_task_runs_only_while_its_turn_runs_then_waits_between_turns_then_stalls() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    // The server's first look: nothing has stalled yet.
    assert_eq!(tasks.wake_stalled().await.unwrap(), 0);
    let id = working_task(&app, "the lexer").await;
    let idle = working_task(&app, "the parser").await;

    turn_starts(&app, id, "r-1e8", 1).await;
    let running = live(&app, id).await;
    assert_eq!(running.state, LiveState::Running);
    let run = running.run.unwrap();
    assert_eq!(run.title.as_deref(), Some("The lexer"), "which session");
    assert_eq!(run.machine.as_str(), "build");
    assert_eq!(run.session.as_ref().map(AsRef::as_ref), Some("r-1e8"));
    assert_ne!(
        live(&app, idle).await.state,
        LiveState::Running,
        "only the task whose turn runs"
    );

    app.advance_minutes(5);
    turn_ends(
        &app,
        id,
        "r-1e8",
        1,
        "Pushed the fix and queued it.\nSTATUS: working: waiting for the merge queue",
    )
    .await;
    let ended = app.clock_now();
    let between = live(&app, id).await;
    assert_eq!(between.state, LiveState::Between);
    assert_eq!(between.waiting_on.as_deref(), Some("the merge queue"));
    assert!(between.run.is_none() && !between.blocked && !between.alarm);
    assert_eq!(
        between.since.as_ref().map(|at| at.as_str().to_owned()),
        Some(ended.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()),
        "since the turn's end"
    );
    let row = state(&app)
        .await
        .working
        .into_iter()
        .find(|row| row.task.is_some_and(|task| task.get() == id.get()))
        .unwrap();
    assert_eq!(row.state, WorkState::Between);
    assert_eq!(row.who, "Waiting on the merge queue");

    app.advance_minutes(29);
    tasks.tick().await.unwrap();
    assert_eq!(live(&app, id).await.state, LiveState::Between);
    assert!(woken_for(&app, id).await.is_empty(), "not stalled yet");

    // Thirty minutes with nothing run: stalled, and its assistant is woken once.
    app.advance_minutes(2);
    let stalled = live(&app, id).await;
    assert_eq!(stalled.state, LiveState::Stalled);
    assert_eq!(stalled.waiting_on.as_deref(), Some("the merge queue"));
    assert!(!stalled.alarm);
    tasks.tick().await.unwrap();
    let woken = woken_for(&app, id).await;
    assert_eq!(woken.len(), 1, "{woken:?}");
    let news = &woken[0];
    assert!(
        news.starts_with(
            "Thread \"the lexer\" is stalled: marked working, and nothing has run on it for 31 \
             minutes."
        ),
        "{news}"
    );
    assert!(
        news.contains(
            "Its last turn (session r-1e8 \"The lexer\" on build) ended \"STATUS: working: \
             waiting for the merge queue\"."
        ),
        "{news}"
    );
    tasks.tick().await.unwrap();
    app.advance_minutes(5);
    tasks.tick().await.unwrap();
    assert_eq!(woken_for(&app, id).await.len(), 1, "once per stall");

    // Still nothing a quarter of an hour after the wake: the alarm.
    app.advance_minutes(10);
    assert!(live(&app, id).await.alarm);

    // A new turn clears it, and its own stall wakes the assistant again.
    turn_starts(&app, id, "r-1e8", 2).await;
    let again = live(&app, id).await;
    assert_eq!(again.state, LiveState::Running);
    assert!(!again.alarm && again.waiting_on.is_none());
    turn_ends(&app, id, "r-1e8", 2, "Rebased.\nSTATUS: working: CI").await;
    assert_eq!(live(&app, id).await.waiting_on.as_deref(), Some("CI"));
    app.advance_minutes(31);
    tasks.tick().await.unwrap();
    assert_eq!(
        woken_for(&app, id).await.len(),
        2,
        "a new stall after a new run"
    );

    // A turn that ends done is between turns too while the assistant closes the task, with
    // nothing it waits on; left open, it stalls as any other.
    turn_starts(&app, id, "r-1e8", 3).await;
    turn_ends(&app, id, "r-1e8", 3, "Merged.\nSTATUS: done").await;
    let handing = live(&app, id).await;
    assert_eq!(handing.state, LiveState::Between);
    assert!(handing.waiting_on.is_none() && !handing.alarm);
    app.advance_minutes(30);
    assert_eq!(live(&app, id).await.state, LiveState::Stalled);
}

#[tokio::test]
pub(crate) async fn a_restart_records_old_stalls_as_told_and_wakes_only_for_new_ones() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    let id = working_task(&app, "the lexer").await;
    turn_starts(&app, id, "r-2a", 1).await;
    turn_ends(&app, id, "r-2a", 1, "STATUS: blocked: no key for the store").await;
    let blocked = live(&app, id).await;
    assert_eq!(blocked.state, LiveState::Between);
    assert!(blocked.blocked);
    assert_eq!(blocked.waiting_on.as_deref(), Some("no key for the store"));
    let page = app
        .call(Call::get(&format!("/api/tasks/{}", id.get())).token(&app.sign_in().await))
        .await
        .read_as::<opensecond_api::task_page::TaskPage>();
    let run = page.runs.unwrap().remove(0);

    // The server was down through the stall: its first look wakes the room once, never swallowing
    // un-notified pre-existing stalls, and subsequent ticks/checks emit zero duplicates.
    app.advance_minutes(45);
    assert_eq!(tasks.wake_stalled().await.unwrap(), 1);
    assert_eq!(
        stalled_events(&app).await.len(),
        1,
        "un-notified stall wakes once on startup"
    );
    assert!(
        stall_recorded(&app, &format!("stalled:{}:{}", id.get(), run.id.get())).await,
        "idempotency key recorded in DB"
    );
    tasks.tick().await.unwrap();
    assert_eq!(tasks.wake_stalled().await.unwrap(), 0);
    assert_eq!(
        stalled_events(&app).await.len(),
        1,
        "zero duplicate wakes on repeated ticks"
    );

    // Something runs on it after the start: its new stall wakes the assistant again.
    turn_starts(&app, id, "r-2a", 2).await;
    turn_ends(&app, id, "r-2a", 2, "STATUS: working: the review").await;
    app.advance_minutes(30);
    assert_eq!(tasks.wake_stalled().await.unwrap(), 1);
    assert_eq!(tasks.wake_stalled().await.unwrap(), 0);
    assert_eq!(stalled_events(&app).await.len(), 2);
}

#[tokio::test]
pub(crate) async fn with_the_flag_off_no_task_is_between_turns_or_woken() {
    let app = app(false).await;
    let tasks = app.state.tasks();
    let id = working_task(&app, "the lexer").await;
    tasks
        .worker_started(id, "worker-unit-1", "Write it")
        .await
        .unwrap();
    app.task_workers
        .gone
        .lock()
        .unwrap()
        .push("worker-unit-1".to_owned());
    app.advance_minutes(90);
    tasks.tick().await.unwrap();
    assert_eq!(tasks.wake_stalled().await.unwrap(), 0);
    let stalled = live(&app, id).await;
    assert_eq!(stalled.state, LiveState::Stalled);
    assert!(stalled.waiting_on.is_none() && !stalled.alarm);
    assert!(stalled_events(&app).await.is_empty(), "nobody woken");

    let other = working_task(&app, "the parser").await;
    turn_starts(&app, other, "r-6f", 1).await;
    let running = live(&app, other).await;
    if let Some(run) = running.run {
        assert_eq!(run.title, None, "no session title without plans");
    }
}

#[tokio::test]
pub(crate) async fn a_session_briefed_for_another_task_is_not_started() {
    for plans in [true, false] {
        let app = app(plans).await;
        app.runners.answer(
            "build",
            "/sessions",
            json!({ "id": "r-77", "turn": "r-77:1" }),
        );
        let wrong = app
            .call_tool(
                "thread_start",
                json!({ "task_id": 13, "title": "T-12: the parser",
                        "message": "Make the parser read raw strings.", "cwd": "/work/app" }),
            )
            .await;
        if plans {
            assert_eq!(
                text(&wrong),
                "Not started: The brief is for T-12 but task_id is 13: pass the right task_id, \
                 or name T-13 in the brief."
            );
            assert!(
                app.runners.requests_to("/sessions").is_empty(),
                "nothing sent to the runner"
            );
        } else {
            assert!(
                text(&wrong).starts_with("Session r-77 started"),
                "as before"
            );
        }

        let first_line = app
            .call_tool(
                "thread_start",
                json!({ "task_id": 13, "title": "The parser",
                        "message": "T-12: make the parser read raw strings.", "cwd": "/work/app" }),
            )
            .await;
        assert_eq!(
            text(&first_line).starts_with("Not started: The brief is for T-12"),
            plans,
            "{}",
            text(&first_line)
        );

        let context = app
            .call_tool(
                "thread_start",
                json!({ "task_id": 13, "title": "T-12 follow-up",
                        "message": "For T-13: the lexer, as T-12 left it.", "cwd": "/work/app" }),
            )
            .await;
        assert!(
            text(&context).starts_with("Session r-77 started"),
            "it names its own key: {}",
            text(&context)
        );

        // A subtask's session briefed with its parent's key is the subtask's.
        let parent = working_task(&app, "the session view").await;
        let sub = task_as(
            &app,
            NewTask {
                parent: Some(parent),
                ..assistant_task("the phone half")
            },
            TaskChange::default(),
        )
        .await;
        let subtask = app
            .call_tool(
                "thread_start",
                json!({ "task_id": sub.get(), "title": format!("{} phone", parent.key()),
                        "message": format!("{}: the phone half.", parent.key()),
                        "cwd": "/work/app" }),
            )
            .await;
        assert!(
            text(&subtask).starts_with("Session r-77 started"),
            "{}",
            text(&subtask)
        );
    }
}

/// A task made from `new` and changed by `change` (as the assistant), marked working unless
/// `change` says otherwise.
async fn task_as(app: &TestApp, new: NewTask, change: TaskChange) -> TaskId {
    let tasks = app.state.tasks();
    let id = tasks.create(new, Who::Assistant).await.unwrap().id;
    tasks
        .update(
            id,
            TaskChange {
                status: Some(change.status.unwrap_or(Status::Working)),
                ..change
            },
            Who::Assistant,
            None,
        )
        .await
        .unwrap();
    id
}

/// An assistant's task titled `title`, for [`task_as`].
fn assistant_task(title: &str) -> NewTask {
    NewTask {
        title: title.to_owned(),
        owner: Some(Owner::Assistant),
        ..NewTask::default()
    }
}

#[tokio::test]
pub(crate) async fn after_a_deploy_old_stalls_are_recorded_as_told_and_wake_no_one() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    // An imported server: the assistant's tasks marked working, half with an old turn that
    // ended working, half with no run at all, and the person's own.
    let mut old = Vec::new();
    for n in 0..40 {
        let id = working_task(&app, &format!("old {n}")).await;
        if n % 2 == 0 {
            let session = format!("r-old{n}");
            turn_starts(&app, id, &session, 1).await;
            turn_ends(&app, id, &session, 1, "STATUS: working: the merge queue").await;
        }
        old.push(id);
    }
    let theirs_old = task_as(
        &app,
        NewTask {
            owner: Some(Owner::Person),
            ..assistant_task("their old one")
        },
        TaskChange::default(),
    )
    .await;
    app.advance_minutes(3 * 60);

    // The first look at start-up wakes each un-notified stalled assistant task once, and two hours
    // of subsequent ticks emit zero duplicate wakes.
    tasks.tick().await.unwrap();
    for _ in 0..24 {
        app.advance_minutes(5);
        tasks.tick().await.unwrap();
    }
    assert_eq!(
        stalled_events(&app).await.len(),
        40,
        "each un-notified pre-existing stall wakes once with zero duplicates"
    );
    for (n, id) in old.iter().enumerate() {
        if n % 2 == 1 {
            assert!(
                stall_recorded(&app, &format!("stalled:{}:0", id.get())).await,
                "idempotency key recorded in DB"
            );
        }
        let live = live(&app, *id).await;
        assert_eq!(live.state, LiveState::Stalled);
        assert!(live.alarm, "alarm arms after waking");
    }
    assert!(
        !stall_recorded(&app, &format!("stalled:{}:0", theirs_old.get())).await,
        "the person's own task isn't the assistant's to carry on"
    );
}

#[tokio::test]
pub(crate) async fn only_the_assistants_own_work_wakes_it_on_a_stall() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    tasks.tick().await.unwrap();
    // After the first look: only the assistant's own work, with nothing on it, wakes it.
    let idle = working_task(&app, "nothing ran").await;
    let theirs = task_as(
        &app,
        NewTask {
            owner: Some(Owner::Person),
            ..assistant_task("the person's")
        },
        TaskChange::default(),
    )
    .await;
    let tracked = task_as(
        &app,
        NewTask {
            tracked: true,
            ..assistant_task("tracked")
        },
        TaskChange::default(),
    )
    .await;
    let watched = task_as(
        &app,
        assistant_task("watched"),
        TaskChange {
            runner: Some(Some("watch:1".to_owned())),
            ..TaskChange::default()
        },
    )
    .await;
    let parked = task_as(
        &app,
        NewTask {
            parked_until: Some("2099-01-01".to_owned()),
            ..assistant_task("parked")
        },
        TaskChange::default(),
    )
    .await;
    let asked = task_as(
        &app,
        assistant_task("asked"),
        TaskChange {
            status: Some(Status::Waiting),
            action: Some(Some("Paste the key".to_owned())),
            ..TaskChange::default()
        },
    )
    .await;
    let parent = task_as(
        &app,
        assistant_task("waits on the person"),
        TaskChange {
            status: Some(Status::Waiting),
            action: Some(Some("Approve".to_owned())),
            ..TaskChange::default()
        },
    )
    .await;
    let held = task_as(
        &app,
        NewTask {
            parent: Some(parent),
            ..assistant_task("held")
        },
        TaskChange::default(),
    )
    .await;
    let done = working_task(&app, "done, its turn open").await;
    turn_starts(&app, done, "r-done", 1).await;
    tasks
        .update(done, TaskChange::status(Status::Done), Who::Assistant, None)
        .await
        .unwrap();

    app.advance_minutes(31);
    for _ in 0..6 {
        tasks.tick().await.unwrap();
        app.advance_minutes(5);
    }
    assert_eq!(
        woken_for(&app, idle).await.len(),
        1,
        "stalled any other way"
    );
    // The person's, tracked, watched, parked, asked, its parent's ask, held, done.
    for id in [theirs, tracked, watched, parked, asked, parent, held, done] {
        assert!(woken_for(&app, id).await.is_empty(), "{}", id.key());
    }
    for (what, id) in [("the person's", theirs), ("tracked", tracked)] {
        let live = live(&app, id).await;
        assert_eq!(live.state, LiveState::Stalled, "{what}");
        assert!(!live.alarm, "{what}");
    }
    assert!(live(&app, idle).await.alarm, "woken, and nothing ran");
    assert_eq!(stalled_events(&app).await.len(), 1, "one wake in all");
}

#[tokio::test]
pub(crate) async fn a_stall_told_once_isnt_told_again_on_a_change_or_a_restart() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    tasks.tick().await.unwrap();
    let idle = working_task(&app, "nothing ran").await;
    app.advance_minutes(31);
    tasks.tick().await.unwrap();
    assert_eq!(woken_for(&app, idle).await.len(), 1);

    // A change to the task that runs nothing wakes no one again.
    tasks
        .update(
            idle,
            TaskChange {
                priority: Some(2),
                ..TaskChange::default()
            },
            Who::Person,
            None,
        )
        .await
        .unwrap();
    app.advance_minutes(45);
    tasks.tick().await.unwrap();
    assert_eq!(woken_for(&app, idle).await.len(), 1, "once per stall");

    // A task between turns when the server stops, stalled while it was down.
    let between = working_task(&app, "between at the stop").await;
    turn_starts(&app, between, "r-stop", 1).await;
    turn_ends(&app, between, "r-stop", 1, "STATUS: working: CI").await;
    app.advance_minutes(45);

    // A restart: a new process over the same database.
    let db = Database::connect(&app.url).await.unwrap();
    let restarted = opensecond_server::app::AppState::new(
        &db,
        Dependencies {
            clock: std::sync::Arc::clone(&app.clock) as _,
            task_plans: true,
            ..Dependencies::default()
        },
        AuthMode::Enforce,
    );
    restarted.tasks().tick().await.unwrap();
    app.advance_minutes(5);
    restarted.tasks().tick().await.unwrap();
    assert_eq!(
        woken_for(&app, idle).await.len(),
        1,
        "not again after a restart"
    );
    assert_eq!(
        woken_for(&app, between).await.len(),
        1,
        "an un-notified stall while the server was down wakes once after restart"
    );
    assert_eq!(stalled_events(&app).await.len(), 2);
}

/// The time `at` as the API writes it.
fn api_time(at: jiff::Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// The task's `live.since`, as the API writes it.
async fn since(app: &TestApp, task: TaskId) -> Option<String> {
    live(app, task).await.since.map(|at| at.as_str().to_owned())
}

#[tokio::test]
pub(crate) async fn the_stall_clock_counts_the_assistants_changes_not_the_persons_or_the_servers() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    tasks.tick().await.unwrap();
    let id = working_task(&app, "the lexer").await;
    turn_starts(&app, id, "r-3c", 1).await;
    turn_ends(&app, id, "r-3c", 1, "STATUS: working: CI").await;

    // A note of the assistant's (or its session's) 25 minutes on runs the clock again.
    app.advance_minutes(25);
    let noted = app.clock_now();
    let answer = app
        .call_tool(
            "task_note",
            json!({ "id": id.get(), "text": "CI is still running" }),
        )
        .await;
    assert!(!answer.is_error.unwrap_or(false), "{}", text(&answer));
    app.advance_minutes(20);
    tasks.tick().await.unwrap();
    assert_eq!(live(&app, id).await.state, LiveState::Between);
    assert!(
        woken_for(&app, id).await.is_empty(),
        "45 minutes after the turn"
    );
    app.advance_minutes(11);
    tasks.tick().await.unwrap();
    assert_eq!(live(&app, id).await.state, LiveState::Stalled);
    assert_eq!(
        since(&app, id).await,
        Some(api_time(noted)),
        "since the note"
    );
    assert_eq!(woken_for(&app, id).await.len(), 1);

    // The person's change and the server's bookkeeping don't.
    tasks
        .update(
            id,
            TaskChange {
                priority: Some(2),
                ..TaskChange::default()
            },
            Who::Person,
            None,
        )
        .await
        .unwrap();
    let db = Database::connect(&app.url).await.unwrap();
    db.tasks()
        .note(
            id,
            Who::Assistant,
            opensecond_core::task::session::MADE_FOR_SESSION,
            app.clock_now(),
        )
        .await
        .unwrap();
    assert_eq!(since(&app, id).await, Some(api_time(noted)));

    // A task_update writes no history line, and runs the clock again too; the stall it ends
    // in is the same one, told already.
    app.advance_minutes(5);
    let updated = app.clock_now();
    let answer = app
        .call_tool("task_update", json!({ "id": id.get(), "eta": "after CI" }))
        .await;
    assert!(!answer.is_error.unwrap_or(false), "{}", text(&answer));
    let again = live(&app, id).await;
    assert_eq!(
        again.state,
        LiveState::Between,
        "its last turn said it works on"
    );
    assert!(!again.alarm);
    app.advance_minutes(31);
    tasks.tick().await.unwrap();
    assert_eq!(live(&app, id).await.state, LiveState::Stalled);
    assert_eq!(since(&app, id).await, Some(api_time(updated)));
    assert_eq!(woken_for(&app, id).await.len(), 1, "once per stall");
}

#[tokio::test]
pub(crate) async fn a_stall_after_the_first_look_wakes_however_long_ago_its_clock_started() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    let id = working_task(&app, "the lexer").await;
    turn_starts(&app, id, "r-4d", 1).await;
    turn_ends(&app, id, "r-4d", 1, "STATUS: working: the review").await;
    app.advance_minutes(120);
    let back = app
        .clock_now()
        .checked_add(jiff::SignedDuration::from_mins(60))
        .unwrap();
    tasks
        .update(
            id,
            TaskChange {
                parked_until: Some(Some(back.to_string())),
                ..TaskChange::default()
            },
            Who::Person,
            None,
        )
        .await
        .unwrap();
    // The first look: parked (and out of the list), nothing to record.
    tasks.tick().await.unwrap();
    assert!(!stall_recorded(&app, &format!("stalled:{}:", id.get())).await);
    app.advance_minutes(61);
    tasks.tick().await.unwrap();
    assert_eq!(live(&app, id).await.state, LiveState::Stalled);
    assert_eq!(woken_for(&app, id).await.len(), 1, "back from its park");
    assert!(!live(&app, id).await.alarm, "just woken");
    app.advance_minutes(15);
    assert!(live(&app, id).await.alarm, "woken a quarter of an hour ago");
}

#[tokio::test]
pub(crate) async fn a_parent_whose_subtask_works_is_between_turns_not_stalled() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    tasks.tick().await.unwrap();
    let parent = working_task(&app, "the session view").await;
    let sub = task_as(
        &app,
        NewTask {
            parent: Some(parent),
            ..assistant_task("the phone half")
        },
        TaskChange::default(),
    )
    .await;
    app.advance_minutes(40);
    turn_starts(&app, sub, "r-5e", 1).await;
    let held = live(&app, parent).await;
    assert_eq!(held.state, LiveState::Between, "its subtask runs");
    let named = format!("{} \"the phone half\"", sub.key());
    assert_eq!(held.waiting_on.as_deref(), Some(named.as_str()));
    tasks.tick().await.unwrap();
    assert_eq!(woken_for(&app, parent).await, Vec::<String>::new());

    app.advance_minutes(10);
    turn_ends(&app, sub, "r-5e", 1, "STATUS: working: CI").await;
    app.advance_minutes(20);
    tasks.tick().await.unwrap();
    assert_eq!(live(&app, sub).await.state, LiveState::Between);
    assert_eq!(
        live(&app, parent).await.state,
        LiveState::Between,
        "its subtask is between turns"
    );
    assert_eq!(woken_for(&app, parent).await, Vec::<String>::new());

    // Its subtask stalls: each wakes the assistant for its own stall.
    app.advance_minutes(11);
    tasks.tick().await.unwrap();
    assert_eq!(live(&app, parent).await.state, LiveState::Stalled);
    assert_eq!(woken_for(&app, sub).await.len(), 1);
    assert_eq!(woken_for(&app, parent).await.len(), 1);
}

/// The tasks `/api/tasks/query` keeps for `filter`, as `(title, section)`, and its total.
async fn query(app: &TestApp, filter: Value) -> (Vec<(String, String)>, u32) {
    let session = app.sign_in().await;
    let answer: opensecond_api::task_filter::TaskQueryAnswer = app
        .call(
            Call::post("/api/tasks/query")
                .token(&session)
                .json(&json!({ "filter": filter })),
        )
        .await
        .read_as();
    let tasks = answer
        .tasks
        .into_iter()
        .map(|t| {
            let section = t
                .section
                .map_or_else(String::new, |s| s.as_str().to_owned());
            (t.title, section)
        })
        .collect();
    (tasks, answer.total)
}

/// Three tasks at work and a parent waiting on one of them: a parent whose own session is over
/// with a subtask at work (`busy`) and one not started, a task whose plan is blocked while a
/// turn of its runs (`merging`), and one still marked to do with a session at work on it.
/// `(parent, busy, merging)`.
async fn work_going_on(app: &TestApp) -> (TaskId, TaskId, TaskId) {
    let tasks = app.state.tasks();
    tasks.tick().await.unwrap();
    // A parent whose own session is over, with one subtask at work and one not started.
    let parent = working_task(app, "the relay").await;
    let busy = task_as(
        app,
        NewTask {
            parent: Some(parent),
            ..assistant_task("the sealed sessions")
        },
        TaskChange::default(),
    )
    .await;
    task_as(
        app,
        NewTask {
            parent: Some(parent),
            ..assistant_task("the docs")
        },
        TaskChange::status(Status::Todo),
    )
    .await;
    // A task whose plan is blocked while a turn of its runs.
    let merging = working_task(app, "the merge queue").await;
    tasks
        .set_plan(
            merging,
            vec![opensecond_core::task::plan::NewStep {
                title: "Merge the train".to_owned(),
                state: Some(opensecond_core::task::plan::StepState::Blocked),
                note: Some("held: the owner is fixing a test".to_owned()),
                link: None,
                steps: Vec::new(),
            }],
            None,
            Who::Assistant,
        )
        .await
        .unwrap();
    // A task still marked to do, a session already at work on it.
    let todo = task_as(
        app,
        assistant_task("the installer"),
        TaskChange::status(Status::Todo),
    )
    .await;
    app.advance_minutes(40);
    turn_starts(app, busy, "s-a1", 1).await;
    turn_starts(app, merging, "s-b2", 1).await;
    turn_starts(app, todo, "s-c3", 1).await;
    (parent, busy, merging)
}

#[tokio::test]
pub(crate) async fn everything_at_work_shows_under_running_subtasks_and_blocked_plans_too() {
    let app = app(true).await;
    let (parent, busy, merging) = work_going_on(&app).await;

    let (running, total) = query(
        &app,
        json!({ "facets": [{ "facet": "state", "values": ["running"] }] }),
    )
    .await;
    let mut titles: Vec<&str> = running.iter().map(|(title, _)| title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(
        titles,
        ["the installer", "the merge queue", "the sealed sessions"],
        "every task at work, the subtask too"
    );
    assert_eq!(total, 3);
    assert!(running.iter().all(|(_, section)| section == "running"));

    // Its parent waits on it: it is not running itself, and it is listed once.
    let parent_live = live(&app, parent).await;
    assert_eq!(parent_live.state, LiveState::Between);
    let named = format!("{} \"the sealed sessions\"", busy.key());
    assert_eq!(parent_live.waiting_on.as_deref(), Some(named.as_str()));
    let (all, _) = query(&app, json!({})).await;
    let shown: Vec<(&str, &str)> = all
        .iter()
        .map(|(title, section)| (title.as_str(), section.as_str()))
        .collect();
    assert!(
        shown.contains(&("the relay", "waiting_others")),
        "{shown:?}"
    );
    assert!(
        shown.contains(&("the sealed sessions", "running")),
        "{shown:?}"
    );
    assert!(
        !shown.iter().any(|(title, _)| *title == "the docs"),
        "a subtask not at work stays under its parent: {shown:?}"
    );

    // The blocked plan still counts as stuck.
    let (stuck, _) = query(
        &app,
        json!({ "facets": [{ "facet": "fresh", "values": ["stuck"] }] }),
    )
    .await;
    assert!(
        stuck.iter().any(|(title, _)| title == "the merge queue"),
        "{stuck:?}"
    );

    // Its turn over, the blocked plan is what it shows again.
    turn_ends(
        &app,
        merging,
        "s-b2",
        1,
        "STATUS: blocked: the owner fixes a test",
    )
    .await;
    let (blocked, _) = query(
        &app,
        json!({ "facets": [{ "facet": "state", "values": ["blocked"] }] }),
    )
    .await;
    assert_eq!(
        blocked,
        [("the merge queue".to_owned(), "blocked".to_owned())]
    );
}

/// Turn `n` of the followed session `session` on `task` ends with `last`, the session
/// `completed`, as a runner says it.
async fn session_completes(app: &TestApp, task: TaskId, session: &str, n: u32, last: &str) {
    report(
        app,
        task,
        session,
        "turn_finished",
        "completed",
        json!({ "id": format!("{session}:{n}"), "outcome": "completed", "last": last }),
    )
    .await;
}

/// `room`'s `thread` events not read yet.
async fn thread_events(app: &TestApp, room: RoomId) -> Vec<Event> {
    let db = Database::connect(&app.url).await.unwrap();
    db.events()
        .waiting(room, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "thread")
        .collect()
}

#[tokio::test]
pub(crate) async fn a_followed_sessions_end_wakes_main_and_its_task_hands_off_between_turns() {
    let app = app(true).await;
    app.state
        .routines()
        .unwrap()
        .set(Some(&[]), None)
        .await
        .unwrap();
    app.assistant.answers(&[], None);
    let id = working_task(&app, "the lexer").await;
    app.state
        .threads()
        .follow("build", "r-e1", "the lexer fix")
        .await
        .unwrap();
    turn_starts(&app, id, "r-e1", 1).await;
    assert!(
        thread_events(&app, RoomId::MAIN).await.is_empty(),
        "still running"
    );

    session_completes(&app, id, "r-e1", 1, "Merged it.\nSTATUS: done").await;
    let events = thread_events(&app, RoomId::MAIN).await;
    assert_eq!(events.len(), 1, "{events:?}");
    let text = &events[0].text;
    assert!(
        text.starts_with(
            "The thread \"The lexer\" on build you followed (the lexer fix) is completed."
        ),
        "{text}"
    );
    assert!(
        text.contains(&format!("It works on {} \"the lexer\".", id.key())),
        "{text}"
    );
    assert!(text.contains("Its status line: STATUS: done"), "{text}");
    assert!(text.contains("Its last answer: Merged it."), "{text}");

    // The same look again (a runner sending an event twice): told once.
    session_completes(&app, id, "r-e1", 1, "Merged it.\nSTATUS: done").await;
    assert_eq!(thread_events(&app, RoomId::MAIN).await.len(), 1, "once");

    // Finished, not working on: between turns while the assistant wakes to close it.
    let handing = live(&app, id).await;
    assert_eq!(handing.state, LiveState::Between);
    assert!(handing.waiting_on.is_none() && !handing.alarm);
    app.advance_minutes(29);
    assert_eq!(live(&app, id).await.state, LiveState::Between);

    app.state.wake().tick().await.unwrap();
    app.settle().await;
    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 1);
    assert!(
        turns[0]
            .prompt
            .starts_with("Event: - [thread] The thread \"The lexer\" on build you followed"),
        "{}",
        turns[0].prompt
    );
    assert!(thread_events(&app, RoomId::MAIN).await.is_empty(), "read");

    app.advance_minutes(1);
    assert_eq!(
        live(&app, id).await.state,
        LiveState::Stalled,
        "left open past the stall time"
    );
}

#[tokio::test]
pub(crate) async fn a_followed_sessions_end_wakes_its_tasks_project_room() {
    let app = app(true).await;
    let db = Database::connect(&app.url).await.unwrap();
    let project = db
        .projects()
        .set(
            None,
            opensecond_core::task::board::ProjectChange {
                name: Some("Compiler".to_owned()),
                ..Default::default()
            },
            jiff::Timestamp::now(),
        )
        .await
        .unwrap();
    let room = db
        .rooms()
        .create("Compiler", jiff::Timestamp::now())
        .await
        .unwrap()
        .id;
    assert!(db.rooms().set_project(room, Some(project)).await.unwrap());
    let id = task_as(
        &app,
        NewTask {
            pid: Some(project),
            ..assistant_task("the parser")
        },
        TaskChange::default(),
    )
    .await;
    app.state
        .threads()
        .follow("build", "r-p1", "the parser")
        .await
        .unwrap();
    turn_starts(&app, id, "r-p1", 1).await;
    session_completes(&app, id, "r-p1", 1, "Parsed.\nSTATUS: done").await;
    let events = thread_events(&app, room).await;
    assert_eq!(events.len(), 1, "its project's room");
    assert!(events[0].text.contains(&id.key()), "{}", events[0].text);
    assert!(
        thread_events(&app, RoomId::MAIN).await.is_empty(),
        "not Main"
    );

    // A task with a project that has no room of its own: Main.
    let other = db
        .projects()
        .set(
            None,
            opensecond_core::task::board::ProjectChange {
                name: Some("Linker".to_owned()),
                ..Default::default()
            },
            jiff::Timestamp::now(),
        )
        .await
        .unwrap();
    let elsewhere = task_as(
        &app,
        NewTask {
            pid: Some(other),
            ..assistant_task("the linker")
        },
        TaskChange::default(),
    )
    .await;
    app.state
        .threads()
        .follow("build", "r-p2", "the linker")
        .await
        .unwrap();
    turn_starts(&app, elsewhere, "r-p2", 1).await;
    session_completes(&app, elsewhere, "r-p2", 1, "Linked.").await;
    let main = thread_events(&app, RoomId::MAIN).await;
    assert_eq!(main.len(), 1);
    assert!(main[0].text.contains(&elsewhere.key()), "{}", main[0].text);
}

#[tokio::test]
pub(crate) async fn a_session_no_one_follows_wakes_no_room_when_it_ends() {
    let app = app(true).await;
    let id = working_task(&app, "the lexer").await;
    turn_starts(&app, id, "r-n1", 1).await;
    session_completes(&app, id, "r-n1", 1, "STATUS: done").await;
    assert_eq!(thread_events(&app, RoomId::MAIN).await, Vec::new());
}

#[tokio::test]
pub(crate) async fn a_tracked_task_a_session_ran_wakes_its_assistant_when_left_open() {
    let app = app(true).await;
    let tasks = app.state.tasks();
    tasks.tick().await.unwrap();
    let tracked = || NewTask {
        tracked: true,
        ..assistant_task("tracked")
    };
    // Done elsewhere, nothing run here: quiet.
    let elsewhere = task_as(&app, tracked(), TaskChange::default()).await;
    // Run by a runner session whose end was missed (nobody followed it), then left open.
    let ran = task_as(&app, tracked(), TaskChange::default()).await;
    turn_starts(&app, ran, "r-t1", 1).await;
    turn_ends(&app, ran, "r-t1", 1, "Shipped.\nSTATUS: done").await;

    app.advance_minutes(10);
    tasks.tick().await.unwrap();
    assert_eq!(
        live(&app, ran).await.state,
        LiveState::Between,
        "handing off"
    );
    assert!(woken_for(&app, ran).await.is_empty(), "not yet");

    app.advance_minutes(21);
    for _ in 0..3 {
        tasks.tick().await.unwrap();
        app.advance_minutes(5);
    }
    let woken = woken_for(&app, ran).await;
    assert_eq!(woken.len(), 1, "the safety net, once");
    assert!(woken[0].contains("ended \"STATUS: done\""), "{}", woken[0]);
    assert!(
        woken_for(&app, elsewhere).await.is_empty(),
        "work done elsewhere"
    );
    let quiet = live(&app, elsewhere).await;
    assert_eq!(quiet.state, LiveState::Stalled);
    assert!(!quiet.alarm);
}

#[tokio::test]
pub(crate) async fn a_task_whose_plan_is_all_done_waits_between_turns_then_stalls() {
    let app = app(true).await;
    let id = working_task(&app, "the lexer").await;
    app.call_tool(
        "plan_set",
        json!({ "task": id.get(), "steps": [
            { "title": "Read it", "state": "done" },
            { "title": "Fix it", "state": "done" },
        ] }),
    )
    .await;
    let finished = live(&app, id).await;
    assert_eq!(
        finished.state,
        LiveState::Between,
        "its close is on the way"
    );
    app.advance_minutes(31);
    assert_eq!(live(&app, id).await.state, LiveState::Stalled);

    let open = working_task(&app, "the parser").await;
    app.call_tool(
        "plan_set",
        json!({ "task": open.get(), "steps": [
            { "title": "Read it", "state": "done" },
            { "title": "Fix it" },
        ] }),
    )
    .await;
    assert_eq!(
        live(&app, open).await.state,
        LiveState::Stalled,
        "a plan with steps to go is stalled as before"
    );
}

#[tokio::test]
pub(crate) async fn startup_wake_stalled_wakes_project_room_once_and_never_duplicates_across_restarts()
 {
    let app = app(true).await;
    let db = Database::connect(&app.url).await.unwrap();
    let project = db
        .projects()
        .set(
            None,
            opensecond_core::task::board::ProjectChange {
                name: Some("Bayt".to_owned()),
                ..Default::default()
            },
            jiff::Timestamp::now(),
        )
        .await
        .unwrap();
    let project_room = db
        .rooms()
        .create("Bayt", jiff::Timestamp::now())
        .await
        .unwrap()
        .id;
    assert!(
        db.rooms()
            .set_project(project_room, Some(project))
            .await
            .unwrap()
    );

    let id = task_as(
        &app,
        NewTask {
            pid: Some(project),
            body: Some("Finish durable reconciliation.".to_owned()),
            ..assistant_task("durable reconciler")
        },
        TaskChange::default(),
    )
    .await;
    turn_starts(&app, id, "r-proj1", 1).await;
    turn_ends(&app, id, "r-proj1", 1, "STATUS: working: waiting on review").await;

    // Advance past the stall SLA without running wake_stalled on the pre-crash instance.
    app.advance_minutes(45);

    // First startup process after restart: un-notified stall MUST wake the project room.
    let restarted = opensecond_server::app::AppState::new(
        &db,
        Dependencies {
            clock: std::sync::Arc::clone(&app.clock) as _,
            task_plans: true,
            ..Dependencies::default()
        },
        AuthMode::Enforce,
    );
    assert_eq!(restarted.tasks().wake_stalled().await.unwrap(), 1);

    let room_stalls: Vec<Event> = db
        .events()
        .waiting(project_room, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "stalled")
        .collect();
    assert_eq!(room_stalls.len(), 1, "{room_stalls:?}");
    assert!(
        room_stalls[0]
            .text
            .contains("Thread \"durable reconciler\" is stalled"),
        "{}",
        room_stalls[0].text
    );
    assert!(
        stalled_events(&app).await.is_empty(),
        "project task wakes its project room, not Main"
    );

    // Repeated ticks and a second restart at the same state emit zero duplicates.
    assert_eq!(restarted.tasks().wake_stalled().await.unwrap(), 0);
    let restarted_again = opensecond_server::app::AppState::new(
        &db,
        Dependencies {
            clock: std::sync::Arc::clone(&app.clock) as _,
            task_plans: true,
            ..Dependencies::default()
        },
        AuthMode::Enforce,
    );
    assert_eq!(restarted_again.tasks().wake_stalled().await.unwrap(), 0);
    let room_stalls_after: Vec<Event> = db
        .events()
        .waiting(project_room, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "stalled")
        .collect();
    assert_eq!(room_stalls_after.len(), 1);
}

#[tokio::test]
pub(crate) async fn missing_handler_stalls_surface_for_working_and_approved_todo_tasks_without_brief()
 {
    let app = app(true).await;
    let tasks = app.state.tasks();

    // Case A: assistant task marked Working with body: None and no runs/units.
    let working_no_brief = working_task(&app, "orphaned working task").await;
    assert_eq!(tasks.wake_stalled().await.unwrap(), 1);
    let wakes = woken_for(&app, working_no_brief).await;
    assert_eq!(wakes.len(), 1, "{wakes:?}");
    assert!(
        wakes[0].contains("missing handler"),
        "expected MissingHandler wake: {}",
        wakes[0]
    );
    assert_eq!(
        tasks.wake_stalled().await.unwrap(),
        0,
        "idempotent second tick"
    );

    // Case B: assistant task in Todo after owner approval with body: None (missing-handler pattern),
    // alongside a plain un-requested Todo backlog task with body: None.
    let approved_todo = tasks
        .create(
            assistant_task("approved todo without brief"),
            Who::Assistant,
        )
        .await
        .unwrap()
        .id;
    tasks
        .ask(
            approved_todo,
            opensecond_server::services::tasks::AskInput {
                question: "Approve deploying without a brief?".to_owned(),
                options: vec![
                    opensecond_core::task::ask::OptionIn::Plain("Yes".to_owned()),
                    opensecond_core::task::ask::OptionIn::Plain("No".to_owned()),
                ],
                ..Default::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    tasks.decide(approved_todo, "Yes").await.unwrap();
    let db = Database::connect(&app.url).await.unwrap();
    let approved_task = db.tasks().get(approved_todo).await.unwrap().unwrap();
    assert_eq!(approved_task.status, Status::Todo);
    assert!(approved_task.next.is_some());
    assert!(approved_task.body.is_none());

    let plain_todo = tasks
        .create(assistant_task("plain backlog todo"), Who::Assistant)
        .await
        .unwrap()
        .id;

    assert_eq!(tasks.wake_stalled().await.unwrap(), 1);
    let todo_wakes = woken_for(&app, approved_todo).await;
    assert_eq!(todo_wakes.len(), 1, "{todo_wakes:?}");
    assert!(
        todo_wakes[0].contains("missing handler") && todo_wakes[0].contains("marked todo"),
        "expected MissingHandler wake for approved Todo: {}",
        todo_wakes[0]
    );
    assert!(
        woken_for(&app, plain_todo).await.is_empty(),
        "un-requested backlog Todo must stay quiet"
    );
    assert_eq!(
        tasks.wake_stalled().await.unwrap(),
        0,
        "idempotent across repeated ticks"
    );
}
