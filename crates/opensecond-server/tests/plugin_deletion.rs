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
use opensecond_core::{DeviceDetails, ManualClock, OsRandom};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_sdk::{CoreRunService as _, OpenSecondPlugin};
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
    assert!(state.tasks_plugin().is_none());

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
