//! `POST /api/talk`, `GET /api/rooms/{id}/scheduled`, `DELETE /api/scheduled/{id}`, and
//! `POST /api/seen`.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::seen::SeenRequest;
use opensecond_api::talk::{ScheduledMessagesResponse, TalkReply, TalkRequest};
use opensecond_core::RoomId;

use crate::app::AppState;
use crate::convert::{message_from_api, room_from_api};
use crate::error::ApiError;
use crate::extract::{Valid, Viewer};

/// Says something in a room. The message is stored at once; the reply comes with the next
/// polls and on the live stream. While the server is stopping, the message is stored and
/// answered right after the restart.
#[utoipa::path(
    post,
    path = "/api/talk",
    tag = "talk",
    security(("bearer" = [])),
    request_body = TalkRequest,
    responses(
        (
            status = 200,
            description = "Said; the assistant's turn has started, or (while the server \
                restarts) is kept for right after the restart",
            body = TalkReply
        ),
        (
            status = 400,
            description = "A body the route refuses, or a blank message without files the \
                server stored",
            body = ErrorBody
        ),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
        (
            status = 429,
            description = "Eight messages in this room are waiting for an answer already",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn talk(
    State(app): State<AppState>,
    _viewer: Viewer,
    headers: axum::http::HeaderMap,
    Valid(mut request): Valid<TalkRequest>,
) -> Result<Response, ApiError> {
    // An app may forward its fresh sign-in with the turn, for Ember Lite (kept in memory).
    if let Some(token) = headers
        .get(crate::services::ember_lite::LITE_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
    {
        app.ember_lite().set_token(Some(token));
    }
    // Only files the server stored are taken; the others are dropped, as on the reference
    // server.
    let files = app.uploads().attachments(&request.files).await?;
    let room = app
        .state()
        .resolve(Some(room_from_api(request.room)))
        .await?;
    if let Some(send_at) = request.send_at.take() {
        return schedule_talk(&app, room, &files, request, send_at).await;
    }
    let quotes = crate::services::talk::normalize_quotes(
        request.reply_to.map(message_from_api),
        request.reply_quote,
        request.quotes,
    );
    let route =
        app.task_threads().route_for(room).await.map_err(|e| {
            ApiError::from(crate::services::task_threads::TaskThreadError::Database(e))
        })?;
    if let Some(crate::services::task_threads::ThreadRoute::Chat(task)) = route {
        // A Task's own Scope chats like any Channel: the room's turn pipeline answers it on the
        // Task's lane, its reply on the room's live stream; the task notes it.
        let text = request.text.clone();
        let said = app
            .talk()
            .talk_with_files_quotes_and_client_id(
                room,
                request.text,
                files,
                quotes,
                request.mode,
                request.client_id.as_deref(),
            )
            .await?;
        if let Err(error) = app.tasks().said_in_scope(task, &text).await {
            tracing::warn!(%room, %error, "the task didn't note what was said in its Scope");
        }
        return Ok(Json(talk_reply(&said, request.client_id)).into_response());
    }
    if route.is_some() {
        let send_now = request.mode == Some(opensecond_api::talk::BusySendMode::Interrupt);
        let reply = app
            .task_threads()
            .steer_with_options(
                room,
                request.text,
                files,
                quotes,
                request.client_id.as_deref(),
                send_now,
            )
            .await?;
        app.sync().publish_room(room, None, false).await;
        return Ok(Json(TalkReply {
            ok: true,
            started: !reply.queued,
            id: Some(reply.message),
            client_id: request.client_id,
            queued: reply
                .queued
                .then(|| opensecond_api::ids::QueuedId::from(reply.message.get())),
            scheduled_id: None,
        })
        .into_response());
    }
    let said = app
        .talk()
        .talk_with_files_quotes_and_client_id(
            room,
            request.text,
            files,
            quotes,
            request.mode,
            request.client_id.as_deref(),
        )
        .await?;
    Ok(Json(talk_reply(&said, request.client_id)).into_response())
}

fn talk_reply(said: &crate::services::talk::Said, client_id: Option<String>) -> TalkReply {
    TalkReply {
        ok: true,
        started: !matches!(said, crate::services::talk::Said::Duplicate(_)),
        id: said
            .message()
            .map(|message| crate::convert::message_to_api(message.id)),
        client_id,
        queued: match said {
            crate::services::talk::Said::Queued(queued) => {
                Some(crate::convert::queued_to_api(*queued))
            }
            crate::services::talk::Said::Posted(_) | crate::services::talk::Said::Duplicate(_) => {
                None
            }
        },
        scheduled_id: None,
    }
}

async fn schedule_talk(
    app: &AppState,
    room: RoomId,
    files: &[crate::services::uploads::Attachment],
    request: TalkRequest,
    send_at: opensecond_api::time::Timestamp,
) -> Result<Response, ApiError> {
    let Ok(deliver_at) = send_at.as_str().trim().parse::<jiff::Timestamp>() else {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("sendAt must be a valid RFC 3339 timestamp")),
        )
            .into_response());
    };
    if deliver_at <= app.clock().now() {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("sendAt must be in the future")),
        )
            .into_response());
    }
    let stored_files: Vec<opensecond_api::chat::ChatFile> = files
        .iter()
        .map(|attachment| {
            let mut chat = crate::services::uploads::chat_file(&attachment.file);
            chat.path = Some(attachment.path.to_string_lossy().into_owned());
            chat
        })
        .collect();
    let stored = app
        .scheduled_messages()
        .schedule(
            room,
            request.text,
            &stored_files,
            request.reply_to.map(message_from_api),
            request.reply_quote,
            &request.quotes,
            deliver_at,
        )
        .await
        .map_err(super::fault)?;
    app.sync().publish_room(room, None, false).await;
    Ok(Json(TalkReply {
        ok: true,
        started: false,
        id: None,
        client_id: request.client_id,
        queued: None,
        scheduled_id: Some(stored.id),
    })
    .into_response())
}

/// Lists pending scheduled messages for a room.
#[utoipa::path(
    get,
    path = "/api/rooms/{id}/scheduled",
    tag = "talk",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 200, description = "Pending scheduled messages for the room", body = ScheduledMessagesResponse),
        (status = 400, description = "Invalid room id", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn list_scheduled_messages(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Ok(Path(room_id)) = path else {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("Room id must be a positive number")),
        )
            .into_response();
    };
    if room_id <= 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("Room id must be a positive number")),
        )
            .into_response();
    }
    let room = RoomId::new(room_id);
    match app.rooms().store().get(room).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::NotFound.into_response(),
        Err(error) => return super::fault(error).into_response(),
    }
    match app.scheduled_messages().list_pending(room).await {
        Ok(items) => Json(ScheduledMessagesResponse { items }).into_response(),
        Err(error) => super::fault(error).into_response(),
    }
}

/// Cancels a pending scheduled message by id.
#[utoipa::path(
    delete,
    path = "/api/scheduled/{id}",
    tag = "talk",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The scheduled message's id")),
    responses(
        (status = 200, description = "Scheduled message cancelled", body = OkReply),
        (status = 400, description = "Invalid scheduled message id", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
        (status = 404, description = "No such pending scheduled message", body = ErrorBody),
    )
)]
pub(super) async fn cancel_scheduled_message(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Ok(Path(id)) = path else {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(
                "Scheduled message id must be a positive number",
            )),
        )
            .into_response();
    };
    if id <= 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(
                "Scheduled message id must be a positive number",
            )),
        )
            .into_response();
    }
    let room_id = match app.scheduled_messages().cancel(id).await {
        Ok(Some(room_id)) => room_id,
        Ok(None) => return ApiError::NotFound.into_response(),
        Err(error) => return super::fault(error).into_response(),
    };
    app.sync().publish_room(room_id, None, false).await;
    Json(OkReply::OK).into_response()
}

/// A room's messages have been seen on screen: its `unread` clears.
#[utoipa::path(
    post,
    path = "/api/seen",
    tag = "talk",
    security(("bearer" = [])),
    request_body = SeenRequest,
    responses(
        (status = 200, description = "Seen", body = OkReply),
        (status = 400, description = "A body the route refuses", body = ErrorBody),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn seen(
    State(app): State<AppState>,
    _viewer: Viewer,
    Valid(request): Valid<SeenRequest>,
) -> Result<Json<OkReply>, ApiError> {
    let room = app
        .state()
        .resolve(Some(room_from_api(request.room)))
        .await?;
    app.talk().seen(room).await?;
    Ok(Json(OkReply::OK))
}
