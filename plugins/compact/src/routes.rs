//! Typed `OpenApiRouter` endpoints mounted under `/api/plugins/compact/*`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use serde::{Deserialize, Serialize};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::model::CompactSettings;
use crate::service::{
    CompactConfigUpdate, CompactOpError, CompactReceiptView, CompactService, CompactSummary,
};
use crate::stats::CompactStats;

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: CompactService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(post_config))
        .routes(routes!(get_stats))
        .routes(routes!(get_receipts))
        .with_state(service)
}

/// A window of days (1-90, 7 by default).
#[derive(Clone, Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub(crate) struct WindowQuery {
    /// Days back from now (1-90, default 7).
    #[serde(default)]
    pub days: Option<u32>,
    /// The most rows (1-1,000, default 200; receipts only).
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Scored turns, newest first.
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompactReceiptsResponse {
    /// The receipts.
    pub receipts: Vec<CompactReceiptView>,
}

fn internal(err: &opensecond_plugin_sdk::PluginError) -> (StatusCode, Json<ErrorBody>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new(err.to_string())),
    )
}

/// Compact plugin settings, shadow-gate status, and the last week's tokens per turn and cache hit rate.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "compact-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Settings, shadow gate readiness, and the last seven days' numbers", body = CompactSummary),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(State(service): State<CompactService>) -> RouteResult<CompactSummary> {
    service.summary().await.map(Json).map_err(|e| internal(&e))
}

/// Change the mode (off, shadow, active) or the scoring settings.
#[utoipa::path(
    post,
    path = "/config",
    tag = "compact-plugin",
    security(("bearer" = [])),
    request_body = CompactConfigUpdate,
    responses(
        (status = 200, description = "The settings now in effect", body = CompactSettings),
        (status = 400, description = "A value is out of range or blocked by the 1-week shadow gate", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<CompactService>,
    Json(update): Json<CompactConfigUpdate>,
) -> RouteResult<CompactSettings> {
    service
        .update(update)
        .await
        .map(Json)
        .map_err(|err| match err {
            CompactOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
            CompactOpError::Plugin(inner) => internal(&inner),
        })
}

/// Tokens per turn and cache hit rate over a window: all turns, shadow ("before") and active
/// ("after"), with what the shadow receipts predict acting would save.
#[utoipa::path(
    get,
    path = "/stats",
    tag = "compact-plugin",
    security(("bearer" = [])),
    params(WindowQuery),
    responses(
        (status = 200, description = "The window's numbers", body = CompactStats),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_stats(
    State(service): State<CompactService>,
    Query(query): Query<WindowQuery>,
) -> RouteResult<CompactStats> {
    service
        .stats(query.days.unwrap_or(7))
        .await
        .map(Json)
        .map_err(|e| internal(&e))
}

/// Scored turns with their receipts (the numbers and facts behind each decision), newest first.
#[utoipa::path(
    get,
    path = "/receipts",
    tag = "compact-plugin",
    security(("bearer" = [])),
    params(WindowQuery),
    responses(
        (status = 200, description = "The receipts", body = CompactReceiptsResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_receipts(
    State(service): State<CompactService>,
    Query(query): Query<WindowQuery>,
) -> RouteResult<CompactReceiptsResponse> {
    service
        .receipts(query.days.unwrap_or(7), query.limit.unwrap_or(200))
        .await
        .map(|receipts| Json(CompactReceiptsResponse { receipts }))
        .map_err(|e| internal(&e))
}
