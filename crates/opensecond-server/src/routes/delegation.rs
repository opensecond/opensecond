//! HTTP routes for the formal 8-state Thread delegation engine (`/api/threads/{id}/delegate`,
//! `/api/threads/{id}/delegations`, `/api/threads/{id}/delegation/cancel`).

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::delegation::{
    CancelDelegationRequest, CancelDelegationResponse, DelegateThreadRequest,
    DelegateThreadResponse, DelegationGroupListResponse,
};
use opensecond_api::error::ErrorBody;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn, Valid};
use crate::services::delegation::{DelegateCaller, DelegationServiceError};

fn respond_error(error: &DelegationServiceError) -> Response {
    let status =
        StatusCode::from_u16(error.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        tracing::error!(%error, "delegation route failed");
        return (
            status,
            Json(ErrorBody::new("Something went wrong on the server.")),
        )
            .into_response();
    }
    (
        status,
        Json(ErrorBody::with_code(error.to_string(), error.code())),
    )
        .into_response()
}

/// Fans out delegated child Threads under a bounded parent Thread (human-owner HTTP call,
/// permitting `allowReentry: true`).
#[utoipa::path(
    post,
    path = "/api/threads/{id}/delegate",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical parent thread id, handle, or legacy task ref")),
    request_body = DelegateThreadRequest,
    responses(
        (status = 200, description = "Delegated child Threads created atomically", body = DelegateThreadResponse),
        (status = 400, description = "Invalid thread ref, empty batch, or invalid dependsOn index", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Target agent disabled, principal boundary denied, or roster containment denied", body = ErrorBody),
        (status = 404, description = "Parent thread or target agent not found", body = ErrorBody),
        (status = 409, description = "Delegation cycle or illegal parent transition", body = ErrorBody),
        (status = 422, description = "Fan-out, depth, direct-children, subtree, or budget limit exceeded", body = ErrorBody),
    )
)]
pub(super) async fn delegate(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id_ref)) = path else {
        return respond_error(&DelegationServiceError::InvalidRef(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<DelegateThreadRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(
        app.delegation()
            .delegate(&id_ref, req, DelegateCaller::HumanHttp),
    )
    .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(&error),
    }
}

/// Lists all delegation groups created under a bounded parent Thread.
#[utoipa::path(
    get,
    path = "/api/threads/{id}/delegations",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical parent thread id, handle, or legacy task ref")),
    responses(
        (status = 200, description = "Delegation groups for this thread", body = DelegationGroupListResponse),
        (status = 400, description = "Invalid thread id", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id_ref)) = path else {
        return respond_error(&DelegationServiceError::InvalidRef(
            "invalid thread id".to_owned(),
        ));
    };
    match Box::pin(app.delegation().list_groups(&id_ref)).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(&error),
    }
}

/// Cancels delegated work (`single` or reverse-topological `cascade`), bumping fences,
/// withdrawing open approvals on old fences, refunding holds, and invoking `LeaseRevoker`s.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/delegation/cancel",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical target thread id, handle, or legacy task ref")),
    request_body = CancelDelegationRequest,
    responses(
        (status = 200, description = "Delegated work canceled atomically", body = CancelDelegationResponse),
        (status = 400, description = "Invalid thread id or request payload", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Thread not found", body = ErrorBody),
    )
)]
pub(super) async fn cancel(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id_ref)) = path else {
        return respond_error(&DelegationServiceError::InvalidRef(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<CancelDelegationRequest>::check(value))
    {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match Box::pin(app.delegation().cancel(&id_ref, req)).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(&error),
    }
}
