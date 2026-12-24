//! `agent_send`: member-scoped agent posting into a room or thread inside the actor's Space
//! (or a room where the actor holds an explicit guest grant).

use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::execution::ExecutionIdentity;
use opensecond_core::message::{Author, NewMessage, preview};
use opensecond_core::room::Room;
use opensecond_core::room_post::{
    PostActor, PostRoom, looks_like_external_bridge_target, may_post,
};
use opensecond_core::scope::{ScopeLifetime, ScopeRole};
use opensecond_core::task::TaskId;
use opensecond_core::{MessageId, RoomId};
use serde::Deserialize;

use super::thread_ops::ThreadArg;
use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::scopes::ScopeSnapshot;

/// Characters of a posted message kept in the activity log.
const LOGGED: usize = 80;

/// Posts a message into a room (or thread within it) the calling agent may post to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AgentSend;

/// `agent_send`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct AgentSendArgs {
    /// Target room: `"Main"`, a channel or room name (optional `#` prefix), a numeric room id,
    /// or a thread handle (`"thread-42"`).
    #[serde(deserialize_with = "super::rooms::string_or_id")]
    #[garde(length(min = 1, max = 200))]
    room: String,
    /// Message text to post; `@mentions` wake same-Space members subject to the hop cap.
    #[garde(length(min = 1, max = 20_000))]
    text: String,
    /// Optional thread inside `room`: a thread handle (`"thread-42"`), numeric thread/message id,
    /// legacy task key, or child thread name.
    #[serde(default)]
    #[garde(skip)]
    thread: Option<ThreadArg>,
}

impl Tool for AgentSend {
    type Args = AgentSendArgs;

    fn name(&self) -> &'static str {
        "agent_send"
    }

    fn description(&self) -> &'static str {
        "Post a message into a room (or thread within it) you belong to in your Space, or where \
         you hold a guest grant. @mentions wake same-Space members; external bridges and \
         cross-Space posts are refused."
    }

    async fn call(&self, ctx: &ToolContext, args: AgentSendArgs) -> Result<ToolOutput, ToolError> {
        let caller = super::agent_set::calling_agent(ctx).await?;
        execute_agent_send(ctx, &caller, &args.room, &args.text, args.thread.as_ref()).await
    }
}

/// Shared execution path for `agent_send` and specialist `room_send`.
pub(super) async fn execute_agent_send(
    ctx: &ToolContext,
    caller: &Agent,
    room_selector: &str,
    text: &str,
    thread: Option<&ThreadArg>,
) -> Result<ToolOutput, ToolError> {
    if text.trim().is_empty() {
        return Ok(ToolOutput::error("Not sent: message text cannot be empty."));
    }
    let trimmed_room = room_selector.trim();
    if let Some(refusal) = reject_external_bridge(ctx, caller, trimmed_room).await? {
        return Ok(refusal);
    }
    let Some(base_room) = ctx
        .app
        .rooms()
        .find_for_agent(caller, trimmed_room)
        .await
        .map_err(ToolError::failed)?
    else {
        return Ok(ToolOutput::error(format!(
            "Not sent: no room matching '{trimmed_room}'."
        )));
    };
    let snapshot = ctx
        .app
        .agent_turns()
        .scopes()
        .snapshot()
        .await
        .map_err(ToolError::failed)?;
    let (target_room, reply_to) = match thread {
        Some(arg) => match resolve_thread_target(ctx, &snapshot, &base_room, arg).await? {
            Ok(resolved) => resolved,
            Err(output) => return Ok(output),
        },
        None => (base_room, None),
    };
    if let Some(refusal) = check_may_post(ctx, &snapshot, caller, target_room.id).await? {
        return Ok(refusal);
    }
    if let Err(limit_err) = ctx.app.rooms().check_and_record_agent_post(&caller.id) {
        return Ok(ToolOutput::error(limit_err));
    }
    let origin_room = ctx.thread.unwrap_or(ctx.room);
    let target_hop = latest_other_agent_hop(ctx, target_room.id, &caller.id).await?;
    let origin_hop = if origin_room == target_room.id {
        0
    } else {
        latest_other_agent_hop(ctx, origin_room, &caller.id).await?
    };
    let post_hop = opensecond_agent_turn::reply_hop(origin_hop.max(target_hop));
    let now = ctx.app.clock().now();
    let stored = ctx
        .app
        .messages()
        .append_attributed(
            NewMessage {
                room: target_room.id,
                author: Author::Assistant,
                text: text.to_owned(),
                reply_to,
            },
            Some(&caller.id),
            post_hop,
            None,
            now,
        )
        .await
        .map_err(ToolError::failed)?;
    if let Err(err) = ctx
        .app
        .agent_turns()
        .record_hop(stored.id, &caller.id, post_hop)
        .await
    {
        tracing::warn!(%err, room = %target_room.id, message = %stored.id, "failed recording hop after agent post");
    }
    let shown = preview(text, LOGGED);
    ctx.app
        .activity()
        .note(format!(
            "{} posted in {}: {shown}",
            caller.name, target_room.name
        ))
        .await
        .map_err(ToolError::failed)?;
    let _own_answers = ctx
        .app
        .talk()
        .dispatch_agent_post(target_room.id, &stored)
        .await;
    Ok(ToolOutput::text(format!(
        "Posted in {} (message {}).",
        target_room.name, stored.id
    )))
}

async fn reject_external_bridge(
    ctx: &ToolContext,
    caller: &Agent,
    selector: &str,
) -> Result<Option<ToolOutput>, ToolError> {
    if !is_external_bridge_selector(ctx, caller, selector).await? {
        return Ok(None);
    }
    let actor = build_actor(ctx, caller, None);
    let bridge_room = PostRoom {
        room_id: ctx.room,
        space: Some(caller.home_space),
        lifetime: ScopeLifetime::Ongoing,
        is_family_room: false,
        is_external_bridge: true,
        send_as_owner: false,
        membership: None,
    };
    Ok(may_post(&actor, &bridge_room)
        .err()
        .map(|refusal| ToolOutput::error(format!("{}: {refusal}", refusal.code()))))
}

async fn is_external_bridge_selector(
    ctx: &ToolContext,
    caller: &Agent,
    selector: &str,
) -> Result<bool, ToolError> {
    if looks_like_external_bridge_target(selector) {
        return Ok(true);
    }
    if caller.id.is_main() {
        return Ok(false);
    }
    let channels = ctx
        .app
        .agents()
        .store()
        .channels(&caller.id)
        .await
        .map_err(ToolError::failed)?;
    Ok(channels
        .iter()
        .any(|channel| channel.address.eq_ignore_ascii_case(selector)))
}

fn build_actor(ctx: &ToolContext, caller: &Agent, snapshot: Option<&ScopeSnapshot>) -> PostActor {
    let is_guest_session = ctx
        .identity
        .as_ref()
        .is_some_and(ExecutionIdentity::is_guest)
        || snapshot.is_some_and(|snap| snap.agent_is_guest_in(ctx.room, &caller.id));
    PostActor {
        agent_id: caller.id.clone(),
        space: caller.home_space,
        principal_kind: caller.principal_kind,
        enabled: caller.enabled,
        is_guest_session,
        origin_room_id: Some(ctx.thread.unwrap_or(ctx.room)),
    }
}

async fn check_may_post(
    ctx: &ToolContext,
    snapshot: &ScopeSnapshot,
    caller: &Agent,
    target_room_id: RoomId,
) -> Result<Option<ToolOutput>, ToolError> {
    let meta = snapshot.metas.get(&target_room_id);
    let space = meta.map(|m| m.space);
    let lifetime = meta.map_or(ScopeLifetime::Ongoing, |m| m.lifetime);
    let membership = snapshot
        .roster(target_room_id)
        .into_iter()
        .find(|entry| entry.agent == caller.id)
        .map(|entry| entry.role)
        .or_else(|| (caller.dm_room_id == Some(target_room_id)).then_some(ScopeRole::Member));
    let is_family_room = match ctx.app.family() {
        Some(family) => family
            .store()
            .person_of(target_room_id)
            .await
            .map_err(ToolError::failed)?
            .is_some(),
        None => false,
    };
    let actor = build_actor(ctx, caller, Some(snapshot));
    let room = PostRoom {
        room_id: target_room_id,
        space,
        lifetime,
        is_family_room,
        is_external_bridge: false,
        send_as_owner: false,
        membership,
    };
    match may_post(&actor, &room) {
        Ok(()) => Ok(None),
        Err(refusal) => Ok(Some(ToolOutput::error(format!(
            "{}: {refusal}",
            refusal.code()
        )))),
    }
}

async fn resolve_thread_target(
    ctx: &ToolContext,
    snapshot: &ScopeSnapshot,
    base_room: &Room,
    arg: &ThreadArg,
) -> Result<Result<(Room, Option<MessageId>), ToolOutput>, ToolError> {
    match arg {
        ThreadArg::Number(n) if *n > 0 => {
            resolve_numeric_thread(ctx, snapshot, base_room, *n).await
        }
        ThreadArg::Number(_) => Ok(Err(ToolOutput::error(
            "thread: expected a positive thread id or handle (thread-42).",
        ))),
        ThreadArg::Key(raw) => resolve_string_thread(ctx, snapshot, base_room, raw).await,
    }
}

async fn resolve_numeric_thread(
    ctx: &ToolContext,
    snapshot: &ScopeSnapshot,
    base_room: &Room,
    n: i64,
) -> Result<Result<(Room, Option<MessageId>), ToolOutput>, ToolError> {
    let rid = RoomId::new(n);
    if let Some(room) = ctx
        .app
        .rooms()
        .store()
        .get(rid)
        .await
        .map_err(ToolError::failed)?
        && snapshot
            .metas
            .get(&rid)
            .is_some_and(|meta| meta.lifetime == ScopeLifetime::Bounded)
    {
        return Ok(verify_thread_ancestry(snapshot, base_room, room));
    }
    let tid = TaskId::new(n);
    if let Some(resolved) =
        resolve_task_thread(ctx, snapshot, base_room, tid, &n.to_string()).await?
    {
        return Ok(resolved);
    }
    let mid = MessageId::new(n);
    if let Some(message) = ctx
        .app
        .messages()
        .get(mid)
        .await
        .map_err(ToolError::failed)?
        && message.room == base_room.id
    {
        return Ok(Ok((base_room.clone(), Some(mid))));
    }
    Ok(Err(ToolOutput::error(format!(
        "Not sent: no thread matching '{n}' in {}.",
        base_room.name
    ))))
}

async fn resolve_task_thread(
    ctx: &ToolContext,
    snapshot: &ScopeSnapshot,
    base_room: &Room,
    tid: TaskId,
    label: &str,
) -> Result<Option<Result<(Room, Option<MessageId>), ToolOutput>>, ToolError> {
    if ctx
        .app
        .tasks()
        .issue(tid)
        .await
        .map_err(ToolError::failed)?
        .is_none()
    {
        return Ok(None);
    }
    let scope_room = ctx
        .app
        .tasks()
        .scope_of(tid)
        .await
        .map_err(ToolError::failed)?;
    let Some(room) = ctx
        .app
        .rooms()
        .store()
        .get(scope_room)
        .await
        .map_err(ToolError::failed)?
    else {
        return Ok(Some(Err(ToolOutput::error(format!(
            "Not sent: no thread matching '{label}'."
        )))));
    };
    Ok(Some(verify_thread_ancestry(snapshot, base_room, room)))
}

async fn resolve_string_thread(
    ctx: &ToolContext,
    snapshot: &ScopeSnapshot,
    base_room: &Room,
    raw: &str,
) -> Result<Result<(Room, Option<MessageId>), ToolOutput>, ToolError> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("thread-") {
        let Some(n) = rest.parse::<i64>().ok().filter(|n| *n > 0) else {
            return Ok(Err(ToolOutput::error(format!(
                "Invalid thread handle: '{trimmed}'."
            ))));
        };
        let rid = RoomId::new(n);
        let Some(room) = ctx
            .app
            .rooms()
            .store()
            .get(rid)
            .await
            .map_err(ToolError::failed)?
        else {
            return Ok(Err(ToolOutput::error(format!(
                "Not sent: no thread matching '{trimmed}'."
            ))));
        };
        if snapshot
            .metas
            .get(&rid)
            .is_none_or(|meta| meta.lifetime != ScopeLifetime::Bounded)
        {
            return Ok(Err(ToolOutput::error(format!(
                "Not sent: room {n} is not a bounded thread."
            ))));
        }
        return Ok(verify_thread_ancestry(snapshot, base_room, room));
    }
    let prefix = opensecond_core::task::wire::KEY_PREFIX.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix(&prefix)
        && let Ok(n) = rest.parse::<i64>()
        && n > 0
    {
        return Ok(
            match resolve_task_thread(ctx, snapshot, base_room, TaskId::new(n), trimmed).await? {
                Some(resolved) => resolved,
                None => Err(ToolOutput::error(format!(
                    "Not sent: no thread matching '{trimmed}'."
                ))),
            },
        );
    }
    if let Ok(n) = trimmed.parse::<i64>()
        && n > 0
    {
        return resolve_numeric_thread(ctx, snapshot, base_room, n).await;
    }
    let all = ctx
        .app
        .rooms()
        .store()
        .list()
        .await
        .map_err(ToolError::failed)?;
    let children: Vec<Room> = all
        .into_iter()
        .filter(|room| {
            snapshot
                .metas
                .get(&room.id)
                .is_some_and(|meta| meta.lifetime == ScopeLifetime::Bounded)
                && is_descendant_of(snapshot, room.id, base_room.id)
        })
        .collect();
    let needle = trimmed.to_lowercase();
    let found = children
        .iter()
        .find(|room| room.name.to_lowercase() == needle)
        .or_else(|| {
            children
                .iter()
                .find(|room| room.name.to_lowercase().starts_with(&needle))
        });
    match found {
        Some(room) => Ok(Ok((room.clone(), None))),
        None => Ok(Err(ToolOutput::error(format!(
            "Not sent: no thread matching '{trimmed}' in {}.",
            base_room.name
        )))),
    }
}

fn verify_thread_ancestry(
    snapshot: &ScopeSnapshot,
    base_room: &Room,
    thread_room: Room,
) -> Result<(Room, Option<MessageId>), ToolOutput> {
    if thread_room.id == base_room.id || is_descendant_of(snapshot, thread_room.id, base_room.id) {
        Ok((thread_room, None))
    } else {
        Err(ToolOutput::error(
            "thread_room_mismatch: Target thread does not belong to the specified room.",
        ))
    }
}

fn is_descendant_of(snapshot: &ScopeSnapshot, mut current: RoomId, ancestor: RoomId) -> bool {
    for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
        let Some(parent) = snapshot.metas.get(&current).and_then(|meta| meta.parent) else {
            return false;
        };
        if parent == ancestor {
            return true;
        }
        current = parent;
    }
    false
}

async fn latest_other_agent_hop(
    ctx: &ToolContext,
    room: RoomId,
    caller: &AgentId,
) -> Result<u32, ToolError> {
    let page = ctx
        .app
        .messages()
        .latest_page(room, 1)
        .await
        .map_err(ToolError::failed)?;
    let Some(last) = page.messages.last() else {
        return Ok(0);
    };
    if last.author != Author::Assistant {
        return Ok(0);
    }
    let hops = ctx
        .app
        .agent_turns()
        .scopes()
        .store()
        .hops(&[last.id])
        .await
        .map_err(ToolError::failed)?;
    let recorded = hops.get(&last.id);
    let author = recorded
        .map(|(agent, _)| agent)
        .or(last.author_agent_id.as_ref());
    if author.is_some_and(|agent| agent != caller) {
        Ok(recorded.map_or(last.hop, |(_, hop)| *hop).max(1))
    } else {
        Ok(0)
    }
}
