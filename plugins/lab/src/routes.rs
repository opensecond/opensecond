//! The Lab (developer mode): `GET /api/lab/trace`, `GET`/`POST /api/lab/labels`,
//! `GET /api/lab/scoreboard` and `POST /api/lab/replay`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::lab::{
    LabLabel, LabLabelRequest, LabLabels, LabReplay, LabReplayRequest, LabScoreboard, LabTrace,
    LabTraceQuery, LabWindowQuery,
};
use serde_json::{Map, Value};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::LabPluginState;
use crate::service::LabError;

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

fn bad_request(error: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, Json(ErrorBody::new(error.into()))).into_response()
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

fn failed(error: &LabError) -> Response {
    match error {
        LabError::Invalid(why) => bad_request(why.clone()),
        LabError::Storage(cause) => {
            tracing::error!(error = %cause, "the lab could not read the receipts");
            internal_error()
        }
    }
}

/// The gates' receipts in the window (Perceive's decisions, Focus's routings, Beliefs'
/// withdrawals), newest first, each with the numbers behind it and its label.
#[utoipa::path(
    get,
    path = "/api/lab/trace",
    tag = "lab",
    security(("bearer" = [])),
    params(LabTraceQuery),
    responses(
        (status = 200, description = "The receipts and the thresholds in effect", body = LabTrace),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn trace(
    State(state): State<LabPluginState>,
    Query(query): Query<LabTraceQuery>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("lab plugin route called before service binding");
        return internal_error();
    };
    match service.trace(&query, service.now()).await {
        Ok(trace) => Json::<LabTrace>(trace).into_response(),
        Err(error) => failed(&LabError::Storage(error)),
    }
}

/// Every label the owner gave, newest first.
#[utoipa::path(
    get,
    path = "/api/lab/labels",
    tag = "lab",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The labels", body = LabLabels),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn labels(State(state): State<LabPluginState>) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("lab plugin route called before service binding");
        return internal_error();
    };
    match service.labels().await {
        Ok(labels) => Json::<LabLabels>(labels).into_response(),
        Err(error) => failed(&LabError::Storage(error)),
    }
}

/// Keeps the owner's verdict on a receipt; labeling it again replaces the verdict.
#[utoipa::path(
    post,
    path = "/api/lab/labels",
    tag = "lab",
    security(("bearer" = [])),
    request_body = LabLabelRequest,
    responses(
        (status = 200, description = "The label, kept", body = LabLabel),
        (status = 400, description = "Not a receipt id, a verdict, or a short enough note", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
async fn label(
    State(state): State<LabPluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("lab plugin route called before service binding");
        return internal_error();
    };
    let value = match parse_json_body(raw) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let Ok(request) = serde_json::from_value::<LabLabelRequest>(value) else {
        return failed(&LabError::Invalid(
            "The body must be { receiptId, verdict, note? }".to_owned(),
        ));
    };
    match service.label(&request, service.now()).await {
        Ok(label) => Json::<LabLabel>(label).into_response(),
        Err(error) => failed(&error),
    }
}

/// The window measured: each gate's counts, the owner's labels, and the gates against an
/// equal-budget random pick from the same candidates.
#[utoipa::path(
    get,
    path = "/api/lab/scoreboard",
    tag = "lab",
    security(("bearer" = [])),
    params(LabWindowQuery),
    responses(
        (status = 200, description = "The scoreboard", body = LabScoreboard),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn scoreboard(
    State(state): State<LabPluginState>,
    Query(query): Query<LabWindowQuery>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("lab plugin route called before service binding");
        return internal_error();
    };
    match service.scoreboard(query.days, service.now()).await {
        Ok(board) => Json::<LabScoreboard>(board).into_response(),
        Err(error) => failed(&LabError::Storage(error)),
    }
}

/// The window's Perceive decisions and Focus routings decided again under candidate
/// thresholds, side by side with what was decided. Nothing live changes.
#[utoipa::path(
    post,
    path = "/api/lab/replay",
    tag = "lab",
    security(("bearer" = [])),
    request_body = LabReplayRequest,
    responses(
        (status = 200, description = "Before and after", body = LabReplay),
        (status = 400, description = "Thresholds out of range", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
async fn replay(
    State(state): State<LabPluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("lab plugin route called before service binding");
        return internal_error();
    };
    let value = match parse_json_body(raw) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let Ok(request) = serde_json::from_value::<LabReplayRequest>(value) else {
        return failed(&LabError::Invalid(
            "The body must be candidate thresholds: { tauLow?, tauHigh?, minMutationMargin?, \
             stickinessKappa?, attachThreshold?, minMargin?, newTopicThreshold?, days? }"
                .to_owned(),
        ));
    };
    match service.replay(&request, service.now()).await {
        Ok(replay) => Json::<LabReplay>(replay).into_response(),
        Err(error) => failed(&error),
    }
}

pub(crate) fn router(state: LabPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(trace))
        .routes(routes!(labels, label))
        .routes(routes!(scoreboard))
        .routes(routes!(replay))
        .with_state(state)
}
