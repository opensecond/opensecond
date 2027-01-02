//! The inbound MCP gateway (ADR 0046): `POST /mcp/external`, the MCP endpoint outside AI
//! clients call; its RFC 9728 protected-resource metadata under `/.well-known`; and
//! `/api/connections/inbound`, where the owner makes and revokes the clients' grants.

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::inbound::{
    InboundClientCreate, InboundClientCreated, InboundClientsPage, InboundMemoryConfig,
    ProtectedResourceMetadata, SCOPE_MEMORY_READ, SCOPE_MEMORY_WRITE, SCOPE_TOOLS,
};
use opensecond_api::mcp::{RpcRequest, RpcResponse};
use opensecond_core::memory::external::ExternalMemorySettings;
use serde_json::{Value, json};

use super::mcp::bearer;
use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::mcp::tools::{ToolContext, ToolSet};
use crate::mcp::{self, Answer};
use crate::services::connections::ConnectionError;
use crate::services::connections::ConnectionService;
use crate::services::connections::inbound::{
    EXTERNAL_JOBQ_READ_TOOLS, EXTERNAL_JOBQ_WRITE_TOOLS, EXTERNAL_MEMORY_READ_TOOLS,
    EXTERNAL_MEMORY_WRITE_TOOLS, EXTERNAL_TOOLS, InboundCaller, InboundRefusal,
    is_external_jobq_tool, is_external_memory_tool,
};

fn connections_or_503(app: &AppState) -> Result<&ConnectionService, Box<Response>> {
    app.connections().ok_or_else(|| {
        Box::new(crate::routes::connections::refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "Connections service unavailable.",
        ))
    })
}

/// RFC 9728 protected-resource metadata for the server: its one protected resource,
/// `/mcp/external`, the authorization server that issues tokens for it, and its scopes.
#[utoipa::path(
    get,
    path = "/.well-known/oauth-protected-resource",
    tag = "mcp",
    responses(
        (status = 200, description = "The metadata (RFC 9728)", body = ProtectedResourceMetadata),
    )
)]
pub(super) async fn protected_resource(State(app): State<AppState>) -> Response {
    let connections = match connections_or_503(&app) {
        Ok(connections) => connections,
        Err(response) => return *response,
    };
    Json(connections.protected_resource()).into_response()
}

/// RFC 9728 protected-resource metadata for `/mcp/external` (RFC 9728 Section 3.1: the
/// resource's path after the well-known prefix), the address the `401` challenge names.
#[utoipa::path(
    get,
    path = "/.well-known/oauth-protected-resource/mcp/external",
    tag = "mcp",
    responses(
        (status = 200, description = "The metadata (RFC 9728)", body = ProtectedResourceMetadata),
    )
)]
pub(super) async fn protected_resource_mcp(State(app): State<AppState>) -> Response {
    let connections = match connections_or_503(&app) {
        Ok(connections) => connections,
        Err(response) => return *response,
    };
    Json(connections.protected_resource()).into_response()
}

/// One MCP message (JSON-RPC 2.0) from an outside AI client: `initialize`, `ping`,
/// `tools/list` or `tools/call`. The bearer is a client grant made in Connections, or an
/// account token issued for exactly this resource. Every tool call goes through the
/// connection gate, bound to the client's Spaces and scopes (a tool's `space` argument picks
/// one of them), and leaves a ledger row naming the client.
#[utoipa::path(
    post,
    path = "/mcp/external",
    tag = "mcp",
    security(("bearer" = [])),
    request_body = RpcRequest,
    responses(
        (
            status = 200,
            description = "The request's answer: its result, or a JSON-RPC error. A tool call \
                always has a result, `isError` when it failed or the gate refused it",
            body = RpcResponse
        ),
        (status = 202, description = "A notification, taken; no body"),
        (
            status = 400,
            description = "Not JSON, or not one JSON-RPC message (a JSON-RPC error)",
            body = RpcResponse
        ),
        (
            status = 401,
            description = "No token, or one the gateway doesn't take: unknown, revoked, \
                expired, from another issuer, or for another audience",
            body = ErrorBody,
            headers(("WWW-Authenticate" = String, description = "`Bearer resource_metadata=\"<this server>/.well-known/oauth-protected-resource/mcp/external\"`, with `error=\"invalid_token\"` when a token was sent"))
        ),
        (
            status = 403,
            description = "An account token that grants none of mcp:read, mcp:tools, memory:read and memory:write",
            body = ErrorBody,
            headers(("WWW-Authenticate" = String, description = "`Bearer error=\"insufficient_scope\"`, with the scopes and the metadata's address"))
        ),
    )
)]
pub(super) async fn mcp_external(
    State(app): State<AppState>,
    request: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let connections = match connections_or_503(&app) {
        Ok(connections) => connections,
        Err(response) => return *response,
    };
    let caller = match connections.inbound_caller(bearer(&request)).await {
        Ok(caller) => caller,
        Err(refusal) => return challenge(&app, &refusal),
    };
    let body = match body {
        Ok(body) => body,
        Err(rejection) => {
            let reply = RpcResponse::error(
                Value::Null,
                opensecond_api::mcp::codes::INVALID_REQUEST,
                format!("Invalid Request: {}", rejection.body_text()),
            );
            return (rejection.status(), Json(reply)).into_response();
        }
    };
    let tools = external_tools(&app, &caller);
    let memory_settings = connections
        .external_memory_settings()
        .await
        .unwrap_or_default();
    let room = connections
        .home_room(caller.default_space())
        .await
        .unwrap_or(opensecond_core::RoomId::MAIN);
    let ctx = ToolContext {
        app,
        room,
        identity: None,
        worker: None,
        thread: None,
        session: None,
        runner: false,
        hut: None,
        inbound: Some(caller.clone()),
        inbound_space: None,
    };
    match mcp::answer(&body, &tools, &ctx).await {
        Answer::Reply(mut reply) => {
            if let Some(result) = reply.result.as_mut() {
                with_space_argument(result, &caller, &memory_settings);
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

/// The tools outside clients get: the room's connection-bound tools plus the Space-scoped
/// external memory tools (filtered per-caller and kill-switch on `tools/list`), plus enabled
/// `jobq` extension tools gated by `mcp:read` / `mcp:tools`.
fn external_tools(app: &AppState, caller: &InboundCaller) -> ToolSet {
    let mut set = app.plugins().tools().external_tools(&EXTERNAL_TOOLS);
    if caller.has_connection_scope() {
        let mut jobq_set = app
            .plugins()
            .tools()
            .with_plugin_tools(ToolSet::new(Vec::new()), "jobq");
        if !caller.has_scope(SCOPE_TOOLS) {
            jobq_set = jobq_set.without(&EXTERNAL_JOBQ_WRITE_TOOLS);
        }
        set.extend(jobq_set.into_all_tools());
    }
    set
}

/// Filters a `tools/list` result to the caller's scopes and external memory opt-in, and attaches
/// each tool's `space` argument enum.
fn with_space_argument(
    result: &mut Value,
    caller: &InboundCaller,
    memory_settings: &ExternalMemorySettings,
) {
    let Some(tools) = result.get_mut("tools").and_then(Value::as_array_mut) else {
        return;
    };
    let spaces: Vec<i64> = caller.spaces.iter().map(|s| s.get()).collect();
    let memory_spaces: Vec<i64> = if memory_settings.external_memory_enabled {
        caller
            .spaces
            .iter()
            .filter(|s| memory_settings.allowed_spaces.contains(s))
            .map(|s| s.get())
            .collect()
    } else {
        Vec::new()
    };
    let show_connections = caller.has_connection_scope();
    let show_tools = caller.has_scope(SCOPE_TOOLS);
    let show_mem_read = !memory_spaces.is_empty() && caller.has_scope(SCOPE_MEMORY_READ);
    let show_mem_write = !memory_spaces.is_empty() && caller.has_scope(SCOPE_MEMORY_WRITE);
    tools.retain(|tool| {
        let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
        if EXTERNAL_TOOLS.contains(&name) || EXTERNAL_JOBQ_READ_TOOLS.contains(&name) {
            show_connections
        } else if EXTERNAL_JOBQ_WRITE_TOOLS.contains(&name) {
            show_tools
        } else if EXTERNAL_MEMORY_READ_TOOLS.contains(&name) {
            show_mem_read
        } else if EXTERNAL_MEMORY_WRITE_TOOLS.contains(&name) {
            show_mem_write
        } else {
            false
        }
    });
    for tool in tools {
        let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
        if is_external_jobq_tool(name) {
            continue;
        }
        let is_memory = is_external_memory_tool(name);
        let enum_spaces = if is_memory { &memory_spaces } else { &spaces };
        if let Some(properties) = tool
            .pointer_mut("/inputSchema/properties")
            .and_then(Value::as_object_mut)
        {
            properties.insert(
                "space".to_owned(),
                json!({
                    "type": "integer",
                    "enum": enum_spaces,
                    "description": "The Space this call acts in; left out: the first one.",
                }),
            );
        }
    }
}

/// `401` (or `403` for a token without a gateway scope) with the RFC 9728 challenge.
fn challenge(app: &AppState, refusal: &InboundRefusal) -> Response {
    let Some(connections) = app.connections() else {
        return crate::routes::connections::refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "Connections service unavailable.",
        );
    };
    let metadata = connections.inbound_metadata_url();
    let (status, value, words) = match refusal {
        InboundRefusal::Missing => (
            StatusCode::UNAUTHORIZED,
            format!("Bearer resource_metadata=\"{metadata}\""),
            "A bearer token is required.".to_owned(),
        ),
        InboundRefusal::Invalid(why) => (
            StatusCode::UNAUTHORIZED,
            format!(
                "Bearer resource_metadata=\"{metadata}\", error=\"invalid_token\", \
                 error_description=\"{}\"",
                why.replace('"', "'")
            ),
            format!("The token isn't taken: {why}."),
        ),
        InboundRefusal::InsufficientScope => (
            StatusCode::FORBIDDEN,
            format!(
                "Bearer resource_metadata=\"{metadata}\", error=\"insufficient_scope\", \
                 scope=\"mcp:read mcp:tools memory:read memory:write\""
            ),
            "The token grants none of mcp:read, mcp:tools, memory:read or memory:write.".to_owned(),
        ),
    };
    let mut response = (status, Json(ErrorBody::new(&words))).into_response();
    if let Ok(value) = HeaderValue::from_str(&value) {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

/// Every outside AI client's grant: its Spaces and scopes, when it last called, and whether
/// it was revoked.
#[utoipa::path(
    get,
    path = "/api/connections/inbound",
    tag = "connections",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every grant, revoked ones too, oldest first", body = InboundClientsPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let connections = match connections_or_503(&app) {
        Ok(connections) => connections,
        Err(response) => return *response,
    };
    match connections.inbound_clients().await {
        Ok(page) => Json(page).into_response(),
        Err(error) => crate::routes::connections::failure(&error),
    }
}

/// Makes a revocable grant for an outside AI client, bound to the Spaces and scopes chosen.
/// Its bearer token is in this answer only: the server keeps only its SHA-256.
#[utoipa::path(
    post,
    path = "/api/connections/inbound",
    tag = "connections",
    security(("bearer" = [])),
    request_body = InboundClientCreate,
    responses(
        (status = 201, description = "The grant and its token, shown this once", body = InboundClientCreated),
        (status = 400, description = "No name, no Space, an unknown Space or an unknown scope", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn create(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<InboundClientCreate>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let create = match body {
        Ok(Valid(create)) => create,
        Err(error) => return error.into_response(),
    };
    let connections = match connections_or_503(&app) {
        Ok(connections) => connections,
        Err(response) => return *response,
    };
    match connections.create_inbound(&create).await {
        Ok(made) => (StatusCode::CREATED, Json(made)).into_response(),
        Err(error) => crate::routes::connections::failure(&error),
    }
}

/// Revokes a grant at once: the client's next call is refused with `401`. The grant stays
/// listed (revoked), and its ledger rows stay.
#[utoipa::path(
    delete,
    path = "/api/connections/inbound/{id}",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The grant's id")),
    responses(
        (status = 204, description = "Revoked"),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such grant", body = ErrorBody),
    )
)]
pub(super) async fn revoke(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return crate::routes::connections::refusal(StatusCode::NOT_FOUND, "No such client grant.");
    };
    let connections = match connections_or_503(&app) {
        Ok(connections) => connections,
        Err(response) => return *response,
    };
    match connections.revoke_inbound(id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(ConnectionError::NotFound) => {
            crate::routes::connections::refusal(StatusCode::NOT_FOUND, "No such client grant.")
        }
        Err(error) => crate::routes::connections::failure(&error),
    }
}

/// Reads the server-wide external memory sharing config (master switch and opted-in Spaces).
#[utoipa::path(
    get,
    path = "/api/connections/inbound/memory",
    tag = "connections",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "External memory sharing config (OFF and empty by default)", body = InboundMemoryConfig),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn memory_config(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let connections = match connections_or_503(&app) {
        Ok(connections) => connections,
        Err(response) => return *response,
    };
    match connections.inbound_memory_config().await {
        Ok(config) => Json(config).into_response(),
        Err(error) => crate::routes::connections::failure(&error),
    }
}

/// Updates the server-wide external memory sharing config (master switch and opted-in Spaces).
/// Toggling `externalMemoryEnabled` off immediately cuts off active tokens.
#[utoipa::path(
    put,
    path = "/api/connections/inbound/memory",
    tag = "connections",
    security(("bearer" = [])),
    request_body = InboundMemoryConfig,
    responses(
        (status = 200, description = "The saved external memory sharing config", body = InboundMemoryConfig),
        (status = 400, description = "An unknown or invalid Space id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn update_memory_config(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<InboundMemoryConfig>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let config = match body {
        Ok(Valid(config)) => config,
        Err(error) => return error.into_response(),
    };
    let connections = match connections_or_503(&app) {
        Ok(connections) => connections,
        Err(response) => return *response,
    };
    match connections.update_inbound_memory_config(&config).await {
        Ok(saved) => Json(saved).into_response(),
        Err(error) => crate::routes::connections::failure(&error),
    }
}
