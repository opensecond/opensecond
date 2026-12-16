//! `mcp_tools` and `mcp_call`: the tools of the MCP servers the owner added in Connections, as
//! the agents reach them. Every `mcp_call` goes through the connection gate (lifecycle, Space,
//! the group's policy, the ledger) before it reaches the server.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{NoArgs, Tool, ToolContext, ToolError, ToolOutput};
use crate::services::connections::gate;

/// The servers usable from this room's Space and their tools.
#[derive(Clone, Copy, Debug)]
pub(crate) struct McpTools;

impl Tool for McpTools {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "mcp_tools"
    }

    fn description(&self) -> &'static str {
        "The MCP servers the user added in Connections that this room's Space may use, with each \
         tool's name, what it does, its group (read, change or delete: changing and deleting ask \
         the user unless they allowed them) and its input schema. Call one with mcp_call."
    }

    async fn call(&self, ctx: &ToolContext, _: NoArgs) -> Result<ToolOutput, ToolError> {
        let (space, _) = gate::caller_space(ctx).await;
        let servers = ctx
            .app
            .connections()
            .mcp_servers(space)
            .await
            .map_err(ToolError::failed)?;
        if servers.is_empty() {
            return Ok(ToolOutput::text(
                "No MCP server is usable from this room's Space. The user adds them (and picks \
                 their Spaces) in Connections.",
            ));
        }
        let listed: Vec<Value> = servers
            .into_iter()
            .map(|(server, tools)| {
                json!({
                    "server": server.id,
                    "label": server.label,
                    "tools": tools
                        .iter()
                        .map(|t| json!({
                            "name": t.name,
                            "group": t.group,
                            "description": t.description,
                            "inputSchema": t.input_schema,
                        }))
                        .collect::<Vec<_>>(),
                })
            })
            .collect();
        ToolOutput::json(&listed)
    }
}

/// One tool of one added MCP server.
#[derive(Clone, Copy, Debug)]
pub(crate) struct McpCall;

/// `mcp_call`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct McpCallArgs {
    /// The server, as `mcp_tools` names it (`mcp:tracker`, or `tracker`).
    #[garde(length(min = 1, max = 120))]
    server: String,
    /// The tool's name.
    #[garde(length(min = 1, max = 200))]
    tool: String,
    /// Its arguments, as its input schema says.
    #[serde(default)]
    #[garde(skip)]
    #[schema(value_type = Object)]
    arguments: BTreeMap<String, Value>,
    /// The task this is for, when there is one.
    #[serde(default)]
    #[garde(skip)]
    #[expect(
        dead_code,
        reason = "the connection gate reads it from the call's arguments"
    )]
    task_id: Option<i64>,
}

/// The connection id `server` names.
pub(crate) fn server_id(server: &str) -> String {
    let server = server.trim();
    if server.starts_with("mcp:") {
        server.to_owned()
    } else {
        format!("mcp:{server}")
    }
}

impl Tool for McpCall {
    type Args = McpCallArgs;

    fn name(&self) -> &'static str {
        "mcp_call"
    }

    fn description(&self) -> &'static str {
        "Call one tool of an MCP server the user added in Connections (mcp_tools lists them and \
         their schemas). server: its id; tool: the tool's name; arguments: as its schema says. \
         What it may do is the user's call: a read runs, a change or a delete runs only when the \
         user allowed that group, a paused server or one outside this room's Space is refused, \
         and every call is logged. Never work around a refusal."
    }

    async fn call(&self, ctx: &ToolContext, args: McpCallArgs) -> Result<ToolOutput, ToolError> {
        let id = server_id(&args.server);
        let arguments = Value::Object(args.arguments.into_iter().collect());
        match ctx
            .app
            .connections()
            .mcp_call(&id, args.tool.trim(), arguments)
            .await
        {
            Ok(result) => Ok(ToolOutput::text(
                serde_json::to_string(&result).unwrap_or_default(),
            )),
            Err(why) => Ok(ToolOutput::error(format!("{id}: {why}"))),
        }
    }
}
