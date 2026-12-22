//! `slack_file` and `slack_send`: a file in a Slack message, fetched; and one message as the
//! owner, only after the owner's OK on the exact text.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_api::mcp::Content;
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::MessagingPluginState;
use crate::slack::SlackFileError;

/// Registers `slack_file` in `[Room, Worker]` and `slack_send` in `[Room]`.
pub(crate) fn register(
    registrar: &mut PluginToolRegistrar<'_>,
    state: &MessagingPluginState,
) -> Result<(), PluginError> {
    registrar.register(
        &[ToolScope::Room, ToolScope::Worker],
        SlackFileTool(state.clone()),
    )?;
    registrar.register(&[ToolScope::Room], SlackSend(state.clone()))?;
    Ok(())
}

/// A file in a Slack message.
#[derive(Clone, Debug)]
struct SlackFileTool(MessagingPluginState);

/// `slack_file`'s arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct SlackFileArgs {
    /// The file's id, F….
    #[garde(length(min = 1, max = 64))]
    file: String,
}

impl PluginTool for SlackFileTool {
    type Args = SlackFileArgs;

    fn name(&self) -> &'static str {
        "slack_file"
    }

    fn description(&self) -> &'static str {
        "A file in a Slack message (shown as \"[file: name, kind; slack_file F…]\"): fetched with \
         the user's Slack token and saved here; returns its path (read it: a PDF, a document) and \
         a picture to look at. Only when the user asks about their messages. Quote only what \
         answers them; other people's words are private. Never send anything."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let messaging = self
                .0
                .messaging()
                .ok_or_else(|| PluginError::Internal("messaging service not bound".to_owned()))?;
            match messaging.slack().file(args.file.trim()).await {
                Ok((file, image)) => {
                    let info = serde_json::to_string(&file)
                        .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
                    let mut content = Vec::new();
                    if let Some(image) = image {
                        content.push(Content::Image {
                            data: image.data,
                            mime_type: image.mime_type,
                        });
                    }
                    content.push(Content::text(info));
                    Ok(PluginToolOutput {
                        content,
                        is_error: false,
                    })
                }
                Err(SlackFileError::Refused(why)) => {
                    Ok(PluginToolOutput::text(format!("Couldn't fetch it: {why}")))
                }
                Err(error) => Err(PluginError::ToolFailed(error.to_string())),
            }
        })
    }
}

/// One Slack message as the owner.
#[derive(Clone, Debug)]
struct SlackSend(MessagingPluginState);

/// `slack_send`'s arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct SlackSendArgs {
    /// The chat id from `messages_chats` / `messages_search` (`slack:Workspace:Name`).
    #[garde(length(min = 1, max = 500))]
    chat: String,
    /// Exactly what the user approved, plain text.
    #[garde(length(min = 1, max = 4000))]
    text: String,
    /// The task the message belongs to: the OK and the log go there.
    #[garde(skip)]
    task_id: Option<i64>,
}

impl PluginTool for SlackSend {
    type Args = SlackSendArgs;

    fn name(&self) -> &'static str {
        "slack_send"
    }

    fn description(&self) -> &'static str {
        "Send the user's Slack message, posted as them (their user token) in a workspace where \
         their Slack app is installed. chat: the chat id from messages_chats / messages_search \
         (slack:Workspace:Name, slack:Workspace:#channel). text: exactly what they approved, plain \
         text (no markdown, links in brackets, *bold*, _italic_, backticks or bullets: refused). \
         The first call sends nothing: the user is asked to Send it or Cancel with the chat and the \
         exact text. Their Send it posts that one message by itself and logs it on the task (you're \
         told; don't call again for it). Their clear go in this chat (\"send it\", \"do it\") as \
         their next message after you showed them the exact text (and who it's for) is the OK too: \
         then the call sends right away. One message per OK; a changed text is a new ask; never a \
         resend."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let messaging = self
                .0
                .messaging()
                .ok_or_else(|| PluginError::Internal("messaging service not bound".to_owned()))?;
            let said = messaging
                .slack()
                .send(&args.chat, &args.text, args.task_id, Some(ctx.room))
                .await;
            Ok(PluginToolOutput::text(said))
        })
    }
}
