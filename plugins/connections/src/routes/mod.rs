//! HTTP routes owned by `opensecond-plugin-connections`: the App Browse catalog,
//! suggestions, and owner requests (`/api/connections/catalog`, `/api/connections/suggestions`,
//! `/api/connections/requests`, `/api/connections/requests/{id}`).

mod browse;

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
use crate::port::PortError;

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

/// Maps a [`PortError`] to its HTTP status and JSON error response.
pub fn failure(error: &PortError) -> Response {
    let status = match error {
        PortError::NotFound => StatusCode::NOT_FOUND,
        PortError::Invalid(_) => StatusCode::BAD_REQUEST,
        PortError::FixedCore(_) | PortError::Conflict(_) | PortError::NeedsOk(_) => {
            StatusCode::CONFLICT
        }
        PortError::UnknownGroup(_) | PortError::Refused(_) => StatusCode::UNPROCESSABLE_ENTITY,
        PortError::Upstream(_) => StatusCode::BAD_GATEWAY,
        PortError::Store(why) => {
            tracing::error!(error = %why, "a connections browse request failed in the vault");
            return internal_error();
        }
        PortError::Database(err) => {
            tracing::error!(error = %err, "a connections browse request failed");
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
        .routes(routes!(browse::catalog))
        .routes(routes!(browse::suggestions))
        .routes(routes!(browse::requests, browse::request))
        .routes(routes!(browse::withdraw))
        .with_state(state)
}
