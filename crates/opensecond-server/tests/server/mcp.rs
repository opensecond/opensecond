//! `POST` [`opensecond_api::paths::MCP_ROOM`]: the MCP endpoint a room's agent session calls, with
//! its room's token.

use axum::body::Body;
use axum::http::{Method, Request};
use http_body_util::BodyExt as _;
use opensecond_api::error::ErrorBody;
use opensecond_api::mcp::{InitializeResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::theme::ThemePage;
use opensecond_core::RoomId;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, text};

/// The endpoint's path.
const MCP: &str = paths::MCP_ROOM;

#[tokio::test]
pub(crate) async fn initialize_then_list_then_call_a_tool() {
    let app = TestApp::new().await;
    let answer = app
        .rpc(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "an agent", "version": "1" }
            }),
        )
        .await;
    assert_eq!(answer.status, 200);
    assert!(
        answer.text.starts_with(r#"{"result":"#),
        "`result` comes first: {}",
        answer.text
    );
    let reply: RpcResponse = answer.read_as();
    assert_eq!((reply.jsonrpc.as_str(), &reply.id), ("2.0", &json!(7)));
    let hello: InitializeResult = serde_json::from_value(reply.result.unwrap()).unwrap();
    assert_eq!(
        hello.protocol_version, "2025-06-18",
        "the client's revision"
    );
    assert_eq!(hello.server_info.name, "opensecond");
    assert_eq!(hello.server_info.version, "1");
    assert!(hello.capabilities.tools.list_changed);

    let newest: InitializeResult = serde_json::from_value(
        app.rpc("initialize", json!({ "protocolVersion": "1999-01-01" }))
            .await
            .read_as::<RpcResponse>()
            .result
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        newest.protocol_version,
        opensecond_api::mcp::PROTOCOL_VERSIONS[0],
        "an unknown revision gets the newest"
    );

    let list: ToolsList = serde_json::from_value(
        app.rpc("tools/list", json!({}))
            .await
            .read_as::<RpcResponse>()
            .result
            .unwrap(),
    )
    .unwrap();
    assert!(
        !list.tools.iter().any(|tool| tool.name == "theme"),
        "theme plugin tool is lazy by default"
    );
    let more = list
        .tools
        .iter()
        .find(|tool| tool.name == "more_tools")
        .expect("more_tools is listed");
    assert!(more.description.contains("theme"), "{}", more.description);
    let theme_info = app
        .call_tool("more_tools", json!({ "name": "theme" }))
        .await;
    assert_ne!(theme_info.is_error, Some(true), "{theme_info:?}");
    let (_, schema_raw) = text(&theme_info)
        .split_once("Arguments (JSON schema): ")
        .expect("more_tools returns theme schema");
    let theme_schema: Value = serde_json::from_str(schema_raw).unwrap();
    assert_eq!(theme_schema["type"], "object");
    for property in [
        "preset",
        "appearance",
        "accent",
        "density",
        "radius",
        "font",
        "contrast",
        "chatStyle",
    ] {
        assert!(
            theme_schema["properties"][property].is_object(),
            "{property}: {theme_schema}"
        );
    }

    let read = app.call_tool("theme", json!({})).await;
    assert_eq!(read.is_error, None);
    let read: Value = serde_json::from_str(text(&read)).unwrap();
    assert_eq!(read["choice"]["preset"], "monochrome");
    assert_eq!(read["aa"], true);

    let changed = app
        .call_tool("theme", json!({ "preset": "green", "appearance": "light" }))
        .await;
    assert_eq!(changed.is_error, None, "{changed:?}");
    let changed: Value = serde_json::from_str(text(&changed)).unwrap();
    assert_eq!(changed["choice"]["preset"], "green");
    assert_eq!(changed["accent"]["light"], "#15803D");

    let session = app.sign_in().await;
    let page: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();
    assert_eq!(page.choice.preset, "green", "the tool changed the theme");
}

#[tokio::test]
pub(crate) async fn the_theme_tool_updates_appearance_options() {
    let app = TestApp::new().await;
    let base = app
        .call_tool("theme", json!({ "preset": "green", "appearance": "light" }))
        .await;
    assert_eq!(base.is_error, None, "{base:?}");

    let styled = app
        .call_tool(
            "theme",
            json!({
                "density": "compact",
                "radius": "sharp",
                "font": "mono",
                "contrast": "high",
                "chatStyle": "bubbles"
            }),
        )
        .await;
    assert_eq!(styled.is_error, None, "{styled:?}");
    let styled: Value = serde_json::from_str(text(&styled)).unwrap();
    assert_eq!(styled["choice"]["preset"], "green");
    assert_eq!(styled["choice"]["appearance"], "light");
    assert_eq!(styled["choice"]["density"], "compact");
    assert_eq!(styled["choice"]["radius"], "sharp");
    assert_eq!(styled["choice"]["font"], "mono");
    assert_eq!(styled["choice"]["contrast"], "high");
    assert_eq!(styled["choice"]["chatStyle"], "bubbles");

    let session = app.sign_in().await;
    let page: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();
    assert_eq!(page.choice.preset, "green");
    assert_eq!(page.choice.density.as_str(), "compact");
    assert_eq!(page.choice.radius.as_str(), "sharp");
    assert_eq!(page.choice.font.as_str(), "mono");
    assert_eq!(page.choice.contrast.as_str(), "high");
    assert_eq!(page.choice.chat_style.as_str(), "bubbles");
}

#[tokio::test]
pub(crate) async fn a_tool_that_isnt_there_or_bad_arguments_are_error_results() {
    let app = TestApp::new().await;
    let missing = app.call_tool("nope", json!({})).await;
    assert_eq!(missing.is_error, Some(true));
    assert_eq!(text(&missing), "MCP error -32602: Tool nope not found");

    for arguments in [
        json!({ "appearance": "dim" }),
        json!({ "preset": 5 }),
        json!({ "density": "tiny" }),
        json!({ "chatStyle": "cards" }),
    ] {
        let bad = app.call_tool("theme", arguments.clone()).await;
        assert_eq!(bad.is_error, Some(true), "{arguments}");
        assert!(
            text(&bad).starts_with(
                "MCP error -32602: Input validation error: Invalid arguments for tool theme: "
            ),
            "{arguments}: {}",
            text(&bad)
        );
    }

    let refused = app.call_tool("theme", json!({ "preset": "pink" })).await;
    assert_eq!(refused.is_error, Some(true));
    assert_eq!(
        text(&refused),
        "preset: one of monochrome, pure-black, liquid-glass, linear, raycast, arc, obsidian, nord, emerald, paper, graphite, blue, teal, green, orange, rose, purple"
    );

    // tools/call without a name is not a call.
    let reply: RpcResponse = app.rpc("tools/call", json!({})).await.read_as();
    assert_eq!(reply.error.unwrap().code, -32602);
}

#[tokio::test]
pub(crate) async fn other_methods_notifications_and_bodies() {
    let app = TestApp::new().await;
    let ping: RpcResponse = app.rpc("ping", json!({})).await.read_as();
    assert_eq!(ping.result, Some(json!({})));

    let unknown = app.rpc("resources/list", json!({})).await;
    assert_eq!(unknown.status, 200);
    assert!(
        unknown
            .text
            .starts_with(r#"{"jsonrpc":"2.0","id":7,"error":"#),
        "{}",
        unknown.text
    );
    let error = unknown.read_as::<RpcResponse>().error.unwrap();
    assert_eq!(
        (error.code, error.message.as_str()),
        (-32601, "Method not found")
    );

    let token = app.issue_room_token(RoomId::MAIN).await;
    let bearer = format!("Bearer {}", token.as_str());
    let notified = app
        .call(
            Call::post(MCP)
                .header("authorization", &bearer)
                .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
        )
        .await;
    assert_eq!(notified.status, 202);
    assert_eq!(notified.text, "");

    for (body, code) in [
        ("{not json", -32700),
        (r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#, -32600),
        (r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#, -32600),
        (r#"{"jsonrpc":"2.0","id":1}"#, -32600),
    ] {
        let answer = app
            .call(Call::post(MCP).header("authorization", &bearer).raw(body))
            .await;
        assert_eq!(answer.status, 400, "{body}");
        let reply: RpcResponse = answer.read_as();
        assert_eq!(reply.error.unwrap().code, code, "{body}");
    }

    let huge = json!({ "jsonrpc": "2.0", "id": 1, "method": "x".repeat(3 * 1024 * 1024) });
    let too_large = app
        .call(Call::post(MCP).header("authorization", &bearer).json(&huge))
        .await;
    assert_eq!(too_large.status, 413);
    assert_eq!(
        too_large.read_as::<RpcResponse>().error.unwrap().code,
        -32600
    );
}

#[tokio::test]
pub(crate) async fn only_a_rooms_agent_token_is_let_in() {
    let app = TestApp::new().await;
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    let session = app.sign_in().await;
    let main = app.issue_room_token(RoomId::MAIN).await;
    assert_eq!(
        app.state
            .execution_tokens()
            .revoke_scope_in_memory(RoomId::MAIN)
            .len(),
        1
    );
    for call in [
        Call::post(MCP).json(&ping),
        Call::post(MCP)
            .header("authorization", "Bearer not-a-token")
            .json(&ping),
        // A device's session is not an agent's.
        Call::post(MCP).token(&session).json(&ping),
        // A token stopped is refused.
        Call::post(MCP)
            .header("authorization", &format!("Bearer {}", main.as_str()))
            .json(&ping),
    ] {
        let refused = app.call(call).await;
        assert_eq!(refused.status, 401);
        assert_eq!(
            refused.read_as::<ErrorBody>(),
            ErrorBody::new("unknown caller")
        );
    }
}

#[tokio::test]
async fn any_other_method_is_405_post_only() {
    let app = TestApp::new().await;
    for method in [Method::GET, Method::PUT, Method::DELETE] {
        // Before the caller is looked at: no token is needed for the refusal.
        let request = Request::builder()
            .method(method.clone())
            .uri(MCP)
            .body(Body::empty())
            .unwrap();
        let response = app.send(request).await;
        assert_eq!(response.status(), 405, "{method}");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({ "error": "POST only" }),
            "{method}"
        );
    }
}

#[tokio::test]
pub(crate) async fn retired_legacy_mcp_room_returns_404_and_schemas_header_still_works() {
    let app = TestApp::new().await;
    let legacy_path = "/mcp/emberhut";
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });

    let refused = app
        .send(
            Request::post(legacy_path)
                .header("content-type", "application/json")
                .body(Body::from(ping.to_string()))
                .unwrap(),
        )
        .await;
    assert_eq!(refused.status(), 404);

    let token = app.issue_room_token(RoomId::MAIN).await;
    let bearer = format!("Bearer {}", token.as_str());
    let retired = app
        .send(
            Request::post(legacy_path)
                .header("content-type", "application/json")
                .header("authorization", &bearer)
                .body(Body::from(ping.to_string()))
                .unwrap(),
        )
        .await;
    assert_eq!(retired.status(), 404);

    let hello = app
        .call(
            Call::post(MCP)
                .header("authorization", &bearer)
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "initialize",
                    "params": { "protocolVersion": "2025-06-18", "capabilities": {} }
                })),
        )
        .await;
    assert_eq!(hello.status, 200, "{}", hello.text);
    let init: InitializeResult =
        serde_json::from_value(hello.read_as::<RpcResponse>().result.unwrap()).unwrap();
    assert_eq!(init.server_info.name, "opensecond");

    let flat = app
        .call(
            Call::post(MCP)
                .header("authorization", &bearer)
                .header(opensecond_server::mcp::flat::FLAT_HEADERS[1], "flat")
                .json(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {} })),
        )
        .await;
    assert_eq!(flat.status, 200, "{}", flat.text);
    let body = flat.read_as::<RpcResponse>().result.unwrap();
    assert!(
        !body.to_string().contains("\"$defs\""),
        "legacy flat schemas header should still flatten schemas: {body}"
    );
}

#[tokio::test]
pub(crate) async fn mcp_room_enforces_disabled_agent_and_stale_fence() {
    use opensecond_core::agents::AgentId;
    use opensecond_core::execution::{
        EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
    };
    use opensecond_core::task::Who;
    use opensecond_db::{Database, NewTask};

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });

    // 403 when the calling agent is disabled.
    assert_eq!(
        app.call(Call::post(paths::AGENTS).token(&session).json(&json!({
            "id": "gate-bot",
            "name": "Gate Bot",
            "principal": "owner",
            "createDmRoom": false
        })))
        .await
        .status,
        200
    );
    let agent_id = AgentId::parse("gate-bot").unwrap();
    let disabled_tok = app
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: opensecond_core::SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: ExecutionLaneKey::Channel {
                    scope_id: RoomId::MAIN,
                    agent_id,
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let db = Database::connect(&app.url).await.unwrap();
    let mut disabled = db
        .agents()
        .get(&AgentId::parse("gate-bot").unwrap())
        .await
        .unwrap()
        .unwrap();
    disabled.enabled = false;
    db.agents()
        .update(&disabled, app.clock_now())
        .await
        .unwrap();
    let forbidden = app
        .call(
            Call::post(MCP)
                .header(
                    "authorization",
                    &format!("Bearer {}", disabled_tok.as_str()),
                )
                .json(&ping),
        )
        .await;
    assert_eq!(forbidden.status, 403, "{}", forbidden.text);

    // 409 when a room token's bound fence lags behind thread_work.fence_token.
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Stale fence room mcp".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();
    let thread_room = db.rooms().of_task(task.id).await.unwrap().unwrap().id;
    let stale_tok = app.issue_room_token(thread_room).await;
    db.tasks().bump_fence_token_for_task(task.id).await.unwrap();
    let conflict = app
        .call(
            Call::post(MCP)
                .header("authorization", &format!("Bearer {}", stale_tok.as_str()))
                .json(&ping),
        )
        .await;
    assert_eq!(conflict.status, 409, "{}", conflict.text);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies standard/flat catalogs and executes all 18 demoted aliases directly and via use_tool"
)]
async fn slimmed_room_tools_demotes_legacy_aliases_and_keeps_direct_and_use_tool_execution() {
    use opensecond_server::mcp::flat::{FLAT_HEADER, MORE_TOOLS, USE_TOOL};

    const DEMOTED: [&str; 18] = [
        "agent_dm",
        "propose_task",
        "session_move",
        "session_read",
        "session_send",
        "session_send_file",
        "session_stop",
        "task",
        "task_ask",
        "task_create",
        "task_done",
        "task_findings",
        "task_note",
        "task_progress",
        "task_stop",
        "task_update",
        "task_work",
        "tasks",
    ];
    const KEPT_EAGER: [&str; 29] = [
        "thread_open",
        "thread_reply",
        "thread_ask",
        "thread_update",
        "thread_read",
        "thread_list",
        "thread_propose",
        "thread_assign",
        "thread_delegate",
        "projects",
        "project_set",
        "area_set",
        "goal_set",
        "room_send",
        "agent_send",
        "rooms",
        "threads",
        "thread_start",
        "thread_send",
        "follow",
        "watch",
        "watch_note",
        "stop_watch",
        "plan_set",
        "plan_step",
        "plan_read",
        "send_file",
        "machines",
        "assistant_account",
    ];

    let app = TestApp::with_dependencies(
        opensecond_server::config::AuthMode::Enforce,
        |dependencies, _| opensecond_server::app::Dependencies {
            task_plans: true,
            ..dependencies
        },
    )
    .await;
    let std_list: ToolsList = serde_json::from_value(
        app.rpc("tools/list", json!({}))
            .await
            .read_as::<RpcResponse>()
            .result
            .unwrap(),
    )
    .unwrap();
    let std_names: Vec<&str> = std_list.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        std_names.iter().filter(|&&n| n == MORE_TOOLS).count(),
        1,
        "expected exactly one more_tools in standard mode"
    );
    assert_eq!(
        std_names.iter().filter(|&&n| n == USE_TOOL).count(),
        1,
        "expected exactly one use_tool in standard mode"
    );
    let std_more_desc = std_list
        .tools
        .iter()
        .find(|t| t.name == MORE_TOOLS)
        .unwrap()
        .description
        .as_str();
    for demoted in DEMOTED {
        assert!(!std_names.contains(&demoted), "{demoted} leaked eagerly");
        assert!(
            std_more_desc.contains(demoted),
            "{demoted} missing from more_tools description"
        );
    }
    for kept in KEPT_EAGER {
        assert!(std_names.contains(&kept), "{kept} missing from eager list");
    }
    for eager_plugin in [
        "recall",
        "facts",
        "fact_set",
        "person_set",
        "fact_drop",
        "calendar",
        "reminders",
        "add_event",
        "add_reminder",
        "notes",
        "note_search",
    ] {
        assert!(
            std_names.contains(&eager_plugin),
            "allowlisted plugin tool {eager_plugin} missing from eager list"
        );
    }
    for lazy_plugin in [
        "theme",
        "health",
        "browser_open",
        "messages_chats",
        "mcp_call",
    ] {
        assert!(
            !std_names.contains(&lazy_plugin),
            "plugin tool {lazy_plugin} leaked eagerly"
        );
        assert!(
            std_more_desc.contains(lazy_plugin),
            "plugin tool {lazy_plugin} missing from more_tools description"
        );
    }

    // Flat mode emits a single more_tools / use_tool pair covering both deferred and overflow tools.
    let token = app.issue_room_token(RoomId::MAIN).await;
    let bearer = format!("Bearer {}", token.as_str());
    let flat_list_resp = app
        .call(
            Call::post(MCP)
                .header("authorization", &bearer)
                .header(FLAT_HEADER, "flat")
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} })),
        )
        .await;
    assert_eq!(flat_list_resp.status, 200, "{}", flat_list_resp.text);
    let flat_list: ToolsList =
        serde_json::from_value(flat_list_resp.read_as::<RpcResponse>().result.unwrap()).unwrap();
    let flat_names: Vec<&str> = flat_list.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(flat_names.iter().filter(|&&n| n == MORE_TOOLS).count(), 1);
    assert_eq!(flat_names.iter().filter(|&&n| n == USE_TOOL).count(), 1);
    let flat_more_desc = flat_list
        .tools
        .iter()
        .find(|t| t.name == MORE_TOOLS)
        .unwrap()
        .description
        .as_str();
    for demoted in DEMOTED {
        assert!(!flat_names.contains(&demoted), "flat leaked {demoted}");
        assert!(
            flat_more_desc.contains(demoted),
            "flat more_tools missing {demoted}"
        );
    }

    // `more_tools` describes every demoted alias in standard mode and flattens schemas in flat mode.
    for demoted in DEMOTED {
        let info = app.call_tool(MORE_TOOLS, json!({ "name": demoted })).await;
        assert_ne!(info.is_error, Some(true), "{demoted}: {info:?}");
        assert!(
            text(&info).starts_with(&format!("{demoted}: "))
                && text(&info).contains("Arguments (JSON schema): "),
            "{demoted}: {}",
            text(&info)
        );
    }
    let flat_ask = app
        .call(
            Call::post(MCP)
                .header("authorization", &bearer)
                .header(FLAT_HEADER, "flat")
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": { "name": MORE_TOOLS, "arguments": { "name": "task_ask" } }
                })),
        )
        .await;
    let flat_ask_res: opensecond_api::mcp::CallToolResult =
        serde_json::from_value(flat_ask.read_as::<RpcResponse>().result.unwrap()).unwrap();
    let flat_schema = text(&flat_ask_res);
    assert!(
        !flat_schema.contains("\"$ref\"")
            && !flat_schema.contains("\"$defs\"")
            && !flat_schema.contains("\"oneOf\"")
            && !flat_schema.contains("\"anyOf\""),
        "flat more_tools schema was not flattened: {flat_schema}"
    );

    // Execute every single demoted alias both directly and through `use_tool`.
    let created_direct = app
        .call_tool(
            "task_create",
            json!({ "title": "Direct legacy", "owner": "assistant" }),
        )
        .await;
    assert_ne!(created_direct.is_error, Some(true), "{created_direct:?}");
    let created_via_use = app
        .call_tool(
            USE_TOOL,
            json!({
                "name": "task_create",
                "arguments": { "title": "UseTool legacy", "owner": "assistant" }
            }),
        )
        .await;
    assert_ne!(created_via_use.is_error, Some(true), "{created_via_use:?}");

    let calls: [(&str, Value, bool); 17] = [
        ("tasks", json!({}), true),
        ("task", json!({ "id": 1 }), true),
        (
            "task_update",
            json!({ "id": 1, "title": "Direct legacy v2" }),
            true,
        ),
        (
            "task_progress",
            json!({ "parent_id": 1, "items": [{ "title": "Step A", "progress": 1, "total": 2 }] }),
            true,
        ),
        ("task_note", json!({ "id": 1, "text": "Legacy note" }), true),
        (
            "task_ask",
            json!({ "id": 1, "action": "Pick one", "question": "Proceed?", "options": ["Yes", "No"] }),
            true,
        ),
        (
            "task_findings",
            json!({ "scan_id": 1, "items": [{ "title": "Finding 1" }] }),
            true,
        ),
        ("task_work", json!({ "id": 2 }), true),
        ("task_stop", json!({ "id": 2 }), true),
        (
            "task_done",
            json!({ "id": 1, "summary": "Completed legacy test" }),
            true,
        ),
        (
            "propose_task",
            json!({ "title": "Legacy proposal", "summary": "Offer a follow-up." }),
            true,
        ),
        ("session_read", json!({ "thread": "r-deadbeef" }), true),
        (
            "session_send",
            json!({ "thread": "r-deadbeef", "message": "hi" }),
            true,
        ),
        (
            "session_send_file",
            json!({ "thread": "r-deadbeef", "path": "/tmp/missing.txt" }),
            true,
        ),
        ("session_stop", json!({ "thread": "r-deadbeef" }), true),
        (
            "session_move",
            json!({ "thread": "r-deadbeef", "task_id": 2 }),
            true,
        ),
        ("agent_dm", json!({ "agent": "main" }), false),
    ];
    for (name, args, expect_ok) in calls {
        let direct = app.call_tool(name, args.clone()).await;
        let via_use = app
            .call_tool(USE_TOOL, json!({ "name": name, "arguments": args }))
            .await;
        for (mode, res) in [("direct", &direct), ("use_tool", &via_use)] {
            assert!(
                !text(res).contains("not found"),
                "{name} ({mode}) returned not found: {res:?}"
            );
            if expect_ok {
                assert_ne!(res.is_error, Some(true), "{name} ({mode}): {res:?}");
            } else {
                assert_eq!(res.is_error, Some(true), "{name} ({mode}): {res:?}");
                assert!(
                    text(res).contains("use_thread_delegate"),
                    "{name} ({mode}): {res:?}"
                );
            }
        }
    }

    // `use_tool` rejects recursion and non-object arguments in standard and flat modes.
    for bad in [
        json!({ "name": USE_TOOL, "arguments": { "name": "tasks" } }),
        json!({ "name": MORE_TOOLS, "arguments": { "name": "tasks" } }),
        json!({ "name": "tasks", "arguments": "not-an-object" }),
        json!({ "name": "" }),
    ] {
        let std_bad = app.call_tool(USE_TOOL, bad.clone()).await;
        assert_eq!(std_bad.is_error, Some(true), "std bad={bad}: {std_bad:?}");
        let flat_bad = app
            .call(
                Call::post(MCP)
                    .header("authorization", &bearer)
                    .header(FLAT_HEADER, "flat")
                    .json(&json!({
                        "jsonrpc": "2.0",
                        "id": 3,
                        "method": "tools/call",
                        "params": { "name": USE_TOOL, "arguments": bad }
                    })),
            )
            .await;
        assert_eq!(flat_bad.status, 200, "{}", flat_bad.text);
        let flat_bad_res: opensecond_api::mcp::CallToolResult =
            serde_json::from_value(flat_bad.read_as::<RpcResponse>().result.unwrap()).unwrap();
        assert_eq!(
            flat_bad_res.is_error,
            Some(true),
            "flat bad={bad}: {flat_bad_res:?}"
        );
    }
}
