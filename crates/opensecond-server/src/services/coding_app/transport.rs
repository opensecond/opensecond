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

use super::CodingAppError;
use crate::config::CodingAppMachine;
use crate::http::{ClientError, Protocol, client, read_body};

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
        let timeout = request_timeout(&request);
        let mut builder = self.client.request(method, &request.url).timeout(timeout);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder
            .send()
            .await
            .map_err(|error| TransportError::new(crate::error::chain(&error)))?;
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
        let body = read_body(response, ANSWER_LIMIT)
            .await
            .map_err(|error| TransportError::new(crate::error::chain(&error)))?;
        if body.cut {
            return Err(TransportError::new(format!(
                "an answer over {ANSWER_LIMIT} bytes"
            )));
        }
        Ok(HttpResponse::from_bytes(status, body.bytes).with_headers(headers))
    }
}

/// Uses [`OPEN_TIMEOUT`] for session handshake calls and [`CALL_TIMEOUT`] for tool calls.
fn request_timeout(request: &HttpRequest) -> Duration {
    #[derive(Deserialize)]
    struct MethodPeek<'a> {
        #[serde(default)]
        method: Option<&'a str>,
    }

    match request
        .body
        .as_deref()
        .and_then(|body| serde_json::from_str::<MethodPeek<'_>>(body).ok())
        .and_then(|peek| peek.method)
    {
        Some("initialize" | "notifications/initialized") => OPEN_TIMEOUT,
        _ => CALL_TIMEOUT,
    }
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
