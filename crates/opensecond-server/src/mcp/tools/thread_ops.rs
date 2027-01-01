//! Core Thread-native MCP primitives operating purely on Core bounded threads (`rooms` +
//! `room_threads`), `CanonicalThreadService`, `TalkService`, `RunnerService`, and `NodeService`:
//!
//! - `thread_open`: atomic bounded Thread creation under `ctx.room` (or explicit Channel / parent
//!   Thread / anchor message), with optional immediate runner launch and delegation setup.
//! - `thread_reply`: posts a message, checkpoint, or steering instruction into a Thread;
//!   auto-routes to active runner session or wakes the Thread when called from outside.
//! - `thread_ask`: posts an interactive `DecisionCardBlock` inline in the Thread and marks the
//!   Thread as `needs_you` (`WaitingApproval`).
//! - `thread_update`: updates status (including `done` + summary), title, brief, parked date, or
//!   stops active execution.
//! - `thread_read`: unified transcript, live state, card, links, active sessions, delegation
//!   metadata, and sub-threads for one bounded Thread.
//! - `thread_list`: lists Threads filtered by Space/Channel/status/owner/delegation, plus optional
//!   runner capacity summary.
//! - `thread_assign`: reassigns a bounded Thread's DRI (`human` or `agent`), bumping `fence_token`.

#![expect(
    clippy::option_option,
    reason = "partial updates distinguish omitted (unchanged) from explicit null (clear)"
)]

use opensecond_api::canonical_threads::{
    AssignThreadRequest, CreateThreadRequest, SendThreadMessageRequest, ThreadAssigneeKind,
    ThreadListQuery, UpdateThreadRequest,
};
use opensecond_api::chat::{DecisionCardBlock, DecisionCardState, MessageBlock};
use opensecond_api::execution::ThreadStatus;
use opensecond_api::patch::Patch;
use opensecond_api::tasks::AskKind;
use opensecond_core::message::Author;
use opensecond_core::task::TaskId;
use opensecond_core::{MessageId, RoomId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::runners::{ThreadStartArgs, pick_thread_machine, resolve_thread_compute, worktree_of};
use super::{Tool, ToolContext, ToolError, ToolOutput, patch};
use crate::convert::{message_to_api, room_to_api, timestamp_to_api};
use crate::services::runner_api::by;
use crate::services::runners::{SessionId, WorkSession};

/// Positive whole number filter (`> 0`).
fn whole(n: i64) -> Option<i64> {
    (n > 0).then_some(n)
}

/// Thread owner selector (`owner` or `assistant`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OwnerArg {
    /// Human owner.
    Owner,
    /// Assistant / agent.
    Assistant,
}

impl OwnerArg {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Assistant => "assistant",
        }
    }
}

/// Rough size hint preserved for wire compatibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) enum SizeArg {
    /// Small.
    #[serde(alias = "s")]
    S,
    /// Medium.
    #[serde(alias = "m")]
    M,
    /// Large.
    #[serde(alias = "l")]
    L,
    /// Extra large.
    #[serde(alias = "xl")]
    XL,
}

impl SizeArg {
    const fn as_str(self) -> &'static str {
        match self {
            Self::S => "S",
            Self::M => "M",
            Self::L => "L",
            Self::XL => "XL",
        }
    }
}

/// Reply note visibility kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NoteKindArg {
    /// Shown in the Thread conversation.
    Checkpoint,
    /// Trace / activity note without steering.
    Trace,
}

/// Thread lifecycle status accepted by `thread_update`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StatusArg {
    /// Open / active.
    Todo,
    /// Actively working.
    Working,
    /// Active canonical status.
    Active,
    /// Waiting on the owner.
    Waiting,
    /// Needs-you canonical status.
    NeedsYou,
    /// Parked / snoozed.
    Parked,
    /// Completed.
    Done,
    /// Canceled / archived.
    Canceled,
    /// Archived canonical status.
    Archived,
}

impl StatusArg {
    fn to_thread_status(self) -> ThreadStatus {
        match self {
            Self::Todo | Self::Working | Self::Active => ThreadStatus::Active,
            Self::Waiting | Self::NeedsYou => ThreadStatus::NeedsYou,
            Self::Parked => ThreadStatus::Parked,
            Self::Done => ThreadStatus::Done,
            Self::Canceled | Self::Archived => ThreadStatus::Archived,
        }
    }
}

/// Thread filter states accepted by `thread_list`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StateArg {
    /// Waiting on the owner.
    NeedsYou,
    /// Actively working.
    Working,
    /// Open / not yet started.
    NotStarted,
    /// Active canonical state.
    Active,
    /// Parked / snoozed.
    Parked,
    /// Completed.
    Done,
    /// Archived.
    Archived,
}

impl StateArg {
    const fn canonical_status(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::Working | Self::NotStarted | Self::Active => "active",
            Self::Parked => "parked",
            Self::Done => "done",
            Self::Archived => "archived",
        }
    }
}

/// Identifies a Thread by its room id, `thread-<room_id>` handle, or legacy `T-<n>` key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(untagged)]
pub(crate) enum ThreadArg {
    /// Numeric Thread room id (falls back to legacy task id if no bounded Thread room has that id).
    Number(i64),
    /// Handle (`thread-42`), plain number (`"42"`), or legacy key (`T-12`).
    Key(String),
}

impl ThreadArg {
    /// Parses a raw handle string without database access (used for schema tests).
    #[cfg(test)]
    fn parse_kind(&self) -> Option<(&'static str, i64)> {
        match self {
            Self::Number(n) if *n > 0 => Some(("number", *n)),
            Self::Key(raw) => {
                let s = raw.trim();
                let lower = s.to_ascii_lowercase();
                if let Some(rest) = lower.strip_prefix("thread-") {
                    return rest
                        .parse::<i64>()
                        .ok()
                        .filter(|n| *n > 0)
                        .map(|n| ("thread", n));
                }
                let prefix = opensecond_core::task::wire::KEY_PREFIX.to_ascii_lowercase();
                if let Some(rest) = lower.strip_prefix(&prefix) {
                    return rest
                        .parse::<i64>()
                        .ok()
                        .filter(|n| *n > 0)
                        .map(|n| ("task", n));
                }
                s.parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .map(|n| ("number", n))
            }
            Self::Number(_) => None,
        }
    }
}

async fn is_bounded_room(ctx: &ToolContext, room_id: RoomId) -> Result<bool, ToolError> {
    let rooms = ctx.app.rooms().store();
    let Some(room) = rooms.get(room_id).await.map_err(ToolError::failed)? else {
        return Ok(false);
    };
    if room.task.is_some() {
        return Ok(true);
    }
    rooms.is_bounded(room_id).await.map_err(ToolError::failed)
}

/// Resolves `arg` (or the caller's own Thread when omitted) to its bounded Thread `RoomId`,
/// enforcing worker and runner write isolation.
pub(super) async fn resolve_thread(
    ctx: &ToolContext,
    arg: Option<&ThreadArg>,
    writes: bool,
) -> Result<RoomId, ToolError> {
    let room_id = match arg {
        Some(named) => resolve_named_thread(ctx, named).await?,
        None => resolve_default_thread(ctx).await?,
    };
    if writes {
        check_write_scope(ctx, room_id).await?;
    }
    Ok(room_id)
}

async fn resolve_named_thread(ctx: &ToolContext, arg: &ThreadArg) -> Result<RoomId, ToolError> {
    let rooms = ctx.app.rooms().store();
    match arg {
        ThreadArg::Number(n) if *n > 0 => {
            let rid = RoomId::new(*n);
            if is_bounded_room(ctx, rid).await? {
                return Ok(rid);
            }
            if let Some(room) = rooms
                .of_task(TaskId::new(*n))
                .await
                .map_err(ToolError::failed)?
            {
                return Ok(room.id);
            }
            Err(ToolError::refused(format!("No thread {n}.")))
        }
        ThreadArg::Key(raw) => {
            let trimmed = raw.trim();
            let lower = trimmed.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("thread-") {
                let n = rest.parse::<i64>().ok().filter(|n| *n > 0).ok_or_else(|| {
                    ToolError::refused(format!("Invalid thread handle: {trimmed}"))
                })?;
                let rid = RoomId::new(n);
                let Some(room) = rooms.get(rid).await.map_err(ToolError::failed)? else {
                    return Err(ToolError::refused(format!("No thread thread-{n}.")));
                };
                let bounded = room.task.is_some()
                    || rooms.is_bounded(rid).await.map_err(ToolError::failed)?;
                if !bounded {
                    return Err(ToolError::refused(format!(
                        "Room {n} is a Channel, not a Thread."
                    )));
                }
                return Ok(rid);
            }
            let prefix = opensecond_core::task::wire::KEY_PREFIX.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix(&prefix) {
                let n = rest
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| ToolError::refused(format!("Invalid key: {trimmed}")))?;
                let Some(room) = rooms
                    .of_task(TaskId::new(n))
                    .await
                    .map_err(ToolError::failed)?
                else {
                    return Err(ToolError::refused(format!("No thread for {trimmed}.")));
                };
                return Ok(room.id);
            }
            let n = trimmed
                .parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| {
                    ToolError::refused(format!(
                        "thread: expected a thread id or handle (thread-42), got \"{trimmed}\""
                    ))
                })?;
            Box::pin(resolve_named_thread(ctx, &ThreadArg::Number(n))).await
        }
        ThreadArg::Number(_) => Err(ToolError::refused(
            "thread: expected a positive thread id or handle (thread-42).",
        )),
    }
}

async fn resolve_default_thread(ctx: &ToolContext) -> Result<RoomId, ToolError> {
    if let Some(room_id) = ctx.thread
        && is_bounded_room(ctx, room_id).await?
    {
        return Ok(room_id);
    }
    if let Some(task_id) = ctx.worker
        && let Some(room) = ctx
            .app
            .rooms()
            .store()
            .of_task(task_id)
            .await
            .map_err(ToolError::failed)?
    {
        return Ok(room.id);
    }
    if let Some(session) = ctx.session.as_deref()
        && let Some(room_id) = ctx
            .app
            .threads()
            .thread_room_of(session, None)
            .await
            .map_err(ToolError::failed)?
    {
        return Ok(room_id);
    }
    if is_bounded_room(ctx, ctx.room).await? {
        return Ok(ctx.room);
    }
    Err(ToolError::refused(
        "Say which thread (thread: its id or thread-<id>).",
    ))
}

async fn check_write_scope(ctx: &ToolContext, target: RoomId) -> Result<(), ToolError> {
    super::ensure_not_guest_or_revoked(ctx, "thread_write").await?;
    if ctx
        .identity
        .as_ref()
        .is_some_and(opensecond_core::execution::ExecutionIdentity::is_guest)
    {
        return Err(ToolError::refused(
            "cross-space guests cannot modify host threads",
        ));
    }
    if let Some(own_task) = ctx.worker {
        let own_room = ctx
            .app
            .rooms()
            .store()
            .of_task(own_task)
            .await
            .map_err(ToolError::failed)?
            .map(|r| r.id)
            .or(ctx.thread)
            .unwrap_or(ctx.room);
        if target != own_room {
            return Err(ToolError::refused("You may only update your own thread."));
        }
        return Ok(());
    }
    if let Some(session) = ctx.session.as_deref()
        && let Some(linked_room) = ctx
            .app
            .threads()
            .thread_room_of(session, None)
            .await
            .map_err(ToolError::failed)?
        && linked_room != target
    {
        return Err(ToolError::refused(
            "You may only update a thread linked to your session.",
        ));
    }
    Ok(())
}

/// Atomically opens a bounded Thread under `ctx.room` (or explicit Channel / anchor message) with
/// optional immediate room turn or coding-runner session.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadOpen;

/// `thread_open`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadOpenArgs {
    /// Short Thread title.
    #[garde(length(min = 1, max = 500))]
    title: String,
    /// Brief describing what to do and what done looks like.
    #[serde(alias = "body")]
    #[garde(skip)]
    brief: Option<String>,
    /// `assistant` (default) or `owner`.
    #[garde(skip)]
    owner: Option<OwnerArg>,
    /// Parent Channel id (left out: defaults to `ctx.room`, never silent Main).
    #[garde(skip)]
    channel_id: Option<i64>,
    /// Space id (left out: parent Channel's or current room's Space).
    #[garde(skip)]
    space_id: Option<i64>,
    /// Optional parent Thread (id, `thread-<id>`, or legacy `T-<n>`) for sub-threads.
    #[garde(skip)]
    parent_thread_id: Option<ThreadArg>,
    /// Optional message id in `ctx.room` to branch this Thread from.
    #[garde(skip)]
    anchor_message_id: Option<i64>,
    /// Optional deadline date (`YYYY-MM-DD`).
    #[garde(skip)]
    deadline: Option<String>,
    /// Whether the deadline is hard.
    #[garde(skip)]
    hard: Option<bool>,
    /// Optional rough size (`S`, `M`, `L`, `XL`).
    #[garde(skip)]
    size: Option<SizeArg>,
    /// Optional goal id.
    #[serde(default, deserialize_with = "patch")]
    #[garde(skip)]
    goal: Option<Option<i64>>,
    /// Pin to Today (only when the owner asks).
    #[garde(skip)]
    today: Option<bool>,
    /// Tracked flag preserved for wire compatibility.
    #[garde(skip)]
    tracked: Option<bool>,
    /// Optional count progress preserved for wire compatibility.
    #[garde(skip)]
    progress: Option<i64>,
    /// Optional count total preserved for wire compatibility.
    #[garde(skip)]
    total: Option<i64>,
    /// Optional count unit label preserved for wire compatibility.
    #[garde(skip)]
    unit: Option<String>,
    /// Optional model override.
    #[garde(skip)]
    model: Option<String>,
    /// Ultra mode preserved for wire compatibility.
    #[garde(skip)]
    ultra: Option<bool>,
    /// Files or https links preserved for wire compatibility.
    #[garde(skip)]
    files: Option<Vec<String>>,
    /// Start an assistant turn immediately when `brief` is set (default false when `cwd` is absent).
    #[garde(skip)]
    start: Option<bool>,
    /// Working folder on a runner machine: when set, launches a coding-runner session directly in this Thread.
    #[garde(length(max = 4096))]
    cwd: Option<String>,
    /// Runner machine id (default: first available runner).
    #[garde(length(max = 64))]
    machine: Option<String>,
    /// `true` for a dedicated git worktree, or a branch name.
    #[garde(skip)]
    #[schema(value_type = Option<String>)]
    worktree: Option<Value>,
    /// Optional runner account id.
    #[garde(length(max = 128))]
    account: Option<String>,
    /// Runner effort level (`low`, `medium`, `high`, `xhigh`, `max`).
    #[garde(length(max = 16))]
    effort: Option<String>,
    /// Start on the requested runner even if low or offline (only when the owner asks).
    #[serde(default)]
    #[garde(skip)]
    force: bool,
    /// Optional Agent id assigned to own this bounded Thread.
    #[serde(default, alias = "assigneeAgentId")]
    #[garde(skip)]
    assignee_agent_id: Option<String>,
    /// Optional USD execution budget allocated to this bounded Thread in cents.
    #[serde(default, alias = "budgetAllocatedCents")]
    #[garde(skip)]
    budget_allocated_cents: Option<u64>,
    /// Optional delegation rollup policy (`on_all_siblings_terminal`, `on_each_terminal`, `manual`).
    #[serde(default, alias = "rollupPolicy")]
    #[garde(skip)]
    rollup_policy: Option<String>,
}

impl Tool for ThreadOpen {
    type Args = ThreadOpenArgs;

    fn name(&self) -> &'static str {
        "thread_open"
    }

    fn description(&self) -> &'static str {
        "Open a new bounded Thread anchored under the current Channel (or explicit channel_id / \
         anchor_message_id / parent_thread_id). Optionally set an assignee agent, start an \
         initial turn (start: true with brief), or launch a coding-runner session right away \
         (cwd, machine, worktree, account, effort). Returns thread_id and handle (thread-<id>)."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadOpenArgs) -> Result<ToolOutput, ToolError> {
        let _ = (
            &a.tracked,
            &a.progress,
            &a.total,
            &a.unit,
            &a.ultra,
            &a.files,
        );
        let caller = super::agent_set::calling_agent(ctx).await?;
        let caller_scope = (!caller.id.is_main()).then_some(ctx.room);
        let req = build_create_thread_request(ctx, &a).await?;
        let created = Box::pin(ctx.app.canonical_threads().create(req, caller_scope))
            .await
            .map_err(|e| ToolError::refused(e.to_string()))?;
        let thread_room = RoomId::new(created.summary.id.get());
        let host_channel = created.summary.channel_id.get();
        let title = created.summary.title;

        maybe_configure_thread_delegation(ctx, thread_room, &a).await?;
        let (session_id, runner_error) =
            maybe_start_thread_runner(ctx, &a, thread_room, &title).await?;
        let mut payload = json!({
            "thread_id": thread_room.get(),
            "handle": format!("thread-{}", thread_room.get()),
            "room_id": thread_room.get(),
            "title": title,
            "parent_room": host_channel,
            "session_id": session_id,
            "worker_started": false,
        });
        if let Some(err) = runner_error {
            payload["runner_error"] = Value::String(err);
        }
        ToolOutput::json(&payload)
    }
}

async fn build_create_thread_request(
    ctx: &ToolContext,
    a: &ThreadOpenArgs,
) -> Result<CreateThreadRequest, ToolError> {
    let parent_room = match a.parent_thread_id.as_ref() {
        Some(parent) => Some(resolve_named_thread(ctx, parent).await?),
        None => None,
    };
    let requested_space = a.space_id.and_then(whole);
    let channel_id = if let Some(ch) = a.channel_id.and_then(whole) {
        Some(opensecond_api::ids::RoomId::new(ch))
    } else if let Some(sp) = requested_space {
        let caller_space = ctx
            .app
            .rooms()
            .store()
            .space_of(ctx.room)
            .await
            .map_err(ToolError::failed)?
            .map(opensecond_core::SpaceId::get);
        (caller_space == Some(sp)).then(|| room_to_api(ctx.room))
    } else {
        Some(room_to_api(ctx.room))
    };
    let has_cwd = a.cwd.as_deref().is_some_and(|s| !s.trim().is_empty());
    let initial_message = if !has_cwd
        && a.start == Some(true)
        && a.brief.as_deref().is_some_and(|b| !b.trim().is_empty())
    {
        a.brief.clone()
    } else {
        None
    };
    let assignee_agent = a
        .assignee_agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(CreateThreadRequest {
        title: a.title.clone(),
        channel_id,
        space_id: requested_space,
        parent_thread_id: parent_room.map(room_to_api),
        anchor_message_id: a
            .anchor_message_id
            .and_then(whole)
            .map(MessageId::new)
            .map(message_to_api),
        brief: a.brief.clone(),
        initial_message,
        files: Vec::new(),
        owner: a.owner.map(|o| o.as_str().to_owned()),
        model: a.model.clone(),
        target: None,
        priority: None,
        deadline: a.deadline.as_deref().and_then(|d| {
            let trimmed = d.trim();
            (!trimmed.is_empty()).then(|| opensecond_api::time::Day::new(trimmed))
        }),
        hard: a.hard,
        goal: a
            .goal
            .flatten()
            .and_then(whole)
            .map(opensecond_api::ids::GoalId::new),
        size: a.size.map(|s| s.as_str().to_owned()),
        today: a.today,
        parked_until: None,
        start: a.start,
        agent_id: assignee_agent,
        device: None,
        instance_id: None,
        driver: None,
        effort: a.effort.clone(),
        mode: None,
    })
}

async fn maybe_configure_thread_delegation(
    ctx: &ToolContext,
    thread_room: RoomId,
    a: &ThreadOpenArgs,
) -> Result<(), ToolError> {
    if a.budget_allocated_cents.is_none() && a.rollup_policy.is_none() {
        return Ok(());
    }
    let policy = match a.rollup_policy.as_deref() {
        None => None,
        Some(raw) => Some(
            opensecond_core::delegation::RollupPolicy::parse(raw)
                .ok_or_else(|| ToolError::refused(format!("invalid rollup_policy `{raw}`")))?,
        ),
    };
    ctx.app
        .delegation()
        .store()
        .configure_thread_delegation(
            thread_room,
            a.budget_allocated_cents,
            policy,
            ctx.app.clock().now(),
        )
        .await
        .map_err(ToolError::failed)
}

async fn maybe_start_thread_runner(
    ctx: &ToolContext,
    a: &ThreadOpenArgs,
    thread_room: RoomId,
    title: &str,
) -> Result<(Option<String>, Option<String>), ToolError> {
    let Some(cwd) = a.cwd.as_deref().filter(|s| !s.trim().is_empty()) else {
        return Ok((None, None));
    };
    let prompt = a
        .brief
        .clone()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| title.to_owned());
    let runner_args = ThreadStartArgs {
        task_id: None,
        parent: ctx.session.clone(),
        title: title.to_owned(),
        message: prompt.clone(),
        machine: a.machine.clone(),
        cwd: Some(cwd.to_owned()),
        worktree: a.worktree.clone(),
        account: a.account.clone(),
        effort: a.effort.clone(),
        model: a.model.clone(),
        force: a.force,
    };
    let (machine, checked_cwd) = match pick_thread_machine(ctx, &runner_args).await? {
        Ok(picked) => picked,
        Err(why) => return Ok((None, Some(why))),
    };
    let launch = match resolve_thread_compute(
        ctx,
        &machine,
        thread_room,
        runner_args.model,
        runner_args.account,
        runner_args.effort,
    )
    .await?
    {
        Ok(launch) => launch,
        Err(why) => return Ok((None, Some(why))),
    };
    let runners = ctx.app.runners();
    let meta = Map::new();
    let why: String = title.chars().take(80).collect();
    let res = runners
        .start_work(
            WorkSession {
                machine: machine.clone(),
                cwd: checked_cwd,
                project: None,
                title: title.to_owned(),
                message: prompt,
                account: launch.account,
                model: launch.model,
                effort: launch.effort,
                worktree: worktree_of(a.worktree.clone()),
                meta,
                parent: ctx.session.clone(),
                compute_directive: launch.compute_directive,
            },
            &why,
        )
        .await;
    match res {
        Ok(opened) => {
            if let Err(error) = ctx
                .app
                .threads()
                .set_thread_room(&machine, &opened.id, thread_room)
                .await
            {
                tracing::warn!(%machine, session = %opened.id, %error, "could not link runner session to thread room");
            }
            Ok((Some(opened.id), None))
        }
        Err(error) => Ok((None, Some(error.to_string()))),
    }
}

/// Posts a message, checkpoint, file(s), or steering instruction into a Thread.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadReply;

/// `thread_reply`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadReplyArgs {
    /// Target Thread (id, `thread-<id>`, or legacy `T-<n>`); omit inside a worker/runner to reply to self.
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// Message or checkpoint text.
    #[garde(length(min = 1, max = 100_000))]
    text: String,
    /// `checkpoint` (default: shown in the Thread conversation) or `trace` (activity note).
    #[garde(skip)]
    kind: Option<NoteKindArg>,
    /// Files on this machine or https links produced by this reply.
    #[garde(skip)]
    files: Option<Vec<String>>,
    /// Captions for `files`, in order.
    #[garde(inner(length(max = 300)))]
    captions: Option<Vec<String>>,
    /// Short name for the media result round when attaching new pictures/videos.
    #[garde(length(max = 120))]
    round_label: Option<String>,
    /// Whether to steer an active runner/thread when called from outside the Thread (default true).
    #[garde(skip)]
    steer: Option<bool>,
}

impl Tool for ThreadReply {
    type Args = ThreadReplyArgs;

    fn name(&self) -> &'static str {
        "thread_reply"
    }

    fn description(&self) -> &'static str {
        "Post a message, checkpoint update, files, or steering instruction into a Thread. When \
         called from outside an active Thread, automatically steers its live coding runner or \
         wakes the Thread. Omit `thread` inside a worker or runner session to reply to your own \
         Thread."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadReplyArgs) -> Result<ToolOutput, ToolError> {
        let _ = (&a.captions, &a.round_label);
        let room_id = resolve_thread(ctx, a.thread.as_ref(), true).await?;
        let is_trace = matches!(a.kind, Some(NoteKindArg::Trace));
        let files: Vec<String> = a.files.unwrap_or_default();
        let from_self = ctx.room == room_id
            || ctx.thread == Some(room_id)
            || match ctx.session.as_deref() {
                Some(session) => {
                    ctx.app
                        .threads()
                        .thread_room_of(session, None)
                        .await
                        .map_err(ToolError::failed)?
                        == Some(room_id)
                }
                None => false,
            };
        let should_steer = !from_self && a.steer != Some(false) && !is_trace;
        if should_steer {
            if let Some(output) = try_steer_runner_session(ctx, room_id, &a.text, &files).await? {
                return Ok(output);
            }
            let reply = Box::pin(ctx.app.canonical_threads().send_message(
                &format!("thread-{}", room_id.get()),
                SendThreadMessageRequest {
                    text: a.text,
                    ..SendThreadMessageRequest::default()
                },
                None,
            ))
            .await
            .map_err(|e| ToolError::refused(e.to_string()))?;
            let via = if reply.queued { " (queued)" } else { "" };
            return Ok(ToolOutput::text(format!(
                "Replied in thread-{room_id}{via}."
            )));
        }

        ctx.app
            .talk()
            .post_assistant_message(room_id, a.text, &[], &[])
            .await
            .map_err(ToolError::failed)?;
        Ok(ToolOutput::text(format!("Replied in thread-{room_id}.")))
    }
}

async fn try_steer_runner_session(
    ctx: &ToolContext,
    room_id: RoomId,
    text: &str,
    files: &[String],
) -> Result<Option<ToolOutput>, ToolError> {
    let (state_sessions, my_sessions) = ctx
        .app
        .runners()
        .state_and_my_sessions()
        .await
        .map_err(ToolError::failed)?;
    for session in state_sessions.into_iter().chain(my_sessions) {
        if session.thread_room.map(opensecond_api::ids::RoomId::get) != Some(room_id.get()) {
            continue;
        }
        if matches!(session.status.as_str(), "failed" | "interrupted") {
            continue;
        }
        let Ok(sid) = SessionId::parse(session.id.as_ref()) else {
            continue;
        };
        let chat_files: Vec<opensecond_api::chat::ChatFile> = files
            .iter()
            .map(|path| opensecond_api::chat::ChatFile {
                kind: opensecond_api::chat::FileKind::File,
                name: std::path::Path::new(path)
                    .file_name()
                    .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned()),
                url: String::new(),
                path: Some(path.clone()),
                width: None,
                height: None,
                thumbhash: None,
            })
            .collect();
        ctx.app
            .runners()
            .send_turn(
                session.machine.as_str(),
                &sid,
                text,
                by::ASSISTANT,
                &chat_files,
            )
            .await
            .map_err(|error| ToolError::refused(error.to_string()))?;
        return Ok(Some(ToolOutput::text(format!(
            "Sent to thread-{room_id} (runner session {sid})."
        ))));
    }
    Ok(None)
}

/// Posts an interactive decision/approval card inline inside a Thread and marks it `needs_you`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadAsk;

/// `thread_ask`'s arguments.
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadAskArgs {
    /// Target Thread (id, `thread-<id>`, or legacy `T-<n>`); omit inside a worker/runner.
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// Short bold headline telling the owner what to decide or do.
    #[garde(length(min = 1, max = 300))]
    action: String,
    /// Full question and recommendation.
    #[garde(length(min = 1))]
    question: String,
    /// 2-3 plain strings for yes/no, or structured option cards to compare.
    #[garde(length(min = 1, max = 6))]
    #[schema(value_type = Vec<Object>)]
    options: Vec<Value>,
    /// Why now, one line.
    #[garde(length(max = 400))]
    context: Option<String>,
    /// `approve`, `choose`, or `do`.
    #[garde(skip)]
    kind: Option<String>,
    /// 2-4 concise context bullets.
    #[garde(length(max = 4), inner(length(max = 160)))]
    brief: Option<Vec<String>>,
    /// One line per plain option explaining what happens when chosen.
    #[garde(inner(length(max = 140)))]
    notes: Option<Vec<String>>,
    /// Index of the recommended option.
    #[garde(skip)]
    recommend: Option<usize>,
    /// Backing files or links.
    #[garde(skip)]
    files: Option<Vec<String>>,
    /// Re-checked existing ask (keeps original timestamp).
    #[garde(skip)]
    same: Option<bool>,
    /// Deadline date (`YYYY-MM-DD`) to decide by.
    #[garde(skip)]
    decide_by: Option<String>,
    /// Exact plain-text draft to send as the owner on tap.
    #[garde(skip)]
    draft: Option<String>,
    /// Destination chat id for `draft`.
    #[garde(skip)]
    chat: Option<String>,
    /// Reason why an ask flagged as covered truly requires the owner.
    #[garde(length(max = 300))]
    not_covered: Option<String>,
}

impl Tool for ThreadAsk {
    type Args = ThreadAskArgs;

    fn name(&self) -> &'static str {
        "thread_ask"
    }

    fn description(&self) -> &'static str {
        "Post an interactive decision/approval card inline inside a Thread and mark it as \
         needing the owner's input. Omit `thread` inside a worker or runner session to ask in \
         your own Thread."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadAskArgs) -> Result<ToolOutput, ToolError> {
        let _ = (&a.files, &a.same, &a.decide_by, &a.not_covered);
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let room_id = resolve_thread(ctx, a.thread.as_ref(), true).await?;
        ensure_can_ask_in_thread(ctx, room_id).await?;
        let now = ctx.app.clock().now();
        let card = build_decision_card(ctx, room_id, &a, now)?;
        ctx.app
            .talk()
            .post_assistant_message(
                room_id,
                a.question,
                &[MessageBlock::Decision(Box::new(card))],
                &[],
            )
            .await
            .map_err(ToolError::failed)?;
        let _ = ctx
            .app
            .rooms()
            .store()
            .set_thread_state(
                room_id,
                None,
                Some(opensecond_core::delegation::DelegationState::WaitingApproval),
                now,
            )
            .await
            .map_err(ToolError::failed)?;
        ctx.app.sync().publish_thread(room_id, false).await;
        Ok(ToolOutput::text(format!(
            "Asked in thread-{room_id}: {}",
            a.action
        )))
    }
}

async fn ensure_can_ask_in_thread(ctx: &ToolContext, room_id: RoomId) -> Result<(), ToolError> {
    let caller = super::agent_set::calling_agent(ctx).await?;
    if caller.id.is_main() {
        return Ok(());
    }
    let owns = super::agent_set::own_thread(ctx, &caller, room_id)
        .await
        .is_ok();
    let member = if owns {
        true
    } else {
        ctx.app
            .agent_turns()
            .scopes()
            .store()
            .roster(room_id)
            .await
            .map_err(ToolError::failed)?
            .iter()
            .any(|e| e.agent == caller.id)
    };
    if !member {
        return Err(ToolError::refused(format!(
            "thread-{} isn't one of your threads or rooms.",
            room_id.get()
        )));
    }
    Ok(())
}

fn build_decision_card(
    ctx: &ToolContext,
    room_id: RoomId,
    a: &ThreadAskArgs,
    now: jiff::Timestamp,
) -> Result<DecisionCardBlock, ToolError> {
    let (option_labels, choices) = parse_ask_options(&a.options);
    if option_labels.is_empty() {
        return Err(ToolError::refused(
            "options must contain at least one non-empty label",
        ));
    }
    let kind = match a
        .kind
        .as_deref()
        .map(|k| k.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("approve") => Some(AskKind::Approve),
        Some("choose") => Some(AskKind::Choose),
        Some("do") => Some(AskKind::Do),
        _ => None,
    };
    Ok(DecisionCardBlock {
        ask_id: None,
        task_id: None,
        thread_id: Some(room_to_api(room_id)),
        session_id: ctx.session.clone(),
        action: Some(a.action.clone()),
        question: a.question.clone(),
        options: option_labels,
        choices,
        notes: a.notes.clone(),
        context: a.context.clone(),
        brief: a.brief.clone(),
        recommend: a.recommend.and_then(|i| i32::try_from(i).ok()),
        draft: a.draft.clone(),
        chat: a.chat.clone(),
        kind,
        multi_select: false,
        urgency: None,
        asked: Some(timestamp_to_api(now)),
        checked: None,
        state: Some(DecisionCardState::Open),
        answered_choice: None,
        answered_at: None,
    })
}

fn parse_ask_options(raw: &[Value]) -> (Vec<String>, Option<Vec<opensecond_api::choices::Choice>>) {
    let mut labels = Vec::with_capacity(raw.len());
    let mut choices = Vec::new();
    for item in raw {
        match item {
            Value::String(s) => {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    labels.push(trimmed.to_owned());
                }
            }
            Value::Object(_) => {
                if let Ok(choice) =
                    serde_json::from_value::<opensecond_api::choices::Choice>(item.clone())
                {
                    let label = choice.label.trim().to_owned();
                    if !label.is_empty() {
                        labels.push(label);
                        choices.push(choice);
                    }
                } else if let Some(label) = item
                    .get("label")
                    .or_else(|| item.get("title"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    labels.push(label.to_owned());
                }
            }
            _ => {}
        }
    }
    let choices = (!choices.is_empty()).then_some(choices);
    (labels, choices)
}

/// Updates a Thread's status (including `done` + summary), title, brief, parked date, or stops
/// active execution.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadUpdate;

/// `thread_update`'s arguments.
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadUpdateArgs {
    /// Target Thread (id, `thread-<id>`, or legacy `T-<n>`); omit inside a worker/runner.
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// New status (`active`, `needs_you`, `parked`, `done`, `archived`, or legacy `todo`/`working`/`waiting`/`canceled`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    status: Option<StatusArg>,
    /// Completion summary (when `status` is `done`, posts inline in the Thread).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(length(max = 20_000))]
    summary: Option<String>,
    /// Explicit opt-in for manual close preserved for wire compatibility.
    #[serde(default, alias = "manualClose")]
    #[garde(skip)]
    manual_close: bool,
    /// Stop active execution on this Thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    stop: Option<bool>,
    /// New title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(length(min = 1, max = 500))]
    title: Option<String>,
    /// New brief (alias `body`).
    #[serde(default, alias = "body", skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    brief: Option<String>,
    /// Owner (`assistant` or `owner`) preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    owner: Option<OwnerArg>,
    /// Move to another Space preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    space_id: Option<i64>,
    /// Move to another Channel preserved for wire compatibility.
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    channel_id: Option<Option<i64>>,
    /// Reparent under another Thread preserved for wire compatibility.
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    parent_thread_id: Option<Option<ThreadArg>>,
    /// Deadline date (`YYYY-MM-DD`, null clears) preserved for wire compatibility.
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    deadline: Option<Option<String>>,
    /// Whether deadline is hard preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    hard: Option<bool>,
    /// Size (`S`, `M`, `L`, `XL`, null clears) preserved for wire compatibility.
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    size: Option<Option<SizeArg>>,
    /// Goal id preserved for wire compatibility.
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    goal: Option<Option<i64>>,
    /// Pin/unpin on Today preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    today: Option<bool>,
    /// Snooze until date (`YYYY-MM-DD`, null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    parked_until: Option<Option<String>>,
    /// Needs-you action headline preserved for wire compatibility.
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    action: Option<Option<String>>,
    /// Decide-by date preserved for wire compatibility.
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    decide_by: Option<Option<String>>,
    /// Model override preserved for wire compatibility.
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    model: Option<Option<String>>,
    /// Ultra mode preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    ultra: Option<bool>,
    /// Tracked flag preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    tracked: Option<bool>,
    /// Progress counter preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    progress: Option<i64>,
    /// Progress total preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    total: Option<i64>,
    /// Progress unit label preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    unit: Option<String>,
    /// Batch sub-thread progress items preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    #[schema(value_type = Option<Vec<Object>>)]
    items: Option<Vec<Value>>,
    /// Structured scan/review findings preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    #[schema(value_type = Option<Vec<Object>>)]
    findings: Option<Vec<Value>>,
    /// Detached systemd unit name preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(length(max = 200))]
    detached_unit: Option<String>,
    /// Files or https links preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    files: Option<Vec<String>>,
    /// Sideways session links preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    #[schema(value_type = Option<Vec<Object>>)]
    link_threads: Option<Vec<Value>>,
    /// External ticket references preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    link_tickets: Option<Vec<String>>,
    /// Chat references preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    link_chats: Option<Vec<String>>,
    /// References to unlink preserved for wire compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    unlink: Option<Vec<String>>,
}

impl Tool for ThreadUpdate {
    type Args = ThreadUpdateArgs;

    fn name(&self) -> &'static str {
        "thread_update"
    }

    fn description(&self) -> &'static str {
        "Update a Thread's status (including `done` with `summary`), title, brief, or parked \
         date, or pass `stop: true` to stop its running turn or runner session. Omit `thread` \
         inside a worker or runner session to update your own Thread."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadUpdateArgs) -> Result<ToolOutput, ToolError> {
        let _ = (
            a.manual_close,
            &a.deadline,
            &a.hard,
            &a.size,
            &a.action,
            &a.decide_by,
            &a.tracked,
            &a.progress,
            &a.total,
            &a.unit,
            &a.items,
            &a.findings,
            &a.detached_unit,
            &a.files,
        );
        let room_id = resolve_thread(ctx, a.thread.as_ref(), true).await?;
        check_worker_update_scope(ctx, &a)?;
        let caller = super::agent_set::calling_agent(ctx).await?;
        let caller_scope = (!caller.id.is_main()).then_some(ctx.room);
        let finishing_done = matches!(a.status, Some(StatusArg::Done));
        let parked_until = match a.parked_until {
            None => Patch::Keep,
            Some(None) => Patch::Clear,
            Some(Some(v)) => Patch::Set(v),
        };
        let brief = match a.brief {
            None => Patch::Keep,
            Some(v) => Patch::Set(v),
        };
        let req = UpdateThreadRequest {
            title: a.title,
            status: a.status.map(StatusArg::to_thread_status),
            pinned: None,
            parked_until,
            brief,
            stop: a.stop,
            start: None,
        };
        let _ = Box::pin(ctx.app.canonical_threads().update(
            &format!("thread-{}", room_id.get()),
            req,
            caller_scope,
        ))
        .await
        .map_err(|e| ToolError::refused(e.to_string()))?;

        if finishing_done
            && let Some(summary) = a
                .summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            ctx.app
                .talk()
                .post_assistant_message(room_id, summary.to_owned(), &[], &[])
                .await
                .map_err(ToolError::failed)?;
        }

        if finishing_done {
            Ok(ToolOutput::text(format!("thread-{room_id} finished.")))
        } else if a.stop == Some(true) {
            Ok(ToolOutput::text(format!("Stopped thread-{room_id}.")))
        } else {
            Ok(ToolOutput::text(format!("Updated thread-{room_id}.")))
        }
    }
}

fn check_worker_update_scope(ctx: &ToolContext, a: &ThreadUpdateArgs) -> Result<(), ToolError> {
    if ctx.worker.is_some()
        && (a.owner.is_some()
            || a.space_id.is_some()
            || a.channel_id.is_some()
            || a.parent_thread_id.is_some()
            || a.today.is_some()
            || a.goal.is_some()
            || a.model.is_some()
            || a.ultra.is_some()
            || a.link_threads.is_some()
            || a.link_tickets.is_some()
            || a.link_chats.is_some()
            || a.unlink.is_some())
    {
        return Err(ToolError::refused(
            "Workers may not change ownership, placement, goals, models, or cross-thread links.",
        ));
    }
    Ok(())
}

/// Unified read for one Thread: transcript, live state, card, links, sessions, delegation, and sub-threads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadRead;

/// `thread_read`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadReadArgs {
    /// Target Thread (id, `thread-<id>`, or legacy `T-<n>`); omit inside a worker/runner.
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// Maximum messages to return (1..=100, default 30).
    #[garde(range(min = 1, max = 100))]
    limit: Option<u64>,
    /// Center the transcript around this message id.
    #[garde(skip)]
    around: Option<i64>,
}

impl Tool for ThreadRead {
    type Args = ThreadReadArgs;

    fn name(&self) -> &'static str {
        "thread_read"
    }

    fn description(&self) -> &'static str {
        "Read one Thread in full: unified transcript (with inline decision blocks), live state, \
         node card, links, active sessions, delegation state, and sub-threads. Omit `thread` \
         inside a worker or runner session to read your own Thread."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadReadArgs) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let room_id = resolve_thread(ctx, a.thread.as_ref(), false).await?;
        let detail = Box::pin(
            ctx.app
                .canonical_threads()
                .detail(&format!("thread-{}", room_id.get()), None),
        )
        .await
        .ok();
        let live = ctx.app.live().now(room_id);
        let limit = a.limit.unwrap_or(30);
        let around = a.around.map(MessageId::new);
        let (node, messages) = load_thread_read_messages(ctx, room_id, around, limit).await?;
        let children = ctx
            .app
            .rooms()
            .store()
            .children(room_id)
            .await
            .map_err(ToolError::failed)?;
        let mut sub_threads = Vec::new();
        for child in children {
            let bounded = child.task.is_some()
                || ctx
                    .app
                    .rooms()
                    .store()
                    .is_bounded(child.id)
                    .await
                    .map_err(ToolError::failed)?;
            if bounded {
                sub_threads.push(json!({
                    "threadId": child.id.get(),
                    "handle": format!("thread-{}", child.id.get()),
                    "title": child.name,
                    "archived": child.is_archived(),
                }));
            }
        }
        let sessions: Vec<String> = detail
            .as_ref()
            .and_then(|d| d.summary.execution.as_ref())
            .and_then(|e| e.session_id.as_ref())
            .map_or_default(|s| vec![s.as_str().to_owned()]);
        let delegation_json = load_thread_delegation_json(ctx, room_id).await?;
        let payload = json!({
            "thread_id": room_id.get(),
            "handle": format!("thread-{}", room_id.get()),
            "title": detail.as_ref().map(|d| d.summary.title.clone()).or_else(|| node.as_ref().map(|n| n.target.name.clone())),
            "status": detail.as_ref().map(|d| d.summary.status.as_str()),
            "live": live,
            "card": node.as_ref().and_then(|n| n.card.as_ref().map(|c| c.body.clone())),
            "links": node.as_ref().map_or_default(|n| n.links.clone()),
            "sessions": sessions,
            "subThreads": sub_threads,
            "delegation": delegation_json,
            "messages": messages,
        });
        ToolOutput::json(&payload)
    }
}

async fn load_thread_read_messages(
    ctx: &ToolContext,
    room_id: RoomId,
    around: Option<MessageId>,
    limit: u64,
) -> Result<(Option<crate::services::nodes::NodeReadResult>, Vec<Value>), ToolError> {
    let actor = ctx
        .identity
        .as_ref()
        .map_or(&opensecond_core::agents::AgentId::MAIN, |id| {
            &id.actor_agent_id
        });
    let node = match ctx
        .app
        .nodes()
        .node_read_for_agent(ctx.room, actor, room_id, around, limit)
        .await
    {
        Ok(res) => Some(res),
        Err(crate::services::nodes::NodeError::Refused(msg)) => {
            return Err(ToolError::refused(msg));
        }
        Err(crate::services::nodes::NodeError::NotFound) => None,
        Err(err) => return Err(ToolError::failed(err)),
    };
    let msg_ids: Vec<MessageId> = node
        .as_ref()
        .map_or_default(|n| n.page.messages.iter().map(|m| m.id).collect());
    let mut stored_blocks = ctx
        .app
        .talk()
        .blocks()
        .of_messages(&msg_ids)
        .await
        .map_err(ToolError::failed)?;
    let messages: Vec<Value> = node.as_ref().map_or_default(|n| {
        n.page
            .messages
            .iter()
            .map(|m| {
                let blocks: Vec<Value> = stored_blocks
                    .remove(&m.id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|b| {
                        let payload: Value =
                            serde_json::from_str(&b.payload_json).unwrap_or(Value::Null);
                        json!({ "kind": b.kind, "payload": payload })
                    })
                    .collect();
                json!({
                    "id": m.id.get(),
                    "author": match m.author {
                        Author::User => "owner",
                        Author::Assistant => "assistant",
                        Author::Event => "event",
                    },
                    "text": m.text,
                    "at": timestamp_to_api(m.created_at),
                    "replyTo": m.reply_to.map(MessageId::get),
                    "blocks": blocks,
                })
            })
            .collect()
    });
    Ok((node, messages))
}

async fn load_thread_delegation_json(
    ctx: &ToolContext,
    room_id: RoomId,
) -> Result<Option<Value>, ToolError> {
    let delegation_meta = ctx
        .app
        .delegation()
        .store()
        .get_thread_delegation_meta(room_id)
        .await
        .map_err(ToolError::failed)?;
    let delegation_groups = ctx
        .app
        .delegation()
        .list_groups(&format!("thread-{}", room_id.get()))
        .await
        .map_or_default(|r| r.groups);
    Ok(delegation_meta.map(|m| {
        json!({
            "state": m.delegation_state.map(opensecond_core::delegation::DelegationState::as_str),
            "depth": m.delegation_depth,
            "rootThreadId": m.root_thread_id.map(RoomId::get),
            "parentThreadId": m.parent_thread_id.map(RoomId::get),
            "assigneeAgentId": m.assignee_agent_id.as_ref().map(opensecond_core::agents::AgentId::as_str),
            "delegatedByAgentId": m.delegated_by_agent_id.as_ref().map(opensecond_core::agents::AgentId::as_str),
            "fanoutGroupId": m.fanout_group_id,
            "rollupPolicy": m.rollup_policy.as_str(),
            "fenceToken": m.fence_token,
            "budgetAllocatedCents": m.budget_allocated_cents,
            "budgetSpentCents": m.budget_spent_cents,
            "groups": delegation_groups,
        })
    }))
}

/// Lists bounded Threads filtered by Space/Channel/status/owner/delegation, plus optional runner
/// capacity.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadList;

/// `thread_list`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadListArgs {
    /// Only Threads in this Space.
    #[garde(skip)]
    space_id: Option<i64>,
    /// Only Threads under this Channel.
    #[garde(skip)]
    channel_id: Option<i64>,
    /// Filter by statuses (`needs_you`, `working`, `not_started`, `active`, `parked`, `done`, `archived`).
    #[garde(skip)]
    status: Option<Vec<StateArg>>,
    /// Filter by owner (`owner` or `assistant`).
    #[garde(skip)]
    owner: Option<OwnerArg>,
    /// Include runner machine and account capacity summary.
    #[garde(skip)]
    include_capacity: Option<bool>,
    /// Return structured JSON instead of compact outline text.
    #[garde(skip)]
    full: Option<bool>,
    /// Filter by assigned Agent id.
    #[serde(default, alias = "assigneeAgentId")]
    #[garde(skip)]
    assignee_agent_id: Option<String>,
    /// Filter by 8-state delegation lifecycle state.
    #[serde(default, alias = "delegationState")]
    #[garde(skip)]
    delegation_state: Option<String>,
}

impl Tool for ThreadList {
    type Args = ThreadListArgs;

    fn name(&self) -> &'static str {
        "thread_list"
    }

    fn description(&self) -> &'static str {
        "List Threads (every line shows thread-<id>, state, and title), filtered by space_id, \
         channel_id, status (needs_you, active, working, not_started, parked, done, archived), \
         owner, assignee_agent_id, or delegation_state. Set include_capacity: true to also \
         receive runner machine and account capacity."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadListArgs) -> Result<ToolOutput, ToolError> {
        let status_csv = a.status.as_ref().map(|states| {
            let mut dedup: Vec<&str> = Vec::with_capacity(states.len());
            for state in states {
                let word = state.canonical_status();
                if !dedup.contains(&word) {
                    dedup.push(word);
                }
            }
            dedup.join(",")
        });
        let query = ThreadListQuery {
            space_id: a.space_id.and_then(whole),
            channel_id: a.channel_id.and_then(whole),
            status: status_csv.filter(|s| !s.is_empty()),
            activity: None,
            q: None,
            include_archived: None,
            limit: None,
        };
        let listed = ctx
            .app
            .canonical_threads()
            .list(&query, None)
            .await
            .map_err(|e| ToolError::refused(e.to_string()))?;

        let filtered = filter_thread_list(ctx, listed.threads, &a).await;
        let include_capacity = a.include_capacity == Some(true);
        let has_delegation_filter = a.assignee_agent_id.is_some() || a.delegation_state.is_some();
        if a.full == Some(true) || include_capacity || has_delegation_filter {
            return format_thread_list_json(ctx, filtered, include_capacity).await;
        }
        if filtered.is_empty() {
            return Ok(ToolOutput::text("No threads."));
        }
        let lines: Vec<String> = filtered
            .into_iter()
            .map(|(summary, _)| {
                format!(
                    "{} [{}] {}",
                    summary.handle,
                    summary.status.as_str(),
                    summary.title
                )
            })
            .collect();
        Ok(ToolOutput::text(lines.join("\n")))
    }
}

async fn filter_thread_list(
    ctx: &ToolContext,
    rows: Vec<opensecond_api::canonical_threads::ThreadSummary>,
    a: &ThreadListArgs,
) -> Vec<(
    opensecond_api::canonical_threads::ThreadSummary,
    Option<opensecond_db::ThreadDelegationMeta>,
)> {
    let mut filtered = Vec::with_capacity(rows.len());
    for summary in rows {
        if let Some(owner) = a.owner {
            let is_human = summary.assignee_kind == Some(ThreadAssigneeKind::Human);
            match owner {
                OwnerArg::Owner if !is_human => continue,
                OwnerArg::Assistant if is_human => continue,
                _ => {}
            }
        }
        let room_id = RoomId::new(summary.id.get());
        let delegation = ctx
            .app
            .delegation()
            .store()
            .get_thread_delegation_meta(room_id)
            .await
            .ok()
            .flatten();
        if let Some(ref wanted_agent) = a.assignee_agent_id {
            let matched = delegation
                .as_ref()
                .and_then(|d| d.assignee_agent_id.as_ref())
                .map(opensecond_core::agents::AgentId::as_str)
                == Some(wanted_agent.as_str())
                || summary
                    .assignee_agent_id
                    .as_ref()
                    .map(opensecond_api::ids::ConfiguredAgentId::as_str)
                    == Some(wanted_agent.as_str());
            if !matched {
                continue;
            }
        }
        if let Some(ref wanted_state) = a.delegation_state
            && delegation
                .as_ref()
                .and_then(|d| d.delegation_state)
                .map(opensecond_core::delegation::DelegationState::as_str)
                != Some(wanted_state.as_str())
        {
            continue;
        }
        filtered.push((summary, delegation));
    }
    filtered
}

async fn format_thread_list_json(
    ctx: &ToolContext,
    filtered: Vec<(
        opensecond_api::canonical_threads::ThreadSummary,
        Option<opensecond_db::ThreadDelegationMeta>,
    )>,
    include_capacity: bool,
) -> Result<ToolOutput, ToolError> {
    let mut threads = Vec::with_capacity(filtered.len());
    for (summary, delegation) in filtered {
        let mut item = serde_json::to_value(&summary).map_err(ToolError::failed)?;
        if let (Value::Object(map), Some(d)) = (&mut item, delegation) {
            map.insert(
                "assigneeAgentId".to_owned(),
                d.assignee_agent_id
                    .as_ref()
                    .map_or(Value::Null, |id| Value::String(id.as_str().to_owned())),
            );
            map.insert(
                "delegationState".to_owned(),
                d.delegation_state
                    .map_or(Value::Null, |s| Value::String(s.as_str().to_owned())),
            );
            map.insert(
                "delegationDepth".to_owned(),
                Value::from(d.delegation_depth),
            );
            map.insert("fenceToken".to_owned(), Value::from(d.fence_token));
        }
        threads.push(item);
    }
    let mut body = json!({ "threads": threads });
    if include_capacity {
        let accounts = ctx.app.accounts().all().await.map_err(ToolError::failed)?;
        let machines = ctx
            .app
            .machines()
            .summaries(None)
            .await
            .map_err(ToolError::failed)?;
        body["runnerAccounts"] = serde_json::to_value(accounts).map_err(ToolError::failed)?;
        body["machines"] = serde_json::to_value(machines).map_err(ToolError::failed)?;
    }
    ToolOutput::json(&body)
}

/// Arguments for `thread_assign`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadAssignArgs {
    /// Target Thread (`<id>`, `thread-<id>`, or `T-<n>`).
    #[garde(skip)]
    thread: ThreadArg,
    /// Target assignee kind (`human` or `agent`).
    #[garde(skip)]
    assignee_kind: String,
    /// Target Agent id (required when `assignee_kind` is `agent`).
    #[serde(default)]
    #[garde(skip)]
    assignee_agent_id: Option<String>,
    /// Invite as an isolated `thread_guest` when crossing Space boundaries.
    #[serde(default)]
    #[garde(skip)]
    guest: bool,
    /// Optional concise handoff note.
    #[serde(default)]
    #[garde(length(max = 4_000))]
    handoff_note: Option<String>,
}

/// Reassigns a bounded Thread's DRI (`human` or `agent`), bumping `fence_token` atomically.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadAssign;

impl Tool for ThreadAssign {
    type Args = ThreadAssignArgs;

    fn name(&self) -> &'static str {
        "thread_assign"
    }

    fn description(&self) -> &'static str {
        "Reassign a bounded Thread to `human` or an `agent` id, bumping its lease fence token, \
         withdrawing open approvals on the old fence, and revoking superseded execution tokens."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadAssignArgs) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let room_id = resolve_thread(ctx, Some(&a.thread), false).await?;
        let assignee_kind = match a.assignee_kind.trim().to_ascii_lowercase().as_str() {
            "human" => ThreadAssigneeKind::Human,
            "agent" => ThreadAssigneeKind::Agent,
            other => {
                return Err(ToolError::refused(format!(
                    "assignee_kind must be `human` or `agent`, got `{other}`"
                )));
            }
        };
        let req = AssignThreadRequest {
            assignee_kind,
            assignee_agent_id: a
                .assignee_agent_id
                .map(opensecond_api::ids::ConfiguredAgentId::new),
            guest: a.guest,
            handoff_note: a.handoff_note,
            transfer_worktree: false,
        };
        let reply = Box::pin(ctx.app.canonical_threads().assign(
            &format!("thread-{}", room_id.get()),
            req,
            Some(ctx.room),
        ))
        .await
        .map_err(|e| ToolError::refused(e.to_string()))?;
        ToolOutput::json(&reply)
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    use crate::plugins::tool_registry::CoreToolScope::{AgentBase, AgentTask, Runner};
    reg.register_room_eager(ThreadOpen, &[]);
    reg.register_room_eager(ThreadReply, &[Runner, AgentTask]);
    reg.register_room_eager(ThreadAsk, &[Runner, AgentBase, AgentTask]);
    reg.register_room_eager(ThreadUpdate, &[Runner, AgentTask]);
    reg.register_room_eager(ThreadRead, &[Runner, AgentTask]);
    reg.register_room_eager(ThreadList, &[]);
    reg.register_room_eager(ThreadAssign, &[AgentBase]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_arg_parses_handles_numbers_and_legacy_keys() {
        assert_eq!(ThreadArg::Number(42).parse_kind(), Some(("number", 42)));
        assert_eq!(
            ThreadArg::Key("thread-84".to_owned()).parse_kind(),
            Some(("thread", 84))
        );
        assert_eq!(
            ThreadArg::Key("THREAD-7".to_owned()).parse_kind(),
            Some(("thread", 7))
        );
        assert_eq!(
            ThreadArg::Key("T-12".to_owned()).parse_kind(),
            Some(("task", 12))
        );
        assert_eq!(
            ThreadArg::Key(" 99 ".to_owned()).parse_kind(),
            Some(("number", 99))
        );
        assert_eq!(ThreadArg::Key("invalid".to_owned()).parse_kind(), None);
        assert_eq!(ThreadArg::Number(0).parse_kind(), None);
    }
}
