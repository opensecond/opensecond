//! `POST` [`opensecond_api::paths::MCP_ROOM`]: the MCP endpoint a room's agent session calls,
//! authenticated by a scoped token from [`ExecutionTokenRegistry`];
//! `POST` [`opensecond_api::paths::MCP_RUNNER`]: the endpoint coding runner sessions call;
//! `POST /mcp/hut`: the endpoint hut-pinned sessions call.
//!
//! Every agent principal (`actor_agent_id`) is resolved strictly from the verified token grant in
//! [`ExecutionTokenRegistry`] — never from `store.by_room(room)`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::mcp::{RpcRequest, RpcResponse, codes};
use opensecond_core::agents::AgentId;
use opensecond_core::execution::EndpointKind;
use opensecond_core::execution_gate::GUEST_STRIPPED_TOOLS;

use crate::app::AppState;
use crate::mcp::tools::{PLAN_TOOLS, SESSION_MOVE, ToolContext, ToolSet};
use crate::mcp::{self, Answer};
use crate::services::execution_gate::ExecutionGateError;
use crate::services::runners::SessionId;

/// Whether family members' rooms are enabled for MCP tool routing (matches the plugin gate).
const FAMILY_ROOMS_ENABLED: bool = false;
/// Refusal message emitted while [`FAMILY_ROOMS_ENABLED`] is `false`.
const FAMILY_ROOMS_NOT_AVAILABLE: &str = "family rooms are not available yet";

/// Maps an [`ExecutionGateError`] into its canonical HTTP response.
pub(super) fn gate_error_response(error: &ExecutionGateError) -> Response {
    let status = match error {
        ExecutionGateError::AgentDisabled(_) | ExecutionGateError::ToolDenied(_) => {
            StatusCode::FORBIDDEN
        }
        ExecutionGateError::StaleFence(_) => StatusCode::CONFLICT,
        ExecutionGateError::BudgetExceeded(_) => StatusCode::TOO_MANY_REQUESTS,
        ExecutionGateError::Db(_) | _ => {
            tracing::error!(%error, "execution gate database error");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorBody::new("Something went wrong on the server.")),
            )
                .into_response();
        }
    };
    let code = error.code();
    (status, Json(ErrorBody::with_code(error.to_string(), code))).into_response()
}

/// One MCP message (JSON-RPC 2.0) from a room's agent session: `initialize`, `ping`,
/// `tools/list` or `tools/call`. The bearer is the scoped agent execution token.
#[utoipa::path(
    post,
    // `opensecond_api::wire::mcp::ROOM_PATH`; the macro takes only a literal path, and a test
    // checks the two agree.
    path = "/mcp/opensecond",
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
            description = "No agent token, or not one the server issued",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "Agent is disabled (`agent_disabled`)",
            body = ErrorBody
        ),
        (
            status = 409,
            description = "Token fence token is stale (`stale_fence`)",
            body = ErrorBody
        ),
        (
            status = 501,
            description = "The session is in a family member's room, or whose room it is can't \
                be told: family rooms are not available yet",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn mcp_room(
    State(app): State<AppState>,
    request: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(registered) = bearer(&request)
        .and_then(|token| app.execution_tokens().resolve(token, EndpointKind::Room))
    else {
        return unknown();
    };
    if let Err(error) = app
        .execution_gate()
        .check_request(&registered, "", None)
        .await
    {
        return gate_error_response(&error);
    }
    let body = match body {
        Ok(body) => body,
        Err(rejection) => return too_big(&rejection),
    };
    let mut identity = registered.grant.identity;
    let room = identity.scope_id;
    let is_guest = match verify_mcp_membership(&app, &identity).await {
        Ok(guest) => guest,
        Err(resp) => return *resp,
    };
    identity.is_guest |= is_guest;
    // A family member's room gets their short list; when it can't be told whose room it is,
    // the short list too.
    let family = match app.family() {
        Some(family) => match family.store().person_of(room).await {
            Ok(person) => person.is_some(),
            Err(error) => {
                tracing::error!(%room, %error, "could not read whose room an agent session is in");
                true
            }
        },
        None => false,
    };
    let tools = match (family, FAMILY_ROOMS_ENABLED) {
        (false, _) => tools_of_agent(&app, &identity.actor_agent_id, is_guest).await,
        (true, true) => app.plugins().tools().family_tools(),
        // Their tools reach the whole installation: none until they are scoped to the room.
        (true, false) => {
            return (
                StatusCode::NOT_IMPLEMENTED,
                Json(ErrorBody::new(FAMILY_ROOMS_NOT_AVAILABLE)),
            )
                .into_response();
        }
    };
    let tools = if app.task_plans() {
        tools
    } else {
        tools.without(&PLAN_TOOLS).without(&[SESSION_MOVE])
    };
    let ctx = ToolContext {
        app,
        room,
        identity: Some(identity),
        worker: None,
        thread: calling_thread(&request),
        session: calling_session(&request),
        runner: false,
        hut: None,
        inbound: None,
        inbound_space: None,
    };
    if wants_flat(&request) {
        return reply_flat(&body, &tools, &ctx).await;
    }
    reply(&body, &tools, &ctx).await
}

/// Whether the session asked for flat tool schemas ([`mcp::flat::FLAT_HEADER`], or its
/// pre-rename spelling).
pub(super) fn wants_flat(request: &HeaderMap) -> bool {
    opensecond_api::wire::read_either(mcp::flat::FLAT_HEADERS, |name| request.get(name))
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("flat"))
}

/// [`reply`], with a `tools/list` result made flat ([`mcp::flat`]): a call of
/// [`mcp::flat::USE_TOOL`] is the call of the tool it names, and
/// [`mcp::flat::MORE_TOOLS`] gives a tool's description and flat schema.
pub(super) async fn reply_flat(body: &[u8], tools: &ToolSet, ctx: &ToolContext) -> Response {
    let mut message: serde_json::Value = match serde_json::from_slice(body) {
        Ok(message) => message,
        Err(_) => return reply(body, tools, ctx).await,
    };
    let called = message
        .pointer("/params/name")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let is_call = message.get("method").and_then(serde_json::Value::as_str)
        == Some(opensecond_api::mcp::methods::TOOLS_CALL);
    if is_call && called.as_deref() == Some(mcp::flat::USE_TOOL) {
        let args = message
            .pointer("/params/arguments")
            .and_then(serde_json::Value::as_object);
        let unwrapped = match mcp::unwrap_use_tool_args(args) {
            Ok(params) => params,
            Err(reason) => {
                let id = message.get("id").cloned().unwrap_or_default();
                let text = format!(
                    "MCP error -32602: Input validation error: Invalid arguments for tool {}: {reason}",
                    mcp::flat::USE_TOOL
                );
                let answer = serde_json::json!({ "jsonrpc": "2.0", "id": id,
                    "result": { "content": [{ "type": "text", "text": text }], "isError": true } });
                return (StatusCode::OK, Json(answer)).into_response();
            }
        };
        let arguments = unwrapped
            .arguments
            .map_or_else(|| serde_json::json!({}), serde_json::Value::Object);
        message["params"] = serde_json::json!({ "name": unwrapped.name, "arguments": arguments });
        let body = message.to_string();
        return reply(body.as_bytes(), tools, ctx).await;
    }
    if is_call && called.as_deref() == Some(mcp::flat::MORE_TOOLS) {
        let args = message
            .pointer("/params/arguments")
            .and_then(serde_json::Value::as_object);
        let id = message.get("id").cloned().unwrap_or_default();
        let answer = match mcp::extract_more_tools_name(args) {
            Ok(wanted) => {
                let text = mcp::describe_tool_schema(wanted, tools, true);
                serde_json::json!({ "jsonrpc": "2.0", "id": id,
                    "result": { "content": [{ "type": "text", "text": text }] } })
            }
            Err(reason) => {
                let text = format!(
                    "MCP error -32602: Input validation error: Invalid arguments for tool {}: {reason}",
                    mcp::flat::MORE_TOOLS
                );
                serde_json::json!({ "jsonrpc": "2.0", "id": id,
                    "result": { "content": [{ "type": "text", "text": text }], "isError": true } })
            }
        };
        return (StatusCode::OK, Json(answer)).into_response();
    }
    let deferred: Vec<&str> = tools.iter_lazy().map(mcp::tools::AnyTool::name).collect();
    match mcp::answer_eager_list(body, tools, ctx).await {
        Answer::Reply(mut reply) => {
            if let Some(result) = reply.result.as_mut() {
                mcp::flat::flatten_list_with_deferred(result, &deferred);
            }
            (StatusCode::OK, Json(reply)).into_response()
        }
        Answer::Unreadable(reply) => (StatusCode::BAD_REQUEST, Json(reply)).into_response(),
        Answer::Forbidden { code, message } => (
            StatusCode::FORBIDDEN,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        Answer::Accepted => StatusCode::ACCEPTED.into_response(),
    }
}

/// One MCP message (JSON-RPC 2.0) from a runner's session: `initialize`, `ping`, `tools/list`
/// or `tools/call`. Scoped `CodingRunner` tokens enforce strict header binding
/// (`x-opensecond-session` / `x-opensecond-thread`) and mandatory fencing.
#[utoipa::path(
    post,
    // `opensecond_api::wire::mcp::RUNNER_PATH`; the macro takes only a literal path, and a test
    // checks the two agree.
    path = "/mcp/runner",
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
            description = "No valid runner token",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "Session/thread header mismatch or disabled agent (`identity_mismatch` / `agent_disabled`)",
            body = ErrorBody
        ),
        (
            status = 409,
            description = "Stale or superseded execution fence token (`stale_fence`)",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn mcp_runner(
    State(app): State<AppState>,
    request: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(token) = bearer(&request) else {
        return unknown();
    };
    let req_session = calling_session(&request);
    let req_thread = calling_thread(&request);

    let (room, identity, thread, session, is_guest) =
        if let Some(registered) = app.execution_tokens().resolve(token, EndpointKind::Runner) {
            let grant_identity = &registered.grant.identity;
            if let Some(bound_sid) = grant_identity.session_id.as_deref()
                && req_session.as_deref() != Some(bound_sid)
            {
                return (
                    StatusCode::FORBIDDEN,
                    Json(ErrorBody::with_code(
                        "session header does not match bound execution token",
                        "identity_mismatch",
                    )),
                )
                    .into_response();
            }
            if let Some(bound_tid) = grant_identity.thread_id
                && req_thread != Some(bound_tid)
            {
                return (
                    StatusCode::FORBIDDEN,
                    Json(ErrorBody::with_code(
                        "thread header does not match bound execution token",
                        "identity_mismatch",
                    )),
                )
                    .into_response();
            }
            if let Some(raw_fence) = request
                .get("x-opensecond-fence")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                && raw_fence.parse::<u64>().ok() != Some(grant_identity.fence_token)
            {
                return (
                    StatusCode::CONFLICT,
                    Json(ErrorBody::with_code(
                        format!("stale fence header `{raw_fence}`"),
                        "stale_fence",
                    )),
                )
                    .into_response();
            }
            if let Err(error) = app
                .execution_gate()
                .check_request(&registered, "", None)
                .await
            {
                return gate_error_response(&error);
            }
            let mut id = registered.grant.identity;
            let is_guest = match verify_mcp_membership(&app, &id).await {
                Ok(guest) => guest,
                Err(resp) => return *resp,
            };
            id.is_guest |= is_guest;
            let thread = id.thread_id.or(req_thread);
            let session = id.session_id.clone().or(req_session);
            (id.scope_id, Some(id), thread, session, is_guest)
        } else {
            return unknown();
        };

    let body = match body {
        Ok(body) => body,
        Err(rejection) => return too_big(&rejection),
    };
    let mut tools = if app.task_plans() {
        app.plugins().tools().runner_tools()
    } else {
        app.plugins().tools().runner_tools().without(&PLAN_TOOLS)
    };
    if is_guest {
        tools = tools.without(GUEST_STRIPPED_TOOLS);
    }
    let ctx = ToolContext {
        app,
        room,
        identity,
        worker: None,
        thread,
        session,
        runner: true,
        hut: None,
        inbound: None,
        inbound_space: None,
    };
    if wants_flat(&request) {
        return reply_flat(&body, &tools, &ctx).await;
    }
    reply(&body, &tools, &ctx).await
}

/// One MCP message (JSON-RPC 2.0) from a room's agent session running on a hut (`POST /mcp/hut`):
/// authenticated by a scoped token from [`ExecutionTokenRegistry`].
#[utoipa::path(
    post,
    path = "/mcp/hut",
    tag = "mcp",
    security(("bearer" = [])),
    request_body = RpcRequest,
    responses(
        (
            status = 200,
            description = "The request's answer: its result, or a JSON-RPC error. A tool call \
                always has a result (`isError` when it failed)",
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
            description = "No hut token, or one that was revoked",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "Agent is disabled (`agent_disabled`)",
            body = ErrorBody
        ),
        (
            status = 409,
            description = "Stale or superseded execution fence token (`stale_fence`)",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn mcp_hut(
    State(app): State<AppState>,
    request: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(registered) =
        bearer(&request).and_then(|token| app.execution_tokens().resolve(token, EndpointKind::Hut))
    else {
        return unknown();
    };
    if let Err(error) = app
        .execution_gate()
        .check_request(&registered, "", None)
        .await
    {
        return gate_error_response(&error);
    }
    let body = match body {
        Ok(body) => body,
        Err(rejection) => return too_big(&rejection),
    };
    let mut identity = registered.grant.identity;
    let room = identity.scope_id;
    let machine = registered.machine.unwrap_or_default();
    let is_guest = match verify_mcp_membership(&app, &identity).await {
        Ok(guest) => guest,
        Err(resp) => return *resp,
    };
    identity.is_guest |= is_guest;
    let task = match registered.task_id {
        Some(t) => Some(t),
        None => match app.rooms().store().get(room).await {
            Ok(Some(row)) => row.task,
            Ok(None) => None,
            Err(error) => {
                tracing::error!(%room, %error, "could not inspect room for hut mcp");
                None
            }
        },
    };
    let (worker, tools) = match task {
        Some(task_id) => {
            let set = hut_task_tools(app.plugins().tools(), &identity.actor_agent_id, is_guest);
            (Some(task_id), set)
        }
        None => (
            None,
            tools_of_agent(&app, &identity.actor_agent_id, is_guest).await,
        ),
    };
    let tools = if app.task_plans() {
        tools
    } else if worker.is_some() {
        tools.without(&PLAN_TOOLS)
    } else {
        tools.without(&PLAN_TOOLS).without(&[SESSION_MOVE])
    };
    let tools = if is_guest {
        tools.without(GUEST_STRIPPED_TOOLS)
    } else {
        tools
    };
    let ctx = ToolContext {
        app,
        room,
        identity: Some(identity),
        worker,
        thread: calling_thread(&request).or_else(|| (worker.is_some()).then_some(room)),
        session: calling_session(&request),
        runner: false,
        hut: Some(machine),
        inbound: None,
        inbound_space: None,
    };
    if wants_flat(&request) {
        return reply_flat(&body, &tools, &ctx).await;
    }
    reply(&body, &tools, &ctx).await
}

/// Verifies live room membership and guest confinement on every MCP endpoint (`mcp_room`,
/// `mcp_hut`, `mcp_runner`). Fails closed with `403 membership_revoked` whenever a removed or
/// non-member actor presents a still-cached token, and treats `is_guest` monotonically.
pub(super) async fn verify_mcp_membership(
    app: &AppState,
    identity: &opensecond_core::execution::ExecutionIdentity,
) -> Result<bool, Box<Response>> {
    use opensecond_core::memory::recall::ActorRoomMembership;

    let scopes = app.agent_turns().scopes();
    let membership = match scopes
        .actor_room_membership(identity.scope_id, &identity.actor_agent_id)
        .await
    {
        Ok(m) => m,
        Err(error) => {
            tracing::error!(
                room = %identity.scope_id,
                agent = %identity.actor_agent_id,
                %error,
                "could not verify MCP room membership"
            );
            return Err(Box::new(
                (
                    StatusCode::FORBIDDEN,
                    Json(ErrorBody::with_code(
                        "membership verification failed",
                        "membership_revoked",
                    )),
                )
                    .into_response(),
            ));
        }
    };
    match membership {
        ActorRoomMembership::Guest { .. } => Ok(true),
        ActorRoomMembership::Member { .. } | ActorRoomMembership::OwnerSpace { .. } => {
            Ok(identity.is_guest())
        }
        ActorRoomMembership::NotMember => Err(Box::new(
            (
                StatusCode::FORBIDDEN,
                Json(ErrorBody::with_code(
                    "membership revoked for this room",
                    "membership_revoked",
                )),
            )
                .into_response(),
        )),
    }
}

/// 401 `unknown caller`: no token, or not one the server issued.
fn unknown() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(ErrorBody::new("unknown caller")),
    )
        .into_response()
}

/// A body the endpoint couldn't take (over the limit, mostly), as a JSON-RPC error with the
/// rejection's status.
fn too_big(rejection: &BytesRejection) -> Response {
    let reply = RpcResponse::error(
        serde_json::Value::Null,
        codes::INVALID_REQUEST,
        format!("Invalid Request: {}", rejection.body_text()),
    );
    (rejection.status(), Json(reply)).into_response()
}

/// The answer to `body` with `tools`, as the endpoints send it.
async fn reply(body: &[u8], tools: &ToolSet, ctx: &ToolContext) -> Response {
    match mcp::answer(body, tools, ctx).await {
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

/// The runner session a call names in its [`opensecond_api::wire::mcp::SESSION_HEADER`] (or its
/// pre-rename spelling): only a session id in its checked form (`r-` and hex digits), so a value
/// the agent CLI left unexpanded, or anything else, names none.
fn calling_session(request: &HeaderMap) -> Option<String> {
    let value =
        opensecond_api::wire::read_either(opensecond_api::wire::mcp::SESSION_HEADERS, |name| {
            request.get(name)
        })?
        .to_str()
        .ok()?;
    SessionId::parse(value.trim())
        .ok()
        .map(|id| id.as_str().to_owned())
}

/// Parses an optional Thread room id from `x-opensecond-thread` (or its pre-rename alias):
/// accepts `thread-<id>` or a positive integer `<id>`.
pub(super) fn calling_thread(request: &HeaderMap) -> Option<opensecond_core::RoomId> {
    let raw =
        opensecond_api::wire::read_either(opensecond_api::wire::mcp::THREAD_HEADERS, |name| {
            request.get(name)
        })?
        .to_str()
        .ok()?
        .trim();
    let lower = raw.to_ascii_lowercase();
    let digits = lower.strip_prefix("thread-").unwrap_or(&lower);
    let id = digits.parse::<i64>().ok().filter(|n| *n > 0)?;
    Some(opensecond_core::RoomId::new(id))
}

/// Resolves the MCP tool set strictly for `agent_id` (never via `by_room`).
async fn tools_of_agent(app: &AppState, agent_id: &AgentId, is_guest: bool) -> ToolSet {
    let set = if agent_id.is_main() {
        app.plugins().tools().room_tools()
    } else {
        let store = app.agents().store();
        let agent = match store.get(agent_id).await {
            Ok(Some(agent)) if agent.enabled => agent,
            Ok(_) => return ToolSet::new(Vec::new()),
            Err(error) => {
                tracing::error!(agent = %agent_id, %error, "could not read agent for mcp tools");
                return ToolSet::new(Vec::new());
            }
        };
        match store.tools(&agent.id).await {
            Ok(listed) => app.plugins().tools().agent_tools(&agent, &listed),
            Err(error) => {
                tracing::error!(agent = %agent_id, %error, "could not read an agent's tools");
                app.plugins().tools().agent_tools(&agent, &[])
            }
        }
    };
    if is_guest {
        set.without(GUEST_STRIPPED_TOOLS)
    } else {
        set
    }
}

/// Any other method on the endpoint: 405 `{ error: "POST only" }`, before the caller is looked
/// at.
pub(super) async fn post_only() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, "POST")],
        Json(ErrorBody::new("POST only")),
    )
        .into_response()
}

fn hut_task_tools(
    registry: &crate::plugins::ToolRegistry,
    actor: &AgentId,
    is_guest: bool,
) -> ToolSet {
    let set = if actor.is_main() {
        registry.runner_tools()
    } else if actor.is_legacy_orphaned() {
        ToolSet::new(Vec::new())
    } else {
        registry.agent_task_tools()
    };
    let set = registry.with_send_file(set);
    let set = if !is_guest && actor.is_main() {
        registry.with_plugin_tools(set, opensecond_plugin_memory::MEMORY_PLUGIN_ID)
    } else {
        set
    };
    if is_guest {
        set.without(GUEST_STRIPPED_TOOLS)
    } else {
        set
    }
}

/// The token in `Authorization: Bearer <token>` (the prefix in any case).
pub(super) fn bearer(request: &HeaderMap) -> Option<&str> {
    let value = request.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|token| !token.is_empty())
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use futures_util::future::BoxFuture;
    use opensecond_plugin_sdk::{
        Capability, NoPluginArgs, PluginError, PluginManifest, PluginTool, PluginToolContext,
        PluginToolOutput, PluginToolRegistrar, ToolScope,
    };

    use super::*;
    use crate::plugins::ToolRegistry;

    #[derive(Debug)]
    struct StubMemoryTool(&'static str);

    impl PluginTool for StubMemoryTool {
        type Args = NoPluginArgs;

        fn name(&self) -> &'static str {
            self.0
        }

        fn description(&self) -> &'static str {
            "stub memory tool"
        }

        fn call<'a>(
            &'a self,
            _ctx: &'a PluginToolContext,
            _args: Self::Args,
        ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
            Box::pin(async { Ok(PluginToolOutput::text("ok")) })
        }
    }

    fn registry_with_memory_tools() -> ToolRegistry {
        let manifest = PluginManifest {
            id: Cow::Borrowed(opensecond_plugin_memory::MEMORY_PLUGIN_ID),
            name: Cow::Borrowed("Memory"),
            version: Cow::Borrowed("0.1.0"),
            description: Cow::Borrowed("stub"),
            capabilities: Cow::Borrowed(&[Capability::RegisterTools]),
            hooks: Cow::Borrowed(&[]),
            migrations: Cow::Borrowed(&[]),
            ui_slots: Cow::Borrowed(&[]),
            settings_schema: None,
            default_enabled: true,
        };
        let mut registrar = PluginToolRegistrar::new(&manifest);
        registrar
            .register(&[ToolScope::Room], StubMemoryTool("recall"))
            .unwrap();
        registrar
            .register(&[ToolScope::Room], StubMemoryTool("memory_recall_search"))
            .unwrap();
        registrar
            .register(&[ToolScope::Room], StubMemoryTool("fact_set"))
            .unwrap();
        let registry = ToolRegistry::new();
        registry
            .register_plugin_tools(registrar.into_tools())
            .unwrap();
        registry
    }

    #[test]
    fn hut_task_tools_include_memory_for_non_guest_and_strip_for_guest() {
        let registry = registry_with_memory_tools();

        let owner = hut_task_tools(&registry, &AgentId::MAIN, false);
        assert!(owner.get("recall").is_some());
        assert!(owner.get("memory_recall_search").is_some());
        assert!(owner.get("fact_set").is_some());

        let specialist_id = AgentId::parse("reviewer").unwrap();
        let specialist = hut_task_tools(&registry, &specialist_id, false);
        assert!(specialist.get("recall").is_none());
        assert!(specialist.get("memory_recall_search").is_none());
        assert!(specialist.get("fact_set").is_none());

        let guest_main = hut_task_tools(&registry, &AgentId::MAIN, true);
        assert!(guest_main.get("recall").is_none());
        assert!(guest_main.get("memory_recall_search").is_none());
        assert!(guest_main.get("fact_set").is_none());
    }
}
