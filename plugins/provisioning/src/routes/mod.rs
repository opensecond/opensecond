//! HTTP routes owned by `opensecond-plugin-provisioning`: `/api/provisioning/*` and
//! `/api/cloud/vms/*`.

mod cloud_vm;
mod provisioning;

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

use crate::ProvisioningPluginState;
use crate::cloud_vm::CloudVmError;
use crate::service::ProvisioningError;

pub(crate) fn refusal(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorBody::new(error))).into_response()
}

pub(crate) fn internal_error() -> Response {
    refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong on the server.",
    )
}

pub(crate) fn provisioning_error(err: &ProvisioningError) -> Response {
    if let ProvisioningError::Internal(why) = err {
        tracing::error!(error = %why, "provisioning request failed");
        return internal_error();
    }
    let status = match err {
        ProvisioningError::BadRequest(_) => StatusCode::BAD_REQUEST,
        ProvisioningError::NotFound => StatusCode::NOT_FOUND,
        ProvisioningError::Conflict(_) => StatusCode::CONFLICT,
        ProvisioningError::Upstream(_) => StatusCode::BAD_GATEWAY,
        ProvisioningError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    refusal(status, &err.to_string())
}

pub(crate) fn cloud_vm_error(err: &CloudVmError) -> Response {
    if let CloudVmError::Internal(why) = err {
        tracing::error!(error = %why, "cloud VM request failed");
        return internal_error();
    }
    let status = match err {
        CloudVmError::BadRequest(_) => StatusCode::BAD_REQUEST,
        CloudVmError::NotFound => StatusCode::NOT_FOUND,
        CloudVmError::Conflict(_) => StatusCode::CONFLICT,
        CloudVmError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    refusal(status, &err.to_string())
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

pub(crate) fn router(state: ProvisioningPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(provisioning::providers))
        .routes(routes!(provisioning::render))
        .routes(routes!(provisioning::list_runs, provisioning::start_run))
        .routes(routes!(provisioning::get_run, provisioning::delete_run))
        .routes(routes!(provisioning::run_events))
        .routes(routes!(provisioning::destroy_run))
        .routes(routes!(cloud_vm::list, cloud_vm::create))
        .routes(routes!(cloud_vm::get, cloud_vm::delete))
        .routes(routes!(cloud_vm::wake))
        .routes(routes!(cloud_vm::sleep))
        .routes(routes!(cloud_vm::activity))
        .with_state(state)
}
