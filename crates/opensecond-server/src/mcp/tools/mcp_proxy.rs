//! Generic Core MCP proxy tools (`mcp_tools`, `mcp_call`) over MCP servers added in
//! Connections and healthy, enabled drop-in runtime extensions (`runtime:<ext_id>`). Registered
//! directly in Core so added MCP servers and drop-in runtime extensions stay available even when
//! `opensecond-plugin-connections` is disabled.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{NoArgs, Tool, ToolContext, ToolError, ToolOutput};
use crate::plugins::runtime_mcp;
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
        "The MCP servers the user added in Connections that this room's Space may use, plus any \
         healthy enabled drop-in runtime extensions (listed as runtime:<id>), with each tool's \
         name, what it does, its group (read, change, delete, or runtime: changing and deleting \
         ask the user unless they allowed them) and its input schema. Call one with mcp_call."
    }

    async fn call(&self, ctx: &ToolContext, _: NoArgs) -> Result<ToolOutput, ToolError> {
        let mut listed: Vec<Value> = Vec::new();
        let connections = ctx.app.connections();
        if let Some(service) = connections {
            let (space, _) =
                gate::caller_space(service, ctx.room, ctx.worker, ctx.inbound_space).await;
            let servers = service
                .mcp_servers(space)
                .await
                .map_err(ToolError::failed)?;
            listed.extend(servers.into_iter().map(|(server, tools)| {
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
            }));
        }

        if super::ensure_not_guest_or_revoked(ctx, self.name())
            .await
            .is_ok()
        {
            listed.extend(list_runtime_entries(ctx).await);
        }

        if listed.is_empty() {
            if connections.is_none() {
                return Err(ToolError::refused("Connections service is not available."));
            }
            return Ok(ToolOutput::text(
                "No MCP server is usable from this room's Space. The user adds them (and picks \
                 their Spaces) in Connections.",
            ));
        }
        Ok(ToolOutput::text(
            serde_json::to_string(&listed).unwrap_or_default(),
        ))
    }
}

async fn list_runtime_entries(ctx: &ToolContext) -> Vec<Value> {
    let runtime = ctx.app.runtime_extensions();
    let client = match runtime.mcp_client() {
        Ok(client) => client,
        Err(reason) => {
            tracing::warn!(%reason, "runtime MCP client unavailable");
            return Vec::new();
        }
    };
    let tools = runtime_mcp::list_runtime_mcp_tools(runtime, client, None).await;
    let mut grouped: BTreeMap<String, (String, String, Vec<Value>)> = BTreeMap::new();
    for tool in tools {
        let entry = grouped
            .entry(tool.extension_id)
            .or_insert_with(|| (tool.server_id, tool.extension_name, Vec::new()));
        entry.2.push(json!({
            "name": tool.name,
            "group": "runtime",
            "description": tool.description,
            "inputSchema": tool.input_schema,
        }));
    }
    grouped
        .into_values()
        .map(|(server_id, label, tools)| {
            json!({
                "server": server_id,
                "label": format!("{label} (runtime)"),
                "source": "runtime",
                "tools": tools,
            })
        })
        .collect()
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
        "Call one tool of an MCP server added in Connections or a healthy drop-in runtime \
         extension (mcp_tools lists them and their schemas). server: its id (or runtime:<id> \
         for a runtime extension); tool: the tool's name; arguments: as its schema says. For \
         Connections servers, a read runs, a change or a delete runs only when the user allowed \
         that group, a paused server or one outside this room's Space is refused, and every call \
         is logged. Never work around a refusal."
    }

    async fn call(&self, ctx: &ToolContext, args: McpCallArgs) -> Result<ToolOutput, ToolError> {
        let arguments = Value::Object(args.arguments.into_iter().collect());
        if let Some(ext_id) = runtime_mcp::parse_runtime_server_id(&args.server) {
            super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
            let runtime = ctx.app.runtime_extensions();
            let client = runtime.mcp_client().map_err(ToolError::refused)?;
            return match runtime_mcp::call_runtime_mcp_tool(
                runtime,
                client,
                ext_id,
                args.tool.trim(),
                arguments,
            )
            .await
            {
                Ok(result) => {
                    let is_error = result
                        .get("isError")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let text = serde_json::to_string(&result).unwrap_or_default();
                    if is_error {
                        Ok(ToolOutput::error(text))
                    } else {
                        Ok(ToolOutput::text(text))
                    }
                }
                Err(why) => Ok(ToolOutput::error(format!(
                    "{}{ext_id}: {why}",
                    runtime_mcp::RUNTIME_SERVER_PREFIX
                ))),
            };
        }

        let service = ctx
            .app
            .connections()
            .ok_or_else(|| ToolError::refused("Connections service is not available."))?;
        let id = gate::mcp_server_id(&args.server);
        match service.mcp_call(&id, args.tool.trim(), arguments).await {
            Ok(result) => Ok(ToolOutput::text(
                serde_json::to_string(&result).unwrap_or_default(),
            )),
            Err(why) => Ok(ToolOutput::error(format!("{id}: {why}"))),
        }
    }
}
