// License: PolyForm-Noncommercial-1.0.0

//! HTTP routes for the canonical work-item lifecycle under `/api/threads/{id}/work/*`.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::work_items::{
    AcceptWorkItemRequest, AcceptWorkItemResponse, AddWorkCheckRequest, AddWorkRelationRequest,
    LinkPrEvidenceRequest, LinkPrEvidenceResponse, RevertBeforeShipRequest,
    RevertBeforeShipResponse, TransitionWorkStageRequest, TransitionWorkStageResponse,
    UpdateWorkCheckRequest, UpsertWorkAssignmentRequest, WorkAssignmentResponse, WorkCheckResponse,
    WorkItemDetail, WorkRelationResponse,
};
use opensecond_core::RoomId;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{DeviceSessionOnly, Invalid, JsonBody, SignedIn, Valid, Viewer};
use crate::services::canonical_threads::CALLER_SCOPE_HEADER;
use crate::services::execution_gate::ExecutionGateError;
use crate::services::work_items::{WorkItemCaller, WorkItemServiceError};

fn respond_error(error: WorkItemServiceError) -> Response {
    match error {
        WorkItemServiceError::NotFound(msg) => {
            (StatusCode::NOT_FOUND, Json(ErrorBody::new(msg))).into_response()
        }
        WorkItemServiceError::Forbidden { message, code } => (
            StatusCode::FORBIDDEN,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        WorkItemServiceError::Invalid(msg) => {
            (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))).into_response()
        }
        WorkItemServiceError::Conflict { message, code } => (
            StatusCode::CONFLICT,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        WorkItemServiceError::Database(db) => {
            tracing::error!(error = %db, "work item route failed");
            ApiError::Internal.into_response()
        }
    }
}

fn gate_error_response(error: &ExecutionGateError) -> Response {
    let status = match error {
        ExecutionGateError::StaleFence(_) => StatusCode::CONFLICT,
        ExecutionGateError::BudgetExceeded(_) => StatusCode::TOO_MANY_REQUESTS,
        ExecutionGateError::AgentDisabled(_) | ExecutionGateError::ToolDenied(_) => {
            StatusCode::FORBIDDEN
        }
        ExecutionGateError::Db(_) | _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (
        status,
        Json(ErrorBody::with_code(error.to_string(), error.code())),
    )
        .into_response()
}

fn parse_caller_scope(headers: &HeaderMap) -> Result<Option<RoomId>, Box<Response>> {
    let Some(raw) = headers.get(CALLER_SCOPE_HEADER) else {
        return Ok(None);
    };
    let text = raw.to_str().map_err(|_| {
        Box::new(
            (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody::new("invalid scope header")),
            )
                .into_response(),
        )
    })?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed = trimmed
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            Box::new(
                (
                    StatusCode::BAD_REQUEST,
                    Json(ErrorBody::new("invalid scope header")),
                )
                    .into_response(),
            )
        })?;
    Ok(Some(RoomId::new(parsed)))
}

async fn resolve_agent_from_headers(
    app: &AppState,
    headers: &HeaderMap,
    requested_tool: &str,
) -> Result<Option<WorkItemCaller>, Box<Response>> {
    let Some(token) = super::mcp::bearer(headers) else {
        return Ok(None);
    };
    let Some(mut registered) = app.execution_tokens().resolve_any(token) else {
        return Ok(None);
    };
    if let Err(err) = app
        .execution_gate()
        .check_request(&registered, requested_tool, None)
        .await
    {
        return Err(Box::new(gate_error_response(&err)));
    }
    let live_is_guest = super::mcp::verify_mcp_membership(app, &registered.grant.identity).await?;
    let was_guest = registered.grant.identity.is_guest;
    registered.grant.identity.is_guest |= live_is_guest;
    if live_is_guest
        && !was_guest
        && let Err(err) = app
            .execution_gate()
            .check_request(&registered, requested_tool, None)
            .await
    {
        return Err(Box::new(gate_error_response(&err)));
    }
    let id = registered.grant.identity;
    Ok(Some(WorkItemCaller::Agent {
        agent_id: id.actor_agent_id,
        space_id: id.space_id,
        bound_thread_id: id.thread_id,
        is_guest: id.is_guest,
    }))
}

pub(super) async fn resolve_board_caller(
    app: &AppState,
    headers: &HeaderMap,
    viewer: Result<Viewer, ApiError>,
) -> Result<WorkItemCaller, Box<Response>> {
    if let Some(agent) = resolve_agent_from_headers(app, headers, "thread_read").await? {
        return Ok(agent);
    }
    let Viewer(device_id) = viewer.map_err(|err| Box::new(err.into_response()))?;
    Ok(WorkItemCaller::HumanOwner { device_id })
}

async fn resolve_acting_caller(
    app: &AppState,
    headers: &HeaderMap,
    device: Result<SignedIn, ApiError>,
    requested_tool: &str,
) -> Result<WorkItemCaller, Box<Response>> {
    if let Some(agent) = resolve_agent_from_headers(app, headers, requested_tool).await? {
        return Ok(agent);
    }
    let device_id = SignedIn::acting(device).map_err(|err| Box::new(err.into_response()))?;
    Ok(WorkItemCaller::HumanOwner {
        device_id: Some(device_id),
    })
}

/// Transitions a work item's canonical lifecycle stage.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/work/stage",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref")),
    request_body = TransitionWorkStageRequest,
    responses(
        (status = 200, description = "Updated work item detail and audit event", body = TransitionWorkStageResponse),
        (status = 400, description = "Invalid thread id or request body", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Cross-Space, guest, or non-lead access denied", body = ErrorBody),
        (status = 404, description = "Work item thread not found", body = ErrorBody),
        (status = 409, description = "Illegal transition, unmet checks, or manual close required", body = ErrorBody),
    )
)]
pub(super) async fn stage(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_update").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread id".to_owned(),
        ));
    };
    let req =
        match body.and_then(|JsonBody(value)| Valid::<TransitionWorkStageRequest>::check(value)) {
            Ok(Valid(req)) => req,
            Err(error) => return error.into_response(),
        };
    match app
        .work_items()
        .transition_stage(&id_ref, req, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Records verified human-owner acceptance (`verified_human` evidence + `owner_accepted` check).
#[utoipa::path(
    post,
    path = "/api/threads/{id}/work/accept",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref")),
    request_body = AcceptWorkItemRequest,
    responses(
        (status = 200, description = "Recorded human acceptance and updated work item detail", body = AcceptWorkItemResponse),
        (status = 400, description = "Invalid thread id or request body", body = ErrorBody),
        (status = 401, description = "Human device session required", body = ErrorBody),
        (status = 403, description = "Execution tokens and cross-Space callers are forbidden", body = ErrorBody),
        (status = 404, description = "Work item thread not found", body = ErrorBody),
    )
)]
pub(super) async fn accept(
    State(app): State<AppState>,
    DeviceSessionOnly(device_id): DeviceSessionOnly,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let caller = WorkItemCaller::HumanOwner {
        device_id: Some(device_id),
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<AcceptWorkItemRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app
        .work_items()
        .accept(&id_ref, req, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Adds a Definition-of-Done check row to a work item.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/work/checks",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref")),
    request_body = AddWorkCheckRequest,
    responses(
        (status = 200, description = "Created check and updated work item detail", body = WorkCheckResponse),
        (status = 400, description = "Invalid thread id or check payload", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Cross-Space, guest, or non-lead access denied", body = ErrorBody),
        (status = 404, description = "Work item thread not found", body = ErrorBody),
    )
)]
pub(super) async fn add_check(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_add_check").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<AddWorkCheckRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app
        .work_items()
        .add_check(&id_ref, req, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Updates a Definition-of-Done check row (waivers and `owner_accepted` require the human owner).
#[utoipa::path(
    patch,
    path = "/api/threads/{id}/work/checks/{check_id}",
    tag = "threads",
    security(("bearer" = [])),
    params(
        ("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref"),
        ("check_id" = i64, Path, description = "Check row identifier"),
    ),
    request_body = UpdateWorkCheckRequest,
    responses(
        (status = 200, description = "Updated check and work item detail", body = WorkCheckResponse),
        (status = 400, description = "Invalid parameter or missing waive reason", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Owner or lead authorization required", body = ErrorBody),
        (status = 404, description = "Work item or check not found", body = ErrorBody),
        (status = 409, description = "Check cannot be satisfied without verified evidence", body = ErrorBody),
    )
)]
pub(super) async fn update_check(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<(String, i64)>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_add_check").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path((id_ref, check_id))) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread or check id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<UpdateWorkCheckRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app
        .work_items()
        .update_check(&id_ref, check_id, req, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Removes a Definition-of-Done check row (required checks require the human owner).
#[utoipa::path(
    delete,
    path = "/api/threads/{id}/work/checks/{check_id}",
    tag = "threads",
    security(("bearer" = [])),
    params(
        ("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref"),
        ("check_id" = i64, Path, description = "Check row identifier"),
    ),
    responses(
        (status = 200, description = "Updated work item detail after check removal", body = WorkItemDetail),
        (status = 400, description = "Invalid thread or check id", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Owner or lead authorization required", body = ErrorBody),
        (status = 404, description = "Work item or check not found", body = ErrorBody),
    )
)]
pub(super) async fn delete_check(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<(String, i64)>, PathRejection>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_add_check").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path((id_ref, check_id))) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread or check id".to_owned(),
        ));
    };
    match app
        .work_items()
        .delete_check(&id_ref, check_id, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Inserts or replaces a role assignment on a work item.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/work/assignments",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref")),
    request_body = UpsertWorkAssignmentRequest,
    responses(
        (status = 200, description = "Created or updated assignment and work item detail", body = WorkAssignmentResponse),
        (status = 400, description = "Invalid thread id or assignment payload", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Cross-Space, disabled agent, or non-lead access denied", body = ErrorBody),
        (status = 404, description = "Work item or target agent not found", body = ErrorBody),
    )
)]
pub(super) async fn upsert_assignment(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_assign_helper").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread id".to_owned(),
        ));
    };
    let req =
        match body.and_then(|JsonBody(value)| Valid::<UpsertWorkAssignmentRequest>::check(value)) {
            Ok(Valid(req)) => req,
            Err(error) => return error.into_response(),
        };
    match app
        .work_items()
        .upsert_assignment(&id_ref, req, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Removes a non-lead role assignment from a work item.
#[utoipa::path(
    delete,
    path = "/api/threads/{id}/work/assignments/{assignment_id}",
    tag = "threads",
    security(("bearer" = [])),
    params(
        ("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref"),
        ("assignment_id" = i64, Path, description = "Assignment row identifier"),
    ),
    responses(
        (status = 200, description = "Updated work item detail after assignment removal", body = WorkItemDetail),
        (status = 400, description = "Invalid thread or assignment id", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Cross-Space, guest, or non-lead access denied", body = ErrorBody),
        (status = 404, description = "Work item or assignment not found", body = ErrorBody),
        (status = 409, description = "Cannot remove current lead without replacement", body = ErrorBody),
    )
)]
pub(super) async fn remove_assignment(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<(String, i64)>, PathRejection>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_assign_helper").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path((id_ref, assignment_id))) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread or assignment id".to_owned(),
        ));
    };
    match app
        .work_items()
        .remove_assignment(&id_ref, assignment_id, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Adds a directed relation edge between same-Space work items.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/work/relations",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical source thread id, handle, or legacy task ref")),
    request_body = AddWorkRelationRequest,
    responses(
        (status = 200, description = "Created relation and updated source work item detail", body = WorkRelationResponse),
        (status = 400, description = "Invalid thread id, self-link, or request body", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Cross-Space, guest, or non-lead access denied", body = ErrorBody),
        (status = 404, description = "Source or target work item not found", body = ErrorBody),
        (status = 409, description = "Relation cycle detected", body = ErrorBody),
    )
)]
pub(super) async fn add_relation(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_link_relation").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<AddWorkRelationRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app
        .work_items()
        .add_relation(&id_ref, req, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Removes a directed relation edge touching the thread.
#[utoipa::path(
    delete,
    path = "/api/threads/{id}/work/relations/{relation_id}",
    tag = "threads",
    security(("bearer" = [])),
    params(
        ("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref"),
        ("relation_id" = i64, Path, description = "Relation row identifier"),
    ),
    responses(
        (status = 200, description = "Updated work item detail after relation removal", body = WorkItemDetail),
        (status = 400, description = "Invalid thread or relation id", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Cross-Space, guest, or non-lead access denied", body = ErrorBody),
        (status = 404, description = "Work item or relation not found", body = ErrorBody),
    )
)]
pub(super) async fn remove_relation(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<(String, i64)>, PathRejection>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_link_relation").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path((id_ref, relation_id))) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread or relation id".to_owned(),
        ));
    };
    match app
        .work_items()
        .remove_relation(&id_ref, relation_id, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Reverts an unshipped `done` work item back to `in_review`, preserving `firstDoneAt`.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/work/revert-before-ship",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref")),
    request_body = RevertBeforeShipRequest,
    responses(
        (status = 200, description = "Reverted work item detail and audit event", body = RevertBeforeShipResponse),
        (status = 400, description = "Invalid thread id or request body", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Cross-Space, guest, or non-lead access denied", body = ErrorBody),
        (status = 404, description = "Work item thread not found", body = ErrorBody),
        (status = 409, description = "Item is not done or has already shipped in a build/deploy", body = ErrorBody),
    )
)]
pub(super) async fn revert_before_ship(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_update").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<RevertBeforeShipRequest>::check(value))
    {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app
        .work_items()
        .revert_before_ship(&id_ref, req, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}

/// Binds a pull request as an unverified claim plus pending `pr_merged` and `ci_green` checks.
#[utoipa::path(
    post,
    path = "/api/threads/{id}/work/evidence/link-pr",
    tag = "threads",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Canonical thread id, handle, or legacy task ref")),
    request_body = LinkPrEvidenceRequest,
    responses(
        (status = 200, description = "Placeholder PR binding and pending checks", body = LinkPrEvidenceResponse),
        (status = 400, description = "Invalid thread id or repo/number payload", body = ErrorBody),
        (status = 401, description = "No valid device session or execution token", body = ErrorBody),
        (status = 403, description = "Cross-Space, guest, or unassigned agent denied", body = ErrorBody),
        (status = 404, description = "Work item thread not found", body = ErrorBody),
    )
)]
pub(super) async fn link_pr(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let caller = match resolve_acting_caller(&app, &headers, device, "thread_link_pr").await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let caller_scope = match parse_caller_scope(&headers) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    let Ok(Path(id_ref)) = path else {
        return respond_error(WorkItemServiceError::Invalid(
            "invalid thread id".to_owned(),
        ));
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<LinkPrEvidenceRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app
        .work_items()
        .link_pr(&id_ref, req, &caller, caller_scope)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => respond_error(error),
    }
}
