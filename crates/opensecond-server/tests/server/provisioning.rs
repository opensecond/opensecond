//! Integration tests for `/api/provisioning/*`: curated open-core provider catalog, deterministic
//! cloud-init & generic Linux rendering with `--join-primary` Wave 3A ticket minting, async
//! `DigitalOcean` & Hetzner provisioning runs, SSE progress streaming, rollback on bootstrap
//! timeout, secret scrubbing/non-persistence, teardown/delete, and `OpenAPI` schema coverage.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests assert explicit HTTP status codes, payloads, and DB bytes"
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use http_body_util::BodyExt as _;
use opensecond_api::paths;
use opensecond_api::provisioning::{
    CreateProvisionRunRequest, DeleteProvisionRunResponse, DestroyProvisionRunRequest,
    DestroyProvisionRunResponse, PROVIDER_API_TOKEN_HEADER, PROVISIONING_EVENT,
    ProvisionProgressEvent, ProvisionProgressKind, ProvisionProvider, ProvisionProvidersResponse,
    ProvisionRollbackOutcome, ProvisionRunSnapshot, ProvisionRunsPage, ProvisionStage,
    RenderProvisionRequest, RenderProvisionResponse,
};
use opensecond_core::workspace_transfer::parse_transfer_code;
use opensecond_db::{Database, SettingKey};
use opensecond_provisioner::OrchestratorConfig;
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::provisioning::ProvisioningConfig;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::common::{Answer, Call, TestApp, check_against_document, documented_path};

const TEST_SSH_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA ops@example.com";
const FAKE_DO_TOKEN: &str = "do-fake-token-for-provisioning-tests";
const FAKE_HETZNER_TOKEN: &str = "hcloud-fake-token-for-provisioning-tests";
const SAMPLE_PUBLIC_DO_IP: &str = "203.0.113.10";
const SAMPLE_PUBLIC_HETZNER_IP: &str = "198.51.100.20";

#[derive(Clone, Copy, PartialEq, Eq)]
enum HealthMode {
    StartingOnceThenHealthy,
    BootstrappingForever,
}

#[derive(Default)]
struct MockCloudState {
    health_mode: Option<HealthMode>,
    health_hits: u32,
    do_create_auth: Vec<String>,
    do_user_data: Vec<String>,
    do_backups_enabled: Vec<String>,
    do_deleted: Vec<String>,
    hetzner_create_auth: Vec<String>,
    hetzner_user_data: Vec<String>,
    hetzner_backups_enabled: Vec<String>,
    hetzner_deleted: Vec<String>,
    delete_failures_remaining: u32,
    fail_delete_always: bool,
    echo_token_in_delete_error: bool,
}

struct MockCloudServer {
    base_url: String,
    state: Arc<Mutex<MockCloudState>>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for MockCloudServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send(()).ok();
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

fn header_token(headers: &HeaderMap) -> String {
    headers
        .get("authorization")
        .and_then(|val| val.to_str().ok())
        .unwrap_or("")
        .to_owned()
}

fn delete_error_json(is_hetzner: bool, raw_auth: &str, echo_token: bool) -> Value {
    let message = if echo_token {
        format!("upstream delete error while authenticating {raw_auth}")
    } else {
        "upstream transient delete error".to_owned()
    };
    if is_hetzner {
        json!({ "error": { "code": "server_error", "message": message } })
    } else {
        json!({ "id": "internal_error", "message": message })
    }
}

async fn mock_do_regions() -> (StatusCode, axum::Json<Value>) {
    (
        StatusCode::OK,
        axum::Json(json!({
            "regions": [{ "slug": "nyc3", "name": "New York 3", "available": true }],
            "links": {}
        })),
    )
}

async fn mock_do_sizes() -> (StatusCode, axum::Json<Value>) {
    (
        StatusCode::OK,
        axum::Json(json!({
            "sizes": [{
                "slug": "s-2vcpu-4gb",
                "memory": 4096,
                "vcpus": 2,
                "disk": 80,
                "price_monthly": 24,
                "regions": ["nyc3"],
                "available": true,
                "description": "Basic"
            }],
            "links": {}
        })),
    )
}

async fn mock_do_create_droplet(
    State(state): State<Arc<Mutex<MockCloudState>>>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<Value>,
) -> (StatusCode, axum::Json<Value>) {
    let mut guard = state.lock().unwrap();
    guard.do_create_auth.push(header_token(&headers));
    guard
        .do_user_data
        .push(body["user_data"].as_str().unwrap_or_default().to_owned());
    (
        StatusCode::ACCEPTED,
        axum::Json(json!({
            "droplet": { "id": 101, "status": "new", "networks": { "v4": [] } }
        })),
    )
}

async fn mock_do_get_droplet(Path(id): Path<u64>) -> (StatusCode, axum::Json<Value>) {
    (
        StatusCode::OK,
        axum::Json(json!({
            "droplet": {
                "id": id,
                "status": "active",
                "networks": {
                    "v4": [{ "ip_address": SAMPLE_PUBLIC_DO_IP, "type": "public" }]
                }
            }
        })),
    )
}

async fn mock_do_droplet_action(
    State(state): State<Arc<Mutex<MockCloudState>>>,
    Path(id): Path<u64>,
) -> (StatusCode, axum::Json<Value>) {
    state
        .lock()
        .unwrap()
        .do_backups_enabled
        .push(id.to_string());
    (
        StatusCode::CREATED,
        axum::Json(json!({ "action": { "id": 1 } })),
    )
}

async fn mock_do_delete_droplet(
    State(state): State<Arc<Mutex<MockCloudState>>>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> Response {
    let auth = header_token(&headers);
    let mut guard = state.lock().unwrap();
    if guard.fail_delete_always || guard.delete_failures_remaining > 0 {
        guard.delete_failures_remaining = guard.delete_failures_remaining.saturating_sub(1);
        let echo = guard.echo_token_in_delete_error;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(delete_error_json(false, &auth, echo)),
        )
            .into_response();
    }
    guard.do_deleted.push(id.to_string());
    StatusCode::NO_CONTENT.into_response()
}

async fn mock_hetzner_locations() -> (StatusCode, axum::Json<Value>) {
    (
        StatusCode::OK,
        axum::Json(json!({
            "locations": [{ "name": "ash", "description": "Ashburn, VA" }],
            "meta": {}
        })),
    )
}

async fn mock_hetzner_server_types() -> (StatusCode, axum::Json<Value>) {
    (
        StatusCode::OK,
        axum::Json(json!({
            "server_types": [{
                "name": "cpx21",
                "description": "CPX21",
                "cores": 3,
                "memory": 4,
                "disk": 80,
                "prices": [{ "location": "ash", "price_monthly": { "net": "8.99" } }],
                "deprecated": false,
                "architecture": "x86"
            }],
            "meta": {}
        })),
    )
}

async fn mock_hetzner_create_server(
    State(state): State<Arc<Mutex<MockCloudState>>>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<Value>,
) -> (StatusCode, axum::Json<Value>) {
    let mut guard = state.lock().unwrap();
    guard.hetzner_create_auth.push(header_token(&headers));
    guard
        .hetzner_user_data
        .push(body["user_data"].as_str().unwrap_or_default().to_owned());
    (
        StatusCode::CREATED,
        axum::Json(json!({
            "server": { "id": 202, "status": "initializing", "public_net": { "ipv4": null } }
        })),
    )
}

async fn mock_hetzner_get_server(Path(id): Path<u64>) -> (StatusCode, axum::Json<Value>) {
    (
        StatusCode::OK,
        axum::Json(json!({
            "server": {
                "id": id,
                "status": "running",
                "public_net": { "ipv4": { "ip": SAMPLE_PUBLIC_HETZNER_IP } }
            }
        })),
    )
}

async fn mock_hetzner_enable_backup(
    State(state): State<Arc<Mutex<MockCloudState>>>,
    Path(id): Path<u64>,
) -> (StatusCode, axum::Json<Value>) {
    state
        .lock()
        .unwrap()
        .hetzner_backups_enabled
        .push(id.to_string());
    (
        StatusCode::CREATED,
        axum::Json(json!({ "action": { "id": 2 } })),
    )
}

async fn mock_hetzner_delete_server(
    State(state): State<Arc<Mutex<MockCloudState>>>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> Response {
    let auth = header_token(&headers);
    let mut guard = state.lock().unwrap();
    if guard.fail_delete_always || guard.delete_failures_remaining > 0 {
        guard.delete_failures_remaining = guard.delete_failures_remaining.saturating_sub(1);
        let echo = guard.echo_token_in_delete_error;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(delete_error_json(true, &auth, echo)),
        )
            .into_response();
    }
    guard.hetzner_deleted.push(id.to_string());
    StatusCode::NO_CONTENT.into_response()
}

async fn mock_health(
    State(state): State<Arc<Mutex<MockCloudState>>>,
) -> (StatusCode, axum::Json<Value>) {
    let mut guard = state.lock().unwrap();
    guard.health_hits = guard.health_hits.saturating_add(1);
    let mode = guard
        .health_mode
        .unwrap_or(HealthMode::StartingOnceThenHealthy);
    match mode {
        HealthMode::BootstrappingForever => (
            StatusCode::OK,
            axum::Json(json!({ "status": "bootstrapping" })),
        ),
        HealthMode::StartingOnceThenHealthy => {
            if guard.health_hits == 1 {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    axum::Json(json!({ "status": "starting" })),
                )
            } else {
                (StatusCode::OK, axum::Json(json!({ "ok": true })))
            }
        }
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "test-only mock cloud provider router binds local loopback handlers directly"
)]
async fn spawn_mock_cloud(initial: MockCloudState) -> MockCloudServer {
    let state = Arc::new(Mutex::new(initial));
    let router = Router::new()
        .route("/v2/regions", get(mock_do_regions))
        .route("/v2/sizes", get(mock_do_sizes))
        .route("/v2/droplets", post(mock_do_create_droplet))
        .route(
            "/v2/droplets/{id}",
            get(mock_do_get_droplet).delete(mock_do_delete_droplet),
        )
        .route("/v2/droplets/{id}/actions", post(mock_do_droplet_action))
        .route("/v1/locations", get(mock_hetzner_locations))
        .route("/v1/server_types", get(mock_hetzner_server_types))
        .route("/v1/servers", post(mock_hetzner_create_server))
        .route(
            "/v1/servers/{id}",
            get(mock_hetzner_get_server).delete(mock_hetzner_delete_server),
        )
        .route(
            "/v1/servers/{id}/actions/enable_backup",
            post(mock_hetzner_enable_backup),
        )
        .route("/health", get(mock_health))
        .with_state(Arc::clone(&state));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        drop(
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    drop(stopped.await);
                })
                .await,
        );
    });
    MockCloudServer {
        base_url: format!("http://{addr}"),
        state,
        stop: Some(stop),
        task: Some(task),
    }
}

fn fast_orchestrator(bootstrap_timeout: Duration) -> OrchestratorConfig {
    OrchestratorConfig {
        auto_delete_on_failure: true,
        check_offers: true,
        poll_interval: Duration::from_millis(15),
        ip_timeout: Duration::from_secs(5),
        bootstrap_timeout,
        health_timeout: Duration::from_secs(5),
        destroy_attempts: 3,
        destroy_retry_delay: Duration::from_millis(15),
    }
}

async fn app_with_mock(mock_url: &str, bootstrap_timeout: Duration) -> TestApp {
    let base = mock_url.to_owned();
    let health = format!("{mock_url}/health");
    TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        provisioning: ProvisioningConfig {
            digitalocean_base_url: Some(base.clone()),
            hetzner_base_url: Some(base),
            probe_override_url: Some(health),
            allow_loopback: true,
            orchestrator: fast_orchestrator(bootstrap_timeout),
        },
        ..deps
    })
    .await
}

fn body<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

fn extract_embedded_join_code(yaml: &str) -> String {
    let marker = "OPENSECOND_JOIN_PRIMARY='";
    let start = yaml.find(marker).unwrap() + marker.len();
    let end = yaml[start..].find('\'').unwrap();
    yaml[start..start + end].to_owned()
}

async fn collect_provision_sse(
    app: &TestApp,
    bearer: &str,
    run_id: &str,
) -> (String, Vec<ProvisionProgressEvent>) {
    let resp = app
        .send(
            Call::get(&paths::provisioning_run_events(run_id))
                .header("authorization", &format!("Bearer {bearer}"))
                .request(),
        )
        .await;
    assert_eq!(resp.status(), 200);
    assert_eq!(
        resp.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next(),
        Some("text/event-stream")
    );
    let collected = tokio::time::timeout(Duration::from_secs(10), resp.into_body().collect())
        .await
        .unwrap()
        .unwrap()
        .to_bytes();
    let raw_text = String::from_utf8(collected.to_vec()).unwrap();
    let events = parse_sse_blocks(&raw_text, PROVISIONING_EVENT);
    (raw_text, events)
}

fn parse_sse_blocks(raw_text: &str, expected_event: &str) -> Vec<ProvisionProgressEvent> {
    let mut events = Vec::new();
    let mut current_event = None;
    for line in raw_text.lines() {
        if let Some(name) = line.strip_prefix("event:") {
            current_event = Some(name.trim().to_owned());
        } else if let Some(data) = line.strip_prefix("data:")
            && current_event.as_deref() == Some(expected_event)
        {
            events.push(serde_json::from_str(data.trim()).unwrap());
        }
    }
    events
}

async fn wait_for_live_provision_ready(mut body: Body, run_id: String) -> ProvisionProgressEvent {
    let mut buffer = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(end) = buffer.find("\n\n") {
            let block: String = buffer.drain(..end + 2).collect();
            let parsed = parse_sse_blocks(&block, PROVISIONING_EVENT);
            if let Some(ev) = parsed
                .into_iter()
                .find(|ev| ev.run_id == run_id && ev.stage == ProvisionStage::Ready)
            {
                return ev;
            }
            continue;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let frame = tokio::time::timeout(remaining, body.frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Ok(chunk) = frame.into_data() {
            buffer.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    }
}

async fn delete_run_with_optional_token(
    app: &TestApp,
    bearer: Option<&str>,
    id: &str,
    provider_token: Option<&str>,
) -> Answer {
    let mut call = Call::delete(&paths::provisioning_run(id));
    if let Some(tok) = bearer {
        call = call.header("authorization", &format!("Bearer {tok}"));
    }
    if let Some(api_tok) = provider_token {
        call = call.header(PROVIDER_API_TOKEN_HEADER, api_tok);
    }
    let answer = Answer::read(app.send(call.request()).await).await;
    check_against_document(
        &axum::http::Method::DELETE,
        &documented_path(paths::PROVISIONING_RUN),
        &answer,
    );
    answer
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|win| win == needle)
}

async fn assert_secrets_absent_from_db(app: &TestApp, secrets: &[&str]) {
    let db_bytes = std::fs::read(app.dir().join("opensecond.db")).unwrap();
    let wal_path = app.dir().join("opensecond.db-wal");
    let wal_bytes = wal_path
        .exists()
        .then(|| std::fs::read(&wal_path).unwrap())
        .unwrap_or_default();
    let db = Database::connect(&app.url).await.unwrap();
    let stored: Option<Value> = db
        .settings()
        .get(&SettingKey::new("provisioningRuns"))
        .await
        .unwrap();
    db.close().await.unwrap();
    let stored_json = stored
        .map(|val| serde_json::to_string(&val).unwrap())
        .unwrap_or_default();

    for secret in secrets {
        assert!(
            !contains_bytes(&db_bytes, secret.as_bytes()),
            "SQLite DB bytes leaked secret"
        );
        assert!(
            !contains_bytes(&wal_bytes, secret.as_bytes()),
            "SQLite WAL bytes leaked secret"
        );
        assert!(
            !stored_json.contains(secret),
            "persisted provisioningRuns JSON leaked secret"
        );
    }
}

async fn assert_provider_catalog_and_render_auth(
    app: &TestApp,
    session: &opensecond_core::session::Session,
) {
    assert_eq!(
        app.call(Call::get(paths::PROVISIONING_PROVIDERS))
            .await
            .status,
        401
    );
    let catalog_ans = app
        .call(Call::get(paths::PROVISIONING_PROVIDERS).token(session))
        .await;
    assert_eq!(catalog_ans.status, 200, "{}", catalog_ans.text);
    let catalog: ProvisionProvidersResponse = catalog_ans.read_as();
    assert_eq!(catalog.open_tcp_ports, [22, 80, 443]);
    assert!(
        catalog
            .providers
            .iter()
            .any(|p| p.provider == ProvisionProvider::DigitalOcean)
    );
    assert!(
        catalog
            .providers
            .iter()
            .any(|p| p.provider == ProvisionProvider::Hetzner)
    );
    assert!(
        catalog
            .providers
            .iter()
            .any(|p| p.provider == ProvisionProvider::GenericLinux)
    );

    assert_eq!(
        app.call(
            Call::post(paths::PROVISIONING_RENDER).json(&json!({ "provider": "generic_linux" }))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(paths::PROVISIONING_RENDER)
                .token(session)
                .json(&json!({
                    "provider": "digital_ocean",
                    "region": "nyc3",
                    "size": "s-2vcpu-4gb",
                    "hostname": "Bad_Host",
                    "sshPublicKeys": []
                })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(paths::PROVISIONING_RENDER)
                .token(session)
                .json(&json!({
                    "provider": "hetzner",
                    "region": "ash",
                    "size": "cpx21",
                    "hostname": "node1.example.com",
                    "sshPublicKeys": [TEST_SSH_KEY],
                    "joinPrimary": true,
                    "joinPrimaryCode": "oswt_explicit_conflict_code_1234"
                })),
        )
        .await
        .status,
        400
    );
}

#[tokio::test]
pub(crate) async fn providers_catalog_and_render_including_generic_linux_and_join_primary() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    assert_provider_catalog_and_render_auth(&app, &session).await;

    let generic_ans = app
        .call(
            Call::post(paths::PROVISIONING_RENDER)
                .token(&session)
                .json(&body(&RenderProvisionRequest {
                    provider: ProvisionProvider::GenericLinux,
                    region: None,
                    size: None,
                    hostname: None,
                    ssh_public_keys: Vec::new(),
                    join_primary: false,
                    join_primary_code: None,
                    join_primary_ttl_seconds: None,
                    include_machine_key: false,
                    enable_encrypted_data_volume: false,
                    enable_backups: false,
                    opensecond_version: Some("0.1.0-alpha.19".to_owned()),
                    installer_url: None,
                })),
        )
        .await;
    assert_eq!(generic_ans.status, 200, "{}", generic_ans.text);
    let generic: RenderProvisionResponse = generic_ans.read_as();
    assert!(generic.cloud_init.is_none());
    assert!(
        generic
            .install_command
            .as_deref()
            .is_some_and(|cmd| cmd.starts_with("curl -fsSL"))
    );

    let do_req = body(&RenderProvisionRequest {
        provider: ProvisionProvider::DigitalOcean,
        region: Some("nyc3".to_owned()),
        size: Some("s-2vcpu-4gb".to_owned()),
        hostname: Some("do-preview.example.com".to_owned()),
        ssh_public_keys: vec![TEST_SSH_KEY.to_owned()],
        join_primary: false,
        join_primary_code: None,
        join_primary_ttl_seconds: None,
        include_machine_key: false,
        enable_encrypted_data_volume: true,
        enable_backups: true,
        opensecond_version: None,
        installer_url: None,
    });
    let first_do: RenderProvisionResponse = app
        .call(
            Call::post(paths::PROVISIONING_RENDER)
                .token(&session)
                .json(&do_req),
        )
        .await
        .read_as();
    let second_do: RenderProvisionResponse = app
        .call(
            Call::post(paths::PROVISIONING_RENDER)
                .token(&session)
                .json(&do_req),
        )
        .await
        .read_as();
    assert_eq!(first_do.cloud_init, second_do.cloud_init);

    let hetz_ans = app
        .call(
            Call::post(paths::PROVISIONING_RENDER)
                .token(&session)
                .json(&body(&RenderProvisionRequest {
                    provider: ProvisionProvider::Hetzner,
                    region: Some("ash".to_owned()),
                    size: Some("cpx21".to_owned()),
                    hostname: Some("hetz-join.example.com".to_owned()),
                    ssh_public_keys: vec![TEST_SSH_KEY.to_owned()],
                    join_primary: true,
                    join_primary_code: None,
                    join_primary_ttl_seconds: Some(300),
                    include_machine_key: false,
                    enable_encrypted_data_volume: false,
                    enable_backups: false,
                    opensecond_version: None,
                    installer_url: None,
                })),
        )
        .await;
    assert_eq!(hetz_ans.status, 200, "{}", hetz_ans.text);
    let hetz: RenderProvisionResponse = hetz_ans.read_as();
    let ticket = hetz.join_transfer.unwrap();
    assert_eq!(ticket.fingerprint.len(), 16);
    let embedded = extract_embedded_join_code(hetz.cloud_init.as_deref().unwrap());
    assert!(embedded.starts_with("oswt_"));
    assert_eq!(
        parse_transfer_code(&embedded).unwrap().fingerprint,
        ticket.fingerprint
    );
}

async fn create_happy_run(
    app: &TestApp,
    bearer: &str,
    provider: ProvisionProvider,
    api_token: &str,
    region: &str,
    size: &str,
    hostname: &str,
    join_primary: bool,
) -> ProvisionRunSnapshot {
    let ans = app
        .call(
            Call::post(paths::PROVISIONING_RUNS)
                .header("authorization", &format!("Bearer {bearer}"))
                .json(&body(&CreateProvisionRunRequest {
                    provider,
                    api_token: api_token.to_owned(),
                    region: region.to_owned(),
                    size: size.to_owned(),
                    hostname: hostname.to_owned(),
                    ssh_public_keys: vec![TEST_SSH_KEY.to_owned()],
                    join_primary,
                    join_primary_code: None,
                    join_primary_ttl_seconds: join_primary.then_some(300),
                    include_machine_key: false,
                    enable_encrypted_data_volume: false,
                    enable_backups: true,
                    opensecond_version: None,
                    auto_delete_on_failure: Some(true),
                })),
        )
        .await;
    assert_eq!(ans.status, 202, "{}", ans.text);
    assert!(!ans.text.contains(api_token));
    ans.read_as()
}

async fn assert_run_queries_and_auth(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    expected_do_id: &str,
    minted_code: &str,
) {
    assert_eq!(
        app.call(Call::get(paths::PROVISIONING_RUNS)).await.status,
        401
    );
    let list_ans = app
        .call(Call::get(paths::PROVISIONING_RUNS).token(session))
        .await;
    assert_eq!(list_ans.status, 200);
    let page: ProvisionRunsPage = list_ans.read_as();
    assert_eq!(page.runs.len(), 2);
    assert!(!list_ans.text.contains(FAKE_DO_TOKEN));
    assert!(!list_ans.text.contains(FAKE_HETZNER_TOKEN));
    assert!(!list_ans.text.contains(minted_code));

    assert_eq!(
        app.call(Call::get(&paths::provisioning_run(expected_do_id)))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::get(&paths::provisioning_run("prov_missing")).token(session))
            .await
            .status,
        404
    );
    let got_ans = app
        .call(Call::get(&paths::provisioning_run(expected_do_id)).token(session))
        .await;
    assert_eq!(got_ans.status, 200);
    assert!(!got_ans.text.contains(FAKE_DO_TOKEN));

    assert_eq!(
        app.call(Call::get(&paths::provisioning_run_events("prov_missing")))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::get(&paths::provisioning_run_events("prov_missing")).token(session))
            .await
            .status,
        404
    );
}

#[tokio::test]
pub(crate) async fn digitalocean_and_hetzner_happy_paths_stream_sse_and_persist_without_leaking_tokens()
 {
    let mock = spawn_mock_cloud(MockCloudState::default()).await;
    let app = app_with_mock(&mock.base_url, Duration::from_secs(5)).await;
    let session = app.sign_in().await;
    let bearer = session.tokens.access.as_str();

    let live_resp = app
        .send(Call::get(paths::LIVE).token(&session).request())
        .await;
    assert_eq!(live_resp.status(), 200);
    let live_body = live_resp.into_body();

    let do_run = create_happy_run(
        &app,
        bearer,
        ProvisionProvider::DigitalOcean,
        FAKE_DO_TOKEN,
        "nyc3",
        "s-2vcpu-4gb",
        "do-node.example.com",
        true,
    )
    .await;
    let live_handle = tokio::spawn(wait_for_live_provision_ready(live_body, do_run.id.clone()));
    let (do_sse_raw, do_events) = collect_provision_sse(&app, bearer, &do_run.id).await;
    assert_eq!(do_events.last().unwrap().stage, ProvisionStage::Ready);
    assert_eq!(do_events.last().unwrap().server_id.as_deref(), Some("101"));
    assert_eq!(
        do_events.last().unwrap().ipv4.as_deref(),
        Some(SAMPLE_PUBLIC_DO_IP)
    );
    assert_eq!(live_handle.await.unwrap().server_id.as_deref(), Some("101"));

    let do_user_data = mock.state.lock().unwrap().do_user_data[0].clone();
    let minted_code = extract_embedded_join_code(&do_user_data);
    assert!(parse_transfer_code(&minted_code).is_ok());
    assert!(!do_sse_raw.contains(FAKE_DO_TOKEN));
    assert!(!do_sse_raw.contains(&minted_code));

    mock.state.lock().unwrap().health_hits = 0;
    let hetz_run = create_happy_run(
        &app,
        bearer,
        ProvisionProvider::Hetzner,
        FAKE_HETZNER_TOKEN,
        "ash",
        "cpx21",
        "hetz-node.example.com",
        false,
    )
    .await;
    let (hetz_sse_raw, hetz_events) = collect_provision_sse(&app, bearer, &hetz_run.id).await;
    assert_eq!(hetz_events.last().unwrap().stage, ProvisionStage::Ready);
    assert_eq!(
        hetz_events.last().unwrap().server_id.as_deref(),
        Some("202")
    );
    assert_eq!(
        hetz_events.last().unwrap().ipv4.as_deref(),
        Some(SAMPLE_PUBLIC_HETZNER_IP)
    );
    assert!(!hetz_sse_raw.contains(FAKE_HETZNER_TOKEN));

    assert_run_queries_and_auth(&app, &session, &do_run.id, &minted_code).await;
    assert_secrets_absent_from_db(&app, &[FAKE_DO_TOKEN, FAKE_HETZNER_TOKEN, &minted_code]).await;
}

#[tokio::test]
pub(crate) async fn bootstrap_timeout_triggers_rollback_destruction_and_scrubs_upstream_errors() {
    let mock = spawn_mock_cloud(MockCloudState {
        health_mode: Some(HealthMode::BootstrappingForever),
        delete_failures_remaining: 1,
        echo_token_in_delete_error: true,
        ..MockCloudState::default()
    })
    .await;
    let app = app_with_mock(&mock.base_url, Duration::from_millis(90)).await;
    let session = app.sign_in().await;
    let bearer = session.tokens.access.as_str();

    let run = create_happy_run(
        &app,
        bearer,
        ProvisionProvider::DigitalOcean,
        FAKE_DO_TOKEN,
        "nyc3",
        "s-2vcpu-4gb",
        "timeout.example.com",
        false,
    )
    .await;
    let (sse_raw, events) = collect_provision_sse(&app, bearer, &run.id).await;
    assert!(
        events
            .iter()
            .any(|ev| ev.stage == ProvisionStage::RollingBack)
    );
    assert!(
        events
            .iter()
            .any(|ev| matches!(ev.event, ProvisionProgressKind::RetryingDestroy { .. }))
    );
    assert_eq!(events.last().unwrap().stage, ProvisionStage::Failed);

    let snap: ProvisionRunSnapshot = app
        .call(Call::get(&paths::provisioning_run(&run.id)).token(&session))
        .await
        .read_as();
    assert_eq!(snap.stage, ProvisionStage::Failed);
    assert!(snap.destroyed);
    assert_eq!(
        snap.rollback,
        Some(ProvisionRollbackOutcome::Destroyed {
            server_id: "101".to_owned(),
        })
    );
    assert_eq!(mock.state.lock().unwrap().do_deleted, ["101"]);
    assert!(sse_raw.contains("[redacted]"));
    assert!(!sse_raw.contains(FAKE_DO_TOKEN));
    assert!(!snap.error.unwrap_or_default().contains(FAKE_DO_TOKEN));
    assert_secrets_absent_from_db(&app, &[FAKE_DO_TOKEN]).await;
}

async fn assert_destroy_and_cancel_paths(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    mock: &MockCloudServer,
    ready_id: &str,
) {
    assert_eq!(
        app.call(Call::post(&paths::provisioning_run_destroy(ready_id)).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(&paths::provisioning_run_destroy("prov_missing"))
                .token(session)
                .json(&json!({})),
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post(&paths::provisioning_run_destroy(ready_id))
                .token(session)
                .json(&json!({})),
        )
        .await
        .status,
        400
    );

    mock.state.lock().unwrap().fail_delete_always = true;
    mock.state.lock().unwrap().echo_token_in_delete_error = true;
    let fail_destroy = app
        .call(
            Call::post(&paths::provisioning_run_destroy(ready_id))
                .token(session)
                .json(&body(&DestroyProvisionRunRequest {
                    api_token: Some(FAKE_DO_TOKEN.to_owned()),
                })),
        )
        .await;
    assert_eq!(fail_destroy.status, 502, "{}", fail_destroy.text);
    assert!(!fail_destroy.text.contains(FAKE_DO_TOKEN));
    assert!(fail_destroy.text.contains("[redacted]"));

    mock.state.lock().unwrap().fail_delete_always = false;
    let ok_destroy = app
        .call(
            Call::post(&paths::provisioning_run_destroy(ready_id))
                .token(session)
                .json(&body(&DestroyProvisionRunRequest {
                    api_token: Some(FAKE_DO_TOKEN.to_owned()),
                })),
        )
        .await;
    assert_eq!(ok_destroy.status, 200, "{}", ok_destroy.text);
    let parsed_destroy: DestroyProvisionRunResponse = ok_destroy.read_as();
    assert!(parsed_destroy.destroyed);
    assert!(parsed_destroy.run.destroyed);
    assert_eq!(mock.state.lock().unwrap().do_deleted, ["101"]);

    // Start an in-progress run stuck in Bootstrapping, then cancel it without supplying apiToken.
    mock.state.lock().unwrap().health_mode = Some(HealthMode::BootstrappingForever);
    let active_run = create_happy_run(
        app,
        session.tokens.access.as_str(),
        ProvisionProvider::DigitalOcean,
        FAKE_DO_TOKEN,
        "nyc3",
        "s-2vcpu-4gb",
        "cancel.example.com",
        false,
    )
    .await;
    for _ in 0..100 {
        let cur: ProvisionRunSnapshot = app
            .call(Call::get(&paths::provisioning_run(&active_run.id)).token(session))
            .await
            .read_as();
        if cur.stage == ProvisionStage::Bootstrapping && cur.server_id.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let cancel_ans = app
        .call(
            Call::post(&paths::provisioning_run_destroy(&active_run.id))
                .token(session)
                .json(&json!({})),
        )
        .await;
    assert_eq!(cancel_ans.status, 200, "{}", cancel_ans.text);
    let cancelled: DestroyProvisionRunResponse = cancel_ans.read_as();
    assert!(cancelled.canceled);
    assert!(cancelled.destroyed);
    assert_eq!(mock.state.lock().unwrap().do_deleted, ["101", "101"]);
}

async fn assert_delete_paths(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    mock: &MockCloudServer,
    live_hetz_id: &str,
) {
    let bearer = session.tokens.access.as_str();
    assert_eq!(
        delete_run_with_optional_token(app, None, live_hetz_id, None)
            .await
            .status,
        401
    );
    assert_eq!(
        delete_run_with_optional_token(app, Some(bearer), "prov_missing", None)
            .await
            .status,
        404
    );
    assert_eq!(
        delete_run_with_optional_token(app, Some(bearer), live_hetz_id, None)
            .await
            .status,
        409
    );
    assert_eq!(
        delete_run_with_optional_token(app, Some(bearer), live_hetz_id, Some("   "))
            .await
            .status,
        400
    );

    mock.state.lock().unwrap().fail_delete_always = true;
    mock.state.lock().unwrap().echo_token_in_delete_error = true;
    let fail_del =
        delete_run_with_optional_token(app, Some(bearer), live_hetz_id, Some(FAKE_HETZNER_TOKEN))
            .await;
    assert_eq!(fail_del.status, 502, "{}", fail_del.text);
    assert!(!fail_del.text.contains(FAKE_HETZNER_TOKEN));

    mock.state.lock().unwrap().fail_delete_always = false;
    let ok_del =
        delete_run_with_optional_token(app, Some(bearer), live_hetz_id, Some(FAKE_HETZNER_TOKEN))
            .await;
    assert_eq!(ok_del.status, 200, "{}", ok_del.text);
    let parsed_del: DeleteProvisionRunResponse = ok_del.read_as();
    assert!(parsed_del.deleted);
    assert_eq!(parsed_del.destroyed_server_id.as_deref(), Some("202"));
    assert_eq!(
        app.call(Call::get(&paths::provisioning_run(live_hetz_id)).token(session))
            .await
            .status,
        404
    );
}

#[tokio::test]
pub(crate) async fn explicit_destroy_cancel_and_delete_cover_all_statuses() {
    let mock = spawn_mock_cloud(MockCloudState::default()).await;
    let app = app_with_mock(&mock.base_url, Duration::from_secs(5)).await;
    let session = app.sign_in().await;
    let bearer = session.tokens.access.as_str();

    assert_eq!(
        app.call(Call::post(paths::PROVISIONING_RUNS).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(paths::PROVISIONING_RUNS)
                .token(&session)
                .json(&body(&CreateProvisionRunRequest {
                    provider: ProvisionProvider::GenericLinux,
                    api_token: FAKE_DO_TOKEN.to_owned(),
                    region: "nyc3".to_owned(),
                    size: "s-2vcpu-4gb".to_owned(),
                    hostname: "bad.example.com".to_owned(),
                    ssh_public_keys: vec![TEST_SSH_KEY.to_owned()],
                    join_primary: false,
                    join_primary_code: None,
                    join_primary_ttl_seconds: None,
                    include_machine_key: false,
                    enable_encrypted_data_volume: false,
                    enable_backups: false,
                    opensecond_version: None,
                    auto_delete_on_failure: None,
                })),
        )
        .await
        .status,
        400
    );

    let ready_do = create_happy_run(
        &app,
        bearer,
        ProvisionProvider::DigitalOcean,
        FAKE_DO_TOKEN,
        "nyc3",
        "s-2vcpu-4gb",
        "ready-do.example.com",
        false,
    )
    .await;
    let (_, do_events) = collect_provision_sse(&app, bearer, &ready_do.id).await;
    assert_eq!(do_events.last().unwrap().stage, ProvisionStage::Ready);

    assert_destroy_and_cancel_paths(&app, &session, &mock, &ready_do.id).await;

    mock.state.lock().unwrap().health_mode = Some(HealthMode::StartingOnceThenHealthy);
    mock.state.lock().unwrap().health_hits = 0;
    let live_hetz = create_happy_run(
        &app,
        bearer,
        ProvisionProvider::Hetzner,
        FAKE_HETZNER_TOKEN,
        "ash",
        "cpx21",
        "live-hetz.example.com",
        false,
    )
    .await;
    let (_, hetz_events) = collect_provision_sse(&app, bearer, &live_hetz.id).await;
    assert_eq!(hetz_events.last().unwrap().stage, ProvisionStage::Ready);

    assert_delete_paths(&app, &session, &mock, &live_hetz.id).await;
}
