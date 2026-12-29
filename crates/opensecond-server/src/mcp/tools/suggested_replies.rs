//! `suggest_replies`: one-tap answers under the assistant's reply, so the owner answers a
//! question or picks a choice without typing.

use opensecond_api::chat::SuggestedReply;
use serde::Deserialize;

use super::{Tool, ToolContext, ToolError, ToolOutput};

/// Offers the owner one-tap answers under the reply.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SuggestReplies;

/// One choice.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ReplyOption {
    /// What the chip says: a few words ("Yes", "Ship it today").
    #[garde(length(chars, min = 1, max = 40))]
    label: String,
    /// What tapping it sends, when not the label itself.
    #[garde(length(chars, max = 500))]
    message: Option<String>,
}

/// `suggest_replies`' arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct SuggestRepliesArgs {
    /// 1-4 choices, in the order they show.
    #[garde(length(min = 1, max = 4), dive)]
    options: Vec<ReplyOption>,
}

impl Tool for SuggestReplies {
    type Args = SuggestRepliesArgs;

    fn name(&self) -> &'static str {
        "suggest_replies"
    }

    fn description(&self) -> &'static str {
        "Offer the user one-tap answers under your reply, as small chips: when your reply asks a \
         question or ends with concrete choices, give 2-4 of them (\"Yes\" / \"No\", or the \
         options themselves) so they answer with one tap instead of typing. options: 1-4 of \
         {label, message?}; label is what the chip says (at most 40 characters), message the \
         exact text a tap sends (default: the label). They go out with your reply (call it \
         before you finish; a second call replaces the first) and disappear once the user \
         writes. Nothing else happens: no task, nothing under Needs you. Skip it on NO_REPLY and \
         on replies that need no answer; use thread_propose for work to start in its own thread."
    }

    fn call(
        &self,
        ctx: &ToolContext,
        args: SuggestRepliesArgs,
    ) -> impl Future<Output = Result<ToolOutput, ToolError>> + Send {
        std::future::ready(suggest(ctx, args))
    }
}

/// The choices, trimmed, without blanks or repeats; a message that only repeats its label is
/// left out.
fn cleaned(options: Vec<ReplyOption>) -> Vec<SuggestedReply> {
    let mut replies: Vec<SuggestedReply> = Vec::with_capacity(options.len());
    for option in options {
        let label = option.label.trim().to_owned();
        if label.is_empty() || replies.iter().any(|r| r.label.eq_ignore_ascii_case(&label)) {
            continue;
        }
        let message = option
            .message
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty() && *m != label);
        replies.push(SuggestedReply { label, message });
    }
    replies
}

/// Queues the choices on the room's turn: nothing to wait on.
fn suggest(ctx: &ToolContext, args: SuggestRepliesArgs) -> Result<ToolOutput, ToolError> {
    let replies = cleaned(args.options);
    if replies.is_empty() {
        return Err(ToolError::refused("give 1-4 options, each with a label"));
    }
    let labels: Vec<&str> = replies.iter().map(|r| r.label.as_str()).collect();
    let said = format!(
        "Suggested {}: they show under your reply as one-tap chips until the user writes.",
        labels.join(" · ")
    );
    ctx.app.talk().suggest_replies(ctx.room, replies);
    Ok(ToolOutput::text(said))
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    reg.register_room_eager(SuggestReplies, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(label: &str, message: Option<&str>) -> ReplyOption {
        ReplyOption {
            label: label.to_owned(),
            message: message.map(str::to_owned),
        }
    }

    #[test]
    fn choices_are_trimmed_and_deduplicated() {
        let replies = cleaned(vec![
            option(" Yes ", None),
            option("yes", Some("Yes please")),
            option("  ", None),
            option("No", Some(" No ")),
            option("Later", Some("Ask me again tomorrow")),
        ]);
        assert_eq!(
            replies,
            [
                SuggestedReply {
                    label: "Yes".to_owned(),
                    message: None
                },
                SuggestedReply {
                    label: "No".to_owned(),
                    message: None
                },
                SuggestedReply {
                    label: "Later".to_owned(),
                    message: Some("Ask me again tomorrow".to_owned())
                },
            ]
        );
    }

    #[test]
    fn arguments_hold_one_to_four_short_labels() {
        use garde::Validate as _;
        let args = |options: Vec<ReplyOption>| SuggestRepliesArgs { options };
        assert!(args(vec![option("Yes", None)]).validate().is_ok());
        assert!(args(Vec::new()).validate().is_err());
        assert!(args(vec![option("a", None); 5]).validate().is_err());
        assert!(
            args(vec![option(&"x".repeat(41), None)])
                .validate()
                .is_err()
        );
        assert!(args(vec![option(&"é".repeat(40), None)]).validate().is_ok());
    }
}
