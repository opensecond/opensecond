//! Every run of a task is listed, and only live runs count: a task's page says of each run the
//! account it ran on, whether a process is behind it and which session shows it; a worker's
//! run whose worker no longer runs, and an imported worker's run, don't keep their task
//! running, and the sweep (`--task-plans`) closes them as `lost` at their last known moment.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use jiff::Timestamp;
use opensecond_api::state::State;
use opensecond_api::task_page::{Run, TaskPage};
use opensecond_core::account::AccountUse;
use opensecond_core::task::{Owner, Status, TaskChange, TaskId, Who};
use opensecond_db::{Database, NewTask};
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;

use crate::common::{Call, TestApp};

async fn app(task_plans: bool) -> TestApp {
    TestApp::with_dependencies(AuthMode::Enforce, |dependencies, _| Dependencies {
        task_plans,
        ..dependencies
    })
    .await
}

/// An assistant's task, marked working.
async fn working_task(app: &TestApp, title: &str) -> TaskId {
    let tasks = app.state.tasks();
    let id = tasks
        .create(
            NewTask {
                title: title.to_owned(),
                owner: Some(Owner::Assistant),
                body: Some(format!("Do {title}.")),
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

async fn page(app: &TestApp, task: TaskId) -> TaskPage {
    let session = app.sign_in().await;
    let answer = app
        .call(Call::get(&format!("/api/tasks/{}", task.get())).token(&session))
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    answer.read_as()
}

/// The task's newest run on its page.
async fn newest(app: &TestApp, task: TaskId) -> Run {
    page(app, task).await.runs.unwrap().remove(0)
}

/// The task's live state, as the state lists it.
async fn live_state(app: &TestApp, task: TaskId) -> String {
    let session = app.sign_in().await;
    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    state
        .issues
        .iter()
        .find(|issue| issue.id.get() == task.get())
        .unwrap()
        .live
        .as_ref()
        .unwrap()
        .state
        .as_str()
        .to_owned()
}

/// A time as the contract writes it.
fn wire_time(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// When a run ended, as its page says.
fn ended(run: &Run) -> Option<String> {
    run.ended.as_ref().map(|at| at.as_str().to_owned())
}

/// Runs `statement` on the app's database, as another connection (an import, before).
async fn execute(app: &TestApp, statement: &str) {
    let conn = sea_orm::Database::connect(app.url.as_str()).await.unwrap();
    sea_orm::ConnectionTrait::execute_unprepared(&conn, statement)
        .await
        .unwrap();
    conn.close().await.unwrap();
}

/// A worker run of `task` on the unit `unit`, as an import of another installation's
/// archive leaves one whose end it never had: the run's row, and the archive's copy of it.
async fn imported_run(app: &TestApp, task: TaskId, id: i64, unit: &str, started: Timestamp) {
    let ms = started.as_millisecond();
    let task = task.get();
    execute(
        app,
        &format!(
            "INSERT INTO runs (id, task, machine, thread, kind, asked, requested, started, \
             inferred, applied) VALUES ({id}, {task}, 'worker', '{unit}', 'worker', \
             'Write the example report', {ms}, {ms}, 0, 0)"
        ),
    )
    .await;
    execute(
        app,
        &format!(
            "INSERT INTO import_rows (source, tbl, ordinal, rowid, key, row) VALUES \
             ('example', 'runs', {id}, {id}, '{id}', \
             '{{\"id\":{id},\"thread\":\"{unit}\",\"kind\":\"worker\"}}')"
        ),
    )
    .await;
    execute(
        app,
        "INSERT OR IGNORE INTO import_tables (source, tbl, rows_read, rows_archived, \
         rows_mapped, rows_dropped, scrubbed) VALUES ('example', 'runs', 1, 1, 1, 0, '[]')",
    )
    .await;
}

fn account(machine: &str, id: &str, name: &str) -> AccountUse {
    AccountUse {
        machine: machine.to_owned(),
        id: id.to_owned(),
        name: name.to_owned(),
        provider: opensecond_core::account::PROVIDER_CLAUDE.to_owned(),
        scope: opensecond_core::account::SCOPE_ANY.to_owned(),
        opt_in: false,
        enabled: true,
        logged_in: true,
        rank: None,
        email: None,
        plan: None,
        used5h: None,
        used7d: None,
        resets5h: None,
        resets7d: None,
        limited_until: None,
        limited_why: None,
        checked: None,
        error: None,
    }
}

#[tokio::test]
pub(crate) async fn a_workers_run_is_listed_live_with_its_account_until_its_worker_goes() {
    let app = app(true).await;
    let db = Database::connect(&app.url).await.unwrap();
    db.usage()
        .replace(
            "build",
            &[account("build", "a-1", "Example account")],
            app.clock_now(),
        )
        .await
        .unwrap();
    let id = working_task(&app, "the report").await;
    let other = working_task(&app, "the summary").await;
    let tasks = app.state.tasks();
    tasks
        .worker_started(id, "worker-unit-1", "Write it")
        .await
        .unwrap();
    tasks
        .worker_started(other, "worker-unit-2", "Sum it up")
        .await
        .unwrap();

    let run = newest(&app, id).await;
    assert!(run.live && !run.imported, "{run:?}");
    assert_eq!(run.account.as_deref(), Some("Example account"));
    let worker = format!("w-{}", id.get());
    assert_eq!(
        run.session.as_ref().map(AsRef::as_ref),
        Some(worker.as_str())
    );
    let page = page(&app, id).await;
    let at_work = page.task.live.unwrap().run.unwrap();
    assert!(at_work.worker);
    assert_eq!(
        at_work.session.as_ref().map(AsRef::as_ref),
        Some(worker.as_str())
    );
    assert_eq!(live_state(&app, id).await, "running");

    // Its worker ends with no end heard: the run is not live, and nothing runs the task.
    app.advance_minutes(3);
    tasks
        .note(id, Who::Worker, "Drafted the report", false)
        .await
        .unwrap();
    let last_line = app.clock_now();
    app.task_workers
        .gone
        .lock()
        .unwrap()
        .push("worker-unit-1".to_owned());
    app.advance_minutes(30);
    let run = newest(&app, id).await;
    assert!(!run.live && run.ended.is_none(), "{run:?}");
    assert_eq!(run.account, None, "no worker runs to say which account");
    assert_eq!(live_state(&app, id).await, "stalled");

    // The sweep closes it at its worker's last line, and leaves the live one open.
    assert_eq!(tasks.sweep_runs().await.unwrap(), 1);
    let run = newest(&app, id).await;
    assert_eq!(run.outcome.as_deref(), Some("lost"));
    assert_eq!(ended(&run), Some(wire_time(last_line)));
    assert_eq!(run.answer.as_deref(), Some("Drafted the report"));
    assert!(
        db.tasks().get(id).await.unwrap().unwrap().worker.is_none(),
        "the task no longer names the gone worker"
    );
    assert!(newest(&app, other).await.live);
    assert_eq!(live_state(&app, other).await, "running");
    assert_eq!(tasks.sweep_runs().await.unwrap(), 0, "once");

    // A task done with only closed runs is done, not running.
    tasks
        .update(id, TaskChange::status(Status::Done), Who::Assistant, None)
        .await
        .unwrap();
    assert_eq!(live_state(&app, id).await, "done");
}

#[tokio::test]
pub(crate) async fn an_imported_workers_run_opens_no_transcript_and_shows_its_summary_and_answer() {
    let app = app(true).await;
    let id = working_task(&app, "the report").await;
    let started = app.clock_now();
    imported_run(&app, id, 900, "elsewhere-1", started).await;
    app.advance_minutes(5);
    app.state
        .tasks()
        .note(id, Who::Worker, "Posted the report", false)
        .await
        .unwrap();
    let last_line = app.clock_now();

    // Still open as the import left it, but nothing here runs it.
    let run = newest(&app, id).await;
    assert!(
        run.imported && !run.live && run.session.is_none(),
        "{run:?}"
    );
    assert_eq!(run.asked.as_deref(), Some("Write the example report"));
    assert_eq!(live_state(&app, id).await, "stalled");

    app.advance_minutes(60);
    assert_eq!(app.state.tasks().sweep_runs().await.unwrap(), 1);
    let run = newest(&app, id).await;
    assert_eq!(run.outcome.as_deref(), Some("lost"));
    assert_eq!(run.answer.as_deref(), Some("Posted the report"));
    assert_eq!(ended(&run), Some(wire_time(last_line)));
}

#[tokio::test]
pub(crate) async fn with_the_flag_off_a_gone_workers_run_is_left_open_but_not_shown_running() {
    let app = app(false).await;
    let id = working_task(&app, "the report").await;
    imported_run(&app, id, 901, "elsewhere-2", app.clock_now()).await;
    app.advance_minutes(60);
    assert_eq!(app.state.tasks().sweep_runs().await.unwrap(), 0);
    assert!(newest(&app, id).await.ended.is_none());
    assert_eq!(live_state(&app, id).await, "stalled");
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "single scenario covering stale/live workers, stale/silent/live runners, historical rows, and idempotency"
)]
pub(crate) async fn reconcile_on_startup_closes_stale_runs_and_preserves_live_and_history() {
    use opensecond_core::thread::{CodingThread, ThreadStatus};

    let app = app(true).await;
    let db = Database::connect(&app.url).await.unwrap();
    let t_stale_worker = working_task(&app, "stale worker task").await;
    let t_live_worker = working_task(&app, "live worker task").await;
    let t_stale_thread = working_task(&app, "stale runner task").await;
    let t_silent_thread = working_task(&app, "silent runner task").await;
    let t_live_thread = working_task(&app, "live runner task").await;

    let started = app.clock_now();
    app.state
        .tasks()
        .worker_started(t_stale_worker, "worker-stale", "Old worker")
        .await
        .unwrap();
    app.state
        .tasks()
        .worker_started(t_live_worker, "worker-live", "Active worker")
        .await
        .unwrap();
    app.task_workers
        .gone
        .lock()
        .unwrap()
        .push("worker-stale".to_owned());

    // Thread records: one stopped >10m ago, one running but silent >12h, one active heard 1m ago.
    let mut stopped_rec =
        CodingThread::new("build", "r-stopped", "Stopped", ThreadStatus::Idle, started);
    stopped_rec.updated_at = started;
    db.threads().record(&stopped_rec).await.unwrap();
    let mut silent_rec = CodingThread::new(
        "build",
        "r-silent",
        "Silent",
        ThreadStatus::Running,
        started,
    );
    silent_rec.updated_at = started;
    db.threads().record(&silent_rec).await.unwrap();

    let ms = started.as_millisecond();
    for (id, task, thread, kind, runtime_kind, ended_sql) in [
        (
            5001,
            t_stale_thread.get(),
            "r-stopped",
            "thread",
            "coding_runner",
            "NULL",
        ),
        (
            5002,
            t_silent_thread.get(),
            "r-silent",
            "thread",
            "coding_runner",
            "NULL",
        ),
        (
            5003,
            t_live_thread.get(),
            "r-live",
            "thread",
            "coding_runner",
            "NULL",
        ),
        (
            5004,
            t_stale_thread.get(),
            "r-old",
            "thread",
            "coding_runner",
            &ms.to_string(),
        ),
    ] {
        let outcome_sql = if ended_sql == "NULL" {
            "NULL"
        } else {
            "'done'"
        };
        execute(
            &app,
            &format!(
                "INSERT INTO runs (id, task, machine, thread, kind, runtime_kind, asked, requested, started, ended, outcome, inferred, applied) \
                 VALUES ({id}, {task}, 'build', '{thread}', '{kind}', '{runtime_kind}', 'work', {ms}, {ms}, {ended_sql}, {outcome_sql}, 0, 0)"
            ),
        )
        .await;
    }

    // Advance 13 hours; refresh only the active runner session 1 minute before reconcile.
    app.advance_minutes(13 * 60);
    let now = app.clock_now();
    let mut live_rec = CodingThread::new(
        "build",
        "r-live",
        "Live",
        ThreadStatus::Running,
        now - jiff::SignedDuration::from_mins(1),
    );
    live_rec.updated_at = now - jiff::SignedDuration::from_mins(1);
    db.threads().record(&live_rec).await.unwrap();

    let report =
        opensecond_server::close_stale::reconcile_on_startup(&db, app.state.tasks().workers(), now)
            .await
            .unwrap();
    let closed_ids: Vec<i64> = report.closed.iter().map(|r| r.run.get()).collect();
    assert!(
        closed_ids.contains(&5001) && closed_ids.contains(&5002),
        "expected stale coding_runner runs closed, got {closed_ids:?}"
    );
    assert!(
        !closed_ids.contains(&5003),
        "active coding_runner run must stay open: {closed_ids:?}"
    );
    assert!(
        !closed_ids.contains(&5004),
        "already-closed historical run must stay untouched: {closed_ids:?}"
    );
    assert_eq!(
        closed_ids.len(),
        3,
        "stale worker + 2 stale threads: {closed_ids:?}"
    );
    assert!(
        db.tasks()
            .get(t_stale_worker)
            .await
            .unwrap()
            .unwrap()
            .worker
            .is_none(),
        "stale worker cleared from task"
    );
    assert!(
        newest(&app, t_live_worker).await.ended.is_none(),
        "active guarded_worker run must stay open"
    );
    assert!(
        newest(&app, t_live_thread).await.ended.is_none(),
        "active coding_runner run must stay open"
    );

    // Historical closed run preserved untouched with outcome='done'.
    let history = page(&app, t_stale_thread).await.runs.unwrap();
    let old = history.iter().find(|r| r.id.get() == 5004).unwrap();
    assert_eq!(old.outcome.as_deref(), Some("done"));

    // Idempotent on second call.
    let second =
        opensecond_server::close_stale::reconcile_on_startup(&db, app.state.tasks().workers(), now)
            .await
            .unwrap();
    assert_eq!(second.closed, []);
}
