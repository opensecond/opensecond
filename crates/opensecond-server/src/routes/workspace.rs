//! Sealed workspace export, atomic restore, primary handover, and SSE migration progress
//! routes (`/api/workspace/*`).

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::Stream;
use opensecond_api::error::ErrorBody;
use opensecond_api::workspace::{
    FINGERPRINT_HEADER, RESTORE_MACHINE_KEY_HEADER, StartMigrationRequest, TRANSFER_KEY_HEADER,
    TransferCodeRequest, TransferCodeResponse, WORKSPACE_BUNDLE_CONTENT_TYPE,
    WORKSPACE_MIGRATION_EVENT, WorkspaceExportRequest, WorkspaceHandoverRequest,
    WorkspaceHandoverResponse, WorkspaceMigrationEvent, WorkspaceMigrationJob,
    WorkspaceRestoreResponse,
};
use opensecond_core::workspace_transfer::decode_token_b64;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::workspace_transfer::WorkspaceTransferError;

const NO_BUFFERING: (&str, &str) = ("x-accel-buffering", "no");
const PING_INTERVAL_SECS: u64 = 15;

/// Mint a single-use, short-lived transfer code bound to an ephemeral AEAD key.
#[utoipa::path(
    post,
    path = "/api/workspace/transfer-code",
    tag = "workspace",
    security(("bearer" = [])),
    request_body = TransferCodeRequest,
    responses(
        (status = 200, description = "Single-use transfer code minted", body = TransferCodeResponse),
        (status = 400, description = "Invalid TTL or sourceUrl parameter", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn transfer_code(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<TransferCodeRequest>, Invalid>,
) -> Result<Json<TransferCodeResponse>, ApiError> {
    let SignedIn(device_id) = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    let response = app
        .workspace_transfer()
        .create_transfer_code(request)
        .await?;
    tracing::info!(
        device = device_id.get(),
        fingerprint = %response.fingerprint,
        include_machine_key = response.include_machine_key,
        "minted workspace transfer code"
    );
    Ok(Json(response))
}

/// Stream an end-to-end AEAD-encrypted workspace bundle (`opensecond.db`, `DATA_ENTRIES`,
/// `secrets`, and optional `machine.key` continuity material).
#[utoipa::path(
    post,
    path = "/api/workspace/export",
    tag = "workspace",
    request_body = WorkspaceExportRequest,
    responses(
        (
            status = 200,
            description = "AEAD-encrypted workspace bundle stream",
            content_type = "application/octet-stream",
            body = Vec<u8>,
            headers(("x-workspace-fingerprint" = String, description = "16-hex key confirmation fingerprint"))
        ),
        (status = 400, description = "Malformed transfer ticket or missing credentials", body = ErrorBody),
        (status = 401, description = "Invalid/expired ticket or unsigned transferKey request", body = ErrorBody),
        (status = 409, description = "Transfer ticket was already redeemed", body = ErrorBody),
    )
)]
pub(super) async fn export(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<WorkspaceExportRequest>, Invalid>,
) -> Result<Response, ApiError> {
    let is_signed_in = super::acting(device).is_ok();
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    let (fingerprint, stream) = app
        .workspace_transfer()
        .start_export(request, is_signed_in)
        .await?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, WORKSPACE_BUNDLE_CONTENT_TYPE)
        .header(header::CACHE_CONTROL, "no-store")
        .header(
            FINGERPRINT_HEADER,
            HeaderValue::from_str(&fingerprint).map_err(|_| ApiError::Internal)?,
        )
        .body(Body::from_stream(stream))
        .map_err(|_| ApiError::Internal)
}

/// Decrypt, verify (`OSWT` AEAD + manifest SHA-256 + SQLite `PRAGMA integrity_check`), and
/// atomically restore a workspace bundle, rolling back cleanly on any error.
#[utoipa::path(
    post,
    path = "/api/workspace/restore",
    tag = "workspace",
    security(("bearer" = [])),
    params(
        ("x-workspace-transfer-key" = String, Header, description = "Base64url 32-byte AEAD transfer key"),
        ("x-workspace-restore-machine-key" = Option<bool>, Header, description = "Replace machine.key if present in bundle"),
    ),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 200, description = "Workspace restored atomically", body = WorkspaceRestoreResponse),
        (status = 400, description = "Missing/malformed key header, AEAD failure, or corrupt archive", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn restore(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<WorkspaceRestoreResponse>, ApiError> {
    let SignedIn(device_id) = super::acting(device)?;
    let raw_key = headers
        .get(TRANSFER_KEY_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| {
            ApiError::WorkspaceTransfer(WorkspaceTransferError::BadRequest(format!(
                "missing required {TRANSFER_KEY_HEADER} header"
            )))
        })?;
    let key = decode_token_b64(raw_key).map_err(WorkspaceTransferError::from)?;
    let restore_machine_key = headers
        .get(RESTORE_MACHINE_KEY_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"));
    let response = app
        .workspace_transfer()
        .restore_from_stream(*key, restore_machine_key, body)
        .await?;
    app.notify_onboarding_changed().await;
    tracing::info!(
        device = device_id.get(),
        machine_key_restored = response.machine_key_restored,
        entries = response.manifest.entries.len(),
        "restored workspace archive atomically"
    );
    Ok(Json(response))
}

/// Sign or commit a primary-role identity handover using single-use tokens tied to a transfer
/// ticket.
#[utoipa::path(
    post,
    path = "/api/workspace/handover",
    tag = "workspace",
    request_body = WorkspaceHandoverRequest,
    responses(
        (status = 200, description = "Handover signed or source demoted", body = WorkspaceHandoverResponse),
        (status = 400, description = "Malformed token, missing identity key, or identical key", body = ErrorBody),
        (status = 401, description = "Invalid or expired handover token", body = ErrorBody),
        (status = 409, description = "Token already redeemed or server already demoted", body = ErrorBody),
    )
)]
pub(super) async fn handover(
    State(app): State<AppState>,
    request: Result<Valid<WorkspaceHandoverRequest>, Invalid>,
) -> Result<Json<WorkspaceHandoverResponse>, ApiError> {
    let Valid(request) = request.map_err(ApiError::Invalid)?;
    let response = app.workspace_transfer().handle_handover(request).await?;
    app.notify_onboarding_changed().await;
    Ok(Json(response))
}

/// Start an asynchronous sealed workspace pull, verification, atomic restore, and optional
/// primary-role promotion job.
#[utoipa::path(
    post,
    path = "/api/workspace/migrations",
    tag = "workspace",
    security(("bearer" = [])),
    request_body = StartMigrationRequest,
    responses(
        (status = 202, description = "Migration job started", body = WorkspaceMigrationJob),
        (status = 400, description = "Invalid transfer code, sourceUrl, or relay configuration", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn start_migration(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    request: Result<Valid<StartMigrationRequest>, Invalid>,
) -> Result<(StatusCode, Json<WorkspaceMigrationJob>), ApiError> {
    let SignedIn(device_id) = super::acting(device)?;
    let Valid(request) = request.map_err(ApiError::Invalid)?;
    let snapshot = app.workspace_transfer().start_migration(request).await?;
    tracing::info!(
        device = device_id.get(),
        job_id = %snapshot.id,
        promote = snapshot.promote_primary,
        "started workspace migration job"
    );
    Ok((StatusCode::ACCEPTED, Json(snapshot)))
}

/// Fetch the current snapshot of a workspace migration job.
#[utoipa::path(
    get,
    path = "/api/workspace/migrations/{id}",
    tag = "workspace",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Migration job identifier")),
    responses(
        (status = 200, description = "Current migration job snapshot", body = WorkspaceMigrationJob),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Migration job not found", body = ErrorBody),
    )
)]
pub(super) async fn get_migration(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<WorkspaceMigrationJob>, ApiError> {
    let _device = super::acting(device)?;
    let job =
        app.workspace_transfer()
            .get_migration(&id)
            .await
            .ok_or(ApiError::WorkspaceTransfer(
                WorkspaceTransferError::NotFound,
            ))?;
    Ok(Json(job))
}

/// Stream structured migration progress events (`preparing` -> `completed` | `failed` |
/// `rolled_back`) over Server-Sent Events (`event: migration`).
#[utoipa::path(
    get,
    path = "/api/workspace/migrations/{id}/events",
    tag = "workspace",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Migration job identifier")),
    responses(
        (
            status = 200,
            description = "SSE stream of structured migration progress events",
            content_type = "text/event-stream",
            body = WorkspaceMigrationEvent
        ),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Migration job not found", body = ErrorBody),
    )
)]
pub(super) async fn migration_events(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let _device = super::acting(device)?;
    let (history, rx) = app
        .workspace_transfer()
        .subscribe_migration(&id)
        .await
        .ok_or(ApiError::WorkspaceTransfer(
            WorkspaceTransferError::NotFound,
        ))?;

    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    Ok((
        [NO_BUFFERING],
        Sse::new(migration_event_stream(history, rx)).keep_alive(keep_alive),
    ))
}

fn migration_event_stream(
    history: Vec<WorkspaceMigrationEvent>,
    rx: tokio::sync::broadcast::Receiver<WorkspaceMigrationEvent>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    struct StreamState {
        pending: std::collections::VecDeque<WorkspaceMigrationEvent>,
        last_seq: u64,
        done: bool,
        rx: tokio::sync::broadcast::Receiver<WorkspaceMigrationEvent>,
    }

    let state = StreamState {
        pending: history.into(),
        last_seq: 0,
        done: false,
        rx,
    };

    futures_util::stream::unfold(state, |mut state| async move {
        if state.done {
            return None;
        }
        if let Some(ev) = state.pending.pop_front() {
            state.last_seq = state.last_seq.max(ev.seq);
            if ev.phase.is_terminal() {
                state.done = true;
            }
            return Some((Ok(to_sse_event(&ev)), state));
        }
        loop {
            match state.rx.recv().await {
                Ok(ev) => {
                    if ev.seq <= state.last_seq {
                        continue;
                    }
                    state.last_seq = ev.seq;
                    if ev.phase.is_terminal() {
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

fn to_sse_event(ev: &WorkspaceMigrationEvent) -> Event {
    let json = serde_json::to_string(ev).unwrap_or_else(|_| "{}".to_owned());
    Event::default()
        .id(ev.seq.to_string())
        .event(WORKSPACE_MIGRATION_EVENT)
        .data(json)
}
