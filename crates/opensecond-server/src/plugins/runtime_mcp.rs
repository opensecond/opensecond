//! Runtime MCP client bridge for drop-in extensions loaded by [`RuntimeExtensionLoader`].
//!
//! Discovers and invokes tools over loopback-only Streamable HTTP JSON-RPC 2.0 (`initialize`,
//! best-effort `notifications/initialized`, `tools/list`, and `tools/call`) with zero
//! recompilation. Every endpoint URL is re-validated with `validate_loopback_base_url` right
//! before dialing, remote peer IPs are checked to be loopback, HTTP redirects are blocked,
//! response bodies are capped at [`MAX_RUNTIME_MCP_BYTES`], and each extension runs under a
//! strict [`RUNTIME_MCP_TIMEOUT`] deadline so an unreachable sibling degrades in isolation.

use std::time::Duration;

use opensecond_api::mcp::{
    JSONRPC, PROTOCOL_VERSIONS, RpcRequest, RpcResponse, ToolsList, methods,
};
use reqwest::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::task::JoinSet;
use url::Url;

use crate::plugins::external::ssrf::{MAX_MCP_BYTES, validate_loopback_base_url};
use crate::plugins::runtime_loader::{
    HEALTH_HEALTHY, RuntimeExtensionEntry, RuntimeExtensionLoader, is_valid_runtime_id,
};

/// Server identifier prefix used to expose drop-in runtime extensions via `mcp_tools` and
/// `mcp_call` (`runtime:<extension_id>`).
pub const RUNTIME_SERVER_PREFIX: &str = "runtime:";

/// Strict per-extension timeout covering the MCP handshake and request.
pub const RUNTIME_MCP_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum accepted HTTP response body size from a runtime extension MCP endpoint (`512 KiB`).
pub const MAX_RUNTIME_MCP_BYTES: usize = MAX_MCP_BYTES;

const MAX_TOOL_NAME_BYTES: usize = 200;
const MAX_SESSION_ID_BYTES: usize = 256;
const MCP_CLIENT_NAME: &str = "OpenSecond";
const MCP_SESSION_HEADER: &str = "mcp-session-id";
const INITIALIZE_RPC_ID: u64 = 1;
const REQUEST_RPC_ID: u64 = 2;

/// Tool metadata discovered from a healthy, enabled drop-in runtime extension's MCP endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeMcpTool {
    /// Owning runtime extension identifier.
    pub extension_id: String,
    /// Human-readable runtime extension name.
    pub extension_name: String,
    /// Namespaced MCP server identifier (`runtime:<extension_id>`).
    pub server_id: String,
    /// Tool name reported by `tools/list`.
    pub name: String,
    /// Human-readable tool description.
    pub description: String,
    /// JSON Schema describing the tool's input arguments.
    pub input_schema: Value,
}

/// Formats the namespaced MCP server identifier for `extension_id`.
#[must_use]
pub fn format_runtime_server_id(extension_id: &str) -> String {
    format!("{RUNTIME_SERVER_PREFIX}{extension_id}")
}

/// Extracts `<extension_id>` when `server` addresses a runtime extension (`runtime:<ext_id>`).
#[must_use]
pub fn parse_runtime_server_id(server: &str) -> Option<&str> {
    server.trim().strip_prefix(RUNTIME_SERVER_PREFIX)
}

/// Lists MCP tools from every healthy, enabled runtime extension with a valid loopback `mcpUrl`
/// (optionally filtered to a single `extension_id`).
///
/// Extensions are queried concurrently with per-extension timeouts; unreachable or invalid
/// extensions are logged and skipped without affecting healthy siblings.
pub async fn list_runtime_mcp_tools(
    loader: &RuntimeExtensionLoader,
    client: &Client,
    extension_id: Option<&str>,
) -> Vec<RuntimeMcpTool> {
    if let Some(target) = extension_id
        && !is_valid_runtime_id(target)
    {
        return Vec::new();
    }

    let targets: Vec<(String, String, String)> = loader
        .list()
        .extensions
        .into_iter()
        .filter(|entry| {
            extension_id.is_none_or(|target| entry.id == target) && is_mcp_eligible(entry)
        })
        .filter_map(|entry| entry.mcp_url.map(|url| (entry.id, entry.name, url)))
        .collect();

    if targets.is_empty() {
        return Vec::new();
    }

    let mut set = JoinSet::new();
    for (id, name, raw_url) in targets {
        let client = client.clone();
        set.spawn(async move {
            let result = tokio::time::timeout(
                RUNTIME_MCP_TIMEOUT,
                fetch_extension_tools(&client, &id, &name, &raw_url),
            )
            .await;
            match result {
                Ok(Ok(tools)) => tools,
                Ok(Err(reason)) => {
                    tracing::warn!(
                        extension_id = %id,
                        %reason,
                        "runtime MCP tools discovery failed; isolating extension"
                    );
                    Vec::new()
                }
                Err(_) => {
                    tracing::warn!(
                        extension_id = %id,
                        timeout_secs = RUNTIME_MCP_TIMEOUT.as_secs(),
                        "runtime MCP tools discovery timed out; isolating extension"
                    );
                    Vec::new()
                }
            }
        });
    }

    let mut discovered = Vec::new();
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(mut tools) => discovered.append(&mut tools),
            Err(err) => {
                tracing::warn!(error = %err, "runtime MCP discovery task failed");
            }
        }
    }

    discovered.sort_by(|left, right| {
        left.extension_id
            .cmp(&right.extension_id)
            .then_with(|| left.name.cmp(&right.name))
    });
    discovered
}

/// Invokes `tool_name` on a healthy, enabled runtime extension's validated loopback MCP server.
///
/// # Errors
///
/// Returns a human-readable diagnostic when the extension is unknown, disabled, degraded, lacks
/// a valid loopback `mcpUrl`, fails SSRF checks, times out, returns a redirect/oversized body,
/// or reports a JSON-RPC error.
pub async fn call_runtime_mcp_tool(
    loader: &RuntimeExtensionLoader,
    client: &Client,
    extension_id: &str,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, String> {
    if !is_valid_runtime_id(extension_id) {
        return Err(format!("invalid runtime extension id '{extension_id}'"));
    }
    let tool_name = tool_name.trim();
    if tool_name.is_empty() || tool_name.len() > MAX_TOOL_NAME_BYTES {
        return Err("tool name must be between 1 and 200 bytes".to_owned());
    }
    let args_map = normalize_arguments(arguments)?;

    let entry = loader
        .list()
        .extensions
        .into_iter()
        .find(|item| item.id == extension_id)
        .ok_or_else(|| format!("runtime extension '{extension_id}' is not loaded"))?;

    if !entry.enabled {
        return Err(format!("runtime extension '{extension_id}' is disabled"));
    }
    if entry.health_status != HEALTH_HEALTHY {
        return Err(format!(
            "runtime extension '{extension_id}' is not healthy ({})",
            entry.health_status
        ));
    }
    let raw_url = entry.mcp_url.as_deref().ok_or_else(|| {
        format!("runtime extension '{extension_id}' does not declare a valid loopback mcpUrl")
    })?;
    let mcp_url = validate_loopback_base_url(raw_url)
        .map_err(|err| format!("rejected mcpUrl for '{extension_id}': {err}"))?;

    let call = invoke_extension_tool(client, &mcp_url, tool_name, args_map);
    tokio::time::timeout(RUNTIME_MCP_TIMEOUT, call)
        .await
        .map_err(|_| {
            format!(
                "runtime MCP call timed out after {}s",
                RUNTIME_MCP_TIMEOUT.as_secs()
            )
        })?
}

fn is_mcp_eligible(entry: &RuntimeExtensionEntry) -> bool {
    entry.enabled
        && entry.health_status == HEALTH_HEALTHY
        && entry
            .mcp_url
            .as_deref()
            .is_some_and(|url| !url.trim().is_empty())
}

fn normalize_arguments(arguments: Value) -> Result<Map<String, Value>, String> {
    match arguments {
        Value::Object(map) => Ok(map),
        Value::Null => Ok(Map::new()),
        other => Err(format!("expected JSON object arguments, got {other}")),
    }
}

async fn fetch_extension_tools(
    client: &Client,
    extension_id: &str,
    extension_name: &str,
    raw_url: &str,
) -> Result<Vec<RuntimeMcpTool>, String> {
    let mcp_url = validate_loopback_base_url(raw_url)
        .map_err(|err| format!("rejected mcpUrl for '{extension_id}': {err}"))?;
    let session_id = initialize_session(client, &mcp_url).await?;

    let list_req = RpcRequest {
        jsonrpc: JSONRPC.to_owned(),
        id: Some(Value::from(REQUEST_RPC_ID)),
        method: methods::TOOLS_LIST.to_owned(),
        params: None,
    };
    let (status, _, body) =
        post_json_rpc(client, &mcp_url, &list_req, session_id.as_deref()).await?;
    if !(200..300).contains(&status) {
        return Err(format!("MCP tools/list returned HTTP {status}"));
    }

    let rpc_resp = parse_rpc_response(&body, REQUEST_RPC_ID)?;
    if let Some(err) = rpc_resp.error {
        return Err(format!(
            "MCP tools/list error {}: {}",
            err.code, err.message
        ));
    }
    let Some(result) = rpc_resp.result else {
        return Ok(Vec::new());
    };
    let list: ToolsList = serde_json::from_value(result)
        .map_err(|err| format!("invalid MCP tools/list result: {err}"))?;
    let server_id = format_runtime_server_id(extension_id);

    Ok(list
        .tools
        .into_iter()
        .map(|tool| RuntimeMcpTool {
            extension_id: extension_id.to_owned(),
            extension_name: extension_name.to_owned(),
            server_id: server_id.clone(),
            name: tool.name,
            description: tool.description,
            input_schema: tool.input_schema,
        })
        .collect())
}

async fn invoke_extension_tool(
    client: &Client,
    mcp_url: &Url,
    tool_name: &str,
    arguments: Map<String, Value>,
) -> Result<Value, String> {
    let session_id = initialize_session(client, mcp_url).await?;

    let call_req = RpcRequest {
        jsonrpc: JSONRPC.to_owned(),
        id: Some(Value::from(REQUEST_RPC_ID)),
        method: methods::TOOLS_CALL.to_owned(),
        params: Some(json!({
            "name": tool_name,
            "arguments": arguments,
        })),
    };
    let (status, _, body) =
        post_json_rpc(client, mcp_url, &call_req, session_id.as_deref()).await?;
    if !(200..300).contains(&status) {
        return Err(format!("MCP tools/call returned HTTP {status}"));
    }

    let rpc_resp = parse_rpc_response(&body, REQUEST_RPC_ID)?;
    if let Some(err) = rpc_resp.error {
        return Err(format!(
            "MCP tools/call error {}: {}",
            err.code, err.message
        ));
    }
    rpc_resp
        .result
        .ok_or_else(|| "MCP tools/call response missing result and error".to_owned())
}

async fn initialize_session(client: &Client, mcp_url: &Url) -> Result<Option<String>, String> {
    let init_req = RpcRequest {
        jsonrpc: JSONRPC.to_owned(),
        id: Some(Value::from(INITIALIZE_RPC_ID)),
        method: methods::INITIALIZE.to_owned(),
        params: Some(json!({
            "protocolVersion": PROTOCOL_VERSIONS[0],
            "capabilities": {},
            "clientInfo": {
                "name": MCP_CLIENT_NAME,
                "version": env!("CARGO_PKG_VERSION"),
            }
        })),
    };
    let (status, session_id, body) = post_json_rpc(client, mcp_url, &init_req, None).await?;
    if !(200..300).contains(&status) {
        return Err(format!("MCP initialize returned HTTP {status}"));
    }
    let rpc_resp = parse_rpc_response(&body, INITIALIZE_RPC_ID)?;
    if let Some(err) = rpc_resp.error {
        return Err(format!(
            "MCP initialize error {}: {}",
            err.code, err.message
        ));
    }
    if rpc_resp.result.is_none() {
        return Err("MCP initialize response missing result".to_owned());
    }

    let initialized = RpcRequest {
        jsonrpc: JSONRPC.to_owned(),
        id: None,
        method: methods::INITIALIZED.to_owned(),
        params: None,
    };
    if let Err(reason) = post_json_rpc(client, mcp_url, &initialized, session_id.as_deref()).await {
        tracing::debug!(
            url = %mcp_url,
            %reason,
            "runtime MCP notifications/initialized skipped"
        );
    }

    Ok(session_id)
}

async fn post_json_rpc(
    client: &Client,
    mcp_url: &Url,
    payload: &RpcRequest,
    session_id: Option<&str>,
) -> Result<(u16, Option<String>, Vec<u8>), String> {
    let target = validate_loopback_base_url(mcp_url.as_str())
        .map_err(|err| format!("SSRF protection rejected mcpUrl: {err}"))?;
    let req_bytes = serde_json::to_vec(payload)
        .map_err(|err| format!("failed to serialize MCP request: {err}"))?;

    let mut request = client
        .post(target)
        .timeout(RUNTIME_MCP_TIMEOUT)
        .header(ACCEPT, "application/json, text/event-stream")
        .header(CONTENT_TYPE, "application/json")
        .body(req_bytes);
    if let Some(sid) = session_id {
        request = request.header(MCP_SESSION_HEADER, sid);
    }

    let mut response = request
        .send()
        .await
        .map_err(|err| format!("runtime MCP endpoint unreachable: {err}"))?;

    if let Some(remote) = response.remote_addr()
        && !remote.ip().is_loopback()
    {
        return Err(format!(
            "SSRF protection blocked non-loopback peer {}",
            remote.ip()
        ));
    }

    let status = response.status();
    if status.is_redirection() {
        return Err(format!(
            "runtime MCP endpoint returned forbidden HTTP redirect ({})",
            status.as_u16()
        ));
    }

    let returned_session = response
        .headers()
        .get(MCP_SESSION_HEADER)
        .and_then(|val| val.to_str().ok())
        .map(str::trim)
        .filter(|sid| {
            !sid.is_empty()
                && sid.len() <= MAX_SESSION_ID_BYTES
                && !sid.chars().any(char::is_control)
        })
        .map(str::to_owned);

    if let Some(len) = response.content_length()
        && usize::try_from(len).is_ok_and(|n| n > MAX_RUNTIME_MCP_BYTES)
    {
        return Err(format!(
            "runtime MCP response exceeded {MAX_RUNTIME_MCP_BYTES} byte limit"
        ));
    }

    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| format!("failed reading runtime MCP response: {err}"))?
    {
        let Some(next_len) = buf.len().checked_add(chunk.len()) else {
            return Err(format!(
                "runtime MCP response exceeded {MAX_RUNTIME_MCP_BYTES} byte limit"
            ));
        };
        if next_len > MAX_RUNTIME_MCP_BYTES {
            return Err(format!(
                "runtime MCP response exceeded {MAX_RUNTIME_MCP_BYTES} byte limit"
            ));
        }
        buf.extend_from_slice(&chunk);
    }

    Ok((status.as_u16(), returned_session, buf))
}

fn parse_rpc_response(bytes: &[u8], expected_id: u64) -> Result<RpcResponse, String> {
    let trimmed = bytes.trim_ascii();
    if trimmed.is_empty() {
        return Err("runtime MCP response body was empty".to_owned());
    }
    let json_err = match serde_json::from_slice::<RpcResponse>(trimmed) {
        Ok(resp) => return Ok(resp),
        Err(err) => err,
    };

    if let Some(resp) = parse_sse_rpc_response(trimmed, expected_id) {
        return Ok(resp);
    }

    Err(format!("invalid MCP JSON-RPC response: {json_err}"))
}

fn parse_sse_rpc_response(bytes: &[u8], expected_id: u64) -> Option<RpcResponse> {
    let text = std::str::from_utf8(bytes).ok()?;
    let target_id = Value::from(expected_id);
    let mut data_lines: Vec<&str> = Vec::new();
    let mut fallback: Option<RpcResponse> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            if let Some(resp) = try_parse_sse_event(&mut data_lines) {
                if resp.id == target_id {
                    return Some(resp);
                }
                fallback = Some(resp);
            }
            continue;
        }
        if let Some(data) = line.strip_prefix("data:") {
            data_lines.push(data.strip_prefix(' ').unwrap_or(data));
        }
    }

    if let Some(resp) = try_parse_sse_event(&mut data_lines) {
        if resp.id == target_id {
            return Some(resp);
        }
        fallback = Some(resp);
    }
    fallback
}

fn try_parse_sse_event(data_lines: &mut Vec<&str>) -> Option<RpcResponse> {
    if data_lines.is_empty() {
        return None;
    }
    let payload = data_lines.join("\n");
    data_lines.clear();
    serde_json::from_str::<RpcResponse>(&payload).ok()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use axum::Router;
    use axum::extract::Json;
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use tokio::net::TcpListener;

    use super::*;

    fn write_manifest(root: &Path, dir_name: &str, manifest: &Value) {
        let dir = root.join(dir_name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    }

    async fn spawn_mock_mcp_server(handler: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            drop(axum::serve(listener, handler).await);
        });
        format!("http://{addr}/mcp")
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "test-only mock loopback MCP server"
    )]
    fn mcp_router<H, T>(handler: H) -> Router
    where
        H: axum::handler::Handler<T, ()>,
        T: 'static,
    {
        Router::new().route("/mcp", post(handler))
    }

    async fn echo_json_handler(headers: HeaderMap, Json(req): Json<RpcRequest>) -> Response {
        match req.method.as_str() {
            methods::INITIALIZE => {
                let id = req.id.unwrap_or(Value::Null);
                let body = RpcResponse::result(
                    id,
                    json!({
                        "protocolVersion": PROTOCOL_VERSIONS[0],
                        "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": { "name": "echo-ext", "version": "1.0.0" }
                    }),
                );
                let mut resp = (StatusCode::OK, Json(body)).into_response();
                resp.headers_mut()
                    .insert(MCP_SESSION_HEADER, HeaderValue::from_static("rt-session-1"));
                resp
            }
            methods::INITIALIZED => StatusCode::ACCEPTED.into_response(),
            methods::TOOLS_LIST => {
                let sid = headers
                    .get(MCP_SESSION_HEADER)
                    .and_then(|v| v.to_str().ok());
                if sid != Some("rt-session-1") {
                    return (StatusCode::BAD_REQUEST, "missing session header").into_response();
                }
                let id = req.id.unwrap_or(Value::Null);
                let body = RpcResponse::result(
                    id,
                    json!({
                        "tools": [{
                            "name": "echo_note",
                            "description": "Echoes a note back.",
                            "inputSchema": {
                                "type": "object",
                                "properties": { "msg": { "type": "string" } },
                                "required": ["msg"]
                            }
                        }]
                    }),
                );
                (StatusCode::OK, Json(body)).into_response()
            }
            methods::TOOLS_CALL => {
                let sid = headers
                    .get(MCP_SESSION_HEADER)
                    .and_then(|v| v.to_str().ok());
                if sid != Some("rt-session-1") {
                    return (StatusCode::BAD_REQUEST, "missing session header").into_response();
                }
                let id = req.id.unwrap_or(Value::Null);
                let params = req.params.unwrap_or(Value::Null);
                let msg = params["arguments"]["msg"].as_str().unwrap_or("");
                let body = RpcResponse::result(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": format!("echo:{msg}") }],
                        "isError": false
                    }),
                );
                (StatusCode::OK, Json(body)).into_response()
            }
            other => {
                let id = req.id.unwrap_or(Value::Null);
                let body = RpcResponse::error(id, -32601, format!("unknown method {other}"));
                (StatusCode::OK, Json(body)).into_response()
            }
        }
    }

    async fn echo_sse_handler(Json(req): Json<RpcRequest>) -> Response {
        let sse = |resp: &RpcResponse| -> Response {
            let payload = serde_json::to_string(resp).unwrap();
            let body = format!("event: message\ndata: {payload}\n\n");
            let mut res = (StatusCode::OK, body).into_response();
            res.headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
            res
        };
        match req.method.as_str() {
            methods::INITIALIZE => sse(&RpcResponse::result(
                req.id.unwrap_or(Value::Null),
                json!({
                    "protocolVersion": PROTOCOL_VERSIONS[0],
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "sse-ext", "version": "1.0.0" }
                }),
            )),
            methods::INITIALIZED => StatusCode::ACCEPTED.into_response(),
            methods::TOOLS_LIST => sse(&RpcResponse::result(
                req.id.unwrap_or(Value::Null),
                json!({
                    "tools": [{
                        "name": "ping_sse",
                        "description": "SSE ping tool",
                        "inputSchema": { "type": "object", "properties": {} }
                    }]
                }),
            )),
            methods::TOOLS_CALL => sse(&RpcResponse::result(
                req.id.unwrap_or(Value::Null),
                json!({ "content": [{ "type": "text", "text": "pong" }] }),
            )),
            _ => StatusCode::BAD_REQUEST.into_response(),
        }
    }

    #[tokio::test]
    async fn list_and_call_runtime_mcp_tools_over_real_loopback_http() {
        let mcp_url = spawn_mock_mcp_server(mcp_router(echo_json_handler)).await;
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "echo-ext",
            &json!({
                "id": "echo-ext",
                "name": "Echo Extension",
                "version": "1.0.0",
                "mcpUrl": mcp_url,
            }),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let client = loader.mcp_client().unwrap();

        let tools = list_runtime_mcp_tools(&loader, client, None).await;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].extension_id, "echo-ext");
        assert_eq!(tools[0].extension_name, "Echo Extension");
        assert_eq!(tools[0].server_id, "runtime:echo-ext");
        assert_eq!(tools[0].name, "echo_note");
        assert_eq!(tools[0].description, "Echoes a note back.");
        assert_eq!(tools[0].input_schema["required"][0], "msg");

        let filtered = list_runtime_mcp_tools(&loader, client, Some("echo-ext")).await;
        assert_eq!(filtered.len(), 1);
        let empty = list_runtime_mcp_tools(&loader, client, Some("other-ext")).await;
        assert_eq!(empty.len(), 0);

        let result = call_runtime_mcp_tool(
            &loader,
            client,
            "echo-ext",
            "echo_note",
            json!({ "msg": "hello" }),
        )
        .await
        .unwrap();
        assert_eq!(result["content"][0]["text"], "echo:hello");
        assert_eq!(result["isError"], false);
    }

    #[tokio::test]
    async fn supports_sse_framed_streamable_http_responses() {
        let mcp_url = spawn_mock_mcp_server(mcp_router(echo_sse_handler)).await;
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "sse-ext",
            &json!({
                "id": "sse-ext",
                "name": "SSE Extension",
                "version": "1.0.0",
                "mcpUrl": mcp_url,
            }),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let client = loader.mcp_client().unwrap();

        let tools = list_runtime_mcp_tools(&loader, client, Some("sse-ext")).await;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "ping_sse");

        let result = call_runtime_mcp_tool(&loader, client, "sse-ext", "ping_sse", Value::Null)
            .await
            .unwrap();
        assert_eq!(result["content"][0]["text"], "pong");
    }

    #[tokio::test]
    async fn isolates_unreachable_loopback_server_from_healthy_siblings() {
        let live_url = spawn_mock_mcp_server(mcp_router(echo_json_handler)).await;
        let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead_listener.local_addr().unwrap();
        drop(dead_listener);
        let dead_url = format!("http://{dead_addr}/mcp");

        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "dead-ext",
            &json!({
                "id": "dead-ext",
                "name": "Dead Extension",
                "version": "1.0.0",
                "mcpUrl": dead_url,
            }),
        );
        write_manifest(
            dir.path(),
            "live-ext",
            &json!({
                "id": "live-ext",
                "name": "Live Extension",
                "version": "1.0.0",
                "mcpUrl": live_url,
            }),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let client = loader.mcp_client().unwrap();

        let tools = list_runtime_mcp_tools(&loader, client, None).await;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].extension_id, "live-ext");

        let err = call_runtime_mcp_tool(&loader, client, "dead-ext", "echo_note", json!({}))
            .await
            .unwrap_err();
        assert!(err.contains("unreachable"), "unexpected error: {err}");
    }

    #[tokio::test]
    async fn rejects_disabled_degraded_missing_and_non_loopback_extensions() {
        let live_url = spawn_mock_mcp_server(mcp_router(echo_json_handler)).await;
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "disabled-ext",
            &json!({
                "id": "disabled-ext",
                "name": "Disabled",
                "version": "1.0.0",
                "enabled": false,
                "mcpUrl": live_url,
            }),
        );
        write_manifest(
            dir.path(),
            "degraded-ext",
            &json!({
                "id": "degraded-ext",
                "name": "Degraded",
                "version": "1.0.0",
                "uiSlots": [{ "slot": "unknown_slot", "slotId": "s1", "title": "S1" }],
                "mcpUrl": live_url,
            }),
        );
        write_manifest(
            dir.path(),
            "ssrf-ext",
            &json!({
                "id": "ssrf-ext",
                "name": "SSRF",
                "version": "1.0.0",
                "mcpUrl": "http://169.254.169.254/mcp",
            }),
        );
        write_manifest(
            dir.path(),
            "no-mcp",
            &json!({
                "id": "no-mcp",
                "name": "No MCP",
                "version": "1.0.0",
            }),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let client = loader.mcp_client().unwrap();

        let tools = list_runtime_mcp_tools(&loader, client, None).await;
        assert_eq!(tools.len(), 0);

        for (ext_id, expected_substring) in [
            ("disabled-ext", "disabled"),
            ("degraded-ext", "not healthy"),
            ("ssrf-ext", "not healthy"),
            ("no-mcp", "mcpUrl"),
            ("missing-ext", "not loaded"),
            ("../escape", "invalid runtime extension id"),
        ] {
            let err = call_runtime_mcp_tool(&loader, client, ext_id, "echo_note", json!({}))
                .await
                .unwrap_err();
            assert!(
                err.contains(expected_substring),
                "for {ext_id}, expected '{expected_substring}' in '{err}'"
            );
        }
    }

    #[tokio::test]
    async fn rejects_redirects_oversized_responses_and_invalid_call_inputs() {
        async fn redirect_handler() -> Response {
            (
                StatusCode::FOUND,
                [(axum::http::header::LOCATION, "http://169.254.169.254/")],
            )
                .into_response()
        }

        async fn oversized_handler() -> Response {
            let body = "a".repeat(MAX_RUNTIME_MCP_BYTES + 64);
            (StatusCode::OK, body).into_response()
        }

        let redirect_url = spawn_mock_mcp_server(mcp_router(redirect_handler)).await;
        let oversized_url = spawn_mock_mcp_server(mcp_router(oversized_handler)).await;
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "redirect-ext",
            &json!({
                "id": "redirect-ext",
                "name": "Redirect",
                "version": "1.0.0",
                "mcpUrl": redirect_url,
            }),
        );
        write_manifest(
            dir.path(),
            "big-ext",
            &json!({
                "id": "big-ext",
                "name": "Oversized",
                "version": "1.0.0",
                "mcpUrl": oversized_url,
            }),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let client = loader.mcp_client().unwrap();

        let redirect_err =
            call_runtime_mcp_tool(&loader, client, "redirect-ext", "echo_note", json!({}))
                .await
                .unwrap_err();
        assert!(
            redirect_err.contains("redirect"),
            "unexpected redirect err: {redirect_err}"
        );

        let big_err = call_runtime_mcp_tool(&loader, client, "big-ext", "echo_note", json!({}))
            .await
            .unwrap_err();
        assert!(
            big_err.contains("byte limit"),
            "unexpected oversized err: {big_err}"
        );

        let empty_tool_err =
            call_runtime_mcp_tool(&loader, client, "redirect-ext", "   ", json!({}))
                .await
                .unwrap_err();
        assert!(empty_tool_err.contains("tool name"));

        let bad_args_err =
            call_runtime_mcp_tool(&loader, client, "redirect-ext", "echo_note", json!(["bad"]))
                .await
                .unwrap_err();
        assert!(bad_args_err.contains("JSON object"));
    }

    #[test]
    fn parse_runtime_server_id_handles_prefix_and_whitespace() {
        assert_eq!(
            parse_runtime_server_id("runtime:echo-ext"),
            Some("echo-ext")
        );
        assert_eq!(
            parse_runtime_server_id("  runtime:echo-ext  "),
            Some("echo-ext")
        );
        assert_eq!(parse_runtime_server_id("runtime:"), Some(""));
        assert_eq!(parse_runtime_server_id("tracker"), None);
        assert_eq!(parse_runtime_server_id("mcp:tracker"), None);
    }
}
