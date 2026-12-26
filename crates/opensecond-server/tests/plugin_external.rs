//! End-to-end integration tests for `ADR 0042` Phase 3 (`ExternalPluginAdapter`, loopback SSRF
//! protection, fail-closed capability approval, 150ms turn-hook circuit breaker, MCP bridge,
//! scoped HTTP proxy, safe slot payloads, restart persistence, and `OpenAPI` schema/status
//! coverage) in a standalone test binary to keep `tests/server` unwind tables small.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end external plugin integration tests assert full lifecycle workflows"
)]

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::mcp::{CallToolResult, InitializeResult, RpcRequest, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::plugins::{
    DeleteExternalPluginResponse, ExternalPluginProxyResponse, ExternalPluginRecord,
    ExternalPluginsPage, InstallExternalPluginResponse, PluginHealthStatus as ApiHealthStatus,
    PluginSlotKind, PluginSource, PluginsPage, ProbeExternalPluginResponse,
};
use opensecond_core::task::TaskId;
use opensecond_core::{DeviceDetails, ManualClock, MessageId, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_sdk::{
    SignalEvent, SignalUrgency, TaskLifecycleEvent, TaskLifecycleKind, TurnCompletedEvent,
    TurnContextInput, TurnOutcome,
};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct RecordingAssistant;

impl Assistant for RecordingAssistant {
    fn respond(
        &self,
        _turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            live.doing("Ok");
            Ok(Some("Handled.".to_owned()))
        })
    }
}

#[derive(Debug, Default)]
struct MockExternalPluginState {
    slow_before_turn: AtomicBool,
    redirect_manifest: AtomicBool,
    redirect_proxy: AtomicBool,
    oversized_proxy: AtomicBool,
    extra_capability: AtomicBool,
    before_turn_calls: AtomicU32,
    after_turn_calls: AtomicU32,
    task_event_calls: AtomicU32,
    signal_event_calls: AtomicU32,
    shutdown_calls: AtomicU32,
    mcp_calls: Mutex<Vec<Value>>,
    proxy_paths: Mutex<Vec<String>>,
}

#[expect(
    clippy::disallowed_methods,
    reason = "in-test loopback HTTP/MCP external plugin server"
)]
async fn start_mock_external_plugin() -> (String, Arc<MockExternalPluginState>, JoinHandle<()>) {
    let state = Arc::new(MockExternalPluginState::default());

    let app = Router::new()
        .route("/manifest", get(mock_manifest))
        .route("/health", get(mock_health))
        .route("/hooks/before_turn_context", post(mock_before_turn))
        .route("/hooks/after_turn", post(mock_after_turn))
        .route("/hooks/on_task_event", post(mock_on_task_event))
        .route("/hooks/on_signal_event", post(mock_on_signal_event))
        .route("/hooks/shutdown", post(mock_shutdown))
        .route("/mcp", post(mock_mcp))
        .route("/slots/rail", get(mock_slot_rail))
        .route("/actions/ping", post(mock_action_ping))
        .with_state(Arc::clone(&state));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base_url, state, handle)
}

async fn mock_manifest(State(st): State<Arc<MockExternalPluginState>>) -> impl IntoResponse {
    if st.redirect_manifest.load(Ordering::SeqCst) {
        return Redirect::temporary("http://169.254.169.254/latest/meta-data").into_response();
    }
    let mut caps = vec![
        "inject_turn_context",
        "observe_turns",
        "read_tasks",
        "read_signals",
        "register_tools",
        "register_routes",
        "emit_events",
    ];
    if st.extra_capability.load(Ordering::SeqCst) {
        caps.push("plugin_storage");
    }
    Json(json!({
        "id": "demo-external",
        "name": "Demo External Host",
        "version": "1.2.0",
        "description": "Out-of-process loopback plugin for integration verification.",
        "capabilities": caps,
        "hooks": [
            "before_turn_context",
            "after_turn",
            "on_task_event",
            "on_signal_event"
        ],
        "uiSlots": [
            {
                "slot": "chat.rightRail",
                "slotId": "demo-external-rail",
                "title": "External Insights",
                "description": "Rendered via safe declarative slot AST",
                "route": "/slots/rail",
                "priority": 40
            }
        ],
        "mcpEndpoint": "/mcp"
    }))
    .into_response()
}

async fn mock_health() -> impl IntoResponse {
    Json(json!({
        "status": "healthy",
        "message": "Loopback external plugin ready"
    }))
}

async fn mock_before_turn(
    State(st): State<Arc<MockExternalPluginState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    st.before_turn_calls.fetch_add(1, Ordering::SeqCst);
    if st.slow_before_turn.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(260)).await;
    }
    let preview = body["promptPreview"].as_str().unwrap_or("");
    Json(json!({
        "frames": [
            {
                "id": "ext-ctx-1",
                "priority": 90,
                "estimatedTokens": 12,
                "content": format!("External context for: {preview}"),
                "ttlTurns": 1
            }
        ],
        "events": [
            {
                "topic": "context.ready",
                "payload": { "ok": true }
            }
        ]
    }))
}

async fn mock_after_turn(State(st): State<Arc<MockExternalPluginState>>) -> impl IntoResponse {
    st.after_turn_calls.fetch_add(1, Ordering::SeqCst);
    Json(json!({ "ok": true }))
}

async fn mock_on_task_event(State(st): State<Arc<MockExternalPluginState>>) -> impl IntoResponse {
    st.task_event_calls.fetch_add(1, Ordering::SeqCst);
    Json(json!({ "ok": true }))
}

async fn mock_on_signal_event(State(st): State<Arc<MockExternalPluginState>>) -> impl IntoResponse {
    st.signal_event_calls.fetch_add(1, Ordering::SeqCst);
    Json(json!({ "ok": true }))
}

async fn mock_shutdown(State(st): State<Arc<MockExternalPluginState>>) -> impl IntoResponse {
    st.shutdown_calls.fetch_add(1, Ordering::SeqCst);
    Json(json!({ "ok": true }))
}

async fn mock_mcp(
    State(st): State<Arc<MockExternalPluginState>>,
    Json(rpc): Json<RpcRequest>,
) -> impl IntoResponse {
    match rpc.method.as_str() {
        "tools/list" => Json(json!({
            "jsonrpc": "2.0",
            "id": rpc.id,
            "result": {
                "tools": [
                    {
                        "name": "external_lookup",
                        "description": "Runs lookup via out-of-process MCP endpoint",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "query": { "type": "string" }
                            },
                            "required": ["query"]
                        }
                    }
                ]
            }
        }))
        .into_response(),
        "tools/call" => {
            let params = rpc.params.unwrap_or(Value::Null);
            st.mcp_calls.lock().unwrap().push(params.clone());
            let q = params["arguments"]["query"].as_str().unwrap_or("");
            Json(json!({
                "jsonrpc": "2.0",
                "id": rpc.id,
                "result": {
                    "content": [
                        {
                            "type": "text",
                            "text": format!("external-mcp:{q}")
                        }
                    ],
                    "isError": false
                }
            }))
            .into_response()
        }
        _ => (StatusCode::BAD_REQUEST, "unknown method").into_response(),
    }
}

async fn mock_slot_rail(State(st): State<Arc<MockExternalPluginState>>) -> impl IntoResponse {
    st.proxy_paths
        .lock()
        .unwrap()
        .push("/slots/rail".to_owned());
    if st.redirect_proxy.load(Ordering::SeqCst) {
        return Redirect::temporary("http://127.0.0.1/elsewhere").into_response();
    }
    if st.oversized_proxy.load(Ordering::SeqCst) {
        let huge = "x".repeat(1_150_000);
        return Json(json!({ "blob": huge })).into_response();
    }
    Json(json!({
        "version": 1,
        "title": "Loopback Slot",
        "subtitle": "Structured declarative UI",
        "badge": { "label": "Live", "tone": "success" },
        "blocks": [
            { "kind": "text", "text": "Connected safely over loopback HTTP." },
            { "kind": "metrics", "items": [{ "label": "Queue", "value": "3", "tone": "accent" }] },
            { "kind": "action", "label": "Ping", "path": "/actions/ping", "method": "POST", "capability": "register_routes" }
        ]
    }))
    .into_response()
}

async fn mock_action_ping(
    State(st): State<Arc<MockExternalPluginState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    st.proxy_paths
        .lock()
        .unwrap()
        .push("/actions/ping".to_owned());
    Json(json!({
        "version": 1,
        "title": "Loopback Slot",
        "blocks": [
            { "kind": "notice", "tone": "success", "text": format!("Ack: {body}") }
        ]
    }))
}

async fn boot_state_in(dir_path: &Path) -> (Database, AppState) {
    let clock = Arc::new(ManualClock::new(
        "2026-12-07T10:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir_path.join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        assistant: Arc::new(RecordingAssistant),
        secrets_dir: dir_path.join("secrets"),
        home: Some(dir_path.join("home")),
        plugins: builtin_plugins(),
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    (db, state)
}

async fn setup_app() -> (TempDir, Database, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let (db, state) = boot_state_in(dir.path()).await;
    (dir, db, state)
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("external-plugin-test"),
            Some("Test"),
            Some("ext-dev-1"),
        ))
        .await
        .unwrap();
    format!("Bearer {}", session.tokens.access.as_str())
}

async fn send_req(router: &Router, req: Request<Body>) -> (u16, String) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn req_json(
    router: &Router,
    method: Method,
    path: &str,
    bearer: &str,
    body: Option<Value>,
) -> (u16, String) {
    let mut builder = Request::builder().method(method).uri(path);
    if !bearer.is_empty() {
        builder = builder.header("authorization", bearer);
    }
    let req_body = if let Some(val) = body {
        builder = builder.header("content-type", "application/json");
        Body::from(val.to_string())
    } else {
        Body::empty()
    };
    send_req(router, builder.body(req_body).unwrap()).await
}

#[tokio::test]
async fn ssrf_protection_blocks_non_loopback_schemes_creds_and_redirects() {
    let (_dir, _db, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let (base_url, mock, handle) = start_mock_external_plugin().await;

    let rfc1918_a = format!("http://{}:8080", Ipv4Addr::new(10, 0, 0, 1));
    let rfc1918_c = format!("http://{}:8080", Ipv4Addr::new(192, 168, 1, 50));
    for blocked_url in [
        "http://example.com:8080",
        "http://169.254.169.254/latest/meta-data",
        rfc1918_a.as_str(),
        rfc1918_c.as_str(),
        "http://203.0.113.10:8080",
        "http://0.0.0.0:8080",
        "http://127.0.0.2:8080",
        "http://user:pass@127.0.0.1:8080",
        "file:///etc/passwd",
        "ftp://127.0.0.1:21",
    ] {
        let (status, body) = req_json(
            &router,
            Method::POST,
            paths::EXTERNAL_PLUGIN_INSTALL,
            &bearer,
            Some(json!({ "endpointUrl": blocked_url, "probeOnly": false })),
        )
        .await;
        assert_eq!(
            status, 400,
            "expected 400 SSRF rejection for {blocked_url}, got {status}: {body}"
        );
    }

    // Live HTTP 302 redirect on loopback /manifest must also be rejected without following.
    mock.redirect_manifest.store(true, Ordering::SeqCst);
    let (status, body) = req_json(
        &router,
        Method::POST,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &bearer,
        Some(json!({ "endpointUrl": base_url, "probeOnly": false })),
    )
    .await;
    assert_eq!(
        status, 502,
        "expected 502 on redirect, got {status}: {body}"
    );

    handle.abort();
    state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn external_plugin_full_lifecycle_hooks_circuit_breaker_mcp_proxy_and_persistence() {
    let (dir, db, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let (base_url, mock, handle) = start_mock_external_plugin().await;

    // 1. probeOnly=true previews capabilities & tools without persisting.
    let (st, body) = req_json(
        &router,
        Method::POST,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &bearer,
        Some(json!({ "endpointUrl": base_url, "probeOnly": true })),
    )
    .await;
    assert_eq!(st, 200, "probeOnly failed: {body}");
    let preview: InstallExternalPluginResponse = serde_json::from_str(&body).unwrap();
    assert!(!preview.installed);
    assert!(!preview.plugin.enabled);
    assert!(!preview.plugin.capabilities_approved);
    assert_eq!(preview.plugin.id, "demo-external");
    assert_eq!(preview.plugin.tools.len(), 1);
    assert_eq!(preview.plugin.tools[0].name, "external_lookup");

    let (st, list_body) =
        req_json(&router, Method::GET, paths::EXTERNAL_PLUGINS, &bearer, None).await;
    assert_eq!(st, 200);
    let page: ExternalPluginsPage = serde_json::from_str(&list_body).unwrap();
    assert_eq!(page.plugins.len(), 0);

    // 2. Fail-closed install: installed=true, enabled=false, capabilitiesApproved=false.
    let (st, body) = req_json(
        &router,
        Method::POST,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &bearer,
        Some(json!({ "endpointUrl": base_url, "probeOnly": false })),
    )
    .await;
    assert_eq!(st, 200, "install failed: {body}");
    let installed: InstallExternalPluginResponse = serde_json::from_str(&body).unwrap();
    assert!(installed.installed);
    assert!(!installed.plugin.enabled);
    assert!(!installed.plugin.capabilities_approved);

    // Duplicate install is rejected with 409 Conflict.
    let (st, _) = req_json(
        &router,
        Method::POST,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &bearer,
        Some(json!({ "endpointUrl": base_url, "probeOnly": false })),
    )
    .await;
    assert_eq!(st, 409);

    // 3. Before approval: enabling or proxying fails closed (403); approving undeclared fails (400).
    let (st, _) = req_json(
        &router,
        Method::PATCH,
        &paths::external_plugin("demo-external"),
        &bearer,
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, 403);

    let (st, _) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_proxy("demo-external"),
        &bearer,
        Some(json!({ "method": "GET", "path": "/slots/rail" })),
    )
    .await;
    assert_eq!(st, 403);

    let (st, _) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_approve("demo-external"),
        &bearer,
        Some(json!({ "capabilities": ["plugin_storage"], "enable": false })),
    )
    .await;
    assert_eq!(st, 400);

    // 4. Approve declared capabilities & enable -> registered cleanly alongside built-ins.
    let (st, approve_body) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_approve("demo-external"),
        &bearer,
        Some(json!({ "enable": true })),
    )
    .await;
    assert_eq!(st, 200, "approve failed: {approve_body}");
    let approved: ExternalPluginRecord = serde_json::from_str(&approve_body).unwrap();
    assert!(approved.capabilities_approved);
    assert!(approved.enabled);
    assert_eq!(approved.health.status, ApiHealthStatus::Healthy);

    let (st, plugins_body) = req_json(&router, Method::GET, paths::PLUGINS, &bearer, None).await;
    assert_eq!(st, 200);
    let all_plugins: PluginsPage = serde_json::from_str(&plugins_body).unwrap();
    let ext_desc = all_plugins
        .plugins
        .iter()
        .find(|p| p.id == "demo-external")
        .expect("external plugin missing from /api/plugins");
    assert_eq!(ext_desc.source, PluginSource::External);
    assert!(ext_desc.enabled);
    assert_eq!(
        ext_desc.route_prefix.as_deref(),
        Some("/api/plugins/external/demo-external/proxy")
    );
    assert_eq!(ext_desc.ui_slots.len(), 1);
    assert_eq!(ext_desc.ui_slots[0].slot, PluginSlotKind::ChatRightRail);

    // 5. before_turn_context injects frames from loopback HTTP hook.
    let turn_input = TurnContextInput {
        room: RoomId::MAIN,
        message_id: MessageId::new(10),
        prompt_preview: "Check external sprint".to_owned(),
        active_task_id: None,
        project: None,
        remaining_token_budget: 2000,
        actor_agent_id: None,
        readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
            space: opensecond_core::SpaceId::PERSONAL,
            room_cutoff: None,
        },
        has_guests_in_room: false,
    };
    let frames = state
        .plugins()
        .hooks()
        .before_turn_context(&turn_input)
        .await;
    assert!(
        frames
            .iter()
            .any(|f| f.source_plugin == "demo-external"
                && f.content.contains("Check external sprint")),
        "missing external context frame: {frames:?}"
    );

    // 6. Async hooks dispatch without blocking caller.
    state.plugins().hooks().after_turn(TurnCompletedEvent {
        room: RoomId::MAIN,
        prompt_message_id: MessageId::new(10),
        reply_message_id: Some(MessageId::new(11)),
        outcome: TurnOutcome::Replied,
        reply_preview: Some("Done".to_owned()),
        tool_count: 0,
        completed_at: Timestamp::now(),
        usage: None,
        author_is_guest: false,
    });
    state.plugins().hooks().on_task_event(TaskLifecycleEvent {
        task_id: TaskId::new(1),
        kind: TaskLifecycleKind::Created,
        status: None,
        previous_status: None,
        title: Some("Sample task".to_owned()),
        summary: None,
        occurred_at: Timestamp::now(),
    });
    state.plugins().hooks().on_signal_event(SignalEvent {
        id: "sig-1".to_owned(),
        source: "webhook".to_owned(),
        kind: "deploy".to_owned(),
        room: Some(RoomId::MAIN),
        actor: None,
        timestamp: Timestamp::now(),
        urgency: SignalUrgency::Normal,
        summary: "Deploy ping".to_owned(),
        payload: json!({ "sha": "abc123" }),
    });
    state.plugins().hooks().drain(Duration::from_secs(2)).await;
    assert_eq!(mock.after_turn_calls.load(Ordering::SeqCst), 1);
    assert_eq!(mock.task_event_calls.load(Ordering::SeqCst), 1);
    assert_eq!(mock.signal_event_calls.load(Ordering::SeqCst), 1);

    // 7. MCP tools bridge through /mcp/room.
    let agent_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: opensecond_core::SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: Some(RoomId::MAIN),
                run_id: None,
                session_id: None,
                runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                lane: opensecond_server::services::agent_turns::direct_dm_lane(
                    RoomId::MAIN,
                    opensecond_core::agents::AgentId::MAIN,
                ),
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let agent_bearer = format!("Bearer {}", agent_token.as_str());
    let (st, init_body) = send_req(
        &router,
        Request::post(paths::MCP_ROOM)
            .header("authorization", &agent_bearer)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200);
    let init_rpc: RpcResponse = serde_json::from_str(&init_body).unwrap();
    let _: InitializeResult = serde_json::from_value(init_rpc.result.unwrap()).unwrap();

    let (st, list_body) = send_req(
        &router,
        Request::post(paths::MCP_ROOM)
            .header("authorization", &agent_bearer)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200);
    let list_rpc: RpcResponse = serde_json::from_str(&list_body).unwrap();
    let tools_list: ToolsList = serde_json::from_value(list_rpc.result.unwrap()).unwrap();
    assert!(
        !tools_list.tools.iter().any(|t| t.name == "external_lookup"),
        "external_lookup should be lazy by default rather than eager in tools/list"
    );
    let more_desc = tools_list
        .tools
        .iter()
        .find(|t| t.name == "more_tools")
        .map_or_default(|t| t.description.as_str());
    assert!(
        more_desc.contains("external_lookup"),
        "external_lookup missing from more_tools: {more_desc}"
    );

    let (st, call_body) = send_req(
        &router,
        Request::post(paths::MCP_ROOM)
            .header("authorization", &agent_bearer)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(Body::from(
                json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": {
                        "name": "external_lookup",
                        "arguments": { "query": "adr-0042" }
                    }
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200);
    let call_rpc: RpcResponse = serde_json::from_str(&call_body).unwrap();
    let call_res: CallToolResult = serde_json::from_value(call_rpc.result.unwrap()).unwrap();
    assert!(!call_res.is_error.unwrap_or(false));
    assert_eq!(call_res.content.len(), 1);
    assert!(
        serde_json::to_string(&call_res.content[0])
            .unwrap()
            .contains("external-mcp:adr-0042")
    );

    // 8. Scoped proxy + declarative slot payload + path traversal/redirect/oversized rejection.
    let (st, proxy_body) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_proxy("demo-external"),
        &bearer,
        Some(json!({ "method": "GET", "path": "/slots/rail", "capability": "register_routes" })),
    )
    .await;
    assert_eq!(st, 200, "proxy GET failed: {proxy_body}");
    let proxied: ExternalPluginProxyResponse = serde_json::from_str(&proxy_body).unwrap();
    let slot = proxied
        .slot_payload
        .expect("expected validated slotPayload");
    assert_eq!(slot.version, 1);
    assert_eq!(slot.title.as_deref(), Some("Loopback Slot"));
    assert_eq!(slot.blocks.len(), 3);

    // Action POST through proxy
    let (st, action_body) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_proxy("demo-external"),
        &bearer,
        Some(json!({
            "method": "POST",
            "path": "/actions/ping",
            "capability": "register_routes",
            "body": { "ping": 1 }
        })),
    )
    .await;
    assert_eq!(st, 200, "proxy action failed: {action_body}");

    // Path traversal blocked (400)
    let (st, _) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_proxy("demo-external"),
        &bearer,
        Some(json!({ "method": "GET", "path": "/../secret" })),
    )
    .await;
    assert_eq!(st, 400);

    // Redirect blocked (502)
    mock.redirect_proxy.store(true, Ordering::SeqCst);
    let (st, _) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_proxy("demo-external"),
        &bearer,
        Some(json!({ "method": "GET", "path": "/slots/rail" })),
    )
    .await;
    mock.redirect_proxy.store(false, Ordering::SeqCst);
    assert_eq!(st, 502);

    // Oversized body blocked (502)
    mock.oversized_proxy.store(true, Ordering::SeqCst);
    let (st, _) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_proxy("demo-external"),
        &bearer,
        Some(json!({ "method": "GET", "path": "/slots/rail" })),
    )
    .await;
    mock.oversized_proxy.store(false, Ordering::SeqCst);
    assert_eq!(st, 502);

    // 9. ADR 0042 150ms per-plugin timeout & circuit breaker + probe recovery.
    mock.slow_before_turn.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        let slow_frames = state
            .plugins()
            .hooks()
            .before_turn_context(&turn_input)
            .await;
        assert!(
            !slow_frames
                .iter()
                .any(|f| f.source_plugin == "demo-external"),
            "timed-out hook must drop slow external frames"
        );
    }
    let calls_at_trip = mock.before_turn_calls.load(Ordering::SeqCst);
    // Subsequent call short-circuits cleanly without touching mock server.
    let _ = state
        .plugins()
        .hooks()
        .before_turn_context(&turn_input)
        .await;
    assert_eq!(mock.before_turn_calls.load(Ordering::SeqCst), calls_at_trip);

    let (st, ext_list_body) =
        req_json(&router, Method::GET, paths::EXTERNAL_PLUGINS, &bearer, None).await;
    assert_eq!(st, 200);
    let ext_list: ExternalPluginsPage = serde_json::from_str(&ext_list_body).unwrap();
    assert_eq!(
        ext_list.plugins[0].health.status,
        ApiHealthStatus::CircuitOpen
    );

    // Recover circuit breaker via live /probe once healthy again.
    mock.slow_before_turn.store(false, Ordering::SeqCst);
    let (st, probe_body) = req_json(
        &router,
        Method::POST,
        &paths::external_plugin_probe("demo-external"),
        &bearer,
        None,
    )
    .await;
    assert_eq!(st, 200);
    let probed: ProbeExternalPluginResponse = serde_json::from_str(&probe_body).unwrap();
    assert!(probed.reachable);
    assert!(!probed.capabilities_changed);
    assert_eq!(probed.plugin.health.status, ApiHealthStatus::Healthy);

    // 10. Restart persistence: booting a second PluginRegistry on the same DB restores adapter.
    drop(router);
    state.plugins().shutdown(Duration::from_secs(2)).await;
    drop(db);
    let (_db2, state2) = boot_state_in(dir.path()).await;
    let bearer2 = sign_in_bearer(&state2).await;
    let router2 = opensecond_server::app::router(state2.clone(), Duration::from_secs(10));
    let (st, booted_body) = req_json(&router2, Method::GET, paths::PLUGINS, &bearer2, None).await;
    assert_eq!(st, 200);
    let booted_page: PluginsPage = serde_json::from_str(&booted_body).unwrap();
    assert!(
        booted_page
            .plugins
            .iter()
            .any(|p| p.id == "demo-external" && p.source == PluginSource::External && p.enabled),
        "restarted server did not restore persisted enabled external plugin"
    );

    // 11. Capability drift on /probe revokes approval & disables fail-closed.
    mock.extra_capability.store(true, Ordering::SeqCst);
    let (st, drift_body) = req_json(
        &router2,
        Method::POST,
        &paths::external_plugin_probe("demo-external"),
        &bearer2,
        None,
    )
    .await;
    assert_eq!(st, 200);
    let drifted: ProbeExternalPluginResponse = serde_json::from_str(&drift_body).unwrap();
    assert!(drifted.capabilities_changed);
    assert!(!drifted.plugin.capabilities_approved);
    assert!(!drifted.plugin.enabled);

    // 12. Uninstall removes DB row, discovery entry, and MCP tool registration.
    let (st, del_body) = req_json(
        &router2,
        Method::DELETE,
        &paths::external_plugin("demo-external"),
        &bearer2,
        None,
    )
    .await;
    assert_eq!(st, 200);
    let del: DeleteExternalPluginResponse = serde_json::from_str(&del_body).unwrap();
    assert!(del.removed);

    let (st, after_del) = req_json(
        &router2,
        Method::GET,
        paths::EXTERNAL_PLUGINS,
        &bearer2,
        None,
    )
    .await;
    assert_eq!(st, 200);
    let empty_page: ExternalPluginsPage = serde_json::from_str(&after_del).unwrap();
    assert_eq!(empty_page.plugins.len(), 0);

    let (st, _) = req_json(
        &router2,
        Method::DELETE,
        &paths::external_plugin("demo-external"),
        &bearer2,
        None,
    )
    .await;
    assert_eq!(st, 404);

    handle.abort();
    state2.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn external_plugin_openapi_status_coverage() {
    let (_dir, _db, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let (base_url, mock, handle) = start_mock_external_plugin().await;

    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/external") {
            continue;
        }
        for (method, op) in item.as_object().unwrap() {
            for status in op["responses"].as_object().unwrap().keys() {
                expected_statuses.insert((
                    method.to_uppercase(),
                    path.clone(),
                    status.parse::<u16>().unwrap(),
                ));
            }
        }
    }
    assert_ne!(expected_statuses, BTreeSet::new());

    let mut observed = BTreeSet::new();
    let mut check = |method: &str, doc_path: &str, status: u16, body: &str| {
        observed.insert((method.to_owned(), doc_path.to_owned(), status));
        let op = &doc["paths"][doc_path][method.to_lowercase()];
        let resp = &op["responses"][&status.to_string()];
        assert!(
            resp.is_object(),
            "undocumented {method} {doc_path} {status}: {body}"
        );
        if let Some(schema) = resp["content"]["application/json"]["schema"].as_object() {
            let mut root = doc.clone();
            for (k, v) in schema {
                root[k] = v.clone();
            }
            let validator = jsonschema::validator_for(&root).unwrap();
            let parsed: Value = serde_json::from_str(body).unwrap();
            let errs: Vec<String> = validator
                .iter_errors(&parsed)
                .map(|e| format!("{e} at {}", e.instance_path()))
                .collect();
            assert_eq!(
                errs,
                Vec::<String>::new(),
                "{method} {doc_path} {status} schema errors: {body}"
            );
        }
    };

    // 401 on all 7 routes without bearer token
    for (method, uri, doc_path, body_opt) in [
        (
            Method::GET,
            paths::EXTERNAL_PLUGINS,
            paths::EXTERNAL_PLUGINS,
            None,
        ),
        (
            Method::POST,
            paths::EXTERNAL_PLUGIN_INSTALL,
            paths::EXTERNAL_PLUGIN_INSTALL,
            Some(json!({ "endpointUrl": "http://127.0.0.1:43120" })),
        ),
        (
            Method::POST,
            "/api/plugins/external/x/approve",
            paths::EXTERNAL_PLUGIN_APPROVE,
            Some(json!({})),
        ),
        (
            Method::PATCH,
            "/api/plugins/external/x",
            paths::EXTERNAL_PLUGIN,
            Some(json!({ "enabled": true })),
        ),
        (
            Method::POST,
            "/api/plugins/external/x/probe",
            paths::EXTERNAL_PLUGIN_PROBE,
            None,
        ),
        (
            Method::DELETE,
            "/api/plugins/external/x",
            paths::EXTERNAL_PLUGIN,
            None,
        ),
        (
            Method::POST,
            "/api/plugins/external/x/proxy",
            paths::EXTERNAL_PLUGIN_PROXY,
            Some(json!({ "path": "/slots/rail" })),
        ),
    ] {
        let m_str = method.as_str().to_owned();
        let (st, b) = req_json(&router, method, uri, "", body_opt).await;
        assert_eq!(st, 401);
        check(&m_str, doc_path, st, &b);
    }

    // 404 on {id} routes when missing
    for (method, uri, doc_path, body_opt) in [
        (
            Method::POST,
            "/api/plugins/external/missing/approve",
            paths::EXTERNAL_PLUGIN_APPROVE,
            Some(json!({})),
        ),
        (
            Method::PATCH,
            "/api/plugins/external/missing",
            paths::EXTERNAL_PLUGIN,
            Some(json!({ "enabled": true })),
        ),
        (
            Method::POST,
            "/api/plugins/external/missing/probe",
            paths::EXTERNAL_PLUGIN_PROBE,
            None,
        ),
        (
            Method::DELETE,
            "/api/plugins/external/missing",
            paths::EXTERNAL_PLUGIN,
            None,
        ),
        (
            Method::POST,
            "/api/plugins/external/missing/proxy",
            paths::EXTERNAL_PLUGIN_PROXY,
            Some(json!({ "path": "/slots/rail" })),
        ),
    ] {
        let m_str = method.as_str().to_owned();
        let (st, b) = req_json(&router, method, uri, &bearer, body_opt).await;
        assert_eq!(st, 404);
        check(&m_str, doc_path, st, &b);
    }

    // install 400 + 502 + 200 + 409
    let (st, b) = req_json(
        &router,
        Method::POST,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &bearer,
        Some(json!({ "endpointUrl": "http://example.invalid:8080" })),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", paths::EXTERNAL_PLUGIN_INSTALL, st, &b);

    mock.redirect_manifest.store(true, Ordering::SeqCst);
    let (st, b) = req_json(
        &router,
        Method::POST,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &bearer,
        Some(json!({ "endpointUrl": base_url })),
    )
    .await;
    mock.redirect_manifest.store(false, Ordering::SeqCst);
    assert_eq!(st, 502);
    check("POST", paths::EXTERNAL_PLUGIN_INSTALL, st, &b);

    let (st, b) = req_json(
        &router,
        Method::POST,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &bearer,
        Some(json!({ "endpointUrl": base_url })),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", paths::EXTERNAL_PLUGIN_INSTALL, st, &b);

    let (st, b) = req_json(
        &router,
        Method::POST,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &bearer,
        Some(json!({ "endpointUrl": base_url })),
    )
    .await;
    assert_eq!(st, 409);
    check("POST", paths::EXTERNAL_PLUGIN_INSTALL, st, &b);

    // list 200
    let (st, b) = req_json(&router, Method::GET, paths::EXTERNAL_PLUGINS, &bearer, None).await;
    assert_eq!(st, 200);
    check("GET", paths::EXTERNAL_PLUGINS, st, &b);

    // update 403 before approval + 400 invalid config
    let (st, b) = req_json(
        &router,
        Method::PATCH,
        "/api/plugins/external/demo-external",
        &bearer,
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, 403);
    check("PATCH", paths::EXTERNAL_PLUGIN, st, &b);

    let (st, b) = req_json(
        &router,
        Method::PATCH,
        "/api/plugins/external/demo-external",
        &bearer,
        Some(json!({ "config": "not-an-object" })),
    )
    .await;
    assert_eq!(st, 400);
    check("PATCH", paths::EXTERNAL_PLUGIN, st, &b);

    // proxy 403 before approval
    let (st, b) = req_json(
        &router,
        Method::POST,
        "/api/plugins/external/demo-external/proxy",
        &bearer,
        Some(json!({ "path": "/slots/rail" })),
    )
    .await;
    assert_eq!(st, 403);
    check("POST", paths::EXTERNAL_PLUGIN_PROXY, st, &b);

    // approve 400 + 200
    let (st, b) = req_json(
        &router,
        Method::POST,
        "/api/plugins/external/demo-external/approve",
        &bearer,
        Some(json!({ "capabilities": ["not_real"] })),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", paths::EXTERNAL_PLUGIN_APPROVE, st, &b);

    let (st, b) = req_json(
        &router,
        Method::POST,
        "/api/plugins/external/demo-external/approve",
        &bearer,
        Some(json!({ "enable": false })),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", paths::EXTERNAL_PLUGIN_APPROVE, st, &b);

    // update 200
    let (st, b) = req_json(
        &router,
        Method::PATCH,
        "/api/plugins/external/demo-external",
        &bearer,
        Some(json!({ "enabled": true, "config": { "interval": 30 } })),
    )
    .await;
    assert_eq!(st, 200);
    check("PATCH", paths::EXTERNAL_PLUGIN, st, &b);

    // probe 200
    let (st, b) = req_json(
        &router,
        Method::POST,
        "/api/plugins/external/demo-external/probe",
        &bearer,
        None,
    )
    .await;
    assert_eq!(st, 200);
    check("POST", paths::EXTERNAL_PLUGIN_PROBE, st, &b);

    // proxy 200, 400, 502
    let (st, b) = req_json(
        &router,
        Method::POST,
        "/api/plugins/external/demo-external/proxy",
        &bearer,
        Some(json!({ "method": "GET", "path": "/slots/rail" })),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", paths::EXTERNAL_PLUGIN_PROXY, st, &b);

    let (st, b) = req_json(
        &router,
        Method::POST,
        "/api/plugins/external/demo-external/proxy",
        &bearer,
        Some(json!({ "path": "/../bad" })),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", paths::EXTERNAL_PLUGIN_PROXY, st, &b);

    mock.redirect_proxy.store(true, Ordering::SeqCst);
    let (st, b) = req_json(
        &router,
        Method::POST,
        "/api/plugins/external/demo-external/proxy",
        &bearer,
        Some(json!({ "method": "GET", "path": "/slots/rail" })),
    )
    .await;
    mock.redirect_proxy.store(false, Ordering::SeqCst);
    assert_eq!(st, 502);
    check("POST", paths::EXTERNAL_PLUGIN_PROXY, st, &b);

    // delete 200
    let (st, b) = req_json(
        &router,
        Method::DELETE,
        "/api/plugins/external/demo-external",
        &bearer,
        None,
    )
    .await;
    assert_eq!(st, 200);
    check("DELETE", paths::EXTERNAL_PLUGIN, st, &b);

    assert_eq!(
        observed, expected_statuses,
        "External plugin OpenAPI statuses mismatch"
    );

    handle.abort();
    state.plugins().shutdown(Duration::from_secs(2)).await;
}
