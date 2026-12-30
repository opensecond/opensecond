//! The MCP client the server reaches each machine's coding-thread app with: a `reqwest`
//! implementation of [`McpHttpTransport`] wrapped in [`McpSessionClient`] (handling JSON-RPC 2.0
//! framing, `Mcp-Session-Id` tracking, `MCP-Protocol-Version`, JSON/SSE decoding, single `404`
//! session re-initialization, and tool result envelope unwrapping).

use std::collections::HashMap;
use std::time::Duration;

use opensecond_mcp_client::{
    ClientInfo, HttpMethod, HttpRequest, HttpResponse, McpClientConfig, McpError, McpHttpTransport,
    McpSessionClient, ProtocolError, TransportError,
};
use reqwest::{Client, Method};
use serde::Deserialize;

use super::{CodingAppError, CodingAppMachine};
use opensecond_server_foundation::http::{ClientError, Protocol, client, read_body};

/// How long the session's opening may take.
const OPEN_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a tool call may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

/// The longest answer read from the app: a page of a thread's items, with room to spare.
const ANSWER_LIMIT: usize = 8 * 1024 * 1024;

/// Plugs the server's `reqwest::Client` into `opensecond_mcp_client`.
#[derive(Clone, Debug)]
pub(super) struct ReqwestTransport {
    client: Client,
}

impl McpHttpTransport for ReqwestTransport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let method = match request.method {
            HttpMethod::Get => Method::GET,
            HttpMethod::Post => Method::POST,
            HttpMethod::Delete => Method::DELETE,
        };
        let peek = peek_request(&request);
        let timeout = match peek.method.as_deref() {
            Some("initialize" | "notifications/initialized") => OPEN_TIMEOUT,
            _ => CALL_TIMEOUT,
        };
        let mut builder = self.client.request(method, &request.url).timeout(timeout);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder.send().await.map_err(|error| {
            TransportError::new(opensecond_server_foundation::error_chain(&error))
        })?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|val| (name.as_str().to_owned(), val.to_owned()))
            })
            .collect::<Vec<_>>();
        let body = read_body(response, ANSWER_LIMIT).await.map_err(|error| {
            TransportError::new(opensecond_server_foundation::error_chain(&error))
        })?;
        if body.cut {
            return Err(TransportError::new(format!(
                "an answer over {ANSWER_LIMIT} bytes"
            )));
        }
        Ok(normalize_response(
            peek.method.as_deref(),
            peek.id.as_ref(),
            status,
            headers,
            body.bytes,
        ))
    }
}

struct RequestPeek {
    method: Option<String>,
    id: Option<serde_json::Value>,
}

/// Inspects the JSON-RPC `method` and `id` of an outbound request so the adapter can apply the
/// right timeout and accept legacy/minimal MCP stand-in responses cleanly.
fn peek_request(request: &HttpRequest) -> RequestPeek {
    #[derive(Deserialize)]
    struct WirePeek {
        #[serde(default)]
        method: Option<String>,
        #[serde(default)]
        id: Option<serde_json::Value>,
    }

    request
        .body
        .as_deref()
        .and_then(|body| serde_json::from_str::<WirePeek>(body).ok())
        .map_or(
            RequestPeek {
                method: None,
                id: None,
            },
            |wire| RequestPeek {
                method: wire.method,
                id: wire.id,
            },
        )
}

/// Normalizes two benign quirks from minimal MCP endpoints while leaving strict responses intact:
/// - `initialize` returning `2xx` with `mcp-session-id` and an empty `{}` body / `text/plain`
///   content-type is wrapped as a valid JSON-RPC initialize result;
/// - a single-call JSON-RPC reply that echoes `"id": 1` regardless of the caller's counter has
///   its `"id"` aligned with the outbound request's `id`.
fn normalize_response(
    method: Option<&str>,
    req_id: Option<&serde_json::Value>,
    status: u16,
    mut headers: Vec<(String, String)>,
    mut bytes: Vec<u8>,
) -> HttpResponse {
    let is_success = (200..300).contains(&status);
    if is_success && method == Some("initialize") {
        let has_session = headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("mcp-session-id") && !v.trim().is_empty());
        let parsed = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
        let has_rpc_envelope = parsed
            .as_ref()
            .and_then(|v| v.as_object())
            .is_some_and(|obj| obj.contains_key("jsonrpc"));
        if has_session && !has_rpc_envelope {
            let id = req_id.cloned().unwrap_or_else(|| serde_json::json!(1));
            let result = parsed.unwrap_or_else(|| serde_json::json!({}));
            if let Ok(wrapped) = serde_json::to_vec(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result,
            })) {
                bytes = wrapped;
                headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
                headers.push(("content-type".to_owned(), "application/json".to_owned()));
            }
        }
    } else if is_success
        && method == Some("tools/call")
        && let Some(req_id) = req_id
        && req_id != &serde_json::json!(1)
    {
        bytes = align_single_id_one(bytes, req_id, &headers);
    }
    HttpResponse::from_bytes(status, bytes).with_headers(headers)
}

fn align_single_id_one(
    bytes: Vec<u8>,
    req_id: &serde_json::Value,
    headers: &[(String, String)],
) -> Vec<u8> {
    let is_sse = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("content-type")
            && v.to_ascii_lowercase().starts_with("text/event-stream")
    });
    if is_sse {
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return bytes;
        };
        let mut out = String::with_capacity(text.len());
        let mut changed = false;
        for line in text.split_inclusive('\n') {
            if let Some(rest) = line.strip_prefix("data:") {
                let trimmed = rest.trim();
                if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(trimmed)
                    && let Some(obj) = value.as_object_mut()
                    && obj.get("id") == Some(&serde_json::json!(1))
                    && (obj.contains_key("result") || obj.contains_key("error"))
                    && let Ok(rewritten) = serde_json::to_string(&{
                        obj.insert("id".to_owned(), req_id.clone());
                        value
                    })
                {
                    out.push_str("data: ");
                    out.push_str(&rewritten);
                    if line.ends_with("\r\n") {
                        out.push_str("\r\n");
                    } else if line.ends_with('\n') {
                        out.push('\n');
                    }
                    changed = true;
                    continue;
                }
            }
            out.push_str(line);
        }
        return if changed { out.into_bytes() } else { bytes };
    }

    if let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(obj) = value.as_object_mut()
        && obj.get("id") == Some(&serde_json::json!(1))
        && (obj.contains_key("result") || obj.contains_key("error"))
    {
        obj.insert("id".to_owned(), req_id.clone());
        if let Ok(rewritten) = serde_json::to_vec(&value) {
            return rewritten;
        }
    }
    bytes
}

/// One [`McpSessionClient`] per configured machine, sharing the server's HTTP client pool.
#[derive(Debug)]
pub(super) struct Transport {
    clients: HashMap<String, McpSessionClient<ReqwestTransport>>,
}

impl Transport {
    /// Builds a session client for each configured machine with no open session yet.
    pub(super) fn new(machines: &[CodingAppMachine]) -> Result<Self, ClientError> {
        let http = client(Protocol::Any)?;
        let client_info = ClientInfo::new("opensecond", env!("CARGO_PKG_VERSION"));
        let clients = machines
            .iter()
            .map(|machine| {
                let config = McpClientConfig::new(machine.url.clone(), client_info.clone());
                let session = McpSessionClient::new(
                    ReqwestTransport {
                        client: http.clone(),
                    },
                    config,
                );
                (machine.name.clone(), session)
            })
            .collect();
        Ok(Self { clients })
    }

    /// Returns the session client for `machine`, or [`CodingAppError::UnknownMachine`].
    pub(super) fn client(
        &self,
        machine: &str,
    ) -> Result<&McpSessionClient<ReqwestTransport>, CodingAppError> {
        self.clients
            .get(machine)
            .ok_or(CodingAppError::UnknownMachine)
    }
}

/// Maps an [`McpError`] into the server's [`CodingAppError`] with the existing user-facing text.
pub(super) fn map_error(machine: &str, error: McpError) -> CodingAppError {
    match error {
        McpError::Transport(err) => CodingAppError::Unreachable {
            machine: machine.to_owned(),
            reason: err.message().to_owned(),
        },
        McpError::HttpStatus { status, .. } => CodingAppError::Unreachable {
            machine: machine.to_owned(),
            reason: format!("the coding-thread app said {status}"),
        },
        McpError::ToolRefused(refused) => {
            let reason = if refused.code.is_none()
                && refused.raw_text.is_none()
                && refused.message == "tool refused the call"
            {
                "the coding-thread app refused it".to_owned()
            } else {
                refused.to_string()
            };
            CodingAppError::Refused {
                machine: machine.to_owned(),
                reason,
            }
        }
        McpError::Protocol(ProtocolError::RpcError { message, .. }) => CodingAppError::Refused {
            machine: machine.to_owned(),
            reason: message,
        },
        McpError::Protocol(ProtocolError::InvalidToolResult { reason }) => {
            CodingAppError::Unreachable {
                machine: machine.to_owned(),
                reason: format!("a result the server can't read: {reason}"),
            }
        }
        McpError::Protocol(err) => CodingAppError::Unreachable {
            machine: machine.to_owned(),
            reason: format!("an answer the server can't read: {err}"),
        },
        McpError::TokenParse(err) => CodingAppError::Unreachable {
            machine: machine.to_owned(),
            reason: format!("invalid tokens file: {err}"),
        },
        other => CodingAppError::Unreachable {
            machine: machine.to_owned(),
            reason: other.to_string(),
        },
    }
}
