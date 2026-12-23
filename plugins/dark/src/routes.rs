//! Typed `OpenApiRouter` HTTP endpoints for Dark Room:
//! - Plugin diagnostics/policy under `/api/plugins/dark/*`
//! - Off-the-record room chat at `GET`, `POST`, and `DELETE /api/dark`

use std::convert::Infallible;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, FailedToBufferBody};
use axum::extract::{Query, State};
use axum::http::{HeaderName, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::Stream;
use opensecond_api::dark::{DarkEvent, DarkRequest, DarkRoom};
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::live::PING_INTERVAL_SECS;
use serde_json::Value;
use tokio::sync::mpsc;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    DarkConfigUpdateRequest, DarkConfigView, DarkRevisionsQuery, DarkRevisionsResponse,
    DarkSummaryResponse,
};
use crate::room::{DarkError, DarkService};
use crate::service::{DarkOpError, DarkPluginService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

/// Asks proxies (nginx) not to buffer the stream.
const NO_BUFFERING: (HeaderName, &str) = (HeaderName::from_static("x-accel-buffering"), "no");

pub(crate) fn plugin_router(service: DarkPluginService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(post_config))
        .routes(routes!(get_revisions))
        .with_state(service)
}

pub(crate) fn public_router(room: Arc<OnceLock<DarkService>>) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(page, say, clear))
        .with_state(room)
}

fn require_room(room: &OnceLock<DarkService>) -> Result<&DarkService, DarkFailure> {
    room.get().ok_or_else(|| {
        DarkFailure::Internal("Dark Room service has not been bound yet.".to_owned())
    })
}

fn map_op_err(err: DarkOpError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        DarkOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        DarkOpError::Internal(inner) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody::new(inner.to_string())),
        ),
    }
}

fn validate_dto<T: garde::Validate<Context = ()>>(
    value: &T,
) -> Result<(), (StatusCode, Json<ErrorBody>)> {
    value.validate().map_err(|report| {
        let msg = report
            .iter()
            .map(|(path, err)| format!("{path}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg)))
    })
}

fn parse_json_body(raw: Result<Bytes, BytesRejection>) -> Result<Value, Box<Response>> {
    let bytes = raw.map_err(|rejection| {
        let (status, msg) = match rejection {
            BytesRejection::FailedToBufferBody(FailedToBufferBody::LengthLimitError(_)) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "The request is too large.".to_owned(),
            ),
            _ => (
                StatusCode::BAD_REQUEST,
                "The request body could not be read.".to_owned(),
            ),
        };
        Box::new((status, Json(ErrorBody::new(msg))).into_response())
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_slice(&bytes).map_err(|error| {
        Box::new(
            (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody::new(format!(
                    "Not a request this route takes: {error}"
                ))),
            )
                .into_response(),
        )
    })
}

/// Non-sensitive Dark Room isolation diagnostics, model routing status, and policy settings.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "dark-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Non-sensitive Dark Room status and policy", body = DarkSummaryResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(State(service): State<DarkPluginService>) -> RouteResult<DarkSummaryResponse> {
    service.summary().await.map(Json).map_err(map_op_err)
}

/// Update Dark Room local-first routing and local model sampling parameters.
#[utoipa::path(
    post,
    path = "/config",
    tag = "dark-plugin",
    security(("bearer" = [])),
    request_body = DarkConfigUpdateRequest,
    responses(
        (status = 200, description = "Updated Dark Room routing policy", body = DarkConfigView),
        (status = 400, description = "Invalid configuration values", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<DarkPluginService>,
    Json(body): Json<DarkConfigUpdateRequest>,
) -> RouteResult<DarkConfigView> {
    validate_dto(&body)?;
    service
        .update_config(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// List non-sensitive Dark Room routing & sampling policy revisions.
#[utoipa::path(
    get,
    path = "/revisions",
    tag = "dark-plugin",
    security(("bearer" = [])),
    params(DarkRevisionsQuery),
    responses(
        (status = 200, description = "Dark Room policy revision history", body = DarkRevisionsResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_revisions(
    State(service): State<DarkPluginService>,
    Query(query): Query<DarkRevisionsQuery>,
) -> RouteResult<DarkRevisionsResponse> {
    validate_dto(&query)?;
    service
        .list_revisions(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// The room: its model, where it runs, whether a reply is being written, and the chat.
#[utoipa::path(
    get,
    path = "/api/dark",
    tag = "dark",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The room", body = DarkRoom),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn page(State(room): State<Arc<OnceLock<DarkService>>>) -> Response {
    let service = match require_room(&room) {
        Ok(service) => service,
        Err(err) => return err.into_response(),
    };
    match service.page().await {
        Ok(room) => Json(room).into_response(),
        Err(error) => DarkFailure::Dark(DarkError::Store(error)).into_response(),
    }
}

/// A message, and its reply as server-sent events: `{ thinking: true }` while the model
/// reasons, `{ delta }` as it writes, then `{ done: message }` or `{ error }`.
#[utoipa::path(
    post,
    path = "/api/dark",
    tag = "dark",
    security(("bearer" = [])),
    request_body = DarkRequest,
    responses(
        (
            status = 200,
            description = "A text/event-stream whose every event's data is a DarkEvent, the \
                last one `done` or `error`",
            content_type = "text/event-stream",
            body = DarkEvent
        ),
        (status = 400, description = "Nothing said, or a body that isn't JSON", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 409, description = "A reply is still being written", body = ErrorBody),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
    )
)]
async fn say(
    State(room): State<Arc<OnceLock<DarkService>>>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match parse_json_body(raw) {
        Ok(value) => value,
        Err(resp) => return *resp,
    };
    let service = match require_room(&room) {
        Ok(service) => service,
        Err(err) => return err.into_response(),
    };
    let text = match body.get("text") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    let events = match service.say(&text).await {
        Ok(events) => events,
        Err(err) => return DarkFailure::Dark(err).into_response(),
    };
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    (
        [NO_BUFFERING],
        Sse::new(stream(events)).keep_alive(keep_alive),
    )
        .into_response()
}

fn stream(
    events: mpsc::UnboundedReceiver<DarkEvent>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(events, |mut events| async move {
        let event = events.recv().await?;
        let json = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_owned());
        Some((Ok(Event::default().data(json)), events))
    })
}

/// Clears the chat.
#[utoipa::path(
    delete,
    path = "/api/dark",
    tag = "dark",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Cleared", body = OkReply),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 409, description = "A reply is still being written", body = ErrorBody),
    )
)]
async fn clear(
    State(room): State<Arc<OnceLock<DarkService>>>,
) -> Result<Json<OkReply>, DarkFailure> {
    let service = require_room(&room)?;
    service.clear().await?;
    Ok(Json(OkReply::OK))
}

#[derive(Debug)]
enum DarkFailure {
    Dark(DarkError),
    Internal(String),
}

impl From<DarkError> for DarkFailure {
    fn from(error: DarkError) -> Self {
        Self::Dark(error)
    }
}

impl IntoResponse for DarkFailure {
    fn into_response(self) -> Response {
        match self {
            Self::Dark(DarkError::Blank) => (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody::new(DarkError::Blank.to_string())),
            )
                .into_response(),
            Self::Dark(DarkError::Busy) => (
                StatusCode::CONFLICT,
                Json(ErrorBody::new(DarkError::Busy.to_string())),
            )
                .into_response(),
            Self::Dark(DarkError::Store(error)) => {
                tracing::error!(%error, "dark room storage error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(ErrorBody::new("Something went wrong on the server.")),
                )
                    .into_response()
            }
            Self::Internal(msg) => {
                (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorBody::new(msg))).into_response()
            }
        }
    }
}
