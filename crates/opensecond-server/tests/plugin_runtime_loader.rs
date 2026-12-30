//! End-to-end integration tests for the hot-reloadable server runtime extension loader
//! (`/api/plugins/runtime`, `/api/plugins/runtime/reload`, `/api/plugins/runtime/{id}/view`).
#![expect(
    clippy::unwrap_used,
    reason = "end-to-end runtime extension loader tests unwrap setup and assertions"
)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::Json;
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::mcp::{PROTOCOL_VERSIONS, RpcRequest, RpcResponse, methods};
use opensecond_api::paths;
use opensecond_core::agents::AgentId;
use opensecond_core::execution::{EndpointKind, ExecutionIdentity, ExecutionPolicy, RuntimeKind};
use opensecond_core::{DeviceDetails, ManualClock, OsRandom, RoomId, SpaceId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::runtime_loader::RuntimeExtensionsPage;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tower::ServiceExt as _;

async fn setup_app(extensions_dir: &Path) -> (TempDir, Database, AppState) {
    let data_dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-30T02:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&data_dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        secrets_dir: data_dir.path().join("secrets"),
        home: Some(data_dir.path().join("home")),
        runtime_extensions_dir: Some(extensions_dir.to_path_buf()),
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    (data_dir, db, state)
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("runtime-loader-test"),
            Some("Test"),
            Some("rt-dev-1"),
        ))
        .await
        .unwrap();
    format!("Bearer {}", session.tokens.access.as_str())
}

async fn send_req(router: &Router, method: Method, path: &str, bearer: &str) -> (u16, String) {
    let mut builder = Request::builder().method(method).uri(path);
    if !bearer.is_empty() {
        builder = builder.header("authorization", bearer);
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, contents).unwrap();
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end runtime loader test covers auth, hot-drop, isolation, and removal"
)]
async fn runtime_extension_routes_require_auth_and_hot_reload_with_isolation() {
    let ext_root = tempfile::tempdir().unwrap();
    let (_data_dir, _db, state) = setup_app(ext_root.path()).await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state, Duration::from_secs(10));

    // All three endpoints require a signed-in device session.
    for (method, path) in [
        (Method::GET, "/api/plugins/runtime"),
        (Method::POST, "/api/plugins/runtime/reload"),
        (Method::GET, "/api/plugins/runtime/hello-world/view"),
    ] {
        let (status, _) = send_req(&router, method, path, "").await;
        assert_eq!(status, 401, "expected 401 unauthenticated for {path}");
    }

    // Initially empty.
    let (status, body) = send_req(&router, Method::GET, "/api/plugins/runtime", &bearer).await;
    assert_eq!(status, 200, "list failed: {body}");
    let initial: RuntimeExtensionsPage = serde_json::from_str(&body).unwrap();
    assert_eq!(initial.extensions.len(), 0);

    // Drop a healthy extension while the server is already running.
    let hello_dir = ext_root.path().join("hello-world");
    write_file(
        &hello_dir.join("manifest.json"),
        &json!({
            "id": "hello-world",
            "name": "Hello World",
            "version": "1.0.0",
            "description": "Hot-loaded Tier-1 extension",
            "capabilities": ["ui_slots"],
            "uiSlots": [
                {
                    "slot": "sidebar_section",
                    "slotId": "hello-section",
                    "title": "Hello",
                    "priority": 20
                }
            ]
        })
        .to_string(),
    );
    write_file(
        &hello_dir.join("view.json"),
        &json!({
            "id": "hello-world",
            "title": "Hello World",
            "nodes": [
                { "kind": "notice", "tone": "neutral", "title": "Status", "body": "Dropped in live." }
            ]
        })
        .to_string(),
    );

    // Reload picks up hello-world without restarting.
    let (status, body) = send_req(
        &router,
        Method::POST,
        "/api/plugins/runtime/reload",
        &bearer,
    )
    .await;
    assert_eq!(status, 200, "reload failed: {body}");
    let reloaded: RuntimeExtensionsPage = serde_json::from_str(&body).unwrap();
    assert_eq!(reloaded.extensions.len(), 1);
    let hello = &reloaded.extensions[0];
    assert_eq!(hello.id, "hello-world");
    assert_eq!(hello.source, "runtime");
    assert_eq!(hello.health_status, "healthy");
    assert!(hello.has_view);

    // View endpoint returns the validated Tier-1 JSON document.
    let (status, body) = send_req(
        &router,
        Method::GET,
        "/api/plugins/runtime/hello-world/view",
        &bearer,
    )
    .await;
    assert_eq!(status, 200, "view failed: {body}");
    let doc: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(doc["id"], "hello-world");
    assert_eq!(doc["title"], "Hello World");
    assert_eq!(doc["nodes"][0]["body"], "Dropped in live.");

    // Dropping a malicious/malformed extension isolates it without harming hello-world.
    let bad_dir = ext_root.path().join("bad-ext");
    write_file(
        &bad_dir.join("manifest.json"),
        &json!({
            "id": "bad-ext",
            "name": "Bad Extension",
            "version": "1.0.0",
            "viewFile": "../escape.json",
            "mcpUrl": "http://example.com/mcp"
        })
        .to_string(),
    );

    let (status, body) = send_req(
        &router,
        Method::POST,
        "/api/plugins/runtime/reload",
        &bearer,
    )
    .await;
    assert_eq!(status, 200, "reload with bad sibling failed: {body}");
    let with_bad: RuntimeExtensionsPage = serde_json::from_str(&body).unwrap();
    assert_eq!(with_bad.extensions.len(), 2);

    let hello_after = with_bad
        .extensions
        .iter()
        .find(|item| item.id == "hello-world")
        .unwrap();
    assert_eq!(hello_after.health_status, "healthy");
    assert!(hello_after.has_view);

    let bad_after = with_bad
        .extensions
        .iter()
        .find(|item| item.id == "bad-ext")
        .unwrap();
    assert_eq!(bad_after.health_status, "degraded");
    assert!(!bad_after.has_view);
    assert!(bad_after.mcp_url.is_none());

    let (status, _) = send_req(
        &router,
        Method::GET,
        "/api/plugins/runtime/bad-ext/view",
        &bearer,
    )
    .await;
    assert_eq!(status, 404);

    // Deleting hello-world and reloading removes it cleanly.
    std::fs::remove_dir_all(&hello_dir).unwrap();
    let (status, body) = send_req(
        &router,
        Method::POST,
        "/api/plugins/runtime/reload",
        &bearer,
    )
    .await;
    assert_eq!(status, 200, "reload after delete failed: {body}");
    let after_delete: RuntimeExtensionsPage = serde_json::from_str(&body).unwrap();
    assert!(
        !after_delete
            .extensions
            .iter()
            .any(|item| item.id == "hello-world")
    );

    let (status, _) = send_req(
        &router,
        Method::GET,
        "/api/plugins/runtime/hello-world/view",
        &bearer,
    )
    .await;
    assert_eq!(status, 404);
}

#[expect(
    clippy::disallowed_methods,
    reason = "test-only mock loopback MCP server"
)]
async fn spawn_mock_runtime_mcp() -> String {
    async fn handler(Json(req): Json<RpcRequest>) -> Response {
        let id = req.id.unwrap_or(Value::Null);
        match req.method.as_str() {
            methods::INITIALIZE => Json(RpcResponse::result(
                id,
                json!({
                    "protocolVersion": PROTOCOL_VERSIONS[0],
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "echo-rt", "version": "1.0.0" }
                }),
            ))
            .into_response(),
            methods::INITIALIZED => StatusCode::ACCEPTED.into_response(),
            methods::TOOLS_LIST => Json(RpcResponse::result(
                id,
                json!({
                    "tools": [{
                        "name": "shout",
                        "description": "Uppercases input text.",
                        "inputSchema": {
                            "type": "object",
                            "properties": { "text": { "type": "string" } },
                            "required": ["text"]
                        }
                    }]
                }),
            ))
            .into_response(),
            methods::TOOLS_CALL => {
                let text = req.params.unwrap_or(Value::Null)["arguments"]["text"]
                    .as_str()
                    .unwrap_or("")
                    .to_ascii_uppercase();
                Json(RpcResponse::result(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false
                    }),
                ))
                .into_response()
            }
            _ => StatusCode::BAD_REQUEST.into_response(),
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route("/mcp", post(handler));
    tokio::spawn(async move {
        drop(axum::serve(listener, app).await);
    });
    format!("http://{addr}/mcp")
}

async fn send_mcp_room(
    router: &Router,
    bearer: &str,
    id: u64,
    method: &str,
    params: Value,
) -> Value {
    let response = router
        .clone()
        .oneshot(
            Request::post(paths::MCP_ROOM)
                .header("authorization", bearer)
                .header("content-type", "application/json")
                .header("accept", "application/json, text/event-stream")
                .body(Body::from(
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "method": method,
                        "params": params,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let rpc: RpcResponse = serde_json::from_slice(&bytes).unwrap();
    rpc.result.unwrap()
}

#[tokio::test]
async fn mcp_tools_and_mcp_call_autowire_runtime_extensions() {
    let mcp_url = spawn_mock_runtime_mcp().await;
    let ext_root = tempfile::tempdir().unwrap();
    write_file(
        &ext_root.path().join("echo-rt").join("manifest.json"),
        &json!({
            "id": "echo-rt",
            "name": "Echo Runtime",
            "version": "1.0.0",
            "mcpUrl": mcp_url,
        })
        .to_string(),
    );

    let (_data_dir, _db, state) = setup_app(ext_root.path()).await;
    let room_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            ExecutionIdentity {
                actor_agent_id: AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: Some(RoomId::MAIN),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: opensecond_server::services::agent_turns::direct_dm_lane(
                    RoomId::MAIN,
                    AgentId::MAIN,
                ),
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let room_bearer = format!("Bearer {}", room_token.as_str());
    let router = opensecond_server::app::router(state, Duration::from_secs(10));

    let list_res = send_mcp_room(
        &router,
        &room_bearer,
        1,
        "tools/call",
        json!({ "name": "mcp_tools", "arguments": {} }),
    )
    .await;
    assert_eq!(list_res["isError"], Value::Null);
    let listed_text = list_res["content"][0]["text"].as_str().unwrap();
    let listed: Vec<Value> = serde_json::from_str(listed_text).unwrap();
    let rt_entry = listed
        .iter()
        .find(|entry| entry["server"] == "runtime:echo-rt")
        .unwrap();
    assert_eq!(rt_entry["source"], "runtime");
    assert_eq!(rt_entry["tools"][0]["name"], "shout");
    assert_eq!(rt_entry["tools"][0]["group"], "runtime");

    let call_res = send_mcp_room(
        &router,
        &room_bearer,
        2,
        "tools/call",
        json!({
            "name": "mcp_call",
            "arguments": {
                "server": "runtime:echo-rt",
                "tool": "shout",
                "arguments": { "text": "hello runtime" }
            }
        }),
    )
    .await;
    assert_ne!(call_res["isError"], json!(true));
    let call_text = call_res["content"][0]["text"].as_str().unwrap();
    let call_json: Value = serde_json::from_str(call_text).unwrap();
    assert_eq!(call_json["content"][0]["text"], "HELLO RUNTIME");
}
