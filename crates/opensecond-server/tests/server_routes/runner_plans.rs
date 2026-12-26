//! The runner sessions' endpoint (`POST` [`opensecond_api::paths::MCP_RUNNER`], `--task-plans`):
//! operator shared MCP entries get the session header without a static shared bearer token;
//! scoped per-session `ExecutionTokenRegistry` leases reach only the runner's task tools; and
//! plan writes target a linked session's own task or the task named by an unbound lease.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use opensecond_api::error::ErrorBody;
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_api::wire::mcp::{SERVER_NAME, SESSION_HEADER, SESSION_HEADER_VALUE};
use opensecond_core::RoomId;
use opensecond_core::task::{Owner, TaskId, Who};
use opensecond_db::NewTask;
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use serde_json::{Value, json};

use crate::common::{Answer, Call, TestApp, text};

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

async fn task(app: &TestApp, title: &str) -> TaskId {
    app.state
        .tasks()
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
        .id
}

/// The runners' shared MCP list, as the build runner gets it.
async fn shared_list(app: &TestApp) -> Value {
    let answer = app
        .call(Call::get("/api/runner/mcp").header("authorization", &format!("Bearer {BUILD}")))
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    answer.json()["mcpServers"].clone()
}

/// Issues a durable scoped `CodingRunner` lease for `POST /mcp/runner`, optionally bound to `session`.
async fn runner_lease(app: &TestApp, session: Option<&str>) -> String {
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
                session_id: session.map(str::to_owned),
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

/// One JSON-RPC request to `path` with the bearer `token` and, when given, the session header.
async fn rpc(
    app: &TestApp,
    path: &str,
    token: &str,
    session: Option<&str>,
    method: &str,
    params: Value,
) -> Answer {
    let mut request = Call::post(path)
        .header("authorization", &format!("Bearer {token}"))
        .json(&json!({ "jsonrpc": "2.0", "id": 4, "method": method, "params": params }));
    if let Some(session) = session {
        request = request.header(SESSION_HEADER, session);
    }
    app.call(request).await
}

/// `tools/call` of `name` on the runner sessions' endpoint: the answer's result.
async fn as_runner(
    app: &TestApp,
    token: &str,
    session: Option<&str>,
    name: &str,
    arguments: Value,
) -> CallToolResult {
    let answer = rpc(
        app,
        paths::MCP_RUNNER,
        token,
        session,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    serde_json::from_value(answer.read_as::<RpcResponse>().result.unwrap()).unwrap()
}

fn error(result: &CallToolResult) -> &str {
    assert_eq!(result.is_error, Some(true), "{result:?}");
    text(result)
}

fn ok(result: &CallToolResult) -> &str {
    assert_ne!(result.is_error, Some(true), "{result:?}");
    text(result)
}

/// A turn of the runner session `session` starts on `task`: the session is linked to it.
async fn start_turn(app: &TestApp, task: TaskId, session: &str) {
    let answer = app
        .call(
            Call::post("/api/runner/events")
                .header("authorization", &format!("Bearer {BUILD}"))
                .json(&json!({
                    "machine": "build", "kind": "turn_started", "at": "2026-11-25T10:00:00.000Z",
                    "session": { "id": session, "title": "The work", "project": "",
                                 "status": "running", "meta": { "task": task.key() } },
                    "turn": { "id": format!("{session}:1"), "started": "2026-11-25T10:00:00.000Z" },
                })),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
}

#[tokio::test]
pub(crate) async fn the_shared_list_has_the_server_s_own_entry_only_with_plans() {
    let off = app(false).await;
    assert_eq!(shared_list(&off).await, json!({}), "as before plans");
    std::fs::write(
        off.dir().join("runner-mcp.json"),
        json!({ "mcpServers": { "docs": { "type": "http", "url": "https://docs.example/mcp" } } })
            .to_string(),
    )
    .unwrap();
    assert_eq!(
        shared_list(&off).await,
        json!({ "docs": { "type": "http", "url": "https://docs.example/mcp" } })
    );

    let on = app(true).await;
    assert_eq!(
        shared_list(&on).await,
        json!({}),
        "no static shared bearer token is injected into /api/runner/mcp"
    );

    // The operator's own servers are returned untouched.
    std::fs::write(
        on.dir().join("runner-mcp.json"),
        json!({ "mcpServers": { "docs": { "type": "http", "url": "https://docs.example/mcp" } } })
            .to_string(),
    )
    .unwrap();
    let servers = shared_list(&on).await;
    assert_eq!(
        servers,
        json!({ "docs": { "type": "http", "url": "https://docs.example/mcp" } })
    );

    // Operator entries pointing at canonical server endpoints receive the session header without
    // injecting a static shared Authorization bearer token.
    std::fs::write(
        on.dir().join("runner-mcp.json"),
        json!({ "mcpServers": {
            "hut": { "type": "http", "url": "https://hut.example.com/mcp/opensecond",
                     "headers": { "Authorization": "Bearer x" } },
        } })
        .to_string(),
    )
    .unwrap();
    let servers = shared_list(&on).await;
    assert_eq!(
        servers,
        json!({ "hut": { "type": "http", "url": "https://hut.example.com/mcp/opensecond",
                         "headers": { "Authorization": "Bearer x",
                                      SESSION_HEADER: SESSION_HEADER_VALUE } } })
    );
    std::fs::write(
        on.dir().join("runner-mcp.json"),
        json!({ "mcpServers": {
            SERVER_NAME: { "type": "http", "url": "https://hut.example.com/mcp/runner" },
        } })
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        shared_list(&on).await,
        json!({ SERVER_NAME: { "type": "http", "url": "https://hut.example.com/mcp/runner",
                               "headers": { SESSION_HEADER: SESSION_HEADER_VALUE } } })
    );
}

#[tokio::test]
pub(crate) async fn the_runner_sessions_token_reaches_only_its_task_s_tools() {
    let app = app(true).await;
    let token = runner_lease(&app, None).await;
    let list = rpc(
        &app,
        paths::MCP_RUNNER,
        &token,
        None,
        "tools/list",
        json!({}),
    )
    .await;
    assert_eq!(list.status, 200, "{}", list.text);
    let names: Vec<String> = list.read_as::<RpcResponse>().result.unwrap()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "thread_reply",
            "thread_ask",
            "thread_update",
            "thread_read",
            "thread_link_pr",
            "task",
            "plan_set",
            "plan_step",
            "plan_read",
            "card_set",
            "link_set",
            "link_drop",
            "node_read",
            "task_note",
            "task_ask",
            "task_done"
        ]
    );
    let send = as_runner(
        &app,
        &token,
        None,
        "thread_send",
        json!({ "thread": "x", "text": "hi" }),
    )
    .await;
    assert_eq!(error(&send), "MCP error -32602: Tool thread_send not found");

    // Only a scoped lease issued by this server: strangers, unleased tokens, and room tokens are
    // rejected as unknown callers, and the runner lease is never accepted on the room endpoint.
    let room = app.issue_room_token(RoomId::MAIN).await;
    for stranger in ["not a token", "unleased-static-token", room.as_str()] {
        let answer = rpc(&app, paths::MCP_RUNNER, stranger, None, "ping", json!({})).await;
        assert_eq!(answer.status, 401, "{stranger}");
        assert_eq!(answer.read_as::<ErrorBody>().error, "unknown caller");
    }
    let none = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })),
        )
        .await;
    assert_eq!(none.status, 401);
    let as_room = rpc(&app, paths::MCP_ROOM, &token, None, "ping", json!({})).await;
    assert_eq!(as_room.status, 401);
    assert_eq!(as_room.read_as::<ErrorBody>().error, "unknown caller");

    // With the flag off no token is handed out, so none is known.
    let off = self::app(false).await;
    let answer = rpc(&off, paths::MCP_RUNNER, &token, None, "ping", json!({})).await;
    assert_eq!(answer.status, 401);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one story: unnamed sessions, a linked one, then a room's token"
)]
pub(crate) async fn a_runner_session_writes_its_linked_task_s_plan_or_the_one_it_names() {
    let app = app(true).await;
    let token = runner_lease(&app, None).await;
    let mine = task(&app, "the lexer").await;
    let other = task(&app, "the parser").await;

    // No session, an unexpanded one, one the server doesn't know: as a room token, a write
    // names its task; left out, the call is told the session header names none.
    for session in [None, Some(SESSION_HEADER_VALUE), Some("r-0ff")] {
        let write = as_runner(
            &app,
            &token,
            session,
            "plan_set",
            json!({ "task": other.get(), "steps": [{ "title": "Draft" }] }),
        )
        .await;
        assert!(
            ok(&write).starts_with(&format!("Plan of {}", other.key())),
            "{session:?}: {write:?}"
        );
        assert_eq!(
            app.state
                .tasks()
                .history_of(other)
                .await
                .unwrap()
                .last()
                .unwrap()
                .who,
            Who::Assistant
        );
        let step = as_runner(
            &app,
            &token,
            session,
            "plan_step",
            json!({ "add": { "title": "Tokens" } }),
        )
        .await;
        let refused = error(&step);
        assert!(
            refused.starts_with("Say which task (task: its number or key, T-12)")
                && refused.contains(SESSION_HEADER),
            "{session:?}: {refused}"
        );
        let read = as_runner(
            &app,
            &token,
            session,
            "plan_read",
            json!({ "task": mine.key() }),
        )
        .await;
        assert!(ok(&read).contains("No plan yet"), "{session:?}");
        let unnamed = as_runner(&app, &token, session, "plan_read", json!({})).await;
        assert!(error(&unnamed).contains(SESSION_HEADER), "{session:?}");
    }
    let full = as_runner(&app, &token, None, "task", json!({ "id": mine.get() })).await;
    let full: Value = serde_json::from_str(ok(&full)).unwrap();
    assert_eq!(full["title"], "the lexer", "{full}");

    // Linked to its task, it writes that one's plan, the task left out.
    start_turn(&app, mine, "r-1e8").await;
    let token = runner_lease(&app, Some("r-1e8")).await;
    let set = as_runner(
        &app,
        &token,
        Some("r-1e8"),
        "plan_set",
        json!({ "steps": [{ "title": "Tokens", "state": "doing" }] }),
    )
    .await;
    assert!(
        ok(&set).starts_with(&format!("Plan of {} \"the lexer\"", mine.key())),
        "{set:?}"
    );
    let ticked = as_runner(
        &app,
        &token,
        Some("r-1e8"),
        "plan_step",
        json!({ "step": "Tokens", "state": "done" }),
    )
    .await;
    assert!(ok(&ticked).contains("[x]"), "{ticked:?}");
    let history = app.state.tasks().history_of(mine).await.unwrap();
    let last = history.last().unwrap();
    assert_eq!(
        (last.text.as_str(), last.who),
        ("Ticked: Tokens", Who::Assistant)
    );
    let not_its = as_runner(
        &app,
        &token,
        Some("r-1e8"),
        "plan_set",
        json!({ "task": other.key(), "steps": [{ "title": "Nope" }] }),
    )
    .await;
    assert!(error(&not_its).starts_with(&format!("You work on {}", mine.key())));

    // The room's token is as before: with no session it writes any task's plan.
    let room = app.issue_room_token(RoomId::MAIN).await;
    let answer = rpc(
        &app,
        paths::MCP_ROOM,
        room.as_str(),
        None,
        "tools/call",
        json!({ "name": "plan_set",
                "arguments": { "task": other.get(), "steps": [{ "title": "Read it" }] } }),
    )
    .await;
    let room_set: CallToolResult =
        serde_json::from_value(answer.read_as::<RpcResponse>().result.unwrap()).unwrap();
    assert!(ok(&room_set).starts_with(&format!("Plan of {}", other.key())));
}

#[tokio::test]
pub(crate) async fn a_runner_session_notes_asks_and_finishes_its_task() {
    let app = app(true).await;
    let token = runner_lease(&app, None).await;
    let mine = task(&app, "the lexer").await;
    let other = task(&app, "the parser").await;
    let last = |task: TaskId| {
        let app = &app;
        async move {
            let history = app.state.tasks().history_of(task).await.unwrap();
            let last = history.last().unwrap();
            (last.text.clone(), last.who)
        }
    };

    // Naming no linked session, a call writes the task it names; left out, it is told why.
    let noted = as_runner(
        &app,
        &token,
        None,
        "task_note",
        json!({ "task": other.key(), "text": "Read the grammar" }),
    )
    .await;
    assert_eq!(ok(&noted), format!("Noted on {}.", other.key()));
    assert_eq!(
        last(other).await,
        ("Read the grammar".to_owned(), Who::Assistant)
    );
    let unnamed = as_runner(&app, &token, None, "task_note", json!({ "text": "Hm" })).await;
    assert!(error(&unnamed).contains(SESSION_HEADER), "{unnamed:?}");

    // Linked to its task, it notes, asks and finishes that one, the task left out, and no other.
    start_turn(&app, mine, "r-1e8").await;
    let token = runner_lease(&app, Some("r-1e8")).await;
    let noted = as_runner(
        &app,
        &token,
        Some("r-1e8"),
        "task_note",
        json!({ "text": "Tokens done" }),
    )
    .await;
    assert_eq!(ok(&noted), format!("Noted on {}.", mine.key()));
    assert_eq!(last(mine).await, ("Tokens done".to_owned(), Who::Assistant));
    let not_its = as_runner(
        &app,
        &token,
        Some("r-1e8"),
        "task_note",
        json!({ "task": other.get(), "text": "Nope" }),
    )
    .await;
    assert!(error(&not_its).starts_with(&format!("You work on {}", mine.key())));

    let asked = as_runner(
        &app,
        &token,
        Some("r-1e8"),
        "task_ask",
        json!({ "action": "Sign in to the registry", "question": "Only you can sign in.",
                "options": ["Done", "Not now"], "kind": "do" }),
    )
    .await;
    assert!(ok(&asked).starts_with("Asked."), "{asked:?}");
    let full = app.state.tasks().task_json(mine).await.unwrap();
    assert_eq!(full["action"], "Sign in to the registry", "{full}");

    let mine_room = app.state.tasks().scope_of(mine).await.unwrap();
    app.state
        .work_items_store()
        .upsert_assignment(
            opensecond_db::UpsertAssignmentInput {
                thread_id: mine_room,
                principal_kind: opensecond_core::work_item::PrincipalKind::Agent,
                agent_id: Some(opensecond_core::agents::AgentId::MAIN),
                role: opensecond_core::work_item::AssignmentRole::Lead,
                assigned_by: Some("owner".to_owned()),
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let done = as_runner(
        &app,
        &token,
        Some("r-1e8"),
        "task_done",
        json!({ "summary": "The lexer reads every token.", "manualClose": true }),
    )
    .await;
    assert_eq!(ok(&done), format!("{} is done.", mine.key()));
    let full = app.state.tasks().task_json(mine).await.unwrap();
    assert_eq!(full["status"], "done", "{full}");
    let other_full = app.state.tasks().task_json(other).await.unwrap();
    assert_ne!(other_full["status"], "done");
}

#[tokio::test]
pub(crate) async fn the_runner_sessions_endpoint_reads_its_messages_as_the_room_s_does() {
    let app = app(true).await;
    let token = runner_lease(&app, None).await;
    let bearer = format!("Bearer {token}");
    let notified = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &bearer)
                .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
        )
        .await;
    assert_eq!(notified.status, 202);
    let garbled = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &bearer)
                .raw("{ not json"),
        )
        .await;
    assert_eq!(garbled.status, 400);
    let huge = json!({ "jsonrpc": "2.0", "id": 1, "method": "x".repeat(3 * 1024 * 1024) });
    let big = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &bearer)
                .json(&huge),
        )
        .await;
    assert_eq!(big.status, 413);
    let hello = rpc(
        &app,
        paths::MCP_RUNNER,
        &token,
        None,
        "initialize",
        json!({}),
    )
    .await;
    assert_eq!(hello.status, 200, "{}", hello.text);
    assert_eq!(
        hello.read_as::<RpcResponse>().result.unwrap()["serverInfo"]["name"],
        SERVER_NAME
    );
}

#[tokio::test]
async fn legacy_runner_session_header_is_accepted_and_retired_path_is_ignored() {
    let app = app(true).await;
    let token = runner_lease(&app, Some("r-1e9")).await;
    let mine = task(&app, "legacy session task").await;
    start_turn(&app, mine, "r-1e9").await;

    // A runner calling `/mcp/runner` with the legacy session header resolves the linked task.
    let legacy_session = opensecond_api::wire::mcp::SESSION_HEADERS[1];
    let answer = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {token}"))
                .header(legacy_session, "r-1e9")
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 5,
                    "method": "tools/call",
                    "params": { "name": "plan_set", "arguments": { "steps": [{ "title": "Legacy", "state": "doing" }] } }
                })),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let result: CallToolResult =
        serde_json::from_value(answer.read_as::<RpcResponse>().result.unwrap()).unwrap();
    assert!(ok(&result).starts_with(&format!("Plan of {}", mine.key())));

    // A retired pre-rename MCP path is no longer rewritten with the session header, while an entry
    // on `/mcp/opensecond` that already sets the legacy session header is kept as-is.
    let retired_url = "https://hut.example.com/mcp/emberhut";
    std::fs::write(
        app.dir().join("runner-mcp.json"),
        json!({ "mcpServers": {
            "retired_room": {
                "type": "http",
                "url": retired_url,
                "headers": { "Authorization": "Bearer x" }
            },
            "legacy_session": {
                "type": "http",
                "url": "https://hut.example.com/mcp/opensecond",
                "headers": { "Authorization": "Bearer y", legacy_session: "${OPENSECOND_SESSION}" }
            }
        } })
        .to_string(),
    )
    .unwrap();
    let servers = shared_list(&app).await;
    assert!(
        servers["retired_room"]["headers"]
            .get(SESSION_HEADER)
            .is_none()
    );
    assert!(
        servers["legacy_session"]["headers"]
            .get(SESSION_HEADER)
            .is_none()
    );
    assert_eq!(
        servers["legacy_session"]["headers"][legacy_session],
        "${OPENSECOND_SESSION}"
    );
}

#[tokio::test]
async fn start_direct_issues_binds_and_revokes_scoped_runner_lease() {
    let app = app(true).await;
    let session = app.sign_in().await;
    app.runners.answer(
        "build",
        "/sessions",
        json!({ "id": "r-d1a1", "turn": "r-d1a1:1", "title": "Direct", "cwd": "/work/app" }),
    );
    let ok = app
        .call(
            Call::post("/api/runner/sessions")
                .token(&session)
                .json(&json!({
                    "machine": "build",
                    "cwd": "/work/app",
                    "text": "Fix the build",
                    "files": [],
                })),
        )
        .await;
    assert_eq!(ok.status, 200, "{}", ok.text);

    let sent = app.runners.requests_to("/sessions")[0]
        .body
        .clone()
        .unwrap();
    let entry = &sent["meta"]["mcp"][SERVER_NAME];
    assert!(
        entry["url"].as_str().unwrap().ends_with(paths::MCP_RUNNER),
        "{sent}"
    );
    let bearer = entry["headers"]["Authorization"]
        .as_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    let thread_hdr = entry["headers"][opensecond_api::wire::mcp::THREAD_HEADER]
        .as_str()
        .unwrap();
    assert_eq!(entry["headers"][SESSION_HEADER], SESSION_HEADER_VALUE);
    assert!(
        app.state
            .execution_tokens()
            .has_active_session_lease("r-d1a1")
    );

    let ping = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {bearer}"))
                .header(SESSION_HEADER, "r-d1a1")
                .header(opensecond_api::wire::mcp::THREAD_HEADER, thread_hdr)
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })),
        )
        .await;
    assert_eq!(ping.status, 200, "{}", ping.text);

    // When POST /sessions fails on the runner, the newly issued lease is revoked immediately.
    app.runners
        .refuse("build", "/sessions", "runner unavailable");
    let failed = app
        .call(
            Call::post("/api/runner/sessions")
                .token(&session)
                .json(&json!({
                    "machine": "build",
                    "cwd": "/work/app",
                    "text": "Second attempt",
                    "files": [],
                })),
        )
        .await;
    assert_eq!(failed.status, 409, "{}", failed.text);
    let sent2 = app.runners.requests_to("/sessions")[1]
        .body
        .clone()
        .unwrap();
    let failed_bearer = sent2["meta"]["mcp"][SERVER_NAME]["headers"]["Authorization"]
        .as_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    assert!(
        app.state
            .execution_tokens()
            .resolve(
                failed_bearer,
                opensecond_core::execution::EndpointKind::Runner
            )
            .is_none(),
        "failed session open must revoke its lease"
    );
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    assert_eq!(
        db.token_leases()
            .list_active(app.clock_now().as_millisecond())
            .await
            .unwrap()
            .len(),
        1,
        "only the first successful direct session lease stays active in SQLite"
    );
}
