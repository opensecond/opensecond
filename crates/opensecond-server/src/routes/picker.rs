//! `GET` and `PUT /api/rooms/{id}/picker`: the composer's model picker for a room (the enabled
//! provider instances with their models, options and access modes, the owner's favourites, and
//! what the room runs on now), and a change to the room's selection or the favourites. Both from
//! a signed-in device only, in either auth mode: the page names the owner's logins, and a change
//! decides what runs the room.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::providers::picker::{PickerChange, PickerPage};
use opensecond_core::RoomId;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::picker::PickerError;

use super::fault;

/// The room's picker: every enabled provider instance (the server's, then each runner's) with
/// its models, their options (effort, thinking level) and the access modes it can run with, the
/// owner's favourites, and the room's selection, already clamped to the owner's ceiling.
#[utoipa::path(
    get,
    path = "/api/rooms/{id}/picker",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 200, description = "The room's picker", body = PickerPage),
        (status = 400, description = "Not a room id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn page(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = parse_room(path) else {
        return refusal(StatusCode::BAD_REQUEST, "A room id is a positive number.");
    };
    match app.picker().page(room).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(error),
    }
}

/// Changes the room's selection (from its next message) or the owner's favourites (at most 32).
/// The selection is clamped before it is kept: an option value the model doesn't take becomes
/// its default, and the mode the highest allowed no higher than asked. Answers with the page.
#[utoipa::path(
    put,
    path = "/api/rooms/{id}/picker",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    request_body = PickerChange,
    responses(
        (status = 200, description = "The room's picker after the change", body = PickerPage),
        (
            status = 400,
            description = "Not a room id, an instance or model the room can't run on, an \
                unknown mode, or more than 32 favourites; nothing was changed",
            body = ErrorBody
        ),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn change(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<Valid<PickerChange>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = parse_room(path) else {
        return refusal(StatusCode::BAD_REQUEST, "A room id is a positive number.");
    };
    let change = match body {
        Ok(Valid(change)) => change,
        Err(error) => return error.into_response(),
    };
    match app.picker().change(room, &change).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(error),
    }
}

fn parse_room(path: Result<Path<i64>, PathRejection>) -> Option<RoomId> {
    let Path(id) = path.ok()?;
    (id > 0).then(|| RoomId::new(id))
}

/// `status` with `{ ok: false, error }`.
fn refusal(status: StatusCode, error: &str) -> Response {
    (
        status,
        Json(ErrorBody {
            ok: Some(false),
            ..ErrorBody::new(error)
        }),
    )
        .into_response()
}

fn failure(error: PickerError) -> Response {
    match error {
        PickerError::NoRoom => refusal(StatusCode::NOT_FOUND, "No such room."),
        PickerError::Invalid(why) => refusal(StatusCode::BAD_REQUEST, &why),
        PickerError::Database(error) => fault(error).into_response(),
    }
}
