//! End-to-end integration tests for Phase 2c built-in vertical plugins
//! (`opensecond-plugin-health`, `opensecond-plugin-dark`) in a standalone test binary so `tests/server`,
//! `tests/server_routes`, and `tests/services` unwind tables remain small.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-step vertical plugin workflows concisely"
)]

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_api::health::Health;
use opensecond_api::mcp::{CallToolResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginLiveEvent, PluginsPage};
use opensecond_core::{DeviceDetails, ManualClock, MessageId, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl, SettingKey};
use opensecond_plugin_dark::DARK_PLUGIN_ID;
use opensecond_plugin_dark::dto::{DarkConfigView, DarkRevisionsResponse, DarkSummaryResponse};
use opensecond_plugin_health::HEALTH_PLUGIN_ID;
use opensecond_plugin_health::dto::{
    HealthConfigView, HealthDaysResponse, HealthPluginSummaryResponse, HealthSyncLogResponse,
    ScreenTimeDaysResponse,
};
use opensecond_plugin_sdk::TurnContextInput;
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::dark::DarkModels;
use opensecond_server::services::dark::chat_model::{
    ChatModel, ChatModelError, ChatPiece, ChatReply, ChatRequest, Pieces,
};
use opensecond_server::services::health_data::{HealthProject, WalkTaskError, WalkTasks};
use opensecond_server::services::personal::PersonalDependencies;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct FakeChatModel {
    state: Mutex<FakeModelState>,
}

#[derive(Debug, Default)]
struct FakeModelState {
    requests: Vec<ChatRequest>,
    replies: VecDeque<Result<String, String>>,
    down: bool,
}

impl FakeChatModel {
    fn down(&self, down: bool) {
        self.state.lock().unwrap().down = down;
    }

    fn requests(&self) -> Vec<ChatRequest> {
        self.state.lock().unwrap().requests.clone()
    }
}

impl ChatModel for FakeChatModel {
    fn chat<'a>(
        &'a self,
        request: ChatRequest,
        pieces: Pieces<'a>,
        _stop: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ChatReply, ChatModelError>> {
        Box::pin(async move {
            let (down, reply) = {
                let mut state = self.state.lock().unwrap();
                state.requests.push(request);
                let reply = state
                    .replies
                    .pop_front()
                    .unwrap_or_else(|| Ok("Local model reply.".to_owned()));
                (state.down, reply)
            };
            if down {
                return Err(ChatModelError::Stream("local model offline".to_owned()));
            }
            match reply {
                Ok(text) => {
                    pieces(ChatPiece::Text(text.clone()));
                    Ok(ChatReply {
                        text,
                        tokens_in: 120,
                        tokens_out: 24,
                    })
                }
                Err(err) => Err(ChatModelError::Stream(err)),
            }
        })
    }

    fn is_up(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move { !self.state.lock().unwrap().down })
    }
}

#[derive(Debug, Default)]
struct FakeWalkTasks {
    script: Mutex<WalkScript>,
}

#[derive(Debug, Default)]
struct WalkScript {
    open: Vec<(i64, String)>,
    closed: Vec<(i64, String, Timestamp)>,
    logged: Vec<(String, String)>,
}

impl FakeWalkTasks {
    fn set_open(&self, tasks: &[(i64, &str)]) {
        self.script.lock().unwrap().open = tasks
            .iter()
            .map(|(id, title)| (*id, (*title).to_owned()))
            .collect();
    }

    fn closed(&self) -> Vec<(i64, String, Timestamp)> {
        self.script.lock().unwrap().closed.clone()
    }
}

impl WalkTasks for FakeWalkTasks {
    fn project(&self) -> BoxFuture<'_, Result<Option<HealthProject>, WalkTaskError>> {
        Box::pin(async { Ok(Some(HealthProject { id: 9, goal: None })) })
    }

    fn open_tasks(
        &self,
        _project: HealthProject,
    ) -> BoxFuture<'_, Result<Vec<(i64, String)>, WalkTaskError>> {
        let open = self.script.lock().unwrap().open.clone();
        Box::pin(async move { Ok(open) })
    }

    fn close(
        &self,
        task: i64,
        evidence: String,
        done_at: Timestamp,
    ) -> BoxFuture<'_, Result<(), WalkTaskError>> {
        let mut script = self.script.lock().unwrap();
        script.open.retain(|(id, _)| *id != task);
        script.closed.push((task, evidence, done_at));
        Box::pin(async { Ok(()) })
    }

    fn log(
        &self,
        _project: HealthProject,
        title: String,
        evidence: String,
        _done_at: Timestamp,
    ) -> BoxFuture<'_, Result<i64, WalkTaskError>> {
        self.script.lock().unwrap().logged.push((title, evidence));
        Box::pin(async { Ok(77) })
    }
}

struct TestHarness {
    dir: TempDir,
    clock: Arc<ManualClock>,
    dark_local: Arc<FakeChatModel>,
    dark_cloud: Arc<FakeChatModel>,
    walks: Arc<FakeWalkTasks>,
    state: AppState,
}

async fn setup_app_with(disable_plugins: &[&str]) -> TestHarness {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-06T12:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    for id in disable_plugins {
        let key: SettingKey<bool> = SettingKey::named(format!("plugin:{id}:enabled"));
        db.settings().set(&key, &false).await.unwrap();
    }

    let dark_local = Arc::new(FakeChatModel::default());
    let dark_cloud = Arc::new(FakeChatModel::default());
    let walks = Arc::new(FakeWalkTasks::default());

    let deps = Dependencies {
        clock: Arc::clone(&clock) as _,
        random: Arc::new(OsRandom),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        dark: DarkModels {
            cloud: Arc::clone(&dark_cloud) as _,
            cloud_label: "Cloud".to_owned(),
            local: Some((Arc::clone(&dark_local) as _, "Local".to_owned())),
        },
        personal: PersonalDependencies {
            walk_tasks: Some(Arc::clone(&walks) as _),
            zone: TimeZone::UTC,
            ..PersonalDependencies::default()
        },
        plugins: builtin_plugins(),
        ..Dependencies::default()
    };

    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();

    TestHarness {
        dir,
        clock,
        dark_local,
        dark_cloud,
        walks,
        state,
    }
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("verticals-test-device"),
            Some("Test"),
            Some("verticals-device-1"),
        ))
        .await
        .unwrap();
    format!("Bearer {}", session.tokens.access.as_str())
}

async fn send_req(router: &Router, req: Request<Body>) -> (u16, String, Vec<u8>) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status, text, bytes.to_vec())
}

async fn get_json(router: &Router, path: &str, bearer: &str) -> (u16, String) {
    let (st, text, _) = send_req(
        router,
        Request::get(path)
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    (st, text)
}

async fn post_json(router: &Router, path: &str, bearer: &str, body: Value) -> (u16, String) {
    let (st, text, _) = send_req(
        router,
        Request::post(path)
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    (st, text)
}

async fn mcp_call_at(
    router: &Router,
    endpoint: &str,
    bearer: &str,
    id: u64,
    method: &str,
    params: Value,
) -> Value {
    let (status, body, _) = send_req(
        router,
        Request::post(endpoint)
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
    assert_eq!(
        status, 200,
        "mcp {endpoint} {method} returned {status}: {body}"
    );
    let rpc: RpcResponse = serde_json::from_str(&body).unwrap();
    assert!(
        rpc.result.is_some(),
        "expected result on {endpoint} {method}, got error {:?}",
        rpc.error
    );
    rpc.result.unwrap()
}

async fn wait_for_plugin_sse_event(
    sse_body: &mut Body,
    plugin_id: &str,
    expected_topic: &str,
) -> PluginLiveEvent {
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
                    if parsed.plugin_id == plugin_id && parsed.topic == expected_topic {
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
        "timed out waiting for {plugin_id} SSE plugin_event '{expected_topic}'"
    );
    res.unwrap()
}

#[tokio::test]
async fn all_ten_builtin_plugins_register_and_verticals_toggle_independently() {
    let h = setup_app_with(&[]).await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let (st, body) = get_json(&router, paths::PLUGINS, &bearer).await;
    assert_eq!(st, 200);
    let page: PluginsPage = serde_json::from_str(&body).unwrap();
    assert_eq!(page.plugins.len(), 25);
    for id in [
        "focus",
        "briefings",
        "memory",
        "health",
        "dark",
        "perceive",
        "jisr",
        "beliefs",
        "wake",
        "compact",
        "onboarding",
        "calendar",
        "voice",
        "routines",
        "notes",
        "family",
        "theme",
        "calls",
        "hands",
        "messaging",
        "lab",
        "connections",
        "workspace-transfer",
        "provisioning",
        "screen",
    ] {
        let p = page
            .plugins
            .iter()
            .find(|p| p.id == id)
            .expect("plugin registered");
        assert!(p.enabled, "{id} should be enabled");
        assert_eq!(
            p.health.status,
            PluginHealthStatus::Healthy,
            "{id} should be healthy: {:?}",
            p.health
        );
    }

    let health = page
        .plugins
        .iter()
        .find(|p| p.id == HEALTH_PLUGIN_ID)
        .unwrap();
    assert_eq!(health.route_prefix.as_deref(), Some("/api/plugins/health"));
    assert_eq!(health.ui_slots.len(), 2);

    let dark = page
        .plugins
        .iter()
        .find(|p| p.id == DARK_PLUGIN_ID)
        .unwrap();
    assert_eq!(dark.route_prefix.as_deref(), Some("/api/plugins/dark"));
    assert_eq!(dark.ui_slots.len(), 1);
    assert_eq!(dark.hooks, Vec::<String>::new());

    let calendar = page.plugins.iter().find(|p| p.id == "calendar").unwrap();
    assert_eq!(calendar.route_prefix.as_deref(), Some("/api/calendar"));
    assert_eq!(calendar.ui_slots.len(), 1);

    let lab = page.plugins.iter().find(|p| p.id == "lab").unwrap();
    assert_eq!(lab.route_prefix.as_deref(), Some("/api/lab"));
    assert_eq!(lab.ui_slots.len(), 1);

    let connections = page.plugins.iter().find(|p| p.id == "connections").unwrap();
    assert_eq!(
        connections.route_prefix.as_deref(),
        Some("/api/connections")
    );
    assert_eq!(connections.ui_slots.len(), 1);

    let wt = page
        .plugins
        .iter()
        .find(|p| p.id == "workspace-transfer")
        .unwrap();
    assert_eq!(wt.route_prefix.as_deref(), Some("/api/workspace"));
    assert_eq!(wt.ui_slots.len(), 1);

    let provisioning = page
        .plugins
        .iter()
        .find(|p| p.id == "provisioning")
        .unwrap();
    assert_eq!(
        provisioning.route_prefix.as_deref(),
        Some("/api/provisioning")
    );
    assert_eq!(provisioning.ui_slots.len(), 1);

    let screen = page.plugins.iter().find(|p| p.id == "screen").unwrap();
    assert_eq!(screen.route_prefix.as_deref(), Some("/api/screen"));
    assert_eq!(screen.ui_slots.len(), 1);

    let voice = page.plugins.iter().find(|p| p.id == "voice").unwrap();
    assert_eq!(voice.route_prefix.as_deref(), Some("/api/voice"));
    assert_eq!(voice.ui_slots.len(), 1);

    let routines = page.plugins.iter().find(|p| p.id == "routines").unwrap();
    assert_eq!(routines.route_prefix, None);
    assert_eq!(routines.ui_slots.len(), 1);

    let notes = page.plugins.iter().find(|p| p.id == "notes").unwrap();
    assert_eq!(notes.route_prefix.as_deref(), Some("/api/notes"));
    assert_eq!(notes.ui_slots.len(), 1);

    let family = page.plugins.iter().find(|p| p.id == "family").unwrap();
    assert_eq!(family.route_prefix.as_deref(), Some("/family"));
    assert_eq!(family.ui_slots.len(), 1);

    let theme = page.plugins.iter().find(|p| p.id == "theme").unwrap();
    assert_eq!(theme.route_prefix.as_deref(), Some("/api/theme"));
    assert_eq!(theme.ui_slots.len(), 1);

    let calls = page.plugins.iter().find(|p| p.id == "calls").unwrap();
    assert_eq!(calls.route_prefix.as_deref(), Some("/api/calls"));
    assert_eq!(calls.ui_slots.len(), 1);

    let hands = page.plugins.iter().find(|p| p.id == "hands").unwrap();
    assert_eq!(hands.route_prefix.as_deref(), Some("/api/browser"));
    assert_eq!(hands.ui_slots.len(), 1);

    let messaging = page.plugins.iter().find(|p| p.id == "messaging").unwrap();
    assert_eq!(messaging.route_prefix.as_deref(), Some("/api/whatsapp"));
    assert_eq!(messaging.ui_slots.len(), 1);

    // Owner workers receive all 25 hands tools and the 5 messaging read tools via ToolScope::Worker,
    // while outward messaging tools stay excluded.
    let scope_task = h
        .state
        .tasks()
        .create(
            opensecond_db::NewTask {
                title: "Worker tool scope check".to_owned(),
                ..opensecond_db::NewTask::default()
            },
            opensecond_core::task::Who::Person,
        )
        .await
        .unwrap();
    let worker_tok = {
        let db = Database::connect(
            &DatabaseUrl::from_path(&h.dir.path().join("opensecond.db")).unwrap(),
        )
        .await
        .unwrap();
        let (room_id, assignee) = db
            .tasks()
            .assignee_of_task(scope_task.id)
            .await
            .unwrap()
            .unwrap();
        let actor_agent_id = match assignee {
            opensecond_core::task::ThreadAssignee::Agent(id) => id,
            opensecond_core::task::ThreadAssignee::Human => opensecond_core::agents::AgentId::MAIN,
        };
        let fence_token = db
            .tasks()
            .fence_token_of_task(scope_task.id)
            .await
            .unwrap()
            .unwrap_or(1);
        h.state
            .execution_tokens()
            .issue_in_memory(
                opensecond_core::execution::ExecutionIdentity {
                    actor_agent_id: actor_agent_id.clone(),
                    space_id: opensecond_core::SpaceId::PERSONAL,
                    scope_id: room_id,
                    thread_id: Some(room_id),
                    run_id: None,
                    session_id: None,
                    runtime_kind: opensecond_core::execution::RuntimeKind::GuardedWorker,
                    policy: opensecond_core::execution::ExecutionPolicy::Guarded,
                    lane: opensecond_core::execution::ExecutionLaneKey::ThreadWork {
                        thread_id: room_id,
                        agent_id: actor_agent_id,
                    },
                    fence_token,
                    delegation: None,
                },
                opensecond_core::execution::EndpointKind::Worker,
                Some(scope_task.id),
                None,
            )
            .unwrap()
    };
    let worker_bearer = format!("Bearer {}", worker_tok.as_str());
    let worker_list: ToolsList = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_WORKER,
            &worker_bearer,
            1,
            "tools/list",
            json!({}),
        )
        .await,
    )
    .unwrap();
    let worker_names: BTreeSet<&str> = worker_list.tools.iter().map(|t| t.name.as_str()).collect();
    for name in [
        "browser_open",
        "browser_click",
        "browser_handoff",
        "chrome_pair",
        "mac_apps",
        "mac_screen",
        "messages_chats",
        "messages_read",
        "messages_search",
        "slack_file",
        "replied",
    ] {
        assert!(
            worker_names.contains(name),
            "expected {name} in worker_tools via PluginRegistry"
        );
    }
    for excluded in [
        "slack_send",
        "whatsapp_send",
        "gmail_connect",
        "wa_group_reply",
    ] {
        assert!(
            !worker_names.contains(excluded),
            "expected {excluded} excluded from worker_tools"
        );
    }

    h.state.plugins().shutdown(Duration::from_secs(2)).await;

    // Disabling each vertical plugin independently disables only that plugin while leaving
    // sibling plugins and legacy endpoints operational.
    for disabled_id in [
        HEALTH_PLUGIN_ID,
        DARK_PLUGIN_ID,
        opensecond_plugin_memory::MEMORY_PLUGIN_ID,
        "calendar",
        "voice",
        "routines",
        "notes",
        "family",
        "theme",
        "calls",
        "hands",
        "messaging",
        "lab",
        "connections",
        "workspace-transfer",
        "provisioning",
        "screen",
    ] {
        let disabled = setup_app_with(&[disabled_id]).await;
        let tok = sign_in_bearer(&disabled.state).await;
        let r = opensecond_server::app::router(disabled.state.clone(), Duration::from_secs(10));

        let (st, list_body) = get_json(&r, paths::PLUGINS, &tok).await;
        assert_eq!(st, 200);
        let p_page: PluginsPage = serde_json::from_str(&list_body).unwrap();
        for p in &p_page.plugins {
            if p.id == disabled_id {
                assert!(!p.enabled, "{disabled_id} must be disabled");
                assert_eq!(p.health.status, PluginHealthStatus::Disabled);
            } else {
                assert!(p.enabled, "{} should stay enabled", p.id);
                assert_eq!(p.health.status, PluginHealthStatus::Healthy);
            }
        }

        if matches!(disabled_id, HEALTH_PLUGIN_ID | DARK_PLUGIN_ID) {
            let (summary_st, _) =
                get_json(&r, &format!("/api/plugins/{disabled_id}/summary"), &tok).await;
            assert_eq!(
                summary_st, 404,
                "disabled plugin {disabled_id} route must not mount"
            );
            if disabled_id == HEALTH_PLUGIN_ID {
                let (h_st, _) = post_json(&r, paths::HEALTH_DAYS, &tok, json!({})).await;
                assert_eq!(h_st, 404, "disabled health upload route must not mount");
                let (s_st, _) = post_json(&r, paths::SCREENTIME, &tok, json!({})).await;
                assert_eq!(s_st, 404, "disabled screentime route must not mount");
            }
        } else if disabled_id == opensecond_plugin_memory::MEMORY_PLUGIN_ID {
            for path in [
                "/api/plugins/memory/summary",
                paths::FACTS,
                "/api/facts/forget?id=x",
                paths::MEMORY_EXPORT,
            ] {
                let (mem_st, _) = get_json(&r, path, &tok).await;
                assert_eq!(mem_st, 404, "disabled memory route {path} must not mount");
            }
        } else if disabled_id == "calendar" {
            let (cal_st, _) =
                get_json(&r, "/api/calendar?from=2026-10-21&to=2026-10-21", &tok).await;
            assert_eq!(cal_st, 404, "disabled calendar route must not mount");
        } else if disabled_id == "voice" {
            let (session_st, _) = post_json(&r, paths::VOICE_SESSION, &tok, json!({})).await;
            assert_eq!(
                session_st, 404,
                "disabled voice session route must not mount"
            );
            let (transcribe_st, _) = post_json(&r, paths::TRANSCRIBE, &tok, json!({})).await;
            assert_eq!(
                transcribe_st, 404,
                "disabled voice transcribe route must not mount"
            );
        } else if disabled_id == "notes" {
            let (notes_st, _) = get_json(&r, paths::NOTES, &tok).await;
            assert_eq!(notes_st, 404, "disabled notes route must not mount");
        } else if disabled_id == "family" {
            let (fam_st, _) = get_json(&r, "/family/state", &tok).await;
            assert_eq!(fam_st, 404, "disabled family route must not mount");
        } else if disabled_id == "theme" {
            let (theme_st, _) = get_json(&r, paths::THEME, &tok).await;
            assert_eq!(theme_st, 404, "disabled theme route must not mount");
        } else if disabled_id == "calls" {
            let (calls_st, _) = get_json(&r, paths::CALLS, &tok).await;
            assert_eq!(calls_st, 404, "disabled calls route must not mount");
        } else if disabled_id == "hands" {
            let (mac_st, _) = get_json(&r, paths::MAC, &tok).await;
            assert_eq!(mac_st, 404, "disabled hands mac route must not mount");
            let (browser_st, _) = get_json(&r, paths::BROWSER_SESSION, &tok).await;
            assert_eq!(
                browser_st, 404,
                "disabled hands browser route must not mount"
            );
        } else if disabled_id == "messaging" {
            let (wa_st, _) = get_json(&r, "/api/whatsapp", &tok).await;
            assert_eq!(wa_st, 404, "disabled messaging route must not mount");
        }

        let room_tok = disabled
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
                },
                opensecond_core::execution::EndpointKind::Room,
                None,
                None,
            )
            .unwrap();
        let room_bearer = format!("Bearer {}", room_tok.as_str());
        let list_val = mcp_call_at(
            &r,
            paths::MCP_ROOM,
            &room_bearer,
            1,
            "tools/list",
            json!({}),
        )
        .await;
        let tools: ToolsList = serde_json::from_value(list_val).unwrap();
        let names: Vec<&str> = tools.tools.iter().map(|t| t.name.as_str()).collect();
        if disabled_id == HEALTH_PLUGIN_ID {
            assert!(!names.contains(&"health_plugin_summary"));
            assert!(!names.contains(&"health"));
            assert!(!names.contains(&"screen_time"));
        } else {
            assert!(names.contains(&"health_plugin_summary"));
            assert!(names.contains(&"health"));
            assert!(names.contains(&"screen_time"));
        }
        if disabled_id == opensecond_plugin_memory::MEMORY_PLUGIN_ID {
            for tool in [
                "facts",
                "fact_set",
                "recall",
                "corrections",
                "memory_summary",
            ] {
                assert!(
                    !names.contains(&tool),
                    "{tool} must not mount when memory disabled"
                );
            }
        } else {
            for tool in [
                "facts",
                "fact_set",
                "recall",
                "corrections",
                "memory_summary",
            ] {
                assert!(names.contains(&tool), "{tool} must stay mounted");
            }
        }
        if disabled_id == "calendar" {
            for tool in ["calendar", "reminders", "add_event", "add_reminder"] {
                assert!(
                    !names.contains(&tool),
                    "{tool} must not mount when calendar disabled"
                );
            }
        } else {
            for tool in ["calendar", "reminders", "add_event", "add_reminder"] {
                assert!(names.contains(&tool), "{tool} must stay mounted");
            }
        }
        if disabled_id == "routines" {
            assert!(
                !names.contains(&"set_routines"),
                "set_routines must not mount when routines disabled"
            );
        } else {
            assert!(
                names.contains(&"set_routines"),
                "set_routines must stay mounted"
            );
        }
        if disabled_id == "notes" {
            for tool in ["notes", "note_search", "diary_write"] {
                assert!(
                    !names.contains(&tool),
                    "{tool} must not mount when notes disabled"
                );
            }
        } else {
            for tool in ["notes", "note_search", "diary_write"] {
                assert!(names.contains(&tool), "{tool} must stay mounted");
            }
        }
        if disabled_id == "theme" {
            assert!(
                !names.contains(&"theme"),
                "theme must not mount when theme disabled"
            );
        } else {
            assert!(names.contains(&"theme"), "theme must stay mounted");
        }
        if disabled_id == "calls" {
            for tool in ["mac_record", "call_transcribe"] {
                assert!(
                    !names.contains(&tool),
                    "{tool} must not mount when calls disabled"
                );
            }
        } else {
            for tool in ["mac_record", "call_transcribe"] {
                assert!(names.contains(&tool), "{tool} must stay mounted");
            }
        }
        if disabled_id == "hands" {
            for tool in ["browser_open", "chrome_pair", "mac_screen"] {
                assert!(
                    !names.contains(&tool),
                    "{tool} must not mount when hands disabled"
                );
            }
        } else {
            for tool in ["browser_open", "chrome_pair", "mac_screen"] {
                assert!(names.contains(&tool), "{tool} must stay mounted");
            }
        }
        if disabled_id == "messaging" {
            for tool in [
                "messages_chats",
                "slack_send",
                "whatsapp_send",
                "gmail_connect",
            ] {
                assert!(
                    !names.contains(&tool),
                    "{tool} must not mount when messaging disabled"
                );
            }
        } else {
            for tool in [
                "messages_chats",
                "slack_send",
                "whatsapp_send",
                "gmail_connect",
            ] {
                assert!(names.contains(&tool), "{tool} must stay mounted");
            }
        }

        let (legacy_health_st, _) = get_json(&r, paths::HEALTH, &tok).await;
        assert_eq!(legacy_health_st, 200);
        let (dark_st, _) = get_json(&r, paths::DARK, &tok).await;
        if disabled_id == DARK_PLUGIN_ID {
            assert_eq!(dark_st, 404, "disabled dark route must not mount");
        } else {
            assert_eq!(dark_st, 200, "dark route must stay mounted");
        }

        disabled
            .state
            .plugins()
            .shutdown(Duration::from_secs(2))
            .await;
    }
}

#[tokio::test]
async fn health_plugin_e2e_separation_walks_hooks_mcp_and_sse() {
    let h = setup_app_with(&[]).await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    // Core system GET /health remains distinct and unauthenticated.
    let (sys_st, sys_body, _) = send_req(
        &router,
        Request::get(paths::HEALTH).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(sys_st, 200);
    let sys_health: Health = serde_json::from_str(&sys_body).unwrap();
    assert!(sys_health.ok);

    let sse_resp = router
        .clone()
        .oneshot(
            Request::get("/api/live?room=1&v=3")
                .header("authorization", &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let mut sse_body = sse_resp.into_body();

    h.walks.set_open(&[(42, "Evening 20 min walk")]);
    let (st, upload_body) = post_json(
        &router,
        paths::HEALTH_DAYS,
        &bearer,
        json!({
            "days": [{
                "date": "2026-12-06",
                "steps": 9200,
                "exerciseMin": 34,
                "workouts": [{ "type": "Walking", "min": 25, "at": "08:15" }]
            }],
            "tz": "UTC"
        }),
    )
    .await;
    assert_eq!(st, 200, "health upload failed: {upload_body}");

    let sse_evt = wait_for_plugin_sse_event(&mut sse_body, HEALTH_PLUGIN_ID, "sync_recorded").await;
    assert_eq!(sse_evt.payload["source"], "apple_health");
    assert_eq!(sse_evt.payload["daysSaved"], 1);
    assert_eq!(h.walks.closed().len(), 1);
    assert_eq!(h.walks.closed()[0].0, 42);

    let (st, st_upload) = post_json(
        &router,
        paths::SCREENTIME,
        &bearer,
        json!({
            "days": [{
                "date": "2026-12-06",
                "device": "MacBook",
                "minutes": 185,
                "apps": [{ "id": "com.apple.Terminal", "min": 120 }]
            }]
        }),
    )
    .await;
    assert_eq!(st, 200, "screentime upload failed: {st_upload}");

    let (st, summary_body) = get_json(&router, "/api/plugins/health/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: HealthPluginSummaryResponse = serde_json::from_str(&summary_body).unwrap();
    assert_eq!(summary.plugin_id, HEALTH_PLUGIN_ID);
    assert_eq!(summary.today.date, "2026-12-06");
    assert_eq!(summary.today.steps, Some(9200.0));
    assert_eq!(summary.today.exercise_min, Some(34.0));
    assert_eq!(summary.counts.sync_events_count, 2);
    assert_eq!(summary.counts.walk_closures_count, 1);

    let (st, days_body) = get_json(&router, "/api/plugins/health/days?days=7", &bearer).await;
    assert_eq!(st, 200);
    let days: HealthDaysResponse = serde_json::from_str(&days_body).unwrap();
    assert_eq!(days.days.len(), 1);

    let (st, screen_body) =
        get_json(&router, "/api/plugins/health/screentime?days=7", &bearer).await;
    assert_eq!(st, 200);
    let screen: ScreenTimeDaysResponse = serde_json::from_str(&screen_body).unwrap();
    assert_eq!(screen.days.len(), 1);

    let (st, log_body) = get_json(&router, "/api/plugins/health/sync-log?limit=10", &bearer).await;
    assert_eq!(st, 200);
    let sync_log: HealthSyncLogResponse = serde_json::from_str(&log_body).unwrap();
    assert_eq!(sync_log.sync_events.len(), 2);
    assert_eq!(sync_log.walk_closures.len(), 1);

    // Turning off autoCloseWalkTasks prevents closing new open walk tasks on subsequent syncs.
    let (st, cfg_body) = post_json(
        &router,
        "/api/plugins/health/config",
        &bearer,
        json!({
            "autoCloseWalkTasks": false,
            "stepsTarget": 10000.0,
            "turnContextEnabled": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let cfg: HealthConfigView = serde_json::from_str(&cfg_body).unwrap();
    assert!(!cfg.auto_close_walk_tasks);
    assert_eq!(cfg.steps_target, 10_000.0);

    h.walks.set_open(&[(43, "Next day 20 min walk")]);
    h.clock.advance(jiff::SignedDuration::from_hours(24));
    let bearer = sign_in_bearer(&h.state).await;
    let (st, _) = post_json(
        &router,
        paths::HEALTH_DAYS,
        &bearer,
        json!({
            "days": [{
                "date": "2026-12-07",
                "steps": 10500,
                "exerciseMin": 40,
                "workouts": [{ "type": "Walking", "min": 30, "at": "09:00" }]
            }],
            "tz": "UTC"
        }),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(h.walks.closed().len(), 1, "walk 43 must stay open");

    // Prompt-gated before_turn_context verification within ADR 0042's 250ms phase budget.
    let unrelated = TurnContextInput {
        room: RoomId::MAIN,
        message_id: MessageId::new(1),
        prompt_preview: "Check CI workflow".to_owned(),
        active_task_id: None,
        project: None,
        remaining_token_budget: 256,
    };
    let t0 = Instant::now();
    let frames_off = h
        .state
        .plugins()
        .hooks()
        .before_turn_context(&unrelated)
        .await;
    let elapsed = t0.elapsed();
    assert!(elapsed < Duration::from_millis(250), "elapsed: {elapsed:?}");
    assert!(!frames_off.iter().any(|f| f.content.contains("steps")));

    let health_q = TurnContextInput {
        prompt_preview: "How many steps did I walk today?".to_owned(),
        ..unrelated
    };
    let t1 = Instant::now();
    let frames_on = h
        .state
        .plugins()
        .hooks()
        .before_turn_context(&health_q)
        .await;
    let elapsed = t1.elapsed();
    assert!(elapsed < Duration::from_millis(250), "elapsed: {elapsed:?}");
    let h_frame = frames_on
        .iter()
        .find(|f| f.content.contains("10500/10000 steps"))
        .expect("expected today health summary frame");
    assert!(h_frame.content.contains("exercise 40 min"));

    // MCP health plugin tools work cleanly alongside legacy `health` & `screen_time`.
    let room_bearer = format!(
        "Bearer {}",
        h.state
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
                },
                opensecond_core::execution::EndpointKind::Room,
                None,
                None,
            )
            .unwrap()
            .as_str()
    );
    let list: ToolsList = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            1,
            "tools/list",
            json!({}),
        )
        .await,
    )
    .unwrap();
    let names: BTreeSet<&str> = list.tools.iter().map(|t| t.name.as_str()).collect();
    for tool in [
        "health",
        "screen_time",
        "health_plugin_summary",
        "health_sync_log",
        "health_plugin_configure",
    ] {
        assert!(names.contains(tool), "missing health MCP tool {tool}");
    }

    let tool_res: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            2,
            "tools/call",
            json!({ "name": "health_plugin_summary", "arguments": {} }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(tool_res.is_error, Some(true));
    assert!(format!("{:?}", tool_res.content).contains("10500"));

    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn dark_plugin_e2e_privacy_isolation_routing_policy_and_zero_tools() {
    let h = setup_app_with(&[]).await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    // Zero assistant MCP tools contain "dark" in room or worker tool listings.
    let room_bearer = format!(
        "Bearer {}",
        h.state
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
                },
                opensecond_core::execution::EndpointKind::Room,
                None,
                None,
            )
            .unwrap()
            .as_str()
    );
    let room_tools: ToolsList = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            1,
            "tools/list",
            json!({}),
        )
        .await,
    )
    .unwrap();
    for tool in &room_tools.tools {
        assert!(
            !tool.name.to_ascii_lowercase().contains("dark"),
            "Dark Room must expose zero MCP tools, found {}",
            tool.name
        );
    }

    // Querying /api/plugins/dark/summary before /api/dark leaves dark.db uncreated on disk.
    let dark_db_path = h.dir.path().join("dark.db");
    assert!(!dark_db_path.exists());
    let (st, before_body) = get_json(&router, "/api/plugins/dark/summary", &bearer).await;
    assert_eq!(st, 200);
    let before: DarkSummaryResponse = serde_json::from_str(&before_body).unwrap();
    assert_eq!(before.plugin_id, DARK_PLUGIN_ID);
    assert_eq!(before.isolation.isolated_file_name, "dark.db");
    assert!(before.isolation.excluded_from_backups);
    assert!(before.isolation.zero_assistant_tools);
    assert!(before.isolation.zero_turn_hooks);
    assert!(!before.isolation.store_initialized);
    assert!(
        !dark_db_path.exists(),
        "/api/plugins/dark/summary must not open or create dark.db"
    );

    // Send an off-the-record canary phrase to POST /api/dark and verify strict zero leakage.
    let canary = "DARK_CANARY_XYZZY_948271";
    let (st, sse_text, _) = send_req(
        &router,
        Request::post(paths::DARK)
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "text": canary }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200, "dark say failed: {sse_text}");
    assert!(sse_text.contains("Local model reply."));
    assert!(dark_db_path.exists());

    let (st, after_body) = get_json(&router, "/api/plugins/dark/summary", &bearer).await;
    assert_eq!(st, 200);
    let after: DarkSummaryResponse = serde_json::from_str(&after_body).unwrap();
    assert!(after.isolation.store_initialized);
    assert_eq!(after.telemetry.local_replies, 1);
    assert_eq!(after.telemetry.cloud_fallbacks, 0);
    assert!(!after_body.contains(canary));

    for db_name in ["opensecond.db", "opensecond.db-wal"] {
        let p = h.dir.path().join(db_name);
        if p.exists() {
            let bytes = std::fs::read(&p).unwrap();
            assert!(
                !bytes.windows(canary.len()).any(|w| w == canary.as_bytes()),
                "off-the-record canary leaked into {db_name}"
            );
        }
    }

    // When local model fails with allowCloudFallback=true, fallback runs & counter increments.
    h.dark_local.down(true);
    let (st, _) = post_json(
        &router,
        paths::DARK,
        &bearer,
        json!({ "text": "fallback test" }),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(h.dark_cloud.requests().len(), 1);

    let (st, sum2_body) = get_json(&router, "/api/plugins/dark/summary", &bearer).await;
    assert_eq!(st, 200);
    let sum2: DarkSummaryResponse = serde_json::from_str(&sum2_body).unwrap();
    assert_eq!(sum2.telemetry.cloud_fallbacks, 1);

    // Disable allowCloudFallback via plugin config; verify cloud fallback is blocked & revision stored.
    let (st, cfg_body) = post_json(
        &router,
        "/api/plugins/dark/config",
        &bearer,
        json!({
            "preferLocal": true,
            "allowCloudFallback": false,
            "localTemperature": 0.2
        }),
    )
    .await;
    assert_eq!(st, 200);
    let cfg: DarkConfigView = serde_json::from_str(&cfg_body).unwrap();
    assert!(!cfg.allow_cloud_fallback);

    let (st, _) = post_json(
        &router,
        paths::DARK,
        &bearer,
        json!({ "text": "no fallback" }),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(
        h.dark_cloud.requests().len(),
        1,
        "cloud fallback must not run when allowCloudFallback=false"
    );

    // Clear increments clears telemetry counter.
    let (st, _, _) = send_req(
        &router,
        Request::delete(paths::DARK)
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200);

    let (st, sum3_body) = get_json(&router, "/api/plugins/dark/summary", &bearer).await;
    assert_eq!(st, 200);
    let sum3: DarkSummaryResponse = serde_json::from_str(&sum3_body).unwrap();
    assert_eq!(sum3.telemetry.clears, 1);
    assert_eq!(sum3.revisions_count, 1);

    let (st, rev_body) = get_json(&router, "/api/plugins/dark/revisions?limit=10", &bearer).await;
    assert_eq!(st, 200);
    let revs: DarkRevisionsResponse = serde_json::from_str(&rev_body).unwrap();
    assert_eq!(revs.revisions.len(), 1);
    assert!(!revs.revisions[0].allow_cloud_fallback);
    assert!(!rev_body.contains(canary));

    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn vertical_plugins_openapi_routes_cover_every_documented_status() {
    let h = setup_app_with(&[]).await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !(path.starts_with("/api/plugins/health/") || path.starts_with("/api/plugins/dark/")) {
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

    // Unauthenticated 401 on all 8 vertical plugin endpoints.
    for (method, path) in [
        ("GET", "/api/plugins/health/summary"),
        ("POST", "/api/plugins/health/config"),
        ("GET", "/api/plugins/health/days"),
        ("GET", "/api/plugins/health/screentime"),
        ("GET", "/api/plugins/health/sync-log"),
        ("GET", "/api/plugins/dark/summary"),
        ("POST", "/api/plugins/dark/config"),
        ("GET", "/api/plugins/dark/revisions"),
    ] {
        let req = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let (st, body, _) = send_req(&router, req).await;
        assert_eq!(st, 401, "{method} {path} expected 401");
        check(method, path, st, &body);
    }

    // Health 200, 400
    let (st, body) = get_json(&router, "/api/plugins/health/summary", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/health/summary", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/health/config",
        &bearer,
        json!({ "stepsTarget": 9000.0 }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/health/config", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/health/config",
        &bearer,
        json!({ "stepsTarget": 10.0 }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/health/config", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/health/days", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/health/days", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/health/days?days=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/health/days", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/health/screentime", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/health/screentime", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/health/screentime?days=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/health/screentime", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/health/sync-log", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/health/sync-log", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/health/sync-log?limit=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/health/sync-log", st, &body);

    // Dark 200, 400
    let (st, body) = get_json(&router, "/api/plugins/dark/summary", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/dark/summary", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/dark/config",
        &bearer,
        json!({ "localTopK": 40 }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/dark/config", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/dark/config",
        &bearer,
        json!({ "localTemperature": 9.0 }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/dark/config", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/dark/revisions", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/dark/revisions", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/dark/revisions?limit=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/dark/revisions", st, &body);

    assert_eq!(
        observed, expected_statuses,
        "vertical plugin OpenAPI statuses mismatch"
    );

    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}
