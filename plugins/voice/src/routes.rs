//! Voice HTTP routes: `POST /api/voice/session`, `POST /api/voice/ask`, `POST /api/voice/done`,
//! and `POST /api/transcribe`.

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt as _;
use garde::Validate;
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::transcribe::{MAX_SIZE, TranscribeQuery, TranscribeReply};
use opensecond_api::voice::{VoiceAnswer, VoiceAsk, VoiceDone, VoiceSession};
use opensecond_core::RoomId;
use serde::de::DeserializeOwned;
use serde_json::Value;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::VoicePluginState;

/// `{ ok: false, error }` with `status`.
fn failed(status: StatusCode, error: &dyn std::error::Error) -> Response {
    tracing::warn!(%error, "a voice request failed");
    let mut body = ErrorBody::new(error.to_string());
    body.ok = Some(false);
    (status, Json(body)).into_response()
}

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

fn parse_valid_body<T>(raw: Result<Bytes, BytesRejection>) -> Result<T, Box<Response>>
where
    T: DeserializeOwned + Validate<Context = ()>,
{
    let bytes = raw.map_err(|rejection| {
        let status = if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            StatusCode::PAYLOAD_TOO_LARGE
        } else {
            StatusCode::BAD_REQUEST
        };
        let message = if status == StatusCode::PAYLOAD_TOO_LARGE {
            "The request is too large.".to_owned()
        } else {
            "The request body could not be read.".to_owned()
        };
        Box::new((status, Json(ErrorBody::new(message))).into_response())
    })?;
    let value: Value = if bytes.iter().all(u8::is_ascii_whitespace) {
        Value::Object(serde_json::Map::new())
    } else {
        serde_json::from_slice(&bytes).map_err(|err| {
            Box::new(
                (
                    StatusCode::BAD_REQUEST,
                    Json(ErrorBody::new(format!(
                        "Not a request this route takes: {err}"
                    ))),
                )
                    .into_response(),
            )
        })?
    };
    let body: T = serde_json::from_value(value).map_err(|err| {
        Box::new(
            (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody::new(format!(
                    "Not a request this route takes: {err}"
                ))),
            )
                .into_response(),
        )
    })?;
    body.validate().map_err(|report| {
        let reason = report
            .iter()
            .map(|(path, error)| format!("{path}: {error}"))
            .collect::<Vec<_>>()
            .join("; ");
        Box::new((StatusCode::BAD_REQUEST, Json(ErrorBody::new(reason))).into_response())
    })?;
    Ok(body)
}

fn room_from_api(room: opensecond_api::ids::RoomId) -> RoomId {
    RoomId::new(room.get())
}

/// A key for one voice call (10 minutes), with the realtime session set up.
#[utoipa::path(
    post,
    path = "/api/voice/session",
    tag = "voice",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The call's key", body = VoiceSession),
        (status = 502, description = "The voice provider isn't set up or refused", body = ErrorBody),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn session(State(state): State<VoicePluginState>) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("voice plugin route called before service binding");
        return internal_error();
    };
    match service.session().await {
        Ok(session) => Json(session).into_response(),
        Err(error) => failed(StatusCode::BAD_GATEWAY, &error),
    }
}

/// The call asks the assistant: the request is said in the room's chat (marked as voice) and
/// the assistant's answer comes back (two minutes at most; then a line saying it will be in
/// the chat).
#[utoipa::path(
    post,
    path = "/api/voice/ask",
    tag = "voice",
    security(("bearer" = [])),
    request_body = VoiceAsk,
    responses(
        (status = 200, description = "The assistant's answer", body = VoiceAnswer),
        (status = 400, description = "A body the route refuses", body = ErrorBody),
        (status = 502, description = "The request could not be said", body = ErrorBody),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn ask(
    State(state): State<VoicePluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let request: VoiceAsk = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    let (Some(service), Some(talk)) = (state.service(), state.talk()) else {
        tracing::error!("voice ask route called before service/talk binding");
        return internal_error();
    };
    let room = match state.resolve_room(room_from_api(request.room)).await {
        Ok(room) => room,
        Err(error) => {
            tracing::error!(%error, "could not resolve room for voice ask");
            return internal_error();
        }
    };
    match service.ask(talk.as_ref(), &request.request, room).await {
        Ok(answer) => Json(VoiceAnswer { ok: true, answer }).into_response(),
        Err(error) => failed(StatusCode::BAD_GATEWAY, &error),
    }
}

/// The voice call ended: the phone's report is kept, and what was said goes to the room's
/// assistant to follow up.
#[utoipa::path(
    post,
    path = "/api/voice/done",
    tag = "voice",
    security(("bearer" = [])),
    request_body = VoiceDone,
    responses(
        (status = 200, description = "Taken", body = OkReply),
        (status = 400, description = "A body the route refuses", body = ErrorBody),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn done(
    State(state): State<VoicePluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let request: VoiceDone = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    let Some(service) = state.service() else {
        tracing::error!("voice done route called before service binding");
        return internal_error();
    };
    let room = match state.resolve_room(room_from_api(request.room)).await {
        Ok(room) => room,
        Err(error) => {
            tracing::error!(%error, "could not resolve room for voice done");
            return internal_error();
        }
    };
    match service
        .done(
            request.seconds.unwrap_or(0.0),
            request.diag.as_deref(),
            request.transcript.as_deref().unwrap_or_default(),
            room,
        )
        .await
    {
        Ok(()) => Json(OkReply::OK).into_response(),
        Err(error) => {
            tracing::error!(%error, "a voice call's end was not kept");
            internal_error()
        }
    }
}

/// Dictation: what the recording (the body) says. `words` are names it may have, so they are
/// spelled right.
#[utoipa::path(
    post,
    path = "/api/transcribe",
    tag = "voice",
    security(("bearer" = [])),
    params(TranscribeQuery),
    request_body(
        content = Vec<u8>,
        content_type = "application/octet-stream",
        description = "The recording, raw"
    ),
    responses(
        (status = 200, description = "What was said", body = TranscribeReply),
        (status = 413, description = "The recording is over 25 MiB", body = ErrorBody),
        (
            status = 502,
            description = "The speech provider isn't set up or failed, or the recording didn't \
                arrive whole",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn transcribe(
    State(state): State<VoicePluginState>,
    query: Result<Query<TranscribeQuery>, QueryRejection>,
    body: Body,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("transcribe route called before service binding");
        return internal_error();
    };
    let query = query.map_or_default(|Query(query)| query);
    let mut stream = body.into_data_stream();
    let mut audio = Vec::new();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            let mut body = ErrorBody::new("The recording did not arrive whole. Try again.");
            body.ok = Some(false);
            return (StatusCode::BAD_GATEWAY, Json(body)).into_response();
        };
        audio.extend_from_slice(&chunk);
        if u64::try_from(audio.len()).is_ok_and(|size| size > MAX_SIZE) {
            let mut body = ErrorBody::new("recording too long");
            body.ok = Some(false);
            return (StatusCode::PAYLOAD_TOO_LARGE, Json(body)).into_response();
        }
    }
    match service
        .transcribe(Bytes::from(audio), &query.name, &query.words)
        .await
    {
        Ok(text) => Json(TranscribeReply { ok: true, text }).into_response(),
        Err(error) => failed(StatusCode::BAD_GATEWAY, &error),
    }
}

pub(crate) fn router(state: VoicePluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(session))
        .routes(routes!(ask))
        .routes(routes!(done))
        .routes(routes!(transcribe))
        .with_state(state)
}
