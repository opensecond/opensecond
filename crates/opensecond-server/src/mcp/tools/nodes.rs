//! MCP tools for conversation-tree node cards, sideways links, and purposeful cross-node
//! reads: `card_set`, `link_set`, `link_drop`, and `node_read` (ADR 0038 Phase 3).

use opensecond_api::node::LinkKind;
use opensecond_core::message::Author;
use opensecond_core::{MessageId, RoomId};
use serde::{Deserialize, Serialize};

use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::convert::timestamp_to_api;
use crate::services::nodes::NodeError;

/// Sets or updates this node's distilled summary card.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CardSet;

/// `card_set`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct CardSetArgs {
    /// Distilled summary (goal, state, decisions made, interfaces promised, open questions;
    /// at most 1 500 characters).
    #[garde(length(min = 1, max = 1500))]
    summary: String,
}

impl Tool for CardSet {
    type Args = CardSetArgs;

    fn name(&self) -> &'static str {
        "card_set"
    }

    fn description(&self) -> &'static str {
        "Set or update this room or task thread's distilled summary card (at most 1 500 \
         characters): goal, current state, decisions made, interfaces promised, and open \
         questions. Other linked nodes and parent threads read this card rather than your \
         transcript."
    }

    async fn call(&self, ctx: &ToolContext, args: CardSetArgs) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let Some(node) = editable_room(ctx).await? else {
            return Ok(ToolOutput::error(
                "This task has no conversation thread node yet, so a node card cannot be written.",
            ));
        };
        let actor = if ctx.worker.is_some() {
            "worker"
        } else {
            "assistant"
        };
        match ctx.app.nodes().set_card(node, &args.summary, actor).await {
            Ok(card) => ToolOutput::json(&card),
            Err(error) => node_error(error),
        }
    }
}

/// Sideways link semantics accepted by `link_set` and `link_drop`.
#[derive(Clone, Copy, Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NodeLinkKindArg {
    /// This node waits on `to`; `to`'s roll-ups wake this node with a `link` event.
    DependsOn,
    /// This node's outcomes matter to `to`; this node's roll-ups wake `to` with a `link` event.
    Informs,
    /// Shared context without waking either node on roll-ups.
    RelatesTo,
}

impl From<NodeLinkKindArg> for LinkKind {
    fn from(value: NodeLinkKindArg) -> Self {
        match value {
            NodeLinkKindArg::DependsOn => Self::DependsOn,
            NodeLinkKindArg::Informs => Self::Informs,
            NodeLinkKindArg::RelatesTo => Self::RelatesTo,
        }
    }
}

/// Adds or updates a sideways link from the current node to another room or task thread.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LinkSet;

/// `link_set`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct LinkSetArgs {
    /// Target node (`main`, room id, task key such as `T-42`, or room/thread name).
    #[garde(length(min = 1, max = 200))]
    to: String,
    /// Relationship kind: `depends_on`, `informs`, or `relates_to`.
    #[garde(skip)]
    kind: NodeLinkKindArg,
    /// Optional short note explaining why the nodes are linked (at most 500 characters).
    #[garde(length(max = 500))]
    note: Option<String>,
}

impl Tool for LinkSet {
    type Args = LinkSetArgs;

    fn name(&self) -> &'static str {
        "link_set"
    }

    fn description(&self) -> &'static str {
        "Create or update a sideways link from this node to another room or task thread (`main`, \
         room id, task key like T-42, or room name). Use `depends_on` when waiting on that node, \
         `informs` when outcomes here should wake that node, or `relates_to` for quiet shared \
         card visibility."
    }

    async fn call(&self, ctx: &ToolContext, args: LinkSetArgs) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let Some(from) = editable_room(ctx).await? else {
            return Ok(ToolOutput::error(
                "This task has no conversation thread node yet, so sideways links cannot be set.",
            ));
        };
        let target = match ctx.app.nodes().resolve_room_ref(&args.to).await {
            Ok(room) => room,
            Err(error) => return node_error(error),
        };
        let actor = if ctx.worker.is_some() {
            "worker"
        } else {
            "assistant"
        };
        match ctx
            .app
            .nodes()
            .set_link(
                from,
                target.id,
                args.kind.into(),
                args.note.as_deref(),
                actor,
            )
            .await
        {
            Ok(link) => ToolOutput::json(&link),
            Err(error) => node_error(error),
        }
    }
}

/// Removes a sideways link from the current node to another room or task thread.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LinkDrop;

/// `link_drop`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct LinkDropArgs {
    /// Target node (`main`, room id, task key such as `T-42`, or room/thread name).
    #[garde(length(min = 1, max = 200))]
    to: String,
    /// Relationship kind to remove: `depends_on`, `informs`, or `relates_to`.
    #[garde(skip)]
    kind: NodeLinkKindArg,
}

impl Tool for LinkDrop {
    type Args = LinkDropArgs;

    fn name(&self) -> &'static str {
        "link_drop"
    }

    fn description(&self) -> &'static str {
        "Remove a sideways link (`depends_on`, `informs`, or `relates_to`) between this node and \
         the target node."
    }

    async fn call(&self, ctx: &ToolContext, args: LinkDropArgs) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let Some(from) = editable_room(ctx).await? else {
            return Ok(ToolOutput::error(
                "This task has no conversation thread node yet, so sideways links cannot be dropped.",
            ));
        };
        let target = match ctx.app.nodes().resolve_room_ref(&args.to).await {
            Ok(room) => room,
            Err(error) => return node_error(error),
        };
        match ctx
            .app
            .nodes()
            .drop_link(from, target.id, args.kind.into())
            .await
        {
            Ok(removed) => ToolOutput::json(&serde_json::json!({
                "ok": true,
                "removed": removed,
                "from": from.get(),
                "to": target.id.get(),
            })),
            Err(error) => node_error(error),
        }
    }
}

/// Purposefully reads another node's card, sideways links, and a window of messages.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NodeRead;

/// `node_read`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct NodeReadArgs {
    /// Node to read (`main`, room id, task key such as `T-42`, or room/thread name).
    #[garde(length(min = 1, max = 200))]
    target: String,
    /// Optional message id in the target node to center the window around (defaults to newest).
    #[garde(range(min = 1))]
    around: Option<i64>,
    /// Number of messages to return (1 to 50, defaults to 20).
    #[garde(range(min = 1, max = 50))]
    limit: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeReadMessage {
    id: i64,
    author: &'static str,
    text: String,
    at: opensecond_api::time::Timestamp,
    reply_to: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeReadPayload {
    room: i64,
    name: String,
    task: Option<String>,
    card: Option<String>,
    links: Vec<opensecond_api::node::NodeLink>,
    has_earlier: bool,
    has_later: bool,
    messages: Vec<NodeReadMessage>,
}

impl Tool for NodeRead {
    type Args = NodeReadArgs;

    fn name(&self) -> &'static str {
        "node_read"
    }

    fn description(&self) -> &'static str {
        "Read another node's card, sideways links, and messages (this node's ancestors, \
         descendants, or directly linked nodes). Use `around` with a message id to inspect a \
         specific point in that node's transcript."
    }

    async fn call(&self, ctx: &ToolContext, args: NodeReadArgs) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let target = match ctx.app.nodes().resolve_room_ref(&args.target).await {
            Ok(room) => room,
            Err(error) => return node_error(error),
        };
        let around = args.around.map(MessageId::new);
        let limit = args.limit.unwrap_or(20);
        let actor = ctx
            .identity
            .as_ref()
            .map_or(&opensecond_core::agents::AgentId::MAIN, |id| {
                &id.actor_agent_id
            });
        match ctx
            .app
            .nodes()
            .node_read_for_agent(ctx.room, actor, target.id, around, limit)
            .await
        {
            Ok(res) => {
                let messages = res
                    .page
                    .messages
                    .into_iter()
                    .map(|m| NodeReadMessage {
                        id: m.id.get(),
                        author: match m.author {
                            Author::User => "owner",
                            Author::Assistant => "assistant",
                            Author::Event => "event",
                        },
                        text: m.text,
                        at: timestamp_to_api(m.created_at),
                        reply_to: m.reply_to.map(MessageId::get),
                    })
                    .collect();
                let payload = NodeReadPayload {
                    room: res.target.id.get(),
                    name: res.target.name,
                    task: res.target.task.map(opensecond_core::task::TaskId::key),
                    card: res.card.map(|c| c.body),
                    links: res.links,
                    has_earlier: res.page.has_earlier,
                    has_later: res.page.has_later,
                    messages,
                };
                ToolOutput::json(&payload)
            }
            Err(error) => node_error(error),
        }
    }
}

async fn editable_room(ctx: &ToolContext) -> Result<Option<RoomId>, ToolError> {
    if let Some(worker_task) = ctx.worker {
        let thread = ctx
            .app
            .rooms()
            .store()
            .of_task(worker_task)
            .await
            .map_err(ToolError::failed)?;
        let Some(row) = thread else {
            return Ok(None);
        };
        if row.id != ctx.room {
            return Err(ToolError::refused(
                "worker token room mismatch for node modification",
            ));
        }
        return Ok(Some(row.id));
    }
    Ok(Some(ctx.room))
}

fn node_error(error: NodeError) -> Result<ToolOutput, ToolError> {
    match error {
        NodeError::NotFound => Ok(ToolOutput::error("Node or message not found.")),
        NodeError::Refused(why) => Ok(ToolOutput::error(why)),
        NodeError::Database(db) => Err(ToolError::failed(db)),
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    use crate::plugins::tool_registry::CoreToolScope::Runner;
    reg.register_room_eager(CardSet, &[Runner]);
    reg.register_room_eager(LinkSet, &[Runner]);
    reg.register_room_eager(LinkDrop, &[Runner]);
    reg.register_room_eager(NodeRead, &[Runner]);
}
