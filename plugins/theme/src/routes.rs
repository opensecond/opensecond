//! `GET /api/theme` and `POST /api/theme`: the theme choice, its colours, and changing it.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::theme::{ThemeChange, ThemePage, ThemeSetReply};
use serde_json::{Map, Value};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::ThemePluginState;
use crate::service::{ThemeError, page};

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

fn bad_request(error: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ErrorBody {
            ok: Some(false),
            ..ErrorBody::new(error.into())
        }),
    )
        .into_response()
}

fn parse_json_body(raw: Result<Bytes, BytesRejection>) -> Result<Value, Box<Response>> {
    let bytes = raw.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Box::new(
                (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    Json(ErrorBody::new("The request is too large.")),
                )
                    .into_response(),
            )
        } else {
            Box::new(bad_request("The request body could not be read."))
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_slice(&bytes).map_err(|err| {
        Box::new(bad_request(format!(
            "Not a request this route takes: {err}"
        )))
    })
}

/// The theme choice, its colours in both appearances, its contrast, and every preset's colours.
#[utoipa::path(
    get,
    path = "/api/theme",
    tag = "theme",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The theme page", body = ThemePage),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn theme(State(state): State<ThemePluginState>) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("theme plugin route called before service binding");
        return internal_error();
    };
    match service.page().await {
        Ok(page) => Json(page).into_response(),
        Err(error) => {
            tracing::error!(%error, "the theme could not be read");
            internal_error()
        }
    }
}

/// Changes the fields given and answers the page as it is now; with `preview`, as it would be,
/// saving nothing.
#[utoipa::path(
    post,
    path = "/api/theme",
    tag = "theme",
    security(("bearer" = [])),
    request_body = ThemeChange,
    responses(
        (status = 200, description = "Changed (or worked out, with preview)", body = ThemeSetReply),
        (
            status = 400,
            description = "A value the theme doesn't take, or a body that isn't JSON \
                (`{ ok: false, error }`)",
            body = ErrorBody
        ),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn set_theme(
    State(state): State<ThemePluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("theme plugin route called before service binding");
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
    match service.change(&change, preview).await {
        Ok(choice) => Json(ThemeSetReply {
            ok: true,
            page: page(&choice),
        })
        .into_response(),
        Err(ThemeError::Refused(refusal)) => bad_request(refusal.to_string()),
        Err(ThemeError::Storage(error)) => {
            tracing::error!(%error, "the theme could not be saved");
            internal_error()
        }
    }
}

pub(crate) fn router(state: ThemePluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(theme, set_theme))
        .with_state(state)
}
