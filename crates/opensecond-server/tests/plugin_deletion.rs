//! CI deletion tests proving Core boots cleanly and serves core HTTP routes when the `tasks`
//! plugin (or all plugins) are removed from the server's plugin list.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests assert HTTP responses and state invariants concisely"
)]

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_core::{DeviceDetails, ManualClock, OsRandom, RoomId, SpaceId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_sdk::{
    Capability, CoreRunRequest, CoreRunService as _, CoreRunStatus, MessageBlockDecorator,
    NeedsYouContributor, NeedsYouItem, NewPluginBoundedRoom, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginManifest, RoomWriter, StateContributor,
};
use opensecond_plugin_tasks::TASKS_PLUGIN_ID;
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::{KernelCoreRunService, NoopCoreRunService, builtin_plugins};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt as _;

async fn boot_with_plugins(
    plugins: Vec<Arc<dyn OpenSecondPlugin>>,
) -> (TempDir, AppState, Router, String) {
    let dir = tempfile::tempdir().unwrap();
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now: Timestamp = "2026-12-30T02:00:00Z".parse().unwrap();
    let clock = Arc::new(ManualClock::new(now));
    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins,
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("deletion-test"),
            Some("Test"),
            Some("deletion-device-1"),
        ))
        .await
        .unwrap();
    let bearer = format!("Bearer {}", session.tokens.access.as_str());
    (dir, state, router, bearer)
}

async fn request_json(router: &Router, req: Request<Body>) -> (StatusCode, String) {
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[expect(
    clippy::too_many_lines,
    reason = "end-to-end deletion test exercises core health, state, spaces, chat, runs, and gated task routes"
)]
async fn exercise_core_and_verify_tasks_absent(state: &AppState, router: &Router, bearer: &str) {
    assert!(!state.plugins().has_plugin(TASKS_PLUGIN_ID));

    // Core health check.
    let (status, _) =
        request_json(router, Request::get("/health").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);

    // Core workspace state.
    let (status, body) = request_json(
        router,
        Request::get("/api/state")
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/state failed: {body}");

    // Core Spaces listing.
    let (status, body) = request_json(
        router,
        Request::get("/api/spaces")
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/spaces failed: {body}");

    // Create a Core channel (room) and confirm it appears in workspace state.
    let (status, body) = request_json(
        router,
        Request::post("/api/channels")
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "name": "Core Only",
                    "visibility": "private"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert!(
        status == StatusCode::OK || status == StatusCode::CREATED,
        "POST /api/channels failed ({status}): {body}"
    );
    let created: Value = serde_json::from_str(&body).unwrap();
    let room_id = created["room"].as_i64().expect("created room id");

    // Send a message into the new room and read it back via /api/history.
    let (status, body) = request_json(
        router,
        Request::post("/api/talk")
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "room": room_id,
                    "text": "hello without tasks plugin"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert!(
        status == StatusCode::OK || status == StatusCode::CREATED,
        "POST /api/talk failed ({status}): {body}"
    );

    let (status, body) = request_json(
        router,
        Request::get(format!("/api/history?room={room_id}"))
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/history failed: {body}");
    let history: Value = serde_json::from_str(&body).unwrap();
    assert!(
        history["chat"].as_array().is_some_and(|msgs| msgs
            .iter()
            .any(|m| m["text"] == "hello without tasks plugin")),
        "expected posted message in history: {body}"
    );

    // Exercise full Core bounded thread lifecycle with ZERO tasks/thread_work rows!
    let (status, body) = request_json(
        router,
        Request::post("/api/threads")
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "title": "Pure Core Bounded Thread",
                    "channelId": room_id
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "POST /api/threads failed without tasks plugin ({status}): {body}"
    );
    let created_thread: Value = serde_json::from_str(&body).unwrap();
    let thread_id = created_thread["id"].as_i64().expect("created thread id");
    assert!(
        created_thread["work"].is_null(),
        "pure Core bounded thread must have no work facet: {body}"
    );
    let stored_room = state
        .rooms()
        .store()
        .get(RoomId::new(thread_id))
        .await
        .unwrap()
        .expect("bounded thread room stored");
    assert!(
        stored_room.task.is_none(),
        "POST /api/threads must create a Room with rooms.task IS NULL"
    );
    assert_eq!(
        state
            .rooms()
            .store()
            .fence_token_of(RoomId::new(thread_id))
            .await
            .unwrap(),
        Some(1),
        "POST /api/threads must initialize Core room_threads fence_token = 1"
    );

    // Send a message inside the pure Core bounded thread.
    let (status, body) = request_json(
        router,
        Request::post(format!("/api/threads/{thread_id}/messages"))
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "text": "hello in pure core bounded thread" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "POST /api/threads/{{id}}/messages failed ({status}): {body}"
    );

    // Update (rename + mark done + reopen) the pure Core bounded thread.
    let (status, body) = request_json(
        router,
        Request::patch(format!("/api/threads/{thread_id}"))
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "title": "Renamed Core Thread", "status": "done" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "PATCH /api/threads/{{id}} failed ({status}): {body}"
    );
    let updated_thread: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(updated_thread["title"], "Renamed Core Thread");
    assert_eq!(updated_thread["status"], "done");

    // Reassign the pure Core bounded thread (human -> main agent) and verify fence bump.
    let (status, body) = request_json(
        router,
        Request::post(format!("/api/threads/{thread_id}/assign"))
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "assigneeKind": "human" }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "POST /api/threads/{{id}}/assign failed ({status}): {body}"
    );
    let assigned: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(assigned["assigneeKind"], "human");
    assert_eq!(assigned["fenceToken"], 2);

    // Move device on the pure Core bounded thread.
    let (status, body) = request_json(
        router,
        Request::post(format!("/api/threads/{thread_id}/move-device"))
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "device": "server", "note": "handover test" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "POST /api/threads/{{id}}/move-device failed ({status}): {body}"
    );

    // Core approvers and agent provider endpoints still work with zero plugins loaded.
    for path in ["/api/approvers", "/api/agent/provider"] {
        let (status, body) = request_json(
            router,
            Request::get(path)
                .header("authorization", bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "Core GET {path} failed ({status}): {body}"
        );
    }

    if state.plugins().is_plugin_enabled("agents") {
        // Hatch a bot when the agents plugin is loaded (e.g. tasks-only deletion test).
        let (status, body) = request_json(
            router,
            Request::post("/api/agents/hatch")
                .header("authorization", bearer)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "prompt": "A focused bot that watches server logs",
                        "roomId": RoomId::MAIN.get()
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::CREATED,
            "POST /api/agents/hatch failed ({status}): {body}"
        );
        let hatched: Value = serde_json::from_str(&body).unwrap();
        assert!(
            hatched["dmRoomId"].as_i64().is_some(),
            "expected dmRoomId: {body}"
        );
    } else {
        // With 0 plugins (or agents disabled), every custom-bot / delegation / agent-permissions
        // route returns 404 Not Found.
        for (method, path) in [
            (Method::GET, "/api/agents"),
            (Method::POST, "/api/agents/hatch"),
            (Method::GET, "/api/agent/permissions"),
            (Method::POST, "/api/threads/1/delegate"),
            (Method::GET, "/api/plugins/agents/summary"),
        ] {
            let (status, body) = request_json(
                router,
                Request::builder()
                    .method(method.clone())
                    .uri(path)
                    .header("authorization", bearer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "expected 404 for {method} {path} without agents plugin, got {status}: {body}"
            );
        }
    }

    // Verify GET /api/sync succeeds cleanly with pure Core bounded threads.
    let (status, body) = request_json(
        router,
        Request::get("/api/sync?v=5")
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/sync failed: {body}");

    // Every tasks-domain route and plugin route returns 404 Not Found.
    for (method, path) in [
        (Method::GET, "/api/tasks"),
        (Method::POST, "/api/tasks/query"),
        (Method::GET, "/api/task-views"),
        (Method::GET, "/api/goals/compass"),
        (Method::GET, "/api/issues/board"),
        (Method::POST, "/api/threads/1/work/stage"),
        (Method::POST, "/api/rooms/1/proposals/1/start"),
        (Method::GET, "/api/plugins/tasks/summary"),
    ] {
        let (status, body) = request_json(
            router,
            Request::builder()
                .method(method.clone())
                .uri(path)
                .header("authorization", bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "expected 404 for {method} {path} without tasks plugin, got {status}: {body}"
        );
    }

    // CoreRunService socket binds and responds cleanly without tasks plugin.
    let core_runs = Arc::new(KernelCoreRunService::new());
    core_runs.bind(Arc::new(NoopCoreRunService));
    assert!(core_runs.run_status("nonexistent").await.unwrap().is_none());
    state.plugins().use_core_runs(core_runs);
}

#[tokio::test]
async fn tasks_plugin_deletion_leaves_core_healthy() {
    let plugins: Vec<Arc<dyn OpenSecondPlugin>> = builtin_plugins()
        .into_iter()
        .filter(|plugin| plugin.manifest().id != TASKS_PLUGIN_ID)
        .collect();
    let (_dir, state, router, bearer) = boot_with_plugins(plugins).await;
    exercise_core_and_verify_tasks_absent(&state, &router, &bearer).await;
}

#[tokio::test]
async fn zero_plugins_leaves_core_healthy() {
    let (_dir, state, router, bearer) = boot_with_plugins(Vec::new()).await;
    exercise_core_and_verify_tasks_absent(&state, &router, &bearer).await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end tasks plugin vertical smoke and legacy migration test"
)]
async fn tasks_plugin_enabled_serves_full_vertical_routes_and_migrates_legacy_rows() {
    let (_dir, state, router, bearer) = boot_with_plugins(builtin_plugins()).await;
    assert!(state.plugins().has_plugin(TASKS_PLUGIN_ID));

    // 1. Plugin summary endpoint is served.
    let (status, body) = request_json(
        &router,
        Request::get("/api/plugins/tasks/summary")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "GET /api/plugins/tasks/summary: {body}"
    );

    // 2. POST/GET /api/tasks works via opensecond-plugin-tasks.
    let (status, body) = request_json(
        &router,
        Request::post("/api/tasks")
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "title": "Plugin vertical task", "body": "Verify full plugin route" })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "POST /api/tasks: {body}");

    let (status, body) = request_json(
        &router,
        Request::get("/api/tasks")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/tasks: {body}");
    assert!(
        body.contains("Plugin vertical task"),
        "expected created task in GET /api/tasks: {body}"
    );

    // 3. Issues board, Goals compass, and Task views routes are all served.
    let (status, body) = request_json(
        &router,
        Request::get("/api/issues/board")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/issues/board: {body}");

    let (status, body) = request_json(
        &router,
        Request::get("/api/goals/compass")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/goals/compass: {body}");

    let (status, body) = request_json(
        &router,
        Request::post("/api/task-views")
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "name": "My Focus View", "filter": {} }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "POST /api/task-views: {body}");

    let (status, body) = request_json(
        &router,
        Request::get("/api/task-views")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/task-views: {body}");
    assert!(
        body.contains("My Focus View"),
        "expected saved view in GET /api/task-views: {body}"
    );

    // 4. GET /api/state populates pluginState["tasks"].
    let (status, body) = request_json(
        &router,
        Request::get("/api/state")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/state: {body}");
    let state_json: Value = serde_json::from_str(&body).unwrap();
    assert!(
        state_json["pluginState"]["tasks"].is_object(),
        "expected pluginState[\"tasks\"] to be populated: {body}"
    );

    // 5. Core POST /api/threads still creates a pure Core bounded thread (rooms.task IS NULL)
    //    cleanly alongside the tasks plugin.
    let (status, body) = request_json(
        &router,
        Request::post("/api/threads")
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "title": "Coexisting Core Thread", "channelId": RoomId::MAIN.get() })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "POST /api/threads: {body}");
    let created: Value = serde_json::from_str(&body).unwrap();
    let thread_id = created["id"].as_i64().expect("created thread id");
    let stored_room = state
        .rooms()
        .store()
        .get(RoomId::new(thread_id))
        .await
        .unwrap()
        .expect("bounded thread room");
    assert!(
        stored_room.task.is_none(),
        "Core POST /api/threads keeps rooms.task IS NULL even when tasks plugin is enabled"
    );
}

#[derive(Debug)]
struct SocketProbePlugin {
    core_runs: std::sync::OnceLock<Arc<dyn opensecond_plugin_sdk::CoreRunService>>,
    room_writer: std::sync::OnceLock<Arc<dyn RoomWriter>>,
}

impl SocketProbePlugin {
    fn new() -> Self {
        Self {
            core_runs: std::sync::OnceLock::new(),
            room_writer: std::sync::OnceLock::new(),
        }
    }
}

const PROBE_MANIFEST: PluginManifest = PluginManifest {
    id: std::borrow::Cow::Borrowed("socket-probe"),
    name: std::borrow::Cow::Borrowed("Socket Probe"),
    version: std::borrow::Cow::Borrowed("0.1.0"),
    description: std::borrow::Cow::Borrowed("Verifies Phase 0 SDK sockets end-to-end"),
    capabilities: std::borrow::Cow::Borrowed(&[Capability::ReadRooms]),
    hooks: std::borrow::Cow::Borrowed(&[]),
    migrations: std::borrow::Cow::Borrowed(&[]),
    ui_slots: std::borrow::Cow::Borrowed(&[]),
    settings_schema: None,
    default_enabled: true,
};

impl OpenSecondPlugin for SocketProbePlugin {
    fn manifest(&self) -> &PluginManifest {
        &PROBE_MANIFEST
    }

    fn init<'a>(
        &'a self,
        ctx: &'a PluginContext,
    ) -> futures_util::future::BoxFuture<'a, Result<(), PluginError>> {
        if let Some(runs) = ctx.core_runs_arc() {
            drop(self.core_runs.set(runs));
        }
        if let Some(writer) = ctx.room_writer_arc() {
            drop(self.room_writer.set(writer));
        }
        Box::pin(async { Ok(()) })
    }

    fn health(&self) -> futures_util::future::BoxFuture<'_, PluginHealth> {
        Box::pin(async { PluginHealth::healthy() })
    }
}

#[derive(Debug)]
struct ProbeStateContributor;

impl StateContributor for ProbeStateContributor {
    fn plugin_id(&self) -> &'static str {
        "socket-probe"
    }

    fn state_slice(&self) -> futures_util::future::BoxFuture<'_, Value> {
        Box::pin(async { json!({ "ready": true, "count": 3 }) })
    }
}

#[derive(Debug)]
struct ProbeNeedsYouContributor;

impl NeedsYouContributor for ProbeNeedsYouContributor {
    fn items(
        &self,
        space_id: Option<SpaceId>,
    ) -> futures_util::future::BoxFuture<'_, Vec<NeedsYouItem>> {
        Box::pin(async move {
            vec![NeedsYouItem {
                plugin_id: "socket-probe".to_owned(),
                item_id: "n1".to_owned(),
                space_id,
                room_id: Some(RoomId::MAIN),
                title: "Socket probe needs attention".to_owned(),
                detail: None,
                urgency: "high".to_owned(),
                action_route: None,
                updated_at: "2026-12-30T02:00:00.000Z".to_owned(),
            }]
        })
    }
}

#[derive(Debug)]
struct ProbeMessageDecorator;

impl MessageBlockDecorator for ProbeMessageDecorator {
    fn plugin_id(&self) -> &'static str {
        "socket-probe"
    }

    fn decorate<'a>(
        &'a self,
        lines: &'a mut [opensecond_api::chat::ChatMessage],
    ) -> futures_util::future::BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            for line in lines {
                if line.text == "decorate-me" {
                    line.text.push_str(" [decorated]");
                }
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn phase0_sdk_sockets_are_wired_end_to_end() {
    let probe = Arc::new(SocketProbePlugin::new());
    let (_dir, state, router, bearer) = boot_with_plugins(vec![Arc::clone(&probe) as _]).await;

    // 1. RoomWriter socket creates a bounded room, posts a message + event line, and renames it.
    let writer = probe
        .room_writer
        .get()
        .expect("RoomWriter must be injected into built-in plugins");
    let created_room = writer
        .create_bounded_room(NewPluginBoundedRoom {
            parent_room_id: RoomId::MAIN,
            anchor_message_id: None,
            title: "Plugin Written Thread".to_owned(),
            assignee_agent_id: None,
            assign_human: false,
        })
        .await
        .unwrap();
    let msg_id = writer
        .post_message(created_room, "user", "decorate-me".to_owned(), Vec::new())
        .await
        .unwrap();
    assert!(msg_id.get() > 0);
    let evt_id = writer
        .post_event_line(created_room, "Plugin event".to_owned())
        .await
        .unwrap();
    assert!(evt_id.get() > msg_id.get());
    writer
        .update_room_title(created_room, "Plugin Renamed Thread".to_owned())
        .await
        .unwrap();
    assert_eq!(
        state
            .rooms()
            .store()
            .get(created_room)
            .await
            .unwrap()
            .unwrap()
            .name,
        "Plugin Renamed Thread"
    );

    // 2. CoreRunService socket spawns, inspects, and cancels a run in the created room.
    let runs = probe
        .core_runs
        .get()
        .expect("CoreRunService must be injected into built-in plugins");
    let handle = runs
        .spawn_run(CoreRunRequest {
            room_id: created_room,
            prompt: "Run a socket smoke check".to_owned(),
            label: Some("smoke".to_owned()),
            metadata: None,
        })
        .await
        .unwrap();
    assert_eq!(handle.room_id, created_room);
    assert!(matches!(
        runs.run_status(&handle.run_id).await.unwrap(),
        Some(CoreRunStatus::Running | CoreRunStatus::Completed)
    ));
    runs.cancel_run(&handle.run_id).await.unwrap();
    assert_eq!(
        runs.run_status(&handle.run_id).await.unwrap(),
        Some(CoreRunStatus::Cancelled)
    );

    // 3. StateContributor, NeedsYouContributor, and MessageBlockDecorator wired into unified registry.
    let registry = state.plugins().state_registry();
    registry.register_state_contributor(Arc::new(ProbeStateContributor));
    registry.register_needs_you_contributor(Arc::new(ProbeNeedsYouContributor));
    registry.register_message_decorator(Arc::new(ProbeMessageDecorator));

    let (status, body) = request_json(
        &router,
        Request::get(format!("/api/state?room={}", created_room.get()))
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /api/state failed: {body}");
    let state_json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(state_json["pluginState"]["socket-probe"]["ready"], true);
    assert_eq!(state_json["pluginState"]["socket-probe"]["count"], 3);
    assert!(
        state_json["chat"]
            .as_array()
            .is_some_and(|msgs| msgs.iter().any(|m| m["text"] == "decorate-me [decorated]")),
        "MessageBlockDecorator must run during GET /api/state: {body}"
    );

    let needs_items = registry.collect_needs_you(Some(SpaceId::PERSONAL)).await;
    assert_eq!(needs_items.len(), 1);
    assert_eq!(needs_items[0].title, "Socket probe needs attention");
}
