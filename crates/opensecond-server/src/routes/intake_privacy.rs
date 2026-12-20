//! `GET`/`PUT /api/privacy/intake`: which inbound chats and sources stay on this machine, the
//! rooms cleared as local-only destinations, and explicit room overrides. Both need a signed-in
//! device: the policy names chats, which can be phone numbers or addresses.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::intake_privacy::{IntakePrivacyUpdate, IntakePrivacyView};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn};
use crate::services::intake_privacy::IntakePrivacyError;

/// The intake privacy policy: local-only chats, sources and rooms, and room overrides.
#[utoipa::path(
    get,
    path = "/api/privacy/intake",
    tag = "settings",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The intake privacy policy", body = IntakePrivacyView),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn get(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    match app.intake_privacy().view().await {
        Ok(view) => Json(view).into_response(),
        Err(error) => server_fault(&error),
    }
}

/// Replaces each list or map the body gives. The next inbound chat is routed under the new
/// policy: a chat or source made local-only never reaches Main or a cloud room again.
#[utoipa::path(
    put,
    path = "/api/privacy/intake",
    tag = "settings",
    security(("bearer" = [])),
    request_body = IntakePrivacyUpdate,
    responses(
        (status = 200, description = "The policy, changed", body = IntakePrivacyView),
        (status = 400, description = "A blank, overlong or repeated key, too many entries, an unknown field, or a room that isn't there, is archived, or is Main as a local-only room", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn put(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let JsonBody(value) = match body {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let Ok(update) = serde_json::from_value::<IntakePrivacyUpdate>(value) else {
        return refused(
            "The body must be { localOnlyChats?, localOnlySources?, localOnlyRooms?, \
             chatRoomOverrides?, sourceRoomOverrides? }",
        );
    };
    match app.intake_privacy().set(&update).await {
        Ok(view) => Json(view).into_response(),
        Err(IntakePrivacyError::Invalid(why)) => refused(&why),
        Err(IntakePrivacyError::Db(error)) => server_fault(&error),
    }
}

fn refused(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(ErrorBody::new(message))).into_response()
}

fn server_fault(error: &opensecond_db::DbError) -> Response {
    tracing::error!(%error, "the intake privacy policy could not be read or saved");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}
