//! `POST /api/messages/{id}/pull-back`: recalls a user message before any non-user reply
//! follows it in the room, cancelling any in-flight turn in that room.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::chat::ChatFile;
use opensecond_api::error::ErrorBody;
use opensecond_api::talk::PullBackMessageResponse;
use opensecond_core::MessageId;
use opensecond_core::message::Author;

use crate::app::AppState;
use crate::convert::{message_to_api, room_to_api};
use crate::error::ApiError;
use crate::extract::SignedIn;

fn parse_message_id(path: &Result<Path<i64>, PathRejection>) -> Option<MessageId> {
    let Ok(Path(raw_id)) = path else {
        return None;
    };
    (*raw_id > 0).then_some(MessageId::new(*raw_id))
}

fn conflict(message: &'static str) -> Response {
    (StatusCode::CONFLICT, Json(ErrorBody::new(message))).into_response()
}

/// Recalls one of the owner's messages before any assistant or event reply follows it.
#[utoipa::path(
    post,
    path = "/api/messages/{id}/pull-back",
    tag = "talk",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The message's id")),
    responses(
        (status = 200, description = "Message pulled back and returned for editing", body = PullBackMessageResponse),
        (status = 400, description = "Invalid message id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such message", body = ErrorBody),
        (status = 409, description = "Message cannot be pulled back", body = ErrorBody),
    )
)]
pub(super) async fn pull_back_message(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(msg_id) = parse_message_id(&path) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("Message id must be a positive number")),
        )
            .into_response();
    };
    let msg = match app.messages().get(msg_id).await {
        Ok(Some(msg)) => msg,
        Ok(None) => return ApiError::NotFound.into_response(),
        Err(error) => return super::fault(error).into_response(),
    };
    if msg.author != Author::User {
        return conflict("Only your own messages can be pulled back");
    }
    match app
        .messages()
        .has_non_user_reply_after(msg.room, msg.id)
        .await
    {
        Ok(true) => {
            return conflict("Cannot pull back a message after the assistant has replied");
        }
        Ok(false) => {}
        Err(error) => return super::fault(error).into_response(),
    }
    let cancelled_turn = app.talk().busy(msg.room);
    app.talk().stop_room(msg.room).await;
    // Re-check after stopping the room so a reply that finished mid-cancel still blocks recall.
    match app
        .messages()
        .has_non_user_reply_after(msg.room, msg.id)
        .await
    {
        Ok(true) => {
            return conflict("Cannot pull back a message after the assistant has replied");
        }
        Ok(false) => {}
        Err(error) => return super::fault(error).into_response(),
    }
    let files: Vec<ChatFile> = match app.uploads().store().of_messages(&[msg.id]).await {
        Ok(mut map) => map
            .remove(&msg.id)
            .unwrap_or_default()
            .iter()
            .map(crate::services::uploads::chat_file)
            .collect(),
        Err(error) => return super::fault(error).into_response(),
    };
    match app.messages().delete_message(msg.id).await {
        Ok(true) => {}
        Ok(false) => return ApiError::NotFound.into_response(),
        Err(error) => return super::fault(error).into_response(),
    }
    if let Err(error) = app
        .rooms()
        .store()
        .set_handover(msg.room, true, Some("Message recalled before reply"))
        .await
    {
        tracing::warn!(
            room = %msg.room,
            message = %msg.id,
            %error,
            "failed to set room handover after message pull-back"
        );
    }
    app.sync().publish_room(msg.room, None, false).await;
    Json(PullBackMessageResponse {
        recalled: true,
        cancelled_turn,
        message_id: message_to_api(msg.id),
        room_id: room_to_api(msg.room),
        text: msg.text,
        files,
    })
    .into_response()
}
