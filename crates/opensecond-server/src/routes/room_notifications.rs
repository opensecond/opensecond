//! `GET /api/rooms/{id}/notifications` and `PATCH /api/rooms/{id}/notifications`: reading and
//! updating a room's notification preferences.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::room_notifications::{RoomNotificationPage, RoomNotificationPatch};
use opensecond_core::RoomId;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{JsonBody, SignedIn, Viewer};
use crate::services::room_notifications::RoomNotificationError;

use super::fault;

/// Returns a room's notification preferences, effective mode, and last update timestamp.
#[utoipa::path(
    get,
    path = "/api/rooms/{id}/notifications",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 200, description = "The room's notification preferences", body = RoomNotificationPage),
        (status = 400, description = "Invalid room id", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn get(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Some(room) = parse_room(path) else {
        return bad_request("Room id must be a positive number");
    };
    match app.room_notifications().get(room).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(error),
    }
}

/// Partially updates a room's notification preferences (delivery mode, temporary mute window,
/// priority, sound, preview policy, custom title, and room icon).
#[utoipa::path(
    patch,
    path = "/api/rooms/{id}/notifications",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    request_body = RoomNotificationPatch,
    responses(
        (status = 200, description = "Updated notification preferences", body = RoomNotificationPage),
        (
            status = 400,
            description = "Invalid room id, invalid field value, unsafe icon path, or malformed body",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: changing room notifications requires a session in either auth mode",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn patch(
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
    let Ok(change) = serde_json::from_value::<RoomNotificationPatch>(value) else {
        return bad_request("Malformed room notification preferences payload");
    };
    match app.room_notifications().patch(room, change).await {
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

fn failure(error: RoomNotificationError) -> Response {
    match error {
        RoomNotificationError::Invalid(why) => bad_request(&why.to_string()),
        RoomNotificationError::NotFound => (
            StatusCode::NOT_FOUND,
            Json(ErrorBody {
                ok: Some(false),
                ..ErrorBody::new("No such room")
            }),
        )
            .into_response(),
        RoomNotificationError::Database(error) => fault(error).into_response(),
    }
}
