//! Google Drive OAuth connections (`google-drive:<account>`): `drive.readonly` vs opt-in write
//! scope, BYO Google OAuth client, pre-sign-in `spaces` & folder `scope`, `DiscoveryConnector`,
//! `ConnectionGate` (`read`/`change`/`share`/`delete`), cross-Space denial, `dependency_links`,
//! and disconnect (Google token revoke + vault purge + preserved `action_ledger`).

#![expect(
    clippy::unwrap_used,
    reason = "test fixtures and offline fake Drive server"
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State as AxumState};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::connection_catalog::CatalogPage;
use opensecond_api::connections::{
    ConnectionActivityPage, ConnectionDependenciesPage, ConnectionFlow, ConnectionView,
    ConnectionsPage, FlowState,
};
use opensecond_api::paths;
use opensecond_api::spaces::SpaceView;
use opensecond_connector_google_drive::{DRIVE_FULL_SCOPE, DRIVE_READONLY_SCOPE};
use opensecond_connector_oauth::DEFAULT_OAUTH_ACCESS_TOKEN_KEY;
use opensecond_core::RoomId;
use opensecond_core::scope::Visibility;
use opensecond_core::task::{Owner, Who};
use opensecond_db::{Database, NewChannel, NewTask};
use opensecond_server::config::AuthMode;
use serde_json::{Value, json};

use crate::common::{Call, TestApp};
use crate::messaging_fakes::FakeGoogle;

fn said(result: &opensecond_api::mcp::CallToolResult) -> (String, bool) {
    let text = result
        .content
        .iter()
        .filter_map(|c| c.as_text())
        .collect::<Vec<_>>()
        .join("\n");
    (text, result.is_error == Some(true))
}

#[derive(Debug, Default)]
struct FakeDriveState {
    files: Vec<Value>,
    ops: Vec<String>,
    created_seq: usize,
}

#[derive(Debug)]
struct FakeDrive {
    state: Mutex<FakeDriveState>,
}

impl FakeDrive {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeDriveState {
                files: vec![
                    json!({
                        "id": "folder-receipts",
                        "name": "Receipts",
                        "mimeType": "application/vnd.google-apps.folder",
                        "parents": ["root"],
                        "trashed": false
                    }),
                    json!({
                        "id": "folder-private",
                        "name": "Private",
                        "mimeType": "application/vnd.google-apps.folder",
                        "parents": ["root"],
                        "trashed": false
                    }),
                    json!({
                        "id": "file-rec-1",
                        "name": "Hotel-Receipt.txt",
                        "mimeType": "text/plain",
                        "parents": ["folder-receipts"],
                        "trashed": false
                    }),
                    json!({
                        "id": "file-priv-1",
                        "name": "Secret-Plan.txt",
                        "mimeType": "text/plain",
                        "parents": ["folder-private"],
                        "trashed": false
                    }),
                ],
                ops: Vec::new(),
                created_seq: 0,
            }),
        })
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "offline fake Google Drive API server for integration tests"
    )]
    async fn serve(self: &Arc<Self>) -> String {
        let router = axum::Router::new()
            .route("/files", axum::routing::get(list_files).post(create_file))
            .route(
                "/files/{id}",
                axum::routing::get(get_or_read_file).patch(patch_file),
            )
            .route(
                "/files/{id}/permissions",
                axum::routing::post(create_permission),
            )
            .with_state(Arc::clone(self));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await });
        format!("http://{addr}")
    }
}

async fn list_files(
    AxumState(drive): AxumState<Arc<FakeDrive>>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let q = params.get("q").map_or("", String::as_str);
    let mut state = drive.state.lock().unwrap();
    state.ops.push(format!("list:{q}"));

    if q.contains("appProperties has") {
        return axum::Json(json!({ "files": [] })).into_response();
    }
    let files: Vec<Value> = if q.contains("'root' in parents") {
        state
            .files
            .iter()
            .filter(|f| {
                f.get("parents")
                    .and_then(Value::as_array)
                    .is_some_and(|p| p.iter().any(|v| v == "root"))
            })
            .cloned()
            .collect()
    } else if q.contains("'folder-receipts' in parents") {
        state
            .files
            .iter()
            .filter(|f| {
                f.get("parents")
                    .and_then(Value::as_array)
                    .is_some_and(|p| p.iter().any(|v| v == "folder-receipts"))
            })
            .cloned()
            .collect()
    } else if q.contains("'folder-private' in parents") {
        state
            .files
            .iter()
            .filter(|f| {
                f.get("parents")
                    .and_then(Value::as_array)
                    .is_some_and(|p| p.iter().any(|v| v == "folder-private"))
            })
            .cloned()
            .collect()
    } else {
        state
            .files
            .iter()
            .filter(|f| {
                !q.contains("folder-receipts")
                    || f.get("parents")
                        .and_then(Value::as_array)
                        .is_some_and(|p| p.iter().any(|v| v == "folder-receipts"))
            })
            .cloned()
            .collect()
    };
    axum::Json(json!({ "files": files })).into_response()
}

async fn get_or_read_file(
    AxumState(drive): AxumState<Arc<FakeDrive>>,
    AxumPath(id): AxumPath<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let alt = params.get("alt").map(String::as_str);
    let mut state = drive.state.lock().unwrap();
    let file = state
        .files
        .iter()
        .find(|f| f.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .cloned();
    let Some(file) = file else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "error": "not found" })),
        )
            .into_response();
    };
    if alt == Some("media") {
        state.ops.push(format!("read:{id}"));
        let name = file.get("name").and_then(Value::as_str).unwrap_or("file");
        return (StatusCode::OK, format!("Contents of {name}")).into_response();
    }
    state.ops.push(format!("get:{id}"));
    axum::Json(file).into_response()
}

async fn create_file(AxumState(drive): AxumState<Arc<FakeDrive>>, body: Bytes) -> Response {
    let text = String::from_utf8_lossy(&body);
    let mut state = drive.state.lock().unwrap();
    state.created_seq += 1;
    let id = format!("doc-created-{}", state.created_seq);
    let parent = if text.contains("folder-receipts") {
        "folder-receipts"
    } else {
        "root"
    };
    let doc = json!({
        "id": id,
        "name": "Quarterly Notes",
        "mimeType": "application/vnd.google-apps.document",
        "parents": [parent],
        "trashed": false
    });
    state.ops.push(format!("create:{id}"));
    state.files.push(doc.clone());
    axum::Json(doc).into_response()
}

async fn patch_file(
    AxumState(drive): AxumState<Arc<FakeDrive>>,
    AxumPath(id): AxumPath<String>,
    axum::Json(patch): axum::Json<Value>,
) -> Response {
    let mut state = drive.state.lock().unwrap();
    state.ops.push(format!("patch:{id}"));
    if let Some(existing) = state
        .files
        .iter_mut()
        .find(|f| f.get("id").and_then(Value::as_str) == Some(id.as_str()))
    {
        if let Some(trashed) = patch.get("trashed") {
            existing["trashed"] = trashed.clone();
        }
        return axum::Json(existing.clone()).into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn create_permission(
    AxumState(drive): AxumState<Arc<FakeDrive>>,
    AxumPath(id): AxumPath<String>,
    axum::Json(perm): axum::Json<Value>,
) -> Response {
    let mut state = drive.state.lock().unwrap();
    state.ops.push(format!("share:{id}"));
    axum::Json(json!({
        "id": "perm-1",
        "role": perm.get("role").cloned().unwrap_or_else(|| json!("reader")),
        "emailAddress": perm.get("emailAddress").cloned().unwrap_or_else(|| json!("peer@example.com")),
        "type": "user"
    }))
    .into_response()
}

fn query_map(raw_url: &str) -> HashMap<String, String> {
    url::Url::parse(raw_url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end Google Drive flow: OAuth, scopes, discovery, folder filtering, gate, revoke"
)]
pub(crate) async fn google_drive_connects_enforces_folder_scope_and_gates_writes() {
    let google = Arc::new(FakeGoogle::default());
    let token_url = google.serve_tokens().await;
    let revoke_url = token_url.replace("/token", "/revoke");
    let drive = FakeDrive::new();
    let drive_base = drive.serve().await;

    let google_for_deps = Arc::clone(&google);
    let _ = &google_for_deps;
    let app = TestApp::with_dependencies(AuthMode::Enforce, move |mut deps, _| {
        "https://box.example".clone_into(&mut deps.public_url);
        "https://consent.example/auth".clone_into(&mut deps.connections.endpoints.google_authorize);
        deps.connections.endpoints.google_token = token_url;
        deps.connections.endpoints.google_revoke = revoke_url;
        deps.connections.endpoints.drive_api = drive_base.clone();
        deps.connections.endpoints.drive_upload_api = drive_base;
        deps
    })
    .await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    let office: SpaceView = app
        .call(
            Call::post(paths::SPACES)
                .token(&session)
                .json(&json!({ "name": "Office" })),
        )
        .await
        .read_as();
    let office_room = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "office-drive".to_owned(),
                space: opensecond_core::SpaceId::new(office.id),
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap()
        .id;

    // 1. Read-only Google Drive connection (default drive.readonly), BYO client, Spaces + scope set pre-sign-in.
    let readonly_start = app
        .call(
            Call::post(paths::CONNECTION_OAUTH_START)
                .token(&session)
                .json(&json!({
                    "connector": "google-drive",
                    "name": "ro",
                    "label": "Receipts Drive",
                    "spaces": [office.id],
                    "scope": { "folders": ["Receipts"] },
                    "client": { "clientId": "drv-1", "clientSecret": "drv-sec" }
                })),
        )
        .await;
    assert_eq!(readonly_start.status, 202, "{}", readonly_start.text);
    let readonly_flow: ConnectionFlow = readonly_start.read_as();
    assert_eq!(readonly_flow.connection_id, "google-drive:ro");
    let readonly_query = query_map(&readonly_flow.authorize_url);
    assert!(
        readonly_query["scope"].contains(DRIVE_READONLY_SCOPE),
        "{readonly_query:?}"
    );
    assert!(!readonly_query["scope"].contains(&format!("{DRIVE_FULL_SCOPE} ")));

    google.token(
        200,
        json!({ "access_token": "drv-ro-tok", "refresh_token": "drv-ro-ref", "expires_in": 3600 }),
    );
    let readonly_back = app
        .call(
            Call::get(paths::CONNECTION_OAUTH_CALLBACK)
                .query(&format!("state={}&code=c-ro", readonly_query["state"])),
        )
        .await;
    assert_eq!(readonly_back.status, 200, "{}", readonly_back.text);

    // Discovery appears on GET /api/connections/{id}, and catalog reflects connected status.
    let readonly_detail: ConnectionView = app
        .call(Call::get(&paths::connection("google-drive:ro")).token(&session))
        .await
        .read_as();
    assert_eq!(readonly_detail.spaces, [office.id]);
    let discovery = readonly_detail.discovery.expect("Drive discovery present");
    assert!(
        discovery.items.iter().any(|i| i.title == "Receipts"),
        "{discovery:?}"
    );
    let catalog: CatalogPage = app
        .call(
            Call::get(opensecond_api::connection_catalog::CATALOG)
                .query(&format!("space={}", office.id))
                .token(&session),
        )
        .await
        .read_as();
    let drive_catalog = catalog
        .entries
        .iter()
        .find(|e| e.id == "google-drive")
        .unwrap();
    assert!(drive_catalog.connected);
    assert_eq!(drive_catalog.connection_ids, ["google-drive:ro"]);

    // Scoped list/search/read allow files in Receipts and block Private files.
    let (list_txt, list_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_list",
            json!({ "connection": "google-drive:ro" }),
        )
        .await,
    );
    assert!(
        !list_err && list_txt.contains("Hotel-Receipt.txt"),
        "{list_txt}"
    );

    let (search_txt, search_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_search",
            json!({ "connection": "google-drive:ro", "text": "Plan" }),
        )
        .await,
    );
    assert!(
        !search_err && !search_txt.contains("Secret-Plan.txt"),
        "out-of-scope file must be filtered: {search_txt}"
    );

    let (read_ok, read_ok_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_read",
            json!({ "connection": "google-drive:ro", "file_id": "file-rec-1" }),
        )
        .await,
    );
    assert!(
        !read_ok_err && read_ok.contains("Hotel-Receipt"),
        "{read_ok}"
    );

    let (read_oob, read_oob_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_read",
            json!({ "connection": "google-drive:ro", "file_id": "file-priv-1" }),
        )
        .await,
    );
    assert!(read_oob_err && read_oob.contains("outside"), "{read_oob}");

    // Even if `change` is permitted in policy, read-only OAuth rejects create_doc cleanly.
    assert_eq!(
        app.call(
            Call::patch(&paths::connection("google-drive:ro"))
                .token(&session)
                .json(&json!({ "groups": { "change": "allow" } })),
        )
        .await
        .status,
        200
    );
    let (ro_write, ro_write_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_create_doc",
            json!({ "connection": "google-drive:ro", "name": "Blocked RO Doc" }),
        )
        .await,
    );
    assert!(ro_write_err && ro_write.contains("read-only"), "{ro_write}");

    // 2. Write-capable Drive account (`write: true` requests full DRIVE_FULL_SCOPE).
    let write_start = app
        .call(
            Call::post(paths::CONNECTION_OAUTH_START)
                .token(&session)
                .json(&json!({
                    "connector": "google-drive",
                    "name": "rw",
                    "label": "Team Drive",
                    "write": true,
                    "spaces": [office.id],
                    "scope": { "folders": ["Receipts"] },
                    "client": { "clientId": "drv-2", "clientSecret": "drv-sec-2" }
                })),
        )
        .await;
    assert_eq!(write_start.status, 202, "{}", write_start.text);
    let write_flow: ConnectionFlow = write_start.read_as();
    let write_query = query_map(&write_flow.authorize_url);
    assert!(
        write_query["scope"].contains(DRIVE_FULL_SCOPE),
        "{write_query:?}"
    );

    google.clear_tokens();
    google.token(
        200,
        json!({ "access_token": "drv-rw-tok", "refresh_token": "drv-rw-ref", "expires_in": 3600 }),
    );
    assert_eq!(
        app.call(
            Call::get(paths::CONNECTION_OAUTH_CALLBACK)
                .query(&format!("state={}&code=c-rw", write_query["state"])),
        )
        .await
        .status,
        200
    );
    let write_flow_done: ConnectionFlow = app
        .call(Call::get(&paths::connection_flow(&write_flow.flow_id)).token(&session))
        .await
        .read_as();
    assert_eq!(write_flow_done.state, FlowState::Completed);

    // `create_doc` asks first; after allowing `change`, it creates inside scoped Receipts folder.
    let (create_ask, create_ask_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_create_doc",
            json!({
                "connection": "google-drive:rw",
                "name": "Quarterly Notes",
                "content": "Q4 summary"
            }),
        )
        .await,
    );
    assert!(
        create_ask_err && create_ask.contains("connection_needs_ok"),
        "{create_ask}"
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::connection("google-drive:rw"))
                .token(&session)
                .json(&json!({ "groups": { "change": "allow" } })),
        )
        .await
        .status,
        200
    );
    let (create_ok, create_ok_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_create_doc",
            json!({
                "connection": "google-drive:rw",
                "name": "Quarterly Notes",
                "content": "Q4 summary"
            }),
        )
        .await,
    );
    assert!(
        !create_ok_err && create_ok.contains("doc-created-"),
        "{create_ok}"
    );

    // Share asks (`Ask`) and trash is `Never` by default.
    let (share_ask, share_ask_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_share",
            json!({
                "connection": "google-drive:rw",
                "file_id": "file-rec-1",
                "email": "peer@example.com"
            }),
        )
        .await,
    );
    assert!(
        share_ask_err && share_ask.contains("connection_needs_ok"),
        "{share_ask}"
    );

    let (trash_never, trash_never_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_trash",
            json!({ "connection": "google-drive:rw", "file_id": "file-rec-1" }),
        )
        .await,
    );
    assert!(
        trash_never_err && trash_never.contains("connection_never"),
        "{trash_never}"
    );

    // Cross-Space deny from Personal room.
    let (cross, cross_err) = said(
        &app.call_tool_in(
            RoomId::MAIN,
            "gdrive_list",
            json!({ "connection": "google-drive:rw" }),
        )
        .await,
    );
    assert!(
        cross_err && cross.contains("connection_space_denied"),
        "{cross}"
    );

    // Task dependency tracking & PATCH folder scope validation.
    let task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Gather Drive receipts".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap()
        .id;
    let (_, list_dep_err) = said(
        &app.call_tool_in(
            office_room,
            "gdrive_list",
            json!({ "connection": "google-drive:rw", "task_id": task.get() }),
        )
        .await,
    );
    assert!(!list_dep_err);
    let deps_page: ConnectionDependenciesPage = app
        .call(Call::get(&paths::connection_dependencies("google-drive:rw")).token(&session))
        .await
        .read_as();
    let task_str = task.get().to_string();
    assert!(
        deps_page.links.iter().any(|l| l.subject_id == task_str),
        "{deps_page:?}"
    );

    // Reauth works cleanly.
    let reauth = app
        .call(Call::post(&paths::connection_reauth("google-drive:rw")).token(&session))
        .await;
    assert_eq!(reauth.status, 200, "{}", reauth.text);

    // List view includes both Drive accounts.
    let page: ConnectionsPage = app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    assert!(page.connections.iter().any(|c| c.id == "google-drive:ro"));
    assert!(page.connections.iter().any(|c| c.id == "google-drive:rw"));

    // Delete revokes Google grant, purges vault secret, and keeps action_ledger history.
    assert_eq!(
        app.call(Call::delete(&paths::connection("google-drive:rw")).token(&session))
            .await
            .status,
        204
    );
    assert_ne!(google.revoked().len(), 0);
    let purged = app
        .state
        .connections()
        .unwrap()
        .broker()
        .vault()
        .get("google-drive:rw", DEFAULT_OAUTH_ACCESS_TOKEN_KEY)
        .await
        .unwrap();
    assert_eq!(purged, None);

    let ledger: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("google-drive:rw")).token(&session))
        .await
        .read_as();
    let decisions: Vec<&str> = ledger.rows.iter().map(|r| r.decision.as_str()).collect();
    for expected in ["allowed", "asked", "never", "space_denied"] {
        assert!(decisions.contains(&expected), "{expected}: {decisions:?}");
    }
}
