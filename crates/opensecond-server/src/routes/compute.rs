//! Compute routing routes (`/api/compute/*`, `/api/spaces/{id}/compute`, `/api/agents/{id}/brain`).
//! Every route requires a signed-in device (`401`) and uses `OpenAPI` path metadata (`tag = "compute"`).

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::compute::{
    AgentBrainView, AgentBrainWrite, ComputePoliciesPage, ComputePolicyView, ComputePolicyWrite,
    ComputePreviewRequest, ComputePreviewResponse, SpaceComputeView, SpaceComputeWrite,
};
use opensecond_api::error::ErrorBody;
use opensecond_core::compute::RoutingError;
use opensecond_core::{RoomId, SpaceId};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::compute::{ComputeError, code};
use crate::services::continuation::{StartAfreshError, start_afresh_room};

/// Lists all ordered cross-provider compute policies (`GET /api/compute/policies`).
#[utoipa::path(
    get,
    path = "/api/compute/policies",
    tag = "compute",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "All configured compute policies", body = ComputePoliciesPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn list_policies(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    match app.compute().list_policies().await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&error),
    }
}

/// Creates a new compute fallback policy (`POST /api/compute/policies`).
#[utoipa::path(
    post,
    path = "/api/compute/policies",
    tag = "compute",
    security(("bearer" = [])),
    request_body = ComputePolicyWrite,
    responses(
        (status = 201, description = "Created compute policy", body = ComputePolicyView),
        (status = 400, description = "Invalid compute policy payload", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 409, description = "Compute policy id already exists", body = ErrorBody),
    )
)]
pub(super) async fn create_policy(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<ComputePolicyWrite>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let write = match body {
        Ok(Valid(write)) => write,
        Err(error) => return error.into_response(),
    };
    match app.compute().create_policy(&write).await {
        Ok(policy) => (StatusCode::CREATED, Json(policy)).into_response(),
        Err(error) => failure(&error),
    }
}

/// Creates or replaces a compute fallback policy by id (`PUT /api/compute/policies/{id}`).
#[utoipa::path(
    put,
    path = "/api/compute/policies/{id}",
    tag = "compute",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Compute policy id")),
    request_body = ComputePolicyWrite,
    responses(
        (status = 200, description = "Updated compute policy", body = ComputePolicyView),
        (status = 400, description = "Invalid policy id or tiers", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn upsert_policy(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<Valid<ComputePolicyWrite>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, None, "No such route.");
    };
    let write = match body {
        Ok(Valid(write)) => write,
        Err(error) => return error.into_response(),
    };
    match app.compute().upsert_policy(&id, &write).await {
        Ok(policy) => Json(policy).into_response(),
        Err(error) => failure(&error),
    }
}

/// Removes a compute fallback policy when unreferenced (`DELETE /api/compute/policies/{id}`).
#[utoipa::path(
    delete,
    path = "/api/compute/policies/{id}",
    tag = "compute",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Compute policy id")),
    responses(
        (status = 204, description = "Deleted compute policy"),
        (status = 400, description = "Invalid compute policy id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such compute policy", body = ErrorBody),
        (status = 409, description = "Compute policy is referenced (`policy_in_use`)", body = ErrorBody),
    )
)]
pub(super) async fn delete_policy(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, None, "No such route.");
    };
    match app.compute().delete_policy(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(&error),
    }
}

/// Reads explicit compute grants and worker profile policies for a Space (`GET /api/spaces/{id}/compute`).
#[utoipa::path(
    get,
    path = "/api/spaces/{id}/compute",
    tag = "compute",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Space id")),
    responses(
        (status = 200, description = "Space compute configuration", body = SpaceComputeView),
        (status = 400, description = "Invalid Space id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such Space", body = ErrorBody),
    )
)]
pub(super) async fn get_space_compute(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(space_id) = parse_space(path) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            None,
            "A Space id must be a positive integer.",
        );
    };
    match app.compute().get_space_compute(space_id).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Updates explicit compute grants and worker profile policies for a Space (`PUT /api/spaces/{id}/compute`).
#[utoipa::path(
    put,
    path = "/api/spaces/{id}/compute",
    tag = "compute",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Space id")),
    request_body = SpaceComputeWrite,
    responses(
        (status = 200, description = "Updated Space compute configuration", body = SpaceComputeView),
        (status = 400, description = "Invalid Space id, wildcard grant, or unknown provider instance", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 403, description = "Provider instance is denied to this Space (`space_compute_denied`)", body = ErrorBody),
        (status = 404, description = "No such Space or compute policy", body = ErrorBody),
    )
)]
pub(super) async fn set_space_compute(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<Valid<SpaceComputeWrite>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(space_id) = parse_space(path) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            None,
            "A Space id must be a positive integer.",
        );
    };
    let write = match body {
        Ok(Valid(write)) => write,
        Err(error) => return error.into_response(),
    };
    match app.compute().set_space_compute(space_id, &write).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Reads an agent's persistent Brain compute binding (`GET /api/agents/{id}/brain`).
#[utoipa::path(
    get,
    path = "/api/agents/{id}/brain",
    tag = "compute",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Agent id")),
    responses(
        (status = 200, description = "Agent Brain compute binding", body = AgentBrainView),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn get_agent_brain(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(agent_id)) = path else {
        return refusal(StatusCode::NOT_FOUND, None, "No such agent.");
    };
    match app.compute().get_agent_brain(&agent_id).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Updates an agent's persistent Brain compute binding (`PUT /api/agents/{id}/brain`).
#[utoipa::path(
    put,
    path = "/api/agents/{id}/brain",
    tag = "compute",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Agent id")),
    request_body = AgentBrainWrite,
    responses(
        (status = 200, description = "Updated Agent Brain compute binding", body = AgentBrainView),
        (status = 400, description = "Invalid Brain configuration", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 403, description = "Target lacks grant in agent home Space (`space_compute_denied`)", body = ErrorBody),
        (status = 404, description = "No such agent or compute policy", body = ErrorBody),
    )
)]
pub(super) async fn set_agent_brain(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<Valid<AgentBrainWrite>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(agent_id)) = path else {
        return refusal(StatusCode::NOT_FOUND, None, "No such agent.");
    };
    let write = match body {
        Ok(Valid(write)) => write,
        Err(error) => return error.into_response(),
    };
    match app.compute().set_agent_brain(&agent_id, &write).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Dry-run simulation of `select_compute` and `decide_swarm_mode` (`POST /api/compute/preview`).
#[utoipa::path(
    post,
    path = "/api/compute/preview",
    tag = "compute",
    security(("bearer" = [])),
    request_body = ComputePreviewRequest,
    responses(
        (status = 200, description = "Simulated routing and swarm decision", body = ComputePreviewResponse),
        (status = 400, description = "Invalid preview request or no routable target", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "Space or compute policy not found", body = ErrorBody),
    )
)]
pub(super) async fn preview(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<ComputePreviewRequest>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let req = match body {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app.compute().preview(&req).await {
        Ok(res) => Json(res).into_response(),
        Err(error) => failure(&error),
    }
}

/// Clears a room's kept session and context window so the next turn starts afresh
/// (`POST /api/rooms/{id}/session/reset`).
#[utoipa::path(
    post,
    path = "/api/rooms/{id}/session/reset",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 204, description = "Room session and context cleared; next turn starts afresh"),
        (status = 400, description = "Not a room id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn reset_room_session(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(Path(id)) = path.ok().filter(|Path(id)| *id > 0) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            None,
            "A room id is a positive number.",
        );
    };
    let db = app.compute().db();
    match start_afresh_room(
        RoomId::new(id),
        &db.rooms(),
        &db.settings(),
        app.room_context(),
        app.talk().assistant(),
        app.compute(),
        app.pools(),
        app.clock(),
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(StartAfreshError::NoRoom) => refusal(StatusCode::NOT_FOUND, None, "No such room."),
        Err(StartAfreshError::Database(err)) => {
            tracing::error!(error = %err, "room session reset failed");
            refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                None,
                "Something went wrong on the server.",
            )
        }
    }
}

fn parse_space(path: Result<Path<i64>, PathRejection>) -> Option<SpaceId> {
    let Path(id) = path.ok()?;
    (id > 0).then(|| SpaceId::new(id))
}

fn routing_code(err: &RoutingError) -> &'static str {
    match err {
        RoutingError::NoPermittedTargetsInSpace { .. } => "no_permitted_targets_in_space",
        RoutingError::AllPermittedTargetsExhausted { .. } => "all_permitted_targets_exhausted",
        RoutingError::InvalidPolicy { .. } => "invalid_policy",
    }
}

fn failure(error: &ComputeError) -> Response {
    match error {
        ComputeError::NotFound(why) => refusal(StatusCode::NOT_FOUND, None, why),
        ComputeError::Invalid(why) => refusal(StatusCode::BAD_REQUEST, None, why),
        ComputeError::Conflict(why) => refusal(StatusCode::CONFLICT, None, why),
        ComputeError::PolicyInUse(why) => {
            refusal(StatusCode::CONFLICT, Some(code::POLICY_IN_USE), why)
        }
        ComputeError::SpaceComputeDenied(why) => {
            refusal(StatusCode::FORBIDDEN, Some(code::SPACE_COMPUTE_DENIED), why)
        }
        ComputeError::Routing(err) => refusal(
            StatusCode::BAD_REQUEST,
            Some(routing_code(err)),
            &err.to_string(),
        ),
        ComputeError::Database(err) => {
            tracing::error!(error = %err, "compute request failed");
            refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                None,
                "Something went wrong on the server.",
            )
        }
    }
}

fn refusal(status: StatusCode, code_str: Option<&str>, error: &str) -> Response {
    let body = match code_str {
        Some(c) => ErrorBody {
            ok: Some(false),
            ..ErrorBody::with_code(error, c)
        },
        None => ErrorBody {
            ok: Some(false),
            ..ErrorBody::new(error)
        },
    };
    (status, Json(body)).into_response()
}
