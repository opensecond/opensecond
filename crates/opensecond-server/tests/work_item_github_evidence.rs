// License: PolyForm-Noncommercial-1.0.0

//! End-to-end integration tests for Issues PR 6: GitHub `WorkEvidenceSink` (`JisrPlugin` ->
//! `KernelWorkEvidenceSink` -> `WorkItemStore` -> Home SSE `v=5` `thread_updated` cascades).
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "end-to-end integration tests exercise full webhook, REST, GraphQL, and security flows"
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::paths;
use opensecond_api::work_items::{
    CheckKind as ApiCheckKind, CheckStatus as ApiCheckStatus, ClosureKind, EvidenceKind,
    EvidenceState, EvidenceTrustLevel, LinkPrEvidenceResponse, MergeState, WorkEventKind,
    WorkItemDetail, WorkStatus,
};
use opensecond_core::agents::{Agent, AgentId, PrincipalKind as AgentPrincipalKind};
use opensecond_core::scope::Visibility;
use opensecond_core::task::{Owner, TaskId, Who};
use opensecond_core::work_item::{
    AssignmentRole, CheckKind, EvidenceKind as CoreEvidenceKind,
    EvidenceState as CoreEvidenceState, EvidenceTrustLevel as CoreTrustLevel, PrincipalKind,
    WorkActor,
};
use opensecond_core::{DeviceDetails, ManualClock, OsRandom, RoomId, SpaceId};
use opensecond_db::{
    Database, DatabaseUrl, NewChannel, NewSpace, NewTask,
    RecordEvidenceInput as DbRecordEvidenceInput, UpsertAssignmentInput,
};
use opensecond_plugin_connectors::{JISR_PLUGIN_ID, JisrPlugin, compute_signature_256};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::connections::catalog::Source as ConnectionSource;
use opensecond_server::services::sync::SyncLiveEvent;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct NoopAssistant;

impl Assistant for NoopAssistant {
    fn respond(
        &self,
        _turn: Turn,
        _live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async { Ok(Some("ok".to_owned())) })
    }
}

struct TestHarness {
    dir: TempDir,
    db: Database,
    clock: Arc<ManualClock>,
    state: AppState,
    router: Router,
    bearer: String,
}

async fn setup_app() -> TestHarness {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-06T12:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let deps = Dependencies {
        clock: Arc::clone(&clock) as _,
        random: Arc::new(OsRandom),
        assistant: Arc::new(NoopAssistant),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins: builtin_plugins(),
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("gh-evidence-test"),
            Some("Test"),
            Some("gh-evidence-dev"),
        ))
        .await
        .unwrap();
    let bearer = format!("Bearer {}", session.tokens.access.as_str());
    TestHarness {
        dir,
        db,
        clock,
        state,
        router,
        bearer,
    }
}

async fn create_task_thread(
    h: &TestHarness,
    title: &str,
    parent: Option<TaskId>,
    room: Option<RoomId>,
) -> (TaskId, RoomId) {
    let now = h.state.clock().now();
    let (task, thread_room) =
        h.db.tasks()
            .create_with_thread(
                NewTask {
                    title: title.to_owned(),
                    owner: Some(Owner::Assistant),
                    parent,
                    room,
                    ..NewTask::default()
                },
                Who::Assistant,
                now,
            )
            .await
            .unwrap();
    (task.id, thread_room.unwrap().id)
}

async fn send_req(router: &Router, req: Request<Body>) -> (u16, String) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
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

async fn post_signed_webhook(
    router: &Router,
    connection_id: &str,
    secret: &str,
    event_name: &str,
    delivery_id: &str,
    body: &[u8],
) -> (u16, String) {
    let sig = compute_signature_256(secret.as_bytes(), body).unwrap();
    send_req(
        router,
        Request::post(format!("/api/plugins/jisr/webhooks/github/{connection_id}"))
            .header("content-type", "application/json")
            .header("x-github-event", event_name)
            .header("x-hub-signature-256", sig)
            .header("x-github-delivery", delivery_id)
            .body(Body::from(body.to_vec()))
            .unwrap(),
    )
    .await
}

#[derive(Default)]
struct MockGitHubState {
    hits: std::sync::atomic::AtomicUsize,
    pulls: Mutex<BTreeMap<u64, Value>>,
    check_runs: Mutex<BTreeMap<String, Value>>,
    statuses: Mutex<BTreeMap<String, Value>>,
    graphql: Mutex<Option<(StatusCode, Value)>>,
    external_manifest: Mutex<Option<Value>>,
}

#[expect(
    clippy::disallowed_methods,
    reason = "local loopback mock GitHub server in integration test"
)]
async fn start_mock_github(
    state: Arc<MockGitHubState>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route(
            "/repos/{owner}/{repo}/pulls/{number}",
            get(
                |State(st): State<Arc<MockGitHubState>>,
                 Path((_, _, num)): Path<(String, String, u64)>| async move {
                    st.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    match st.pulls.lock().unwrap().get(&num).cloned() {
                        Some(body) => Json(body).into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                },
            ),
        )
        .route(
            "/repos/{owner}/{repo}/commits/{sha}/check-runs",
            get(
                |State(st): State<Arc<MockGitHubState>>,
                 Path((_, _, sha)): Path<(String, String, String)>| async move {
                    st.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let body = st
                        .check_runs
                        .lock()
                        .unwrap()
                        .get(&sha)
                        .cloned()
                        .unwrap_or_else(|| json!({ "check_runs": [] }));
                    Json(body).into_response()
                },
            ),
        )
        .route(
            "/repos/{owner}/{repo}/commits/{sha}/status",
            get(
                |State(st): State<Arc<MockGitHubState>>,
                 Path((_, _, sha)): Path<(String, String, String)>| async move {
                    st.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let body = st
                        .statuses
                        .lock()
                        .unwrap()
                        .get(&sha)
                        .cloned()
                        .unwrap_or_else(|| json!({ "statuses": [] }));
                    Json(body).into_response()
                },
            ),
        )
        .route(
            "/graphql",
            post(|State(st): State<Arc<MockGitHubState>>| async move {
                st.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                match st.graphql.lock().unwrap().clone() {
                    Some((code, body)) => (code, Json(body)).into_response(),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }),
        )
        .route(
            "/manifest",
            get(|State(st): State<Arc<MockGitHubState>>| async move {
                match st.external_manifest.lock().unwrap().clone() {
                    Some(body) => Json(body).into_response(),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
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

async fn configure_jisr(h: &TestHarness, mock_addr: std::net::SocketAddr, secret: &str) {
    let sqlite_file = h.dir.path().join("jisr.sqlite").display().to_string();
    let (st, body) = post_json(
        &h.router,
        "/api/plugins/jisr/config",
        &h.bearer,
        json!({
            "enabled": true,
            "sqlitePath": sqlite_file,
        }),
    )
    .await;
    assert_eq!(st, 200, "config failed: {body}");

    let (st, body) = post_json(
        &h.router,
        "/api/plugins/jisr/connectors",
        &h.bearer,
        json!({
            "connectionId": "gh-main",
            "apiBaseUrl": format!("http://{mock_addr}"),
            "repos": ["acme/app"],
            "pollIssues": false,
            "pollPulls": true,
            "pollIssueComments": false,
            "allowUnauthenticated": true
        }),
    )
    .await;
    assert_eq!(st, 200, "connector upsert failed: {body}");

    let jisr = h
        .state
        .plugins()
        .plugin_as::<JisrPlugin>(JISR_PLUGIN_ID)
        .unwrap();
    jisr.set_runtime_secret("gh-main", "github_webhook_secret", secret);
    jisr.set_runtime_secret("gh-main", "github_token", "test-github-token");
}

async fn fetch_detail(h: &TestHarness, thread_id: RoomId) -> WorkItemDetail {
    let (st, body) = get_json(
        &h.router,
        &format!("/api/threads/{}", thread_id.get()),
        &h.bearer,
    )
    .await;
    assert_eq!(st, 200, "get thread failed: {body}");
    let parsed: Value = serde_json::from_str(&body).unwrap();
    serde_json::from_value(parsed["workItemDetail"].clone()).unwrap()
}

async fn assert_no_evidence(h: &TestHarness, thread_id: RoomId) {
    assert_eq!(
        fetch_detail(h, thread_id)
            .await
            .evidence
            .iter()
            .map(|e| e.id)
            .collect::<Vec<_>>(),
        Vec::<i64>::new()
    );
}

fn check_runs_json(passed: usize, failed: usize, pending: usize, ts: &str) -> Value {
    let mut runs = Vec::new();
    let mut id = 1u64;
    for i in 0..passed {
        runs.push(json!({
            "id": id,
            "name": format!("pass-{i}"),
            "status": "completed",
            "conclusion": "success",
            "completed_at": ts,
            "app": { "slug": "github-actions" }
        }));
        id += 1;
    }
    for i in 0..failed {
        runs.push(json!({
            "id": id,
            "name": format!("fail-{i}"),
            "status": "completed",
            "conclusion": "failure",
            "completed_at": ts,
            "app": { "slug": "github-actions" }
        }));
        id += 1;
    }
    for i in 0..pending {
        runs.push(json!({
            "id": id,
            "name": format!("pending-{i}"),
            "status": "in_progress",
            "conclusion": null,
            "started_at": ts,
            "app": { "slug": "github-actions" }
        }));
        id += 1;
    }
    json!({ "check_runs": runs })
}

#[tokio::test]
async fn end_to_end_pr_ci_merge_queue_sha_reset_idempotency_and_sse_cascade() {
    let h = setup_app().await;
    let mock = Arc::new(MockGitHubState::default());
    let (addr, mock_task) = start_mock_github(Arc::clone(&mock)).await;
    let secret = "unit-webhook-secret";
    configure_jisr(&h, addr, secret).await;

    let (parent_task_id, parent_id) = create_task_thread(&h, "Parent release", None, None).await;
    let (_child_task_id, child_id) =
        create_task_thread(&h, "Ship feature PR", Some(parent_task_id), None).await;

    // Parent keeps an independent unmet owner_accepted check so child merge must NOT auto-close parent.
    let (st, _) = post_json(
        &h.router,
        &format!("/api/threads/{}/work/checks", parent_id.get()),
        &h.bearer,
        json!({ "kind": "owner_accepted", "label": "Owner final OK", "required": true }),
    )
    .await;
    assert_eq!(st, 200);

    let mut sse_rx = h.state.sync().subscribe();

    // Link PR #42 on child -> starts as unverified placeholder with pending checks.
    let (st, body) = post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", child_id.get()),
        &h.bearer,
        json!({ "repo": "Acme/App", "number": 42 }),
    )
    .await;
    assert_eq!(st, 200, "link-pr failed: {body}");
    let linked: LinkPrEvidenceResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(
        linked.evidence.trust_level,
        EvidenceTrustLevel::UnverifiedClaim
    );
    assert_eq!(linked.pr_merged_check.status, ApiCheckStatus::Pending);
    assert_eq!(linked.ci_green_check.status, ApiCheckStatus::Pending);

    // 1. Draft PR webhook -> verified external, stays Draft.
    let sha1 = "1111111111111111111111111111111111111111";
    let sha2 = "2222222222222222222222222222222222222222";
    let merge_sha = "3333333333333333333333333333333333333333";
    let draft = serde_json::to_vec(&json!({
        "action": "opened",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 1001,
            "number": 42,
            "title": "Feature",
            "state": "open",
            "draft": true,
            "merged": false,
            "html_url": "https://github.com/acme/app/pull/42",
            "head": { "ref": "feat/42", "sha": sha1 },
            "updated_at": "2026-12-06T12:01:00Z"
        }
    }))
    .unwrap();
    let (st, _) =
        post_signed_webhook(&h.router, "gh-main", secret, "pull_request", "d-1", &draft).await;
    assert_eq!(st, 200);
    let d1 = fetch_detail(&h, child_id).await;
    let pr_ev = d1
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::Pr)
        .unwrap();
    assert_eq!(pr_ev.trust_level, EvidenceTrustLevel::VerifiedExternal);
    assert_eq!(pr_ev.source_plugin, "jisr");
    assert_eq!(pr_ev.pr.as_ref().unwrap().merge_state, MergeState::Draft);
    assert_eq!(pr_ev.pr.as_ref().unwrap().confirmed_by, "github");

    // 2. Ready PR + GraphQL queue position 2 -> in_review + InMergeQueue(2).
    *mock.graphql.lock().unwrap() = Some((
        StatusCode::OK,
        json!({
            "data": {
                "repository": {
                    "pullRequest": {
                        "mergeQueueEntry": { "position": 2, "state": "QUEUED" }
                    }
                }
            }
        }),
    ));
    let ready = serde_json::to_vec(&json!({
        "action": "enqueued",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 1001,
            "number": 42,
            "title": "Feature",
            "state": "open",
            "draft": false,
            "merged": false,
            "html_url": "https://github.com/acme/app/pull/42",
            "head": { "ref": "feat/42", "sha": sha1 },
            "updated_at": "2026-12-06T12:02:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "pull_request", "d-2", &ready)
            .await
            .0,
        200
    );
    let d2 = fetch_detail(&h, child_id).await;
    assert_eq!(d2.summary.stage, WorkStatus::InReview);
    let pr2 = d2
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::Pr)
        .unwrap();
    assert_eq!(
        pr2.pr.as_ref().unwrap().merge_state,
        MergeState::InMergeQueue
    );
    assert_eq!(pr2.pr.as_ref().unwrap().merge_queue_position, Some(2));

    // 3. Partial CI 5 of 7 -> pending.
    mock.check_runs.lock().unwrap().insert(
        sha1.to_owned(),
        check_runs_json(5, 0, 2, "2026-12-06T12:03:00Z"),
    );
    let ci_partial = serde_json::to_vec(&json!({
        "action": "completed",
        "repository": { "full_name": "acme/app" },
        "check_run": {
            "id": 501,
            "name": "pass-4",
            "head_sha": sha1,
            "status": "completed",
            "conclusion": "success",
            "completed_at": "2026-12-06T12:03:00Z",
            "pull_requests": [{ "number": 42 }]
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "check_run",
            "d-3",
            &ci_partial
        )
        .await
        .0,
        200
    );
    let d3 = fetch_detail(&h, child_id).await;
    let ci3 = d3
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::CiSuite)
        .unwrap();
    assert_eq!(ci3.state, EvidenceState::Pending);
    assert_eq!(ci3.ci.as_ref().unwrap().passed_count, 5);
    assert_eq!(ci3.ci.as_ref().unwrap().total_count, 7);

    // 4. Full green CI 7 of 7 on sha1 -> ci_green Passed.
    mock.check_runs.lock().unwrap().insert(
        sha1.to_owned(),
        check_runs_json(7, 0, 0, "2026-12-06T12:04:00Z"),
    );
    let ci_green = serde_json::to_vec(&json!({
        "action": "completed",
        "repository": { "full_name": "acme/app" },
        "check_run": {
            "id": 502,
            "name": "pass-6",
            "head_sha": sha1,
            "status": "completed",
            "conclusion": "success",
            "completed_at": "2026-12-06T12:04:00Z",
            "pull_requests": [{ "number": 42 }]
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "check_run", "d-4", &ci_green)
            .await
            .0,
        200
    );
    let d4 = fetch_detail(&h, child_id).await;
    assert_eq!(
        d4.proof_checks
            .iter()
            .find(|c| c.kind == ApiCheckKind::CiGreen)
            .unwrap()
            .status,
        ApiCheckStatus::Passed
    );

    // 5. Synchronize advances head SHA to sha2 -> resets ci_green to Pending!
    let sync_sha2 = serde_json::to_vec(&json!({
        "action": "synchronize",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 1001,
            "number": 42,
            "title": "Feature",
            "state": "open",
            "draft": false,
            "merged": false,
            "html_url": "https://github.com/acme/app/pull/42",
            "head": { "ref": "feat/42", "sha": sha2 },
            "updated_at": "2026-12-06T12:05:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "d-5",
            &sync_sha2
        )
        .await
        .0,
        200
    );
    let d5 = fetch_detail(&h, child_id).await;
    let d5_ci = d5
        .proof_checks
        .iter()
        .find(|c| c.kind == ApiCheckKind::CiGreen)
        .unwrap();
    assert_eq!(d5_ci.status, ApiCheckStatus::Pending);
    assert_eq!(d5_ci.satisfied_by_evidence_id, None);
    assert!(d5_ci.evidence.is_none());
    assert!(
        !d5.summary.status_line.contains("Checks pass"),
        "stale CI leaked into status_line: {}",
        d5.summary.status_line
    );

    // 6. Failed CI 6/7 on sha2 -> Failed, then re-run green 7/7 -> Passed.
    mock.check_runs.lock().unwrap().insert(
        sha2.to_owned(),
        check_runs_json(6, 1, 0, "2026-12-06T12:06:00Z"),
    );
    let ci_fail = serde_json::to_vec(&json!({
        "action": "completed",
        "repository": { "full_name": "acme/app" },
        "check_run": {
            "id": 601,
            "name": "fail-0",
            "head_sha": sha2,
            "status": "completed",
            "conclusion": "failure",
            "completed_at": "2026-12-06T12:06:00Z",
            "pull_requests": [{ "number": 42 }]
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "check_run", "d-6", &ci_fail)
            .await
            .0,
        200
    );
    let d6 = fetch_detail(&h, child_id).await;
    assert_eq!(
        d6.proof_checks
            .iter()
            .find(|c| c.kind == ApiCheckKind::CiGreen)
            .unwrap()
            .status,
        ApiCheckStatus::Failed
    );

    mock.check_runs.lock().unwrap().insert(
        sha2.to_owned(),
        check_runs_json(7, 0, 0, "2026-12-06T12:07:00Z"),
    );
    let ci_rerun = serde_json::to_vec(&json!({
        "action": "completed",
        "repository": { "full_name": "acme/app" },
        "check_run": {
            "id": 602,
            "name": "pass-6",
            "head_sha": sha2,
            "status": "completed",
            "conclusion": "success",
            "completed_at": "2026-12-06T12:07:00Z",
            "pull_requests": [{ "number": 42 }]
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "check_run", "d-7", &ci_rerun)
            .await
            .0,
        200
    );

    // 7. Merge PR -> Done (Verified), firstDoneAt set, statusLine = "PR #42 merged", parent stays active.
    let merged = serde_json::to_vec(&json!({
        "action": "closed",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 1001,
            "number": 42,
            "title": "Feature",
            "state": "closed",
            "draft": false,
            "merged": true,
            "merged_at": "2026-12-06T12:08:00Z",
            "merge_commit_sha": merge_sha,
            "html_url": "https://github.com/acme/app/pull/42",
            "head": { "ref": "feat/42", "sha": sha2 },
            "updated_at": "2026-12-06T12:08:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "pull_request", "d-8", &merged)
            .await
            .0,
        200
    );
    let d8 = fetch_detail(&h, child_id).await;
    assert_eq!(d8.summary.stage, WorkStatus::Done);
    assert_eq!(d8.summary.closure_kind, Some(ClosureKind::Verified));
    assert!(d8.summary.first_done_at.is_some());
    assert_eq!(d8.summary.status_line, "PR #42 merged");
    let first_done_at = d8.summary.first_done_at.clone();

    let parent_after = fetch_detail(&h, parent_id).await;
    assert_ne!(parent_after.summary.stage, WorkStatus::Done);

    // Verify Home SSE v=5 thread_updated cascaded to both child and parent.
    let mut saw_child_status = false;
    let mut saw_parent_update = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline && !(saw_child_status && saw_parent_update) {
        let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), sse_rx.recv()).await
        else {
            continue;
        };
        if let SyncLiveEvent::ThreadUpdated { payload, .. } = ev {
            let tid = RoomId::new(payload.thread_id.get());
            if tid == child_id && payload.change_kind.as_deref() == Some("status") {
                saw_child_status = true;
            }
            if tid == parent_id {
                saw_parent_update = true;
            }
        }
    }
    assert!(saw_child_status, "expected child SSE status cascade");
    assert!(saw_parent_update, "expected parent SSE cascade");

    // 8. Replay same merged webhook (even with a new delivery id) & send stale Draft webhook.
    let history_len = d8.status_history.len();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "d-8-replay",
            &merged
        )
        .await
        .0,
        200
    );
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "d-stale",
            &draft
        )
        .await
        .0,
        200
    );
    let d9 = fetch_detail(&h, child_id).await;
    assert_eq!(d9.status_history.len(), history_len);
    assert_eq!(d9.summary.stage, WorkStatus::Done);
    assert_eq!(d9.summary.first_done_at, first_done_at);

    mock_task.abort();
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn binding_priority_space_isolation_strict_target_ref_and_ambiguity() {
    let h = setup_app().await;
    let mock = Arc::new(MockGitHubState::default());
    let (addr, mock_task) = start_mock_github(Arc::clone(&mock)).await;
    let secret = "unit-webhook-secret";
    configure_jisr(&h, addr, secret).await;

    let now = h.state.clock().now();
    let other_space =
        h.db.spaces()
            .create(
                &NewSpace {
                    name: "Other".to_owned(),
                    ..NewSpace::default()
                },
                now,
            )
            .await
            .unwrap();
    let scope2 =
        h.db.scopes()
            .create_channel(
                NewChannel {
                    space: other_space.id,
                    name: "other-room".to_owned(),
                    visibility: Visibility::Public,
                    agents: Vec::new(),
                    by: None,
                },
                now,
            )
            .await
            .unwrap();

    // Thread A in Personal Space explicitly bound to PR #42.
    let (_, thread_a) = create_task_thread(&h, "Explicit #42", None, None).await;
    post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", thread_a.get()),
        &h.bearer,
        json!({ "repo": "acme/app", "number": 42 }),
    )
    .await;

    // Thread B in Personal Space (referenced by branch/trailer on PR #42 — Priority 1 must win!).
    let (task_b, thread_b) = create_task_thread(&h, "Secondary", None, None).await;

    // Thread C in other_space (must stay untouched by Personal-bound gh-main).
    let (_, thread_c) = create_task_thread(&h, "Isolated", None, Some(scope2.id)).await;

    // PR #42 with branch pointing to thread_b and trailer pointing to thread_c hits thread_a ONLY.
    let pr42 = serde_json::to_vec(&json!({
        "action": "opened",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 2001,
            "number": 42,
            "title": "PR 42",
            "body": format!("OpenSecond-Thread: thread-{}", thread_c.get()),
            "state": "open",
            "draft": false,
            "merged": false,
            "head": { "ref": format!("os/thread-{}", thread_b.get()), "sha": "4242424242424242424242424242424242424242" },
            "updated_at": "2026-12-06T12:10:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "pull_request", "p1", &pr42)
            .await
            .0,
        200
    );
    assert!(
        fetch_detail(&h, thread_a)
            .await
            .evidence
            .iter()
            .any(|e| e.trust_level == EvidenceTrustLevel::VerifiedExternal)
    );
    assert_no_evidence(&h, thread_b).await;
    assert_no_evidence(&h, thread_c).await;

    // PR #99 with cross-Space branch os/thread-<thread_c> must NOT touch thread_c until Space is bound.
    let pr99 = serde_json::to_vec(&json!({
        "action": "opened",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 2002,
            "number": 99,
            "title": "PR 99",
            "state": "open",
            "draft": false,
            "merged": false,
            "head": { "ref": format!("os/thread-{}", thread_c.get()), "sha": "9999999999999999999999999999999999999999" },
            "updated_at": "2026-12-06T12:11:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "pull_request", "p2", &pr99)
            .await
            .0,
        200
    );
    assert_no_evidence(&h, thread_c).await;
    // And PR #99 must never satisfy thread_a's #42 check.
    assert_eq!(
        fetch_detail(&h, thread_a)
            .await
            .proof_checks
            .iter()
            .find(|c| c.kind == ApiCheckKind::PrMerged)
            .unwrap()
            .status,
        ApiCheckStatus::Pending
    );

    // Bind gh-main to other_space -> a subsequent PR #99 update now binds thread_c cleanly.
    let gh_obj = ConnectionSource::of("github:gh-main").unwrap().object();
    h.db.connections()
        .set_bindings(&gh_obj, &[SpaceId::PERSONAL, other_space.id], now)
        .await
        .unwrap();
    let pr99_after_bind = serde_json::to_vec(&json!({
        "action": "synchronize",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 2002,
            "number": 99,
            "title": "PR 99",
            "state": "open",
            "draft": false,
            "merged": false,
            "head": { "ref": format!("os/thread-{}", thread_c.get()), "sha": "9999999999999999999999999999999999999999" },
            "updated_at": "2026-12-06T12:11:30Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "p2-retry",
            &pr99_after_bind
        )
        .await
        .0,
        200
    );
    assert!(
        fetch_detail(&h, thread_c)
            .await
            .evidence
            .iter()
            .any(|e| e.trust_level == EvidenceTrustLevel::VerifiedExternal)
    );

    // Ambiguous PR body with two distinct keys touches nothing; unique OS-<task_b> binds thread_b.
    let ambig = serde_json::to_vec(&json!({
        "action": "opened",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 2003,
            "number": 100,
            "title": "Ambiguous",
            "body": format!("Refs OS-{} and OS-{}", task_b.get(), task_b.get() + 99),
            "state": "open",
            "draft": false,
            "merged": false,
            "head": { "ref": "chore/ambig", "sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
            "updated_at": "2026-12-06T12:12:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "pull_request", "p3", &ambig)
            .await
            .0,
        200
    );
    assert_no_evidence(&h, thread_b).await;

    let unique = serde_json::to_vec(&json!({
        "action": "opened",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 2004,
            "number": 101,
            "title": "Unique key",
            "body": format!("Fixes OS-{}", task_b.get()),
            "state": "open",
            "draft": false,
            "merged": false,
            "head": { "ref": "chore/unique", "sha": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" },
            "updated_at": "2026-12-06T12:13:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "pull_request", "p4", &unique)
            .await
            .0,
        200
    );
    assert!(
        fetch_detail(&h, thread_b)
            .await
            .evidence
            .iter()
            .any(|e| e.external_id.as_deref() == Some("github:acme/app#101"))
    );

    mock_task.abort();
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn pre_ship_push_revert_shipped_lock_and_security_invariants() {
    let h = setup_app().await;
    let mock = Arc::new(MockGitHubState::default());
    let (addr, mock_task) = start_mock_github(Arc::clone(&mock)).await;
    let secret = "unit-webhook-secret";
    configure_jisr(&h, addr, secret).await;

    // 1. External plugin manifest declaring write_work_evidence MUST be rejected.
    *mock.external_manifest.lock().unwrap() = Some(json!({
        "id": "evil-ext",
        "name": "Evil External",
        "version": "1.0.0",
        "description": "Tries to claim write_work_evidence",
        "capabilities": ["write_work_evidence"],
        "hooks": [],
        "uiSlots": []
    }));
    let (st, body) = post_json(
        &h.router,
        paths::EXTERNAL_PLUGIN_INSTALL,
        &h.bearer,
        json!({ "endpointUrl": format!("http://{addr}"), "probeOnly": true }),
    )
    .await;
    assert!(
        st == 400 || st == 422,
        "expected external write_work_evidence manifest rejection, got {st}: {body}"
    );
    assert!(
        body.contains("write_work_evidence"),
        "expected error explaining write_work_evidence denial, got: {body}"
    );

    let now = h.state.clock().now();
    // Create agent lead for testing agent task_done demotion guard.
    let mut builder = Agent::main();
    builder.id = AgentId::parse("builder").unwrap();
    "Builder".clone_into(&mut builder.name);
    builder.dm_room_id = None;
    builder.home_space = SpaceId::PERSONAL;
    builder.principal_kind = AgentPrincipalKind::InternalSpecialist;
    h.db.agents().create(&builder, now).await.unwrap();

    let (_, unshipped_id) = create_task_thread(&h, "Unshipped revert target", None, None).await;
    h.db.work_items()
        .upsert_assignment(
            UpsertAssignmentInput {
                thread_id: unshipped_id,
                principal_kind: PrincipalKind::Agent,
                agent_id: Some(builder.id.clone()),
                role: AssignmentRole::Lead,
                assigned_by: Some("owner".to_owned()),
            },
            now,
        )
        .await
        .unwrap();

    post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", unshipped_id.get()),
        &h.bearer,
        json!({ "repo": "acme/app", "number": 55 }),
    )
    .await;

    // Agent task_done with unmet PR/CI checks still demotes to in_review (never Done).
    let demoted =
        h.db.work_items()
            .resolve_done(
                opensecond_db::ResolveDoneInput {
                    thread_id: unshipped_id,
                    actor: WorkActor::agent("builder", true),
                    manual_close: false,
                    reason: Some("looks done".to_owned()),
                    idempotency_key: None,
                },
                now,
            )
            .await
            .unwrap();
    assert!(matches!(
        demoted,
        opensecond_db::ResolveDoneOutcome::DemotedToInReview { .. }
    ));

    // Merge PR #55 with green CI -> Done (Verified).
    let head55 = "5555555555555555555555555555555555555555";
    let merge55 = "6666666666666666666666666666666666666666";
    mock.check_runs.lock().unwrap().insert(
        head55.to_owned(),
        check_runs_json(2, 0, 0, "2026-12-06T12:20:00Z"),
    );
    let merged55 = serde_json::to_vec(&json!({
        "action": "closed",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 5500,
            "number": 55,
            "title": "PR 55",
            "state": "closed",
            "draft": false,
            "merged": true,
            "merged_at": "2026-12-06T12:21:00Z",
            "merge_commit_sha": merge55,
            "html_url": "https://github.com/acme/app/pull/55",
            "head": { "ref": "feat/55", "sha": head55 },
            "updated_at": "2026-12-06T12:21:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "m-55",
            &merged55
        )
        .await
        .0,
        200
    );
    let done55 = fetch_detail(&h, unshipped_id).await;
    assert_eq!(done55.summary.stage, WorkStatus::Done);
    let first_done_55 = done55.summary.first_done_at.clone().unwrap();

    // Default-branch push revert transitions unshipped Done -> InReview, preserves firstDoneAt.
    let revert_push = serde_json::to_vec(&json!({
        "ref": "refs/heads/main",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "commits": [{
            "id": "7777777777777777777777777777777777777777",
            "message": format!("Revert PR 55\n\nThis reverts commit {merge55}."),
            "url": "https://github.com/acme/app/commit/7777777777777777777777777777777777777777",
            "timestamp": "2026-12-06T12:22:00Z"
        }]
    }))
    .unwrap();
    let (st, _) =
        post_signed_webhook(&h.router, "gh-main", secret, "push", "rev-55", &revert_push).await;
    assert_eq!(st, 200);
    let reverted55 = fetch_detail(&h, unshipped_id).await;
    assert_eq!(reverted55.summary.stage, WorkStatus::InReview);
    assert_eq!(
        reverted55.summary.first_done_at.as_ref(),
        Some(&first_done_55)
    );
    assert!(
        reverted55
            .evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::Pr && e.state == EvidenceState::Reverted)
    );
    assert_eq!(
        reverted55
            .proof_checks
            .iter()
            .find(|c| c.kind == ApiCheckKind::PrMerged)
            .unwrap()
            .status,
        ApiCheckStatus::Failed
    );
    assert!(
        reverted55
            .status_history
            .iter()
            .any(|e| e.kind == WorkEventKind::RevertedBeforeShip)
    );

    // 2. Shipped Done item stays Done and keeps pr_merged = Passed on push revert.
    let (_, shipped_id) = create_task_thread(&h, "Shipped item", None, None).await;
    post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", shipped_id.get()),
        &h.bearer,
        json!({ "repo": "acme/app", "number": 66 }),
    )
    .await;
    let head66 = "8888888888888888888888888888888888888888";
    let merge66 = "9999999999999999999999999999999999999999";
    mock.check_runs.lock().unwrap().insert(
        head66.to_owned(),
        check_runs_json(1, 0, 0, "2026-12-06T12:23:00Z"),
    );
    let merged66 = serde_json::to_vec(&json!({
        "action": "closed",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 6600,
            "number": 66,
            "title": "PR 66",
            "state": "closed",
            "draft": false,
            "merged": true,
            "merged_at": "2026-12-06T12:24:00Z",
            "merge_commit_sha": merge66,
            "html_url": "https://github.com/acme/app/pull/66",
            "head": { "ref": "feat/66", "sha": head66 },
            "updated_at": "2026-12-06T12:24:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "m-66",
            &merged66
        )
        .await
        .0,
        200
    );
    // Attach verified InBuild evidence.
    h.db.work_items()
        .record_evidence(
            DbRecordEvidenceInput {
                thread_id: shipped_id,
                kind: CoreEvidenceKind::InBuild,
                external_uri: "build://mac/300".to_owned(),
                external_id: None,
                commit_sha: Some(merge66.to_owned()),
                state: CoreEvidenceState::Passed,
                trust_level: CoreTrustLevel::VerifiedExternal,
                source_plugin: "ci_release".to_owned(),
                payload_json: json!({
                    "platform": "mac",
                    "buildNumber": "300",
                    "commitSha": merge66
                }),
                observed_at: "2026-12-06T12:25:00Z".parse::<Timestamp>().unwrap(),
                idempotency_key: Some("in-build-300".to_owned()),
                auto_advance: true,
            },
            now,
        )
        .await
        .unwrap();
    let revert66 = serde_json::to_vec(&json!({
        "ref": "refs/heads/main",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "commits": [{
            "id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "message": format!("This reverts commit {merge66}."),
            "timestamp": "2026-12-06T12:26:00Z"
        }]
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(&h.router, "gh-main", secret, "push", "rev-66", &revert66)
            .await
            .0,
        200
    );
    let shipped_after = fetch_detail(&h, shipped_id).await;
    assert_eq!(shipped_after.summary.stage, WorkStatus::Done);
    assert_eq!(
        shipped_after
            .proof_checks
            .iter()
            .find(|c| c.kind == ApiCheckKind::PrMerged)
            .unwrap()
            .status,
        ApiCheckStatus::Passed
    );

    // 3. VerifiedExternal evidence from Jisr cannot satisfy owner_accepted.
    let (_, owner_thread) = create_task_thread(&h, "Needs owner accept", None, None).await;
    h.db.work_items()
        .add_check(
            opensecond_db::NewWorkCheck {
                thread_id: owner_thread,
                kind: CheckKind::OwnerAccepted,
                label: "Human sign-off".to_owned(),
                target_ref: None,
                required: true,
            },
            now,
        )
        .await
        .unwrap();
    post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", owner_thread.get()),
        &h.bearer,
        json!({ "repo": "acme/app", "number": 77 }),
    )
    .await;
    let head77 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    mock.check_runs.lock().unwrap().insert(
        head77.to_owned(),
        check_runs_json(1, 0, 0, "2026-12-06T12:27:00Z"),
    );
    let merged77 = serde_json::to_vec(&json!({
        "action": "closed",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 7700,
            "number": 77,
            "title": "PR 77",
            "state": "closed",
            "draft": false,
            "merged": true,
            "merged_at": "2026-12-06T12:28:00Z",
            "merge_commit_sha": "cccccccccccccccccccccccccccccccccccccccc",
            "html_url": "https://github.com/acme/app/pull/77",
            "head": { "ref": "feat/77", "sha": head77 },
            "updated_at": "2026-12-06T12:28:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "m-77",
            &merged77
        )
        .await
        .0,
        200
    );
    let owner_after = fetch_detail(&h, owner_thread).await;
    assert_eq!(owner_after.summary.stage, WorkStatus::InReview);
    assert_eq!(
        owner_after
            .proof_checks
            .iter()
            .find(|c| c.kind == ApiCheckKind::OwnerAccepted)
            .unwrap()
            .status,
        ApiCheckStatus::Pending
    );

    // 4. link-pr immediately reconciles PR #88 from GitHub REST + CI when already available.
    let head88 = "dddddddddddddddddddddddddddddddddddddddd";
    mock.pulls.lock().unwrap().insert(
        88,
        json!({
            "number": 88,
            "state": "open",
            "draft": false,
            "merged": false,
            "auto_merge": { "enabled_by": { "login": "owner" } },
            "html_url": "https://github.com/acme/app/pull/88",
            "head": { "ref": "feat/88", "sha": head88 },
            "updated_at": "2026-12-06T12:29:00Z"
        }),
    );
    mock.check_runs.lock().unwrap().insert(
        head88.to_owned(),
        check_runs_json(3, 0, 0, "2026-12-06T12:29:00Z"),
    );
    let (_, reconcile_thread) =
        create_task_thread(&h, "Immediate link-pr reconcile", None, None).await;
    let (st, body) = post_json(
        &h.router,
        &format!(
            "/api/threads/{}/work/evidence/link-pr",
            reconcile_thread.get()
        ),
        &h.bearer,
        json!({ "repo": "acme/app", "number": 88 }),
    )
    .await;
    assert_eq!(st, 200, "link-pr reconcile failed: {body}");
    let linked88: LinkPrEvidenceResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(
        linked88.evidence.trust_level,
        EvidenceTrustLevel::VerifiedExternal
    );
    assert_eq!(
        linked88.evidence.pr.as_ref().unwrap().confirmed_by,
        "github"
    );
    assert_eq!(
        linked88.evidence.pr.as_ref().unwrap().merge_state,
        MergeState::AutoMergeEnabled
    );
    assert_eq!(linked88.ci_green_check.status, ApiCheckStatus::Passed);

    // 5. Signed webhook for an unconfigured repository leaves work items untouched.
    let (_, unrelated_thread) = create_task_thread(&h, "Out-of-scope repo", None, None).await;
    let out_of_scope_pr = serde_json::to_vec(&json!({
        "action": "opened",
        "repository": { "full_name": "other/unrelated", "default_branch": "main" },
        "pull_request": {
            "id": 9900,
            "number": 9,
            "title": "Unconfigured repo PR",
            "state": "open",
            "draft": false,
            "merged": false,
            "head": { "ref": format!("os/thread-{}", unrelated_thread.get()), "sha": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee" },
            "updated_at": "2026-12-06T12:30:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "oos-1",
            &out_of_scope_pr
        )
        .await
        .0,
        200
    );
    assert_no_evidence(&h, unrelated_thread).await;

    mock_task.abort();
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn audit_blockers_dedup_space_refusal_skewed_revert_wildcard_and_force_merge() {
    use opensecond_plugin_sdk::{
        PluginError, RecordEvidenceInput as SdkRecordEvidenceInput, WorkEvidenceSink as _,
    };
    use opensecond_server::plugins::work_evidence::KernelWorkEvidenceSink;
    use std::sync::atomic::Ordering;

    let h = setup_app().await;
    let mock = Arc::new(MockGitHubState::default());
    let (addr, mock_task) = start_mock_github(Arc::clone(&mock)).await;
    let secret = "unit-webhook-secret";
    configure_jisr(&h, addr, secret).await;

    let now = h.state.clock().now();
    let other_space =
        h.db.spaces()
            .create(
                &NewSpace {
                    name: "Unbound".to_owned(),
                    ..NewSpace::default()
                },
                now,
            )
            .await
            .unwrap();
    let other_scope =
        h.db.scopes()
            .create_channel(
                NewChannel {
                    space: other_space.id,
                    name: "unbound-room".to_owned(),
                    visibility: Visibility::Public,
                    agents: Vec::new(),
                    by: None,
                },
                now,
            )
            .await
            .unwrap();
    let (_, unbound_thread) =
        create_task_thread(&h, "Cross-space target", None, Some(other_scope.id)).await;

    // 1. Kernel refuses direct record_evidence targeting a Space not bound to connection_id.
    let sink = KernelWorkEvidenceSink::new(h.db.clone(), Arc::clone(&h.clock) as _)
        .for_plugin(JISR_PLUGIN_ID);
    let refused = sink
        .record_evidence(SdkRecordEvidenceInput {
            connection_id: "gh-main".to_owned(),
            thread_id: unbound_thread,
            kind: EvidenceKind::Pr,
            external_uri: "https://github.com/acme/app/pull/1".to_owned(),
            external_id: Some("github:acme/app#1".to_owned()),
            commit_sha: Some("1111111111111111111111111111111111111111".to_owned()),
            state: EvidenceState::Open,
            payload_json: json!({ "repo": "acme/app", "number": 1, "mergeState": "open" }),
            observed_at_ms: now.as_millisecond(),
            idempotency_key: "cross-space-denied".to_owned(),
        })
        .await;
    assert!(matches!(refused, Err(PluginError::ToolRefused(_))));
    assert_no_evidence(&h, unbound_thread).await;

    // 2. Duplicate webhook delivery skips process_verified_webhook (0 extra API hits);
    //    handled check_run does NOT bump webhooksIgnored, whereas unhandled delivery DOES.
    let (_, dup_thread) = create_task_thread(&h, "Dedup & force-merge", None, None).await;
    post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", dup_thread.get()),
        &h.bearer,
        json!({ "repo": "acme/app", "number": 71 }),
    )
    .await;
    let sha1 = "1111111111111111111111111111111111111111";
    let sha2 = "2222222222222222222222222222222222222222";
    let merge_sha = "3333333333333333333333333333333333333333";
    mock.check_runs.lock().unwrap().insert(
        sha1.to_owned(),
        check_runs_json(2, 0, 0, "2026-12-06T12:10:00Z"),
    );
    let open_pr = serde_json::to_vec(&json!({
        "action": "opened",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 7100, "number": 71, "title": "PR 71", "state": "open", "draft": false,
            "merged": false, "head": { "ref": "feat/71", "sha": sha1 },
            "updated_at": "2026-12-06T12:10:00Z"
        }
    }))
    .unwrap();
    let (st, _) = post_signed_webhook(
        &h.router,
        "gh-main",
        secret,
        "pull_request",
        "dup-1",
        &open_pr,
    )
    .await;
    assert_eq!(st, 200);
    let hits_after_first = mock.hits.load(Ordering::Relaxed);
    assert!(hits_after_first > 0);
    let (st, body) = post_signed_webhook(
        &h.router,
        "gh-main",
        secret,
        "pull_request",
        "dup-1",
        &open_pr,
    )
    .await;
    assert_eq!(st, 200);
    let dup_json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(dup_json["status"], "duplicate");
    assert_eq!(mock.hits.load(Ordering::Relaxed), hits_after_first);

    let ci_green = serde_json::to_vec(&json!({
        "action": "completed",
        "repository": { "full_name": "acme/app" },
        "check_run": {
            "id": 7101, "name": "ci", "head_sha": sha1, "status": "completed",
            "conclusion": "success", "completed_at": "2026-12-06T12:11:00Z",
            "pull_requests": [{ "number": 71 }]
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "check_run",
            "ci-71",
            &ci_green
        )
        .await
        .0,
        200
    );
    let status_after_handled = {
        let (st, body) = get_json(&h.router, "/api/plugins/jisr/status", &h.bearer).await;
        assert_eq!(st, 200);
        let parsed: Value = serde_json::from_str(&body).unwrap();
        parsed["telemetry"]["webhooksIgnored"].as_u64().unwrap()
    };
    assert_eq!(status_after_handled, 0);

    let unhandled_ping = serde_json::to_vec(&json!({ "zen": "keep it simple" })).unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "ping",
            "ping-1",
            &unhandled_ping
        )
        .await
        .0,
        200
    );
    let status_after_ignored = {
        let (st, body) = get_json(&h.router, "/api/plugins/jisr/status", &h.bearer).await;
        assert_eq!(st, 200);
        let parsed: Value = serde_json::from_str(&body).unwrap();
        parsed["telemetry"]["webhooksIgnored"].as_u64().unwrap()
    };
    assert_eq!(status_after_ignored, 1);

    // 3. Force-merged PR on untested head_sha (sha2 with 0 checks) resets stale sha1 ci_green.
    let force_merged = serde_json::to_vec(&json!({
        "action": "closed",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 7100, "number": 71, "title": "PR 71", "state": "closed", "draft": false,
            "merged": true, "merged_at": "2026-12-06T12:12:00Z", "merge_commit_sha": merge_sha,
            "head": { "ref": "feat/71", "sha": sha2 }, "updated_at": "2026-12-06T12:12:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "fm-71",
            &force_merged
        )
        .await
        .0,
        200
    );
    let fm_detail = fetch_detail(&h, dup_thread).await;
    assert_eq!(fm_detail.summary.stage, WorkStatus::InReview);
    assert_eq!(
        fm_detail
            .proof_checks
            .iter()
            .find(|c| c.kind == ApiCheckKind::CiGreen)
            .unwrap()
            .status,
        ApiCheckStatus::Pending
    );

    // 4. Clock-skewed revert commit timestamp (earlier than merged_at) still reverts Done item.
    let (_, skew_thread) = create_task_thread(&h, "Clock-skewed revert", None, None).await;
    post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", skew_thread.get()),
        &h.bearer,
        json!({ "repo": "acme/app", "number": 72 }),
    )
    .await;
    let head72 = "4444444444444444444444444444444444444444";
    let merge72 = "5555555555555555555555555555555555555555";
    mock.check_runs.lock().unwrap().insert(
        head72.to_owned(),
        check_runs_json(1, 0, 0, "2026-12-06T12:20:00Z"),
    );
    let merged72 = serde_json::to_vec(&json!({
        "action": "closed",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 7200, "number": 72, "title": "PR 72", "state": "closed", "draft": false,
            "merged": true, "merged_at": "2026-12-06T12:21:00Z", "merge_commit_sha": merge72,
            "head": { "ref": "feat/72", "sha": head72 }, "updated_at": "2026-12-06T12:21:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "m-72",
            &merged72
        )
        .await
        .0,
        200
    );
    let done72 = fetch_detail(&h, skew_thread).await;
    assert_eq!(done72.summary.stage, WorkStatus::Done);
    let first_done_72 = done72.summary.first_done_at.clone().unwrap();

    let skewed_push = serde_json::to_vec(&json!({
        "ref": "refs/heads/main",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "commits": [{
            "id": "6666666666666666666666666666666666666666",
            "message": format!("Revert PR 72\n\nThis reverts commit {merge72}."),
            "timestamp": "2026-12-06T12:00:00Z"
        }]
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "push",
            "rev-skew-72",
            &skewed_push
        )
        .await
        .0,
        200
    );
    let rev72 = fetch_detail(&h, skew_thread).await;
    assert_eq!(rev72.summary.stage, WorkStatus::InReview);
    assert_eq!(rev72.summary.first_done_at.as_ref(), Some(&first_done_72));
    assert_eq!(
        rev72
            .proof_checks
            .iter()
            .find(|c| c.kind == ApiCheckKind::PrMerged)
            .unwrap()
            .status,
        ApiCheckStatus::Failed
    );
    assert!(
        rev72
            .status_history
            .iter()
            .any(|e| e.kind == WorkEventKind::RevertedBeforeShip)
    );

    // 5. Wildcard notifications-only connection (repos: []) reconciles link-pr immediately.
    let (st, body) = post_json(
        &h.router,
        "/api/plugins/jisr/connectors",
        &h.bearer,
        json!({
            "connectionId": "gh-main",
            "apiBaseUrl": format!("http://{addr}"),
            "repos": [],
            "pollIssues": false,
            "pollPulls": false,
            "pollIssueComments": false,
            "pollNotifications": true,
            "allowUnauthenticated": true
        }),
    )
    .await;
    assert_eq!(st, 200, "wildcard connector upsert failed: {body}");
    let head73 = "7777777777777777777777777777777777777777";
    mock.pulls.lock().unwrap().insert(
        73,
        json!({
            "number": 73, "state": "open", "draft": false, "merged": false,
            "html_url": "https://github.com/acme/wild/pull/73",
            "head": { "ref": "feat/73", "sha": head73 },
            "updated_at": "2026-12-06T12:25:00Z"
        }),
    );
    mock.check_runs.lock().unwrap().insert(
        head73.to_owned(),
        check_runs_json(1, 0, 0, "2026-12-06T12:25:00Z"),
    );
    let (_, wild_thread) = create_task_thread(&h, "Wildcard reconcile", None, None).await;
    let (st, body) = post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", wild_thread.get()),
        &h.bearer,
        json!({ "repo": "acme/wild", "number": 73 }),
    )
    .await;
    assert_eq!(st, 200, "wildcard link-pr failed: {body}");
    let linked73: LinkPrEvidenceResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(
        linked73.evidence.trust_level,
        EvidenceTrustLevel::VerifiedExternal
    );
    assert_eq!(linked73.ci_green_check.status, ApiCheckStatus::Passed);

    mock_task.abort();
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn force_merge_after_sha_advance_keeps_item_in_review_and_hides_stale_green_ci() {
    let h = setup_app().await;
    let mock = Arc::new(MockGitHubState::default());
    let (addr, mock_task) = start_mock_github(Arc::clone(&mock)).await;
    let secret = "unit-webhook-secret";
    configure_jisr(&h, addr, secret).await;

    let (_, child_id) = create_task_thread(&h, "Force-merge guard", None, None).await;
    let (st, body) = post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", child_id.get()),
        &h.bearer,
        json!({ "repo": "acme/app", "number": 88 }),
    )
    .await;
    assert_eq!(st, 200, "link-pr failed: {body}");

    let sha1 = "1111111111111111111111111111111111111111";
    let sha2 = "2222222222222222222222222222222222222222";
    let merge_sha = "3333333333333333333333333333333333333333";

    // Green CI passes on sha1.
    mock.check_runs.lock().unwrap().insert(
        sha1.to_owned(),
        check_runs_json(7, 0, 0, "2026-12-06T12:01:00Z"),
    );
    let ci_sha1 = serde_json::to_vec(&json!({
        "action": "completed",
        "repository": { "full_name": "acme/app" },
        "check_run": {
            "id": 8801,
            "name": "ci",
            "head_sha": sha1,
            "status": "completed",
            "conclusion": "success",
            "completed_at": "2026-12-06T12:01:00Z",
            "pull_requests": [{ "number": 88 }]
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "check_run",
            "fm-ci-1",
            &ci_sha1
        )
        .await
        .0,
        200
    );

    // PR is force-merged at sha2 with NO CI suite recorded for sha2.
    let force_merged = serde_json::to_vec(&json!({
        "action": "closed",
        "repository": { "full_name": "acme/app", "default_branch": "main" },
        "pull_request": {
            "id": 8800,
            "number": 88,
            "title": "Force merge",
            "state": "closed",
            "draft": false,
            "merged": true,
            "merged_at": "2026-12-06T12:05:00Z",
            "merge_commit_sha": merge_sha,
            "html_url": "https://github.com/acme/app/pull/88",
            "head": { "ref": "feat/88", "sha": sha2 },
            "updated_at": "2026-12-06T12:05:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            "fm-pr-2",
            &force_merged
        )
        .await
        .0,
        200
    );

    let detail = fetch_detail(&h, child_id).await;
    assert_eq!(detail.summary.stage, WorkStatus::InReview);
    let ci_check = detail
        .proof_checks
        .iter()
        .find(|c| c.kind == ApiCheckKind::CiGreen)
        .unwrap();
    assert_eq!(ci_check.status, ApiCheckStatus::Pending);
    assert_eq!(ci_check.satisfied_by_evidence_id, None);
    assert!(ci_check.evidence.is_none());
    assert!(
        !detail.summary.status_line.contains("Checks pass"),
        "stale CI leaked into status_line: {}",
        detail.summary.status_line
    );

    mock_task.abort();
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}
