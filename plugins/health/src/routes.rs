//! Typed `OpenApiRouter` HTTP endpoints mounted under `/api/plugins/health/*`
//! (strictly distinct from core system `/api/health`).

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    HealthConfigUpdateRequest, HealthConfigView, HealthDaysQuery, HealthDaysResponse,
    HealthPluginSummaryResponse, HealthSyncLogQuery, HealthSyncLogResponse, ScreenTimeDaysResponse,
};
use crate::service::{HealthOpError, HealthPluginService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: HealthPluginService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(post_config))
        .routes(routes!(get_days))
        .routes(routes!(get_screentime))
        .routes(routes!(get_sync_log))
        .with_state(service)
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
