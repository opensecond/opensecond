//! MCP tools owned by `opensecond-plugin-connections`: 7 Google Drive tools and `mcp_tools` /
//! `mcp_call`.

use std::collections::BTreeMap;

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::ConnectionsPluginState;
use crate::gate;

fn require_service(
    state: &ConnectionsPluginState,
) -> Result<&crate::ConnectionService, PluginError> {
    state
        .service()
        .ok_or_else(|| PluginError::Internal("connections plugin is not bound".to_owned()))
}

async fn resolve_gdrive_id(
    service: &crate::ConnectionService,
    ctx: &PluginToolContext,
    explicit: Option<&str>,
) -> Result<String, PluginToolOutput> {
    let (space, _) = gate::caller_space(service, ctx.room, ctx.worker, ctx.inbound_space).await;
    service
        .resolve_gdrive(explicit, space)
        .await
        .map(|source| source.id())
        .ok_or_else(|| PluginToolOutput::error("No Google Drive account is connected."))
}

/// Registers all 9 connections MCP tools on `registrar`.
pub(crate) fn register(
    registrar: &mut PluginToolRegistrar<'_>,
    state: &ConnectionsPluginState,
) -> Result<(), PluginError> {
    registrar.register_room_tool(GdriveList(state.clone()))?;
    registrar.register_room_tool(GdriveSearch(state.clone()))?;
    registrar.register_room_tool(GdriveRead(state.clone()))?;
    registrar.register_room_tool(GdriveCreateDoc(state.clone()))?;
    registrar.register_room_tool(GdriveUpdateDoc(state.clone()))?;
    registrar.register_room_tool(GdriveShare(state.clone()))?;
    registrar.register_room_tool(GdriveTrash(state.clone()))?;
    registrar.register_room_tool(McpTools(state.clone()))?;
    registrar.register_room_tool(McpCall(state.clone()))?;
    Ok(())
}

// ── Google Drive tools ───────────────────────────────────────────────────────

#[derive(Clone, Debug)]
struct GdriveList(ConnectionsPluginState);

#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
struct GdriveListArgs {
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    #[garde(inner(length(min = 1, max = 500)))]
    query: Option<String>,
    #[garde(inner(length(min = 1, max = 200)))]
    folder_id: Option<String>,
    #[garde(inner(length(min = 1, max = 200)))]
    mime_type: Option<String>,
    #[garde(range(min = 1, max = 100))]
    page_size: Option<u32>,
    #[garde(inner(length(min = 1, max = 512)))]
    page_token: Option<String>,
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for GdriveList {
    type Args = GdriveListArgs;

    fn name(&self) -> &'static str {
        "gdrive_list"
    }

    fn description(&self) -> &'static str {
        "List files in a connected Google Drive account within its configured folder scope."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: GdriveListArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let service = require_service(&self.0)?;
            let id = match resolve_gdrive_id(service, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let mut payload = Map::new();
            if let Some(query) = args.query {
                payload.insert("query".to_owned(), Value::String(query));
            }
            if let Some(folder_id) = args.folder_id {
                payload.insert("folder_id".to_owned(), Value::String(folder_id));
            }
            if let Some(mime_type) = args.mime_type {
                payload.insert("mime_type".to_owned(), Value::String(mime_type));
            }
            if let Some(page_size) = args.page_size {
                payload.insert("page_size".to_owned(), json!(page_size));
            }
            if let Some(page_token) = args.page_token {
                payload.insert("page_token".to_owned(), Value::String(page_token));
            }
            Ok(
                match service
                    .gdrive_execute(&id, "list_files", Value::Object(payload))
                    .await
                {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

#[derive(Clone, Debug)]
struct GdriveSearch(ConnectionsPluginState);

#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
struct GdriveSearchArgs {
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    #[garde(length(min = 1, max = 500))]
    text: String,
    #[garde(inner(length(min = 1, max = 200)))]
    folder_id: Option<String>,
    #[garde(inner(length(min = 1, max = 200)))]
    mime_type: Option<String>,
    #[garde(range(min = 1, max = 100))]
    page_size: Option<u32>,
    #[garde(inner(length(min = 1, max = 512)))]
    page_token: Option<String>,
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for GdriveSearch {
    type Args = GdriveSearchArgs;

    fn name(&self) -> &'static str {
        "gdrive_search"
    }

    fn description(&self) -> &'static str {
        "Full-text search files in a connected Google Drive account within its configured folder scope."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: GdriveSearchArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let service = require_service(&self.0)?;
            let id = match resolve_gdrive_id(service, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let mut payload = json!({ "text": args.text });
            if let Some(folder_id) = args.folder_id {
                payload["folder_id"] = Value::String(folder_id);
            }
            if let Some(mime_type) = args.mime_type {
                payload["mime_type"] = Value::String(mime_type);
            }
            if let Some(page_size) = args.page_size {
                payload["page_size"] = json!(page_size);
            }
            if let Some(page_token) = args.page_token {
                payload["page_token"] = Value::String(page_token);
            }
            Ok(
                match service.gdrive_execute(&id, "search_files", payload).await {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

#[derive(Clone, Debug)]
struct GdriveRead(ConnectionsPluginState);

#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
struct GdriveReadArgs {
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    #[garde(length(min = 1, max = 200))]
    file_id: String,
    #[garde(inner(length(min = 1, max = 200)))]
    export_mime_type: Option<String>,
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for GdriveRead {
    type Args = GdriveReadArgs;

    fn name(&self) -> &'static str {
        "gdrive_read"
    }

    fn description(&self) -> &'static str {
        "Read or export the contents of a Google Drive file within the connection's folder scope."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: GdriveReadArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let service = require_service(&self.0)?;
            let id = match resolve_gdrive_id(service, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let mut payload = json!({ "file_id": args.file_id });
            if let Some(export) = args.export_mime_type {
                payload["export_mime_type"] = Value::String(export);
            }
            Ok(
                match service.gdrive_execute(&id, "read_file", payload).await {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

#[derive(Clone, Debug)]
struct GdriveCreateDoc(ConnectionsPluginState);

#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
struct GdriveCreateDocArgs {
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    #[garde(length(min = 1, max = 500))]
    name: String,
    #[garde(inner(length(max = 500_000)))]
    content: Option<String>,
    #[garde(inner(length(min = 1, max = 200)))]
    content_mime_type: Option<String>,
    #[garde(inner(length(min = 1, max = 200)))]
    folder_id: Option<String>,
    #[garde(inner(length(max = 2000)))]
    description: Option<String>,
    #[garde(skip)]
    convert: Option<bool>,
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for GdriveCreateDoc {
    type Args = GdriveCreateDocArgs;

    fn name(&self) -> &'static str {
        "gdrive_create_doc"
    }

    fn description(&self) -> &'static str {
        "Create a document in Google Drive (requires write scope and `change` approval)."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: GdriveCreateDocArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let service = require_service(&self.0)?;
            let id = match resolve_gdrive_id(service, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let mut payload = json!({ "name": args.name });
            if let Some(content) = args.content {
                payload["content"] = Value::String(content);
            }
            if let Some(mime) = args.content_mime_type {
                payload["content_mime_type"] = Value::String(mime);
            }
            if let Some(folder_id) = args.folder_id {
                payload["folder_id"] = Value::String(folder_id);
            }
            if let Some(desc) = args.description {
                payload["description"] = Value::String(desc);
            }
            if let Some(convert) = args.convert {
                payload["convert"] = Value::Bool(convert);
            }
            Ok(
                match service.gdrive_execute(&id, "create_doc", payload).await {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

#[derive(Clone, Debug)]
struct GdriveUpdateDoc(ConnectionsPluginState);

#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
struct GdriveUpdateDocArgs {
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    #[garde(length(min = 1, max = 200))]
    file_id: String,
    #[garde(inner(length(min = 1, max = 500)))]
    name: Option<String>,
    #[garde(inner(length(max = 2000)))]
    description: Option<String>,
    #[garde(inner(length(max = 500_000)))]
    content: Option<String>,
    #[garde(inner(length(min = 1, max = 200)))]
    content_mime_type: Option<String>,
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for GdriveUpdateDoc {
    type Args = GdriveUpdateDocArgs;

    fn name(&self) -> &'static str {
        "gdrive_update_doc"
    }

    fn description(&self) -> &'static str {
        "Update the name, description, or contents of a Google Drive file (gated by `change`)."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: GdriveUpdateDocArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let service = require_service(&self.0)?;
            let id = match resolve_gdrive_id(service, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let mut payload = json!({ "file_id": args.file_id });
            if let Some(name) = args.name {
                payload["name"] = Value::String(name);
            }
            if let Some(desc) = args.description {
                payload["description"] = Value::String(desc);
            }
            if let Some(content) = args.content {
                payload["content"] = Value::String(content);
            }
            if let Some(mime) = args.content_mime_type {
                payload["content_mime_type"] = Value::String(mime);
            }
            Ok(
                match service.gdrive_execute(&id, "update_doc", payload).await {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

#[derive(Clone, Debug)]
struct GdriveShare(ConnectionsPluginState);

#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
struct GdriveShareArgs {
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    #[garde(length(min = 1, max = 200))]
    file_id: String,
    #[garde(length(min = 3, max = 320))]
    email: String,
    #[garde(inner(length(min = 1, max = 32)))]
    role: Option<String>,
    #[garde(skip)]
    send_notification: Option<bool>,
    #[garde(inner(length(max = 1000)))]
    message: Option<String>,
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for GdriveShare {
    type Args = GdriveShareArgs;

    fn name(&self) -> &'static str {
        "gdrive_share"
    }

    fn description(&self) -> &'static str {
        "Grant another person reader, commenter, or writer access to a Google Drive file."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: GdriveShareArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let service = require_service(&self.0)?;
            let id = match resolve_gdrive_id(service, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let mut payload = json!({
                "file_id": args.file_id,
                "email": args.email,
            });
            if let Some(role) = args.role {
                payload["role"] = Value::String(role);
            }
            if let Some(notify) = args.send_notification {
                payload["send_notification"] = Value::Bool(notify);
            }
            if let Some(msg) = args.message {
                payload["message"] = Value::String(msg);
            }
            Ok(
                match service.gdrive_execute(&id, "share_file", payload).await {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

#[derive(Clone, Debug)]
struct GdriveTrash(ConnectionsPluginState);

#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
struct GdriveTrashArgs {
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    #[garde(length(min = 1, max = 200))]
    file_id: String,
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for GdriveTrash {
    type Args = GdriveTrashArgs;

    fn name(&self) -> &'static str {
        "gdrive_trash"
    }

    fn description(&self) -> &'static str {
        "Move a Google Drive file to the trash (blocked by default unless allowed in Connections)."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: GdriveTrashArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let service = require_service(&self.0)?;
            let id = match resolve_gdrive_id(service, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let payload = json!({ "file_id": args.file_id });
            Ok(
                match service.gdrive_execute(&id, "trash_file", payload).await {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

// ── Added MCP server tools ───────────────────────────────────────────────────

#[derive(Clone, Debug)]
struct McpTools(ConnectionsPluginState);

impl PluginTool for McpTools {
    type Args = NoPluginArgs;

    fn name(&self) -> &'static str {
        "mcp_tools"
    }

    fn description(&self) -> &'static str {
        "The MCP servers the user added in Connections that this room's Space may use, with each \
         tool's name, what it does, its group (read, change or delete: changing and deleting ask \
         the user unless they allowed them) and its input schema. Call one with mcp_call."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        _: NoPluginArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = require_service(&self.0)?;
            let (space, _) =
                gate::caller_space(service, ctx.room, ctx.worker, ctx.inbound_space).await;
            let servers = service
                .mcp_servers(space)
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            if servers.is_empty() {
                return Ok(PluginToolOutput::text(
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
            PluginToolOutput::json(&listed)
        })
    }
}

#[derive(Clone, Debug)]
struct McpCall(ConnectionsPluginState);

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

impl PluginTool for McpCall {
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

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: McpCallArgs,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = require_service(&self.0)?;
            let id = gate::mcp_server_id(&args.server);
            let arguments = Value::Object(args.arguments.into_iter().collect());
            match service.mcp_call(&id, args.tool.trim(), arguments).await {
                Ok(result) => Ok(PluginToolOutput::text(
                    serde_json::to_string(&result).unwrap_or_default(),
                )),
                Err(why) => Ok(PluginToolOutput::error(format!("{id}: {why}"))),
            }
        })
    }
}
