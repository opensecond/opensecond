//! Typed `OpenApiRouter` HTTP endpoints for Personal Health:
//! - Plugin endpoints under `/api/plugins/health/*`
//! - Upload endpoints `POST /api/health` and `POST /api/screentime`

use std::sync::{Arc, OnceLock};

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, FailedToBufferBody};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::health_data::{HealthUpload, Saved, ScreenTimeUpload};
use serde_json::Value;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::data_service::HealthDataService;
use crate::dto::{
    HealthConfigUpdateRequest, HealthConfigView, HealthDaysQuery, HealthDaysResponse,
    HealthPluginSummaryResponse, HealthSyncLogQuery, HealthSyncLogResponse, ScreenTimeDaysResponse,
};
use crate::service::{HealthOpError, HealthPluginService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn plugin_router(service: HealthPluginService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(post_config))
        .routes(routes!(get_days))
        .routes(routes!(get_screentime))
        .routes(routes!(get_sync_log))
        .with_state(service)
}

pub(crate) fn ingest_router(data: Arc<OnceLock<HealthDataService>>) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(health))
        .routes(routes!(screentime))
        .with_state(data)
}

fn map_op_err(err: HealthOpError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        HealthOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        HealthOpError::Internal(inner) => (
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

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

/// Workspace-wide Personal Health plugin summary, today's metrics, sync timestamps, and policy.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "health-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Personal Health plugin status and summary", body = HealthPluginSummaryResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(
    State(service): State<HealthPluginService>,
) -> RouteResult<HealthPluginSummaryResponse> {
    service.summary().await.map(Json).map_err(map_op_err)
}

/// Update Personal Health plugin context injection, walk closure policy, and steps/walk targets.
#[utoipa::path(
    post,
    path = "/config",
    tag = "health-plugin",
    security(("bearer" = [])),
    request_body = HealthConfigUpdateRequest,
    responses(
        (status = 200, description = "Updated Personal Health configuration", body = HealthConfigView),
        (status = 400, description = "Invalid configuration values", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<HealthPluginService>,
    Json(body): Json<HealthConfigUpdateRequest>,
) -> RouteResult<HealthConfigView> {
    validate_dto(&body)?;
    service
        .update_config(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Read recent daily Apple Health summaries stored by the owner's phone.
#[utoipa::path(
    get,
    path = "/days",
    tag = "health-plugin",
    security(("bearer" = [])),
    params(HealthDaysQuery),
    responses(
        (status = 200, description = "Recent daily Apple Health summaries", body = HealthDaysResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_days(
    State(service): State<HealthPluginService>,
    Query(query): Query<HealthDaysQuery>,
) -> RouteResult<HealthDaysResponse> {
    validate_dto(&query)?;
    service.list_days(query).await.map(Json).map_err(map_op_err)
}

/// Read recent Screen Time summaries per day and device from the Mac helper.
#[utoipa::path(
    get,
    path = "/screentime",
    tag = "health-plugin",
    security(("bearer" = [])),
    params(HealthDaysQuery),
    responses(
        (status = 200, description = "Recent Screen Time summaries", body = ScreenTimeDaysResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_screentime(
    State(service): State<HealthPluginService>,
    Query(query): Query<HealthDaysQuery>,
) -> RouteResult<ScreenTimeDaysResponse> {
    validate_dto(&query)?;
    service
        .list_screentime(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Inspect persisted ingestion sync events and automatic walk-task closures.
#[utoipa::path(
    get,
    path = "/sync-log",
    tag = "health-plugin",
    security(("bearer" = [])),
    params(HealthSyncLogQuery),
    responses(
        (status = 200, description = "Persisted sync and walk closure events", body = HealthSyncLogResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_sync_log(
    State(service): State<HealthPluginService>,
    Query(query): Query<HealthSyncLogQuery>,
) -> RouteResult<HealthSyncLogResponse> {
    validate_dto(&query)?;
    service
        .list_sync_log(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// The phone's daily Health summaries, one per day, each kept as it came in place of what the
/// day had; `why` when it could send none; `tz`, its time zone. A day without a `YYYY-MM-DD`
/// date is skipped. A real walk closes its walk task.
#[utoipa::path(
    post,
    path = "/api/health",
    tag = "health",
    security(("bearer" = [])),
    request_body = HealthUpload,
    responses(
        (status = 200, description = "How many days were kept", body = Saved),
        (status = 400, description = "Not JSON", body = ErrorBody),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn health(
    State(data): State<Arc<OnceLock<HealthDataService>>>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match parse_json_body(raw) {
        Ok(value) => value,
        Err(resp) => return *resp,
    };
    let Some(service) = data.get() else {
        return internal_error();
    };
    match service.take_health(&body).await {
        Ok(saved) => Json(saved).into_response(),
        Err(error) => {
            tracing::error!(%error, "the phone's health days were not kept");
            internal_error()
        }
    }
}

/// The Mac helper's screen time, one entry per day and device, each kept in place of what
/// that day and device had. An entry without a `YYYY-MM-DD` date or a `device` is skipped.
#[utoipa::path(
    post,
    path = "/api/screentime",
    tag = "health",
    security(("bearer" = [])),
    request_body = ScreenTimeUpload,
    responses(
        (status = 200, description = "How many entries were kept", body = Saved),
        (status = 400, description = "Not JSON", body = ErrorBody),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn screentime(
    State(data): State<Arc<OnceLock<HealthDataService>>>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match parse_json_body(raw) {
        Ok(value) => value,
        Err(resp) => return *resp,
    };
    let Some(service) = data.get() else {
        return internal_error();
    };
    match service.take_screentime(&body).await {
        Ok(saved) => Json(saved).into_response(),
        Err(error) => {
            tracing::error!(%error, "the Mac's screen time was not kept");
            internal_error()
        }
    }
}
