//! `gmail_connect`: a sign-in link (the auth broker's) for one of the owner's Gmail accounts,
//! read-only.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::MessagingPluginState;

/// Registers `gmail_connect` in room scope.
pub(crate) fn register(
    registrar: &mut PluginToolRegistrar<'_>,
    state: &MessagingPluginState,
) -> Result<(), PluginError> {
    registrar.register(&[ToolScope::Room], GmailConnect(state.clone()))
}

/// Signs a Gmail account in.
#[derive(Clone, Debug)]
struct GmailConnect(MessagingPluginState);

/// `gmail_connect`'s arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct GmailConnectArgs {
    /// A short name for the account (home, work): lowercase letters and digits.
    #[schema(pattern = "^[a-z0-9]{2,20}$")]
    #[garde(length(min = 2, max = 20))]
    account: String,
    /// The address the user signs in with (it's refused if they pick another).
    #[garde(length(max = 320))]
    email: Option<String>,
}

impl PluginTool for GmailConnect {
    type Args = GmailConnectArgs;

    fn name(&self) -> &'static str {
        "gmail_connect"
    }

    fn description(&self) -> &'static str {
        "Sign one of the user's Gmail accounts in to be read here (read-only: gmail.readonly), or \
         again when messages_chats says Google no longer takes its sign-in. account: a short name \
         for it (personal, work): its mail reads as \"Email\" (personal) or \"Email Work\". email: \
         the address they sign in with, kept as its label. Returns a sign-in link (ten minutes): \
         open it in their browser for that account so they sign in and allow it on Google's \
         screen; the sign-in is sealed on the server (never in a chat) and its mail comes with \
         the messages. It shows in Connections as gmail:<account>."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            if !opensecond_core::messaging::mail::is_account_name(&args.account) {
                return Ok(PluginToolOutput::text(
                    "Can't yet: account: 2 to 20 lowercase letters and digits (home, work).",
                ));
            }
            let email = args.email.as_deref().filter(|e| !e.trim().is_empty());
            let answer = self
                .0
                .connections()
                .start_gmail_oauth(&args.account, email)
                .await;
            Ok(PluginToolOutput::text(match answer {
                Ok(url) => format!(
                    "{url} (a sign-in for gmail:{}; it waits ten minutes)",
                    args.account
                ),
                Err(error) => format!("Can't yet: {error}"),
            }))
        })
    }
}
