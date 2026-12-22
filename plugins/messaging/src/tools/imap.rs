//! `imap_list_folders`, `imap_read`, `imap_search`, `imap_draft`, and `imap_send`: scoped
//! app-password email actions routed through [`crate::MessagingConnectionHost`].

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use utoipa::ToSchema;

use crate::MessagingPluginState;

/// Registers all 5 IMAP tools in `[Room]`.
pub(crate) fn register(
    registrar: &mut PluginToolRegistrar<'_>,
    state: &MessagingPluginState,
) -> Result<(), PluginError> {
    let scopes = &[ToolScope::Room];
    registrar.register(scopes, ImapListFolders(state.clone()))?;
    registrar.register(scopes, ImapRead(state.clone()))?;
    registrar.register(scopes, ImapSearch(state.clone()))?;
    registrar.register(scopes, ImapDraft(state.clone()))?;
    registrar.register(scopes, ImapSend(state.clone()))?;
    Ok(())
}

async fn resolve_connection_id(
    state: &MessagingPluginState,
    ctx: &PluginToolContext,
    explicit: Option<&str>,
) -> Result<String, PluginToolOutput> {
    state
        .connections()
        .resolve_imap(ctx, explicit)
        .await
        .ok_or_else(|| PluginToolOutput::error("No IMAP mailbox is connected."))
}

/// Lists folders and unread counts on an IMAP connection.
#[derive(Clone, Debug)]
struct ImapListFolders(MessagingPluginState);

/// `imap_list_folders`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
struct ImapListFoldersArgs {
    /// Connection id (`imap:<account>`) or short name; omitted picks the active Space's mailbox.
    #[garde(inner(length(min = 1, max = 80)))]
    connection: Option<String>,
    /// Optional task id for dependency tracking.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for ImapListFolders {
    type Args = ImapListFoldersArgs;

    fn name(&self) -> &'static str {
        "imap_list_folders"
    }

    fn description(&self) -> &'static str {
        "List folders and message/unread counts on a connected IMAP mailbox."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let id = match resolve_connection_id(&self.0, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            Ok(match self.0.connections().imap_list_folders(&id).await {
                Ok(text) => PluginToolOutput::text(text),
                Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
            })
        })
    }
}

/// Reads recent email messages from a scoped IMAP folder.
#[derive(Clone, Debug)]
struct ImapRead(MessagingPluginState);

/// `imap_read`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
struct ImapReadArgs {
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

impl PluginTool for ImapRead {
    type Args = ImapReadArgs;

    fn name(&self) -> &'static str {
        "imap_read"
    }

    fn description(&self) -> &'static str {
        "Read recent messages from a connected IMAP mailbox within its configured folder scope."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let id = match resolve_connection_id(&self.0, ctx, args.connection.as_deref()).await {
                Ok(id) => id,
                Err(out) => return Ok(out),
            };
            Ok(
                match self
                    .0
                    .connections()
                    .imap_read(&id, args.folder.as_deref(), args.limit)
                    .await
                {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

/// Searches messages in a scoped IMAP folder.
#[derive(Clone, Debug)]
struct ImapSearch(MessagingPluginState);

/// `imap_search`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
struct ImapSearchArgs {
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

impl PluginTool for ImapSearch {
    type Args = ImapSearchArgs;

    fn name(&self) -> &'static str {
        "imap_search"
    }

    fn description(&self) -> &'static str {
        "Search messages on a connected IMAP mailbox by query, sender, subject, or date."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let id = match resolve_connection_id(&self.0, ctx, args.connection.as_deref()).await {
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
                match self
                    .0
                    .connections()
                    .imap_search(&id, Value::Object(payload))
                    .await
                {
                    Ok(text) => PluginToolOutput::text(text),
                    Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
                },
            )
        })
    }
}

/// Saves a draft to the IMAP mailbox's Drafts folder without sending it.
#[derive(Clone, Debug)]
struct ImapDraft(MessagingPluginState);

/// `imap_draft`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
struct ImapDraftArgs {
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

impl PluginTool for ImapDraft {
    type Args = ImapDraftArgs;

    fn name(&self) -> &'static str {
        "imap_draft"
    }

    fn description(&self) -> &'static str {
        "Save an email draft into the IMAP mailbox Drafts folder without sending it."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let id = match resolve_connection_id(&self.0, ctx, args.connection.as_deref()).await {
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
            Ok(match self.0.connections().imap_draft(&id, payload).await {
                Ok(text) => PluginToolOutput::text(text),
                Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
            })
        })
    }
}

/// Sends an email over SMTP (gated by fixed-core `Ask`).
#[derive(Clone, Debug)]
struct ImapSend(MessagingPluginState);

/// `imap_send`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
struct ImapSendArgs {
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

impl PluginTool for ImapSend {
    type Args = ImapSendArgs;

    fn name(&self) -> &'static str {
        "imap_send"
    }

    fn description(&self) -> &'static str {
        "Send an email over SMTP on behalf of the owner (always gated by Ask or Never policy)."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _ = args.task_id;
            let id = match resolve_connection_id(&self.0, ctx, args.connection.as_deref()).await {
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
            Ok(match self.0.connections().imap_send(&id, payload).await {
                Ok(text) => PluginToolOutput::text(text),
                Err(why) => PluginToolOutput::error(format!("{id}: {why}")),
            })
        })
    }
}
