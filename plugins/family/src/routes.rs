//! `/family/...`: a family member's own way in, passed on by the household server on this
//! machine with the device's key as the bearer.
//!
//! While family rooms are off ([`FAMILY_ROOMS`]), none of these routes is served: every
//! `/family/...` request answers `501`, before its caller or key is inspected.

use std::net::SocketAddr;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{ConnectInfo, FromRequestParts, RawQuery, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::sse::{KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::family::{
    FamilyDevice, FamilyHistory, FamilyLine, FamilyReminder, FamilyRoom, FamilySeenReply,
    FamilyState, FamilyTalk, FamilyTalkReply,
};
use opensecond_api::ids::{MessageId as ApiMessageId, RoomId as ApiRoomId};
use opensecond_api::live::{LiveEvent, PING_INTERVAL_SECS};
use opensecond_api::theme::{ThemeChange, ThemePage, ThemeSetReply};
use opensecond_core::message::{Author, Message};
use opensecond_core::{ETag, MessageId, RoomId};
use opensecond_plugin_sdk::timestamp_to_api;
use serde_json::{Map, Value};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::FamilyPluginState;
use crate::host::{FamilyTalkError, FamilyThemeError};
use crate::service::{FAMILY_ROOMS, FamilyError, NOT_AVAILABLE};

/// Asks proxies not to buffer the SSE stream.
const NO_BUFFERING: (HeaderName, &str) = (HeaderName::from_static("x-accel-buffering"), "no");

/// How many lines the state and a history page hold.
const PAGE: u64 = 60;

/// The longest message kept, in characters.
const MAX_TALK: usize = 8000;

/// A family member, verified by the household server on this machine.
#[derive(Clone, Debug)]
struct FamilyMember(String);

impl FromRequestParts<FamilyPluginState> for FamilyMember {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &FamilyPluginState,
    ) -> Result<Self, Response> {
        let remote = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|ConnectInfo(peer)| !peer.ip().to_canonical().is_loopback());
        if remote {
            return Err(refuse(
                StatusCode::FORBIDDEN,
                "through the household app only",
            ));
        }
        let key = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .map_or("", |value| {
                let value = value.trim();
                value
                    .get(..7)
                    .filter(|scheme| scheme.eq_ignore_ascii_case("bearer "))
                    .map_or(value, |_| value[7..].trim_start())
            });
        let Some(service) = state.service() else {
            return Err(internal_error());
        };
        match service.who_is(key).await {
            Some(person) => Ok(Self(person)),
            None => Err(refuse(
                StatusCode::UNAUTHORIZED,
                "Only a family member's own devices.",
            )),
        }
    }
}

pub(crate) fn router(state: FamilyPluginState) -> OpenApiRouter<()> {
    let base = OpenApiRouter::new();
    let built = if FAMILY_ROOMS {
        base.routes(routes!(state_route))
            .routes(routes!(history))
            .routes(routes!(live))
            .routes(routes!(talk))
            .routes(routes!(devices))
            .routes(routes!(seen))
            .routes(routes!(theme, set_theme))
    } else {
        base.routes(routes!(not_available, not_available_to_post))
    };
    built.with_state(state)
}

/// Family rooms are not available yet: any `/family/...` read is 501.
#[utoipa::path(
    get,
    path = "/family/{route}",
    tag = "family",
    security(("bearer" = [])),
    params(("route" = String, Path, description = "A family route: state, history, live or theme")),
    responses(
        (status = 501, description = "Family rooms are not available yet", body = ErrorBody),
    )
)]
async fn not_available() -> Response {
    unavailable()
}

/// Family rooms are not available yet: any `/family/...` request that changes something is
/// 501.
#[utoipa::path(
    post,
    path = "/family/{route}",
    tag = "family",
    security(("bearer" = [])),
    params(("route" = String, Path, description = "A family route: talk, devices, seen or theme")),
    responses(
        (status = 501, description = "Family rooms are not available yet", body = ErrorBody),
    )
)]
async fn not_available_to_post() -> Response {
    unavailable()
}

fn unavailable() -> Response {
    refuse(StatusCode::NOT_IMPLEMENTED, NOT_AVAILABLE)
}

fn refuse(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorBody::new(error.to_owned()))).into_response()
}

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

fn failed(error: FamilyError) -> Response {
    match error {
        FamilyError::NotAvailable => unavailable(),
        FamilyError::Token(error) => refuse(StatusCode::BAD_REQUEST, &error.to_string()),
        FamilyError::Storage(error) => {
            tracing::error!(%error, "family storage error");
            internal_error()
        }
    }
}

fn parse_json_body(raw: Result<Bytes, BytesRejection>) -> Result<Value, Box<Response>> {
    let bytes = raw.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Box::new(refuse(
                StatusCode::PAYLOAD_TOO_LARGE,
                "The request is too large.",
            ))
        } else {
            Box::new(refuse(
                StatusCode::BAD_REQUEST,
                "The request body could not be read.",
            ))
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_slice(&bytes).map_err(|err| {
        Box::new(refuse(
            StatusCode::BAD_REQUEST,
            &format!("Not a request this route takes: {err}"),
        ))
    })
}

fn query_number(query: Option<&str>, name: &str) -> Option<i64> {
    let query = query?;
    form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.trim().parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n >= 1.0 && n.fract() == 0.0 && *n < 9.0e15)
        .map(|n| {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a whole number below 2^53, checked just above"
            )]
            let whole = n as i64;
            whole
        })
}

async fn room_of(
    state: &FamilyPluginState,
    person: &str,
    query: Option<&str>,
) -> Result<RoomId, Box<Response>> {
    let Some(service) = state.service() else {
        return Err(Box::new(internal_error()));
    };
    let asked = query_number(query, "room").map(RoomId::new);
    let (room, _) = service
        .rooms(person, asked)
        .await
        .map_err(|err| Box::new(failed(err)))?;
    if room.id == RoomId::MAIN {
        return Err(Box::new(refuse(StatusCode::FORBIDDEN, "not their room")));
    }
    Ok(room.id)
}

fn line(message: &Message) -> FamilyLine {
    FamilyLine {
        id: ApiMessageId::new(message.id.get()),
        mine: message.author == Author::User,
        text: message.text.clone(),
        at: timestamp_to_api(message.created_at),
    }
}

/// Who they are, the room, their rooms, its latest lines, what the assistant is doing there,
/// their reminders and their theme's choice. Tagged: `If-None-Match` with the tag gets a 304.
#[utoipa::path(
    get,
    path = "/family/state",
    tag = "family",
    security(("bearer" = [])),
    params(("room" = Option<i64>, Query, description = "One of their rooms; none: their Home room")),
    responses(
        (status = 200, description = "Their state", body = FamilyState),
        (status = 304, description = "Unchanged since the tag in If-None-Match"),
        (status = 401, description = "Not a family member's key", body = ErrorBody),
        (status = 403, description = "Not from this machine", body = ErrorBody),
    )
)]
async fn state_route(
    State(state): State<FamilyPluginState>,
    FamilyMember(person): FamilyMember,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let (Some(service), Some(host)) = (state.service(), state.host()) else {
        return internal_error();
    };
    let room = match room_of(&state, &person, query.as_deref()).await {
        Ok(room) => room,
        Err(resp) => return *resp,
    };
    host.presence_looking(room);
    let (_, rooms) = match service.rooms(&person, Some(room)).await {
        Ok(pair) => pair,
        Err(err) => return failed(err),
    };
    let chat = match service.store().conversation(room, None, PAGE).await {
        Ok(chat) => chat,
        Err(err) => {
            tracing::error!(%err, "family conversation read failed");
            return internal_error();
        }
    };
    let theme = match service.theme_choice(&person).await {
        Ok(theme) => theme,
        Err(err) => {
            tracing::error!(%err, "family theme read failed");
            return internal_error();
        }
    };
    let live = host.live_now(room);
    let body = FamilyState {
        me: person,
        room: ApiRoomId::new(room.get()),
        rooms: rooms
            .iter()
            .map(|r| FamilyRoom {
                id: ApiRoomId::new(r.id.get()),
                name: r.name.clone(),
            })
            .collect(),
        chat: chat.iter().map(line).collect(),
        working: live.is_some(),
        live,
        reminders: service
            .reminders(room)
            .await
            .into_iter()
            .zip(1..)
            .map(|(r, id)| FamilyReminder {
                id,
                due: timestamp_to_api(r.due),
                text: r.text,
            })
            .collect(),
        theme,
    };
    let Ok(bytes) = serde_json::to_vec(&body) else {
        return internal_error();
    };
    let tag = ETag::of(&bytes);
    let Ok(tag_value) = HeaderValue::from_str(tag.as_str()) else {
        return internal_error();
    };
    let unchanged = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| tag.matches_if_none_match(value));
    if unchanged {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, tag_value)]).into_response();
    }
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::ETAG, tag_value),
        ],
        bytes,
    )
        .into_response()
}

/// An older page of their conversation: the 60 lines before `before`, oldest first.
#[utoipa::path(
    get,
    path = "/family/history",
    tag = "family",
    security(("bearer" = [])),
    params(
        ("room" = Option<i64>, Query, description = "One of their rooms; none: their Home room"),
        ("before" = Option<i64>, Query, description = "Only lines older than this one"),
    ),
    responses(
        (status = 200, description = "The page", body = FamilyHistory),
        (status = 401, description = "Not a family member's key", body = ErrorBody),
        (status = 403, description = "Not from this machine", body = ErrorBody),
    )
)]
async fn history(
    State(state): State<FamilyPluginState>,
    FamilyMember(person): FamilyMember,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(service) = state.service() else {
        return internal_error();
    };
    let room = match room_of(&state, &person, query.as_deref()).await {
        Ok(room) => room,
        Err(resp) => return *resp,
    };
    let before = query_number(query.as_deref(), "before").map(MessageId::new);
    match service.store().conversation(room, before, PAGE).await {
        Ok(chat) => Json(FamilyHistory {
            chat: chat.iter().map(line).collect(),
        })
        .into_response(),
        Err(err) => {
            tracing::error!(%err, "family history read failed");
            internal_error()
        }
    }
}

/// What the assistant is doing in their room, as server-sent events: as it is now, then each
/// change (`null` when its turn ends); a `: ping` comment every 15 s.
#[utoipa::path(
    get,
    path = "/family/live",
    tag = "family",
    security(("bearer" = [])),
    params(("room" = Option<i64>, Query, description = "One of their rooms; none: their Home room")),
    responses(
        (
            status = 200,
            description = "A text/event-stream whose every event's data is a LiveEvent",
            content_type = "text/event-stream",
            body = LiveEvent
        ),
        (status = 401, description = "Not a family member's key", body = ErrorBody),
        (status = 403, description = "Not from this machine", body = ErrorBody),
    )
)]
async fn live(
    State(state): State<FamilyPluginState>,
    FamilyMember(person): FamilyMember,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(host) = state.host() else {
        return internal_error();
    };
    let room = match room_of(&state, &person, query.as_deref()).await {
        Ok(room) => room,
        Err(resp) => return *resp,
    };
    let events = host.live_stream(room);
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    ([NO_BUFFERING], Sse::new(events).keep_alive(keep_alive)).into_response()
}

/// What they say, to the assistant in their room.
#[utoipa::path(
    post,
    path = "/family/talk",
    tag = "family",
    security(("bearer" = [])),
    params(("room" = Option<i64>, Query, description = "One of their rooms; none: their Home room")),
    request_body = FamilyTalk,
    responses(
        (status = 200, description = "Said; the assistant answers in the room", body = FamilyTalkReply),
        (status = 400, description = "Nothing said, or a body that isn't JSON", body = ErrorBody),
        (status = 401, description = "Not a family member's key", body = ErrorBody),
        (status = 403, description = "Not from this machine", body = ErrorBody),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
        (status = 429, description = "Too many messages wait in the room", body = ErrorBody),
    )
)]
async fn talk(
    State(state): State<FamilyPluginState>,
    FamilyMember(person): FamilyMember,
    RawQuery(query): RawQuery,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(host) = state.host() else {
        return internal_error();
    };
    let room = match room_of(&state, &person, query.as_deref()).await {
        Ok(room) => room,
        Err(resp) => return *resp,
    };
    let body = match parse_json_body(raw) {
        Ok(body) => body,
        Err(resp) => return *resp,
    };
    let text: String = body
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .chars()
        .take(MAX_TALK)
        .collect();
    if text.is_empty() {
        return refuse(StatusCode::BAD_REQUEST, "say something");
    }
    match host.talk(room, text).await {
        Ok(id) => Json(FamilyTalkReply { ok: true, id }).into_response(),
        Err(FamilyTalkError::TooManyWaiting(msg)) => refuse(StatusCode::TOO_MANY_REQUESTS, &msg),
        Err(FamilyTalkError::Draining(msg)) => refuse(StatusCode::SERVICE_UNAVAILABLE, &msg),
        Err(FamilyTalkError::Failed(msg)) => {
            tracing::error!(error = %msg, "family talk failed");
            internal_error()
        }
    }
}

/// Their iPhone's push address. Kept apart from the owner's phones: the owner's alerts never
/// reach it.
#[utoipa::path(
    post,
    path = "/family/devices",
    tag = "family",
    security(("bearer" = [])),
    request_body = FamilyDevice,
    responses(
        (status = 200, description = "Kept", body = OkReply),
        (status = 400, description = "Not a device token, or a body that isn't JSON", body = ErrorBody),
        (status = 401, description = "Not a family member's key", body = ErrorBody),
        (status = 403, description = "Not from this machine", body = ErrorBody),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
    )
)]
async fn devices(
    State(state): State<FamilyPluginState>,
    FamilyMember(person): FamilyMember,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(service) = state.service() else {
        return internal_error();
    };
    let body = match parse_json_body(raw) {
        Ok(body) => body,
        Err(resp) => return *resp,
    };
    let token = body
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let env = body.get("env").and_then(Value::as_str);
    match service.register_device(&person, token, env).await {
        Ok(()) => Json(OkReply::OK).into_response(),
        Err(err) => failed(err),
    }
}

/// Marks their room read.
#[utoipa::path(
    post,
    path = "/family/seen",
    tag = "family",
    security(("bearer" = [])),
    params(("room" = Option<i64>, Query, description = "One of their rooms; none: their Home room")),
    responses(
        (status = 200, description = "Marked read", body = FamilySeenReply),
        (status = 401, description = "Not a family member's key", body = ErrorBody),
        (status = 403, description = "Not from this machine", body = ErrorBody),
    )
)]
async fn seen(
    State(state): State<FamilyPluginState>,
    FamilyMember(person): FamilyMember,
    RawQuery(query): RawQuery,
) -> Response {
    let (Some(service), Some(host)) = (state.service(), state.host()) else {
        return internal_error();
    };
    let room = match room_of(&state, &person, query.as_deref()).await {
        Ok(room) => room,
        Err(resp) => return *resp,
    };
    match host.seen(room).await {
        Ok(()) => Json(FamilySeenReply {
            ok: true,
            at: timestamp_to_api(service.now()),
        })
        .into_response(),
        Err(err) => {
            tracing::error!(%err, "family seen failed");
            internal_error()
        }
    }
}

/// Their own theme: the choice, its colours in both appearances, and every preset's.
#[utoipa::path(
    get,
    path = "/family/theme",
    tag = "family",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Their theme page", body = ThemePage),
        (status = 401, description = "Not a family member's key", body = ErrorBody),
        (status = 403, description = "Not from this machine", body = ErrorBody),
    )
)]
async fn theme(
    State(state): State<FamilyPluginState>,
    FamilyMember(person): FamilyMember,
) -> Response {
    let Some(service) = state.service() else {
        return internal_error();
    };
    match service.theme_page(&person).await {
        Ok(page) => Json(page).into_response(),
        Err(err) => {
            tracing::error!(%err, "family theme page failed");
            internal_error()
        }
    }
}

/// Changes their own theme (as `POST /api/theme`), and answers its page.
#[utoipa::path(
    post,
    path = "/family/theme",
    tag = "family",
    security(("bearer" = [])),
    request_body = ThemeChange,
    responses(
        (status = 200, description = "Changed (or worked out, with preview)", body = ThemeSetReply),
        (status = 400, description = "A value the theme doesn't take, or a body that isn't JSON", body = ErrorBody),
        (status = 401, description = "Not a family member's key", body = ErrorBody),
        (status = 403, description = "Not from this machine", body = ErrorBody),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
    )
)]
async fn set_theme(
    State(state): State<FamilyPluginState>,
    FamilyMember(person): FamilyMember,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(service) = state.service() else {
        return internal_error();
    };
    let change = match parse_json_body(raw) {
        Ok(change) => change,
        Err(resp) => return *resp,
    };
    let preview = change
        .get("preview")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match service.theme_change(&person, &change, preview).await {
        Ok(page) => Json(ThemeSetReply { ok: true, page }).into_response(),
        Err(FamilyThemeError::Refused(msg)) => refuse(StatusCode::BAD_REQUEST, &msg),
        Err(FamilyThemeError::Storage(err)) => {
            tracing::error!(%err, "family theme change failed");
            internal_error()
        }
    }
}
