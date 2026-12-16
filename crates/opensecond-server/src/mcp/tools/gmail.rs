//! `gmail_connect`: a sign-in link (the auth broker's) for one of the owner's Gmail accounts,
//! read-only.

use serde::Deserialize;

use super::{Tool, ToolContext, ToolError, ToolOutput};

/// Signs a Gmail account in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GmailConnect;

/// `gmail_connect`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct GmailConnectArgs {
    /// A short name for the account (home, work): lowercase letters and digits.
    #[schema(pattern = "^[a-z0-9]{2,20}$")]
    #[garde(length(min = 2, max = 20))]
    account: String,
    /// The address the user signs in with (it's refused if they pick another).
    #[garde(length(max = 320))]
    email: Option<String>,
}

impl Tool for GmailConnect {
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

    async fn call(
        &self,
        ctx: &ToolContext,
        args: GmailConnectArgs,
    ) -> Result<ToolOutput, ToolError> {
        if !opensecond_core::messaging::mail::is_account_name(&args.account) {
            return Ok(ToolOutput::text(
                "Can't yet: account: 2 to 20 lowercase letters and digits (home, work).",
            ));
        }
        let start = opensecond_api::connections::ConnectionStart {
            connector: "gmail".to_owned(),
            name: Some(args.account.clone()),
            label: args.email.clone().filter(|e| !e.trim().is_empty()),
            ..opensecond_api::connections::ConnectionStart::default()
        };
        let flow = ctx.app.connections().start_app(&start).await;
        Ok(ToolOutput::text(match flow {
            Ok(flow) => format!(
                "{} (a sign-in for gmail:{}; it waits ten minutes)",
                flow.authorize_url, args.account
            ),
            Err(error) => format!("Can't yet: {error}"),
        }))
    }
}
