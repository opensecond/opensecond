//! End-to-end integration tests for `opensecond-plugin-connectors` (`ADR 0043` / `ADR 0042` Phase 2e)
//! in a standalone test binary so `tests/server` and `tests/server_routes` unwind tables stay
//! well below macOS linker limits.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-step Jisr bridge workflows concisely"
)]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::mcp::{CallToolResult, InitializeResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginLiveEvent, PluginSlotKind, PluginsPage};
use opensecond_core::{DeviceDetails, ManualClock, MessageId, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_connectors::dto::{
    JisrConfigView, JisrConnectionView, JisrConnectorsResponse, JisrDeleteConnectionResponse,
    JisrEventsResponse, JisrHealthBand, JisrStatusResponse, JisrStorageMode, JisrSyncOutcomeKind,
    JisrSyncResponse, JisrWebhookResponse, JisrWebhookStatus,
};
use opensecond_plugin_connectors::{JISR_PLUGIN_ID, JisrPlugin, compute_signature_256};
use opensecond_plugin_sdk::TurnContextInput;
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::Notify;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct RecordingAssistant {
    notify: Notify,
}

impl Assistant for RecordingAssistant {
    fn respond(
        &self,
        _turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            live.doing("Processing turn");
            self.notify.notify_waiters();
            Ok(Some("Handled.".to_owned()))
        })
    }
}

struct TestHarness {
    _dir: TempDir,
    assistant: Arc<RecordingAssistant>,
    state: AppState,
}

async fn boot_state_in(dir_path: &Path) -> (Arc<RecordingAssistant>, AppState) {
    let clock = Arc::new(ManualClock::new(
        "2026-12-06T12:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir_path.join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let assistant = Arc::new(RecordingAssistant::default());

    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        assistant: Arc::clone(&assistant) as _,
        secrets_dir: dir_path.join("secrets"),
        home: Some(dir_path.join("home")),
        plugins: builtin_plugins(),
        ..Dependencies::default()
    };

    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    (assistant, state)
}

async fn setup_app() -> TestHarness {
    let dir = tempfile::tempdir().unwrap();
    let (assistant, state) = boot_state_in(dir.path()).await;
    TestHarness {
        _dir: dir,
        assistant,
        state,
    }
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("jisr-test-desktop"),
            Some("Test"),
            Some("jisr-device-1"),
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

async fn get_json(router: &Router, path: &str, bearer: &str) -> (u16, String) {
    send_req(
        router,
        Request::get(path)
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

async fn post_json(router: &Router, path: &str, bearer: &str, body: Value) -> (u16, String) {
    send_req(
        router,
        Request::post(path)
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn delete_json(router: &Router, path: &str, bearer: &str) -> (u16, String) {
    send_req(
        router,
        Request::delete(path)
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

async fn post_webhook(
    router: &Router,
    connection_id: &str,
    event_name: Option<&str>,
    signature: Option<&str>,
    delivery_id: Option<&str>,
    body: &[u8],
) -> (u16, String) {
    let mut builder = Request::post(format!("/api/plugins/jisr/webhooks/github/{connection_id}"))
        .header("content-type", "application/json");
    if let Some(ev) = event_name {
        builder = builder.header("x-github-event", ev);
    }
    if let Some(sig) = signature {
        builder = builder.header("x-hub-signature-256", sig);
    }
    if let Some(deliv) = delivery_id {
        builder = builder.header("x-github-delivery", deliv);
    }
    send_req(router, builder.body(Body::from(body.to_vec())).unwrap()).await
}

async fn mcp_call(router: &Router, bearer: &str, id: u64, method: &str, params: Value) -> Value {
    let (status, body) = send_req(
        router,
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
    .await;
    assert_eq!(status, 200, "mcp {method} returned {status}: {body}");
    let rpc: RpcResponse = serde_json::from_str(&body).unwrap();
    assert!(
        rpc.result.is_some(),
        "expected result on {method}, got error {:?}",
        rpc.error
    );
    rpc.result.unwrap()
}

async fn wait_for_jisr_sse_event(sse_body: &mut Body, expected_topic: &str) -> PluginLiveEvent {
    let mut buffer = String::new();
    let res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            while let Some(end) = buffer.find("\n\n") {
                let block: String = buffer.drain(..end + 2).collect();
                let mut evt_name: Option<String> = None;
                let mut data_lines: Vec<String> = Vec::new();
                for line in block.lines() {
                    if let Some(ev) = line.strip_prefix("event: ") {
                        evt_name = Some(ev.to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data_lines.push(d.to_owned());
                    }
                }
                if evt_name.as_deref() == Some(opensecond_api::plugins::PLUGIN_EVENT) {
                    let parsed: PluginLiveEvent =
                        serde_json::from_str(&data_lines.join("\n")).unwrap();
                    if parsed.plugin_id == JISR_PLUGIN_ID && parsed.topic == expected_topic {
                        return parsed;
                    }
                }
            }
            let frame = sse_body.frame().await.unwrap().unwrap();
            if let Ok(chunk) = frame.into_data() {
                buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    })
    .await;
    assert!(
        res.is_ok(),
        "timed out waiting for jisr SSE plugin_event '{expected_topic}'"
    );
    res.unwrap()
}

#[derive(Default)]
struct MockGitHubServerState {
    issues_calls: Mutex<u32>,
    pulls_calls: Mutex<u32>,
    comments_calls: Mutex<u32>,
    rate_limit_calls: Mutex<u32>,
    observed_if_none_match: Mutex<Vec<String>>,
}

#[expect(
    clippy::disallowed_methods,
    reason = "in-process loopback mock GitHub REST API v3 test server outside OpenAPI"
)]
async fn start_mock_github_server(
    state: Arc<MockGitHubServerState>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route(
            "/repos/acme-org/widget-api/issues",
            get(|State(st): State<Arc<MockGitHubServerState>>, headers: HeaderMap| async move {
                *st.issues_calls.lock().unwrap() += 1;
                if let Some(inm) = headers
                    .get("if-none-match")
                    .and_then(|v| v.to_str().ok())
                {
                    st.observed_if_none_match.lock().unwrap().push(inm.to_owned());
                    if inm == "\"v1-issues\"" {
                        return StatusCode::NOT_MODIFIED.into_response();
                    }
                }
                let body = json!([{
                    "id": 10042,
                    "number": 42,
                    "title": "Add ETag cursor resume",
                    "body": "Support conditional 304 polling",
                    "state": "open",
                    "html_url": "https://github.com/acme-org/widget-api/issues/42",
                    "user": { "login": "alice-dev" },
                    "labels": [{ "name": "enhancement" }],
                    "created_at": "2026-12-06T10:00:00Z",
                    "updated_at": "2026-12-06T10:05:00Z"
                }]);
                ([(axum::http::header::ETAG, "\"v1-issues\"")], Json(body)).into_response()
            }),
        )
        .route(
            "/repos/acme-org/widget-api/pulls",
            get(|State(st): State<Arc<MockGitHubServerState>>, headers: HeaderMap| async move {
                *st.pulls_calls.lock().unwrap() += 1;
                if let Some(inm) = headers
                    .get("if-none-match")
                    .and_then(|v| v.to_str().ok())
                {
                    st.observed_if_none_match.lock().unwrap().push(inm.to_owned());
                    if inm == "\"v1-pulls\"" {
                        return StatusCode::NOT_MODIFIED.into_response();
                    }
                }
                let body = json!([{
                    "id": 20043,
                    "number": 43,
                    "title": "feat: verify webhook HMAC",
                    "body": "Constant-time signature check",
                    "state": "open",
                    "draft": false,
                    "merged": false,
                    "merged_at": null,
                    "html_url": "https://github.com/acme-org/widget-api/pull/43",
                    "user": { "login": "bob-reviewer" },
                    "labels": [],
                    "head": { "ref": "feat/hmac", "sha": "abc1234" },
                    "base": { "ref": "main" },
                    "created_at": "2026-12-06T10:01:00Z",
                    "updated_at": "2026-12-06T10:06:00Z"
                }]);
                ([(axum::http::header::ETAG, "\"v1-pulls\"")], Json(body)).into_response()
            }),
        )
        .route(
            "/repos/acme-org/widget-api/issues/comments",
            get(|State(st): State<Arc<MockGitHubServerState>>, headers: HeaderMap| async move {
                *st.comments_calls.lock().unwrap() += 1;
                if let Some(inm) = headers
                    .get("if-none-match")
                    .and_then(|v| v.to_str().ok())
                {
                    st.observed_if_none_match.lock().unwrap().push(inm.to_owned());
                    if inm == "\"v1-comments\"" {
                        return StatusCode::NOT_MODIFIED.into_response();
                    }
                }
                let body = json!([{
                    "id": 30088,
                    "body": "Verified ETag caching header.",
                    "html_url": "https://github.com/acme-org/widget-api/issues/42#issuecomment-30088",
                    "issue_url": "https://api.github.com/repos/acme-org/widget-api/issues/42",
                    "user": { "login": "alice-dev" },
                    "created_at": "2026-12-06T10:07:00Z",
                    "updated_at": "2026-12-06T10:07:00Z"
                }]);
                ([(axum::http::header::ETAG, "\"v1-comments\"")], Json(body)).into_response()
            }),
        )
        .route(
            "/repos/acme-org/rate-limit-repo/issues",
            get(|State(st): State<Arc<MockGitHubServerState>>| async move {
                *st.rate_limit_calls.lock().unwrap() += 1;
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after", "120")],
                    Json(json!({ "message": "secondary rate limit" })),
                )
                    .into_response()
            }),
        )
        .with_state(state);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        drop(axum::serve(listener, app).await);
    });
    (addr, task)
}

#[tokio::test]
async fn all_ten_builtin_plugins_register_and_jisr_defaults_fail_open() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let (st, body) = get_json(&router, paths::PLUGINS, &bearer).await;
    assert_eq!(st, 200);
    let page: PluginsPage = serde_json::from_str(&body).unwrap();
    assert_eq!(page.plugins.len(), 22);
    for id in [
        "memory",
        "health",
        "jisr",
        "beliefs",
        "compact",
        "ops",
        "onboarding",
        "calendar",
        "voice",
        "notes",
        "family",
        "theme",
        "calls",
        "hands",
        "messaging",
        "lab",
        "connections",
        "provisioning",
        "screen",
    ] {
        let plugin = page.plugins.iter().find(|p| p.id == id).unwrap();
        assert!(plugin.enabled, "{id} should be enabled");
        assert_eq!(plugin.health.status, PluginHealthStatus::Healthy, "{id}");
    }
    let proactive = page.plugins.iter().find(|p| p.id == "proactive").unwrap();
    assert!(!proactive.enabled, "proactive should default to disabled");

    let jisr = page
        .plugins
        .iter()
        .find(|p| p.id == JISR_PLUGIN_ID)
        .unwrap();
    assert_eq!(jisr.route_prefix.as_deref(), Some("/api/plugins/jisr"));
    assert!(
        jisr.ui_slots
            .iter()
            .any(|s| s.slot == PluginSlotKind::SettingsPanel && s.slot_id == "jisr-settings")
    );

    let (st, body) = get_json(&router, "/api/plugins/jisr/status", &bearer).await;
    assert_eq!(st, 200);
    let status: JisrStatusResponse = serde_json::from_str(&body).unwrap();
    assert!(status.inbound_only);
    assert!(!status.config.enabled);
    assert_eq!(status.storage_mode, JisrStorageMode::InMemory);
    assert_eq!(status.connectors.configured_count, 0);
    assert_eq!(status.stored_events_count, 0);

    let input = TurnContextInput {
        room: RoomId::MAIN,
        message_id: MessageId::new(1),
        prompt_preview: "hello world".to_owned(),
        active_task_id: None,
        project: None,
        remaining_token_budget: 500,
        actor_agent_id: None,
        readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
            space: opensecond_core::SpaceId::PERSONAL,
            room_cutoff: None,
        },
        has_guests_in_room: false,
    };
    let t0 = Instant::now();
    let frames = h.state.plugins().hooks().before_turn_context(&input).await;
    assert!(
        t0.elapsed() < Duration::from_millis(250),
        "before_turn_context elapsed: {:?}",
        t0.elapsed()
    );
    assert!(
        !frames.iter().any(|f| f.source_plugin == JISR_PLUGIN_ID),
        "disabled jisr bridge must emit zero context frames"
    );

    let (st, _) = post_json(&router, "/api/plugins/jisr/sync", &bearer, json!({})).await;
    assert_eq!(st, 503);

    let (st, _) = post_json(
        &router,
        paths::TALK,
        &bearer,
        json!({ "room": 1, "text": "hello jisr fail-open" }),
    )
    .await;
    assert_eq!(st, 200);
    h.assistant.notify.notified().await;
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn jisr_github_webhook_hmac_verification_dedupe_and_sse() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let sse_resp = router
        .clone()
        .oneshot(
            Request::get(paths::LIVE)
                .header("authorization", &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_resp.status().as_u16(), 200);
    let mut sse_body = sse_resp.into_body();

    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/connectors",
        &bearer,
        json!({
            "connectionId": "gh-wh",
            "repos": ["acme-org/widget-api"]
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");

    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/config",
        &bearer,
        json!({ "enabled": true, "injectTurnContext": true }),
    )
    .await;
    assert_eq!(st, 200, "{body}");

    let plugin = h
        .state
        .plugins()
        .plugin_as::<JisrPlugin>(JISR_PLUGIN_ID)
        .unwrap();
    plugin.set_runtime_secret(
        "gh-wh",
        "github_webhook_secret",
        "integration-webhook-secret",
    );

    let payload = br#"{
      "action": "opened",
      "issue": {
        "id": 7101,
        "number": 71,
        "title": "Verify constant-time HMAC",
        "body": "Webhook ingestion path",
        "state": "open",
        "html_url": "https://github.com/acme-org/widget-api/issues/71",
        "user": { "login": "alice-dev" },
        "labels": [{ "name": "security" }],
        "created_at": "2026-12-06T12:00:00Z",
        "updated_at": "2026-12-06T12:01:00Z"
      },
      "repository": { "full_name": "acme-org/widget-api" },
      "sender": { "login": "alice-dev" }
    }"#;

    // Missing or wrong signature -> 401 without Bearer token.
    let (st, _) = post_webhook(
        &router,
        "gh-wh",
        Some("issues"),
        None,
        Some("d-bad"),
        payload,
    )
    .await;
    assert_eq!(st, 401);
    let (st, _) = post_webhook(
        &router,
        "gh-wh",
        Some("issues"),
        Some("sha256=0000000000000000000000000000000000000000000000000000000000000000"),
        Some("d-bad2"),
        payload,
    )
    .await;
    assert_eq!(st, 401);

    // Valid X-Hub-Signature-256 -> 200 emitted + LiveHub SSE notification.
    let sig = compute_signature_256(b"integration-webhook-secret", payload).unwrap();
    let (st, body) = post_webhook(
        &router,
        "gh-wh",
        Some("issues"),
        Some(&sig),
        Some("deliv-71"),
        payload,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let wh: JisrWebhookResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(wh.status, JisrWebhookStatus::Emitted);

    let sse_evt = wait_for_jisr_sse_event(&mut sse_body, "signal_ingested").await;
    assert_eq!(sse_evt.payload["connectionId"], "gh-wh");
    assert_eq!(sse_evt.payload["account"], "acme-org/widget-api");

    // Replayed identical delivery -> Duplicate.
    let (st, body) = post_webhook(
        &router,
        "gh-wh",
        Some("issues"),
        Some(&sig),
        Some("deliv-71"),
        payload,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let dup: JisrWebhookResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(dup.status, JisrWebhookStatus::Duplicate);

    // Signed ping -> Ignored.
    let ping_body = br#"{"zen":"Keep it logically awesome."}"#;
    let ping_sig = compute_signature_256(b"integration-webhook-secret", ping_body).unwrap();
    let (st, body) = post_webhook(
        &router,
        "gh-wh",
        Some("ping"),
        Some(&ping_sig),
        Some("deliv-ping"),
        ping_body,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let ping_res: JisrWebhookResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(ping_res.status, JisrWebhookStatus::Ignored);

    let (st, body) = get_json(
        &router,
        "/api/plugins/jisr/events?connectionId=gh-wh",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let events: JisrEventsResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(events.total, 1);
    assert_eq!(events.events[0].account, "acme-org/widget-api");
    assert_eq!(
        events.events[0].thread_key.as_deref(),
        Some("acme-org/widget-api#71")
    );

    // Opt-in before_turn_context emits a bounded frame within ADR 0042's 250 ms phase cap.
    let t0 = Instant::now();
    let frames = h
        .state
        .plugins()
        .hooks()
        .before_turn_context(&TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(2),
            prompt_preview: "what arrived via webhook?".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 400,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        })
        .await;
    assert!(
        t0.elapsed() < Duration::from_millis(250),
        "before_turn_context took {:?}",
        t0.elapsed()
    );
    let jisr_frame = frames
        .iter()
        .find(|f| f.source_plugin == JISR_PLUGIN_ID)
        .expect("expected jisr context frame");
    assert!(jisr_frame.content.contains("acme-org/widget-api#71"));

    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn jisr_github_rest_poll_etag_rate_limit_and_sqlite_cursor_resume() {
    let mock_state = Arc::new(MockGitHubServerState::default());
    let (mock_addr, mock_task) = start_mock_github_server(Arc::clone(&mock_state)).await;
    let mock_base = format!("http://{mock_addr}");

    let dir = tempfile::tempdir().unwrap();
    let sqlite_path = dir.path().join("jisr-state.db").display().to_string();

    // Session 1: configure file-backed Jisr SQLite, poll issues/pulls/comments, persist ETags.
    {
        let (_assistant, state) = boot_state_in(dir.path()).await;
        let bearer = sign_in_bearer(&state).await;
        let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

        let (st, body) = post_json(
            &router,
            "/api/plugins/jisr/config",
            &bearer,
            json!({
                "enabled": true,
                "sqlitePath": sqlite_path,
            }),
        )
        .await;
        assert_eq!(st, 200, "{body}");

        let (st, body) = post_json(
            &router,
            "/api/plugins/jisr/connectors",
            &bearer,
            json!({
                "connectionId": "gh-poll",
                "apiBaseUrl": mock_base,
                "repos": ["acme-org/widget-api"],
                "allowUnauthenticated": true
            }),
        )
        .await;
        assert_eq!(st, 200, "{body}");

        let (st, body) = post_json(
            &router,
            "/api/plugins/jisr/sync",
            &bearer,
            json!({ "connectionId": "gh-poll" }),
        )
        .await;
        assert_eq!(st, 200, "{body}");
        let sync1: JisrSyncResponse = serde_json::from_str(&body).unwrap();
        assert_eq!(sync1.total_emitted, 3);
        assert_eq!(sync1.results[0].outcome, JisrSyncOutcomeKind::Synced);

        let (st, body) = get_json(&router, "/api/plugins/jisr/connectors", &bearer).await;
        assert_eq!(st, 200);
        let conns: JisrConnectorsResponse = serde_json::from_str(&body).unwrap();
        let gh_poll = conns
            .connections
            .iter()
            .find(|c| c.connection_id == "gh-poll")
            .unwrap();
        assert!(gh_poll.cursor.has_cursor);
        assert_eq!(gh_poll.cursor.tracked_streams, 3);
        assert_eq!(gh_poll.stored_events_count, 3);

        state.plugins().shutdown(Duration::from_secs(2)).await;
    }

    // Session 2: fresh AppState on the same DB resumes from SQLite cursor with If-None-Match -> 304.
    {
        let (_assistant, state) = boot_state_in(dir.path()).await;
        let bearer = sign_in_bearer(&state).await;
        let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

        let (st, body) = post_json(
            &router,
            "/api/plugins/jisr/sync",
            &bearer,
            json!({ "connectionId": "gh-poll" }),
        )
        .await;
        assert_eq!(st, 200, "{body}");
        let sync2: JisrSyncResponse = serde_json::from_str(&body).unwrap();
        assert_eq!(sync2.total_emitted, 0);
        assert_eq!(sync2.results[0].outcome, JisrSyncOutcomeKind::Synced);

        let inm = mock_state.observed_if_none_match.lock().unwrap().clone();
        assert!(inm.contains(&"\"v1-issues\"".to_owned()), "{inm:?}");
        assert!(inm.contains(&"\"v1-pulls\"".to_owned()), "{inm:?}");
        assert!(inm.contains(&"\"v1-comments\"".to_owned()), "{inm:?}");

        let (st, body) = get_json(&router, "/api/plugins/jisr/events", &bearer).await;
        assert_eq!(st, 200);
        let events: JisrEventsResponse = serde_json::from_str(&body).unwrap();
        assert_eq!(events.total, 3);

        // Configure rate-limited repo -> 429 Retry-After transitions health to Warn and defers next sync.
        let (st, body) = post_json(
            &router,
            "/api/plugins/jisr/connectors",
            &bearer,
            json!({
                "connectionId": "gh-rl",
                "apiBaseUrl": mock_base,
                "repos": ["acme-org/rate-limit-repo"],
                "pollIssues": true,
                "pollPulls": false,
                "pollIssueComments": false,
                "allowUnauthenticated": true
            }),
        )
        .await;
        assert_eq!(st, 200, "{body}");

        let (st, body) = post_json(
            &router,
            "/api/plugins/jisr/sync",
            &bearer,
            json!({ "connectionId": "gh-rl" }),
        )
        .await;
        assert_eq!(st, 200, "{body}");
        let rl1: JisrSyncResponse = serde_json::from_str(&body).unwrap();
        assert_eq!(rl1.results[0].outcome, JisrSyncOutcomeKind::Failed);

        let (st, body) = get_json(&router, "/api/plugins/jisr/connectors", &bearer).await;
        assert_eq!(st, 200);
        let conns: JisrConnectorsResponse = serde_json::from_str(&body).unwrap();
        let rl_conn = conns
            .connections
            .iter()
            .find(|c| c.connection_id == "gh-rl")
            .unwrap();
        assert_eq!(rl_conn.health.status, JisrHealthBand::Warn);
        assert!(rl_conn.health.next_retry_at_utc.is_some());

        let (st, body) = post_json(
            &router,
            "/api/plugins/jisr/sync",
            &bearer,
            json!({ "connectionId": "gh-rl" }),
        )
        .await;
        assert_eq!(st, 200, "{body}");
        let rl2: JisrSyncResponse = serde_json::from_str(&body).unwrap();
        assert_eq!(rl2.results[0].outcome, JisrSyncOutcomeKind::Deferred);
        assert_eq!(*mock_state.rate_limit_calls.lock().unwrap(), 1);

        state.plugins().shutdown(Duration::from_secs(2)).await;
    }

    mock_task.abort();
}

#[tokio::test]
async fn jisr_mcp_tools_status_recent_and_sync() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let mock_state = Arc::new(MockGitHubServerState::default());
    let (mock_addr, mock_task) = start_mock_github_server(mock_state).await;

    let _ = post_json(
        &router,
        "/api/plugins/jisr/config",
        &bearer,
        json!({ "enabled": true }),
    )
    .await;
    let _ = post_json(
        &router,
        "/api/plugins/jisr/connectors",
        &bearer,
        json!({
            "connectionId": "gh-mcp",
            "apiBaseUrl": format!("http://{mock_addr}"),
            "repos": ["acme-org/widget-api"],
            "allowUnauthenticated": true
        }),
    )
    .await;

    let agent_token = h
        .state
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
    let init_val = mcp_call(
        &router,
        &agent_bearer,
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "jisr-test", "version": "1.0" }
        }),
    )
    .await;
    let _init: InitializeResult = serde_json::from_value(init_val).unwrap();

    let list_val = mcp_call(&router, &agent_bearer, 2, "tools/list", json!({})).await;
    let tools: ToolsList = serde_json::from_value(list_val).unwrap();
    let more_desc = tools
        .tools
        .iter()
        .find(|t| t.name == "more_tools")
        .map_or_default(|t| t.description.as_str());
    for name in ["jisr_status", "jisr_recent", "jisr_sync"] {
        assert!(
            !tools.tools.iter().any(|t| t.name == name),
            "{name} should be lazy, not eager"
        );
        assert!(
            more_desc
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|tok| tok == name),
            "missing lazy tool {name} from more_tools: {more_desc}"
        );
    }

    let status_val = mcp_call(
        &router,
        &agent_bearer,
        3,
        "tools/call",
        json!({ "name": "jisr_status", "arguments": {} }),
    )
    .await;
    let status_res: CallToolResult = serde_json::from_value(status_val).unwrap();
    assert_ne!(status_res.is_error, Some(true));

    let sync_val = mcp_call(
        &router,
        &agent_bearer,
        4,
        "tools/call",
        json!({ "name": "jisr_sync", "arguments": { "connectionId": "gh-mcp" } }),
    )
    .await;
    let sync_res: CallToolResult = serde_json::from_value(sync_val).unwrap();
    assert_ne!(sync_res.is_error, Some(true));

    let recent_val = mcp_call(
        &router,
        &agent_bearer,
        5,
        "tools/call",
        json!({ "name": "jisr_recent", "arguments": { "connectionId": "gh-mcp", "limit": 5 } }),
    )
    .await;
    let recent_res: CallToolResult = serde_json::from_value(recent_val).unwrap();
    assert_ne!(recent_res.is_error, Some(true));

    mock_task.abort();
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn jisr_openapi_status_coverage() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/jisr/") {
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
    let mut check = |method: &str, path: &str, status: u16, body: &str| {
        observed.insert((method.to_owned(), path.to_owned(), status));
        let op = &doc["paths"][path][method.to_lowercase()];
        let resp = &op["responses"][&status.to_string()];
        assert!(
            resp.is_object(),
            "undocumented {method} {path} {status}: {body}"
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
                "{method} {path} {status} schema errors"
            );
        }
    };

    // 401 on bearer routes without Authorization
    for (method, path, doc_path) in [
        (
            "GET",
            "/api/plugins/jisr/status",
            "/api/plugins/jisr/status",
        ),
        (
            "POST",
            "/api/plugins/jisr/config",
            "/api/plugins/jisr/config",
        ),
        (
            "GET",
            "/api/plugins/jisr/connectors",
            "/api/plugins/jisr/connectors",
        ),
        (
            "POST",
            "/api/plugins/jisr/connectors",
            "/api/plugins/jisr/connectors",
        ),
        (
            "DELETE",
            "/api/plugins/jisr/connectors/c1",
            "/api/plugins/jisr/connectors/{connection_id}",
        ),
        (
            "GET",
            "/api/plugins/jisr/events",
            "/api/plugins/jisr/events",
        ),
        ("POST", "/api/plugins/jisr/sync", "/api/plugins/jisr/sync"),
    ] {
        let req = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let (st, body) = send_req(&router, req).await;
        assert_eq!(st, 401, "{method} {path} expected 401");
        check(method, doc_path, st, &body);
    }

    // 401 on webhook without valid signature
    let (st, body) = post_webhook(&router, "missing", Some("issues"), None, None, b"{}").await;
    assert_eq!(st, 401);
    check(
        "POST",
        "/api/plugins/jisr/webhooks/github/{connection_id}",
        st,
        &body,
    );

    // 200 on status and connectors while disabled
    let (st, body) = get_json(&router, "/api/plugins/jisr/status", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/jisr/status", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/jisr/connectors", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/jisr/connectors", st, &body);

    // 503 on sync while disabled
    let (st, body) = post_json(&router, "/api/plugins/jisr/sync", &bearer, json!({})).await;
    assert_eq!(st, 503);
    check("POST", "/api/plugins/jisr/sync", st, &body);

    // 400 validations
    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/config",
        &bearer,
        json!({ "pollIntervalSecs": 1 }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/jisr/config", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/connectors",
        &bearer,
        json!({ "connectionId": "bad/id", "repos": [] }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/jisr/connectors", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/jisr/events?limit=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/jisr/events", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/sync",
        &bearer,
        json!({ "connectionId": "" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/jisr/sync", st, &body);

    // 404 on unknown connection delete
    let (st, body) = delete_json(&router, "/api/plugins/jisr/connectors/nope", &bearer).await;
    assert_eq!(st, 404);
    check(
        "DELETE",
        "/api/plugins/jisr/connectors/{connection_id}",
        st,
        &body,
    );

    // Configure connector + secret while disabled -> signed webhook returns 503
    let mock_state = Arc::new(MockGitHubServerState::default());
    let (mock_addr, mock_task) = start_mock_github_server(mock_state).await;

    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/connectors",
        &bearer,
        json!({
            "connectionId": "cov-conn",
            "apiBaseUrl": format!("http://{mock_addr}"),
            "repos": ["acme-org/widget-api"],
            "allowUnauthenticated": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let _: JisrConnectionView = serde_json::from_str(&body).unwrap();
    check("POST", "/api/plugins/jisr/connectors", st, &body);

    let plugin = h
        .state
        .plugins()
        .plugin_as::<JisrPlugin>(JISR_PLUGIN_ID)
        .unwrap();
    plugin.set_runtime_secret("cov-conn", "github_webhook_secret", "cov-secret");

    let wh_body = br#"{"zen":"ok"}"#;
    let wh_sig = compute_signature_256(b"cov-secret", wh_body).unwrap();
    let (st, body) = post_webhook(
        &router,
        "cov-conn",
        Some("ping"),
        Some(&wh_sig),
        None,
        wh_body,
    )
    .await;
    assert_eq!(st, 503);
    check(
        "POST",
        "/api/plugins/jisr/webhooks/github/{connection_id}",
        st,
        &body,
    );

    // Enable plugin -> 200 config, 404 sync unknown, 200 sync, 200 events, 400 webhook missing event, 200 webhook, 200 delete
    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/config",
        &bearer,
        json!({ "enabled": true }),
    )
    .await;
    assert_eq!(st, 200);
    let _: JisrConfigView = serde_json::from_str(&body).unwrap();
    check("POST", "/api/plugins/jisr/config", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/sync",
        &bearer,
        json!({ "connectionId": "nope" }),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", "/api/plugins/jisr/sync", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/jisr/sync",
        &bearer,
        json!({ "connectionId": "cov-conn" }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/jisr/sync", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/jisr/events", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/jisr/events", st, &body);

    let (st, body) = post_webhook(&router, "cov-conn", None, Some(&wh_sig), None, wh_body).await;
    assert_eq!(st, 400);
    check(
        "POST",
        "/api/plugins/jisr/webhooks/github/{connection_id}",
        st,
        &body,
    );

    let (st, body) = post_webhook(
        &router,
        "cov-conn",
        Some("ping"),
        Some(&wh_sig),
        None,
        wh_body,
    )
    .await;
    assert_eq!(st, 200);
    check(
        "POST",
        "/api/plugins/jisr/webhooks/github/{connection_id}",
        st,
        &body,
    );

    let (st, body) = delete_json(&router, "/api/plugins/jisr/connectors/cov-conn", &bearer).await;
    assert_eq!(st, 200);
    let del: JisrDeleteConnectionResponse = serde_json::from_str(&body).unwrap();
    assert!(del.deleted);
    check(
        "DELETE",
        "/api/plugins/jisr/connectors/{connection_id}",
        st,
        &body,
    );

    assert_eq!(
        observed, expected_statuses,
        "Jisr plugin OpenAPI statuses mismatch"
    );

    mock_task.abort();
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}
