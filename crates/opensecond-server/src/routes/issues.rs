//! HTTP routes for the Space `# issues` tracker:
//! - `GET /api/issues/board`
//! - `POST /api/issues/channel`
//! - `POST /api/issues/check-duplicate`
//! - `POST /api/issues/track`
//! - `POST /api/issues/resolve-duplicate`

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::issues::{
    CheckDuplicateRequest, CheckDuplicateResponse, EnsureIssuesChannelRequest,
    EnsureIssuesChannelResponse, ResolveDuplicateRequest, TrackIssueReply, TrackIssueRequest,
};
use opensecond_api::work_items::{IssuesBoardQuery, IssuesBoardResponse};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn, Valid, Viewer};
use crate::services::canonical_threads::CALLER_SCOPE_HEADER;
use crate::services::issues::IssuesError;
use crate::services::work_items::WorkItemServiceError;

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

fn respond_board_error(error: WorkItemServiceError) -> Response {
    match error {
        WorkItemServiceError::NotFound(msg) => {
            (StatusCode::NOT_FOUND, Json(ErrorBody::new(msg))).into_response()
        }
        WorkItemServiceError::Forbidden { message, code } => (
            StatusCode::FORBIDDEN,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        WorkItemServiceError::Invalid(msg) => {
            (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))).into_response()
        }
        WorkItemServiceError::Conflict { message, code } => (
            StatusCode::CONFLICT,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        WorkItemServiceError::Database(db) => {
            tracing::error!(error = %db, "issues board route failed");
            ApiError::Internal.into_response()
        }
    }
}

fn parse_caller_scope(
    headers: &HeaderMap,
) -> Result<Option<opensecond_core::RoomId>, Box<Response>> {
    let Some(raw) = headers.get(CALLER_SCOPE_HEADER) else {
        return Ok(None);
    };
    let text = raw.to_str().map_err(|_| {
        Box::new(
            (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody::new("invalid scope header")),
            )
                .into_response(),
        )
    })?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed = trimmed
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            Box::new(
                (
                    StatusCode::BAD_REQUEST,
                    Json(ErrorBody::new("invalid scope header")),
                )
                    .into_response(),
            )
        })?;
    Ok(Some(opensecond_core::RoomId::new(parsed)))
}

/// Returns the Space issues board grouped by canonical lifecycle stage (`to do`, `working`,
/// `in review`, `done`, plus optional `backlog`), excluding subtasks, findings, personal todos,
/// and session tasks.
#[utoipa::path(
    get,
    path = "/api/issues/board",
    tag = "tasks",
    security(("bearer" = [])),
    params(IssuesBoardQuery),
    responses(
        (status = 200, description = "Grouped issues board projection", body = IssuesBoardResponse),
        (status = 400, description = "Invalid query parameter or scope header", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 403, description = "Cross-Space access denied or execution token refused", body = ErrorBody),
    )
)]
pub(super) async fn board(
    State(app): State<AppState>,
    viewer: Result<Viewer, ApiError>,
    headers: HeaderMap,
    query: Result<Query<IssuesBoardQuery>, QueryRejection>,
) -> Response {
    let caller = match super::work_items::resolve_board_caller(&app, &headers, viewer).await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Query(query)) = query else {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("invalid query parameters")),
        )
            .into_response();
    };
    match app.work_items().board(&query, &caller, caller_scope).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_board_error(error),
    }
}
