//! MCP tools owned by `opensecond-plugin-connections`: the 7 Google Drive tools.
//! Generic `mcp_tools` and `mcp_call` live in core (`opensecond-server`).

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::ConnectionsPluginState;
use crate::gdrive;
use crate::port::ConnectionsCorePort;

fn require_port(state: &ConnectionsPluginState) -> Result<&dyn ConnectionsCorePort, PluginError> {
    state
        .port()
        .ok_or_else(|| PluginError::Internal("connections plugin is not bound".to_owned()))
}

async fn resolve_gdrive_id(
    port: &dyn ConnectionsCorePort,
    ctx: &PluginToolContext,
    explicit: Option<&str>,
) -> Result<String, PluginToolOutput> {
    let space = port
        .caller_space(ctx.room, ctx.worker, ctx.inbound_space)
        .await;
    gdrive::resolve_gdrive(port, explicit, space)
        .await
        .ok_or_else(|| PluginToolOutput::error("No Google Drive account is connected."))
}

/// Registers the 7 Google Drive MCP tools on `registrar`.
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
            let port = require_port(&self.0)?;
            let id = match resolve_gdrive_id(port, ctx, args.connection.as_deref()).await {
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
                match gdrive::gdrive_execute(port, &id, "list_files", Value::Object(payload)).await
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
            let port = require_port(&self.0)?;
            let id = match resolve_gdrive_id(port, ctx, args.connection.as_deref()).await {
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
                match gdrive::gdrive_execute(port, &id, "search_files", payload).await {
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
            let port = require_port(&self.0)?;
            let id = match resolve_gdrive_id(port, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let mut payload = json!({ "file_id": args.file_id });
            if let Some(export) = args.export_mime_type {
                payload["export_mime_type"] = Value::String(export);
            }
            Ok(
                match gdrive::gdrive_execute(port, &id, "read_file", payload).await {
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
            let port = require_port(&self.0)?;
            let id = match resolve_gdrive_id(port, ctx, args.connection.as_deref()).await {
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
                match gdrive::gdrive_execute(port, &id, "create_doc", payload).await {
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
            let port = require_port(&self.0)?;
            let id = match resolve_gdrive_id(port, ctx, args.connection.as_deref()).await {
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
                match gdrive::gdrive_execute(port, &id, "update_doc", payload).await {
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
            let port = require_port(&self.0)?;
            let id = match resolve_gdrive_id(port, ctx, args.connection.as_deref()).await {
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
                match gdrive::gdrive_execute(port, &id, "share_file", payload).await {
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
            let port = require_port(&self.0)?;
            let id = match resolve_gdrive_id(port, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            let payload = json!({ "file_id": args.file_id });
            Ok(
                match gdrive::gdrive_execute(port, &id, "trash_file", payload).await {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}
