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
    InboundClientCreate, InboundClientCreated, InboundClientsPage, ProtectedResourceMetadata,
};
use opensecond_api::mcp::{RpcRequest, RpcResponse};
use serde_json::{Value, json};

use super::mcp::bearer;
use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::mcp::tools::{ToolContext, ToolSet};
use crate::mcp::{self, Answer};
use crate::services::connections::ConnectionError;
use crate::services::connections::inbound::{EXTERNAL_TOOLS, InboundCaller, InboundRefusal};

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
    Json(app.connections().protected_resource()).into_response()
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
    Json(app.connections().protected_resource()).into_response()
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
            description = "An account token that grants none of mcp:read and mcp:tools",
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
    let caller = match app.connections().inbound_caller(bearer(&request)).await {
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
    let tools = external_tools(&app);
    let room = app
        .connections()
        .home_room(caller.default_space())
        .await
        .unwrap_or(opensecond_core::RoomId::MAIN);
    let ctx = ToolContext {
        app,
        room,
        worker: None,
        session: None,
        runner: false,
        hut: None,
        inbound: Some(caller.clone()),
        inbound_space: None,
    };
    match mcp::answer(&body, &tools, &ctx).await {
        Answer::Reply(mut reply) => {
            if let Some(result) = reply.result.as_mut() {
                with_space_argument(result, &caller);
            }
            (StatusCode::OK, Json(reply)).into_response()
        }
        Answer::Unreadable(reply) => (StatusCode::BAD_REQUEST, Json(reply)).into_response(),
        Answer::Accepted => StatusCode::ACCEPTED.into_response(),
    }
}

/// The tools outside clients get: the room's tools that bind to a connection.
fn external_tools(app: &AppState) -> ToolSet {
    let all = app.plugins().tools().room_tools();
    let others: Vec<String> = all
        .iter()
        .map(|tool| tool.name().to_owned())
        .filter(|name| !EXTERNAL_TOOLS.contains(&name.as_str()))
        .collect();
    let others: Vec<&str> = others.iter().map(String::as_str).collect();
    all.without(&others)
}

/// A `tools/list` result with each tool's `space` argument: the Space the call acts in, one of
/// the client's.
fn with_space_argument(result: &mut Value, caller: &InboundCaller) {
    let Some(tools) = result.get_mut("tools").and_then(Value::as_array_mut) else {
        return;
    };
    let spaces: Vec<i64> = caller.spaces.iter().map(|s| s.get()).collect();
    for tool in tools {
        if let Some(properties) = tool
            .pointer_mut("/inputSchema/properties")
            .and_then(Value::as_object_mut)
        {
            properties.insert(
                "space".to_owned(),
                json!({
                    "type": "integer",
                    "enum": spaces,
                    "description": "The Space this call acts in; left out: the first one.",
                }),
            );
        }
    }
}

/// `401` (or `403` for a token without a gateway scope) with the RFC 9728 challenge.
fn challenge(app: &AppState, refusal: &InboundRefusal) -> Response {
    let metadata = app.connections().inbound_metadata_url();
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
                 scope=\"mcp:read mcp:tools\""
            ),
            "The token grants neither mcp:read nor mcp:tools.".to_owned(),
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
    match app.connections().inbound_clients().await {
        Ok(page) => Json(page).into_response(),
        Err(error) => super::connections::failure(&error),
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
    match app.connections().create_inbound(&create).await {
        Ok(made) => (StatusCode::CREATED, Json(made)).into_response(),
        Err(error) => super::connections::failure(&error),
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
        return super::connections::refusal(StatusCode::NOT_FOUND, "No such client grant.");
    };
    match app.connections().revoke_inbound(id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(ConnectionError::NotFound) => {
            super::connections::refusal(StatusCode::NOT_FOUND, "No such client grant.")
        }
        Err(error) => super::connections::failure(&error),
    }
}
