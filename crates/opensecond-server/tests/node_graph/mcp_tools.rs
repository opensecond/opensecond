use opensecond_api::paths;
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, text};
use crate::support::{append_user_message, branch_thread, create_room, mcp_tool_names};

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "covers full MCP node tool matrix")]
async fn mcp_node_tools_enforce_read_permissions_resolve_refs_and_respect_around() {
    let app = TestApp::new().await;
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
    let main_tok = app.issue_room_token(RoomId::MAIN).await;
    let tools = mcp_tool_names(&app, paths::MCP_ROOM, main_tok.as_str()).await;
    for tool in ["card_set", "link_set", "link_drop", "node_read"] {
        assert!(tools.iter().any(|t| t == tool), "missing {tool}: {tools:?}");
    }
    let family_room = app
        .state
        .family()
        .unwrap()
        .store()
        .home_room("sam", app.clock_now())
        .await
        .unwrap();
    let fam_tok = app.issue_room_token(family_room.id).await;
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
async fn runner_mcp_exposes_node_tools_scoped_to_thread_room() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let work = create_room(&app, "Work").await;
    let _peer = create_room(&app, "Peer").await;
    let branched = branch_thread(&app, &session, work.id, "Run task", "Threaded task", false).await;
    let threaded_task = TaskId::new(branched.task.get());
    let sid = "r-00de001122334455";
    let runner_tok = app.issue_runner_token(threaded_task, sid, "box").await;
    let list_res = app
        .call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {}", runner_tok.as_str()))
                .header("x-opensecond-session", sid)
                .header("x-opensecond-thread", &branched.room.get().to_string())
                .header("accept", "application/json, text/event-stream")
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} })),
        )
        .await;
    assert_eq!(list_res.status, 200, "{}", list_res.text);
    let rpc: opensecond_api::mcp::RpcResponse = list_res.read_as();
    let names: Vec<String> = rpc.result.unwrap()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    for tool in ["card_set", "link_set", "link_drop", "node_read"] {
        assert!(names.iter().any(|t| t == tool), "missing {tool}: {names:?}");
    }
    assert!(
        app.state
            .nodes()
            .card(RoomId::MAIN)
            .await
            .unwrap()
            .card
            .is_none()
    );
}
