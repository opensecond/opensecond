use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_api::room_target::{RoomTarget, RoomTargetPage};
use opensecond_api::state::State;
use opensecond_api::task_thread::BranchTaskReply;
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use opensecond_server::services::ember_model::{ModelChoice, Provider};
use serde_json::{Value, json};

use crate::common::{Call, text};
use crate::support::{api_room_id, create_room, send_room_turn, setup_box, thread_app, wait_until};
use crate::worker_common::until_ended;

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end inheritance integration test"
)]
async fn thread_inherits_model_and_target_main_thread_is_pinnable_and_wake_skips_threads() {
    let app = thread_app(None, true).await;
    setup_box(&app, true).await;
    let session = app.sign_in().await;
    let api_room = create_room(&app, "API").await;

    // Pin target and custom model on parent API room.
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
    app.state
        .ember_models()
        .set_room_target(
            RoomId::new(api_room.id.get()),
            &ModelChoice {
                provider: Provider::Gemini,
                model: "gemini-neon".to_owned(),
                account: None,
            },
        )
        .await
        .unwrap();

    let anchor = send_room_turn(&app, &session, api_room.id, "Inherit settings check").await;
    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor.id))
                .token(&session)
                .json(&json!({ "title": "Inherited task", "start": false })),
        )
        .await
        .read_as();

    // Thread inherits pinned target (`own: false`) and model (`own: false`).
    let target_page: RoomTargetPage = app
        .call(Call::get(&paths::room_target(branched.room)).token(&session))
        .await
        .read_as();
    assert_eq!(target_page.target, RoomTarget::Auto);
    assert!(target_page.pinnable);
    assert!(!target_page.current.own);
    assert_eq!(
        target_page
            .current
            .machine
            .as_ref()
            .map(opensecond_api::ids::MachineId::as_str),
        Some("box")
    );
    assert_eq!(target_page.current.folder.as_deref(), Some("/work/api"));

    let thread_state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    let (choice, own) = app
        .state
        .ember_models()
        .of(RoomId::new(branched.room.get()))
        .await
        .unwrap()
        .expect("inherited model choice");
    assert_eq!(choice.provider, Provider::Gemini);
    assert_eq!(choice.model, "gemini-neon");
    assert!(!own);

    // Model status list excludes task threads.
    let statuses = app.state.ember_models().room_statuses().await.unwrap();
    assert!(!statuses.iter().any(|r| r.room.get() == branched.room.get()));

    // A task thread branched from Main is pinnable even though Main itself is not.
    let main_anchor = send_room_turn(&app, &session, RoomId::MAIN, "Main message to branch").await;
    let main_branch: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(main_anchor.id))
                .token(&session)
                .json(&json!({ "title": "Main branch task", "start": false })),
        )
        .await
        .read_as();
    let main_thread_target: RoomTargetPage = app
        .call(Call::get(&paths::room_target(main_branch.room)).token(&session))
        .await
        .read_as();
    assert!(main_thread_target.pinnable);
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(main_branch.room))
                .token(&session)
                .json(&json!({ "target": { "machine": "box", "cwd": "/work/main" } })),
        )
        .await
        .status,
        200
    );

    // WakeService::tick skips task thread rooms.
    let before_wake_len = thread_state.chat.len();
    app.state.wake().tick().await.unwrap();
    let after_wake: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(after_wake.chat.len(), before_wake_len);
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "end-to-end integration test")]
async fn hut_worker_refuses_offline_wakes_on_reconnect_and_uses_mcp_hut() {
    let app = thread_app(None, false).await;
    setup_box(&app, false).await;
    let session = app.sign_in().await;
    let api_room = create_room(&app, "API").await;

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

    let anchor = send_room_turn(&app, &session, api_room.id, "Run checks on box").await;
    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor.id))
                .token(&session)
                .json(&json!({ "title": "Box worker task", "start": true })),
        )
        .await
        .read_as();
    let task = TaskId::new(branched.task.get());

    // Offline hut must NOT fall back silently to server.
    app.settle().await;
    assert!(!app.state.workers().is_running(task));
    assert_eq!(app.runners.requests_to("/sessions").len(), 0);

    // Prepare FakeRunner responses + reconnect `box` -> `wake_for_hut` runs the waiting hut worker.
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "sess-hut-1", "turn": "sess-hut-1:1" }),
    );
    app.runners.answer(
        "box",
        "/sessions/sess-hut-1",
        json!({
            "id": "sess-hut-1",
            "turns": [{ "id": "sess-hut-1:1", "outcome": "completed", "last": "Hut worker completed checks." }]
        }),
    );
    let sse = |payload: Value| format!("data: {payload}\n\n");
    app.runners.live(&[
        &sse(json!({
            "type": "step",
            "step": {
                "kind": "tool",
                "id": "c1",
                "turn": "sess-hut-1:1",
                "name": "Read",
                "input": { "file_path": "/work/api/lib.rs" }
            }
        })),
        &sse(json!({
            "type": "step",
            "step": { "kind": "result", "id": "c1", "turn": "sess-hut-1:1", "error": false }
        })),
        &sse(json!({
            "type": "step",
            "step": { "kind": "text", "turn": "sess-hut-1:1", "text": "Hut worker completed checks." }
        })),
        &sse(json!({
            "type": "step",
            "step": { "kind": "end", "turn": "sess-hut-1:1", "outcome": "ok" }
        })),
    ]);

    app.state.runners().heard("box");
    app.state.workers().wake_for_hut("box").await.unwrap();

    wait_until("hut worker opens runner session and finishes", || async {
        !app.runners.requests_to("/sessions").is_empty() && !app.state.workers().is_running(task)
    })
    .await;
    until_ended(&app, task).await;

    let open_req = &app.runners.requests_to("/sessions")[0];
    let open_body = open_req.body.as_ref().unwrap();
    assert_eq!(open_body.get("kind").and_then(Value::as_str), Some("room"));
    assert_eq!(
        open_body.get("room").and_then(Value::as_i64),
        Some(branched.room.get())
    );

    let thread_state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(
        thread_state
            .chat
            .iter()
            .any(|m| !m.mine && !m.event && m.text.contains("Hut worker completed checks"))
    );

    // `/mcp/hut` for a task thread room exposes worker tools (task_note, task_done, send_file)
    // scoped to `ctx.worker == Some(task)`.
    let hut_token = app
        .state
        .hut_tokens()
        .issue(RoomId::new(branched.room.get()), "box")
        .unwrap();
    let bearer = format!("Bearer {}", hut_token.as_str());
    let list_rpc: RpcResponse = app
        .call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &bearer)
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} })),
        )
        .await
        .read_as();
    let tool_names: Vec<String> = list_rpc.result.unwrap()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    for expected in ["task_note", "task_done", "send_file"] {
        assert!(
            tool_names.iter().any(|n| n == expected),
            "missing {expected} in {tool_names:?}"
        );
    }

    let note_rpc: RpcResponse = app
        .call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &bearer)
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "task_note",
                        "arguments": { "task": branched.task.get(), "text": "Verified on Workstation hut" }
                    }
                })),
        )
        .await
        .read_as();
    let note_res: CallToolResult = serde_json::from_value(note_rpc.result.unwrap()).unwrap();
    assert_ne!(note_res.is_error, Some(true), "{}", text(&note_res));
    let history = app.state.tasks().history_of(task).await.unwrap();
    assert!(
        history
            .iter()
            .any(|h| h.text.contains("Verified on Workstation hut")),
        "{history:?}"
    );
}
