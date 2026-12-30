//! Sealed workspace export, atomic restore, primary handover, and SSE migration progress
//! routes (`/api/workspace/*`).

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::rejection::BytesRejection;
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
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::SignedIn;
use crate::services::workspace_transfer::{WorkspaceTransferError, WorkspaceTransferService};

const NO_BUFFERING: (&str, &str) = ("x-accel-buffering", "no");
const PING_INTERVAL_SECS: u64 = 15;

fn refusal(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorBody::new(error))).into_response()
}

fn internal_error() -> Response {
    refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong on the server.",
    )
}

fn service_or_500(app: &AppState) -> Result<&WorkspaceTransferService, Box<Response>> {
    app.workspace_transfer().ok_or_else(|| {
        tracing::error!("workspace transfer route called before service initialization");
        Box::new(internal_error())
    })
}

fn fail(err: &WorkspaceTransferError) -> Response {
    if let WorkspaceTransferError::Internal(why) = err {
        tracing::error!(error = %why, "workspace transfer request failed");
        return internal_error();
    }
    let status = match err {
        WorkspaceTransferError::InvalidTicket
        | WorkspaceTransferError::ExpiredTicket
        | WorkspaceTransferError::Unauthorized => StatusCode::UNAUTHORIZED,
        WorkspaceTransferError::BadRequest(_) | WorkspaceTransferError::CorruptArchive(_) => {
            StatusCode::BAD_REQUEST
        }
        WorkspaceTransferError::TicketAlreadyUsed | WorkspaceTransferError::PrimaryConflict(_) => {
            StatusCode::CONFLICT
        }
        WorkspaceTransferError::Upstream(_) => StatusCode::BAD_GATEWAY,
        WorkspaceTransferError::NotFound => StatusCode::NOT_FOUND,
        WorkspaceTransferError::Busy => StatusCode::SERVICE_UNAVAILABLE,
        WorkspaceTransferError::Internal(_) | _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    refusal(status, &err.to_string())
}

fn parse_valid_body<T>(raw: Result<Bytes, BytesRejection>) -> Result<T, Box<Response>>
where
    T: DeserializeOwned + garde::Validate<Context = ()>,
{
    let bytes = raw.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Box::new(refusal(
                StatusCode::PAYLOAD_TOO_LARGE,
                "The request is too large.",
            ))
        } else {
            Box::new(refusal(
                StatusCode::BAD_REQUEST,
                "The request body could not be read.",
            ))
        }
    })?;
    let value = if bytes.iter().all(u8::is_ascii_whitespace) {
        Value::Object(Map::new())
    } else {
        serde_json::from_slice(&bytes).map_err(|err| {
            Box::new(refusal(
                StatusCode::BAD_REQUEST,
                &format!("Not a request this route takes: {err}"),
            ))
        })?
    };
    let parsed: T = serde_json::from_value(value).map_err(|err| {
        Box::new(refusal(
            StatusCode::BAD_REQUEST,
            &format!("Not a request this route takes: {err}"),
        ))
    })?;
    if let Err(report) = parsed.validate() {
        let message = report
            .iter()
            .map(|(path, err)| format!("{path}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(Box::new(refusal(StatusCode::BAD_REQUEST, &message)));
    }
    Ok(parsed)
}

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
async fn transfer_code(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let service = match service_or_500(&app) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: TransferCodeRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.create_transfer_code(request).await {
        Ok(response) => {
            tracing::info!(
                fingerprint = %response.fingerprint,
                include_machine_key = response.include_machine_key,
                "minted workspace transfer code"
            );
            Json(response).into_response()
        }
        Err(err) => fail(&err),
    }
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
async fn export(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&app) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let is_signed_in = crate::routes::acting(device).is_ok();
    let request: WorkspaceExportRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    let (fingerprint, stream) = match service.start_export(request, is_signed_in).await {
        Ok(pair) => pair,
        Err(err) => return fail(&err),
    };
    let Ok(header_val) = HeaderValue::from_str(&fingerprint) else {
        return internal_error();
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, WORKSPACE_BUNDLE_CONTENT_TYPE)
        .header(header::CACHE_CONTROL, "no-store")
        .header(FINGERPRINT_HEADER, header_val)
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| internal_error())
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
async fn restore(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let service = match service_or_500(&app) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let Some(raw_key) = headers
        .get(TRANSFER_KEY_HEADER)
        .and_then(|value| value.to_str().ok())
    else {
        return fail(&WorkspaceTransferError::BadRequest(format!(
            "missing required {TRANSFER_KEY_HEADER} header"
        )));
    };
    let key = match decode_token_b64(raw_key) {
        Ok(k) => k,
        Err(err) => return fail(&WorkspaceTransferError::from(err)),
    };
    let restore_machine_key = headers
        .get(RESTORE_MACHINE_KEY_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"));
    match service
        .restore_from_stream(*key, restore_machine_key, body)
        .await
    {
        Ok(response) => {
            service.notify_workspace_changed().await;
            tracing::info!(
                machine_key_restored = response.machine_key_restored,
                entries = response.manifest.entries.len(),
                "restored workspace archive atomically"
            );
            Json(response).into_response()
        }
        Err(err) => fail(&err),
    }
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
async fn handover(State(app): State<AppState>, raw: Result<Bytes, BytesRejection>) -> Response {
    let service = match service_or_500(&app) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: WorkspaceHandoverRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.handle_handover(request).await {
        Ok(response) => {
            service.notify_workspace_changed().await;
            Json(response).into_response()
        }
        Err(err) => fail(&err),
    }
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
async fn start_migration(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let service = match service_or_500(&app) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: StartMigrationRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.start_migration(request).await {
        Ok(snapshot) => {
            tracing::info!(
                job_id = %snapshot.id,
                promote = snapshot.promote_primary,
                "started workspace migration job"
            );
            (StatusCode::ACCEPTED, Json(snapshot)).into_response()
        }
        Err(err) => fail(&err),
    }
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
async fn get_migration(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let service = match service_or_500(&app) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    match service.get_migration(&id).await {
        Some(job) => Json(job).into_response(),
        None => fail(&WorkspaceTransferError::NotFound),
    }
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
async fn migration_events(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let service = match service_or_500(&app) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let Some((history, rx)) = service.subscribe_migration(&id).await else {
        return fail(&WorkspaceTransferError::NotFound);
    };
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    (
        [NO_BUFFERING],
        Sse::new(migration_event_stream(history, rx)).keep_alive(keep_alive),
    )
        .into_response()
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

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(transfer_code))
        .routes(routes!(export))
        .routes(routes!(restore))
        .routes(routes!(handover))
        .routes(routes!(start_migration))
        .routes(routes!(get_migration))
        .routes(routes!(migration_events))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_all_seven_workspace_routes() {
        let doc = router().into_openapi();
        assert_eq!(doc.paths.paths.len(), 7);
        for path in [
            "/api/workspace/transfer-code",
            "/api/workspace/export",
            "/api/workspace/restore",
            "/api/workspace/handover",
            "/api/workspace/migrations",
            "/api/workspace/migrations/{id}",
            "/api/workspace/migrations/{id}/events",
        ] {
            assert!(doc.paths.paths.contains_key(path), "missing route {path}");
        }
    }
}
