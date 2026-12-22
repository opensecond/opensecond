//! `GET /api/messages/{id}/trace`: an answer's whole tool trace (`MessageTrace`).

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::trace::MessageTrace;
use opensecond_core::MessageId;

use crate::app::AppState;
use crate::extract::Viewer;

use super::fault;

/// An answer's full step-by-step trace: files touched, diffs rendered, and command outputs.
#[utoipa::path(
    get,
    path = "/api/messages/{id}/trace",
    tag = "state",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The answer's message id")),
    responses(
        (status = 200, description = "The answer's tool trace", body = MessageTrace),
        (status = 400, description = "Invalid message id", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
        (status = 404, description = "No trace for that message", body = ErrorBody),
    )
)]
pub(super) async fn trace(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Ok(Path(id)) = path else {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("Message id must be a positive number")),
        )
            .into_response();
    };
    if id <= 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("Message id must be a positive number")),
        )
            .into_response();
    }
    let message = MessageId::new(id);
    match crate::services::traces::get(app.message_traces(), app.messages(), message).await {
        Ok(Some((_, trace))) => Json(trace).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(ErrorBody::new("No trace for that message")),
        )
            .into_response(),
        Err(error) => fault(error).into_response(),
    }
}
