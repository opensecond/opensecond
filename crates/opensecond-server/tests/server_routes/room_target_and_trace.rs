//! Room execution targets (`GET`/`POST /api/rooms/{id}/target`), answer traces
//! (`GET /api/messages/{id}/trace`), offline hut waiting/draining/alerts, and scoped `/mcp/hut`
//! authentication, `send_file` hut pulls, and revocation.
#![expect(
    clippy::too_many_lines,
    reason = "integration tests assert explicit responses cleanly"
)]

use std::sync::Arc;

use jiff::Timestamp;
use opensecond_api::chat::ChatPage;
use opensecond_api::error::ErrorBody;
use opensecond_api::ids::MachineId;
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_api::room_target::{PinnedTarget, RoomTarget, RoomTargetPage, TargetBadge};
use opensecond_api::runner::pairing::{PairedRunner, RunnerCode};
use opensecond_api::state::State;
use opensecond_api::trace::MessageTrace;
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::{ManualClock, RoomId};
use opensecond_db::{Database, TurnMark};
use opensecond_server::config::AuthMode;
use opensecond_server::services::acp::engine::EngineSwitch;
use opensecond_server::services::acp::{AcpAssistant, AcpConfig};
use opensecond_server::services::claude::ClaudeAssistant;
use opensecond_server::services::ember_model::{Catalog, EmberModels, Provider};
use opensecond_server::services::talk::Assistant;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, get, text};
use crate::fake_cli::{FakeCli, config, init, is_user, result};

fn api_room_id(room: RoomId) -> opensecond_api::ids::RoomId {
    opensecond_api::ids::RoomId::from(room.get())
}

fn stub_cli() -> Arc<FakeCli> {
    FakeCli::new(|_, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let said = line["message"]["content"].as_str().unwrap_or_default();
        vec![init("s-local"), result(&format!("CLI: {said}"))]
    })
}

fn switch_app(
    cli: &Arc<FakeCli>,
) -> impl FnOnce(&Database, Arc<ManualClock>) -> Arc<dyn Assistant> {
    let cli = Arc::clone(cli);
    move |db, clock| {
        let claude = Arc::new(ClaudeAssistant::new(
            config(&[]),
            cli.clone(),
            db.settings(),
            db.rooms(),
            Arc::clone(&clock) as _,
        ));
        let acp = Arc::new(AcpAssistant::new(
            AcpConfig {
                command: "acp-agent".into(),
                args: vec!["acp".to_owned()],
                model: None,
                workdir: Some("/work".into()),
                mcp_url: format!("http://127.0.0.1:18990{}", paths::MCP_ROOM),
                max_sessions: 4,
            },
            cli,
            db.settings(),
            Arc::clone(&clock) as _,
        ));
        let catalog = Catalog::default()
            .with(Provider::Claude, &["a-model=Claude A".to_owned()], vec![])
            .with(
                Provider::Gemini,
                &["a-neon=Gemini Neon".to_owned()],
                vec!["A plan".to_owned()],
            );
        let models = EmberModels::new(
            db.settings(),
            db.rooms(),
            db.messages(),
            clock as _,
            catalog,
            Some(Arc::clone(&claude)),
        );
        Arc::new(EngineSwitch::new(claude, Some(acp), models))
    }
}

#[tokio::test]
pub(crate) async fn room_target_routes_validate_pinning_and_report_badges() {
    let app = TestApp::new().await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.state.runners().heard("box");

    let db = Database::connect(&app.url).await.unwrap();
    let api_room = db.rooms().create("API", app.clock_now()).await.unwrap();
    let helper = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("helper").unwrap(),
                name: "Helper".to_owned(),
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let agent_room = helper.dm_room_id.unwrap();

    // Unauthenticated requests are 401 when auth is enforced.
    assert_eq!(
        app.call(Call::get(&paths::room_target(api_room_id(api_room.id))))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .json(&json!({ "target": "auto" })),
        )
        .await
        .status,
        401
    );

    let session = app.sign_in().await;

    // 400 on invalid room id, 404 on unknown room.
    assert_eq!(
        app.call(Call::get("/api/rooms/0/target").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::get("/api/rooms/abc/target").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::get("/api/rooms/999/target").token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post("/api/rooms/0/target")
                .token(&session)
                .json(&json!({ "target": "auto" })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/rooms/999/target")
                .token(&session)
                .json(&json!({ "target": "auto" })),
        )
        .await
        .status,
        404
    );

    // Main and agent rooms report pinnable: false and refuse pinning with 400.
    let main_page: RoomTargetPage = app
        .call(Call::get(&paths::room_target(api_room_id(RoomId::MAIN))).token(&session))
        .await
        .read_as();
    assert!(!main_page.pinnable);
    assert_eq!(main_page.current.label, "Server");
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(RoomId::MAIN)))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "/work/api" } })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(agent_room)))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "/work/api" } })),
        )
        .await
        .status,
        400
    );

    // Unknown machine or blank cwd are refused with 400.
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "target": { "machine": "ghost", "cwd": "/work/api" } })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "   " } })),
        )
        .await
        .status,
        400
    );

    // Pinning API room to `box` succeeds, sets target badge in state, and emits an event line.
    let pinned_res = app
        .call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "/work/api", "worktree": true } })),
        )
        .await;
    assert_eq!(pinned_res.status, 200, "{}", pinned_res.text);
    let page: RoomTargetPage = pinned_res.read_as();
    assert!(page.pinnable);
    assert_eq!(
        page.target,
        RoomTarget::Pinned(PinnedTarget {
            machine: "box".into(),
            cwd: "/work/api".to_owned(),
            worktree: true,
        })
    );
    assert!(page.current.own);
    assert!(page.current.online);
    assert_eq!(
        page.current.machine.as_ref().map(MachineId::as_str),
        Some("box")
    );
    assert_eq!(page.current.folder.as_deref(), Some("/work/api"));
    assert!(page.current.label.contains("Workstation"));

    let state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(state.room_target, Some(page.current.clone()));
    assert!(
        state
            .chat
            .iter()
            .any(|m| m.event && m.text.contains("Workstation")),
        "{:?}",
        state.chat
    );

    // Issue a hut token, switch target back to auto, and confirm revocation.
    let hut_token = app.issue_hut_token(api_room.id, "box").await;
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &format!("Bearer {}", hut_token.as_str()))
                .json(&ping),
        )
        .await
        .status,
        200
    );
    let reset = app
        .call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "target": "auto" })),
        )
        .await;
    assert_eq!(reset.status, 200);
    assert_eq!(reset.read_as::<RoomTargetPage>().target, RoomTarget::Auto);
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &format!("Bearer {}", hut_token.as_str()))
                .json(&ping),
        )
        .await
        .status,
        401
    );

    // Changing a room target also requires a signed-in device even in Report auth mode.
    let report_app = TestApp::with_mode(AuthMode::Report).await;
    let r_db = Database::connect(&report_app.url).await.unwrap();
    let r_room = r_db
        .rooms()
        .create("Ops", report_app.clock_now())
        .await
        .unwrap();
    assert_eq!(
        report_app
            .call(
                Call::post(&paths::room_target(api_room_id(r_room.id)))
                    .json(&json!({ "target": "auto" })),
            )
            .await
            .status,
        401
    );
}

#[tokio::test]
pub(crate) async fn hut_turn_records_masked_trace_and_trace_route_serves_it() {
    let cli = stub_cli();
    let app = TestApp::with_agent(switch_app(&cli)).await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.state.runners().heard("box");

    let db = Database::connect(&app.url).await.unwrap();
    let api_room = db.rooms().create("Backend", app.clock_now()).await.unwrap();
    let session = app.sign_in().await;

    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "/work/api" } })),
        )
        .await
        .status,
        200
    );

    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "sess-demo-1", "turn": "sess-demo-1:1" }),
    );
    app.runners.answer(
        "box",
        "/sessions/sess-demo-1",
        json!({ "id": "sess-demo-1", "turns": [{ "id": "sess-demo-1:1", "last": "Patched main.rs cleanly." }] }),
    );
    let fake_secret = format!("{}{}", "ghp_", "AbCd1234EfGh5678IjKl9012MnOp3456");
    let sse = |payload: Value| format!("data: {payload}\n\n");
    app.runners.live(&[
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "tool",
                "id": "call-read",
                "turn": "sess-demo-1:1",
                "name": "Read",
                "input": { "file_path": "/work/api/src/main.rs" }
            }
        })),
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "result",
                "id": "call-read",
                "turn": "sess-demo-1:1",
                "error": false
            }
        })),
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "tool",
                "id": "call-edit",
                "turn": "sess-demo-1:1",
                "name": "Edit",
                "input": {
                    "file_path": "/work/api/src/main.rs",
                    "old_string": "let a = 1;",
                    "new_string": "let a = 2;\nlet b = 3;"
                }
            }
        })),
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "result",
                "id": "call-edit",
                "turn": "sess-demo-1:1",
                "error": false
            }
        })),
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "tool",
                "id": "call-bash",
                "turn": "sess-demo-1:1",
                "name": "Bash",
                "input": { "command": format!("GITHUB_TOKEN={fake_secret} cargo test") }
            }
        })),
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "result",
                "id": "call-bash",
                "turn": "sess-demo-1:1",
                "error": false,
                "text": "test result: ok"
            }
        })),
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "text",
                "turn": "sess-demo-1:1",
                "text": "Patched main.rs cleanly."
            }
        })),
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "end",
                "turn": "sess-demo-1:1",
                "outcome": "ok"
            }
        })),
    ]);

    let talk = app
        .call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "text": "Fix main.rs", "room": api_room.id.get() })),
        )
        .await;
    assert_eq!(talk.status, 200, "{}", talk.text);
    app.settle().await;

    let state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    let answer = state
        .chat
        .iter()
        .rev()
        .find(|m| !m.mine && !m.event)
        .expect("assistant reply saved");
    assert_eq!(answer.text, "Patched main.rs cleanly.");
    let summary = answer.trace.expect("trace summary populated");
    assert_eq!(summary.steps, 3);
    assert_eq!(summary.files, 1);
    assert_eq!(summary.added, 2);
    assert_eq!(summary.removed, 1);
    assert_eq!(summary.commands, 1);

    let history: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(
        history
            .chat
            .iter()
            .any(|m| m.id == answer.id && m.trace == Some(summary))
    );

    // Trace route status codes & masking checks.
    assert_eq!(
        app.call(Call::get(&paths::message_trace(answer.id)))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::get("/api/messages/0/trace").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::get("/api/messages/999999/trace").token(&session))
            .await
            .status,
        404
    );

    let trace: MessageTrace = app
        .call(Call::get(&paths::message_trace(answer.id)).token(&session))
        .await
        .read_as();
    assert_eq!(trace.message, answer.id);
    assert_eq!(trace.summary, summary);
    let rendered = serde_json::to_string(&trace).unwrap();
    assert!(!rendered.contains(&fake_secret), "{rendered}");
    assert!(rendered.contains("[secret: ghp_"), "{rendered}");

    // Token was passed only in the runner `POST /sessions` request, and `kind: "room"` was set.
    let opens = app.runners.requests_to("/sessions");
    assert_ne!(opens.len(), 0);
    let body = opens[0].body.as_ref().unwrap();
    assert_eq!(body.get("kind").and_then(Value::as_str), Some("room"));
    assert_eq!(
        body.get("room").and_then(Value::as_i64),
        Some(api_room.id.get())
    );
    assert!(body.get("token").and_then(Value::as_str).is_some());
}

#[tokio::test]
pub(crate) async fn offline_hut_holds_messages_until_server_once_or_reconnect_and_alerts_main_after_hour()
 {
    let app = TestApp::new().await;
    // Pin the clock and clear default daily routines (08:30 / 21:30) so a routine cannot fire
    // during the +61m tick and drain Main's newly queued hut alert before the assertion below.
    app.clock.set("2026-11-24T12:00:00Z".parse().unwrap());
    app.state
        .routines()
        .unwrap()
        .set(Some(&[]), None)
        .await
        .unwrap();
    // Register `box` without `heard("box")` so it starts offline.
    app.runners.on(&[("box", "Workstation", "tok-box")]);

    let db = Database::connect(&app.url).await.unwrap();
    let api_room = db.rooms().create("API", app.clock_now()).await.unwrap();
    let session = app.sign_in().await;

    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "/work/api" } })),
        )
        .await
        .status,
        200
    );

    // Send user message while hut is offline -> held in TurnMark::Waiting, NOT answered silently.
    app.assistant.answers(&[], Some("Server reply."));
    let talk = app
        .call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "text": "Run migrations", "room": api_room.id.get() })),
        )
        .await;
    assert_eq!(talk.status, 200);
    app.settle().await;
    assert!(
        app.assistant.turns().is_empty(),
        "must not fall back silently"
    );
    assert!(
        db.messages()
            .has_marked_in_room(api_room.id, TurnMark::Waiting)
            .await
            .unwrap()
    );

    let state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(
        state
            .room_target
            .as_ref()
            .is_some_and(|b| !b.online && b.waiting)
    );

    // Owner taps "Answer from the server this time" (`serverOnce: true`).
    let once = app
        .call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "serverOnce": true })),
        )
        .await;
    assert_eq!(once.status, 200);
    let once_page: RoomTargetPage = once.read_as();
    assert!(!once_page.current.waiting);
    app.settle().await;
    assert_eq!(app.assistant.turns().len(), 1);
    let after: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(
        after
            .chat
            .iter()
            .any(|m| !m.mine && m.text == "Server reply.")
    );
    // Target stays pinned to `box`, and `waiting` stays false after serverOnce settles.
    assert_eq!(
        after
            .room_target
            .as_ref()
            .and_then(|b| b.machine.as_ref().map(MachineId::as_str)),
        Some("box")
    );
    assert!(
        after
            .room_target
            .as_ref()
            .is_some_and(|b| !b.online && !b.waiting)
    );

    // Unattended event on offline hut stays queued and alerts Main once after 1 hour.
    app.state
        .wake()
        .event(api_room.id, "routine", "Check CI health")
        .await
        .unwrap();
    app.state.wake().tick().await.unwrap();
    app.settle().await;
    assert_eq!(db.events().waiting(api_room.id, 10).await.unwrap().len(), 1);

    app.advance_minutes(61);
    app.state.wake().tick().await.unwrap();
    // Offline-hut event was queued in Main; advancing past `BATCH` (90s) wakes Main with it.
    assert!(
        db.events()
            .waiting(RoomId::MAIN, 10)
            .await
            .unwrap()
            .iter()
            .any(|e| e.kind == "hut" && e.text.contains("Workstation")),
        "expected hut alert event queued in Main"
    );
    app.advance_minutes(2);
    app.state.wake().tick().await.unwrap();
    app.settle().await;
    let refreshed = app.sign_in().await;
    let main_chat: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!("room={}", RoomId::MAIN.get()))
                .token(&refreshed),
        )
        .await
        .read_as();
    let alerted = app
        .assistant
        .turns()
        .iter()
        .any(|t| t.said.text.contains("Workstation") || t.said.text.contains("waiting"))
        || main_chat
            .chat
            .iter()
            .any(|m| m.text.contains("Workstation"));
    assert!(alerted, "expected Main alert after 1h unattended wait");
}

#[tokio::test]
pub(crate) async fn mcp_hut_authenticates_pulls_files_refuses_secrets_and_revokes_on_forget() {
    let app = TestApp::new().await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.state.runners().heard("box");

    // GET /mcp/hut -> 405 Method Not Allowed.
    assert_eq!(app.send(get(paths::MCP_HUT)).await.status(), 405);

    // Missing or wrong bearer -> 401.
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    assert_eq!(
        app.call(Call::post(paths::MCP_HUT).json(&ping))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", "Bearer wrong-token")
                .json(&ping),
        )
        .await
        .status,
        401
    );

    // Pair a runner `"lap"` and issue a hut token for a room.
    let session = app.sign_in().await;
    let code: RunnerCode = app
        .call(Call::post(paths::RUNNER_CODES).token(&session))
        .await
        .read_as();
    let paired: PairedRunner = app
        .call(Call::post(paths::RUNNER_PAIR).json(&json!({
            "code": code.code,
            "name": "lap",
            "url": "",
            "place": "Laptop",
            "platform": "linux",
            "version": "1.4.0",
        })))
        .await
        .read_as();
    assert_ne!(paired.token, "");

    let db = Database::connect(&app.url).await.unwrap();
    let room = db.rooms().create("Work", app.clock_now()).await.unwrap();
    let token = app.issue_hut_token(room.id, "lap").await;
    let bearer = format!("Bearer {}", token.as_str());

    // 200 ping & initialize; 202 notification; 400 invalid JSON; 413 oversized body.
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &bearer)
                .json(&ping),
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &bearer)
                .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
        )
        .await
        .status,
        202
    );
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &bearer)
                .raw("{bad-json"),
        )
        .await
        .status,
        400
    );
    let huge = json!({ "jsonrpc": "2.0", "id": 1, "method": "x".repeat(3 * 1024 * 1024) });
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &bearer)
                .json(&huge),
        )
        .await
        .status,
        413
    );

    // Use a `box` hut token for `send_file` pulling a non-secret file via FakeRunner.
    let box_token = app.issue_hut_token(room.id, "box").await;
    let box_bearer = format!("Bearer {}", box_token.as_str());
    app.runners.answer(
        "box",
        "/files?",
        json!({
            "path": "/work/api/chart.txt",
            "size": 11,
            "mtime": Timestamp::now().to_string(),
        }),
    );
    app.runners.file("/work/api/chart.txt", b"hello chart");

    let ok_call: RpcResponse = app
        .call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &box_bearer)
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 9,
                    "method": "tools/call",
                    "params": {
                        "name": "send_file",
                        "arguments": { "path": "/work/api/chart.txt" }
                    }
                })),
        )
        .await
        .read_as();
    let ok_res: CallToolResult = serde_json::from_value(ok_call.result.unwrap()).unwrap();
    assert_ne!(ok_res.is_error, Some(true), "{}", text(&ok_res));
    assert!(text(&ok_res).contains("chart.txt"), "{}", text(&ok_res));

    // Pulled file was registered in FileStore and is served from GET /uploads/<machine>-<hex>/<name>.
    let subdir = std::fs::read_dir(app.state.uploads().dir())
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| entry.file_name().to_string_lossy().starts_with("box-"))
        .expect("pulled upload directory exists");
    let rel = format!("{}/chart.txt", subdir.file_name().to_string_lossy());
    assert!(db.files().by_stored_name(&rel).await.unwrap().is_some());
    let served = app
        .call(Call::get(&opensecond_core::upload::url_of(&rel)).token(&session))
        .await;
    assert_eq!(served.status, 200);
    assert_eq!(served.text, "hello chart");

    // Refuses relative, `..`, hidden, and sensitive paths without hitting runner download.
    for bad in [
        "chart.txt",
        "/work/api/../secret.txt",
        "/work/api/.hidden/note.txt",
        "/work/api/.env",
    ] {
        let refused_rpc: RpcResponse = app
            .call(
                Call::post(paths::MCP_HUT)
                    .header("authorization", &box_bearer)
                    .json(&json!({
                        "jsonrpc": "2.0",
                        "id": 10,
                        "method": "tools/call",
                        "params": {
                            "name": "send_file",
                            "arguments": { "path": bad }
                        }
                    })),
            )
            .await
            .read_as();
        let res: CallToolResult = serde_json::from_value(refused_rpc.result.unwrap()).unwrap();
        assert_eq!(res.is_error, Some(true), "expected refusal for {bad}");
    }

    // Forgetting runner `"lap"` revokes `"lap"`'s hut token immediately.
    let del = app
        .call(Call::delete("/api/runners/lap").token(&session))
        .await;
    assert_eq!(
        del.status,
        200,
        "{}: {:?}",
        del.status,
        del.read_as::<ErrorBody>()
    );
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &bearer)
                .json(&ping),
        )
        .await
        .status,
        401
    );
}

#[tokio::test]
pub(crate) async fn active_turn_on_server_or_online_hut_never_sets_waiting_badge() {
    let app = TestApp::new().await;
    app.runners.on(&[
        ("box", "Workstation", "tok-box"),
        ("lap", "Laptop", "tok-lap"),
    ]);
    app.state.runners().heard("box");

    let db = Database::connect(&app.url).await.unwrap();
    let api_room = db.rooms().create("API", app.clock_now()).await.unwrap();
    let offline_room = db.rooms().create("Offline", app.clock_now()).await.unwrap();
    let session = app.sign_in().await;

    // Simulate an active turn on Server (user message marked TurnMark::Waiting).
    let main_msg = db
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Working on server".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    db.messages()
        .mark_turns(&[main_msg.id], Some(TurnMark::Waiting))
        .await
        .unwrap();

    let main_state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", RoomId::MAIN.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(main_state.room_target, Some(TargetBadge::server()));
    let main_page: RoomTargetPage = app
        .call(Call::get(&paths::room_target(api_room_id(RoomId::MAIN))).token(&session))
        .await
        .read_as();
    assert_eq!(main_page.current, TargetBadge::server());

    // Pin `api_room` to online `box` and mark a TurnMark::Waiting message.
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "/work/api" } })),
        )
        .await
        .status,
        200
    );
    let box_msg = db
        .messages()
        .append(
            NewMessage {
                room: api_room.id,
                author: Author::User,
                text: "Working on online hut".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    db.messages()
        .mark_turns(&[box_msg.id], Some(TurnMark::Waiting))
        .await
        .unwrap();

    let box_state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(box_state.room_target.as_ref().is_some_and(|b| {
        b.machine.as_ref().map(MachineId::as_str) == Some("box") && b.online && !b.waiting
    }));
    let box_page: RoomTargetPage = app
        .call(Call::get(&paths::room_target(api_room_id(api_room.id))).token(&session))
        .await
        .read_as();
    assert!(
        box_page.current.machine.as_ref().map(MachineId::as_str) == Some("box")
            && box_page.current.online
            && !box_page.current.waiting
    );

    // Offline hut holds TurnMark::Waiting with waiting=true, then drains cleanly on reconnect.
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(offline_room.id)))
                .token(&session)
                .json(&json!({ "target": { "machine": "lap", "cwd": "/work/lap" } })),
        )
        .await
        .status,
        200
    );
    app.assistant.answers(&[], Some("Drained."));
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "text": "Run tests", "room": offline_room.id.get() })),
        )
        .await
        .status,
        200
    );
    app.settle().await;
    assert!(
        db.messages()
            .has_marked_in_room(offline_room.id, TurnMark::Waiting)
            .await
            .unwrap()
    );
    let offline_state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", offline_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(
        offline_state
            .room_target
            .as_ref()
            .is_some_and(|b| !b.online && b.waiting)
    );

    app.state.runners().heard("lap");
    app.state.talk().drain_waiting(offline_room.id).await;
    app.settle().await;
    assert!(
        !db.messages()
            .has_marked_in_room(offline_room.id, TurnMark::Waiting)
            .await
            .unwrap()
    );
    let drained_state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", offline_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(
        drained_state
            .room_target
            .as_ref()
            .is_some_and(|b| b.online && !b.waiting)
    );
}

#[tokio::test]
pub(crate) async fn reply_files_on_hut_pulls_safe_files_dedupes_and_respects_server_once() {
    let app = TestApp::new().await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.state.runners().heard("box");

    let db = Database::connect(&app.url).await.unwrap();
    let api_room = db.rooms().create("API", app.clock_now()).await.unwrap();
    let session = app.sign_in().await;

    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "/work/api" } })),
        )
        .await
        .status,
        200
    );

    app.runners.answer(
        "box",
        "/files?",
        json!({
            "path": "/work/api/report.md",
            "size": 12,
            "mtime": Timestamp::now().to_string(),
        }),
    );
    app.runners.file("/work/api/report.md", b"# Hut report");

    // 1. Reply on hut-pinned room pulls valid path, strips it, and leaves hidden path untouched.
    app.assistant.answers(
        &[],
        Some("Built report.\n\nFiles: /work/api/report.md, /work/api/.env"),
    );
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "text": "Build report", "room": api_room.id.get() })),
        )
        .await
        .status,
        200
    );
    app.settle().await;

    let state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    let reply = state.chat.last().unwrap();
    assert_eq!(reply.text, "Built report.\n\nFiles: /work/api/.env");
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].name, "report.md");
    let served = app
        .call(Call::get(&reply.files[0].url).token(&session))
        .await;
    assert_eq!(served.status, 200);
    assert_eq!(served.text, "# Hut report");
    assert!(
        !app.runners
            .requests_to("/files?")
            .iter()
            .any(|req| req.path.contains(".env")),
        "hidden path must never be requested from runner"
    );

    // 2. `/mcp/hut` `send_file` followed by `Files:` for the same remote file deduplicates.
    let box_token = app.issue_hut_token(api_room.id, "box").await;
    let box_bearer = format!("Bearer {}", box_token.as_str());
    let mcp_res: RpcResponse = app
        .call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &box_bearer)
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {
                        "name": "send_file",
                        "arguments": { "path": "/work/api/report.md" }
                    }
                })),
        )
        .await
        .read_as();
    let call_res: CallToolResult = serde_json::from_value(mcp_res.result.unwrap()).unwrap();
    assert_ne!(call_res.is_error, Some(true), "{}", text(&call_res));

    app.assistant
        .answers(&[], Some("All set.\n\nFiles: /work/api/report.md"));
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "text": "Send again", "room": api_room.id.get() })),
        )
        .await
        .status,
        200
    );
    app.settle().await;

    let state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    let reply = state.chat.last().unwrap();
    assert_eq!(reply.text, "All set.");
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].name, "report.md");

    // 3. `serverOnce` turn resolves `Files:` locally without hitting the runner.
    let local_dir = tempfile::Builder::new()
        .prefix("send-file-")
        .tempdir()
        .unwrap();
    let local_file = local_dir.path().join("local.txt");
    std::fs::write(&local_file, b"on server").unwrap();

    assert_eq!(
        app.call(
            Call::post(&paths::room_target(api_room_id(api_room.id)))
                .token(&session)
                .json(&json!({ "serverOnce": true })),
        )
        .await
        .status,
        200
    );
    let before_files_reqs = app.runners.requests_to("/files?").len();
    app.assistant.answers(
        &[],
        Some(&format!("Local answer.\n\nFiles: {}", local_file.display())),
    );
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "text": "Answer locally", "room": api_room.id.get() })),
        )
        .await
        .status,
        200
    );
    app.settle().await;

    let state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    let reply = state.chat.last().unwrap();
    assert_eq!(reply.text, "Local answer.");
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].name, "local.txt");
    assert_eq!(
        app.runners.requests_to("/files?").len(),
        before_files_reqs,
        "serverOnce turn must not pull from runner"
    );
}
