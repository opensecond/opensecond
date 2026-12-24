//! `POST /api/talk` and `POST /api/seen`.

use axum::Json;
use axum::extract::State;
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::seen::SeenRequest;
use opensecond_api::talk::{TalkReply, TalkRequest};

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
    Valid(request): Valid<TalkRequest>,
) -> Result<Json<TalkReply>, ApiError> {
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
        return Ok(Json(TalkReply {
            ok: true,
            started: !matches!(said, crate::services::talk::Said::Duplicate(_)),
            id: said
                .message()
                .map(|message| crate::convert::message_to_api(message.id)),
            client_id: request.client_id,
            queued: match said {
                crate::services::talk::Said::Queued(queued) => {
                    Some(crate::convert::queued_to_api(queued))
                }
                crate::services::talk::Said::Posted(_)
                | crate::services::talk::Said::Duplicate(_) => None,
            },
        }));
    }
    if route.is_some() {
        let reply = app
            .task_threads()
            .steer_with_client_id(
                room,
                request.text,
                files,
                quotes,
                request.client_id.as_deref(),
            )
            .await?;
        return Ok(Json(TalkReply {
            ok: true,
            started: true,
            id: Some(reply.message),
            client_id: request.client_id,
            queued: None,
        }));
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
    Ok(Json(TalkReply {
        ok: true,
        started: !matches!(said, crate::services::talk::Said::Duplicate(_)),
        id: said
            .message()
            .map(|message| crate::convert::message_to_api(message.id)),
        client_id: request.client_id,
        queued: match said {
            crate::services::talk::Said::Queued(queued) => {
                Some(crate::convert::queued_to_api(queued))
            }
            crate::services::talk::Said::Posted(_) | crate::services::talk::Said::Duplicate(_) => {
                None
            }
        },
    }))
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
