//! A followed session's every turn end reaches its project's room (`--task-plans`), however
//! busy the hour: two sessions end turns while the owner keeps the room in a turn, one of them
//! having asked the owner with `task_ask`, the other with a second turn queued behind its running
//! one; another room has woken its whole hourly share. Nothing is lost, and every end wakes the
//! room once its turn is over.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_api::wire::mcp::SESSION_HEADER;
use opensecond_core::RoomId;
use opensecond_core::event::{Event, NewEvent};
use opensecond_core::message::{Author, HistoryQuery};
use opensecond_core::task::board::ProjectChange;
use opensecond_core::task::{Owner, TaskId, Who};
use opensecond_core::wake::MAX_WAKES_PER_HOUR;
use opensecond_db::{Database, NewTask};
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::runner_api::by;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, text};

/// The build runner's token.
const BUILD: &str = "token-of-build";

async fn app() -> TestApp {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |dependencies, _| Dependencies {
        task_plans: true,
        ..dependencies
    })
    .await;
    app.runners.on(&[("build", "Build box", BUILD)]);
    app.state
        .routines()
        .unwrap()
        .set(Some(&[]), None)
        .await
        .unwrap();
    app.assistant.answers(&[], None);
    app
}

/// A room of the owner's carrying a new project `name`: the room and the project's task maker.
async fn project_room(app: &TestApp, name: &str) -> (RoomId, opensecond_core::task::ProjectId) {
    let db = Database::connect(&app.url).await.unwrap();
    let project = db
        .projects()
        .set(
            None,
            ProjectChange {
                name: Some(name.to_owned()),
                ..Default::default()
            },
            jiff::Timestamp::now(),
        )
        .await
        .unwrap();
    let room = db
        .rooms()
        .create(name, jiff::Timestamp::now())
        .await
        .unwrap()
        .id;
    assert!(db.rooms().set_project(room, Some(project)).await.unwrap());
    (room, project)
}

/// An assistant's task in `project`.
async fn task(app: &TestApp, title: &str, project: opensecond_core::task::ProjectId) -> TaskId {
    app.state
        .tasks()
        .create(
            NewTask {
                title: title.to_owned(),
                owner: Some(Owner::Assistant),
                pid: Some(project),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id
}

/// A runner event about turn `n` of the session `session` ("`title`") working on `task`, the
/// session `status` as the runner says it, at `second` past ten.
#[expect(
    clippy::too_many_arguments,
    reason = "what one runner event says of its session and turn"
)]
async fn report(
    app: &TestApp,
    task: TaskId,
    session: &str,
    title: &str,
    kind: &str,
    status: &str,
    n: u32,
    second: u32,
    turn: Value,
) {
    let mut turn = turn;
    turn["id"] = json!(format!("{session}:{n}"));
    turn["n"] = json!(n);
    turn["by"] = json!(by::ASSISTANT);
    let body = json!({
        "machine": "build", "kind": kind, "at": format!("2026-12-09T01:{:02}:{:02}.000Z", second / 60, second % 60),
        "session": { "id": session, "title": title, "project": "", "status": status,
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

/// Turn `n` of `session` starts, sent by the assistant.
async fn starts(app: &TestApp, task: TaskId, session: &str, title: &str, n: u32, second: u32) {
    report(
        app,
        task,
        session,
        title,
        "turn_started",
        "running",
        n,
        second,
        json!({}),
    )
    .await;
}

/// Turn `n` of `session` ends, the session `completed` as a runner says at every turn's end
/// (whether another turn is queued behind it or not).
async fn ends(app: &TestApp, task: TaskId, session: &str, title: &str, n: u32, second: u32) {
    report(
        app,
        task,
        session,
        title,
        "turn_finished",
        "completed",
        n,
        second,
        json!({ "outcome": "completed", "last": format!("Turn {n} of {title} is done.") }),
    )
    .await;
}

/// `room`'s `thread` events, read or not.
async fn thread_events(app: &TestApp, room: RoomId) -> Vec<Event> {
    let db = Database::connect(&app.url).await.unwrap();
    let mut all = db.events().waiting(room, 100).await.unwrap();
    all.retain(|event| event.kind == "thread");
    all
}

/// Issues a scoped durable `CodingRunner` lease bound to `session`.
async fn runner_token(app: &TestApp, session: &str) -> String {
    use opensecond_core::SpaceId;
    use opensecond_core::agents::AgentId;
    use opensecond_core::execution::{
        EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
    };
    app.state
        .execution_tokens()
        .issue(
            ExecutionIdentity {
                actor_agent_id: AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: None,
                run_id: None,
                session_id: Some(session.to_owned()),
                runtime_kind: RuntimeKind::CodingRunner,
                policy: ExecutionPolicy::Coding,
                lane: ExecutionLaneKey::Channel {
                    scope_id: RoomId::MAIN,
                    agent_id: AgentId::MAIN,
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Runner,
            None,
            Some("build".to_owned()),
            None,
        )
        .await
        .unwrap()
        .as_str()
        .to_owned()
}

/// The runner session `session` calls the server's tool `name`.
async fn as_session(app: &TestApp, session: &str, name: &str, arguments: Value) -> CallToolResult {
    let token = runner_token(app, session).await;
    let answer = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {token}"))
                .header(SESSION_HEADER, session)
                .json(&json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call",
                               "params": { "name": name, "arguments": arguments } })),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    serde_json::from_value(answer.read_as::<RpcResponse>().result.unwrap()).unwrap()
}

/// The followed sessions' ids.
async fn followed(app: &TestApp) -> Vec<String> {
    app.state
        .threads()
        .followed()
        .await
        .unwrap()
        .into_iter()
        .map(|thread| thread.id)
        .collect()
}

/// Another room ("Ops") spends its whole hourly share of wakes, as a watch reminding it every
/// few minutes does: that must never hold back another room's news.
async fn spend_another_rooms_hour(app: &TestApp) {
    let db = Database::connect(&app.url).await.unwrap();
    let ops = db
        .rooms()
        .create("Ops", jiff::Timestamp::now())
        .await
        .unwrap()
        .id;
    for n in 0..MAX_WAKES_PER_HOUR {
        db.events()
            .add(
                NewEvent::new(
                    ops,
                    "checkin",
                    format!("Your check-in: look at the queue ({n})"),
                ),
                jiff::Timestamp::now(),
            )
            .await
            .unwrap();
        app.state.wake().tick().await.unwrap();
        app.settle().await;
    }
    assert_eq!(
        app.assistant.turns().len(),
        MAX_WAKES_PER_HOUR,
        "Ops woke each time"
    );
}

#[tokio::test]
async fn every_followed_turn_end_reaches_a_busy_room_once_it_is_free() {
    let app = app().await;
    let (blog, project) = project_room(&app, "Blog").await;
    let redesign = task(&app, "Blog redesign", project).await;
    let math = task(&app, "Math note", project).await;

    spend_another_rooms_hour(&app).await;

    // The assistant started both sessions (thread_start follows them) and both run.
    app.state
        .threads()
        .follow("build", "r-a1", "the redesign")
        .await
        .unwrap();
    app.state
        .threads()
        .follow("build", "r-b2", "the math note")
        .await
        .unwrap();
    starts(&app, redesign, "r-a1", "Blog redesign", 1, 0).await;
    starts(&app, math, "r-b2", "Math note", 1, 1).await;

    // The owner talks in Blog: its turn holds the room busy while the sessions work.
    app.assistant.answers(&["Reading"], Some("Noted."));
    app.assistant.hold();
    app.state
        .talk()
        .talk(blog, "Which accent colour?".to_owned(), None)
        .await
        .unwrap();
    turns_started(&app, MAX_WAKES_PER_HOUR + 1).await;
    assert!(app.state.talk().busy(blog));

    // The math note gets a second message while its first turn still runs: queued behind it.
    app.runners.answer(
        "build",
        "/sessions/r-b2/send",
        json!({ "turn": "r-b2:2", "queued": true }),
    );
    let sent = app
        .call_tool(
            "thread_send",
            json!({ "machine": "build", "thread": "r-b2", "message": "Keep the accent a variable" }),
        )
        .await;
    assert_ne!(sent.is_error, Some(true), "{sent:?}");

    // The redesign asks the owner (a card reaches them), then its turn ends.
    let asked = as_session(
        &app,
        "r-a1",
        "task_ask",
        json!({ "action": "Pick the site's accent colour",
                "question": "Saffron, lapis or red?", "options": ["Saffron", "Lapis", "Red"] }),
    )
    .await;
    assert_ne!(asked.is_error, Some(true), "{asked:?}");
    assert!(text(&asked).starts_with("Asked."), "{}", text(&asked));
    ends(&app, redesign, "r-a1", "Blog redesign", 1, 300).await;

    // The math note's first turn ends, its queued one starts at once and ends a little later.
    ends(&app, math, "r-b2", "Math note", 1, 360).await;
    starts(&app, math, "r-b2", "Math note", 2, 360).await;
    assert_eq!(
        followed(&app).await,
        ["r-b2"],
        "the queued turn the assistant sent is followed to its end"
    );
    ends(&app, math, "r-b2", "Math note", 2, 500).await;
    assert_eq!(followed(&app).await, Vec::<String>::new(), "every end told");

    // Three ends, each told once, all waiting in Blog while its turn runs (none in Main).
    let waiting = thread_events(&app, blog).await;
    let heads: Vec<&str> = waiting
        .iter()
        .map(|event| event.text.split(" It works on").next().unwrap())
        .collect();
    assert_eq!(
        heads,
        [
            "The thread \"Blog redesign\" on build you followed (the redesign) is completed.",
            "The thread \"Math note\" on build you followed (the math note) is completed.",
            "The thread \"Math note\" on build you followed (Math note) is completed.",
        ]
    );
    assert!(waiting.iter().all(|event| !event.handled));
    assert!(
        thread_events(&app, RoomId::MAIN).await.is_empty(),
        "not Main"
    );
    app.state.wake().tick().await.unwrap();
    assert_eq!(
        thread_events(&app, blog).await.len(),
        3,
        "the room is busy: they wait"
    );

    // The owner's turn ends: the next look wakes Blog for all three, in one turn.
    app.assistant.release();
    app.settle().await;
    app.state.wake().tick().await.unwrap();
    app.settle().await;
    let turns = app.assistant.turns();
    let woke = turns.last().unwrap();
    assert!(
        woke.prompt.starts_with("Event: - [thread] "),
        "{}",
        woke.prompt
    );
    for head in heads {
        assert!(woke.prompt.contains(head), "{head} in {}", woke.prompt);
    }
    assert!(thread_events(&app, blog).await.is_empty(), "all read");
}

/// Waits until the assistant has been given `n` turns (a turn started is held at its first step
/// when the test holds it): what reaches the room after that is not read at that turn's start.
async fn turns_started(app: &TestApp, n: usize) {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while app.assistant.turns().len() < n {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the turn starts within 10 s");
}

/// Who wrote each of `room`'s messages, oldest first.
async fn authors(app: &TestApp, room: RoomId) -> Vec<Author> {
    let db = Database::connect(&app.url).await.unwrap();
    db.messages()
        .page(room, HistoryQuery::default())
        .await
        .unwrap()
        .into_iter()
        .map(|message| message.author)
        .collect()
}

#[tokio::test]
async fn the_owner_talking_never_holds_a_rooms_news_back() {
    let app = app().await;
    let (blog, project) = project_room(&app, "Blog").await;
    let note = task(&app, "Math note", project).await;
    app.state
        .threads()
        .follow("build", "r-c3", "the math note")
        .await
        .unwrap();
    starts(&app, note, "r-c3", "Math note", 1, 0).await;

    // The owner talks in Blog; while that turn runs the session ends: the room is busy, so no
    // wake comes for its end.
    app.assistant.answers(&["Reading"], Some("Noted."));
    app.assistant.hold();
    app.state
        .talk()
        .talk(blog, "Which name fits?".to_owned(), None)
        .await
        .unwrap();
    turns_started(&app, 1).await;
    ends(&app, note, "r-c3", "Math note", 1, 120).await;
    app.state.wake().tick().await.unwrap();
    assert_eq!(thread_events(&app, blog).await.len(), 1, "it waits");

    // The owner talks again before any look finds the room free: that next turn reads the news
    // with their words, and no wake is needed for it.
    app.state
        .talk()
        .talk(blog, "Push it".to_owned(), None)
        .await
        .unwrap();
    app.assistant.release();
    app.settle().await;
    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 2, "the owner's two turns, no wake");
    let (said, news) = turns[1].prompt.split_once("\n\nEvent: ").unwrap();
    assert!(said.starts_with("Push it"), "{said}");
    assert!(
        news.starts_with(
            "- [thread] The thread \"Math note\" on build you followed (the math note) is \
             completed."
        ),
        "{news}"
    );
    assert!(thread_events(&app, blog).await.is_empty(), "read");
    // The chat shows the news where the turn read it, as a wake's would be: the follow-up
    // waited out of the chat until its turn started (after the first answer), then the news.
    assert_eq!(
        authors(&app, blog).await,
        [
            Author::User,
            Author::Assistant,
            Author::User,
            Author::Event,
            Author::Assistant
        ]
    );

    // Read once: the next look wakes nothing.
    app.state.wake().tick().await.unwrap();
    app.settle().await;
    assert_eq!(app.assistant.turns().len(), 2);

    // A turn that fails before answering puts what it took back, for the next wake.
    starts(&app, note, "r-c3", "Math note", 2, 200).await;
    app.state
        .threads()
        .follow("build", "r-c3", "the math note")
        .await
        .unwrap();
    app.assistant.hold();
    app.state
        .talk()
        .talk(blog, "And the colour?".to_owned(), None)
        .await
        .unwrap();
    turns_started(&app, 3).await;
    ends(&app, note, "r-c3", "Math note", 2, 300).await;
    app.assistant.fails();
    app.state
        .talk()
        .talk(blog, "Hello?".to_owned(), None)
        .await
        .unwrap();
    app.assistant.release();
    app.settle().await;
    assert_eq!(thread_events(&app, blog).await.len(), 1, "back to wait");
    app.assistant.answers(&[], Some("Here it is."));
    app.state.wake().tick().await.unwrap();
    app.settle().await;
    let woke = app.assistant.turns().pop().unwrap();
    assert!(
        woke.prompt.starts_with("Event: - [thread] "),
        "{}",
        woke.prompt
    );
    assert_eq!(thread_events(&app, blog).await, Vec::new(), "read");
}

#[expect(
    clippy::too_many_lines,
    reason = "covers owner channel wakes with/without project alongside orphaned task and child"
)]
#[tokio::test]
async fn owner_channel_tasks_wake_their_channel_and_orphaned_tasks_stay_silent() {
    let app = app().await;
    let db = Database::connect(&app.url).await.unwrap();
    let (channel, project) = project_room(&app, "Runtime").await;
    let other_channel = db
        .rooms()
        .create("Standalone", jiff::Timestamp::now())
        .await
        .unwrap()
        .id;

    // Owner task created inside a channel with a project and no external requester.
    let with_project = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Channel task with project".to_owned(),
                owner: Some(Owner::Assistant),
                pid: Some(project),
                room: Some(channel),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id;
    // Owner task created inside a channel without a project and no external requester.
    let without_project = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Channel task without project".to_owned(),
                owner: Some(Owner::Assistant),
                room: Some(other_channel),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id;

    // Orphaned task (no configured agent in room, external requester recorded) and its subtask.
    let orphan_room = db
        .rooms()
        .create("Former helper", jiff::Timestamp::now())
        .await
        .unwrap()
        .id;
    let orphan = db
        .tasks()
        .create(
            NewTask {
                title: "Orphaned job".to_owned(),
                owner: Some(Owner::Assistant),
                room: Some(orphan_room),
                requested_by: Some(
                    json!({ "who": "Example requester", "at": "2026-12-09T01:00:00Z",
                        "how": "asked former helper in its room" })
                    .to_string(),
                ),
                ..NewTask::default()
            },
            Who::Assistant,
            jiff::Timestamp::now(),
        )
        .await
        .unwrap()
        .id;
    let orphan_child = db
        .tasks()
        .create(
            NewTask {
                title: "Orphaned child".to_owned(),
                owner: Some(Owner::Assistant),
                parent: Some(orphan),
                ..NewTask::default()
            },
            Who::Assistant,
            jiff::Timestamp::now(),
        )
        .await
        .unwrap()
        .id;

    app.runners.answer(
        "build",
        "/sessions",
        json!({ "id": "r-ch1", "turn": "r-ch1:1", "cwd": "/work/runtime" }),
    );
    let started_one = app
        .call_tool(
            "thread_start",
            json!({ "task_id": with_project.get(), "title": "Runtime crate",
                    "message": "Implement the crate.", "cwd": "/work/runtime" }),
        )
        .await;
    assert!(
        text(&started_one).starts_with("Session r-ch1 started"),
        "{}",
        text(&started_one)
    );
    ends(&app, with_project, "r-ch1", "Runtime crate", 1, 10).await;

    app.runners.answer(
        "build",
        "/sessions",
        json!({ "id": "r-ch2", "turn": "r-ch2:1", "cwd": "/work/standalone" }),
    );
    let started_two = app
        .call_tool(
            "thread_start",
            json!({ "task_id": without_project.get(), "title": "Standalone task",
                    "message": "Run standalone check.", "cwd": "/work/standalone" }),
        )
        .await;
    assert!(
        text(&started_two).starts_with("Session r-ch2 started"),
        "{}",
        text(&started_two)
    );
    ends(&app, without_project, "r-ch2", "Standalone task", 1, 20).await;

    // Orphaned task and its subtask must still fail closed and drop completion wakes.
    app.state
        .threads()
        .follow("build", "r-orph1", "orphaned job")
        .await
        .unwrap();
    starts(&app, orphan, "r-orph1", "Orphaned job", 1, 30).await;
    ends(&app, orphan, "r-orph1", "Orphaned job", 1, 40).await;

    app.state
        .threads()
        .follow("build", "r-orph2", "orphaned child")
        .await
        .unwrap();
    starts(&app, orphan_child, "r-orph2", "Orphaned child", 1, 50).await;
    ends(&app, orphan_child, "r-orph2", "Orphaned child", 1, 60).await;

    assert_eq!(thread_events(&app, channel).await.len(), 1);
    assert_eq!(thread_events(&app, other_channel).await.len(), 1);
    assert_eq!(thread_events(&app, orphan_room).await, Vec::new());
    assert_eq!(thread_events(&app, RoomId::MAIN).await, Vec::new());
}
