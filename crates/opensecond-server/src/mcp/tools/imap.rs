//! `imap_list_folders`, `imap_read`, `imap_search`, `imap_draft`, and `imap_send`: scoped
//! app-password email actions routed strictly through [`crate::services::connections::gate`].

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
        .resolve_imap(explicit, space)
        .await
        .map(|source| source.id())
        .ok_or_else(|| ToolOutput::error("No IMAP mailbox is connected."))
}

/// Lists folders and unread counts on an IMAP connection.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImapListFolders;

/// `imap_list_folders`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ImapListFoldersArgs {
    /// Connection id (`imap:<account>`) or short name; omitted picks the active Space's mailbox.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for ImapListFolders {
    type Args = ImapListFoldersArgs;

    fn name(&self) -> &'static str {
        "imap_list_folders"
    }

    fn description(&self) -> &'static str {
        "List folders and message/unread counts on a connected IMAP mailbox."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: ImapListFoldersArgs,
    ) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
            Ok(id) => id,
            Err(out) => return Ok(out),
        };
        Ok(match ctx.app.connections().imap_list_folders(&id).await {
            Ok(text) => ToolOutput::text(text),
            Err(why) => ToolOutput::error(format!("{id}: {why}")),
        })
    }
}

/// Reads recent email messages from a scoped IMAP folder.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImapRead;

/// `imap_read`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ImapReadArgs {
    /// Connection id (`imap:<account>`) or short name; omitted picks the active Space's mailbox.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// Folder name to read (must be within the connection's folder scope when set).
    #[garde(inner(length(min = 1, max = 200)))]
    folder: Option<String>,
    /// Maximum recent messages to return (`1..=50`).
    #[garde(range(min = 1, max = 50))]
    limit: Option<u32>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for ImapRead {
    type Args = ImapReadArgs;

    fn name(&self) -> &'static str {
        "imap_read"
    }

    fn description(&self) -> &'static str {
        "Read recent messages from a connected IMAP mailbox within its configured folder scope."
    }

    async fn call(&self, ctx: &ToolContext, args: ImapReadArgs) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
            Ok(id) => id,
            Err(out) => return Ok(out),
        };
        Ok(
            match ctx
                .app
                .connections()
                .imap_read(&id, args.folder.as_deref(), args.limit)
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}

/// Searches messages in a scoped IMAP folder.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImapSearch;

/// `imap_search`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ImapSearchArgs {
    /// Connection id (`imap:<account>`) or short name; omitted picks the active Space's mailbox.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// Folder name to search (defaults to the first scoped folder).
    #[garde(inner(length(min = 1, max = 200)))]
    folder: Option<String>,
    /// Free-text search query.
    #[garde(inner(length(min = 1, max = 500)))]
    query: Option<String>,
    /// Filter by sender address or display name.
    #[garde(inner(length(min = 1, max = 320)))]
    from: Option<String>,
    /// Filter by subject text.
    #[garde(inner(length(min = 1, max = 500)))]
    subject: Option<String>,
    /// Filter messages on or after `YYYY-MM-DD`.
    #[garde(inner(length(min = 1, max = 32)))]
    since: Option<String>,
    /// Maximum matches to return (`1..=50`).
    #[garde(range(min = 1, max = 50))]
    limit: Option<u32>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for ImapSearch {
    type Args = ImapSearchArgs;

    fn name(&self) -> &'static str {
        "imap_search"
    }

    fn description(&self) -> &'static str {
        "Search messages on a connected IMAP mailbox by query, sender, subject, or date."
    }

    async fn call(&self, ctx: &ToolContext, args: ImapSearchArgs) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
            Ok(id) => id,
            Err(out) => return Ok(out),
        };
        let mut payload = Map::new();
        if let Some(folder) = args.folder {
            payload.insert("folder".to_owned(), Value::String(folder));
        }
        if let Some(query) = args.query {
            payload.insert("query".to_owned(), Value::String(query));
        }
        if let Some(from) = args.from {
            payload.insert("from".to_owned(), Value::String(from));
        }
        if let Some(subject) = args.subject {
            payload.insert("subject".to_owned(), Value::String(subject));
        }
        if let Some(since) = args.since {
            payload.insert("since".to_owned(), Value::String(since));
        }
        if let Some(limit) = args.limit {
            payload.insert("limit".to_owned(), json!(limit));
        }
        Ok(
            match ctx
                .app
                .connections()
                .imap_search(&id, Value::Object(payload))
                .await
            {
                Ok(text) => ToolOutput::text(text),
                Err(why) => ToolOutput::error(format!("{id}: {why}")),
            },
        )
    }
}

/// Saves a draft to the IMAP mailbox's Drafts folder without sending it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImapDraft;

/// `imap_draft`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ImapDraftArgs {
    /// Connection id (`imap:<account>`) or short name; omitted picks the active Space's mailbox.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// `To` recipient email addresses.
    #[serde(default)]
    #[garde(length(max = 100))]
    to: Vec<String>,
    /// `Cc` recipient email addresses.
    #[serde(default)]
    #[garde(length(max = 100))]
    cc: Vec<String>,
    /// Email subject.
    #[garde(length(min = 1, max = 500))]
    subject: String,
    /// Plain-text body.
    #[garde(length(min = 1, max = 100_000))]
    body: String,
    /// Optional `In-Reply-To` message id.
    #[garde(inner(length(max = 500)))]
    in_reply_to: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for ImapDraft {
    type Args = ImapDraftArgs;

    fn name(&self) -> &'static str {
        "imap_draft"
    }

    fn description(&self) -> &'static str {
        "Save an email draft into the IMAP mailbox Drafts folder without sending it."
    }

    async fn call(&self, ctx: &ToolContext, args: ImapDraftArgs) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
            Ok(id) => id,
            Err(out) => return Ok(out),
        };
        let mut payload = json!({
            "to": args.to,
            "cc": args.cc,
            "subject": args.subject,
            "body": args.body,
        });
        if let Some(reply_to) = args.in_reply_to {
            payload["in_reply_to"] = Value::String(reply_to);
        }
        Ok(match ctx.app.connections().imap_draft(&id, payload).await {
            Ok(text) => ToolOutput::text(text),
            Err(why) => ToolOutput::error(format!("{id}: {why}")),
        })
    }
}

/// Sends an email over SMTP (gated by fixed-core `Ask`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImapSend;

/// `imap_send`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ImapSendArgs {
    /// Connection id (`imap:<account>`) or short name; omitted picks the active Space's mailbox.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// `To` recipient email addresses.
    #[garde(length(min = 1, max = 100))]
    to: Vec<String>,
    /// `Cc` recipient email addresses.
    #[serde(default)]
    #[garde(length(max = 100))]
    cc: Vec<String>,
    /// `Bcc` recipient email addresses.
    #[serde(default)]
    #[garde(length(max = 100))]
    bcc: Vec<String>,
    /// Email subject.
    #[garde(length(min = 1, max = 500))]
    subject: String,
    /// Plain-text body.
    #[garde(length(min = 1, max = 100_000))]
    body: String,
    /// Optional `In-Reply-To` message id.
    #[garde(inner(length(max = 500)))]
    in_reply_to: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for ImapSend {
    type Args = ImapSendArgs;

    fn name(&self) -> &'static str {
        "imap_send"
    }

    fn description(&self) -> &'static str {
        "Send an email over SMTP on behalf of the owner (always gated by Ask or Never policy)."
    }

    async fn call(&self, ctx: &ToolContext, args: ImapSendArgs) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let id = match resolve_connection_id(ctx, args.connection.as_deref()).await {
            Ok(id) => id,
            Err(out) => return Ok(out),
        };
        let mut payload = json!({
            "to": args.to,
            "cc": args.cc,
            "bcc": args.bcc,
            "subject": args.subject,
            "body": args.body,
        });
        if let Some(reply_to) = args.in_reply_to {
            payload["in_reply_to"] = Value::String(reply_to);
        }
        Ok(match ctx.app.connections().imap_send(&id, payload).await {
            Ok(text) => ToolOutput::text(text),
            Err(why) => ToolOutput::error(format!("{id}: {why}")),
        })
    }
}
