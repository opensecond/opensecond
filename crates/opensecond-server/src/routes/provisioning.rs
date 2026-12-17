//! Open-core self-hosted server provisioning routes (`/api/provisioning/*`).

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::Stream;
use opensecond_api::error::ErrorBody;
use opensecond_api::provisioning::{
    CreateProvisionRunRequest, DeleteProvisionRunResponse, DestroyProvisionRunRequest,
    DestroyProvisionRunResponse, PROVIDER_API_TOKEN_HEADER, PROVISIONING_EVENT,
    ProvisionProgressEvent, ProvisionProgressKind, ProvisionProvidersResponse,
    ProvisionRunSnapshot, ProvisionRunsPage, RenderProvisionRequest, RenderProvisionResponse,
};
use zeroize::Zeroizing;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::provisioning::ProvisioningError;

const NO_BUFFERING: (&str, &str) = ("x-accel-buffering", "no");
const PING_INTERVAL_SECS: u64 = 15;

/// List supported open-core self-hosting providers (`DigitalOcean`, Hetzner, and generic Linux)
/// along with allow-listed regions, sizes, open firewall ports, and SSH key rules.
#[utoipa::path(
    get,
    path = "/api/provisioning/providers",
    tag = "provisioning",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Curated self-hosting provider catalog", body = ProvisionProvidersResponse),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn providers(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<ProvisionProvidersResponse>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.provisioning().providers()))
}

/// Render deterministic hardened cloud-init YAML and/or a one-line `curl ... | sudo sh` command,
/// optionally minting a single-use Wave 3A `--join-primary` transfer code.
#[utoipa::path(
    post,
    path = "/api/provisioning/render",
    tag = "provisioning",
    security(("bearer" = [])),
    request_body = RenderProvisionRequest,
    responses(
        (status = 200, description = "Rendered cloud-init and/or generic Linux install command", body = RenderProvisionResponse),
        (status = 400, description = "Invalid provisioning specification", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn render(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<RenderProvisionRequest>, Invalid>,
) -> Result<Json<RenderProvisionResponse>, ApiError> {
    let SignedIn(device_id) = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    let provider = request.provider;
    let response = app.provisioning().render(request).await?;
    tracing::info!(
        device = device_id.get(),
        provider = %provider,
        minted_join_transfer = response.join_transfer.is_some(),
        "rendered provisioning template"
    );
    Ok(Json(response))
}

/// Validate a provisioning specification, optionally mint a Wave 3A single-use transfer ticket,
/// and launch an asynchronous rollback-first provisioning run.
#[utoipa::path(
    post,
    path = "/api/provisioning/runs",
    tag = "provisioning",
    security(("bearer" = [])),
    request_body = CreateProvisionRunRequest,
    responses(
        (status = 202, description = "Provisioning run started", body = ProvisionRunSnapshot),
        (status = 400, description = "Invalid spec, unsupported provider, or rejected API token", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn start_run(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<CreateProvisionRunRequest>, Invalid>,
) -> Result<(StatusCode, Json<ProvisionRunSnapshot>), ApiError> {
    let SignedIn(device_id) = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    let snapshot = app.provisioning().start_run(request).await?;
    tracing::info!(
        device = device_id.get(),
        run_id = %snapshot.id,
        provider = %snapshot.spec.provider,
        region = %snapshot.spec.region,
        size = %snapshot.spec.size,
        "started server provisioning run"
    );
    Ok((StatusCode::ACCEPTED, Json(snapshot)))
}

/// List non-secret provisioning runs ordered newest-first.
#[utoipa::path(
    get,
    path = "/api/provisioning/runs",
    tag = "provisioning",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Non-secret provisioning runs", body = ProvisionRunsPage),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn list_runs(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<ProvisionRunsPage>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.provisioning().list_runs().await?))
}

/// Read the current non-secret snapshot of a provisioning run.
#[utoipa::path(
    get,
    path = "/api/provisioning/runs/{id}",
    tag = "provisioning",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Provisioning run identifier")),
    responses(
        (status = 200, description = "Current provisioning run snapshot", body = ProvisionRunSnapshot),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Provisioning run not found", body = ErrorBody),
    )
)]
pub(super) async fn get_run(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<ProvisionRunSnapshot>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.provisioning().get_run(&id).await?))
}

/// Stream structured provisioning progress events over Server-Sent Events (`event: provision`).
#[utoipa::path(
    get,
    path = "/api/provisioning/runs/{id}/events",
    tag = "provisioning",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Provisioning run identifier")),
    responses(
        (
            status = 200,
            description = "SSE stream of structured provisioning progress events",
            content_type = "text/event-stream",
            body = ProvisionProgressEvent
        ),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Provisioning run not found", body = ErrorBody),
    )
)]
pub(super) async fn run_events(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let _device = super::acting(device)?;
    let (history, rx) = app.provisioning().subscribe_run(&id).await?;
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    Ok((
        [NO_BUFFERING],
        Sse::new(provision_event_stream(history, rx)).keep_alive(keep_alive),
    ))
}

/// Cancel an active provisioning run (triggering rollback) or destroy the cloud server created
/// by a finished or kept run.
#[utoipa::path(
    post,
    path = "/api/provisioning/runs/{id}/destroy",
    tag = "provisioning",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Provisioning run identifier")),
    request_body = DestroyProvisionRunRequest,
    responses(
        (status = 200, description = "Provisioning run cancelled and/or server destroyed", body = DestroyProvisionRunResponse),
        (status = 400, description = "Missing or invalid provider API token", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Provisioning run not found", body = ErrorBody),
        (status = 502, description = "Provider API refused or failed server destruction", body = ErrorBody),
    )
)]
pub(super) async fn destroy_run(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<DestroyProvisionRunRequest>, Invalid>,
) -> Result<Json<DestroyProvisionRunResponse>, ApiError> {
    let SignedIn(device_id) = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    let response = app.provisioning().destroy_run(&id, request).await?;
    tracing::info!(
        device = device_id.get(),
        run_id = %response.id,
        canceled = response.canceled,
        destroyed = response.destroyed,
        "processed provisioning teardown"
    );
    Ok(Json(response))
}

/// Remove a provisioning run record, optionally passing `x-provider-api-token` to destroy an
/// active server before deleting the record.
#[utoipa::path(
    delete,
    path = "/api/provisioning/runs/{id}",
    tag = "provisioning",
    security(("bearer" = [])),
    params(
        ("id" = String, Path, description = "Provisioning run identifier"),
        ("x-provider-api-token" = Option<String>, Header, description = "Provider API token to destroy an active server before deleting"),
    ),
    responses(
        (status = 200, description = "Provisioning run record deleted", body = DeleteProvisionRunResponse),
        (status = 400, description = "Malformed provider API token header", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Provisioning run not found", body = ErrorBody),
        (status = 409, description = "Provisioned server is still active and no token was supplied", body = ErrorBody),
        (status = 502, description = "Provider API refused or failed server destruction", body = ErrorBody),
    )
)]
pub(super) async fn delete_run(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<DeleteProvisionRunResponse>, ApiError> {
    let SignedIn(device_id) = super::acting(device)?;
    let api_token = match headers.get(PROVIDER_API_TOKEN_HEADER) {
        Some(value) => {
            let text = value.to_str().map_err(|_| {
                ApiError::Provisioning(ProvisioningError::BadRequest(format!(
                    "{PROVIDER_API_TOKEN_HEADER} header must be valid ASCII"
                )))
            })?;
            if text.trim().is_empty() {
                return Err(ApiError::Provisioning(ProvisioningError::BadRequest(
                    format!("{PROVIDER_API_TOKEN_HEADER} header must not be empty"),
                )));
            }
            Some(Zeroizing::new(text.to_owned()))
        }
        None => None,
    };
    let response = app.provisioning().delete_run(&id, api_token).await?;
    tracing::info!(
        device = device_id.get(),
        run_id = %response.id,
        destroyed_server = response.destroyed_server_id.is_some(),
        "deleted provisioning run record"
    );
    Ok(Json(response))
}

fn provision_event_stream(
    history: Vec<ProvisionProgressEvent>,
    rx: tokio::sync::broadcast::Receiver<ProvisionProgressEvent>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    struct StreamState {
        pending: std::collections::VecDeque<ProvisionProgressEvent>,
        last_seq: Option<u32>,
        done: bool,
        rx: tokio::sync::broadcast::Receiver<ProvisionProgressEvent>,
    }

    let state = StreamState {
        pending: history.into(),
        last_seq: None,
        done: false,
        rx,
    };

    futures_util::stream::unfold(state, |mut state| async move {
        if state.done {
            return None;
        }
        if let Some(ev) = state.pending.pop_front() {
            state.last_seq = Some(state.last_seq.map_or(ev.sequence, |s| s.max(ev.sequence)));
            if state.pending.is_empty() && is_stream_closing(&ev) {
                state.done = true;
            }
            return Some((Ok(to_sse_event(&ev)), state));
        }
        loop {
            match state.rx.recv().await {
                Ok(ev) => {
                    if state.last_seq.is_some_and(|prev| ev.sequence <= prev) {
                        continue;
                    }
                    state.last_seq = Some(ev.sequence);
                    if is_stream_closing(&ev) {
                        state.done = true;
                    }
                    return Some((Ok(to_sse_event(&ev)), state));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
}

const fn is_stream_closing(ev: &ProvisionProgressEvent) -> bool {
    ev.stage.is_terminal() || matches!(ev.event, ProvisionProgressKind::Destroyed { .. })
}

fn to_sse_event(ev: &ProvisionProgressEvent) -> Event {
    let json = serde_json::to_string(ev).unwrap_or_else(|_| "{}".to_owned());
    Event::default()
        .id(ev.sequence.to_string())
        .event(PROVISIONING_EVENT)
        .data(json)
}
