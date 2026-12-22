//! `GET /api/rooms/{id}/target` and `POST /api/rooms/{id}/target`: reading and changing a room's
//! execution target (server machine or runner hut).

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::room_target::{RoomTargetChange, RoomTargetPage};
use opensecond_core::RoomId;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{JsonBody, SignedIn, Viewer};
use crate::services::room_target::RoomTargetError;

use super::fault;

/// Returns a room's target preference, what it resolves to right now, available runner huts,
/// and any models unavailable on the chosen target.
#[utoipa::path(
    get,
    path = "/api/rooms/{id}/target",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 200, description = "The room's execution target page", body = RoomTargetPage),
        (status = 400, description = "Invalid room id", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn target(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Some(room) = parse_room(path) else {
        return bad_request("Room id must be a positive number");
    };
    match app.room_targets().page(room).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(error),
    }
}

/// Changes a room's execution target (`"auto"` or `{ machine, cwd, worktree? }`) or asks for
/// messages waiting on an offline hut to be answered once from the server (`{ "serverOnce": true }`).
#[utoipa::path(
    post,
    path = "/api/rooms/{id}/target",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    request_body = RoomTargetChange,
    responses(
        (status = 200, description = "Updated execution target page", body = RoomTargetPage),
        (
            status = 400,
            description = "Invalid room id, un-pinnable room, unknown hut, blank folder, or malformed body",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: changing a room target requires a session in either auth mode",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn set_target(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<JsonBody, crate::extract::Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = parse_room(path) else {
        return bad_request("Room id must be a positive number");
    };
    let JsonBody(value) = match body {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let Ok(change) = serde_json::from_value::<RoomTargetChange>(value) else {
        return bad_request("The body must be { target } or { serverOnce: true }");
    };
    match app.room_targets().change(room, change).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(error),
    }
}

fn parse_room(path: Result<Path<i64>, PathRejection>) -> Option<RoomId> {
    let Path(id) = path.ok()?;
    (id > 0).then(|| RoomId::new(id))
}

fn bad_request(message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ErrorBody {
            ok: Some(false),
            ..ErrorBody::new(message)
        }),
    )
        .into_response()
}

fn failure(error: RoomTargetError) -> Response {
    match error {
        RoomTargetError::Refused(why) => bad_request(&why),
        RoomTargetError::NotFound => {
            (StatusCode::NOT_FOUND, Json(ErrorBody::new("No such room"))).into_response()
        }
        RoomTargetError::Database(cause) => fault(cause).into_response(),
    }
}
