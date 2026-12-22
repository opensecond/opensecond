//! `messages_chats`, `messages_read`, `messages_search` and `replied`: the owner's messages
//! everywhere (iMessage, SMS and WhatsApp from the Mac, Slack, email), read-only.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::MessagingPluginState;

/// Registers all 4 read-only messaging tools in `[Room, Worker]`.
pub(crate) fn register(
    registrar: &mut PluginToolRegistrar<'_>,
    state: &MessagingPluginState,
) -> Result<(), PluginError> {
    let scopes = &[ToolScope::Room, ToolScope::Worker];
    registrar.register(scopes, MessagesChats(state.clone()))?;
    registrar.register(scopes, MessagesRead(state.clone()))?;
    registrar.register(scopes, MessagesSearch(state.clone()))?;
    registrar.register(scopes, RepliedTool(state.clone()))?;
    Ok(())
}

/// What every reading tool's description ends with.
macro_rules! private {
    ($text:literal) => {
        concat!(
            $text,
            " Only when the user asks about their messages. Quote only what answers them; other \
             people's words are private. Never send anything."
        )
    };
}

const fn seven() -> i64 {
    7
}

const fn forty() -> u64 {
    40
}

const fn ninety() -> i64 {
    90
}

const fn thirty() -> u64 {
    30
}

fn require_messaging(state: &MessagingPluginState) -> Result<crate::Messaging, PluginError> {
    state
        .messaging()
        .ok_or_else(|| PluginError::Internal("messaging service not bound".to_owned()))
}

/// The owner's recent chats everywhere.
#[derive(Clone, Debug)]
struct MessagesChats(MessagingPluginState);

/// `messages_chats`' arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct ChatsArgs {
    /// How many days back.
    #[serde(default = "seven")]
    #[schema(default = 7, minimum = 1, maximum = 90)]
    #[garde(range(min = 1, max = 90))]
    days: i64,
}

impl PluginTool for MessagesChats {
    type Args = ChatsArgs;

    fn name(&self) -> &'static str {
        "messages_chats"
    }

    fn description(&self) -> &'static str {
        private!(
            "The user's recent chats: iMessage, SMS, WhatsApp (names, last message time, unread), \
             Slack (what Slack notified them about: DMs, mentions, their threads) and email (their \
             Gmail accounts: inbox and sent, one chat per person, ids email:<account>:<address>)."
        )
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let messaging = require_messaging(&self.0)?;
            Ok(PluginToolOutput::text(
                messaging.messages().chats(args.days).await,
            ))
        })
    }
}

/// One chat's latest messages.
#[derive(Clone, Debug)]
struct MessagesRead(MessagingPluginState);

/// `messages_read`' arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct ReadArgs {
    /// The chat's id, from `messages_chats` or `messages_search`.
    #[garde(length(min = 1, max = 500))]
    chat: String,
    /// How many messages.
    #[serde(default = "forty")]
    #[schema(default = 40, minimum = 1, maximum = 200)]
    #[garde(range(min = 1, max = 200))]
    limit: u64,
}

impl PluginTool for MessagesRead {
    type Args = ReadArgs;

    fn name(&self) -> &'static str {
        "messages_read"
    }

    fn description(&self) -> &'static str {
        private!(
            "The latest messages in one chat (id from messages_chats or messages_search; Slack ids \
             start with slack:, email with email:: every email with that person, from Gmail \
             itself), oldest first."
        )
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let messaging = require_messaging(&self.0)?;
            let read = messaging
                .messages()
                .read(args.chat.trim(), args.limit)
                .await;
            Ok(PluginToolOutput::text(read))
        })
    }
}

/// The owner's messages by words or a name.
#[derive(Clone, Debug)]
struct MessagesSearch(MessagingPluginState);

/// `messages_search`' arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct SearchArgs {
    /// Words or a person's name.
    #[garde(length(min = 2, max = 500))]
    q: String,
    /// How many days back.
    #[serde(default = "ninety")]
    #[schema(default = 90, minimum = 1, maximum = 3650)]
    #[garde(range(min = 1, max = 3650))]
    days: i64,
    /// How many hits.
    #[serde(default = "thirty")]
    #[schema(default = 30, minimum = 1, maximum = 100)]
    #[garde(range(min = 1, max = 100))]
    limit: u64,
}

impl PluginTool for MessagesSearch {
    type Args = SearchArgs;

    fn name(&self) -> &'static str {
        "messages_search"
    }

    fn description(&self) -> &'static str {
        private!(
            "Search the user's messages (iMessage, SMS, WhatsApp, Slack, and their email: Gmail's \
             own search of their whole mailboxes, so Gmail's words work there too, from:ann) by \
             words or a person's name, newest first (default last 90 days)."
        )
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let messaging = require_messaging(&self.0)?;
            let found = messaging
                .messages()
                .search(&args.q, args.days, args.limit)
                .await;
            Ok(PluginToolOutput::text(found))
        })
    }
}

/// Whether the owner already answered in a chat.
#[derive(Clone, Debug)]
struct RepliedTool(MessagingPluginState);

/// `replied`' arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct RepliedArgs {
    /// The chat's id (`messages_chats` or `messages_search`).
    #[garde(length(min = 1, max = 500))]
    chat: String,
    /// When the message to answer arrived (ISO); left out, 3 days ago.
    #[garde(length(max = 64))]
    since: Option<String>,
}

impl PluginTool for RepliedTool {
    type Args = RepliedArgs;

    fn name(&self) -> &'static str {
        "replied"
    }

    fn description(&self) -> &'static str {
        "Did the user already write in this chat? Call it before drafting or proposing any reply \
         for them. chat: its id (messages_chats or messages_search). since: when the message \
         you'd answer arrived (ISO; default 3 days ago). Returns answered and their messages there \
         since then."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let messaging = require_messaging(&self.0)?;
            let replied = messaging
                .messages()
                .replied(args.chat.trim(), args.since.as_deref())
                .await
                .map_err(PluginError::ToolRefused)?;
            serde_json::to_string(&replied)
                .map(PluginToolOutput::text)
                .map_err(|err| PluginError::ToolFailed(err.to_string()))
        })
    }
}
