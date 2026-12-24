//! Typed `OpenApiRouter` HTTP endpoints mounted under `/api/plugins/ops/*`.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::ids::MessageId;
use opensecond_api::ops::{
    CreateOpsReportRequest, CreateOpsReportResponse, OpsConfigResponse, OpsConfigUpdateRequest,
    OpsReportConflictBody, OpsReportListQuery, OpsReportListResponse, OpsReportPreviewResponse,
    UpdateOpsReportStatusRequest, UpdateOpsReportStatusResponse,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::OpsPluginState;
use crate::service::{OpsReportService, OpsServiceError};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(state: OpsPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_config, put_config))
        .routes(routes!(preview_report))
        .routes(routes!(list_reports, create_report))
        .routes(routes!(update_report_status))
        .with_state(state)
}

fn require_service(
    state: &OpsPluginState,
) -> Result<OpsReportService, (StatusCode, Json<ErrorBody>)> {
    state.service().ok_or_else(|| {
        tracing::error!("ops plugin route called before initialization");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody::new("Report to Ops is not initialized.")),
        )
    })
}

fn map_err(err: OpsServiceError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        OpsServiceError::Forbidden(msg) => (StatusCode::FORBIDDEN, Json(ErrorBody::new(msg))),
        OpsServiceError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        OpsServiceError::NotFound(msg) => (StatusCode::NOT_FOUND, Json(ErrorBody::new(msg))),
        OpsServiceError::Conflict { code, message }
        | OpsServiceError::ConflictWithMismatch { code, message, .. } => (
            StatusCode::CONFLICT,
            Json(ErrorBody::with_code(message, code)),
        ),
        OpsServiceError::Internal(msg) => {
            tracing::error!(error = %msg, "ops plugin request failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorBody::new("Something went wrong on the server.")),
            )
        }
    }
}

fn map_create_err(err: OpsServiceError) -> Response {
    match err {
        OpsServiceError::ConflictWithMismatch {
            code,
            message,
            mismatch,
        } => (
            StatusCode::CONFLICT,
            Json(OpsReportConflictBody {
                error: message,
                code: code.to_owned(),
                mismatch: Some(*mismatch),
            }),
        )
            .into_response(),
        OpsServiceError::Conflict { code, message } => (
            StatusCode::CONFLICT,
            Json(OpsReportConflictBody {
                error: message,
                code: code.to_owned(),
                mismatch: None,
            }),
        )
            .into_response(),
        other => map_err(other).into_response(),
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

fn parse_positive_id(
    path: &Result<Path<i64>, PathRejection>,
    label: &str,
) -> Result<i64, (StatusCode, Json<ErrorBody>)> {
    let Ok(Path(id)) = path else {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(format!(
                "{label} must be a positive number."
            ))),
        ));
    };
    if *id <= 0 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(format!(
                "{label} must be a positive number."
            ))),
        ));
    }
    Ok(*id)
}

/// Returns the configured or auto-discovered `#ops` channel target.
#[utoipa::path(
    get,
    path = "/config",
    tag = "ops",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Resolved Ops channel configuration", body = OpsConfigResponse),
        (status = 401, description = "Owner device session required", body = ErrorBody),
        (status = 403, description = "Execution tokens are forbidden", body = ErrorBody),
    )
)]
async fn get_config(State(state): State<OpsPluginState>) -> RouteResult<OpsConfigResponse> {
    let service = require_service(&state)?;
    service.get_config().await.map(Json).map_err(map_err)
}

/// Sets or clears the explicit `#ops` destination room id.
#[utoipa::path(
    put,
    path = "/config",
    tag = "ops",
    security(("bearer" = [])),
    request_body = OpsConfigUpdateRequest,
    responses(
        (status = 200, description = "Updated Ops channel configuration", body = OpsConfigResponse),
        (status = 400, description = "Invalid or archived target room", body = ErrorBody),
        (status = 401, description = "Owner device session required", body = ErrorBody),
        (status = 403, description = "Family rooms or execution tokens are forbidden", body = ErrorBody),
    )
)]
async fn put_config(
    State(state): State<OpsPluginState>,
    Json(body): Json<OpsConfigUpdateRequest>,
) -> RouteResult<OpsConfigResponse> {
    validate_dto(&body)?;
    let service = require_service(&state)?;
    service.set_config(body).await.map(Json).map_err(map_err)
}

/// Previews the exact server-redacted payload that will be attached when reporting `message_id`.
#[utoipa::path(
    get,
    path = "/preview/{message_id}",
    tag = "ops",
    security(("bearer" = [])),
    params(("message_id" = i64, Path, description = "Message id to inspect")),
    responses(
        (status = 200, description = "Exact redacted forensics preview and digest", body = OpsReportPreviewResponse),
        (status = 400, description = "Invalid message id, missing Ops channel, or incident card recursion", body = ErrorBody),
        (status = 401, description = "Owner device session required", body = ErrorBody),
        (status = 403, description = "Family/dark rooms or execution tokens are forbidden", body = ErrorBody),
        (status = 404, description = "Message not found", body = ErrorBody),
    )
)]
async fn preview_report(
    State(state): State<OpsPluginState>,
    path: Result<Path<i64>, PathRejection>,
) -> RouteResult<OpsReportPreviewResponse> {
    let message_id = MessageId::new(parse_positive_id(&path, "Message id")?);
    let service = require_service(&state)?;
    service.preview(message_id).await.map(Json).map_err(map_err)
}

/// Submits a message to `#ops` with server-side forensics and attaches a quiet receipt pill.
#[utoipa::path(
    post,
    path = "/reports",
    tag = "ops",
    security(("bearer" = [])),
    request_body = CreateOpsReportRequest,
    responses(
        (status = 200, description = "Created or deduplicated incident report", body = CreateOpsReportResponse),
        (status = 400, description = "Invalid payload, missing Ops channel, or incident card recursion", body = ErrorBody),
        (status = 401, description = "Owner device session required", body = ErrorBody),
        (status = 403, description = "Family/dark rooms or execution tokens are forbidden", body = ErrorBody),
        (status = 404, description = "Message not found", body = ErrorBody),
        (status = 409, description = "Preview digest/version mismatch (with redacted payload), duplicate in progress, or unresolved previousReportId", body = OpsReportConflictBody),
    )
)]
async fn create_report(
    State(state): State<OpsPluginState>,
    Json(body): Json<CreateOpsReportRequest>,
) -> Response {
    if let Err(err) = validate_dto(&body) {
        return err.into_response();
    }
    let service = match require_service(&state) {
        Ok(service) => service,
        Err(err) => return err.into_response(),
    };
    match service.create_report(body).await {
        Ok(created) => (StatusCode::OK, Json(created)).into_response(),
        Err(err) => map_create_err(err),
    }
}

/// Transitions an incident report forward (`open -> investigating -> resolved`), atomically
/// updating both the `#ops` card and the source message receipt pill.
#[utoipa::path(
    patch,
    path = "/reports/{report_id}",
    tag = "ops",
    security(("bearer" = [])),
    params(("report_id" = i64, Path, description = "Incident report id")),
    request_body = UpdateOpsReportStatusRequest,
    responses(
        (status = 200, description = "Updated incident report and receipt", body = UpdateOpsReportStatusResponse),
        (status = 400, description = "Invalid report id or payload", body = ErrorBody),
        (status = 401, description = "Owner device session required", body = ErrorBody),
        (status = 403, description = "Execution tokens are forbidden", body = ErrorBody),
        (status = 404, description = "Incident report not found", body = ErrorBody),
        (status = 409, description = "Invalid backwards or duplicate status transition", body = ErrorBody),
    )
)]
async fn update_report_status(
    State(state): State<OpsPluginState>,
    path: Result<Path<i64>, PathRejection>,
    Json(body): Json<UpdateOpsReportStatusRequest>,
) -> RouteResult<UpdateOpsReportStatusResponse> {
    let report_id = parse_positive_id(&path, "Report id")?;
    validate_dto(&body)?;
    let service = require_service(&state)?;
    service
        .update_status(report_id, body)
        .await
        .map(Json)
        .map_err(map_err)
}

/// Lists previously submitted incident reports, newest first.
#[utoipa::path(
    get,
    path = "/reports",
    tag = "ops",
    security(("bearer" = [])),
    params(OpsReportListQuery),
    responses(
        (status = 200, description = "Stored incident reports", body = OpsReportListResponse),
        (status = 401, description = "Owner device session required", body = ErrorBody),
        (status = 403, description = "Execution tokens are forbidden", body = ErrorBody),
    )
)]
async fn list_reports(
    State(state): State<OpsPluginState>,
    Query(query): Query<OpsReportListQuery>,
) -> RouteResult<OpsReportListResponse> {
    let service = require_service(&state)?;
    service.list_reports(query).await.map(Json).map_err(map_err)
}
