//! Typed `OpenApiRouter` HTTP endpoints mounted under `/api/plugins/memory/*`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    MemoryConfigUpdateRequest, MemoryConfigView, MemoryConflictResolveRequest,
    MemoryCueActionRequest, MemoryGroundingQuery, MemoryGroundingResponse, MemoryObservationsQuery,
    MemoryObservationsResponse, MemoryProfileQuery, MemoryProfileResponse,
    MemoryRecallSearchRequest, MemoryRecallSearchResponse, MemoryRevisionReceiptView,
    MemoryRevisionsQuery, MemoryRevisionsResponse, MemorySummaryResponse,
};
use crate::service::{MemoryOpError, MemoryService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: MemoryService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(get_profile))
        .routes(routes!(post_search))
        .routes(routes!(post_config))
        .routes(routes!(post_cues))
        .routes(routes!(get_observations))
        .routes(routes!(get_grounding))
        .routes(routes!(get_revisions))
        .routes(routes!(post_resolve_conflict))
        .with_state(service)
}

fn map_op_err(err: MemoryOpError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        MemoryOpError::NotFound(msg) => (StatusCode::NOT_FOUND, Json(ErrorBody::new(msg))),
        MemoryOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        MemoryOpError::Internal(inner) => (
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

/// Workspace-wide Memory status, configuration, facts/learning/recall telemetry, profile
/// preview, curated cues, and recent hook observations.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "memory-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Memory plugin status and summary", body = MemorySummaryResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(State(service): State<MemoryService>) -> RouteResult<MemorySummaryResponse> {
    service.summary().await.map(Json).map_err(map_op_err)
}

/// Synthesize the prompt profile (plus optional project slice) from live confirmed facts.
#[utoipa::path(
    get,
    path = "/profile",
    tag = "memory-plugin",
    security(("bearer" = [])),
    params(MemoryProfileQuery),
    responses(
        (status = 200, description = "Synthesized memory profile", body = MemoryProfileResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_profile(
    State(service): State<MemoryService>,
    Query(query): Query<MemoryProfileQuery>,
) -> RouteResult<MemoryProfileResponse> {
    validate_dto(&query)?;
    service
        .profile_view(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Search the hybrid recall index (FTS5 + embeddings) with source and date filters.
#[utoipa::path(
    post,
    path = "/search",
    tag = "memory-plugin",
    security(("bearer" = [])),
    request_body = MemoryRecallSearchRequest,
    responses(
        (status = 200, description = "Hybrid recall search results", body = MemoryRecallSearchResponse),
        (status = 400, description = "Invalid search request", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_search(
    State(service): State<MemoryService>,
    Json(body): Json<MemoryRecallSearchRequest>,
) -> RouteResult<MemoryRecallSearchResponse> {
    validate_dto(&body)?;
    service
        .search_recall(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Update Memory plugin hooks, auto-matching switches, and turn-context token ceiling.
#[utoipa::path(
    post,
    path = "/config",
    tag = "memory-plugin",
    security(("bearer" = [])),
    request_body = MemoryConfigUpdateRequest,
    responses(
        (status = 200, description = "Updated Memory configuration", body = MemoryConfigView),
        (status = 400, description = "Invalid configuration values", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<MemoryService>,
    Json(body): Json<MemoryConfigUpdateRequest>,
) -> RouteResult<MemoryConfigView> {
    validate_dto(&body)?;
    service
        .update_config(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Create, update, or delete a curated turn-context memory cue.
#[utoipa::path(
    post,
    path = "/cues",
    tag = "memory-plugin",
    security(("bearer" = [])),
    request_body = MemoryCueActionRequest,
    responses(
        (status = 200, description = "Updated Memory summary after cue mutation", body = MemorySummaryResponse),
        (status = 400, description = "Invalid cue payload or action", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Target memory cue not found", body = ErrorBody),
    )
)]
async fn post_cues(
    State(service): State<MemoryService>,
    Json(body): Json<MemoryCueActionRequest>,
) -> RouteResult<MemorySummaryResponse> {
    validate_dto(&body)?;
    service.mutate_cue(body).await.map(Json).map_err(map_op_err)
}

/// Inspect recent turn, learning, task, and signal observations recorded by Memory hooks.
#[utoipa::path(
    get,
    path = "/observations",
    tag = "memory-plugin",
    security(("bearer" = [])),
    params(MemoryObservationsQuery),
    responses(
        (status = 200, description = "Persisted memory hook observations", body = MemoryObservationsResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_observations(
    State(service): State<MemoryService>,
    Query(query): Query<MemoryObservationsQuery>,
) -> RouteResult<MemoryObservationsResponse> {
    validate_dto(&query)?;
    service
        .list_observations(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Inspect grounding provenance receipts (`opensecond-ground`) with optional fact or status filters.
#[utoipa::path(
    get,
    path = "/grounding",
    tag = "memory-plugin",
    security(("bearer" = [])),
    params(MemoryGroundingQuery),
    responses(
        (status = 200, description = "Persisted grounding provenance receipts", body = MemoryGroundingResponse),
        (status = 400, description = "Invalid query parameter or unknown grounding status", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_grounding(
    State(service): State<MemoryService>,
    Query(query): Query<MemoryGroundingQuery>,
) -> RouteResult<MemoryGroundingResponse> {
    validate_dto(&query)?;
    service
        .list_grounding(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Inspect belief-revision / supersession audit receipts and currently open conflicts (`opensecond-revision`).
#[utoipa::path(
    get,
    path = "/revisions",
    tag = "memory-plugin",
    security(("bearer" = [])),
    params(MemoryRevisionsQuery),
    responses(
        (status = 200, description = "Revision receipts and open conflicts", body = MemoryRevisionsResponse),
        (status = 400, description = "Invalid query parameter or unknown revision outcome", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_revisions(
    State(service): State<MemoryService>,
    Query(query): Query<MemoryRevisionsQuery>,
) -> RouteResult<MemoryRevisionsResponse> {
    validate_dto(&query)?;
    service
        .list_revisions(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Adjudicate an open memory belief conflict in favor of one contending claim.
#[utoipa::path(
    post,
    path = "/conflicts/resolve",
    tag = "memory-plugin",
    security(("bearer" = [])),
    request_body = MemoryConflictResolveRequest,
    responses(
        (status = 200, description = "Conflict resolved and revision receipt recorded", body = MemoryRevisionReceiptView),
        (status = 400, description = "Invalid conflict resolution payload or non-contending claim", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Target conflict identifier not found", body = ErrorBody),
    )
)]
async fn post_resolve_conflict(
    State(service): State<MemoryService>,
    Json(body): Json<MemoryConflictResolveRequest>,
) -> RouteResult<MemoryRevisionReceiptView> {
    validate_dto(&body)?;
    service
        .resolve_conflict(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}
