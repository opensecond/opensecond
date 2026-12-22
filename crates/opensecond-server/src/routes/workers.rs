//! `POST /mcp/worker`: the MCP endpoint a worker's session calls, with its task's token (its
//! tools act on its own task); `POST /ultra/gate`: the hook a worker runs before each shell
//! command (and an ultra run's lead before each new sub-agent), with the same token. Any other
//! method on the endpoint is 405.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::mcp::{RpcRequest, RpcResponse, codes};
use opensecond_api::ultra::GateAnswer;
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use serde_json::Value;

use crate::app::AppState;
use crate::mcp::tools::{PLAN_TOOLS, ToolContext, ToolSet};
use crate::mcp::{self, Answer};
use crate::services::agents::scope::TaskOwner;
use crate::services::workers::ultra::GateDecision;

/// The token in `Authorization: Bearer <token>`.
fn bearer(request: &HeaderMap) -> Option<&str> {
    let value = request.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|token| !token.is_empty())
}

fn unknown() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(ErrorBody::new("unknown caller")),
    )
        .into_response()
}

/// Validates an optional `X-Opensecond-Fence` header against the task's current worker lease.
fn check_fence(app: &AppState, task: TaskId, request: &HeaderMap) -> Option<Response> {
    let presented = request
        .get("x-opensecond-fence")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())?;
    match app.workers().verify_fence(task, presented) {
        Ok(()) => None,
        Err(why) => Some(
            (
                StatusCode::CONFLICT,
                Json(ErrorBody::with_code(why, "stale_fence")),
            )
                .into_response(),
        ),
    }
}

/// One MCP message (JSON-RPC 2.0) from a worker's session: `initialize`, `ping`,
/// `tools/list` or `tools/call`. The bearer is its task's worker token.
#[utoipa::path(
    post,
    path = "/mcp/worker",
    tag = "mcp",
    security(("bearer" = [])),
    request_body = RpcRequest,
    responses(
        (
            status = 200,
            description = "The request's answer: its result, or a JSON-RPC error (an unknown \
                method). A tool call always has a result, `isError` when it failed",
            body = RpcResponse
        ),
        (status = 202, description = "A notification, taken; no body"),
        (
            status = 400,
            description = "Not JSON, or not one JSON-RPC message (a JSON-RPC error)",
            body = RpcResponse
        ),
        (
            status = 413,
            description = "The body is over the server's limit (a JSON-RPC error)",
            body = RpcResponse
        ),
        (
            status = 401,
            description = "No worker token, or not one the server issued",
            body = ErrorBody
        ),
        (
            status = 409,
            description = "Stale or superseded worker fence token",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn mcp_worker(
    State(app): State<AppState>,
    request: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(task) = bearer(&request).and_then(|token| app.worker_tokens().task_of(token)) else {
        return unknown();
    };
    if let Some(rejected) = check_fence(&app, task, &request) {
        return rejected;
    }
    let body = match body {
        Ok(body) => body,
        Err(rejection) => {
            let status = rejection.status();
            let reply = RpcResponse::error(
                Value::Null,
                codes::INVALID_REQUEST,
                format!("Invalid Request: {}", rejection.body_text()),
            );
            return (status, Json(reply)).into_response();
        }
    };
    let ultra = app.tasks().status_of(task).await.is_ok()
        && app
            .tasks()
            .detail(task)
            .await
            .ok()
            .flatten()
            .is_some_and(|d| d.task.ultra);
    let (room, tools) = worker_tools_of(&app, task, ultra).await;
    let tools = if app.task_plans() {
        tools
    } else {
        tools.without(&PLAN_TOOLS)
    };
    let ctx = ToolContext {
        app,
        room,
        worker: Some(task),
        thread: super::mcp::calling_thread(&request)
            .or_else(|| (room != RoomId::MAIN).then_some(room)),
        session: None,
        runner: false,
        hut: None,
        inbound: None,
        inbound_space: None,
    };
    // A session that sends the flat-schemas header (an ACP agent's) gets its tools' schemas
    // flat, as on the room endpoint.
    if super::mcp::wants_flat(&request) {
        return super::mcp::reply_flat(&body, &tools, &ctx).await;
    }
    match mcp::answer(&body, &tools, &ctx).await {
        Answer::Reply(reply) => (StatusCode::OK, Json(reply)).into_response(),
        Answer::Unreadable(reply) => (StatusCode::BAD_REQUEST, Json(reply)).into_response(),
        Answer::Accepted => StatusCode::ACCEPTED.into_response(),
    }
}

/// The room a worker on `task` acts in and its tools: a configured agent's task's worker acts
/// for that agent, in its room, with an agent worker's tools; the owner's, the owner's worker's,
/// from Main. A task no agent owns now (or one whose owner can't be read) gets no tools: it
/// never becomes the owner's.
pub(super) async fn worker_tools_of(
    app: &AppState,
    task: TaskId,
    ultra: bool,
) -> (RoomId, ToolSet) {
    match app.guard().task_owner(task).await {
        Ok(TaskOwner::Owner) => {
            let room = match app.rooms().store().of_task(task).await {
                Ok(Some(row)) => row.id,
                Ok(None) => RoomId::MAIN,
                Err(error) => {
                    tracing::warn!(%error, task = task.get(), "could not resolve task thread room");
                    RoomId::MAIN
                }
            };
            (room, app.plugins().tools().worker_tools(ultra))
        }
        Ok(TaskOwner::Agent(agent)) => {
            (agent.room, app.plugins().tools().agent_worker_tools(ultra))
        }
        Ok(TaskOwner::Orphaned) => (RoomId::MAIN, ToolSet::new(Vec::new())),
        Err(error) => {
            tracing::error!(%error, "could not read whose a task is");
            (RoomId::MAIN, ToolSet::new(Vec::new()))
        }
    }
}

/// The gate: a worker's hook input (`tool_name`, `tool_input`, `tool_use_id`, `cwd`) before a
/// shell command, or an ultra run's lead's before a new sub-agent (`Agent`, `Task`,
/// `Workflow`). An empty object lets it run; a `PreToolUse` refusal holds it, with why (an
/// outward step the owner's words don't cover, a plan not cleared, a cap). The bearer is its
/// task's worker token.
#[utoipa::path(
    post,
    path = "/ultra/gate",
    tag = "mcp",
    security(("bearer" = [])),
    request_body(content = Object, description = "The CLI's PreToolUse hook input"),
    responses(
        (status = 200, description = "Let through (`{}`) or held, with why", body = GateAnswer),
        (status = 400, description = "Not a JSON object", body = ErrorBody),
        (status = 401, description = "No worker token, or not one the server issued", body = ErrorBody),
        (status = 409, description = "Stale or superseded worker fence token", body = ErrorBody),
        (status = 429, description = "Resolved swarm concurrency or token budget exceeded", body = ErrorBody),
    )
)]
pub(super) async fn ultra_gate(
    State(app): State<AppState>,
    request: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(task) = bearer(&request).and_then(|token| app.worker_tokens().task_of(token)) else {
        return unknown();
    };
    if let Some(rejected) = check_fence(&app, task, &request) {
        return rejected;
    }
    let hook: Value = match body.ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        Some(hook @ Value::Object(_)) => hook,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody::new("a hook's input, a JSON object")),
            )
                .into_response();
        }
    };
    match app.workers().gate_checked(task, &hook).await {
        Ok(GateDecision::Allow) => (StatusCode::OK, Json(GateAnswer::allow())).into_response(),
        Ok(GateDecision::Deny(why)) => {
            (StatusCode::OK, Json(GateAnswer::deny(why))).into_response()
        }
        Ok(GateDecision::SwarmBudgetExceeded(why)) => (
            StatusCode::TOO_MANY_REQUESTS,
            Json(ErrorBody::with_code(why, "swarm_budget_exceeded")),
        )
            .into_response(),
        Err(error) => {
            tracing::warn!(%error, "the gate failed");
            (
                StatusCode::OK,
                Json(GateAnswer::deny(
                    "The server couldn't check this step; wait a minute and try again.",
                )),
            )
                .into_response()
        }
    }
}
