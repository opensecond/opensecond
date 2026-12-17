//! `gdrive_list`, `gdrive_search`, `gdrive_read`, `gdrive_create_doc`, `gdrive_update_doc`,
//! `gdrive_share`, and `gdrive_trash`: scoped Google Drive actions routed strictly through
//! [`crate::services::connections::gate`].

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::connections::gate::caller_space;

async fn resolve_connection_id(
    ctx: &ToolContext,
    explicit: Option<&str>,
) -> Result<String, ToolOutput> {
    let (space, _) = caller_space(ctx).await;
    ctx.app
        .connections()
        .resolve_gdrive(explicit, space)
        .await
        .map(|source| source.id())
        .ok_or_else(|| ToolOutput::error("No Google Drive account is connected."))
}

/// Lists files in Google Drive within the connection's configured folder scope.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GdriveList;

/// `gdrive_list`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct GdriveListArgs {
    /// Connection id (`google-drive:<account>`) or short name; omitted picks the Space's account.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// Optional substring match on file name.
    #[garde(inner(length(min = 1, max = 500)))]
    query: Option<String>,
    /// Optional folder id (must lie inside configured scope when set).
    #[garde(inner(length(min = 1, max = 200)))]
    folder_id: Option<String>,
    /// Optional MIME type filter.
    #[garde(inner(length(min = 1, max = 200)))]
    mime_type: Option<String>,
    /// Maximum files per page (`1..=100`).
    #[garde(range(min = 1, max = 100))]
    page_size: Option<u32>,
    /// Optional Drive pagination token.
    #[garde(inner(length(min = 1, max = 512)))]
    page_token: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for GdriveList {
    type Args = GdriveListArgs;

    fn name(&self) -> &'static str {
        "gdrive_list"
    }

    fn description(&self) -> &'static str {
        "List files in a connected Google Drive account within its configured folder scope."
    }

    async fn call(&self, ctx: &ToolContext, args: GdriveListArgs) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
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
            match ctx
                .app
                .connections()
                .gdrive_execute(&id, "list_files", Value::Object(payload))
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}

/// Full-text searches files in Google Drive within the connection's configured folder scope.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GdriveSearch;

/// `gdrive_search`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct GdriveSearchArgs {
    /// Connection id (`google-drive:<account>`) or short name; omitted picks the Space's account.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// Full-text search phrase.
    #[garde(length(min = 1, max = 500))]
    text: String,
    /// Optional folder id (must lie inside configured scope when set).
    #[garde(inner(length(min = 1, max = 200)))]
    folder_id: Option<String>,
    /// Optional MIME type filter.
    #[garde(inner(length(min = 1, max = 200)))]
    mime_type: Option<String>,
    /// Maximum matches per page (`1..=100`).
    #[garde(range(min = 1, max = 100))]
    page_size: Option<u32>,
    /// Optional Drive pagination token.
    #[garde(inner(length(min = 1, max = 512)))]
    page_token: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for GdriveSearch {
    type Args = GdriveSearchArgs;

    fn name(&self) -> &'static str {
        "gdrive_search"
    }

    fn description(&self) -> &'static str {
        "Full-text search files in a connected Google Drive account within its configured folder scope."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: GdriveSearchArgs,
    ) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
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
            match ctx
                .app
                .connections()
                .gdrive_execute(&id, "search_files", payload)
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}

/// Reads or exports the contents of a Google Drive file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GdriveRead;

/// `gdrive_read`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct GdriveReadArgs {
    /// Connection id (`google-drive:<account>`) or short name; omitted picks the Space's account.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// Google Drive file id.
    #[garde(length(min = 1, max = 200))]
    file_id: String,
    /// Optional export MIME type for Google Docs/Sheets/Slides.
    #[garde(inner(length(min = 1, max = 200)))]
    export_mime_type: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for GdriveRead {
    type Args = GdriveReadArgs;

    fn name(&self) -> &'static str {
        "gdrive_read"
    }

    fn description(&self) -> &'static str {
        "Read or export the contents of a Google Drive file within the connection's folder scope."
    }

    async fn call(&self, ctx: &ToolContext, args: GdriveReadArgs) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
            Ok(id) => id,
            Err(out) => return Ok(out),
        };
        let mut payload = json!({ "file_id": args.file_id });
        if let Some(export) = args.export_mime_type {
            payload["export_mime_type"] = Value::String(export);
        }
        Ok(
            match ctx
                .app
                .connections()
                .gdrive_execute(&id, "read_file", payload)
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}

/// Creates a new document in Google Drive (gated by `change` policy).
#[derive(Clone, Copy, Debug)]
pub(crate) struct GdriveCreateDoc;

/// `gdrive_create_doc`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct GdriveCreateDocArgs {
    /// Connection id (`google-drive:<account>`) or short name; omitted picks the Space's account.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// Document title.
    #[garde(length(min = 1, max = 500))]
    name: String,
    /// Optional initial content.
    #[garde(inner(length(max = 500_000)))]
    content: Option<String>,
    /// Optional MIME type for `content`.
    #[garde(inner(length(min = 1, max = 200)))]
    content_mime_type: Option<String>,
    /// Optional destination folder id.
    #[garde(inner(length(min = 1, max = 200)))]
    folder_id: Option<String>,
    /// Optional file description.
    #[garde(inner(length(max = 2000)))]
    description: Option<String>,
    /// Convert to a native Google Doc (`true` by default).
    #[garde(skip)]
    convert: Option<bool>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for GdriveCreateDoc {
    type Args = GdriveCreateDocArgs;

    fn name(&self) -> &'static str {
        "gdrive_create_doc"
    }

    fn description(&self) -> &'static str {
        "Create a document in Google Drive (requires write scope and `change` approval)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: GdriveCreateDocArgs,
    ) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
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
            match ctx
                .app
                .connections()
                .gdrive_execute(&id, "create_doc", payload)
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}

/// Updates an existing Google Drive document's metadata or content (gated by `change`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct GdriveUpdateDoc;

/// `gdrive_update_doc`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct GdriveUpdateDocArgs {
    /// Connection id (`google-drive:<account>`) or short name; omitted picks the Space's account.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// File id to update.
    #[garde(length(min = 1, max = 200))]
    file_id: String,
    /// Optional new file name.
    #[garde(inner(length(min = 1, max = 500)))]
    name: Option<String>,
    /// Optional new description.
    #[garde(inner(length(max = 2000)))]
    description: Option<String>,
    /// Optional replacement content.
    #[garde(inner(length(max = 500_000)))]
    content: Option<String>,
    /// Optional MIME type for `content`.
    #[garde(inner(length(min = 1, max = 200)))]
    content_mime_type: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for GdriveUpdateDoc {
    type Args = GdriveUpdateDocArgs;

    fn name(&self) -> &'static str {
        "gdrive_update_doc"
    }

    fn description(&self) -> &'static str {
        "Update the name, description, or contents of a Google Drive file (gated by `change`)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: GdriveUpdateDocArgs,
    ) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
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
            match ctx
                .app
                .connections()
                .gdrive_execute(&id, "update_doc", payload)
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}

/// Shares a Google Drive file with another user (gated by `share`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct GdriveShare;

/// `gdrive_share`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct GdriveShareArgs {
    /// Connection id (`google-drive:<account>`) or short name; omitted picks the Space's account.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// File id to share.
    #[garde(length(min = 1, max = 200))]
    file_id: String,
    /// Recipient email address.
    #[garde(length(min = 3, max = 320))]
    email: String,
    /// Role: `reader`, `commenter`, or `writer` (defaults to `reader`).
    #[garde(inner(length(min = 1, max = 32)))]
    role: Option<String>,
    /// Whether Google should send a notification email.
    #[garde(skip)]
    send_notification: Option<bool>,
    /// Optional notification email message.
    #[garde(inner(length(max = 1000)))]
    message: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for GdriveShare {
    type Args = GdriveShareArgs;

    fn name(&self) -> &'static str {
        "gdrive_share"
    }

    fn description(&self) -> &'static str {
        "Grant another person reader, commenter, or writer access to a Google Drive file."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: GdriveShareArgs,
    ) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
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
            match ctx
                .app
                .connections()
                .gdrive_execute(&id, "share_file", payload)
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}

/// Moves a Google Drive file to the trash (gated by `delete`, which defaults to `Never`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct GdriveTrash;

/// `gdrive_trash`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct GdriveTrashArgs {
    /// Connection id (`google-drive:<account>`) or short name; omitted picks the Space's account.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// File id to move to trash.
    #[garde(length(min = 1, max = 200))]
    file_id: String,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for GdriveTrash {
    type Args = GdriveTrashArgs;

    fn name(&self) -> &'static str {
        "gdrive_trash"
    }

    fn description(&self) -> &'static str {
        "Move a Google Drive file to the trash (blocked by default unless allowed in Connections)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: GdriveTrashArgs,
    ) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
            Ok(id) => id,
            Err(out) => return Ok(out),
        };
        let payload = json!({ "file_id": args.file_id });
        Ok(
            match ctx
                .app
                .connections()
                .gdrive_execute(&id, "trash_file", payload)
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}
