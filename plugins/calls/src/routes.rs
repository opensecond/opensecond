//! Calls HTTP routes: `POST /api/calls/record`, `POST /api/calls/in`, `POST /api/calls/live`,
//! `GET /api/calls`, `GET /api/calls/{id}/transcript`, and `GET /api/calls/{id}/live`.

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use garde::Validate;
use opensecond_api::calls::{
    CallList, CallLive, ChunkQuery, ReceivedTrack, RecordAction, RecordCallReply,
    RecordCallRequest, TrackQuery,
};
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_core::RoomId;
use opensecond_core::calls::CallId;
use opensecond_plugin_sdk::RecorderCommand;
use serde::de::DeserializeOwned;
use serde_json::Value;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::CallsPluginState;
use crate::calls::CallError;

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

/// A call route's refusal, or a fault (logged here).
fn refusal(error: CallError) -> Response {
    match error {
        CallError::Refused(why) => {
            (StatusCode::BAD_REQUEST, Json(ErrorBody::new(why))).into_response()
        }
        CallError::Storage(error) => {
            tracing::warn!(%error, "a call's audio was not kept");
            (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody::new("The audio did not arrive whole. Try again.")),
            )
                .into_response()
        }
        CallError::Mac(error) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(error.to_string())),
        )
            .into_response(),
        error => fault(&error),
    }
}

/// A server fault: logged with its causes, answered 500.
fn fault(error: &dyn std::error::Error) -> Response {
    tracing::error!(error = %causes(error), "a call route failed");
    internal_error()
}

/// `error` with its causes, for the log.
fn causes(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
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

/// Starts recording a call on the owner's Mac (`action` anything but `stop`), or stops it. The
/// transcript goes to `room`. Always 200: `ok: false` with
/// `error` when the Mac didn't do it or the call couldn't be kept.
#[utoipa::path(
    post,
    path = "/api/calls/record",
    tag = "calls",
    security(("bearer" = [])),
    request_body = RecordCallRequest,
    responses(
        (status = 200, description = "What the Mac's recorder said, or why it (or the server) didn't", body = RecordCallReply),
        (status = 400, description = "A body the route refuses", body = ErrorBody),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn record(
    State(state): State<CallsPluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let request: RecordCallRequest = match parse_valid_body(raw) {
        Ok(body) => body,
        Err(resp) => return *resp,
    };
    let Some(calls) = state.calls() else {
        tracing::error!("calls plugin route called before service binding");
        return internal_error();
    };
    let room = match state.resolve_room(RoomId::new(request.room.get())).await {
        Ok(room) => room,
        Err(error) => return fault(&error),
    };
    let action = match request.action {
        RecordAction::Start => RecorderCommand::Start,
        RecordAction::Stop => RecorderCommand::Stop,
    };
    match calls.record(action, None, None, room).await {
        Ok(text) => Json(RecordCallReply {
            ok: true,
            text,
            error: None,
        })
        .into_response(),
        Err(error) => {
            if !matches!(error, CallError::Mac(_)) {
                tracing::error!(error = %causes(&error), "a call was not started or stopped");
            }
            Json(RecordCallReply {
                ok: false,
                text: None,
                error: Some(error.to_string()),
            })
            .into_response()
        }
    }
}

/// One track of a call the Mac recorded, its audio (m4a) as the body; `last` queues the call
/// to be transcribed (and ends its live copilot).
#[utoipa::path(
    post,
    path = "/api/calls/in",
    tag = "calls",
    security(("bearer" = [])),
    params(TrackQuery),
    request_body(
        content = Vec<u8>,
        content_type = "application/octet-stream",
        description = "The track's audio, raw"
    ),
    responses(
        (status = 200, description = "Kept", body = ReceivedTrack),
        (
            status = 400,
            description = "No usable call id or track, or the audio didn't arrive whole",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn track(
    State(state): State<CallsPluginState>,
    query: Result<Query<TrackQuery>, QueryRejection>,
    body: Body,
) -> Response {
    let (Some(calls), Some(live_calls)) = (state.calls(), state.live_calls()) else {
        tracing::error!("calls plugin route called before service binding");
        return internal_error();
    };
    let query = query.map_or_default(|Query(query)| query);
    match calls.receive_track(&query, body.into_data_stream()).await {
        Ok(received) => {
            if query.last.as_deref().is_some_and(|last| !last.is_empty()) {
                live_calls.end(&received.call);
            }
            Json(received).into_response()
        }
        Err(error) => refusal(error),
    }
}

/// About ten seconds of a track of a call being recorded, as the body (WAV): heard in the
/// background for the call's live transcript.
#[utoipa::path(
    post,
    path = "/api/calls/live",
    tag = "calls",
    security(("bearer" = [])),
    params(ChunkQuery),
    request_body(
        content = Vec<u8>,
        content_type = "application/octet-stream",
        description = "The chunk's audio, raw"
    ),
    responses(
        (status = 200, description = "Taken", body = OkReply),
        (
            status = 400,
            description = "No usable call id, track or time, or the audio didn't arrive whole",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn chunk(
    State(state): State<CallsPluginState>,
    query: Result<Query<ChunkQuery>, QueryRejection>,
    body: Body,
) -> Response {
    let Some(live_calls) = state.live_calls() else {
        tracing::error!("calls plugin route called before service binding");
        return internal_error();
    };
    let query = query.map_or_default(|Query(query)| query);
    match live_calls
        .receive_chunk(&query, body.into_data_stream())
        .await
    {
        Ok(()) => Json(OkReply::OK).into_response(),
        Err(error) => refusal(error),
    }
}

/// The latest 8 calls, newest first (the Mac's menu lists them).
#[utoipa::path(
    get,
    path = "/api/calls",
    tag = "calls",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The latest calls", body = CallList),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn calls(State(state): State<CallsPluginState>) -> Response {
    let Some(calls) = state.calls() else {
        tracing::error!("calls plugin route called before service binding");
        return internal_error();
    };
    match calls.latest().await {
        Ok(calls) => Json(CallList { calls }).into_response(),
        Err(error) => fault(&error),
    }
}

/// A call's transcript, as Markdown.
#[utoipa::path(
    get,
    path = "/api/calls/{id}/transcript",
    tag = "calls",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The call's id")),
    responses(
        (status = 200, description = "The transcript", body = String, content_type = "text/markdown"),
        (status = 404, description = "No transcript (yet) for this call", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn transcript(State(state): State<CallsPluginState>, Path(id): Path<String>) -> Response {
    let Some(calls) = state.calls() else {
        tracing::error!("calls plugin route called before service binding");
        return internal_error();
    };
    match calls.transcript(&id).await {
        Ok(Some(text)) => (
            [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
            text,
        )
            .into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(ErrorBody::new("no transcript"))).into_response(),
        Err(error) => fault(&error),
    }
}

/// A call's last lines (the microphone's echo of the other side left out) and the copilot's
/// hints, for the panel on the Mac.
#[utoipa::path(
    get,
    path = "/api/calls/{id}/live",
    tag = "calls",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The call's id")),
    responses(
        (status = 200, description = "The live lines and hints", body = CallLive),
        (status = 404, description = "Not a call's id", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn live(State(state): State<CallsPluginState>, Path(id): Path<String>) -> Response {
    let Some(live_calls) = state.live_calls() else {
        tracing::error!("calls plugin route called before service binding");
        return internal_error();
    };
    if CallId::parse(&id).is_none() {
        return (StatusCode::NOT_FOUND, Json(ErrorBody::new("not found"))).into_response();
    }
    match live_calls.live(&id).await {
        Ok(live) => Json(live).into_response(),
        Err(error) => fault(&error),
    }
}

/// Builds the full-path `OpenApiRouter` for the Calls plugin.
pub(crate) fn router(state: CallsPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(record))
        .routes(routes!(track))
        .routes(routes!(chunk))
        .routes(routes!(calls))
        .routes(routes!(transcript))
        .routes(routes!(live))
        .with_state(state)
}
