//! Typed `OpenApiRouter` HTTP endpoints mounted under `/api/plugins/dark/*`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    DarkConfigUpdateRequest, DarkConfigView, DarkRevisionsQuery, DarkRevisionsResponse,
    DarkSummaryResponse,
};
use crate::service::{DarkOpError, DarkPluginService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: DarkPluginService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(post_config))
        .routes(routes!(get_revisions))
        .with_state(service)
}

fn map_op_err(err: DarkOpError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        DarkOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        DarkOpError::Internal(inner) => (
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

/// Non-sensitive Dark Room isolation diagnostics, model routing status, and policy settings.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "dark-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Non-sensitive Dark Room status and policy", body = DarkSummaryResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(State(service): State<DarkPluginService>) -> RouteResult<DarkSummaryResponse> {
    service.summary().await.map(Json).map_err(map_op_err)
}

/// Update Dark Room local-first routing and local model sampling parameters.
#[utoipa::path(
    post,
    path = "/config",
    tag = "dark-plugin",
    security(("bearer" = [])),
    request_body = DarkConfigUpdateRequest,
    responses(
        (status = 200, description = "Updated Dark Room routing policy", body = DarkConfigView),
        (status = 400, description = "Invalid configuration values", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<DarkPluginService>,
    Json(body): Json<DarkConfigUpdateRequest>,
) -> RouteResult<DarkConfigView> {
    validate_dto(&body)?;
    service
        .update_config(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// List non-sensitive Dark Room routing & sampling policy revisions.
#[utoipa::path(
    get,
    path = "/revisions",
    tag = "dark-plugin",
    security(("bearer" = [])),
    params(DarkRevisionsQuery),
    responses(
        (status = 200, description = "Dark Room policy revision history", body = DarkRevisionsResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_revisions(
    State(service): State<DarkPluginService>,
    Query(query): Query<DarkRevisionsQuery>,
) -> RouteResult<DarkRevisionsResponse> {
    validate_dto(&query)?;
    service
        .list_revisions(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}
