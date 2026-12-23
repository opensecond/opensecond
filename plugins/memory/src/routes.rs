//! Typed `OpenApiRouter` HTTP endpoints for Memory:
//! - Plugin endpoints under `/api/plugins/memory/*`
//! - Core memory endpoints at `GET /api/facts`, `GET /api/facts/forget`, and `GET /api/memory/export`

use std::sync::{Arc, OnceLock};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::facts::{
    FactsPage, ForgetPreview, Lesson as ApiLesson, RecordPiece, Trial as TrialRule,
};
use opensecond_api::ids::{LessonId, TrialId};
use opensecond_core::SpaceId;
use opensecond_core::memory::learning::{Lesson, Trial};
use opensecond_plugin_sdk::timestamp_to_api;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::MemoryRuntime;
use crate::dto::{
    MemoryConceptLinkView, MemoryConfigUpdateRequest, MemoryConfigView,
    MemoryConflictResolveRequest, MemoryCueActionRequest, MemoryGraphLinkRequest, MemoryGraphQuery,
    MemoryGraphResponse, MemoryGroundingQuery, MemoryGroundingResponse, MemoryObservationsQuery,
    MemoryObservationsResponse, MemoryProfileQuery, MemoryProfileResponse,
    MemoryRecallSearchRequest, MemoryRecallSearchResponse, MemoryRetentionQuery,
    MemoryRetentionResponse, MemoryRetentionReviewRequest, MemoryRetentionReviewResponse,
    MemoryRevisionReceiptView, MemoryRevisionsQuery, MemoryRevisionsResponse,
    MemorySummaryResponse,
};
use crate::fact_service::FactError;
use crate::recall_service::RecallError;
use crate::service::{MemoryOpError, MemoryService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn plugin_router(service: MemoryService) -> OpenApiRouter<()> {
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
        .routes(routes!(get_graph))
        .routes(routes!(post_graph_links))
        .routes(routes!(get_retention))
        .routes(routes!(post_retention_review))
        .with_state(service)
}

pub(crate) fn public_router(runtime: Arc<OnceLock<MemoryRuntime>>) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(facts))
        .routes(routes!(forget_preview))
        .routes(routes!(export))
        .with_state(runtime)
}

fn require_runtime(runtime: &OnceLock<MemoryRuntime>) -> Result<&MemoryRuntime, Box<Response>> {
    runtime.get().ok_or_else(|| {
        Box::new(
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorBody::new("Something went wrong on the server.")),
            )
                .into_response(),
        )
    })
}

fn server_error(error: impl std::fmt::Display, context: &'static str) -> Response {
    tracing::error!(%error, "{context}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

fn refused(error: String) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ErrorBody {
            ok: Some(false),
            ..ErrorBody::new(error)
        }),
    )
        .into_response()
}

fn lesson_to_api(lesson: Lesson) -> ApiLesson {
    ApiLesson {
        id: LessonId::new(lesson.id),
        text: lesson.text,
        at: timestamp_to_api(lesson.at),
    }
}

fn trial_to_api(trial: Trial) -> TrialRule {
    TrialRule {
        id: TrialId::new(trial.id),
        text: trial.text,
        at: timestamp_to_api(trial.at),
        ends: timestamp_to_api(trial.ends),
        said: trial.said,
        lesson: trial.lesson_to_owner,
    }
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

/// Inspect the Space-partitioned `ConceptGraph` nodes and typed relationship links.
#[utoipa::path(
    get,
    path = "/graph",
    tag = "memory-plugin",
    security(("bearer" = [])),
    params(MemoryGraphQuery),
    responses(
        (status = 200, description = "Space-scoped ConceptGraph nodes and links", body = MemoryGraphResponse),
        (status = 400, description = "Invalid graph query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Requested center concept was not found in scope", body = ErrorBody),
    )
)]
async fn get_graph(
    State(service): State<MemoryService>,
    Query(query): Query<MemoryGraphQuery>,
) -> RouteResult<MemoryGraphResponse> {
    validate_dto(&query)?;
    service
        .concept_graph(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Create or update a Space-scoped typed `ConceptGraph` relationship link.
#[utoipa::path(
    post,
    path = "/graph/links",
    tag = "memory-plugin",
    security(("bearer" = [])),
    request_body = MemoryGraphLinkRequest,
    responses(
        (status = 200, description = "Upserted ConceptGraph link", body = MemoryConceptLinkView),
        (status = 400, description = "Invalid link payload or cross-Space partition mismatch", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Referenced concept not found and no creation title supplied", body = ErrorBody),
    )
)]
async fn post_graph_links(
    State(service): State<MemoryService>,
    Json(body): Json<MemoryGraphLinkRequest>,
) -> RouteResult<MemoryConceptLinkView> {
    validate_dto(&body)?;
    service
        .upsert_concept_link(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Inspect live FSRS-5 memory retention states and decaying or below-threshold items.
#[utoipa::path(
    get,
    path = "/retention",
    tag = "memory-plugin",
    security(("bearer" = [])),
    params(MemoryRetentionQuery),
    responses(
        (status = 200, description = "FSRS-5 retention states evaluated at current time", body = MemoryRetentionResponse),
        (status = 400, description = "Invalid query parameter or unknown health band", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_retention(
    State(service): State<MemoryService>,
    Query(query): Query<MemoryRetentionQuery>,
) -> RouteResult<MemoryRetentionResponse> {
    validate_dto(&query)?;
    service
        .list_retention(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Record an FSRS-5 review outcome (`boost`, `easy`, `good`, `hard`, `again`, `ignore`) for a tracked item.
#[utoipa::path(
    post,
    path = "/retention/{item_id}/review",
    tag = "memory-plugin",
    security(("bearer" = [])),
    params(
        ("item_id" = String, Path, description = "Tracked retention item id (URL-encode slashes or use ':' separator)")
    ),
    request_body = MemoryRetentionReviewRequest,
    responses(
        (status = 200, description = "Updated FSRS-5 stability, retrievability, and threshold state", body = MemoryRetentionReviewResponse),
        (status = 400, description = "Blank item id, unknown outcome, or invalid priority floor", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Target retention item not found in scope", body = ErrorBody),
    )
)]
async fn post_retention_review(
    State(service): State<MemoryService>,
    Path(item_id): Path<String>,
    Json(body): Json<MemoryRetentionReviewRequest>,
) -> RouteResult<MemoryRetentionReviewResponse> {
    let trimmed_id = item_id.trim().to_owned();
    if trimmed_id.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("item_id cannot be blank")),
        ));
    }
    validate_dto(&body)?;
    service
        .review_retention(&trimmed_id, body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// `GET /api/facts`'s optional partition filter.
#[derive(Debug, Default, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
struct FactsQuery {
    /// Only facts visible in this ADR 0045 Space (plus globally shared facts).
    #[serde(default)]
    space_id: Option<i64>,
}

/// Every fact, most recently changed first, with the standing rules and the rules on trial.
#[utoipa::path(
    get,
    path = "/api/facts",
    tag = "memory",
    params(FactsQuery),
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The facts and rules", body = FactsPage),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn facts(
    State(runtime): State<Arc<OnceLock<MemoryRuntime>>>,
    Query(query): Query<FactsQuery>,
) -> Response {
    let runtime = match require_runtime(&runtime) {
        Ok(rt) => rt,
        Err(resp) => return *resp,
    };
    let space = query.space_id.filter(|&id| id >= 1).map(SpaceId::new);
    let facts = match runtime.facts.facts_in_space(None, space).await {
        Ok(facts) => facts,
        Err(error) => return server_error(error, "failed reading facts"),
    };
    let lessons = match runtime.learning.lessons().await {
        Ok(lessons) => lessons,
        Err(error) => return server_error(error, "failed reading lessons"),
    };
    let trials = match runtime.learning.trials().await {
        Ok(trials) => trials,
        Err(error) => return server_error(error, "failed reading trials"),
    };
    Json(FactsPage {
        facts: facts
            .into_iter()
            .map(|fact| runtime.facts.enrich_fact(fact))
            .collect(),
        lessons: lessons.into_iter().map(lesson_to_api).collect(),
        trials: trials.into_iter().map(trial_to_api).collect(),
    })
    .into_response()
}

/// `GET /api/facts/forget`'s query.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct ForgetQuery {
    /// The fact's id (`health/blood-test`).
    id: String,
}

/// What "Forget everywhere" would take out with a fact: the fact, and the pieces of the record
/// (chat, sessions, voice notes, notes, tasks) that say it. Nothing is changed; `factForget` (or
/// `factDrop`, for every piece listed) forgets.
#[utoipa::path(
    get,
    path = "/api/facts/forget",
    tag = "memory",
    params(ForgetQuery),
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The fact and the pieces that say it", body = ForgetPreview),
        (status = 400, description = "There is no such fact", body = ErrorBody),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn forget_preview(
    State(runtime): State<Arc<OnceLock<MemoryRuntime>>>,
    Query(query): Query<ForgetQuery>,
) -> Response {
    let runtime = match require_runtime(&runtime) {
        Ok(rt) => rt,
        Err(resp) => return *resp,
    };
    let facts = match runtime.facts.facts(None).await {
        Ok(facts) => facts,
        Err(error) => return server_error(error, "failed reading facts"),
    };
    let Some(fact) = facts.into_iter().find(|fact| fact.id == query.id) else {
        return refused(format!("no fact {}", query.id));
    };
    let pieces = match runtime.recall.saying(&fact.id).await {
        Ok(pieces) => pieces,
        Err(RecallError::Facts(FactError::Refused(why))) => return refused(why),
        Err(error) => return server_error(error, "failed computing forget preview"),
    };
    Json(ForgetPreview {
        fact: runtime.facts.enrich_fact(fact),
        pieces: pieces
            .into_iter()
            .map(|doc| RecordPiece {
                id: doc.id,
                source: doc.source,
                title: doc.title,
                text: opensecond_core::memory::cut(&doc.text, 600).to_owned(),
                place: doc.place,
                at: doc.at.map(timestamp_to_api),
            })
            .collect(),
    })
    .into_response()
}

/// Everything the assistant keeps about the person, as one zip: `context/` (one markdown file per
/// fact, the profile, the tombstones of what was forgotten) and `memory.json` (the quick notes and
/// diary, the corrections, the standing rules and the rules on trial). Only a signed-in device
/// gets it, in either auth mode.
#[utoipa::path(
    get,
    path = "/api/memory/export",
    tag = "memory",
    security(("bearer" = [])),
    responses(
        (
            status = 200,
            description = "The zip",
            content_type = "application/zip",
            body = Vec<u8>,
            headers(("content-disposition" = String, description = "attachment, with the \
                file's name: opensecond-memory-<UTC day>.zip"))
        ),
        (
            status = 401,
            description = "No signed-in device (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
async fn export(State(runtime): State<Arc<OnceLock<MemoryRuntime>>>) -> Response {
    let runtime = match require_runtime(&runtime) {
        Ok(rt) => rt,
        Err(resp) => return *resp,
    };
    let notes = match runtime.export_notes.list_notes_json().await {
        Ok(notes) => notes,
        Err(error) => return server_error(error, "failed reading notes for export"),
    };
    let corrections = match runtime.learning.corrections(36_500).await {
        Ok(rows) => rows,
        Err(error) => return server_error(error, "failed reading corrections for export"),
    };
    let lessons = match runtime.learning.lessons().await {
        Ok(rows) => rows,
        Err(error) => return server_error(error, "failed reading lessons for export"),
    };
    let trials = match runtime.learning.trials().await {
        Ok(rows) => rows,
        Err(error) => return server_error(error, "failed reading trials for export"),
    };
    let memory = serde_json::json!({
        "notes": notes,
        "corrections": corrections
            .into_iter()
            .map(|correction| serde_json::json!({
                "id": correction.id,
                "at": opensecond_core::memory::iso(correction.at),
                "said": correction.said,
                "wrong": correction.wrong,
                "lesson": correction.lesson,
                "lessonToOwner": correction.lesson_to_owner,
                "source": correction.source,
            }))
            .collect::<Vec<_>>(),
        "lessons": lessons.into_iter().map(lesson_to_api).collect::<Vec<_>>(),
        "trials": trials.into_iter().map(trial_to_api).collect::<Vec<_>>(),
    });
    let folder = runtime.facts.folder().to_path_buf();
    let zip = match tokio::task::spawn_blocking(move || crate::export::zip(&folder, &memory)).await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => return server_error(error, "the memory export failed"),
        Err(error) => return server_error(error, "the memory export task panicked"),
    };
    let day = opensecond_core::memory::cut(&opensecond_core::memory::iso(runtime.facts.now()), 10)
        .to_owned();
    let disposition = format!("attachment; filename=\"opensecond-memory-{day}.zip\"");
    let Ok(header_val) = HeaderValue::from_str(&disposition) else {
        return server_error("invalid content-disposition", "the memory export failed");
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_DISPOSITION, header_val)
        .body(axum::body::Body::from(zip))
        .unwrap_or_else(|error| server_error(error, "the memory export response failed"))
}
