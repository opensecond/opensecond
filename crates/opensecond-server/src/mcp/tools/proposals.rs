//! `propose_task`: a task offered under the assistant's reply, as a card the owner starts or
//! sets aside with one tap.

use opensecond_api::proposals::ProposalKind;
use serde::Deserialize;

use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::proposals::ProposalDraft;

/// The most proposals one reply carries.
const MOST: usize = 3;

/// Offers the owner a task under the reply.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ProposeTask;

/// `propose_task`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ProposeTaskArgs {
    /// A few words: the card's title.
    #[garde(length(chars, min = 1, max = 120))]
    pub(super) title: String,
    /// What it would do, a sentence or two.
    #[garde(length(chars, min = 1, max = 600))]
    pub(super) summary: String,
    /// What it covers, on one short line.
    #[garde(length(chars, max = 160))]
    pub(super) scope: Option<String>,
    /// About how long it would take ("about an hour").
    #[garde(length(chars, max = 60))]
    pub(super) eta: Option<String>,
    /// "task" (default): work done once; "routine": something done again on a schedule.
    #[garde(length(max = 16))]
    pub(super) kind: Option<String>,
    /// More for the thread that works it if started: what done looks like, what to prepare.
    #[garde(length(chars, max = 20_000))]
    pub(super) brief: Option<String>,
}

/// Text with its ends trimmed, none when that leaves nothing.
fn trimmed(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

impl Tool for ProposeTask {
    type Args = ProposeTaskArgs;

    fn name(&self) -> &'static str {
        "propose_task"
    }

    fn description(&self) -> &'static str {
        "Offer the user a piece of work as a card under your reply, with Start and Not now. Use \
         it when you suggest doing something that deserves its own thread (a fix, a draft, a \
         research pass, a recurring check) instead of asking \"should I?\" in prose. Nothing is \
         made until they tap Start: then it runs as your own task in a thread of its own. Not \
         now just sets it aside. Don't also create the task or ask under Needs you. title: a \
         few words; summary: what it would do; scope: one short line; eta: rough time; kind: \
         \"task\" or \"routine\"; brief: more for the thread that works it. It goes out with \
         your reply (call it before you finish); at most 3 per reply."
    }

    fn call(
        &self,
        ctx: &ToolContext,
        args: ProposeTaskArgs,
    ) -> impl Future<Output = Result<ToolOutput, ToolError>> + Send {
        std::future::ready(propose(ctx, args))
    }
}

/// Queues the proposal on the room's turn: nothing to wait on.
pub(super) fn propose(ctx: &ToolContext, args: ProposeTaskArgs) -> Result<ToolOutput, ToolError> {
    let kind = match args.kind.as_deref().map(str::trim) {
        None | Some("" | "task" | "thread") => ProposalKind::Task,
        Some("routine") => ProposalKind::Routine,
        Some(other) => {
            return Err(ToolError::refused(format!(
                "kind is \"task\" or \"routine\", not \"{other}\""
            )));
        }
    };
    let title = args.title.trim().to_owned();
    let summary = args.summary.trim().to_owned();
    if title.is_empty() || summary.is_empty() {
        return Err(ToolError::refused("a proposal needs a title and a summary"));
    }
    let queued = ctx.app.talk().propose(
        ctx.room,
        ProposalDraft {
            kind,
            title: title.clone(),
            summary,
            scope: trimmed(args.scope),
            eta: trimmed(args.eta),
            brief: trimmed(args.brief),
        },
        MOST,
    );
    if !queued {
        return Ok(ToolOutput::error(format!(
            "Not proposed: this reply already carries {MOST} proposals. Keep the ones that \
             matter most."
        )));
    }
    Ok(ToolOutput::text(format!(
        "Proposed \"{title}\": it shows under your reply with Start and Not now. Nothing \
         is made until the user taps Start."
    )))
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    reg.register_room_lazy(ProposeTask, &[]);
}
