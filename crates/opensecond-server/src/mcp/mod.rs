//! The server's MCP endpoint (`POST` [`opensecond_api::paths::MCP_ROOM`]): the tools a room's agent
//! session calls.
//!
//! The Model Context Protocol on its Streamable HTTP transport, stateless, as the reference
//! server serves it: each request is one JSON-RPC message and gets its answer in the same HTTP
//! response, as `application/json` (a notification, or a client's answer, gets 202 and no
//! body). There is no session to open first, and no stream: `initialize` is answered for the
//! client's sake, and every request stands alone.
//!
//! - [`execution_tokens`]: the unified SHA-256 execution token registry; the routes check them.
//! - `tools`: the `Tool` trait and the one list of the room's tools.
//! - here: reading a message and answering it.

use opensecond_api::mcp::{
    CallToolParams, CallToolResult, Implementation, InitializeParams, InitializeResult,
    PROTOCOL_VERSIONS, RpcRequest, RpcResponse, SERVER_NAME, SERVER_VERSION, ServerCapabilities,
    ToolInfo, ToolsList, codes, methods,
};
use serde_json::{Map, Value};

pub use opensecond_server_security::execution_tokens;
pub mod flat;
pub(crate) mod tools;

use crate::error::chain;
use tools::{ToolContext, ToolError, ToolOutput, ToolSet};

/// The answer to one HTTP request to the endpoint.
#[derive(Debug)]
pub(crate) enum Answer {
    /// The request's answer (200).
    Reply(RpcResponse),
    /// The body is not a request the endpoint can read (400).
    Unreadable(RpcResponse),
    /// Caller lacks permission for the requested action (403 with stable error code).
    Forbidden {
        /// Stable machine-readable error code.
        code: &'static str,
        /// Human-readable reason.
        message: String,
    },
    /// A notification or a client's answer: taken, nothing to say (202).
    Accepted,
}

#[derive(Clone, Copy)]
enum ListMode {
    Standard,
    EagerOnly,
}

/// The answer to `body`, one JSON-RPC message, from `room`'s session, with `tools`.
pub(crate) async fn answer(body: &[u8], tools: &ToolSet, ctx: &ToolContext) -> Answer {
    answer_with_mode(body, tools, ctx, ListMode::Standard).await
}

/// Like [`answer`], except `tools/list` returns only eager tools without appending
/// `more_tools` / `use_tool` so flat mode can merge deferred tools into a single pair.
pub(crate) async fn answer_eager_list(body: &[u8], tools: &ToolSet, ctx: &ToolContext) -> Answer {
    answer_with_mode(body, tools, ctx, ListMode::EagerOnly).await
}

async fn answer_with_mode(
    body: &[u8],
    tools: &ToolSet,
    ctx: &ToolContext,
    mode: ListMode,
) -> Answer {
    let message: Value = match serde_json::from_slice(body) {
        Ok(message) => message,
        Err(error) => {
            return Answer::Unreadable(RpcResponse::error(
                Value::Null,
                codes::PARSE_ERROR,
                format!("Parse error: {error}"),
            ));
        }
    };
    let Value::Object(object) = &message else {
        return Answer::Unreadable(RpcResponse::error(
            Value::Null,
            codes::INVALID_REQUEST,
            "Invalid Request: one JSON-RPC message, an object (batches are not taken)",
        ));
    };
    if !object.contains_key("method")
        && (object.contains_key("result") || object.contains_key("error"))
    {
        // The client answering something: the server never asks, so there is nothing to match.
        return Answer::Accepted;
    }
    let id = object.get("id").cloned().unwrap_or(Value::Null);
    let request = match serde_json::from_value::<RpcRequest>(message) {
        Ok(request) if request.jsonrpc == opensecond_api::mcp::JSONRPC => request,
        Ok(_) | Err(_) => {
            return Answer::Unreadable(RpcResponse::error(
                id,
                codes::INVALID_REQUEST,
                "Invalid Request: a JSON-RPC 2.0 message with a method",
            ));
        }
    };
    let Some(id) = request.id else {
        return Answer::Accepted;
    };
    match respond(id, &request.method, request.params, tools, ctx, mode).await {
        Ok(resp) => Answer::Reply(resp),
        Err((code, message)) => Answer::Forbidden { code, message },
    }
}

async fn respond(
    id: Value,
    method: &str,
    params: Option<Value>,
    tools: &ToolSet,
    ctx: &ToolContext,
    mode: ListMode,
) -> Result<RpcResponse, (&'static str, String)> {
    let result = match method {
        methods::INITIALIZE => to_value(&initialize(params)),
        methods::PING => Value::Object(Map::new()),
        methods::TOOLS_LIST => to_value(&list(tools, mode)),
        methods::TOOLS_CALL => {
            let Some(params) = params.and_then(|params| serde_json::from_value(params).ok()) else {
                return Ok(RpcResponse::error(
                    id,
                    codes::INVALID_PARAMS,
                    "Invalid params: tools/call takes { name, arguments? }",
                ));
            };
            to_value(&call(params, tools, ctx).await?)
        }
        _ => {
            return Ok(RpcResponse::error(
                id,
                codes::METHOD_NOT_FOUND,
                "Method not found",
            ));
        }
    };
    Ok(RpcResponse::result(id, result))
}

/// `initialize`: the client's revision when the server speaks it, else the newest.
fn initialize(params: Option<Value>) -> InitializeResult {
    let asked = params
        .and_then(|params| serde_json::from_value::<InitializeParams>(params).ok())
        .and_then(|params| params.protocol_version);
    let version = asked
        .filter(|asked| PROTOCOL_VERSIONS.contains(&asked.as_str()))
        .unwrap_or_else(|| PROTOCOL_VERSIONS[0].to_owned());
    InitializeResult {
        protocol_version: version,
        capabilities: ServerCapabilities::default(),
        server_info: Implementation {
            name: SERVER_NAME.to_owned(),
            version: SERVER_VERSION.to_owned(),
        },
    }
}

fn list(tools: &ToolSet, mode: ListMode) -> ToolsList {
    let mut listed: Vec<ToolInfo> = tools
        .iter_eager()
        .map(|tool| ToolInfo {
            name: tool.name().to_owned(),
            description: tool.description().to_owned(),
            input_schema: tool.input_schema(),
        })
        .collect();
    if matches!(mode, ListMode::Standard) && tools.has_lazy() {
        let lazy_names: Vec<&str> = tools.iter_lazy().map(tools::AnyTool::name).collect();
        listed.push(flat::more_tools_info(&lazy_names));
        listed.push(flat::use_tool_info());
    }
    ToolsList { tools: listed }
}

/// Returns a tool's description and JSON schema (optionally flattened) for `more_tools`.
pub(crate) fn describe_tool_schema(wanted: &str, tools: &ToolSet, flatten: bool) -> String {
    tools.get(wanted).map_or_else(
        || format!("No tool is called {wanted}."),
        |tool| {
            let schema = if flatten {
                flat::flatten(&tool.input_schema())
            } else {
                tool.input_schema()
            };
            format!(
                "{}: {}\nArguments (JSON schema): {schema}",
                tool.name(),
                tool.description()
            )
        },
    )
}

/// Validates and extracts the target tool name for a `more_tools` call.
pub(crate) fn extract_more_tools_name(args: Option<&Map<String, Value>>) -> Result<&str, String> {
    args.and_then(|map| map.get("name"))
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "name must be a non-empty string".to_owned())
}

/// Validates and unwraps a `use_tool` call into the target tool's [`CallToolParams`], rejecting
/// recursive meta-tool calls and non-object `arguments`.
pub(crate) fn unwrap_use_tool_args(
    args: Option<&Map<String, Value>>,
) -> Result<CallToolParams, String> {
    let target = args
        .and_then(|map| map.get("name"))
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "name must be a non-empty string".to_owned())?;
    if target == flat::USE_TOOL || target == flat::MORE_TOOLS {
        return Err(format!("cannot invoke {target} through {}", flat::USE_TOOL));
    }
    let forwarded = match args.and_then(|map| map.get("arguments")) {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => Some(map.clone()),
        Some(_) => return Err("arguments must be an object".to_owned()),
    };
    Ok(CallToolParams {
        name: target.to_owned(),
        arguments: forwarded,
    })
}

enum MetaDispatch {
    Forward(CallToolParams),
    Reply(CallToolResult),
}

fn dispatch_meta_tool(params: CallToolParams, tools: &ToolSet) -> MetaDispatch {
    if params.name == flat::MORE_TOOLS {
        let output = match extract_more_tools_name(params.arguments.as_ref()) {
            Ok(wanted) => ToolOutput::text(describe_tool_schema(wanted, tools, false)),
            Err(reason) => ToolOutput::error(format!(
                "MCP error -32602: Input validation error: Invalid arguments for tool {}: {reason}",
                flat::MORE_TOOLS
            )),
        };
        return MetaDispatch::Reply(result(output));
    }
    if params.name == flat::USE_TOOL {
        return match unwrap_use_tool_args(params.arguments.as_ref()) {
            Ok(unwrapped) => MetaDispatch::Forward(unwrapped),
            Err(reason) => MetaDispatch::Reply(result(ToolOutput::error(format!(
                "MCP error -32602: Input validation error: Invalid arguments for tool {}: {reason}",
                flat::USE_TOOL
            )))),
        };
    }
    MetaDispatch::Forward(params)
}

/// `tools/call`: every outcome is a result; an error is one with `isError`, worded the way
/// MCP libraries word it where the agent may match on it.
async fn call(
    mut params: CallToolParams,
    tools: &ToolSet,
    ctx: &ToolContext,
) -> Result<CallToolResult, (&'static str, String)> {
    if ctx.inbound.is_none() && tools.has_lazy() {
        match dispatch_meta_tool(params, tools) {
            MetaDispatch::Forward(next) => params = next,
            MetaDispatch::Reply(reply) => return Ok(reply),
        }
    }
    let name = params.name;
    let Some(tool) = tools.get(&name) else {
        return Ok(result(ToolOutput::error(format!(
            "MCP error -32602: Tool {name} not found"
        ))));
    };
    let args = Value::Object(params.arguments.unwrap_or_default());
    let mut call_ctx = ctx.clone();
    if let Some(caller) = &ctx.inbound {
        call_ctx.inbound_space = Some(caller.space_of(&args));
    }
    // External memory tools enforce Gates 1–3 (kill-switch, Space opt-in + token Spaces, scope)
    // and record every decision in the action ledger naming `inbound_client`.
    let pass = if let Some(caller) = &ctx.inbound
        && crate::services::connections::inbound::is_external_memory_tool(&name)
    {
        let Some(connections) = ctx.app.connections() else {
            return Ok(result(ToolOutput::error(
                "Connections service unavailable.",
            )));
        };
        match Box::pin(connections.admit_external_memory(caller, &name, &args)).await {
            crate::services::connections::Admission::Run(pass) => Some(pass),
            crate::services::connections::Admission::Refused(why) => {
                return Ok(result(ToolOutput::error(why)));
            }
        }
    } else if let Some(caller) = &ctx.inbound
        && crate::services::connections::inbound::is_external_jobq_tool(&name)
    {
        if let Err(err_result) = admit_external_jobq(caller, &name) {
            return Ok(err_result);
        }
        None
    } else {
        // Every call that touches a connection goes through the one gate (ADR 0046): lifecycle,
        // Space, policy, then the call, then its ledger row.
        // Both boxed: the gate's look-ups are deep futures, and every tool call awaits them.
        let bound = Box::pin(crate::services::connections::bind_gate(
            &name, &args, &call_ctx,
        ))
        .await;
        let bound = match (&ctx.inbound, bound) {
            // An outside client's call is bound to its Spaces and scopes, which the gate checks.
            (Some(caller), Some(mut gated)) => {
                caller.scope_call(&args, &mut gated);
                Some(gated)
            }
            // And one the gate can't place never runs.
            (Some(_), None) => {
                return Ok(result(ToolOutput::error(format!(
                    "inbound_not_gated: {name} isn't open to outside clients."
                ))));
            }
            (None, bound) => bound,
        };
        match bound {
            Some(gated) => {
                let Some(connections) = ctx.app.connections() else {
                    return Ok(result(ToolOutput::error(
                        "Connections service unavailable.",
                    )));
                };
                match Box::pin(connections.admit(&gated)).await {
                    crate::services::connections::Admission::Run(pass) => Some(pass),
                    crate::services::connections::Admission::Refused(why) => {
                        return Ok(result(ToolOutput::error(why)));
                    }
                }
            }
            None => None,
        }
    };
    let output = match tool.call(&call_ctx, args).await {
        Ok(output) => output,
        Err(ToolError::Forbidden { code, message }) => {
            return Err((code, message));
        }
        Err(ToolError::Invalid(reason)) => ToolOutput::error(format!(
            "MCP error -32602: Input validation error: Invalid arguments for tool {name}: {reason}"
        )),
        Err(ToolError::Refused(reason)) => ToolOutput::error(reason),
        Err(ToolError::Failed(cause)) => {
            let error = chain(cause.as_ref());
            tracing::error!(tool = %name, room = %ctx.room, %error, "tool failed");
            ToolOutput::error(cause.to_string())
        }
    };
    if let Some(pass) = pass {
        finish_connection_pass(&ctx.app, pass, &output).await;
    }
    Ok(result(output))
}

fn admit_external_jobq(
    caller: &crate::services::connections::inbound::InboundCaller,
    name: &str,
) -> Result<(), CallToolResult> {
    let allowed =
        if crate::services::connections::inbound::EXTERNAL_JOBQ_WRITE_TOOLS.contains(&name) {
            caller.has_scope(opensecond_api::inbound::SCOPE_TOOLS)
        } else {
            caller.has_connection_scope()
        };
    if allowed {
        Ok(())
    } else {
        Err(result(ToolOutput::error(format!(
            "insufficient_scope: {name} requires mcp:tools scope."
        ))))
    }
}

async fn finish_connection_pass(
    app: &crate::app::AppState,
    pass: crate::services::connections::Pass,
    output: &ToolOutput,
) {
    let error = output.is_error.then(|| {
        output
            .content
            .iter()
            .find_map(|c| match c {
                opensecond_api::mcp::Content::Text { text } => {
                    Some(text.chars().take(300).collect())
                }
                opensecond_api::mcp::Content::Image { .. } => None,
            })
            .unwrap_or_default()
    });
    if let Some(connections) = app.connections() {
        connections.finish(pass, error).await;
    }
}

fn result(output: ToolOutput) -> CallToolResult {
    CallToolResult {
        content: output.content,
        is_error: output.is_error.then_some(true),
    }
}

/// A result as JSON. Every result type here is plain data, which always writes; were one ever
/// not to, the failure is logged and the result is `null`.
fn to_value(result: &impl serde::Serialize) -> Value {
    serde_json::to_value(result).unwrap_or_else(|error| {
        tracing::error!(%error, "an MCP result could not be written as JSON");
        Value::Null
    })
}
