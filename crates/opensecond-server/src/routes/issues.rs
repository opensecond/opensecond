//! HTTP routes for the Space `# issues` tracker:
//! - `POST /api/issues/channel`
//! - `POST /api/issues/check-duplicate`
//! - `POST /api/issues/track`
//! - `POST /api/issues/resolve-duplicate`

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::issues::{
    CheckDuplicateRequest, CheckDuplicateResponse, EnsureIssuesChannelRequest,
    EnsureIssuesChannelResponse, ResolveDuplicateRequest, TrackIssueReply, TrackIssueRequest,
};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn, Valid};
use crate::services::issues::IssuesError;

fn respond_error(error: IssuesError) -> Response {
    match error {
        IssuesError::NotFound => {
            (StatusCode::NOT_FOUND, Json(ErrorBody::new("not found"))).into_response()
        }
        IssuesError::Refused(msg) => {
            (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))).into_response()
        }
        IssuesError::Database(db) => {
            tracing::error!(error = %db, "issues route failed");
            ApiError::Internal.into_response()
        }
    }
}

/// Ensures the requested Space has an active `# issues` channel (idempotent).
#[utoipa::path(
    post,
    path = "/api/issues/channel",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = EnsureIssuesChannelRequest,
    responses(
        (status = 200, description = "The Space's # issues channel", body = EnsureIssuesChannelResponse),
        (status = 400, description = "Invalid Space id or malformed body", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn ensure_channel(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let req = match body {
        Ok(JsonBody(value)) => match Valid::<EnsureIssuesChannelRequest>::check(value) {
            Ok(Valid(req)) => req,
            Err(error) => return error.into_response(),
        },
        Err(_) => EnsureIssuesChannelRequest::default(),
    };
    match app.issues().ensure_channel(req.space_id).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Checks whether candidate text resembles an existing open issue.
#[utoipa::path(
    post,
    path = "/api/issues/check-duplicate",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = CheckDuplicateRequest,
    responses(
        (status = 200, description = "Ranked likely duplicate open issues", body = CheckDuplicateResponse),
        (status = 400, description = "Blank text or malformed body", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn check_duplicate(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let JsonBody(value) = match body {
        Ok(v) => v,
        Err(error) => return ApiError::from(error).into_response(),
    };
    let Valid(req) = match Valid::<CheckDuplicateRequest>::check(value) {
        Ok(v) => v,
        Err(error) => return error.into_response(),
    };
    match app.issues().check_duplicate(req).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Tracks a message or text report as an issue (or merges it into an existing open issue).
#[utoipa::path(
    post,
    path = "/api/issues/track",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = TrackIssueRequest,
    responses(
        (status = 200, description = "Tracked, merged, or paused on duplicate match", body = TrackIssueReply),
        (status = 400, description = "Missing text/messageId or malformed body", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Referenced message or merge task not found", body = ErrorBody),
    )
)]
pub(super) async fn track(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let JsonBody(value) = match body {
        Ok(v) => v,
        Err(error) => return ApiError::from(error).into_response(),
    };
    let Valid(req) = match Valid::<TrackIssueRequest>::check(value) {
        Ok(v) => v,
        Err(error) => return error.into_response(),
    };
    match app.issues().track(req).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Resolves an inline duplicate-check prompt (`merge` or `create_new`).
#[utoipa::path(
    post,
    path = "/api/issues/resolve-duplicate",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = ResolveDuplicateRequest,
    responses(
        (status = 200, description = "Settled duplicate resolution", body = TrackIssueReply),
        (status = 400, description = "Malformed body or corrupt block", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Duplicate prompt message not found", body = ErrorBody),
    )
)]
pub(super) async fn resolve_duplicate(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let JsonBody(value) = match body {
        Ok(v) => v,
        Err(error) => return ApiError::from(error).into_response(),
    };
    let Valid(req) = match Valid::<ResolveDuplicateRequest>::check(value) {
        Ok(v) => v,
        Err(error) => return error.into_response(),
    };
    match app.issues().resolve_duplicate(req).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}
