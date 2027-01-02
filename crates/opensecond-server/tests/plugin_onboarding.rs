//! End-to-end integration tests for `opensecond-plugin-onboarding` in its own test binary.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-step onboarding HTTP, SSE, hook, and MCP flows concisely"
)]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::IntoResponse;
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::agent_provider::ProviderModel;
use opensecond_api::auth::{AuthReply, PairingCode};
use opensecond_api::chat::{ChatPage, MessageBlock};
use opensecond_api::mcp::{CallToolResult, RpcResponse, ToolsList};
use opensecond_api::onboarding::{
    HostingMode, ONBOARDING_CHANGED_EVENT, OnboardingChangedEvent, OnboardingOpenStepResponse,
    OnboardingSeedResponse, OnboardingStage, OnboardingStateResponse, OnboardingStepId,
    OnboardingStepOpenMode, OnboardingStepStatus,
};
use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginsPage};
use opensecond_api::state::State;
use opensecond_core::{DeviceDetails, ManualClock, MessageId, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl, SettingKey};
use opensecond_plugin_onboarding::ONBOARDING_PLUGIN_ID;
use opensecond_plugin_sdk::TurnContextInput;
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::{AuthMode, HostingConfig, HostingModeArg};
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::agent_provider::{ProviderApi, ProviderCheck, Target};
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct CountingAssistant {
    calls: Mutex<u32>,
}

impl Assistant for CountingAssistant {
    fn respond(
        &self,
        _turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            *self.calls.lock().unwrap() += 1;
            live.doing("Thinking");
            Ok(Some("Handled.".to_owned()))
        })
    }
}

#[derive(Debug)]
struct FakeProviderApi;

impl ProviderApi for FakeProviderApi {
    fn check<'a>(&'a self, _target: &'a Target) -> BoxFuture<'a, ProviderCheck> {
        Box::pin(async {
            ProviderCheck::Accepted(vec![ProviderModel {
                id: "claude-sonnet-4".to_owned(),
                name: Some("Claude Sonnet 4".to_owned()),
            }])
        })
    }
}

struct FakeMcp {
    base: String,
}

impl FakeMcp {
    #[expect(
        clippy::disallowed_methods,
        reason = "ephemeral stand-in MCP server for connection integration testing"
    )]
    async fn serve() -> Arc<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let me = Arc::new(Self { base });
        let router = Router::new().route(
            "/mcp",
            axum::routing::post(|_headers: HeaderMap, body: Bytes| async move {
                let message: Value = serde_json::from_slice(&body).unwrap();
                let Some(id) = message.get("id").cloned() else {
                    return StatusCode::ACCEPTED.into_response();
                };
                let result = match message["method"].as_str().unwrap_or_default() {
                    "initialize" => json!({
                        "protocolVersion": "2025-06-18",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "notion", "version": "1.0.0", "title": "Notion" },
                    }),
                    "tools/list" => json!({
                        "tools": [{
                            "name": "search_pages",
                            "description": "Search Notion pages",
                            "inputSchema": { "type": "object" },
                            "annotations": { "readOnlyHint": true }
                        }]
                    }),
                    _ => json!({}),
                };
                axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
            }),
        );
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        me
    }
}

struct TestHarness {
    dir: TempDir,
    assistant: Arc<CountingAssistant>,
    state: AppState,
    db: Database,
    router: Router,
    bearer: String,
    room_bearer: String,
}

impl TestHarness {
    async fn new() -> Self {
        Self::with_deps(|deps| deps).await
    }

    async fn with_deps(customize: impl FnOnce(Dependencies) -> Dependencies) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self::boot_in(dir, customize).await
    }

    async fn boot_in(dir: TempDir, customize: impl FnOnce(Dependencies) -> Dependencies) -> Self {
        let dir_path = dir.path().to_path_buf();
        let clock = Arc::new(ManualClock::new(
            "2026-12-17T10:00:00Z".parse::<Timestamp>().unwrap(),
        ));
        let url = DatabaseUrl::from_path(&dir_path.join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let assistant = Arc::new(CountingAssistant::default());

        let mut deps = Dependencies {
            clock,
            random: Arc::new(OsRandom),
            assistant: Arc::clone(&assistant) as _,
            provider_api: Arc::new(FakeProviderApi),
            secrets_dir: dir_path.join("secrets"),
            home: Some(dir_path.join("home")),
            plugins: builtin_plugins(),
            ..Dependencies::default()
        };
        deps.connections.allow_loopback = true;
        deps = customize(deps);

        let state = AppState::new(&db, deps, AuthMode::Enforce);
        state.plugins().boot().await.unwrap();
        let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
        let session = state
            .auth()
            .open_session(&DeviceDetails::new(
                Some("Workstation"),
                Some("Desktop"),
                Some("desktop-install-1"),
            ))
            .await
            .unwrap();
        let bearer = format!("Bearer {}", session.tokens.access.as_str());
        let room_token = state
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
        let room_bearer = format!("Bearer {}", room_token.as_str());
        Self {
            dir,
            assistant,
            state,
            db,
            router,
            bearer,
            room_bearer,
        }
    }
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

async fn post_json(
    router: &Router,
    path: &str,
    bearer: &str,
    body: Option<Value>,
) -> (u16, String) {
    let mut builder = Request::post(path).header("authorization", bearer);
    let body = match body {
        Some(val) => {
            builder = builder.header("content-type", "application/json");
            Body::from(val.to_string())
        }
        None => Body::empty(),
    };
    send_req(router, builder.body(body).unwrap()).await
}

async fn put_json(router: &Router, path: &str, bearer: &str, body: Value) -> (u16, String) {
    send_req(
        router,
        Request::put(path)
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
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
    rpc.result.expect("expected RPC result")
}

async fn wait_for_onboarding_sse(sse_body: &mut Body) -> OnboardingChangedEvent {
    let mut buffer = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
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
                if evt_name.as_deref() == Some(ONBOARDING_CHANGED_EVENT) {
                    return serde_json::from_str(&data_lines.join("\n")).unwrap();
                }
            }
            let frame = sse_body.frame().await.unwrap().unwrap();
            if let Ok(chunk) = frame.into_data() {
                buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    })
    .await
    .expect("timed out waiting for onboarding_changed SSE event")
}

#[tokio::test]
async fn fresh_workspace_evaluates_9_steps_and_live_truth_overrides_skip() {
    let h = TestHarness::new().await;

    let (st, raw) = get_json(&h.router, paths::PLUGINS, &h.bearer).await;
    assert_eq!(st, 200);
    let plugins: PluginsPage = serde_json::from_str(&raw).unwrap();
    assert_eq!(plugins.plugins.len(), 27);
    let ob = plugins
        .plugins
        .iter()
        .find(|p| p.id == ONBOARDING_PLUGIN_ID)
        .unwrap();
    assert_eq!(ob.route_prefix.as_deref(), Some(paths::ONBOARDING));
    assert_eq!(ob.health.status, PluginHealthStatus::Healthy);

    let (st, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    assert_eq!(st, 200);
    let state: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(state.total_count, 9);
    assert_eq!(state.required_total_count, 7);
    assert_eq!(state.steps.len(), 9);
    assert_eq!(state.stage, OnboardingStage::New);
    assert_eq!(state.done_count, 0);
    assert!(!state.dismissed);
    assert!(!state.completed);
    assert_eq!(state.next_step_id, Some(OnboardingStepId::ConnectAi));

    // Skip connect_apps and spaces; both show Skipped.
    for step_id in ["connect_apps", "spaces"] {
        let (st, raw) = post_json(
            &h.router,
            &paths::onboarding_step(step_id),
            &h.bearer,
            Some(json!({ "action": "skip" })),
        )
        .await;
        assert_eq!(st, 200, "{raw}");
    }
    let (_, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    let skipped: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(skipped.steps[1].status, OnboardingStepStatus::Skipped);
    assert_eq!(skipped.steps[7].status, OnboardingStepStatus::Skipped);

    // Connect a real MCP server -> connect_apps flips to Done via live truth despite prior skip.
    let mcp = FakeMcp::serve().await;
    let (st, raw) = post_json(
        &h.router,
        paths::CONNECTION_MCP,
        &h.bearer,
        Some(json!({ "url": format!("{}/mcp", mcp.base), "name": "notion" })),
    )
    .await;
    assert_eq!(st, 201, "{raw}");

    // Create a second Space -> optional spaces step flips to Done via live truth despite skip.
    let (st, raw) = post_json(
        &h.router,
        paths::SPACES,
        &h.bearer,
        Some(json!({ "name": "Work" })),
    )
    .await;
    assert_eq!(st, 201, "{raw}");

    // Configure an AI provider -> connect_ai flips to Done.
    let (st, raw) = put_json(
        &h.router,
        paths::AGENT_PROVIDER,
        &h.bearer,
        json!({ "provider": "anthropic", "apiKey": "sk-ant-test-key" }),
    )
    .await;
    assert_eq!(st, 200, "{raw}");

    let (_, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    let updated: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(updated.steps[0].status, OnboardingStepStatus::Done);
    assert!(updated.steps[0].live_done);
    assert_eq!(updated.steps[1].status, OnboardingStepStatus::Done);
    assert!(updated.steps[1].live_done);
    assert_eq!(updated.steps[7].status, OnboardingStepStatus::Done);
    assert!(updated.steps[7].live_done);
}

#[tokio::test]
async fn phone_app_distinguishes_desktop_from_mobile_platform_and_push_device() {
    let h = TestHarness::new().await;

    // Pair another desktop device explicitly tagged as macos -> phone_app stays Todo.
    let (_, code_raw) = post_json(&h.router, paths::PAIR_NEW, &h.bearer, None).await;
    let code: PairingCode = serde_json::from_str(&code_raw).unwrap();
    let (st, _) = send_req(
        &h.router,
        Request::post(paths::PAIR)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "code": code.code,
                    "name": "Laptop",
                    "model": "MacBook",
                    "install": "mac-2",
                    "platform": "macos"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200);

    let (_, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    let state: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(state.steps[6].id, OnboardingStepId::PhoneApp);
    assert_eq!(state.steps[6].status, OnboardingStepStatus::Todo);

    // Pair an iOS mobile device -> phone_app immediately flips to Done.
    let (_, code_raw) = post_json(&h.router, paths::PAIR_NEW, &h.bearer, None).await;
    let code: PairingCode = serde_json::from_str(&code_raw).unwrap();
    let (st, auth_raw) = send_req(
        &h.router,
        Request::post(paths::PAIR)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "code": code.code,
                    "name": "Owner Phone",
                    "model": "Phone",
                    "install": "ios-1",
                    "platform": "ios"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200, "{auth_raw}");
    let paired: AuthReply = serde_json::from_str(&auth_raw).unwrap();
    assert!(paired.access.is_some());

    let (_, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    let after_ios: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(after_ios.steps[6].status, OnboardingStepStatus::Done);
    assert!(after_ios.steps[6].live_done);

    // Separate harness: desktop-only device without mobile platform tag registers an APNs push
    // token -> phone_app also flips to Done.
    let h2 = TestHarness::new().await;
    let (_, raw) = get_json(&h2.router, paths::ONBOARDING, &h2.bearer).await;
    let s0: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(s0.steps[6].status, OnboardingStepStatus::Todo);

    let apns_hex = "a".repeat(64);
    let (st, _) = post_json(
        &h2.router,
        paths::DEVICES,
        &h2.bearer,
        Some(json!({ "token": apns_hex, "env": "sandbox" })),
    )
    .await;
    assert_eq!(st, 200);

    let (_, raw) = get_json(&h2.router, paths::ONBOARDING, &h2.bearer).await;
    let s1: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(s1.steps[6].status, OnboardingStepStatus::Done);
}

#[tokio::test]
async fn seed_is_idempotent_only_when_main_is_empty_and_persists_message_blocks() {
    let h = TestHarness::new().await;

    let (st, raw) = post_json(&h.router, paths::ONBOARDING_SEED, &h.bearer, None).await;
    assert_eq!(st, 200, "{raw}");
    let first: OnboardingSeedResponse = serde_json::from_str(&raw).unwrap();
    assert!(first.seeded);
    let seeded_msg = first.message.expect("seeded message returned");
    assert!(matches!(
        seeded_msg.blocks.first(),
        Some(MessageBlock::FirstSteps(b)) if b.total_count == 9
    ));

    // Hydrated in GET /api/history and GET /api/state.
    let (st, raw) = get_json(&h.router, paths::HISTORY, &h.bearer).await;
    assert_eq!(st, 200);
    let history: ChatPage = serde_json::from_str(&raw).unwrap();
    assert_eq!(history.chat.len(), 1);
    assert_eq!(history.chat[0].blocks.len(), 1);
    assert!(matches!(
        history.chat[0].blocks[0],
        MessageBlock::FirstSteps(_)
    ));

    let (st, raw) = get_json(&h.router, paths::STATE, &h.bearer).await;
    assert_eq!(st, 200);
    let room_state: State = serde_json::from_str(&raw).unwrap();
    assert_eq!(room_state.chat.len(), 1);
    assert!(matches!(
        room_state.chat[0].blocks.first(),
        Some(MessageBlock::FirstSteps(_))
    ));

    // Calling /seed again is a no-op.
    let (st, raw) = post_json(&h.router, paths::ONBOARDING_SEED, &h.bearer, None).await;
    assert_eq!(st, 200);
    let second: OnboardingSeedResponse = serde_json::from_str(&raw).unwrap();
    assert!(!second.seeded);
    assert!(second.message.is_none());

    // Non-empty # Main never seeds even on first call.
    let h2 = TestHarness::new().await;
    h2.state
        .talk()
        .post_user_message(RoomId::MAIN, "Hello before onboarding seed".to_owned())
        .await
        .unwrap();
    let (st, raw) = post_json(&h2.router, paths::ONBOARDING_SEED, &h2.bearer, None).await;
    assert_eq!(st, 200);
    let non_empty: OnboardingSeedResponse = serde_json::from_str(&raw).unwrap();
    assert!(!non_empty.seeded);
    assert!(non_empty.message.is_none());

    // Deleting messages cascades message_blocks via ON DELETE CASCADE.
    let url = DatabaseUrl::from_path(&h.dir.path().join("opensecond.db")).unwrap();
    let conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    sea_orm::ConnectionTrait::execute_unprepared(
        &conn,
        &format!(
            "PRAGMA foreign_keys = ON; DELETE FROM messages WHERE id = {};",
            seeded_msg.id.get()
        ),
    )
    .await
    .unwrap();
    conn.close().await.unwrap();
    let remaining =
        h.db.message_blocks()
            .of_messages(&[MessageId::new(seeded_msg.id.get())])
            .await
            .unwrap();
    assert!(remaining.is_empty());
}

#[tokio::test]
async fn open_steps_produce_zero_llm_instant_blocks_and_open_core_hosting_choices() {
    let h = TestHarness::new().await;

    for (step_id, expected_kind) in [
        ("connect_apps", "connect_apps"),
        ("meet_agents", "agents_intro"),
        ("memory", "memory_intro"),
        ("hosting_devices", "hosting_choices"),
        ("phone_app", "phone_pair_qr"),
    ] {
        let (st, raw) = post_json(
            &h.router,
            &paths::onboarding_step_open(step_id),
            &h.bearer,
            None,
        )
        .await;
        assert_eq!(st, 200, "step {step_id}: {raw}");
        let opened: OnboardingOpenStepResponse = serde_json::from_str(&raw).unwrap();
        assert_eq!(opened.mode, OnboardingStepOpenMode::InstantBlock);
        assert!(opened.user_message.is_some());
        assert_eq!(opened.blocks.len(), 1);
        assert_eq!(opened.blocks[0].kind(), expected_kind);
        if let MessageBlock::HostingChoices(hosting) = &opened.blocks[0] {
            assert_eq!(hosting.options.len(), 2);
            assert_eq!(hosting.current_mode, HostingMode::Local);
        }
        if let MessageBlock::PhonePairQr(qr) = &opened.blocks[0] {
            assert!(qr.code.as_deref().is_some_and(|c| !c.is_empty()));
        }
    }

    for guided_step in ["first_task", "spaces", "goals"] {
        let (st, raw) = post_json(
            &h.router,
            &paths::onboarding_step_open(guided_step),
            &h.bearer,
            None,
        )
        .await;
        assert_eq!(st, 200, "{raw}");
        let opened: OnboardingOpenStepResponse = serde_json::from_str(&raw).unwrap();
        assert_eq!(opened.mode, OnboardingStepOpenMode::GuidedPrompt);
        assert_ne!(opened.suggested_replies, Vec::new());
    }

    // Zero LLM assistant runs were invoked across all instant/guided open calls.
    assert_eq!(*h.assistant.calls.lock().unwrap(), 0);

    // Server configured with optional open-core HostingConfig surfaces 3 choices.
    let h_hosted = TestHarness::with_deps(|mut deps| {
        deps.hosting = HostingConfig {
            mode: Some(HostingModeArg::Hosted),
            hosted_provider_name: Some("Example Cloud".to_owned()),
            hosted_provider_summary: Some("Managed hosting instance".to_owned()),
            hosted_provider_url: Some("https://cloud.example.com".to_owned()),
        };
        deps
    })
    .await;
    let (st, raw) = post_json(
        &h_hosted.router,
        &paths::onboarding_step_open("hosting_devices"),
        &h_hosted.bearer,
        None,
    )
    .await;
    assert_eq!(st, 200, "{raw}");
    let opened: OnboardingOpenStepResponse = serde_json::from_str(&raw).unwrap();
    let Some(MessageBlock::HostingChoices(hc)) = opened.blocks.first() else {
        panic!("expected hosting_choices block");
    };
    assert_eq!(hc.options.len(), 3);
    assert_eq!(hc.current_mode, HostingMode::Hosted);
    assert_eq!(hc.options[2].mode, HostingMode::Hosted);
    assert_eq!(hc.options[2].title, "Example Cloud");
    assert_eq!(
        hc.options[2].url.as_deref(),
        Some("https://cloud.example.com")
    );
}

#[tokio::test]
async fn first_task_attaches_one_shot_how_tasks_work_and_hook_drops_to_zero_when_done_or_dismissed()
{
    let h = TestHarness::new().await;

    let input_main = TurnContextInput {
        room: RoomId::MAIN,
        message_id: MessageId::new(1),
        prompt_preview: "hello".to_owned(),
        active_task_id: None,
        project: None,
        remaining_token_budget: 256,
        actor_agent_id: None,
        readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
            space: opensecond_core::SpaceId::PERSONAL,
            room_cutoff: None,
        },
        has_guests_in_room: false,
    };
    assert_eq!(
        h.state
            .plugins()
            .hooks()
            .before_turn_context(&input_main)
            .await,
        Vec::new()
    );

    let (st, raw) = post_json(&h.router, paths::ONBOARDING_SEED, &h.bearer, None).await;
    assert_eq!(st, 200, "{raw}");
    let seed_res: OnboardingSeedResponse = serde_json::from_str(&raw).unwrap();
    assert!(seed_res.seeded);

    let frames = h
        .state
        .plugins()
        .hooks()
        .before_turn_context(&input_main)
        .await;
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].source_plugin, ONBOARDING_PLUGIN_ID);

    // Non-Main rooms get 0 bytes.
    let non_main = TurnContextInput {
        room: RoomId::new(999),
        ..input_main.clone()
    };
    assert_eq!(
        h.state
            .plugins()
            .hooks()
            .before_turn_context(&non_main)
            .await
            .len(),
        0
    );

    // First task created via POST /api/tasks + OnTaskEventHook attaches how_tasks_work once.
    let (st, raw) = post_json(
        &h.router,
        paths::TASKS,
        &h.bearer,
        Some(json!({
            "title": "My very first task",
            "body": "Verify first task onboarding card."
        })),
    )
    .await;
    assert_eq!(st, 200, "{raw}");
    let first_task_id = serde_json::from_str::<Value>(&raw).unwrap()["id"]
        .as_i64()
        .unwrap();
    h.state
        .plugins()
        .hooks()
        .on_task_event(opensecond_plugin_sdk::TaskLifecycleEvent {
            task_id: opensecond_core::task::TaskId::new(first_task_id),
            kind: opensecond_plugin_sdk::TaskLifecycleKind::Created,
            status: Some(opensecond_core::task::Status::Todo),
            previous_status: None,
            title: Some("My very first task".to_owned()),
            summary: None,
            occurred_at: Timestamp::now(),
        });

    // Allow async OnTaskEventHook post-commit dispatch to complete.
    h.state
        .plugins()
        .hooks()
        .drain(Duration::from_secs(2))
        .await;

    // Second task does NOT emit a second how_tasks_work card.
    let (st, raw) = post_json(
        &h.router,
        paths::TASKS,
        &h.bearer,
        Some(json!({
            "title": "Second task",
            "body": "Verify second task does not duplicate card."
        })),
    )
    .await;
    assert_eq!(st, 200, "{raw}");
    let second_task_id = serde_json::from_str::<Value>(&raw).unwrap()["id"]
        .as_i64()
        .unwrap();
    h.state
        .plugins()
        .hooks()
        .on_task_event(opensecond_plugin_sdk::TaskLifecycleEvent {
            task_id: opensecond_core::task::TaskId::new(second_task_id),
            kind: opensecond_plugin_sdk::TaskLifecycleKind::Created,
            status: Some(opensecond_core::task::Status::Todo),
            previous_status: None,
            title: Some("Second task".to_owned()),
            summary: None,
            occurred_at: Timestamp::now(),
        });
    h.state
        .plugins()
        .hooks()
        .drain(Duration::from_secs(2))
        .await;

    let (_, raw) = get_json(&h.router, paths::HISTORY, &h.bearer).await;
    let page: ChatPage = serde_json::from_str(&raw).unwrap();
    let how_cards: Vec<_> = page
        .chat
        .iter()
        .flat_map(|m| m.blocks.iter())
        .filter(|b| matches!(b, MessageBlock::HowTasksWork(_)))
        .collect();
    assert_eq!(how_cards.len(), 1);

    let (_, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    let ob: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(ob.steps[2].id, OnboardingStepId::FirstTask);
    assert_eq!(ob.steps[2].status, OnboardingStepStatus::Done);

    // Dismissing zeroes onboarding hook overhead strictly to 0 bytes.
    let (st, raw) = post_json(&h.router, paths::ONBOARDING_DISMISS, &h.bearer, None).await;
    assert_eq!(st, 200, "{raw}");
    let dismissed: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert!(dismissed.dismissed);
    let onboarding_frames: Vec<_> = h
        .state
        .plugins()
        .hooks()
        .before_turn_context(&input_main)
        .await
        .into_iter()
        .filter(|frame| frame.source_plugin == ONBOARDING_PLUGIN_ID)
        .collect();
    assert_eq!(onboarding_frames, Vec::new());

    // Separate harness: completing all 7 required steps also drops BeforeTurnContextHook to 0 bytes.
    let h_done = TestHarness::new().await;
    let (st, raw) = post_json(&h_done.router, paths::ONBOARDING_SEED, &h_done.bearer, None).await;
    assert_eq!(st, 200, "{raw}");
    assert_eq!(
        h_done
            .state
            .plugins()
            .hooks()
            .before_turn_context(&input_main)
            .await
            .len(),
        1
    );
    for step_id in [
        "connect_ai",
        "connect_apps",
        "first_task",
        "meet_agents",
        "memory",
        "hosting_devices",
        "phone_app",
    ] {
        let (st, raw) = post_json(
            &h_done.router,
            &paths::onboarding_step(step_id),
            &h_done.bearer,
            Some(json!({ "action": "skip" })),
        )
        .await;
        assert_eq!(st, 200, "{raw}");
    }
    let (_, raw) = get_json(&h_done.router, paths::ONBOARDING, &h_done.bearer).await;
    let completed: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert!(completed.completed);
    assert_eq!(completed.stage, OnboardingStage::Active);
    assert_eq!(
        h_done
            .state
            .plugins()
            .hooks()
            .before_turn_context(&input_main)
            .await
            .len(),
        0
    );
}

#[tokio::test]
async fn show_onboarding_card_tool_and_onboarding_changed_sse() {
    let h = TestHarness::new().await;

    let _ = mcp_call(
        &h.router,
        &h.room_bearer,
        1,
        "initialize",
        json!({ "protocolVersion": "2025-11-25" }),
    )
    .await;
    let listed: ToolsList = serde_json::from_value(
        mcp_call(&h.router, &h.room_bearer, 2, "tools/list", json!({})).await,
    )
    .unwrap();
    assert!(
        !listed
            .tools
            .iter()
            .any(|t| t.name == "show_onboarding_card")
    );
    let more_desc = listed
        .tools
        .iter()
        .find(|t| t.name == "more_tools")
        .map_or_default(|t| t.description.as_str());
    assert!(
        more_desc.contains("show_onboarding_card"),
        "show_onboarding_card missing from more_tools: {more_desc}"
    );

    let call_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &h.router,
            &h.room_bearer,
            3,
            "tools/call",
            json!({
                "name": "show_onboarding_card",
                "arguments": { "stepId": "meet_agents" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(call_res.is_error, Some(true));

    let (_, raw) = get_json(&h.router, paths::HISTORY, &h.bearer).await;
    let page: ChatPage = serde_json::from_str(&raw).unwrap();
    assert!(page.chat.iter().any(|m| {
        m.blocks
            .iter()
            .any(|b| matches!(b, MessageBlock::AgentsIntro(_)))
    }));

    // Subscribe to GET /api/live and trigger a goal + custom agent -> onboarding_changed arrives.
    let live_resp = h
        .router
        .clone()
        .oneshot(
            Request::get(paths::LIVE)
                .header("authorization", &h.bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(live_resp.status(), StatusCode::OK);
    let mut sse_body = live_resp.into_body();

    // Prime baseline on GET /api/onboarding, then create a custom agent via HTTP.
    let _ = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    let (st, raw) = post_json(
        &h.router,
        paths::AGENTS,
        &h.bearer,
        Some(json!({
            "id": "reviewer",
            "name": "Code Reviewer",
            "principal": "Workspace owner"
        })),
    )
    .await;
    assert_eq!(st, 200, "{raw}");

    let evt = wait_for_onboarding_sse(&mut sse_body).await;
    assert!(evt.changed_steps.contains(&OnboardingStepId::MeetAgents));
    assert!(evt.done_count >= 1);

    // Goal creation directly via TasksPlugin store + notification increments done count too.
    let tasks_plugin = h
        .state
        .plugins()
        .plugin_as::<opensecond_plugin_tasks::TasksPlugin>(opensecond_plugin_tasks::TASKS_PLUGIN_ID)
        .expect("tasks plugin registered");
    tasks_plugin
        .store()
        .expect("tasks store initialized")
        .create_goal(&opensecond_plugin_tasks::store::scopes::NewGoal {
            space_id: Some(1),
            title: "Launch v1".to_owned(),
            description: "Deliver backend readiness".to_owned(),
            status: "active".to_owned(),
            created_at_ms: h.state.clock().now().as_millisecond(),
            updated_at_ms: h.state.clock().now().as_millisecond(),
            ..Default::default()
        })
        .await
        .unwrap();
    h.state.notify_onboarding_changed().await;
    let (_, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    let ob: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(ob.steps[8].status, OnboardingStepStatus::Done);
}

#[tokio::test]
async fn disabling_onboarding_plugin_omits_routes_hooks_and_tools() {
    let dir = tempfile::tempdir().unwrap();
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let key: SettingKey<bool> = SettingKey::named(format!("plugin:{ONBOARDING_PLUGIN_ID}:enabled"));
    db.settings().set(&key, &false).await.unwrap();

    let h = TestHarness::boot_in(dir, |deps| deps).await;

    let (st, _) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    assert_eq!(st, 404);

    let listed: ToolsList = serde_json::from_value(
        mcp_call(&h.router, &h.room_bearer, 1, "tools/list", json!({})).await,
    )
    .unwrap();
    assert!(
        !listed
            .tools
            .iter()
            .any(|t| t.name == "show_onboarding_card")
    );
    let more_desc = listed
        .tools
        .iter()
        .find(|t| t.name == "more_tools")
        .map_or_default(|t| t.description.as_str());
    assert!(!more_desc.contains("show_onboarding_card"));

    let input_main = TurnContextInput {
        room: RoomId::MAIN,
        message_id: MessageId::new(1),
        prompt_preview: "hello".to_owned(),
        active_task_id: None,
        project: None,
        remaining_token_budget: 256,
        actor_agent_id: None,
        readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
            space: opensecond_core::SpaceId::PERSONAL,
            room_cutoff: None,
        },
        has_guests_in_room: false,
    };
    assert_eq!(
        h.state
            .plugins()
            .hooks()
            .before_turn_context(&input_main)
            .await,
        Vec::new()
    );
}

#[tokio::test]
async fn onboarding_openapi_routes_cover_every_documented_status() {
    let h = TestHarness::new().await;
    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();

    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if path != paths::ONBOARDING && !path.starts_with("/api/onboarding/") {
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
    assert!(!expected_statuses.is_empty());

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
            assert!(
                errs.is_empty(),
                "{method} {path} {status} schema errors: {errs:#?}"
            );
        }
    };

    // Unauthenticated 401 on every endpoint.
    for (method, concrete, doc_path) in [
        ("GET", paths::ONBOARDING.to_owned(), paths::ONBOARDING),
        (
            "POST",
            paths::ONBOARDING_SEED.to_owned(),
            paths::ONBOARDING_SEED,
        ),
        (
            "POST",
            paths::onboarding_step_open("connect_apps"),
            paths::ONBOARDING_STEP_OPEN,
        ),
        (
            "POST",
            paths::onboarding_step("connect_apps"),
            paths::ONBOARDING_STEP,
        ),
        (
            "POST",
            paths::ONBOARDING_DISMISS.to_owned(),
            paths::ONBOARDING_DISMISS,
        ),
    ] {
        let req = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(concrete)
            .body(Body::empty())
            .unwrap();
        let (st, body) = send_req(&h.router, req).await;
        assert_eq!(st, 401);
        check(method, doc_path, st, &body);
    }

    // Authenticated 200 checks across all 5 endpoints.
    let (st, body) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    assert_eq!(st, 200);
    check("GET", paths::ONBOARDING, st, &body);

    let (st, body) = post_json(&h.router, paths::ONBOARDING_SEED, &h.bearer, None).await;
    assert_eq!(st, 200);
    check("POST", paths::ONBOARDING_SEED, st, &body);

    let (st, body) = post_json(
        &h.router,
        &paths::onboarding_step_open("meet_agents"),
        &h.bearer,
        None,
    )
    .await;
    assert_eq!(st, 200);
    check("POST", paths::ONBOARDING_STEP_OPEN, st, &body);

    let (st, body) = post_json(
        &h.router,
        &paths::onboarding_step("meet_agents"),
        &h.bearer,
        Some(json!({ "action": "ack" })),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", paths::ONBOARDING_STEP, st, &body);

    // 400 + 404 checks.
    let (st, body) = post_json(
        &h.router,
        &paths::onboarding_step("phone_app"),
        &h.bearer,
        Some(json!({ "action": "ack" })),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", paths::ONBOARDING_STEP, st, &body);

    let (st, body) = post_json(
        &h.router,
        &paths::onboarding_step_open("unknown_step"),
        &h.bearer,
        None,
    )
    .await;
    assert_eq!(st, 404);
    check("POST", paths::ONBOARDING_STEP_OPEN, st, &body);

    let (st, body) = post_json(
        &h.router,
        &paths::onboarding_step("unknown_step"),
        &h.bearer,
        Some(json!({ "action": "skip" })),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", paths::ONBOARDING_STEP, st, &body);

    let (st, body) = post_json(&h.router, paths::ONBOARDING_DISMISS, &h.bearer, None).await;
    assert_eq!(st, 200);
    check("POST", paths::ONBOARDING_DISMISS, st, &body);

    assert_eq!(observed, expected_statuses);
}

#[tokio::test]
async fn minimal_core_omits_tasks_steps_and_expands_live_when_tasks_enabled() {
    let h = TestHarness::with_deps(|mut deps| {
        deps.plugin_default_policy =
            opensecond_server::plugins::PluginDefaultPolicy::MinimalFreshInstall;
        deps
    })
    .await;

    assert!(h.state.plugins().is_plugin_enabled(ONBOARDING_PLUGIN_ID));
    assert!(h.state.plugins().is_plugin_enabled("memory"));
    assert!(!h.state.plugins().is_plugin_enabled("tasks"));
    assert!(!h.state.plugins().is_plugin_enabled("agents"));

    let (st, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    assert_eq!(st, 200, "{raw}");
    let minimal: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(minimal.total_count, 6);
    assert_eq!(minimal.required_total_count, 5);
    assert_eq!(minimal.steps.len(), 6);
    assert!(
        !minimal.steps.iter().any(|s| matches!(
            s.id,
            OnboardingStepId::FirstTask | OnboardingStepId::Goals | OnboardingStepId::MeetAgents
        )),
        "Minimal Core must omit task-owned and agents-owned steps: {:?}",
        minimal.steps
    );
    assert!(
        minimal
            .steps
            .iter()
            .any(|s| s.id == OnboardingStepId::Memory),
        "Minimal Core keeps memory step because memory is enabled by default"
    );

    let (st, raw) = post_json(&h.router, paths::ONBOARDING_SEED, &h.bearer, None).await;
    assert_eq!(st, 200, "{raw}");
    let seeded: OnboardingSeedResponse = serde_json::from_str(&raw).unwrap();
    assert!(seeded.seeded);
    let Some(MessageBlock::FirstSteps(card)) =
        seeded.message.as_ref().and_then(|m| m.blocks.first())
    else {
        panic!("expected FirstSteps block on seed");
    };
    assert_eq!(card.total_count, 6);
    assert!(
        !card.steps.iter().any(|s| matches!(
            s.id,
            OnboardingStepId::FirstTask | OnboardingStepId::Goals | OnboardingStepId::MeetAgents
        )),
        "seeded FirstSteps card must omit disabled tasks and agents steps"
    );

    // Live-enabling `tasks` immediately surfaces `first_task` and `goals` without restart.
    h.state
        .plugins()
        .set_plugin_enabled("tasks", true)
        .await
        .unwrap();
    let (st, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    assert_eq!(st, 200, "{raw}");
    let expanded: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(expanded.total_count, 8);
    assert_eq!(expanded.required_total_count, 6);
    assert!(
        expanded
            .steps
            .iter()
            .any(|s| s.id == OnboardingStepId::FirstTask)
    );
    assert!(
        expanded
            .steps
            .iter()
            .any(|s| s.id == OnboardingStepId::Goals)
    );
    assert!(
        !expanded
            .steps
            .iter()
            .any(|s| s.id == OnboardingStepId::MeetAgents)
    );

    // Live-enabling `agents` immediately surfaces `meet_agents` without restart.
    h.state
        .plugins()
        .set_plugin_enabled("agents", true)
        .await
        .unwrap();
    let (st, raw) = get_json(&h.router, paths::ONBOARDING, &h.bearer).await;
    assert_eq!(st, 200, "{raw}");
    let full: OnboardingStateResponse = serde_json::from_str(&raw).unwrap();
    assert_eq!(full.total_count, 9);
    assert_eq!(full.required_total_count, 7);
    assert!(
        full.steps
            .iter()
            .any(|s| s.id == OnboardingStepId::MeetAgents)
    );
}
