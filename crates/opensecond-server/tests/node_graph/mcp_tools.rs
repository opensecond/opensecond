use opensecond_api::paths;
use opensecond_core::RoomId;
use opensecond_core::task::{Owner, TaskId, Who};
use opensecond_db::{Database, NewTask};
use serde_json::{Value, json};

use crate::common::{Call, text};
use crate::fake_cli::{FakeCli, init, is_user};
use crate::support::{append_user_message, branch_thread, create_room, mcp_tool_names};
use crate::worker_common::{WORKER, until_ended, worker_app, worker_tool};

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "covers full MCP node tool matrix")]
async fn mcp_node_tools_enforce_read_permissions_resolve_refs_and_respect_around() {
    let cli = FakeCli::new(|_, _| Vec::new());
    let app = worker_app(&cli).await;
    let session = app.sign_in().await;

    let work = create_room(&app, "Work").await;
    let other = create_room(&app, "Other").await;
    let child = branch_thread(
        &app,
        &session,
        work.id,
        "Kick off child",
        "Child work",
        false,
    )
    .await;
    let child_id = RoomId::new(child.room.get());
    let other_child = branch_thread(
        &app,
        &session,
        other.id,
        "Kick off other",
        "Other work",
        false,
    )
    .await;
    let other_child_id = RoomId::new(other_child.room.get());

    // Populate multiple messages in child to verify `around` and `limit`.
    let m1 = append_user_message(&app, child_id, "step one").await;
    let m2 = append_user_message(&app, child_id, "step two").await;
    let _m3 = append_user_message(&app, child_id, "step three").await;
    let unrelated = append_user_message(&app, other.id, "belongs to other room").await;

    // `/mcp/opensecond` for a room exposes all 4 node tools; family room gets none.
    let main_tok = app.state.agent_tokens().for_room(RoomId::MAIN).unwrap();
    let tools = mcp_tool_names(&app, paths::MCP_ROOM, main_tok.as_str()).await;
    for tool in ["card_set", "link_set", "link_drop", "node_read"] {
        assert!(tools.iter().any(|t| t == tool), "missing {tool}: {tools:?}");
    }
    let family_room = app
        .state
        .family()
        .store()
        .home_room("sam", app.clock_now())
        .await
        .unwrap();
    let fam_tok = app.state.agent_tokens().for_room(family_room.id).unwrap();
    let fam_res = app
        .call(
            Call::post(paths::MCP_ROOM)
                .header("authorization", &format!("Bearer {}", fam_tok.as_str()))
                .header("accept", "application/json, text/event-stream")
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} })),
        )
        .await;
    assert_eq!(fam_res.status, 501, "{}", fam_res.text);

    // Child can set its own card via `card_set` using its room token.
    let set_card = app
        .call_tool_in(
            child_id,
            "card_set",
            json!({ "summary": "Child card interface: GET /v2/items" }),
        )
        .await;
    assert_ne!(set_card.is_error, Some(true), "{}", text(&set_card));

    // Read permission matrix:
    // - Child -> ancestor Work & Main: allowed (by name and "main").
    // - Work -> descendant Child (by task key e.g. T-1): allowed.
    // - Work -> unlinked sibling Other / Other child: refused.
    assert_ne!(
        app.call_tool_in(child_id, "node_read", json!({ "target": "main" }))
            .await
            .is_error,
        Some(true)
    );
    let read_child = app
        .call_tool_in(
            work.id,
            "node_read",
            json!({ "target": child.key, "around": m2.get(), "limit": 2 }),
        )
        .await;
    assert_ne!(read_child.is_error, Some(true), "{}", text(&read_child));
    let read_json: Value = serde_json::from_str(text(&read_child)).unwrap();
    assert_eq!(
        read_json["card"].as_str(),
        Some("Child card interface: GET /v2/items")
    );
    assert_eq!(read_json["messages"].as_array().unwrap().len(), 2);

    // Cross-room `around` message id is refused.
    let bad_around = app
        .call_tool_in(
            work.id,
            "node_read",
            json!({ "target": child_id.get().to_string(), "around": unrelated.get() }),
        )
        .await;
    assert_eq!(bad_around.is_error, Some(true));
    assert_ne!(m1, m2);

    // Unlinked read is refused until linked, and refused again once dropped.
    assert_eq!(
        app.call_tool_in(
            work.id,
            "node_read",
            json!({ "target": other_child_id.get().to_string() }),
        )
        .await
        .is_error,
        Some(true)
    );
    assert_ne!(
        app.call_tool_in(
            work.id,
            "link_set",
            json!({ "to": other_child.key, "kind": "relates_to", "note": "Shared contract" }),
        )
        .await
        .is_error,
        Some(true)
    );
    assert_ne!(
        app.call_tool_in(work.id, "node_read", json!({ "target": other_child.key }))
            .await
            .is_error,
        Some(true)
    );
    assert_ne!(
        app.call_tool_in(
            work.id,
            "link_drop",
            json!({ "to": other_child.key, "kind": "relates_to" }),
        )
        .await
        .is_error,
        Some(true)
    );
    assert_eq!(
        app.call_tool_in(work.id, "node_read", json!({ "target": other_child.key }))
            .await
            .is_error,
        Some(true)
    );

    // Isolated family room cannot be read even from Main.
    assert_eq!(
        app.call_tool(
            "node_read",
            json!({ "target": family_room.id.get().to_string() }),
        )
        .await
        .is_error,
        Some(true)
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies threaded and legacy worker MCP node scoping"
)]
async fn worker_mcp_exposes_node_tools_and_blocks_legacy_task_from_mutating_main() {
    let held_cli = FakeCli::new(|_, line| {
        if is_user(line) {
            vec![init("s-hold")]
        } else {
            Vec::new()
        }
    });
    let app = worker_app(&held_cli).await;
    let session = app.sign_in().await;
    let work = create_room(&app, "Work").await;
    let peer = create_room(&app, "Peer").await;

    // Task WITH a thread room: `/mcp/worker` has node tools scoped to the thread room.
    let branched = branch_thread(
        &app,
        &session,
        work.id,
        "Run worker",
        "Threaded worker",
        true,
    )
    .await;
    let threaded_task = TaskId::new(branched.task.get());
    crate::fake_cli::until(|| app.state.workers().is_running(threaded_task)).await;
    let worker_tok = app.state.worker_tokens().for_task(threaded_task).unwrap();
    let names = mcp_tool_names(&app, WORKER, worker_tok.as_str()).await;
    for tool in ["card_set", "link_set", "link_drop", "node_read"] {
        assert!(names.iter().any(|t| t == tool), "missing {tool}: {names:?}");
    }

    let ok_card = worker_tool(
        &app,
        threaded_task,
        "card_set",
        json!({ "summary": "Worker checkpoint ready" }),
    )
    .await;
    assert_ne!(ok_card.is_error, Some(true), "{}", text(&ok_card));
    let thread_card = app
        .state
        .nodes()
        .card(RoomId::new(branched.room.get()))
        .await
        .unwrap();
    assert_eq!(
        thread_card.card.as_ref().map(|c| c.summary.as_str()),
        Some("Worker checkpoint ready")
    );
    assert!(
        app.state
            .nodes()
            .card(RoomId::MAIN)
            .await
            .unwrap()
            .card
            .is_none()
    );

    let ok_link = worker_tool(
        &app,
        threaded_task,
        "link_set",
        json!({ "to": peer.id.get().to_string(), "kind": "informs" }),
    )
    .await;
    assert_ne!(ok_link.is_error, Some(true), "{}", text(&ok_link));

    // A task made without a branch still owns its Scope (ADR 0045): its worker's card goes
    // there, never to Main.
    let plain = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Plain task".to_owned(),
                body: Some("Plain body".to_owned()),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state.workers().start(plain.id, None).await.unwrap();
    crate::fake_cli::until(|| app.state.workers().is_running(plain.id)).await;
    let written = worker_tool(
        &app,
        plain.id,
        "card_set",
        json!({ "summary": "Its own Scope's card" }),
    )
    .await;
    assert_ne!(written.is_error, Some(true), "{}", text(&written));
    let plain_scope = Database::connect(&app.url)
        .await
        .unwrap()
        .rooms()
        .of_task(plain.id)
        .await
        .unwrap()
        .expect("every task owns a Scope");
    assert_eq!(
        app.state
            .nodes()
            .card(plain_scope.id)
            .await
            .unwrap()
            .card
            .map(|c| c.summary),
        Some("Its own Scope's card".to_owned())
    );
    assert!(
        app.state
            .nodes()
            .card(RoomId::MAIN)
            .await
            .unwrap()
            .card
            .is_none()
    );

    let _ = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "interrupt": true, "room": branched.room.get() })),
        )
        .await;
    let _ = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "interrupt": true, "room": RoomId::MAIN.get() })),
        )
        .await;
    app.state.tasks().stop_worker(threaded_task).await.unwrap();
    app.state.tasks().stop_worker(plain.id).await.unwrap();
    until_ended(&app, threaded_task).await;
    until_ended(&app, plain.id).await;
}
