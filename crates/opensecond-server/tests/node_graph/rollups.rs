use opensecond_api::chat::{ChatMessage, ChatPage};
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::node::{LinkKind, RollupTrigger};
use opensecond_api::paths;
use opensecond_core::RoomId;
use opensecond_core::task::ask::OptionIn;
use opensecond_core::task::plan::{Edit, NewStep, StepRef, StepState};
use opensecond_core::task::{Status, TaskChange, TaskId, Who};
use opensecond_db::Database;
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::tasks::AskInput;
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::support::{api_state, branch_thread, create_room};

async fn runner_plans_app() -> TestApp {
    TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        task_plans: true,
        ..deps
    })
    .await
}

async fn runner_tool(
    app: &TestApp,
    task: TaskId,
    name: &str,
    arguments: serde_json::Value,
) -> CallToolResult {
    let sid = "r-0011223344556677";
    let db = Database::connect(&app.url).await.unwrap();
    let thread_room = db.rooms().of_task(task).await.unwrap().unwrap().id;
    let token = app.issue_runner_token(task, sid, "box").await;
    let answer = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {}", token.as_str()))
                .header("x-opensecond-session", sid)
                .header("x-opensecond-thread", &thread_room.get().to_string())
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": arguments }
                })),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let reply: RpcResponse = answer.read_as();
    serde_json::from_value(reply.result.unwrap()).unwrap()
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies ask, blocked, and done roll-ups with links, and no plan-step one"
)]
async fn task_lifecycle_rollups_post_parent_and_informs_messages_write_fallback_cards_and_wake_links()
 {
    let app = runner_plans_app().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    let parent_room = create_room(&app, "Parent").await;
    let waiter_room = create_room(&app, "Waiter").await;
    let informed_room = create_room(&app, "Informed").await;
    let quiet_room = create_room(&app, "Quiet").await;

    let branched = branch_thread(
        &app,
        &session,
        parent_room.id,
        "Run backend refactor",
        "Refactor storage layer",
        false,
    )
    .await;
    let task_id = TaskId::new(branched.task.get());
    let thread_id = RoomId::new(branched.room.get());

    // Connect all 3 sideways link kinds around `thread_id`:
    // - Waiter depends_on Thread -> "link" wake event only
    // - Thread informs Informed -> visible roll-up event + thread chip AND "link" wake event
    // - Thread relates_to Quiet -> silent on roll-ups
    let nodes = app.state.nodes();
    nodes
        .set_link(
            waiter_room.id,
            thread_id,
            LinkKind::DependsOn,
            Some("Needs storage interface"),
            "person",
        )
        .await
        .unwrap();
    nodes
        .set_link(
            thread_id,
            informed_room.id,
            LinkKind::Informs,
            Some("Downstream consumers"),
            "person",
        )
        .await
        .unwrap();
    nodes
        .set_link(
            thread_id,
            quiet_room.id,
            LinkKind::RelatesTo,
            None,
            "person",
        )
        .await
        .unwrap();

    // 1. Plan step change -> no roll-up: a step moving along shows live on the task.
    let plan_set = runner_tool(
        &app,
        task_id,
        "plan_set",
        json!({ "steps": [{ "title": "Migrate schema", "state": "doing" }] }),
    )
    .await;
    assert_ne!(plan_set.is_error, Some(true), "{plan_set:?}");

    // 2. Plan step blocked -> blocked roll-up + fallback card if none written yet.
    let plan_blocked = runner_tool(
        &app,
        task_id,
        "plan_step",
        json!({ "step": "1", "state": "blocked", "note": "Waiting on index lock" }),
    )
    .await;
    assert_ne!(plan_blocked.is_error, Some(true), "{plan_blocked:?}");

    let fallback_card = nodes.card(thread_id).await.unwrap().card;
    assert!(fallback_card.is_some(), "blocked triggers fallback card");

    // 3. Task ask -> ask roll-up.
    let asked = runner_tool(
        &app,
        task_id,
        "task_ask",
        json!({
            "action": "Approve index migration window",
            "question": "Can we take a 2s write lock tonight?",
            "options": ["Yes tonight", "Defer until weekend"]
        }),
    )
    .await;
    assert_ne!(asked.is_error, Some(true), "{asked:?}");

    // 4. Write explicit node card, then complete task -> done roll-up uses card summary.
    let ok_card = runner_tool(
        &app,
        task_id,
        "card_set",
        json!({ "summary": "Storage refactor shipped on main; new index live." }),
    )
    .await;
    assert_ne!(ok_card.is_error, Some(true), "{ok_card:?}");

    app.state
        .tasks()
        .update(
            task_id,
            TaskChange {
                status: Some(Status::Done),
                ..TaskChange::default()
            },
            Who::Assistant,
            None,
        )
        .await
        .unwrap();

    // Stop cleanly.
    let _ = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "interrupt": true, "room": thread_id.get() })),
        )
        .await;
    app.state.tasks().stop_worker(task_id).await.unwrap();

    // Parent room `/api/state` and `/api/history` hydrate roll-up messages with `thread` chip + `rollup`.
    let parent_state = api_state(&app, &session, parent_room.id).await;
    let rollups_in_state: Vec<_> = parent_state
        .chat
        .iter()
        .filter(|m| m.rollup.is_some())
        .collect();
    assert_eq!(
        triggers(&rollups_in_state),
        [
            RollupTrigger::Blocked,
            RollupTrigger::Ask,
            RollupTrigger::Done
        ],
        "{:#?}",
        parent_state.chat
    );
    assert!(
        rollups_in_state[2]
            .text
            .contains("Storage refactor shipped on main")
    );
    assert_eq!(rollups_in_state[2].refs[0].room, Some(branched.room));

    let history_page: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!("room={}&limit=20", parent_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(history_page.chat.iter().any(|m| {
        m.rollup
            .as_ref()
            .is_some_and(|r| r.trigger == RollupTrigger::Done)
    }));

    // Informed room received BOTH visible roll-up event messages AND `"link"` wake events.
    let informed_state = api_state(&app, &session, informed_room.id).await;
    assert!(informed_state.chat.iter().any(|m| m.event
        && m.rollup.is_some()
        && m.text.contains("Storage refactor shipped on main")));

    let parent_events = db.events().waiting(parent_room.id, 50).await.unwrap();
    assert!(parent_events.iter().any(|e| e.kind == "rollup"));

    let waiter_events = db.events().waiting(waiter_room.id, 50).await.unwrap();
    assert!(waiter_events.iter().any(|e| e.kind == "link"));
    // Waiter (`depends_on`) gets wake event ONLY, not a visible message in Waiter chat.
    let waiter_state = api_state(&app, &session, waiter_room.id).await;
    assert!(!waiter_state.chat.iter().any(|m| m.rollup.is_some()));

    let informed_events = db.events().waiting(informed_room.id, 50).await.unwrap();
    assert!(informed_events.iter().any(|e| e.kind == "link"));

    // Quiet (`relates_to`) gets neither visible roll-up nor `"link"` wake event.
    let quiet_events = db.events().waiting(quiet_room.id, 50).await.unwrap();
    assert!(
        !quiet_events
            .iter()
            .any(|e| e.kind == "link" || e.kind == "rollup")
    );
    let quiet_state = api_state(&app, &session, quiet_room.id).await;
    assert!(!quiet_state.chat.iter().any(|m| m.rollup.is_some()));
}

/// A server that keeps plans, with no worker: plans and roll-ups are driven through the services.
async fn plans_app() -> TestApp {
    TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        task_plans: true,
        ..deps
    })
    .await
}

/// A thread task branched from a new room `Parent`, not started: (parent room, task).
async fn parent_and_task(
    app: &TestApp,
    session: &opensecond_core::session::Session,
) -> (RoomId, TaskId) {
    let parent = create_room(app, "Parent").await;
    let branched = branch_thread(
        app,
        session,
        parent.id,
        "Migrate it",
        "Migrate storage",
        false,
    )
    .await;
    (parent.id, TaskId::new(branched.task.get()))
}

fn triggers(chat: &[&ChatMessage]) -> Vec<RollupTrigger> {
    chat.iter()
        .filter_map(|m| m.rollup.as_ref().map(|r| r.trigger.clone()))
        .collect()
}

/// The roll-up triggers posted in `room`'s chat, oldest first, and its `"rollup"` wake events.
async fn rollups_in(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    db: &Database,
    room: RoomId,
) -> (Vec<RollupTrigger>, usize) {
    let state = api_state(app, session, room).await;
    let posted: Vec<&ChatMessage> = state.chat.iter().filter(|m| m.rollup.is_some()).collect();
    let wakes = db
        .events()
        .waiting(room, 50)
        .await
        .unwrap()
        .iter()
        .filter(|e| e.kind == "rollup")
        .count();
    (triggers(&posted), wakes)
}

fn new_step(title: &str, state: Option<StepState>) -> NewStep {
    NewStep {
        title: title.to_owned(),
        state,
        ..NewStep::default()
    }
}

fn mark(title: &str, state: StepState, note: Option<&str>) -> Edit {
    Edit {
        step: Some(StepRef::Title(title.to_owned())),
        state: Some(state),
        note: note.map(str::to_owned),
        ..Edit::default()
    }
}

#[tokio::test]
async fn plan_steps_moving_along_post_no_rollup_and_wake_nothing_yet_update_the_plan_live() {
    let app = plans_app().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let (parent, task_id) = parent_and_task(&app, &session).await;
    let tasks = app.state.tasks();
    let mut live = tasks.live_events().subscribe();

    tasks
        .set_plan(
            task_id,
            vec![
                new_step("Write migration", Some(StepState::Doing)),
                new_step("Run migration", None),
            ],
            None,
            Who::Worker,
        )
        .await
        .unwrap();
    // Finishing step 1 makes step 2 current (to do); starting it makes it doing: neither rolls up.
    tasks
        .edit_plan(
            task_id,
            mark("Write migration", StepState::Done, None),
            None,
            Who::Worker,
        )
        .await
        .unwrap();
    tasks
        .edit_plan(
            task_id,
            mark("Run migration", StepState::Doing, None),
            None,
            Who::Worker,
        )
        .await
        .unwrap();

    assert_eq!(
        rollups_in(&app, &session, &db, parent).await,
        (Vec::new(), 0)
    );

    let plan = tasks.plan_of(task_id).await.unwrap().unwrap();
    assert_eq!(plan.summary.done, 1);
    assert_eq!(
        plan.summary.current.map(|c| c.title).as_deref(),
        Some("Run migration")
    );

    let mut live_steps = Vec::new();
    while let Ok(event) = live.try_recv() {
        if event.task_id.get() == task_id.get() {
            live_steps.push(event.plan_step);
        }
    }
    assert_eq!(
        live_steps.len(),
        3,
        "a task_live frame per plan change: {live_steps:?}"
    );
    assert_eq!(
        live_steps.last().cloned().flatten().as_deref(),
        Some("Run migration")
    );
}

#[tokio::test]
async fn a_new_blocker_rolls_up_once_and_the_same_blocker_again_does_not() {
    let app = plans_app().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let (parent, task_id) = parent_and_task(&app, &session).await;
    let tasks = app.state.tasks();

    tasks
        .set_plan(
            task_id,
            vec![new_step("Migrate schema", Some(StepState::Doing))],
            None,
            Who::Worker,
        )
        .await
        .unwrap();
    tasks
        .edit_plan(
            task_id,
            mark(
                "Migrate schema",
                StepState::Blocked,
                Some("Waiting on index lock"),
            ),
            None,
            Who::Worker,
        )
        .await
        .unwrap();
    assert_eq!(
        rollups_in(&app, &session, &db, parent).await,
        (vec![RollupTrigger::Blocked], 1)
    );

    // The whole plan written again with the same blocker, and a change that leaves it as it
    // is (a link on the blocked step): nothing new.
    tasks
        .set_plan(
            task_id,
            vec![
                NewStep {
                    note: Some("Waiting on index lock".to_owned()),
                    ..new_step("Migrate schema", Some(StepState::Blocked))
                },
                new_step("Verify", None),
            ],
            None,
            Who::Worker,
        )
        .await
        .unwrap();
    tasks
        .edit_plan(
            task_id,
            Edit {
                step: Some(StepRef::Title("Migrate schema".to_owned())),
                link: Some("https://example.com/lock".to_owned()),
                ..Edit::default()
            },
            None,
            Who::Worker,
        )
        .await
        .unwrap();
    assert_eq!(
        rollups_in(&app, &session, &db, parent).await,
        (vec![RollupTrigger::Blocked], 1)
    );

    // A different blocker is news: it rolls up.
    tasks
        .edit_plan(
            task_id,
            mark("Migrate schema", StepState::Blocked, Some("Disk full")),
            None,
            Who::Worker,
        )
        .await
        .unwrap();
    assert_eq!(
        rollups_in(&app, &session, &db, parent).await,
        (vec![RollupTrigger::Blocked, RollupTrigger::Blocked], 2)
    );
}

#[tokio::test]
async fn an_ask_and_done_still_roll_up_and_wake_the_parent() {
    let app = plans_app().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let (parent, task_id) = parent_and_task(&app, &session).await;
    let tasks = app.state.tasks();

    tasks
        .ask(
            task_id,
            AskInput {
                question: "Take a 2s write lock tonight?".to_owned(),
                options: vec![
                    OptionIn::Plain("Yes tonight".to_owned()),
                    OptionIn::Plain("Defer".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Worker,
        )
        .await
        .unwrap();
    tasks
        .update(
            task_id,
            TaskChange {
                status: Some(Status::Done),
                ..TaskChange::default()
            },
            Who::Assistant,
            None,
        )
        .await
        .unwrap();

    assert_eq!(
        rollups_in(&app, &session, &db, parent).await,
        (vec![RollupTrigger::Ask, RollupTrigger::Done], 2)
    );
}

#[tokio::test]
async fn an_identical_rollup_right_after_the_last_is_not_posted_again() {
    let app = plans_app().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let (parent, task_id) = parent_and_task(&app, &session).await;
    let nodes = app.state.nodes();

    nodes
        .rollup_for_task(task_id, RollupTrigger::Blocked, "Waiting on index lock")
        .await
        .unwrap();
    nodes
        .rollup_for_task(task_id, RollupTrigger::Blocked, "Waiting on index lock")
        .await
        .unwrap();
    assert_eq!(
        rollups_in(&app, &session, &db, parent).await,
        (vec![RollupTrigger::Blocked], 1)
    );

    // Another line, or another trigger, is not a repeat; nor is the first again once another
    // came between.
    nodes
        .rollup_for_task(task_id, RollupTrigger::Blocked, "Disk full")
        .await
        .unwrap();
    nodes
        .rollup_for_task(task_id, RollupTrigger::Ask, "Disk full")
        .await
        .unwrap();
    nodes
        .rollup_for_task(task_id, RollupTrigger::Blocked, "Waiting on index lock")
        .await
        .unwrap();
    assert_eq!(
        rollups_in(&app, &session, &db, parent).await,
        (
            vec![
                RollupTrigger::Blocked,
                RollupTrigger::Blocked,
                RollupTrigger::Ask,
                RollupTrigger::Blocked,
            ],
            4
        )
    );
}
