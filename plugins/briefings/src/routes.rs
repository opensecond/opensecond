//! Typed `OpenApiRouter` HTTP endpoints mounted under `/api/plugins/briefings/*`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    BriefingsConfigUpdateRequest, BriefingsConfigView, BriefingsDigestGenerateRequest,
    BriefingsDigestResponse, BriefingsPrepActionRequest, BriefingsRunsQuery, BriefingsRunsResponse,
    BriefingsSummaryResponse,
};
use crate::service::{BriefingsOpError, BriefingsService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: BriefingsService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(get_runs))
        .routes(routes!(post_config))
        .routes(routes!(post_digests))
        .routes(routes!(post_preps))
        .with_state(service)
}

fn map_op_err(err: BriefingsOpError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        BriefingsOpError::NotFound(msg) => (StatusCode::NOT_FOUND, Json(ErrorBody::new(msg))),
        BriefingsOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        BriefingsOpError::Internal(inner) => (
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

/// Workspace-wide Briefings status, configuration, active meeting preps, recent runs, and report
/// digest telemetry.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "briefings",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Briefings plugin status and summary", body = BriefingsSummaryResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(
    State(service): State<BriefingsService>,
) -> RouteResult<BriefingsSummaryResponse> {
    service.summary().await.map(Json).map_err(map_op_err)
}

/// Persisted briefing and digest execution runs, optionally filtered by run kind.
#[utoipa::path(
    get,
    path = "/runs",
    tag = "briefings",
    security(("bearer" = [])),
    params(BriefingsRunsQuery),
    responses(
        (status = 200, description = "Persisted briefing and digest runs", body = BriefingsRunsResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_runs(
    State(service): State<BriefingsService>,
    Query(query): Query<BriefingsRunsQuery>,
) -> RouteResult<BriefingsRunsResponse> {
    validate_dto(&query)?;
    service.list_runs(query).await.map(Json).map_err(map_op_err)
}

/// Update Briefings plugin feature switches and turn-context token ceiling.
#[utoipa::path(
    post,
    path = "/config",
    tag = "briefings",
    security(("bearer" = [])),
    request_body = BriefingsConfigUpdateRequest,
    responses(
        (status = 200, description = "Updated Briefings configuration", body = BriefingsConfigView),
        (status = 400, description = "Invalid configuration values", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<BriefingsService>,
    Json(body): Json<BriefingsConfigUpdateRequest>,
) -> RouteResult<BriefingsConfigView> {
    validate_dto(&body)?;
    service
        .update_config(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Generate a typed workspace digest (`morning_brief`, `evening_wrap`, `nightly_preview`,
/// `meeting_prep_preview`, `weekly_digest`, or `report_digest`).
#[utoipa::path(
    post,
    path = "/digests",
    tag = "briefings",
    security(("bearer" = [])),
    request_body = BriefingsDigestGenerateRequest,
    responses(
        (status = 200, description = "Generated briefing digest", body = BriefingsDigestResponse),
        (status = 400, description = "Invalid digest request", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_digests(
    State(service): State<BriefingsService>,
    Json(body): Json<BriefingsDigestGenerateRequest>,
) -> RouteResult<BriefingsDigestResponse> {
    validate_dto(&body)?;
    service
        .generate_digest(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Create, complete, or dismiss a tracked meeting prep item inside `plugin_briefings_preps`.
#[utoipa::path(
    post,
    path = "/preps",
    tag = "briefings",
    security(("bearer" = [])),
    request_body = BriefingsPrepActionRequest,
    responses(
        (status = 200, description = "Updated Briefings summary after prep action", body = BriefingsSummaryResponse),
        (status = 400, description = "Invalid prep action or payload", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Target prep item was not found", body = ErrorBody),
    )
)]
async fn post_preps(
    State(service): State<BriefingsService>,
    Json(body): Json<BriefingsPrepActionRequest>,
) -> RouteResult<BriefingsSummaryResponse> {
    validate_dto(&body)?;
    service
        .mutate_prep(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}
