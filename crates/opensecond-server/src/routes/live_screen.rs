//! Live-screen session, single-use token, and `Selkies` signaling routes (`/api/screen/sessions/*`).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use opensecond_api::live_screen::{
    CloseScreenSessionResponse, CreateScreenSessionRequest, CreateScreenSessionResponse,
    ScreenControlActionRequest, ScreenControlActionResponse, ScreenSessionSnapshot,
    ScreenSessionsPage, ScreenSignalRequest, ScreenSignalResponse,
};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};

/// List live-screen sessions after expiring stale viewer leases.
#[utoipa::path(
    get,
    path = "/api/screen/sessions",
    tag = "live-screen",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Tracked live-screen sessions", body = ScreenSessionsPage),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<ScreenSessionsPage>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.live_screen().list().await))
}

/// Open a live-screen session bound strictly to a loopback or Unix-socket display target and mint
/// a single-use `HMAC-SHA256` viewer token.
#[utoipa::path(
    post,
    path = "/api/screen/sessions",
    tag = "live-screen",
    security(("bearer" = [])),
    request_body = CreateScreenSessionRequest,
    responses(
        (status = 201, description = "Live-screen session created with single-use viewer token", body = CreateScreenSessionResponse),
        (status = 400, description = "Invalid identifier, endpoint bind, or token policy", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn create(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<CreateScreenSessionRequest>, Invalid>,
) -> Result<(StatusCode, Json<CreateScreenSessionResponse>), ApiError> {
    let _device = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    let response = app.live_screen().create_session(request).await?;
    Ok((StatusCode::CREATED, Json(response)))
}

/// Read one live-screen session snapshot.
#[utoipa::path(
    get,
    path = "/api/screen/sessions/{id}",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    responses(
        (status = 200, description = "Live-screen session snapshot", body = ScreenSessionSnapshot),
        (status = 400, description = "Malformed session identifier", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
    )
)]
pub(super) async fn get(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<ScreenSessionSnapshot>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.live_screen().get(&id).await?))
}

/// Redeem a single-use viewer token and exchange validated `Selkies` `WebRTC` signaling messages.
#[utoipa::path(
    post,
    path = "/api/screen/sessions/{id}/signal",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    request_body = ScreenSignalRequest,
    responses(
        (status = 200, description = "Signaling message accepted", body = ScreenSignalResponse),
        (status = 400, description = "Invalid signaling payload, forbidden mode action, or sequence regression", body = ErrorBody),
        (status = 401, description = "Missing sign-in or invalid/expired viewer token", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
        (status = 409, description = "Replayed viewer token, unattached viewer, or closed session", body = ErrorBody),
    )
)]
pub(super) async fn signal(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<ScreenSignalRequest>, Invalid>,
) -> Result<Json<ScreenSignalResponse>, ApiError> {
    let _device = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    Ok(Json(app.live_screen().signal(&id, request).await?))
}

/// Instantly grant the human owner input control, preempting any active agent controller.
#[utoipa::path(
    post,
    path = "/api/screen/sessions/{id}/takeover",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    request_body = ScreenControlActionRequest,
    responses(
        (status = 200, description = "Owner took input control", body = ScreenControlActionResponse),
        (status = 400, description = "Malformed request", body = ErrorBody),
        (status = 401, description = "Missing sign-in or invalid/expired viewer token", body = ErrorBody),
        (status = 403, description = "Caller is not the interactive human owner", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
        (status = 409, description = "Viewer not attached, replayed token, or closed session", body = ErrorBody),
    )
)]
pub(super) async fn takeover(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<ScreenControlActionRequest>, Invalid>,
) -> Result<Json<ScreenControlActionResponse>, ApiError> {
    let _device = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    Ok(Json(app.live_screen().takeover(&id, request).await?))
}

/// Release human-owner input control and restore the previously preempted controller if eligible.
#[utoipa::path(
    post,
    path = "/api/screen/sessions/{id}/handback",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    request_body = ScreenControlActionRequest,
    responses(
        (status = 200, description = "Owner handed input control back", body = ScreenControlActionResponse),
        (status = 400, description = "Malformed request", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Caller is not the human owner", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
        (status = 409, description = "Owner does not hold control or session closed", body = ErrorBody),
    )
)]
pub(super) async fn handback(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<ScreenControlActionRequest>, Invalid>,
) -> Result<Json<ScreenControlActionResponse>, ApiError> {
    let _device = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    Ok(Json(app.live_screen().handback(&id, request).await?))
}

/// Close a live-screen session, revoking input control and stopping the display sidecar.
#[utoipa::path(
    delete,
    path = "/api/screen/sessions/{id}",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    responses(
        (status = 200, description = "Live-screen session closed", body = CloseScreenSessionResponse),
        (status = 400, description = "Malformed session identifier", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
    )
)]
pub(super) async fn close(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<CloseScreenSessionResponse>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.live_screen().close(&id).await?))
}
