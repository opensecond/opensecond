//! Generic Core MCP proxy tools (`mcp_tools`, `mcp_call`) over MCP servers added in
//! Connections. Registered directly in Core so added MCP servers stay available even when
//! `opensecond-plugin-connections` is disabled.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{NoArgs, Tool, ToolContext, ToolError, ToolOutput};
use crate::services::connections::gate;

/// Registers `mcp_tools` and `mcp_call` as core room tools.
pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    reg.register_room_lazy(McpTools, &[]);
    reg.register_room_lazy(McpCall, &[]);
}

#[derive(Clone, Copy, Debug)]
struct McpTools;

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
        let service = ctx
            .app
            .connections()
            .ok_or_else(|| ToolError::refused("Connections service is not available."))?;
        let (space, _) = gate::caller_space(service, ctx.room, ctx.worker, ctx.inbound_space).await;
        let servers = service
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
        Ok(ToolOutput::text(
            serde_json::to_string(&listed).unwrap_or_default(),
        ))
    }
}

#[derive(Clone, Copy, Debug)]
struct McpCall;

#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
struct McpCallArgs {
    #[garde(length(min = 1, max = 120))]
    server: String,
    #[garde(length(min = 1, max = 200))]
    tool: String,
    #[serde(default)]
    #[garde(skip)]
    #[schema(value_type = Object)]
    arguments: BTreeMap<String, Value>,
    #[serde(default)]
    #[garde(skip)]
    #[expect(
        dead_code,
        reason = "the connection gate reads it from the call's arguments"
    )]
    task_id: Option<i64>,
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
        let service = ctx
            .app
            .connections()
            .ok_or_else(|| ToolError::refused("Connections service is not available."))?;
        let id = gate::mcp_server_id(&args.server);
        let arguments = Value::Object(args.arguments.into_iter().collect());
        match service.mcp_call(&id, args.tool.trim(), arguments).await {
            Ok(result) => Ok(ToolOutput::text(
                serde_json::to_string(&result).unwrap_or_default(),
            )),
            Err(why) => Ok(ToolOutput::error(format!("{id}: {why}"))),
        }
    }
}
