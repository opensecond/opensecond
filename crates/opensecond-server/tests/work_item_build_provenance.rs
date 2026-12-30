// License: PolyForm-Noncommercial-1.0.0

//! End-to-end integration tests for Issues PR 7: `POST /api/builds/provenance` auth matrix,
//! commit-to-build linking across `GET /api/issues/board`, `GET /api/threads/{id}`, `GET /api/sync`,
//! and Home SSE `v=5` `thread_updated` (`changeKind = "build"`), pre-ship revert locking, and
//! GitHub `release` webhook compare hook with ADR 0046 Space isolation.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise full auth, provenance, sync, and webhook flows"
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::builds::RecordBuildProvenanceResponse;
use opensecond_api::paths;
use opensecond_api::work_items::{EvidenceKind, IssuesBoardResponse, WorkItemDetail, WorkStatus};
use opensecond_core::agents::{Agent, AgentId, PrincipalKind as AgentPrincipalKind};
use opensecond_core::execution::{
    EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
};
use opensecond_core::scope::Visibility;
use opensecond_core::task::{Owner, TaskId, Who};
use opensecond_core::{DeviceDetails, ManualClock, OsRandom, RoomId, SpaceId};
use opensecond_db::{Database, DatabaseUrl, NewChannel, NewSpace, NewTask};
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

const PROGRAM_KEY: &str = "ci-release-program-key";
const SHA_PR_1: &str = "1111111111111111111111111111111111111111";
const SHA_PR_2: &str = "2222222222222222222222222222222222222222";
const SHA_REL_1: &str = "3333333333333333333333333333333333333333";
const SHA_REL_2: &str = "4444444444444444444444444444444444444444";
const SHA_UNTRACKED: &str = "5555555555555555555555555555555555555555";
const SHA_SPACE_B: &str = "6666666666666666666666666666666666666666";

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
    state: AppState,
    router: Router,
    bearer: String,
    agent_bearer: String,
}

async fn setup_app(auth_mode: AuthMode) -> TestHarness {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-26T12:00:00Z".parse::<Timestamp>().unwrap(),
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
        program_key: Some(PROGRAM_KEY.to_owned()),
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, auth_mode);
    state.plugins().boot().await.unwrap();
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("build-prov-test"),
            Some("Test"),
            Some("build-prov-dev"),
        ))
        .await
        .unwrap();
    let bearer = format!("Bearer {}", session.tokens.access.as_str());

    let agent_id = AgentId::parse("builder").unwrap();
    let now = state.clock().now();
    db.agents()
        .create_in_new_room(
            &Agent {
                id: agent_id.clone(),
                name: "Builder".to_owned(),
                dm_room_id: None,
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();
    let chan = db
        .scopes()
        .create_channel(
            NewChannel {
                space: SpaceId::PERSONAL,
                name: "eng".to_owned(),
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    let exec_tok = state
        .execution_tokens()
        .issue_or_reuse_chat(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: chan.id,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: ExecutionLaneKey::Channel {
                    scope_id: chan.id,
                    agent_id,
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let agent_bearer = format!("Bearer {}", exec_tok.as_str());

    TestHarness {
        dir,
        db,
        state,
        router,
        bearer,
        agent_bearer,
    }
}

async fn create_task_thread(
    h: &TestHarness,
    title: &str,
    room: Option<RoomId>,
) -> (TaskId, RoomId) {
    let now = h.state.clock().now();
    let (task, thread_room) =
        h.db.tasks()
            .create_with_thread(
                NewTask {
                    title: title.to_owned(),
                    owner: Some(Owner::Assistant),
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

async fn post_json(
    router: &Router,
    path: &str,
    bearer: Option<&str>,
    body: Value,
) -> (u16, String) {
    let mut req = Request::post(path).header("content-type", "application/json");
    if let Some(auth) = bearer {
        req = req.header("authorization", auth);
    }
    send_req(router, req.body(Body::from(body.to_string())).unwrap()).await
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
    pulls: Mutex<BTreeMap<u64, Value>>,
    check_runs: Mutex<BTreeMap<String, Value>>,
    compares: Mutex<BTreeMap<String, Value>>,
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
            get(|| async move { Json(json!({ "statuses": [] })) }),
        )
        .route(
            "/repos/{owner}/{repo}/compare/{basehead}",
            get(
                |State(st): State<Arc<MockGitHubState>>,
                 Path((_, _, basehead)): Path<(String, String, String)>| async move {
                    match st.compares.lock().unwrap().get(&basehead).cloned() {
                        Some(body) => Json(body).into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                },
            ),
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
        Some(&h.bearer),
        json!({ "enabled": true, "sqlitePath": sqlite_file }),
    )
    .await;
    assert_eq!(st, 200, "config failed: {body}");

    let (st, body) = post_json(
        &h.router,
        "/api/plugins/jisr/connectors",
        Some(&h.bearer),
        json!({
            "connectionId": "gh-main",
            "apiBaseUrl": format!("http://{mock_addr}"),
            "repos": ["acme/app", "other/untracked"],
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

#[expect(
    clippy::too_many_arguments,
    reason = "local test helper drives link-pr, check_run, and merged pull_request webhooks"
)]
async fn link_and_merge_via_webhook(
    h: &TestHarness,
    mock: &Arc<MockGitHubState>,
    secret: &str,
    thread_id: RoomId,
    repo: &str,
    pr_number: u64,
    merge_sha: &str,
    delivery_prefix: &str,
) {
    let (st, body) = post_json(
        &h.router,
        &format!("/api/threads/{}/work/evidence/link-pr", thread_id.get()),
        Some(&h.bearer),
        json!({ "repo": repo, "number": pr_number }),
    )
    .await;
    assert_eq!(st, 200, "link-pr failed: {body}");

    mock.check_runs.lock().unwrap().insert(
        merge_sha.to_owned(),
        json!({
            "check_runs": [{
                "id": pr_number * 10,
                "name": "ci",
                "status": "completed",
                "conclusion": "success",
                "completed_at": "2026-12-26T12:01:00Z",
                "app": { "slug": "github-actions" }
            }]
        }),
    );
    mock.pulls.lock().unwrap().insert(
        pr_number,
        json!({
            "id": pr_number * 100,
            "number": pr_number,
            "title": format!("PR #{pr_number}"),
            "state": "closed",
            "draft": false,
            "merged": true,
            "merged_at": "2026-12-26T12:02:00Z",
            "merge_commit_sha": merge_sha,
            "html_url": format!("https://github.com/{repo}/pull/{pr_number}"),
            "head": { "ref": format!("feat/{pr_number}"), "sha": merge_sha },
            "updated_at": "2026-12-26T12:02:00Z"
        }),
    );

    let ci_body = serde_json::to_vec(&json!({
        "action": "completed",
        "repository": { "full_name": repo },
        "check_run": {
            "id": pr_number * 10,
            "name": "ci",
            "head_sha": merge_sha,
            "status": "completed",
            "conclusion": "success",
            "completed_at": "2026-12-26T12:01:00Z",
            "pull_requests": [{ "number": pr_number }]
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "check_run",
            &format!("{delivery_prefix}-ci"),
            &ci_body
        )
        .await
        .0,
        200
    );

    let pr_body = serde_json::to_vec(&json!({
        "action": "closed",
        "repository": { "full_name": repo, "default_branch": "main" },
        "pull_request": {
            "id": pr_number * 100,
            "number": pr_number,
            "title": format!("PR #{pr_number}"),
            "state": "closed",
            "draft": false,
            "merged": true,
            "merged_at": "2026-12-26T12:02:00Z",
            "merge_commit_sha": merge_sha,
            "html_url": format!("https://github.com/{repo}/pull/{pr_number}"),
            "head": { "ref": format!("feat/{pr_number}"), "sha": merge_sha },
            "updated_at": "2026-12-26T12:02:00Z"
        }
    }))
    .unwrap();
    assert_eq!(
        post_signed_webhook(
            &h.router,
            "gh-main",
            secret,
            "pull_request",
            &format!("{delivery_prefix}-pr"),
            &pr_body
        )
        .await
        .0,
        200
    );
}

#[tokio::test]
async fn provenance_auth_matrix_validation_and_conflict() {
    for mode in [AuthMode::Enforce, AuthMode::Report] {
        let h = setup_app(mode).await;
        let payload = json!({
            "platform": "ios",
            "repo": "acme/app",
            "buildNumber": "10034",
            "version": "1.9.1",
            "commitSha": SHA_REL_1,
            "commitShas": [SHA_PR_1],
            "releaseTag": "v1.9.1-ios",
            "publishedAt": "2026-12-26T12:10:00Z"
        });

        // Anonymous is always 401 in both Enforce and Report modes.
        let (st, _) = post_json(&h.router, paths::BUILDS_PROVENANCE, None, payload.clone()).await;
        assert_eq!(st, 401, "mode={mode:?} anon must be 401");

        // Agent execution token is always 403.
        let (st, _) = post_json(
            &h.router,
            paths::BUILDS_PROVENANCE,
            Some(&h.agent_bearer),
            payload.clone(),
        )
        .await;
        assert_eq!(st, 403, "mode={mode:?} agent token must be 403");

        // Program key succeeds with source="ci_release".
        let (st, body) = post_json(
            &h.router,
            paths::BUILDS_PROVENANCE,
            Some(&format!("Bearer {PROGRAM_KEY}")),
            payload.clone(),
        )
        .await;
        assert_eq!(st, 200, "program key failed: {body}");
        let res: RecordBuildProvenanceResponse = serde_json::from_str(&body).unwrap();
        assert!(res.created);
        assert_eq!(res.build.source, "ci_release");

        // Paired human succeeds with source="owner_manual".
        let mut human_payload = payload.clone();
        human_payload["buildNumber"] = json!("10035");
        let (st, body) = post_json(
            &h.router,
            paths::BUILDS_PROVENANCE,
            Some(&h.bearer),
            human_payload,
        )
        .await;
        assert_eq!(st, 200, "human failed: {body}");
        let res_h: RecordBuildProvenanceResponse = serde_json::from_str(&body).unwrap();
        assert_eq!(res_h.build.source, "owner_manual");

        // Validation 400 checks (bad repo, bad SHA, bad timestamp).
        for bad in [
            json!({
                "platform": "ios", "repo": "invalid-repo", "buildNumber": "1",
                "commitSha": SHA_REL_1, "publishedAt": "2026-12-26T12:10:00Z"
            }),
            json!({
                "platform": "ios", "repo": "acme/app", "buildNumber": "1",
                "commitSha": "not-a-valid-40-char-sha-0000000000000000", "publishedAt": "2026-12-26T12:10:00Z"
            }),
            json!({
                "platform": "ios", "repo": "acme/app", "buildNumber": "1",
                "commitSha": SHA_REL_1, "publishedAt": "not-a-timestamp"
            }),
        ] {
            let (st, _) =
                post_json(&h.router, paths::BUILDS_PROVENANCE, Some(&h.bearer), bad).await;
            assert_eq!(st, 400);
        }

        // Conflict 409 on mismatched commitSha for same (platform, repo, buildNumber).
        let mut conflict = payload;
        conflict["commitSha"] = json!(SHA_REL_2);
        let (st, body) = post_json(
            &h.router,
            paths::BUILDS_PROVENANCE,
            Some(&h.bearer),
            conflict,
        )
        .await;
        assert_eq!(st, 409, "expected 409: {body}");
        let err: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(err["code"], "build_provenance_conflict");
    }
}

#[tokio::test]
async fn end_to_end_provenance_projection_sync_sse_revert_lock_and_release_webhook() {
    let h = setup_app(AuthMode::Enforce).await;
    let mock = Arc::new(MockGitHubState::default());
    let (addr, mock_task) = start_mock_github(Arc::clone(&mock)).await;
    let secret = "release-webhook-secret";
    configure_jisr(&h, addr, secret).await;

    let (_, tracked_id) = create_task_thread(&h, "Push alerts fix", None).await;
    let (_, revert_id) = create_task_thread(&h, "Revertable fix", None).await;
    let (_, untracked_id) = create_task_thread(&h, "Untracked repo fix", None).await;
    let (_, non_code_id) = create_task_thread(&h, "Write docs", None).await;

    // Bind Space B for ADR 0046 release-webhook isolation.
    let space_b =
        h.db.spaces()
            .create(
                &NewSpace {
                    name: "Space B".to_owned(),
                    ..NewSpace::default()
                },
                h.state.clock().now(),
            )
            .await
            .unwrap();
    let chan_b =
        h.db.scopes()
            .create_channel(
                NewChannel {
                    space: space_b.id,
                    name: "issues-b".to_owned(),
                    visibility: Visibility::Public,
                    agents: Vec::new(),
                    by: None,
                },
                h.state.clock().now(),
            )
            .await
            .unwrap();
    let (_, space_b_id) = create_task_thread(&h, "Space B item", Some(chan_b.id)).await;
    h.db.connections()
        .set_bindings(
            &ConnectionSource::of("github:gh-main").unwrap().object(),
            &[SpaceId::PERSONAL],
            h.state.clock().now(),
        )
        .await
        .unwrap();

    link_and_merge_via_webhook(
        &h, &mock, secret, tracked_id, "acme/app", 212, SHA_PR_1, "t1",
    )
    .await;
    link_and_merge_via_webhook(
        &h, &mock, secret, revert_id, "acme/app", 213, SHA_PR_2, "t2",
    )
    .await;
    link_and_merge_via_webhook(
        &h,
        &mock,
        secret,
        untracked_id,
        "other/untracked",
        9,
        SHA_UNTRACKED,
        "u1",
    )
    .await;

    // Seed merged verified PR in Space B directly (since gh-main is bound to Personal only).
    h.db.work_items()
        .record_evidence(
            opensecond_db::RecordEvidenceInput {
                thread_id: space_b_id,
                kind: opensecond_core::work_item::EvidenceKind::Pr,
                external_uri: "https://github.com/acme/app/pull/300".to_owned(),
                external_id: Some("github:acme/app#300".to_owned()),
                commit_sha: Some(SHA_SPACE_B.to_owned()),
                state: opensecond_core::work_item::EvidenceState::Merged,
                trust_level: opensecond_core::work_item::EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "jisr".to_owned(),
                payload_json: json!({
                    "repo": "acme/app", "number": 300, "mergeCommitSha": SHA_SPACE_B, "mergeState": "merged"
                }),
                observed_at: h.state.clock().now(),
                idempotency_key: Some("space-b-pr-300".to_owned()),
                auto_advance: true,
            },
            h.state.clock().now(),
        )
        .await
        .unwrap();

    let d_before = fetch_detail(&h, tracked_id).await;
    assert_eq!(d_before.summary.stage, WorkStatus::Done);
    let first_done_at = d_before.summary.first_done_at.clone().unwrap();
    assert!(!d_before.summary.build_tracking_enabled);
    assert_eq!(d_before.summary.build_label, None);

    // Pre-ship revert succeeds BEFORE build provenance arrives.
    let (st, body) = post_json(
        &h.router,
        &format!("/api/threads/{}/work/revert-before-ship", revert_id.get()),
        Some(&h.bearer),
        json!({ "reason": "Regressed in staging" }),
    )
    .await;
    assert_eq!(
        st, 200,
        "pre-ship revert before build should succeed: {body}"
    );

    let mut sse_rx = h.state.sync().subscribe();

    // 1. Sibling build enables buildTrackingEnabled for acme/app -> "Not in a build yet".
    let (st, body) = post_json(
        &h.router,
        paths::BUILDS_PROVENANCE,
        Some(&format!("Bearer {PROGRAM_KEY}")),
        json!({
            "platform": "ios",
            "repo": "acme/app",
            "buildNumber": "10033",
            "version": "1.9.0",
            "commitSha": SHA_REL_1,
            "commitShas": [],
            "releaseTag": "v1.9.0-ios",
            "publishedAt": "2026-12-26T12:05:00Z"
        }),
    )
    .await;
    assert_eq!(st, 200, "sibling build failed: {body}");

    let d_tracked = fetch_detail(&h, tracked_id).await;
    assert!(d_tracked.summary.build_tracking_enabled);
    assert_eq!(
        d_tracked.summary.build_label.as_deref(),
        Some("Not in a build yet")
    );
    assert_eq!(d_tracked.summary.shipped_label, None);

    // Assert SSE event carries changeKind="build".
    let mut saw_build_sse = false;
    while let Ok(ev) = sse_rx.try_recv() {
        if let SyncLiveEvent::ThreadUpdated { payload, .. } = ev
            && RoomId::new(payload.thread_id.get()) == tracked_id
            && payload.change_kind.as_deref() == Some("build")
        {
            saw_build_sse = true;
        }
    }
    assert!(
        saw_build_sse,
        "expected Home SSE thread_updated with changeKind=build"
    );

    // 2. Build 10034 via GitHub `release` webhook compare hook links SHA_PR_1 (and NOT Space B's SHA_SPACE_B!).
    mock.compares.lock().unwrap().insert(
        "v1.9.0-ios...v1.9.1-ios".to_owned(),
        json!({
            "commits": [
                { "sha": SHA_PR_1 },
                { "sha": SHA_SPACE_B }
            ]
        }),
    );
    let release_body = serde_json::to_vec(&json!({
        "action": "published",
        "repository": { "full_name": "acme/app" },
        "release": {
            "tag_name": "v1.9.1-ios",
            "name": "iOS 1.9.1 (build 10034)",
            "target_commitish": SHA_REL_2,
            "draft": false,
            "published_at": "2026-12-26T12:15:00Z"
        }
    }))
    .unwrap();
    let (st, body) = post_signed_webhook(
        &h.router,
        "gh-main",
        secret,
        "release",
        "rel-10034",
        &release_body,
    )
    .await;
    assert_eq!(st, 200, "release webhook failed: {body}");

    // Verify GET /api/threads/{id}
    let d_shipped = fetch_detail(&h, tracked_id).await;
    assert_eq!(d_shipped.summary.stage, WorkStatus::Done);
    assert_eq!(
        d_shipped.summary.first_done_at.as_ref(),
        Some(&first_done_at)
    );
    assert!(d_shipped.summary.build_tracking_enabled);
    assert_eq!(
        d_shipped.summary.build_label.as_deref(),
        Some("In build 10034")
    );
    assert_eq!(
        d_shipped.summary.shipped_label.as_deref(),
        Some("In build 10034")
    );
    assert!(
        d_shipped
            .evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::InBuild)
    );

    // Space B item was strictly isolated by ADR 0046 (no in_build attached from gh-main).
    let d_space_b = fetch_detail(&h, space_b_id).await;
    assert!(
        !d_space_b
            .evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::InBuild),
        "ADR 0046 violation: gh-main release webhook must not attach evidence in Space B"
    );

    // Verify GET /api/issues/board
    let (st, body) = get_json(
        &h.router,
        &format!("{}?spaceId=1&doneWindowDays=14", paths::ISSUES_BOARD),
        &h.bearer,
    )
    .await;
    assert_eq!(st, 200, "board failed: {body}");
    let board: IssuesBoardResponse = serde_json::from_str(&body).unwrap();
    let card = board
        .columns
        .done
        .iter()
        .find(|w| w.thread_id.get() == tracked_id.get())
        .unwrap();
    assert!(card.build_tracking_enabled);
    assert_eq!(card.shipped_label.as_deref(), Some("In build 10034"));

    // Untracked repo & non-code items stay false / null.
    let d_untracked = fetch_detail(&h, untracked_id).await;
    assert!(!d_untracked.summary.build_tracking_enabled);
    assert_eq!(d_untracked.summary.build_label, None);
    assert_eq!(d_untracked.summary.shipped_label, None);

    let d_non_code = fetch_detail(&h, non_code_id).await;
    assert!(!d_non_code.summary.build_tracking_enabled);
    assert_eq!(d_non_code.summary.build_label, None);

    // Verify GET /api/sync carries buildTrackingEnabled + shippedLabel.
    let (st, body) = get_json(&h.router, &format!("{}?since=0", paths::SYNC), &h.bearer).await;
    assert_eq!(st, 200, "sync failed: {body}");
    let sync_val: Value = serde_json::from_str(&body).unwrap();
    let sync_thread = sync_val["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"].as_i64() == Some(tracked_id.get()))
        .unwrap();
    assert_eq!(sync_thread["workItem"]["buildTrackingEnabled"], true);
    assert_eq!(sync_thread["workItem"]["shippedLabel"], "In build 10034");

    // Pre-ship revert is now REFUSED (409 cannot_revert_shipped_item) after in_build attaches.
    let (st, body) = post_json(
        &h.router,
        &format!("/api/threads/{}/work/revert-before-ship", tracked_id.get()),
        Some(&h.bearer),
        json!({ "reason": "Too late to revert before ship" }),
    )
    .await;
    assert_eq!(st, 409, "shipped item revert must fail: {body}");
    let err: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(err["code"], "cannot_revert_shipped_item");

    mock_task.abort();
}
