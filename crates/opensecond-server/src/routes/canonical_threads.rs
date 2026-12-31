//! Canonical unified Thread HTTP routes (`/api/threads/*`).
//!
//! Legacy `/api/tasks/*`, `/api/runner/sessions/*`, `/api/messages/{id}/branch`, and
//! `/api/rooms/{id}/steer` endpoints remain active as compatibility adapters.

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use opensecond_api::canonical_threads::{
    AssignThreadRequest, AssignThreadResponse, CreateThreadRequest, MoveThreadDeviceRequest,
    MoveThreadDeviceResponse, SendNowThreadReply, SendNowThreadRequest, SendThreadMessageReply,
    SendThreadMessageRequest, ThreadDetail, ThreadListQuery, ThreadListResponse,
    UpdateThreadRequest, UpdateThreadWorkRequest,
};
use opensecond_api::error::ErrorBody;
use opensecond_core::RoomId;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn, Valid, Viewer};
use crate::services::canonical_threads::{CALLER_SCOPE_HEADER, CanonicalThreadError};

fn parse_caller_scope(headers: &HeaderMap) -> Result<Option<RoomId>, CanonicalThreadError> {
    let Some(raw) = headers.get(CALLER_SCOPE_HEADER) else {
        return Ok(None);
    };
    let text = raw
        .to_str()
        .map_err(|_| CanonicalThreadError::Refused("invalid scope header".to_owned()))?
        .trim();
    if text.is_empty() {
        return Ok(None);
    }
    let parsed = text
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| CanonicalThreadError::Refused("invalid scope header".to_owned()))?;
    Ok(Some(RoomId::new(parsed)))
}

fn respond_error(error: CanonicalThreadError) -> Response {
    match error {
        CanonicalThreadError::NotFound => {
            (StatusCode::NOT_FOUND, Json(ErrorBody::new("not found"))).into_response()
        }
        CanonicalThreadError::Forbidden(msg) => {
            (StatusCode::FORBIDDEN, Json(ErrorBody::new(msg))).into_response()
        }
        CanonicalThreadError::Refused(msg) => {
            (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))).into_response()
        }
        CanonicalThreadError::Conflict { message, code } => (
            StatusCode::CONFLICT,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        CanonicalThreadError::Database(db) => {
            tracing::error!(error = %db, "canonical thread route failed");
            ApiError::Internal.into_response()
        }
    }
}

/// Lists unified Threads with optional Space, Channel, status, activity, archive, and search facets.
#[utoipa::path(
    get,
    path = "/api/threads",
    tag = "threads",
    security(("bearer" = [])),
    params(ThreadListQuery),
    responses(
        (status = 200, description = "Matching threads in canonical order", body = ThreadListResponse),
        (status = 400, description = "Invalid filter or scope header", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 403, description = "Space or channel isolation denied access", body = ErrorBody),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    _viewer: Viewer,
    headers: HeaderMap,
    query: Result<Query<ThreadListQuery>, QueryRejection>,
) -> Response {
    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let Ok(Query(query)) = query else {
        return respond_error(CanonicalThreadError::Refused(
            "invalid query parameters".to_owned(),
        ));
    };
    match app.canonical_threads().list(&query, caller).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Opens a unified Thread anchored to a Channel/Space, with optional Work facet and dispatch.
#[utoipa::path(
    post,
    path = "/api/threads",
    tag = "threads",
    security(("bearer" = [])),
    request_body = CreateThreadRequest,
    responses(
        (status = 200, description = "The newly created unified Thread", body = ThreadDetail),
        (status = 400, description = "Invalid request body or rule refusal", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Space, channel, or agent isolation denied creation", body = ErrorBody),
        (status = 404, description = "Referenced channel, parent thread, or anchor message not found", body = ErrorBody),
    )
)]
pub(super) async fn create(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<CreateThreadRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(app.canonical_threads().create(req, caller)).await {
        Ok(detail) => Json(detail).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Reads one unified Thread detail (`<roomId>`, `thread-<id>`, `task:<id>`, `T-<id>`, or linked session).
#[utoipa::path(
    get,
    path = "/api/threads/{id}",
    tag = "threads",
    security(("bearer" = [])),
    params(
        ("id" = String, Path, description = "Canonical thread id, handle, or legacy task/session ref"),
        ("if-none-match" = Option<String>, Header, description = "The ETag of the thread detail the client holds"),
    ),
    responses(
        (
            status = 200,
            description = "Unified thread detail",
            body = ThreadDetail,
            headers(("etag" = String, description = "The thread detail's fingerprint (a weak tag)"))
        ),
        (
            status = 304,
            description = "Unchanged since the ETag sent",
            headers(("etag" = String, description = "The thread detail's fingerprint (a weak tag)"))
        ),
        (status = 400, description = "Invalid thread reference or ongoing channel id", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 403, description = "Access denied by scope containment", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
    )
)]
pub(super) async fn detail(
    State(app): State<AppState>,
    _viewer: Viewer,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    const CACHE_CONTROL: &str = "private, no-cache";

    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(CanonicalThreadError::Refused(
            "invalid thread id".to_owned(),
        ));
    };
    let detail = match Box::pin(app.canonical_threads().detail(&id_ref, caller)).await {
        Ok(detail) => detail,
        Err(error) => return respond_error(error),
    };
    let body = match serde_json::to_vec(&detail) {
        Ok(bytes) => axum::body::Bytes::from(bytes),
        Err(error) => return ApiError::Encode(error).into_response(),
    };
    let etag = opensecond_core::ETag::of(&body);
    let Ok(tag_header) = axum::http::HeaderValue::from_str(etag.as_str()) else {
        return ApiError::Internal.into_response();
    };
    if headers
        .get(opensecond_api::headers::IF_NONE_MATCH)
        .and_then(|held| held.to_str().ok())
        .is_some_and(|held| etag.matches_if_none_match(held))
    {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(axum::http::header::CACHE_CONTROL, CACHE_CONTROL)
            .header(axum::http::header::ETAG, tag_header)
            .body(axum::body::Body::empty())
            .unwrap_or_else(|_| ApiError::Internal.into_response());
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .header(axum::http::header::CACHE_CONTROL, CACHE_CONTROL)
        .header(axum::http::header::ETAG, tag_header)
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| ApiError::Internal.into_response())
}

/// Updates a unified Thread's title, canonical status, pin, parked date, brief, or execution state.
#[utoipa::path(
    patch,
    path = "/api/threads/{id}",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task/session ref")),
    request_body = UpdateThreadRequest,
    responses(
        (status = 200, description = "Updated unified thread detail", body = ThreadDetail),
        (status = 400, description = "Invalid thread id or patch body", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Access denied by scope containment", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
        (status = 409, description = "Unmet required checks or shipped item cannot revert", body = ErrorBody),
    )
)]
pub(super) async fn update(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(CanonicalThreadError::Refused(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<UpdateThreadRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(app.canonical_threads().update(&id_ref, req, caller)).await {
        Ok(detail) => Json(detail).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Sends a message or steering instruction to a unified Thread, auto-routing on the server side.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/messages",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task/session ref")),
    request_body = SendThreadMessageRequest,
    responses(
        (status = 200, description = "Message dispatched to room turn, worker, or runner session", body = SendThreadMessageReply),
        (status = 400, description = "Invalid thread id or empty message without files", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Access denied by scope containment", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
    )
)]
pub(super) async fn send_message(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(CanonicalThreadError::Refused(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<SendThreadMessageRequest>::check(value))
    {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(app.canonical_threads().send_message(&id_ref, req, caller)).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Sends a reply to a unified Thread (`POST /api/threads/{id}/reply`), sharing identical
/// idempotent `clientId` deduplication and server-side routing with `/api/threads/{id}/messages`.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/reply",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task/session ref")),
    request_body = SendThreadMessageRequest,
    responses(
        (status = 200, description = "Reply dispatched to room turn, worker, or runner session", body = SendThreadMessageReply),
        (status = 400, description = "Invalid thread id or empty message without files", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Access denied by scope containment", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
    )
)]
pub(super) async fn reply(
    state: State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    send_message(state, device, headers, path, body).await
}

/// Interrupts the current turn without dropping queued messages and delivers waiting messages
/// immediately in oldest-first order (`POST /api/threads/{id}/send-now`).
#[utoipa::path(
    post,
    path = "/api/threads/{id}/send-now",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task/session ref")),
    request_body = SendNowThreadRequest,
    responses(
        (status = 200, description = "Waiting messages triggered for immediate delivery (or no-op if already read)", body = SendNowThreadReply),
        (status = 400, description = "Invalid thread id or request body", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Access denied by scope containment", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
    )
)]
pub(super) async fn send_now(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(CanonicalThreadError::Refused(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<SendNowThreadRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(app.canonical_threads().send_now(&id_ref, req, caller)).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Updates a unified Thread's attached Work facet (priority, deadline, goal, status, size, parkedUntil).
#[utoipa::path(
    patch,
    path = "/api/threads/{id}/work",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task/session ref")),
    request_body = UpdateThreadWorkRequest,
    responses(
        (status = 200, description = "Updated unified thread detail with updated work facet", body = ThreadDetail),
        (status = 400, description = "Invalid work facet patch or thread has no work facet", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Access denied by scope containment", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
        (status = 409, description = "Unmet required checks or shipped item cannot revert", body = ErrorBody),
    )
)]
pub(super) async fn update_work(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(CanonicalThreadError::Refused(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<UpdateThreadWorkRequest>::check(value))
    {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(app.canonical_threads().update_work(&id_ref, req, caller)).await {
        Ok(detail) => Json(detail).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Reassigns a bounded Thread's DRI (`human` or `agent`), atomically bumping `fence_token`,
/// withdrawing stale open approvals, revoking superseded tokens, and checking delegation cycles.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/assign",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task/session ref")),
    request_body = AssignThreadRequest,
    responses(
        (status = 200, description = "Reassigned thread with incremented fence token", body = AssignThreadResponse),
        (status = 400, description = "Invalid assignee or non-bounded room", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Target agent disabled or Space/principal containment denied", body = ErrorBody),
        (status = 404, description = "Thread or target agent not found", body = ErrorBody),
        (status = 409, description = "Assignment would create a delegation cycle (`delegation_cycle`)", body = ErrorBody),
    )
)]
pub(super) async fn assign(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(CanonicalThreadError::Refused(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<AssignThreadRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(app.canonical_threads().assign(&id_ref, req, caller)).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Moves a bounded Thread's execution target to another device (`"server"` or a paired runner
/// machine), quiescing any active turn and persisting a durable handover note.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/move-device",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task/session ref")),
    request_body = MoveThreadDeviceRequest,
    responses(
        (status = 200, description = "Thread moved with durable handover pending", body = MoveThreadDeviceResponse),
        (status = 400, description = "Invalid device, folder, or non-pinnable thread", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Access denied by scope or compute grant containment", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
    )
)]
pub(super) async fn move_thread_device(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let caller = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(error) => return respond_error(error),
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(CanonicalThreadError::Refused(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<MoveThreadDeviceRequest>::check(value))
    {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(app.canonical_threads().move_device(&id_ref, req, caller)).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}
