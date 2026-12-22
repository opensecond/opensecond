//! Typed `OpenApiRouter` HTTP endpoints mounted at `/api/onboarding/*`.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use garde::Validate as _;
use opensecond_api::error::ErrorBody;
use opensecond_api::onboarding::{
    OnboardingOpenStepResponse, OnboardingSeedResponse, OnboardingStateResponse,
    OnboardingStepActionRequest, OnboardingStepId,
};
use opensecond_plugin_sdk::PluginError;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::service::OnboardingService;

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: OnboardingService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_onboarding))
        .routes(routes!(post_seed))
        .routes(routes!(post_step_open))
        .routes(routes!(post_step_action))
        .routes(routes!(post_dismiss))
        .with_state(service)
}

fn map_plugin_err(err: PluginError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        PluginError::ToolInvalid(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        other => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody::new(other.to_string())),
        ),
    }
}

fn parse_step_id(raw: &str) -> Result<OnboardingStepId, (StatusCode, Json<ErrorBody>)> {
    OnboardingStepId::from_str_id(raw).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(ErrorBody::new(format!("unknown onboarding step '{raw}'"))),
        )
    })
}

/// Live 9-step onboarding checklist state and progress counts.
#[utoipa::path(
    get,
    path = "/api/onboarding",
    tag = "onboarding",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Live First Steps checklist state", body = OnboardingStateResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_onboarding(
    State(service): State<OnboardingService>,
) -> RouteResult<OnboardingStateResponse> {
    service.state().await.map(Json).map_err(map_plugin_err)
}

/// Idempotently seeds `# Main` with the initial onboarding greeting and `first_steps` block
/// strictly when `# Main` has zero messages.
#[utoipa::path(
    post,
    path = "/api/onboarding/seed",
    tag = "onboarding",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Seed result and current First Steps state", body = OnboardingSeedResponse),
        (status = 401, description = "Not a signed-in device", body = ErrorBody),
    )
)]
async fn post_seed(
    State(service): State<OnboardingService>,
) -> RouteResult<OnboardingSeedResponse> {
    service.seed().await.map(Json).map_err(map_plugin_err)
}

/// Opens a First Step in `# Main`, appending either a deterministic zero-LLM instant
/// `MessageBlock` reply or a deterministic guided prompt with `suggestedReplies`.
#[utoipa::path(
    post,
    path = "/api/onboarding/steps/{step_id}/open",
    tag = "onboarding",
    security(("bearer" = [])),
    params(
        ("step_id" = String, Path, description = "Canonical First Step identifier (e.g. `connect_apps`, `first_task`, `phone_app`)")
    ),
    responses(
        (status = 200, description = "Guided chat turn appended in `# Main` and updated state", body = OnboardingOpenStepResponse),
        (status = 401, description = "Not a signed-in device", body = ErrorBody),
        (status = 404, description = "Unknown onboarding step identifier", body = ErrorBody),
    )
)]
async fn post_step_open(
    State(service): State<OnboardingService>,
    Path(raw_step_id): Path<String>,
) -> RouteResult<OnboardingOpenStepResponse> {
    let step_id = parse_step_id(&raw_step_id)?;
    service
        .open_step(step_id)
        .await
        .map(Json)
        .map_err(map_plugin_err)
}

/// Applies an explicit step action (`ack`, `skip`, or `reset`). Live workspace readiness always
/// overrides a stored `skip` or `ack`.
#[utoipa::path(
    post,
    path = "/api/onboarding/steps/{step_id}",
    tag = "onboarding",
    security(("bearer" = [])),
    params(
        ("step_id" = String, Path, description = "Canonical First Step identifier")
    ),
    request_body = OnboardingStepActionRequest,
    responses(
        (status = 200, description = "Updated First Steps checklist state", body = OnboardingStateResponse),
        (status = 400, description = "Invalid action payload or `ack` requested for a live-gated step", body = ErrorBody),
        (status = 401, description = "Not a signed-in device", body = ErrorBody),
        (status = 404, description = "Unknown onboarding step identifier", body = ErrorBody),
    )
)]
async fn post_step_action(
    State(service): State<OnboardingService>,
    Path(raw_step_id): Path<String>,
    body: Result<Json<OnboardingStepActionRequest>, JsonRejection>,
) -> RouteResult<OnboardingStateResponse> {
    let step_id = parse_step_id(&raw_step_id)?;
    let Json(req) = body.map_err(|err| {
        (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(err.body_text())),
        )
    })?;
    req.validate().map_err(|err| {
        (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(err.to_string())),
        )
    })?;
    service
        .apply_step_action(step_id, req.action)
        .await
        .map(Json)
        .map_err(map_plugin_err)
}

/// Dismisses the First Steps onboarding checklist and halts future context-hook injection.
#[utoipa::path(
    post,
    path = "/api/onboarding/dismiss",
    tag = "onboarding",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Dismissed First Steps checklist state", body = OnboardingStateResponse),
        (status = 401, description = "Not a signed-in device", body = ErrorBody),
    )
)]
async fn post_dismiss(
    State(service): State<OnboardingService>,
) -> RouteResult<OnboardingStateResponse> {
    service.dismiss().await.map(Json).map_err(map_plugin_err)
}
