//! `GET /api/mac` and `POST /api/mac/lock`: the owner's Mac row and "Lock now".

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::mac::MacStatus;

use crate::HandsPluginState;

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

/// The Mac's row: whether its helper answers (within 5 s), and then whether the screen is
/// locked and how long the Mac has been idle.
#[utoipa::path(
    get,
    path = "/api/mac",
    tag = "mac",
    security(("bearer" = [])),
    responses(
        (
            status = 200,
            description = "The Mac's row; `{ online: false }` alone when its helper doesn't \
                answer or none is set up",
            body = MacStatus
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn mac(State(state): State<HandsPluginState>) -> Response {
    let Some(mac) = state.mac() else {
        tracing::error!("hands plugin route called before mac binding");
        return Json(MacStatus {
            online: false,
            locked: None,
            idle: None,
        })
        .into_response();
    };
    Json(mac.status().await).into_response()
}

/// Locks the Mac's screen now. Nothing unlocks it.
#[utoipa::path(
    post,
    path = "/api/mac/lock",
    tag = "mac",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Locked", body = OkReply),
        (
            status = 400,
            description = "Not locked: no Mac helper is set up, it doesn't answer (within \
                10 s), or it refused, as `error` says",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn lock(State(state): State<HandsPluginState>) -> Response {
    let Some(mac) = state.mac() else {
        tracing::error!("hands plugin route called before mac binding");
        return internal_error();
    };
    match mac.lock().await {
        Ok(()) => Json(OkReply::OK).into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(error.to_string())),
        )
            .into_response(),
    }
}
