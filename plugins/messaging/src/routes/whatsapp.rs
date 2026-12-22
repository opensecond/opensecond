//! The assistant's own WhatsApp number: `GET` and `POST /api/whatsapp`, `POST /api/whatsapp/in`,
//! and `GET /wa/{token}`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::whatsapp::{
    WhatsAppAnswer, WhatsAppEvent, WhatsAppInReply, WhatsAppRequest, WhatsAppState,
};
use serde_json::Value;

use crate::MessagingPluginState;
use crate::whatsapp::WaInError;

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

fn read_json_body(raw: Result<Bytes, BytesRejection>) -> Result<Value, Box<Response>> {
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
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Object(serde_json::Map::new()));
    }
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
    })
}

/// The number's state: the switch, the connection, the chats and the last messages sent.
#[utoipa::path(
    get,
    path = "/api/whatsapp",
    tag = "messaging",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The state", body = WhatsAppState),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn state(State(state): State<MessagingPluginState>) -> Response {
    let Some(messaging) = state.messaging() else {
        tracing::error!("messaging plugin route called before service binding");
        return internal_error();
    };
    match messaging.whatsapp().state().await {
        Ok(state) => Json(state).into_response(),
        Err(error) => {
            tracing::error!(%error, "the WhatsApp state couldn't be read");
            internal_error()
        }
    }
}

/// The kill switch (`on`, `off`), linking (`link`, `qr`, `link-task`), or the state.
#[utoipa::path(
    post,
    path = "/api/whatsapp",
    tag = "messaging",
    security(("bearer" = [])),
    request_body = WhatsAppRequest,
    responses(
        (status = 200, description = "Done, as `kind` asked", body = WhatsAppAnswer),
        (status = 400, description = "Not a request this route takes", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn change(
    State(state): State<MessagingPluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(messaging) = state.messaging() else {
        tracing::error!("messaging plugin route called before service binding");
        return internal_error();
    };
    let body = match read_json_body(raw) {
        Ok(body) => body,
        Err(resp) => return *resp,
    };
    let Ok(request) = serde_json::from_value::<WhatsAppRequest>(body) else {
        return refuse("Not a request this route takes.");
    };
    match messaging.whatsapp().api(&request).await {
        Ok(answer) => Json(answer).into_response(),
        Err(error) => {
            tracing::error!(%error, "the WhatsApp request failed");
            internal_error()
        }
    }
}

/// What the daemon's number sees: its state, groups, messages.
#[utoipa::path(
    post,
    path = "/api/whatsapp/in",
    tag = "messaging",
    security(("bearer" = [])),
    request_body = WhatsAppEvent,
    responses(
        (status = 200, description = "Taken", body = WhatsAppInReply),
        (status = 400, description = "Not an event the server knows", body = ErrorBody),
        (status = 401, description = "Not the daemon's token", body = ErrorBody),
    )
)]
pub(super) async fn take(
    State(state): State<MessagingPluginState>,
    headers: HeaderMap,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(messaging) = state.messaging() else {
        tracing::error!("messaging plugin route called before service binding");
        return internal_error();
    };
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim());
    let whatsapp = messaging.whatsapp();
    if !whatsapp.is_daemon(token).await {
        let body = ErrorBody::new("the WhatsApp daemon uses its token");
        return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
    }
    let body = match read_json_body(raw) {
        Ok(body) => body,
        Err(resp) => return *resp,
    };
    let Ok(event) = serde_json::from_value::<WhatsAppEvent>(body) else {
        return refuse("Not an event the server knows.");
    };
    match whatsapp.take(&event).await {
        Ok(reply) => Json(reply).into_response(),
        Err(WaInError::UnknownKind(kind)) => refuse(&format!("unknown kind {kind}")),
        Err(error) => {
            tracing::error!(%error, "the WhatsApp daemon's news wasn't taken");
            internal_error()
        }
    }
}

/// The one-time page with the live QR that links the number.
#[utoipa::path(
    get,
    path = "/wa/{token}",
    tag = "messaging",
    params(("token" = String, Path, description = "The page's token: the link is the key")),
    responses(
        (
            status = 200,
            description = "The QR (it refreshes by itself), or that it is linked or expired",
            body = String,
            content_type = "text/html"
        ),
        (
            status = 404,
            description = "The page expired, or never existed",
            body = String,
            content_type = "text/html"
        ),
    )
)]
pub(super) async fn qr(
    State(state): State<MessagingPluginState>,
    Path(token): Path<String>,
) -> Response {
    let Some(messaging) = state.messaging() else {
        tracing::error!("messaging plugin route called before service binding");
        return internal_error();
    };
    let (status, body) = messaging.whatsapp().qr_page(&token).await;
    super::gmail::html(status, &body)
}

/// A 400 with `error`.
fn refuse(error: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(ErrorBody::new(error))).into_response()
}
