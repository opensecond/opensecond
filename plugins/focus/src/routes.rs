//! Typed `OpenApiRouter` HTTP endpoints mounted under `/api/plugins/focus/*`.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use opensecond_core::RoomId;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    FocusConfigUpdate, FocusConfigView, FocusEdgeCreateRequest, FocusFrameActionRequest,
    FocusRoomStateResponse, FocusStateQuery, FocusStepMutationRequest, FocusSummaryResponse,
    FocusSweepResponse,
};
use crate::service::{FocusOpError, FocusService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: FocusService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_state))
        .routes(routes!(get_summary))
        .routes(routes!(post_frames))
        .routes(routes!(post_steps))
        .routes(routes!(post_edges))
        .routes(routes!(post_sweep))
        .routes(routes!(get_config, put_config))
        .with_state(service)
}

fn map_op_err(err: FocusOpError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        FocusOpError::NotFound(msg) => (StatusCode::NOT_FOUND, Json(ErrorBody::new(msg))),
        FocusOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        FocusOpError::Internal(inner) => (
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

/// Active Focus Stack, return stack, dual DAG steps/edges, provisional candidates, and recent
/// scored signals for a room.
#[utoipa::path(
    get,
    path = "/state",
    tag = "focus",
    security(("bearer" = [])),
    params(FocusStateQuery),
    responses(
        (status = 200, description = "Room Focus stack and DAG state", body = FocusRoomStateResponse),
        (status = 400, description = "Invalid room parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_state(
    State(service): State<FocusService>,
    Query(query): Query<FocusStateQuery>,
) -> RouteResult<FocusRoomStateResponse> {
    validate_dto(&query)?;
    let room = RoomId::new(query.room.unwrap_or(1));
    service.room_state(room).await.map(Json).map_err(map_op_err)
}

/// Workspace-wide Focus scopes, task frontiers, and plugin runtime metrics.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "focus",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Cross-room Focus summary and task frontiers", body = FocusSummaryResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(State(service): State<FocusService>) -> RouteResult<FocusSummaryResponse> {
    service.summary().await.map(Json).map_err(map_op_err)
}

/// Create, activate/push, suspend, complete, archive, pop, or promote/dismiss candidates on a
/// room's Focus stack.
#[utoipa::path(
    post,
    path = "/frames",
    tag = "focus",
    security(("bearer" = [])),
    request_body = FocusFrameActionRequest,
    responses(
        (status = 200, description = "Updated Focus stack and DAG state", body = FocusRoomStateResponse),
        (status = 400, description = "Invalid frame action or transition", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Target frame or candidate was not found", body = ErrorBody),
    )
)]
async fn post_frames(
    State(service): State<FocusService>,
    Json(body): Json<FocusFrameActionRequest>,
) -> RouteResult<FocusRoomStateResponse> {
    validate_dto(&body)?;
    service
        .apply_frame_action(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Add or update a `FocusStep` inside a room's Focus DAG.
#[utoipa::path(
    post,
    path = "/steps",
    tag = "focus",
    security(("bearer" = [])),
    request_body = FocusStepMutationRequest,
    responses(
        (status = 200, description = "Updated Focus stack and DAG state", body = FocusRoomStateResponse),
        (status = 400, description = "Invalid step mutation", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Owning frame or target step was not found", body = ErrorBody),
    )
)]
async fn post_steps(
    State(service): State<FocusService>,
    Json(body): Json<FocusStepMutationRequest>,
) -> RouteResult<FocusRoomStateResponse> {
    validate_dto(&body)?;
    service
        .apply_step_mutation(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Link two Focus frames or steps via a `Precedence` or `Dominance` DAG edge, rejecting cycles
/// deterministically.
#[utoipa::path(
    post,
    path = "/edges",
    tag = "focus",
    security(("bearer" = [])),
    request_body = FocusEdgeCreateRequest,
    responses(
        (status = 200, description = "Updated Focus stack and DAG state", body = FocusRoomStateResponse),
        (status = 400, description = "Invalid edge or DAG cycle detected", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Referenced frame or step node was not found", body = ErrorBody),
    )
)]
async fn post_edges(
    State(service): State<FocusService>,
    Json(body): Json<FocusEdgeCreateRequest>,
) -> RouteResult<FocusRoomStateResponse> {
    validate_dto(&body)?;
    service.add_edge(body).await.map(Json).map_err(map_op_err)
}

/// Clears legacy heuristic noise from a room's Focus state (word-sliced candidates, frames
/// promoted from them, empty task placeholders) and caps candidates to the five most
/// confident fresh semantic suggestions. Idempotent; the same sweep runs on every load.
#[utoipa::path(
    post,
    path = "/rooms/{id}/sweep",
    tag = "focus",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Room id")),
    responses(
        (status = 200, description = "What was removed and the room's state after it", body = FocusSweepResponse),
        (status = 400, description = "Invalid room id", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_sweep(
    State(service): State<FocusService>,
    Path(id): Path<i64>,
) -> RouteResult<FocusSweepResponse> {
    if id < 1 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("room id must be >= 1")),
        ));
    }
    service
        .sweep_room(RoomId::new(id))
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Whether Focus is on, and what it reads messages with now (the built-in AI setting at
/// `/api/settings/builtin-ai`, shared by the built-in services).
#[utoipa::path(
    get,
    path = "/config",
    tag = "focus",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Focus on or off, and its status", body = FocusConfigView),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Focus can't be turned off here", body = ErrorBody),
    )
)]
async fn get_config(State(service): State<FocusService>) -> RouteResult<FocusConfigView> {
    service.reading_config().map(Json).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(ErrorBody::new("Focus can't be turned off here")),
        )
    })
}

/// Turns Focus on or off. Off, it reads no messages and adds nothing to turns; its frames and
/// steps stay for when it is back on.
#[utoipa::path(
    put,
    path = "/config",
    tag = "focus",
    security(("bearer" = [])),
    request_body = FocusConfigUpdate,
    responses(
        (status = 200, description = "Focus on or off, and its status", body = FocusConfigView),
        (status = 400, description = "A body that isn't { enabled }", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Focus can't be turned off here", body = ErrorBody),
    )
)]
async fn put_config(
    State(service): State<FocusService>,
    body: axum::body::Bytes,
) -> RouteResult<FocusConfigView> {
    let update = serde_json::from_slice::<FocusConfigUpdate>(&body).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("the body must be { enabled }")),
        )
    })?;
    service
        .set_enabled(update)
        .await
        .map(Json)
        .map_err(map_op_err)
}
