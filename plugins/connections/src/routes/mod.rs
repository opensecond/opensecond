//! HTTP routes owned by `opensecond-plugin-connections`: `/api/connections/*` and `/api/spaces/*`.

mod browse;
mod connections;
mod spaces;

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::ConnectionsPluginState;
use crate::service::ConnectionError;

pub use self::connections::callback_page;

/// Builds a JSON error response with `status` and `error` message.
#[must_use]
pub fn refusal(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorBody::new(error))).into_response()
}

pub(crate) fn internal_error() -> Response {
    refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong on the server.",
    )
}

/// Maps a [`ConnectionError`] to its HTTP status and JSON error response.
pub fn failure(error: &ConnectionError) -> Response {
    let status = match error {
        ConnectionError::NotFound => StatusCode::NOT_FOUND,
        ConnectionError::Invalid(_) => StatusCode::BAD_REQUEST,
        ConnectionError::FixedCore(_)
        | ConnectionError::Conflict(_)
        | ConnectionError::NeedsOk(_) => StatusCode::CONFLICT,
        ConnectionError::UnknownGroup(_) | ConnectionError::Refused(_) => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        ConnectionError::Upstream(_) => StatusCode::BAD_GATEWAY,
        ConnectionError::Store(why) => {
            tracing::error!(error = %why, "a connections request failed in the vault");
            return internal_error();
        }
        ConnectionError::Database(err) => {
            tracing::error!(error = %err, "a connections request failed");
            return internal_error();
        }
    };
    refusal(status, &error.to_string())
}

pub(crate) fn parse_valid_body<T>(raw: Result<Bytes, BytesRejection>) -> Result<T, Box<Response>>
where
    T: DeserializeOwned + garde::Validate<Context = ()>,
{
    let bytes = raw.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Box::new(refusal(
                StatusCode::PAYLOAD_TOO_LARGE,
                "The request is too large.",
            ))
        } else {
            Box::new(refusal(
                StatusCode::BAD_REQUEST,
                "The request body could not be read.",
            ))
        }
    })?;
    let value = if bytes.iter().all(u8::is_ascii_whitespace) {
        Value::Object(Map::new())
    } else {
        serde_json::from_slice(&bytes).map_err(|err| {
            Box::new(refusal(
                StatusCode::BAD_REQUEST,
                &format!("Not a request this route takes: {err}"),
            ))
        })?
    };
    let parsed: T = serde_json::from_value(value).map_err(|err| {
        Box::new(refusal(
            StatusCode::BAD_REQUEST,
            &format!("Not a request this route takes: {err}"),
        ))
    })?;
    if let Err(report) = parsed.validate() {
        let message = report
            .iter()
            .map(|(path, err)| format!("{path}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(Box::new(refusal(StatusCode::BAD_REQUEST, &message)));
    }
    Ok(parsed)
}

pub(crate) fn router(state: ConnectionsPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(spaces::list, spaces::create))
        .routes(routes!(spaces::update, spaces::delete))
        .routes(routes!(connections::list))
        .routes(routes!(connections::events))
        .routes(routes!(
            connections::get,
            connections::patch,
            connections::delete
        ))
        .routes(routes!(connections::activity))
        .routes(routes!(connections::dependencies))
        .routes(routes!(connections::reauth))
        .routes(routes!(connections::oauth_start))
        .routes(routes!(connections::oauth_callback))
        .routes(routes!(connections::flow))
        .routes(routes!(connections::mcp_probe))
        .routes(routes!(connections::mcp_add))
        .routes(routes!(connections::imap_connect))
        .routes(routes!(
            connections::get_routing,
            connections::put_routing,
            connections::patch_routing
        ))
        .routes(routes!(browse::catalog))
        .routes(routes!(browse::suggestions))
        .routes(routes!(browse::requests, browse::request))
        .routes(routes!(browse::withdraw))
        .with_state(state)
}
