//! Typed `OpenApiRouter` HTTP endpoints mounted under `/api/plugins/perceive/*`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    PerceiveAnalyzeRequest, PerceiveAnalyzeResponse, PerceiveCalibrationReloadRequest,
    PerceiveCalibrationReloadResponse, PerceiveConfigUpdateRequest, PerceiveConfigView,
    PerceiveDecisionsQuery, PerceiveDecisionsResponse, PerceiveFeedbackRequest,
    PerceiveFeedbackResponse, PerceiveGrammarResponse, PerceiveProbeResponse,
    PerceiveSummaryResponse,
};
use crate::service::{PerceiveOpError, PerceiveService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: PerceiveService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(get_probe))
        .routes(routes!(post_config))
        .routes(routes!(post_calibration_reload))
        .routes(routes!(get_decisions))
        .routes(routes!(post_analyze))
        .routes(routes!(post_feedback))
        .routes(routes!(get_grammar))
        .with_state(service)
}

fn map_op_err(err: PerceiveOpError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        PerceiveOpError::NotFound(msg) => (StatusCode::NOT_FOUND, Json(ErrorBody::new(msg))),
        PerceiveOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        PerceiveOpError::ServiceUnavailable(msg) => {
            (StatusCode::SERVICE_UNAVAILABLE, Json(ErrorBody::new(msg)))
        }
        PerceiveOpError::Internal(inner) => (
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

/// Perceive plugin backend status, calibration thresholds, artifact SHA-256 status, and telemetry.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "perceive-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Perceive plugin status, calibration, and artifact verification summary", body = PerceiveSummaryResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(
    State(service): State<PerceiveService>,
) -> RouteResult<PerceiveSummaryResponse> {
    service.summary().await.map(Json).map_err(map_op_err)
}

/// Update Perceive backend mode, external manifest/calibration/GGUF paths, and hook toggles.
#[utoipa::path(
    post,
    path = "/config",
    tag = "perceive-plugin",
    security(("bearer" = [])),
    request_body = PerceiveConfigUpdateRequest,
    responses(
        (status = 200, description = "Updated Perceive configuration", body = PerceiveConfigView),
        (status = 400, description = "Invalid configuration values or insecure endpoint URL", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<PerceiveService>,
    Json(body): Json<PerceiveConfigUpdateRequest>,
) -> RouteResult<PerceiveConfigView> {
    validate_dto(&body)?;
    service
        .update_config(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// List recent persisted dual-track perception decisions (newest first).
#[utoipa::path(
    get,
    path = "/decisions",
    tag = "perceive-plugin",
    security(("bearer" = [])),
    params(PerceiveDecisionsQuery),
    responses(
        (status = 200, description = "Persisted dual-track perception decisions", body = PerceiveDecisionsResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_decisions(
    State(service): State<PerceiveService>,
    Query(query): Query<PerceiveDecisionsQuery>,
) -> RouteResult<PerceiveDecisionsResponse> {
    validate_dto(&query)?;
    service
        .list_decisions(query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Run an explicit dual-track perception evaluation through the configured Local or Hosted backend.
#[utoipa::path(
    post,
    path = "/analyze",
    tag = "perceive-plugin",
    security(("bearer" = [])),
    request_body = PerceiveAnalyzeRequest,
    responses(
        (status = 200, description = "Verified dual-track perception decision and fan-out summary", body = PerceiveAnalyzeResponse),
        (status = 400, description = "Invalid analysis request", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 503, description = "Perception backend is disabled or unreachable", body = ErrorBody),
    )
)]
async fn post_analyze(
    State(service): State<PerceiveService>,
    Json(body): Json<PerceiveAnalyzeRequest>,
) -> RouteResult<PerceiveAnalyzeResponse> {
    validate_dto(&body)?;
    service.analyze(body).await.map(Json).map_err(map_op_err)
}

/// Record operator outcome feedback to update the scope's online Platt calibrator.
#[utoipa::path(
    post,
    path = "/feedback",
    tag = "perceive-plugin",
    security(("bearer" = [])),
    request_body = PerceiveFeedbackRequest,
    responses(
        (status = 200, description = "Updated online Platt calibration parameters", body = PerceiveFeedbackResponse),
        (status = 400, description = "Invalid feedback request", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Referenced decision_id not found in retained scope history", body = ErrorBody),
    )
)]
async fn post_feedback(
    State(service): State<PerceiveService>,
    Json(body): Json<PerceiveFeedbackRequest>,
) -> RouteResult<PerceiveFeedbackResponse> {
    validate_dto(&body)?;
    service
        .record_feedback(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Export the canonical `llama.cpp` GBNF grammar and Draft 2020-12 JSON Schema for Perceive.
#[utoipa::path(
    get,
    path = "/grammar",
    tag = "perceive-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Canonical GBNF grammar and Draft 2020-12 JSON Schema", body = PerceiveGrammarResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_grammar(State(_service): State<PerceiveService>) -> Json<PerceiveGrammarResponse> {
    Json(PerceiveService::grammar_payload())
}

/// Probe live Perceive backend readiness, calibration state, and grounding activation.
#[utoipa::path(
    get,
    path = "/probe",
    tag = "perceive-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Live Perceive backend readiness probe", body = PerceiveProbeResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_probe(State(service): State<PerceiveService>) -> RouteResult<PerceiveProbeResponse> {
    service.probe().await.map(Json).map_err(map_op_err)
}

/// Reload and verify external Perceive `manifest.json`, `calibration.json`, and `GGUF` `SHA-256`
/// artifacts without clobbering active calibration on error.
#[utoipa::path(
    post,
    path = "/calibration/reload",
    tag = "perceive-plugin",
    security(("bearer" = [])),
    request_body = PerceiveCalibrationReloadRequest,
    responses(
        (status = 200, description = "Reloaded and verified Perceive calibration artifacts", body = PerceiveCalibrationReloadResponse),
        (status = 400, description = "Invalid artifact path, malformed JSON, or SHA-256 checksum mismatch", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_calibration_reload(
    State(service): State<PerceiveService>,
    Json(body): Json<PerceiveCalibrationReloadRequest>,
) -> RouteResult<PerceiveCalibrationReloadResponse> {
    validate_dto(&body)?;
    service
        .reload_calibration(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}
