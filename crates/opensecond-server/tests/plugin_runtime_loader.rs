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
use axum::http::{Method, Request};
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_core::{DeviceDetails, ManualClock, OsRandom};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::runtime_loader::RuntimeExtensionsPage;
use serde_json::{Value, json};
use tempfile::TempDir;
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
