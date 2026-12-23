//! `POST /mcp/worker`: the MCP endpoint a worker's session calls, authenticated by a scoped
//! token from [`ExecutionTokenRegistry`]; `POST /ultra/gate`: the hook a worker runs before each
//! shell command (and an ultra run's lead before each new sub-agent), with the same token. Any
//! other method on the endpoint is 405.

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
use opensecond_core::agents::AgentId;
use opensecond_core::execution::EndpointKind;
use opensecond_core::execution_gate::GUEST_STRIPPED_TOOLS;
use opensecond_core::task::TaskId;
use serde_json::Value;

use crate::app::AppState;
use crate::mcp::tools::{PLAN_TOOLS, ToolContext, ToolSet};
use crate::mcp::{self, Answer};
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

/// Validates an optional `X-Opensecond-Fence` header against both the token's server-bound fence
/// and the task's current worker lease claim.
fn check_optional_fence_header(
    app: &AppState,
    task: TaskId,
    bound_fence: u64,
    request: &HeaderMap,
) -> Option<Response> {
    let presented = request
        .get("x-opensecond-fence")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())?;
    if app.workers().has_active_claim(task) {
        return match app.workers().verify_fence(task, presented) {
            Ok(()) => None,
            Err(why) => Some(
                (
                    StatusCode::CONFLICT,
                    Json(ErrorBody::with_code(why, "stale_fence")),
                )
                    .into_response(),
            ),
        };
    }
    if presented.parse::<u64>().ok() != Some(bound_fence) {
        return Some(
            (
                StatusCode::CONFLICT,
                Json(ErrorBody::with_code(
                    format!("stale worker fence `{presented}` (expected {bound_fence})"),
                    "stale_fence",
                )),
            )
                .into_response(),
        );
    }
    None
}

/// One MCP message (JSON-RPC 2.0) from a worker's session: `initialize`, `ping`,
/// `tools/list` or `tools/call`. The bearer is its task's scoped worker token.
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
            status = 403,
            description = "Agent is disabled (`agent_disabled`)",
            body = ErrorBody
        ),
        (
            status = 409,
            description = "Stale or superseded worker fence token (`stale_fence`)",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn mcp_worker(
    State(app): State<AppState>,
    request: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(registered) = bearer(&request)
        .and_then(|token| app.execution_tokens().resolve(token, EndpointKind::Worker))
    else {
        return unknown();
    };
    let Some(task) = registered.task_id else {
        return unknown();
    };
    // Mandatory server-bound fence and kill-switch verification even without X-Opensecond-Fence.
    if let Err(error) = app
        .execution_gate()
        .check_request(&registered, "", None)
        .await
    {
        return super::mcp::gate_error_response(&error);
    }
    if let Some(rejected) =
        check_optional_fence_header(&app, task, registered.grant.identity.fence_token, &request)
    {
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
    let identity = registered.grant.identity;
    let is_guest = identity.delegation.as_ref().is_some_and(|d| d.is_guest);
    let room = identity.scope_id;
    let mut tools = worker_tools_for_agent(&app, &identity.actor_agent_id, ultra);
    if !app.task_plans() {
        tools = tools.without(&PLAN_TOOLS);
    }
    if is_guest {
        tools = tools.without(GUEST_STRIPPED_TOOLS);
    }
    let ctx = ToolContext {
        app,
        room,
        identity: Some(identity),
        worker: Some(task),
        thread: super::mcp::calling_thread(&request)
            .or_else(|| (room != RoomId::MAIN).then_some(room)),
        session: None,
        runner: false,
        hut: None,
        inbound: None,
        inbound_space: None,
    };
    if super::mcp::wants_flat(&request) {
        return super::mcp::reply_flat(&body, &tools, &ctx).await;
    }
    match mcp::answer(&body, &tools, &ctx).await {
        Answer::Reply(reply) => (StatusCode::OK, Json(reply)).into_response(),
        Answer::Unreadable(reply) => (StatusCode::BAD_REQUEST, Json(reply)).into_response(),
        Answer::Forbidden { code, message } => (
            StatusCode::FORBIDDEN,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        Answer::Accepted => StatusCode::ACCEPTED.into_response(),
    }
}

/// Resolves worker MCP tools strictly from the verified token principal `agent_id` (never via
/// `task_owner` or `by_room`).
pub(super) fn worker_tools_for_agent(app: &AppState, agent_id: &AgentId, ultra: bool) -> ToolSet {
    if agent_id.is_main() {
        app.plugins().tools().worker_tools(ultra)
    } else if agent_id.is_legacy_orphaned() {
        // Fail closed with zero tools for the historical archived-agent tombstone sentinel.
        ToolSet::new(Vec::new())
    } else {
        app.plugins().tools().agent_worker_tools(ultra)
    }
}

/// The gate: a worker's hook input (`tool_name`, `tool_input`, `tool_use_id`, `cwd`) before a
/// shell command, or an ultra run's lead's before a new sub-agent (`Agent`, `Task`,
/// `Workflow`).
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
        (status = 403, description = "Agent is disabled (`agent_disabled`)", body = ErrorBody),
        (status = 409, description = "Stale or superseded worker fence token (`stale_fence`)", body = ErrorBody),
        (status = 429, description = "Resolved swarm concurrency or token budget exceeded", body = ErrorBody),
    )
)]
pub(super) async fn ultra_gate(
    State(app): State<AppState>,
    request: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(registered) = bearer(&request)
        .and_then(|token| app.execution_tokens().resolve(token, EndpointKind::Worker))
    else {
        return unknown();
    };
    let Some(task) = registered.task_id else {
        return unknown();
    };
    if let Err(error) = app
        .execution_gate()
        .check_request(&registered, "", None)
        .await
    {
        return super::mcp::gate_error_response(&error);
    }
    if let Some(rejected) =
        check_optional_fence_header(&app, task, registered.grant.identity.fence_token, &request)
    {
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

#[cfg(test)]
mod tests {
    use opensecond_db::{Database, DatabaseUrl};

    use super::*;
    use crate::app::Dependencies;
    use crate::config::AuthMode;

    #[tokio::test]
    async fn legacy_orphaned_agent_gets_empty_worker_toolset() {
        let dir = tempfile::tempdir().expect("tempdir");
        let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).expect("db url");
        let db = Database::connect(&url).await.expect("connect");
        let app = AppState::new(&db, Dependencies::default(), AuthMode::Enforce);
        let tools = worker_tools_for_agent(&app, &AgentId::LEGACY_ORPHANED, false);
        assert_eq!(tools.iter().count(), 0);
        let ultra_tools = worker_tools_for_agent(&app, &AgentId::LEGACY_ORPHANED, true);
        assert_eq!(ultra_tools.iter().count(), 0);
    }
}
