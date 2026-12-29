//! Thread-native MCP primitives over the existing `rooms` + `issues` storage (Phase 1 of
//! Tasks-to-Threads unification, zero schema breakage):
//!
//! - `thread_open`: atomic Thread creation under `ctx.room` (or explicit Channel / parent Thread /
//!   anchor message), with optional Work facet fields and immediate worker or runner launch.
//! - `thread_reply`: posts a message, checkpoint, file(s), or steering instruction into a Thread;
//!   auto-routes to active runner session or worker when called as orchestrator, or replies to
//!   self when omitted inside a worker/runner.
//! - `thread_ask`: posts an interactive `DecisionCardBlock` inline in the Thread AND surfaces it
//!   in Needs You, preserving the `ask_guard` / `go_ahead` gate and one-tap `draft` / `chat`.
//! - `thread_update`: updates status (including `done` + summary), title, brief, deadline, goal,
//!   today, progress, findings, detached unit, or stops active execution.
//! - `thread_read`: unified transcript, live state, plan, card, artifacts, and sub-threads for one
//!   `thread_id`.
//! - `thread_list`: lists Threads as trees filtered by Space/Channel/status/owner, plus optional
//!   runner capacity summary.
//! - `thread_propose`: renders a "Proposed thread" card under the assistant reply.

#![expect(
    clippy::option_option,
    reason = "partial updates distinguish omitted (unchanged) from explicit null (clear)"
)]

use opensecond_api::task_thread::BranchTaskRequest;
use opensecond_core::message::Author;
use opensecond_core::task::{GoalId, Owner, Size, TaskChange, TaskId, Who};
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{LineKind, NewTask};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::proposals::{ProposeTaskArgs, propose};
use super::runner_tasks::{WorkerAskArgs, ask as worker_ask, may_write};
use super::runners::{
    ThreadStartArgs, brief_for, link_now, pick_thread_machine, resolve_thread_compute, worktree_of,
};
use super::tasks::{
    NoteKindArg, OwnerArg, SizeArg, StateArg, StatusArg, days, patch, valid_runner, whole,
};
use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::runner_api::by;
use crate::services::runners::{SessionId, WorkSession};
use crate::services::tasks::TaskError;

/// Identifies a Thread by its room id, `thread-<room_id>` handle, or legacy `T-<task_id>` key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(untagged)]
pub(crate) enum ThreadArg {
    /// Numeric Thread room id (falls back to legacy task id if no Thread room has that id).
    Number(i64),
    /// Handle (`thread-42`), plain number (`"42"`), or legacy task key (`T-12`).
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

/// Resolves `arg` (or the caller's own Thread when omitted) to `(thread_room_id, task_id)`,
/// enforcing worker and runner write isolation.
pub(super) async fn resolve_thread(
    ctx: &ToolContext,
    arg: Option<&ThreadArg>,
    writes: bool,
) -> Result<(RoomId, TaskId), ToolError> {
    let resolved = match arg {
        Some(named) => resolve_named_thread(ctx, named).await?,
        None => resolve_default_thread(ctx).await?,
    };
    let (room_id, task_id) = resolved;
    if writes {
        check_write_scope(ctx, task_id).await?;
    }
    Ok((room_id, task_id))
}

async fn resolve_named_thread(
    ctx: &ToolContext,
    arg: &ThreadArg,
) -> Result<(RoomId, TaskId), ToolError> {
    let rooms = ctx.app.rooms().store();
    let tasks = ctx.app.tasks();
    match arg {
        ThreadArg::Number(n) if *n > 0 => {
            if let Some(room) = rooms
                .get(RoomId::new(*n))
                .await
                .map_err(ToolError::failed)?
                && let Some(task_id) = room.task
            {
                return Ok((room.id, task_id));
            }
            let tid = TaskId::new(*n);
            if tasks.issue(tid).await?.is_some() {
                let rid = tasks.scope_of(tid).await?;
                return Ok((rid, tid));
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
                let Some(task_id) = room.task else {
                    return Err(ToolError::refused(format!(
                        "Room {n} is a Channel, not a Thread."
                    )));
                };
                return Ok((rid, task_id));
            }
            let prefix = opensecond_core::task::wire::KEY_PREFIX.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix(&prefix) {
                let n = rest
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| ToolError::refused(format!("Invalid key: {trimmed}")))?;
                let tid = TaskId::new(n);
                if tasks.issue(tid).await?.is_none() {
                    return Err(ToolError::refused(format!("No thread for {trimmed}.")));
                }
                let rid = tasks.scope_of(tid).await?;
                return Ok((rid, tid));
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

async fn resolve_default_thread(ctx: &ToolContext) -> Result<(RoomId, TaskId), ToolError> {
    let tasks = ctx.app.tasks();
    let rooms = ctx.app.rooms().store();
    if let Some(task_id) = ctx.worker {
        let room_id = tasks.scope_of(task_id).await?;
        return Ok((room_id, task_id));
    }
    if let Some(room_id) = ctx.thread
        && let Some(room) = rooms.get(room_id).await.map_err(ToolError::failed)?
        && let Some(task_id) = room.task
    {
        return Ok((room_id, task_id));
    }
    if let Some(session) = ctx.session.as_deref() {
        let linked = tasks
            .session_tasks(session)
            .await
            .map_err(ToolError::failed)?;
        match linked.as_slice() {
            [only] => {
                let rid = tasks.scope_of(*only).await?;
                return Ok((rid, *only));
            }
            many if many.len() > 1 => {
                return Err(ToolError::refused(
                    "Say which thread (thread): this session is linked to multiple threads.",
                ));
            }
            _ => {}
        }
    }
    if let Some(room) = rooms.get(ctx.room).await.map_err(ToolError::failed)?
        && let Some(task_id) = room.task
    {
        return Ok((ctx.room, task_id));
    }
    Err(ToolError::refused(
        "Say which thread (thread: its id or thread-<id>).",
    ))
}

async fn check_write_scope(ctx: &ToolContext, target: TaskId) -> Result<(), ToolError> {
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
    if let Some(own) = ctx.worker {
        if !may_write(ctx, own, target).await? {
            return Err(ToolError::refused(
                "You may only update your own thread (or one your brief names).",
            ));
        }
        return Ok(());
    }
    if let Some(session) = ctx.session.as_deref() {
        let linked = ctx
            .app
            .tasks()
            .session_tasks(session)
            .await
            .map_err(ToolError::failed)?;
        if !linked.is_empty() && !linked.contains(&target) {
            return Err(ToolError::refused(
                "You may only update a thread linked to your session.",
            ));
        }
    }
    Ok(())
}

fn who_of(ctx: &ToolContext) -> Who {
    if ctx.worker.is_some() {
        Who::Worker
    } else {
        Who::Assistant
    }
}

async fn delegate_room_tool(
    name: &str,
    ctx: &ToolContext,
    args: Value,
) -> Result<ToolOutput, ToolError> {
    let Some(tool) = ctx.app.plugins().tools().core_room_tool(name) else {
        return Err(ToolError::refused(format!("no tool {name}")));
    };
    tool.call(ctx, args).await
}

/// Atomically opens a Thread under `ctx.room` (or explicit Channel / anchor message) with
/// optional Work facet and optional immediate worker or coding-runner session.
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
    /// Tracked work managed outside a worker.
    #[garde(skip)]
    tracked: Option<bool>,
    /// Optional count progress.
    #[garde(skip)]
    progress: Option<i64>,
    /// Optional count total.
    #[garde(skip)]
    total: Option<i64>,
    /// Optional count unit label.
    #[garde(skip)]
    unit: Option<String>,
    /// Optional model override.
    #[garde(skip)]
    model: Option<String>,
    /// Ultra mode for multi-agent lead runs.
    #[garde(skip)]
    ultra: Option<bool>,
    /// Files or https links to attach on creation.
    #[garde(skip)]
    files: Option<Vec<String>>,
    /// Start an assistant worker immediately when `brief` is set (default false when `cwd` is absent).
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
        "Open a new Thread anchored under the current Channel (or explicit channel_id / \
         anchor_message_id / parent_thread_id). Optionally attach Work details (brief, deadline, \
         goal, size, today, progress/total/unit), start a background worker (start: true), or \
         launch a coding-runner session right away (cwd, machine, worktree, account, effort). \
         Returns thread_id and handle (thread-<id>)."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadOpenArgs) -> Result<ToolOutput, ToolError> {
        let tasks = ctx.app.tasks();
        let owner = Owner::from(a.owner.unwrap_or(OwnerArg::Assistant));
        let parent_task = match a.parent_thread_id.as_ref() {
            Some(parent) => Some(resolve_named_thread(ctx, parent).await?.1),
            None => None,
        };
        let (thread_room, task_id, parent_room, title) =
            if let Some(anchor_id) = a.anchor_message_id.and_then(whole) {
                branch_anchor_thread(ctx, &a, anchor_id, owner, parent_task).await?
            } else {
                create_new_thread_row(ctx, &a, owner, parent_task).await?
            };

        if let Some(agent_raw) = a
            .assignee_agent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = Box::pin(ctx.app.canonical_threads().assign(
                &format!("thread-{}", thread_room.get()),
                opensecond_api::canonical_threads::AssignThreadRequest {
                    assignee_kind: opensecond_api::canonical_threads::ThreadAssigneeKind::Agent,
                    assignee_agent_id: Some(opensecond_api::ids::ConfiguredAgentId::new(agent_raw)),
                    guest: false,
                    handoff_note: None,
                    transfer_worktree: false,
                },
                Some(ctx.room),
            ))
            .await
            .map_err(|e| ToolError::refused(e.to_string()))?;
        }
        maybe_configure_thread_delegation(ctx, thread_room, &a).await?;
        if let Some(files) = a.files.as_deref()
            && !files.is_empty()
        {
            let _ = tasks.attach(task_id, files).await?;
        }
        let (session_id, runner_error) =
            maybe_start_thread_runner(ctx, &a, task_id, &title).await?;
        let mut worker_started = false;
        let mut worker_note: Option<String> = None;
        if session_id.is_none()
            && a.start == Some(true)
            && owner == Owner::Assistant
            && a.tracked != Some(true)
            && a.brief.as_deref().is_some_and(|b| !b.trim().is_empty())
        {
            match tasks.start_worker(task_id).await {
                Ok(()) => worker_started = true,
                Err(TaskError::Refused(why)) => worker_note = Some(why),
                Err(other) => return Err(other.into()),
            }
        }
        let mut payload = json!({
            "thread_id": thread_room.get(),
            "handle": format!("thread-{}", thread_room.get()),
            "room_id": thread_room.get(),
            "task_id": task_id.get(),
            "title": title,
            "parent_room": parent_room.get(),
            "session_id": session_id,
            "worker_started": worker_started,
        });
        if let Some(err) = runner_error {
            payload["runner_error"] = Value::String(err);
        }
        if let Some(note) = worker_note {
            payload["worker_note"] = Value::String(note);
        }
        ToolOutput::json(&payload)
    }
}

async fn branch_anchor_thread(
    ctx: &ToolContext,
    a: &ThreadOpenArgs,
    anchor_id: i64,
    owner: Owner,
    parent_task: Option<TaskId>,
) -> Result<(RoomId, TaskId, RoomId, String), ToolError> {
    let tasks = ctx.app.tasks();
    let branched = ctx
        .app
        .task_threads()
        .branch_message(
            MessageId::new(anchor_id),
            BranchTaskRequest {
                title: Some(a.title.clone()),
                brief: a.brief.clone(),
                model: a.model.clone(),
                target: None,
                start: false,
            },
        )
        .await
        .map_err(|error| ToolError::refused(error.to_string()))?;
    let tid = TaskId::new(branched.task.get());
    let rid = RoomId::new(branched.room.get());
    let mut patch_change = TaskChange::default();
    if a.owner.is_some() {
        patch_change.owner = Some(owner);
    }
    if let Some(due) = days(a.deadline.as_deref())? {
        patch_change.due = Some(Some(due));
    }
    if let Some(hard) = a.hard {
        patch_change.hard = Some(hard);
    }
    if let Some(size) = a.size {
        patch_change.size = Some(Some(Size::from(size)));
    }
    if let Some(goal) = a.goal {
        patch_change.goal = Some(goal.and_then(whole).map(GoalId::new));
    }
    if let Some(today) = a.today {
        patch_change.today = Some(today);
    }
    if let Some(tracked) = a.tracked {
        patch_change.tracked = Some(tracked);
    }
    if a.progress.is_some() {
        patch_change.progress = a.progress;
    }
    if a.total.is_some() {
        patch_change.total = a.total;
    }
    if let Some(unit) = a.unit.clone() {
        patch_change.unit = Some(unit);
    }
    if let Some(parent) = parent_task {
        patch_change.parent = Some(Some(parent));
    }
    if let Some(ultra) = a.ultra {
        patch_change.ultra = Some(ultra);
    }
    if !patch_change.is_empty() {
        tasks
            .update(tid, patch_change, Who::Assistant, None)
            .await?;
    }
    Ok((
        rid,
        tid,
        RoomId::new(branched.parent.get()),
        a.title.clone(),
    ))
}

async fn create_new_thread_row(
    ctx: &ToolContext,
    a: &ThreadOpenArgs,
    owner: Owner,
    parent_task: Option<TaskId>,
) -> Result<(RoomId, TaskId, RoomId, String), ToolError> {
    let tasks = ctx.app.tasks();
    let place = tasks
        .place(a.space_id.and_then(whole), a.channel_id.and_then(whole))
        .await?;
    let caller_space = tasks.space_of_room(ctx.room).await?;
    let space = match place.space {
        Some(space) => Some(space),
        None if place.channel.is_none() && parent_task.is_none() => caller_space,
        None => None,
    };
    let target_room = if let Some(ch) = place.channel {
        Some(ch)
    } else if place.space.is_none() || place.space == caller_space {
        Some(ctx.room)
    } else {
        None
    };
    let made = tasks
        .create(
            NewTask {
                title: a.title.clone(),
                body: a.brief.clone(),
                owner: Some(owner),
                goal: a.goal.flatten().and_then(whole).map(GoalId::new),
                due: days(a.deadline.as_deref())?,
                today: a.today.unwrap_or(false),
                hard: a.hard.unwrap_or(false),
                size: a.size.map(Size::from),
                parent: parent_task,
                space,
                room: target_room,
                progress: a.progress,
                total: a.total,
                unit: a.unit.clone(),
                tracked: a.tracked.unwrap_or(false),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await?;
    if a.model.is_some() || a.ultra == Some(true) {
        tasks
            .update(
                made.id,
                TaskChange {
                    model: a.model.clone().map(|m| Some(m).filter(|s| !s.is_empty())),
                    ultra: a.ultra.filter(|u| *u),
                    ..TaskChange::default()
                },
                Who::Assistant,
                None,
            )
            .await?;
    }
    let rid = tasks.scope_of(made.id).await?;
    let parent = target_room.unwrap_or(RoomId::MAIN);
    Ok((rid, made.id, parent, made.title))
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
    task_id: TaskId,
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
        task_id: Some(task_id.get()),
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
        task_id,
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
    let mut meta = Map::new();
    meta.insert(
        opensecond_api::wire::session_meta::TASK.to_owned(),
        json!(task_id.get()),
    );
    let why: String = title.chars().take(80).collect();
    let ask_preview = opensecond_core::runner::asked(&prompt);
    let starting = runners.starting_for(task_id);
    let full_brief = brief_for(ctx, task_id, prompt).await;
    let res = runners
        .start_work(
            WorkSession {
                machine: machine.clone(),
                cwd: checked_cwd,
                project: None,
                title: title.to_owned(),
                message: full_brief,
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
    drop(starting);
    match res {
        Ok(opened) => {
            link_now(ctx, task_id, &opened.id, &machine, &ask_preview).await?;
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
    /// `checkpoint` (default: shown in the Thread conversation) or `trace` (activity log only).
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
    /// Whether to steer an active runner/worker when called from outside the Thread (default true).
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
         worker. Omit `thread` inside a worker or runner session to reply to your own Thread."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadReplyArgs) -> Result<ToolOutput, ToolError> {
        let (room_id, task_id) = resolve_thread(ctx, a.thread.as_ref(), true).await?;
        let tasks = ctx.app.tasks();
        let kind = match a.kind {
            Some(NoteKindArg::Trace) => LineKind::Trace,
            Some(NoteKindArg::Checkpoint) | None => LineKind::Checkpoint,
        };
        let captions = a.captions.unwrap_or_default();
        let files: Vec<(String, Option<String>)> = a
            .files
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, file)| (file, captions.get(i).cloned()))
            .collect();
        let from_self = ctx.worker == Some(task_id)
            || match ctx.session.as_deref() {
                Some(session) => tasks
                    .session_tasks(session)
                    .await
                    .map_err(ToolError::failed)?
                    .contains(&task_id),
                None => false,
            };
        let should_steer = !from_self && a.steer != Some(false) && kind == LineKind::Checkpoint;
        if should_steer {
            if let Some(output) = try_steer_runner_session(
                ctx,
                task_id,
                room_id,
                &a.text,
                &files,
                a.round_label.as_deref(),
            )
            .await?
            {
                return Ok(output);
            }
            let off = tasks
                .publish(
                    task_id,
                    who_of(ctx),
                    &a.text,
                    LineKind::Checkpoint,
                    &files,
                    a.round_label.as_deref(),
                )
                .await?;
            let woke = tasks.wake_worker(task_id, &a.text).await?;
            let via = if woke { " (worker woken)" } else { "" };
            return Ok(ToolOutput::text(format!(
                "Replied in thread-{room_id}{via}.{off}"
            )));
        }

        let off = tasks
            .publish(
                task_id,
                who_of(ctx),
                &a.text,
                kind,
                &files,
                a.round_label.as_deref(),
            )
            .await?;
        Ok(ToolOutput::text(format!(
            "Replied in thread-{room_id}.{off}"
        )))
    }
}

async fn try_steer_runner_session(
    ctx: &ToolContext,
    task_id: TaskId,
    room_id: RoomId,
    text: &str,
    files: &[(String, Option<String>)],
    round_label: Option<&str>,
) -> Result<Option<ToolOutput>, ToolError> {
    let tasks = ctx.app.tasks();
    let linked = tasks
        .linked_sessions(task_id)
        .await
        .map_err(ToolError::failed)?;
    for raw in linked.into_iter().rev() {
        if let Ok(sid) = SessionId::parse(&raw)
            && let Some(thread) = ctx
                .app
                .runners()
                .session(sid.as_str())
                .await
                .map_err(ToolError::failed)?
            && !matches!(
                thread.status,
                opensecond_core::thread::ThreadStatus::Failed
                    | opensecond_core::thread::ThreadStatus::Interrupted
            )
        {
            let chat_files: Vec<opensecond_api::chat::ChatFile> = files
                .iter()
                .map(|(path, _)| opensecond_api::chat::ChatFile {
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
                .send_turn(&thread.machine, &sid, text, by::ASSISTANT, &chat_files)
                .await
                .map_err(|error| ToolError::refused(error.to_string()))?;
            let off = tasks
                .publish(
                    task_id,
                    who_of(ctx),
                    text,
                    LineKind::Trace,
                    files,
                    round_label,
                )
                .await?;
            return Ok(Some(ToolOutput::text(format!(
                "Sent to thread-{room_id} (runner session {sid}).{off}"
            ))));
        }
    }
    Ok(None)
}

/// Posts an interactive decision/approval card inline inside a Thread AND in Needs You.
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
        "Post an interactive decision/approval card inline inside a Thread AND surface it under \
         Needs you. Preserves the go-ahead gate and one-tap draft/chat sending. Omit `thread` \
         inside a worker or runner session to ask in your own Thread."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadAskArgs) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let (room_id, task_id) = resolve_thread(ctx, a.thread.as_ref(), true).await?;
        let caller = super::agent_set::calling_agent(ctx).await?;
        if !caller.id.is_main() {
            let owns = super::agent_set::own_task(ctx, &caller, task_id)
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
                    "{} isn't one of your tasks or rooms.",
                    task_id.key()
                )));
            }
            let mut value = serde_json::to_value(&a).map_err(ToolError::failed)?;
            if let Value::Object(map) = &mut value {
                map.remove("thread");
            }
            let worker_args: WorkerAskArgs =
                serde_json::from_value(value).map_err(ToolError::failed)?;
            return worker_ask(ctx, task_id, Who::Assistant, &worker_args).await;
        }
        if ctx.worker.is_some() || ctx.runner || a.not_covered.is_some() {
            let mut value = serde_json::to_value(&a).map_err(ToolError::failed)?;
            if let Value::Object(map) = &mut value {
                map.remove("thread");
            }
            let worker_args: WorkerAskArgs =
                serde_json::from_value(value).map_err(ToolError::failed)?;
            return worker_ask(ctx, task_id, who_of(ctx), &worker_args).await;
        }
        let mut value = serde_json::to_value(&a).map_err(ToolError::failed)?;
        if let Value::Object(map) = &mut value {
            map.remove("thread");
            map.remove("not_covered");
            map.retain(|_, v| !v.is_null());
            map.insert("id".to_owned(), Value::from(task_id.get()));
        }
        delegate_room_tool("task_ask", ctx, value).await
    }
}

/// Updates a Thread's status (including `done` + summary), Work facet, progress, findings, or
/// detached unit, or stops active execution.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadUpdate;

/// `thread_update`'s arguments.
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadUpdateArgs {
    /// Target Thread (id, `thread-<id>`, or legacy `T-<n>`); omit inside a worker/runner.
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// New status (`todo`, `working`, `waiting`, `done`, `canceled`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    status: Option<StatusArg>,
    /// Completion summary (when `status` is `done`, posts inline and rolls up to parent Channel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(length(max = 20_000))]
    summary: Option<String>,
    /// Explicit opt-in for 0-check manual close by the assigned lead agent.
    #[serde(default, alias = "manualClose")]
    #[garde(skip)]
    manual_close: bool,
    /// Stop the active worker or linked coding-runner session on this Thread.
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
    /// Owner (`assistant` or `owner`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    owner: Option<OwnerArg>,
    /// Move to another Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    space_id: Option<i64>,
    /// Move to another Channel (null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    channel_id: Option<Option<i64>>,
    /// Reparent under another Thread (null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    parent_thread_id: Option<Option<ThreadArg>>,
    /// Deadline date (`YYYY-MM-DD`, null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    deadline: Option<Option<String>>,
    /// Whether deadline is hard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    hard: Option<bool>,
    /// Size (`S`, `M`, `L`, `XL`, null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    size: Option<Option<SizeArg>>,
    /// Goal id (null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    goal: Option<Option<i64>>,
    /// Pin/unpin on Today.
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
    /// Needs-you action headline (null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    action: Option<Option<String>>,
    /// Decide-by date (null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    decide_by: Option<Option<String>>,
    /// Model override (null clears).
    #[serde(
        default,
        deserialize_with = "patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[garde(skip)]
    model: Option<Option<String>>,
    /// Ultra mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    ultra: Option<bool>,
    /// Tracked flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    tracked: Option<bool>,
    /// Progress counter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    progress: Option<i64>,
    /// Progress total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    total: Option<i64>,
    /// Progress unit label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    unit: Option<String>,
    /// Batch sub-thread progress items (same format as legacy `task_progress`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    #[schema(value_type = Option<Vec<Object>>)]
    items: Option<Vec<Value>>,
    /// Structured scan/review findings (same format as legacy `task_findings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    #[schema(value_type = Option<Vec<Object>>)]
    findings: Option<Vec<Value>>,
    /// Detached systemd unit name running after this turn (empty clears).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(length(max = 200))]
    detached_unit: Option<String>,
    /// Files or https links to attach.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    files: Option<Vec<String>>,
    /// Sideways session links to add.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    #[schema(value_type = Option<Vec<Object>>)]
    link_threads: Option<Vec<Value>>,
    /// External ticket references to add.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    link_tickets: Option<Vec<String>>,
    /// Chat references to add.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    link_chats: Option<Vec<String>>,
    /// References to unlink.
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
        "Update a Thread's status (including `done` with `summary`, which posts inline and rolls \
         up to the parent Channel), title, brief, deadline, goal, today, progress items, findings, \
         or detached_unit, or pass `stop: true` to stop its running worker/runner session. Omit \
         `thread` inside a worker or runner session to update your own Thread."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadUpdateArgs) -> Result<ToolOutput, ToolError> {
        let (room_id, task_id) = resolve_thread(ctx, a.thread.as_ref(), true).await?;
        let mut notes: Vec<String> = Vec::new();
        check_worker_update_scope(ctx, &a)?;
        if a.stop == Some(true) {
            let _ = ctx
                .app
                .task_threads()
                .interrupt_thread(room_id)
                .await
                .map_err(|error| ToolError::refused(error.to_string()))?;
            notes.push("stopped".to_owned());
        }
        apply_thread_update_collections(ctx, task_id, &a, &mut notes).await?;
        let mut update_map = build_thread_update_map(&a);
        let clear_runner_via_room = match a.detached_unit.as_deref() {
            Some(unit_raw) => {
                apply_detached_unit(ctx, task_id, unit_raw, &mut update_map, &mut notes).await?
            }
            None => false,
        };
        if let Some(parent_patch) = a.parent_thread_id.as_ref() {
            let parent_id = match parent_patch {
                Some(parent_arg) => Some(resolve_named_thread(ctx, parent_arg).await?.1.get()),
                None => None,
            };
            update_map.insert(
                "parent_id".to_owned(),
                parent_id.map_or(Value::Null, Value::from),
            );
        }
        let finishing_done = matches!(a.status, Some(StatusArg::Done));
        if finishing_done {
            update_map.remove("status");
        }
        let has_field_changes = update_map.keys().any(|k| !matches!(k.as_str(), "id"))
            && update_map.values().any(|v| !v.is_null());
        if has_field_changes || has_explicit_null_update(&a, clear_runner_via_room) {
            update_map.insert("id".to_owned(), Value::from(task_id.get()));
            // Keep null only for fields explicitly sent as null; drop omitted None fields.
            let out = delegate_room_tool("task_update", ctx, Value::Object(update_map)).await?;
            if let Some(text) = out
                .content
                .first()
                .and_then(opensecond_api::mcp::Content::as_text)
            {
                notes.push(text.to_owned());
            }
        }
        if finishing_done {
            let summary = a.summary.as_deref().map_or_default(str::trim);
            let actor = super::work_items::mcp_work_actor(ctx);
            let outcome = ctx
                .app
                .tasks()
                .done_with_actor(task_id, summary, who_of(ctx), actor, a.manual_close)
                .await?;
            let closed = matches!(
                outcome,
                crate::services::tasks::TaskDoneOutcome::Closed { .. }
            );
            if closed && (ctx.worker.is_some() || ctx.runner) {
                ctx.app
                    .guard()
                    .outward_ended(task_id)
                    .await
                    .map_err(ToolError::failed)?;
            }
            notes.push(format!("thread-{room_id} finished."));
            return super::work_items::format_done_outcome(ctx, room_id, outcome, notes.join(" "))
                .await;
        }
        if (ctx.worker.is_some() || ctx.runner) && matches!(a.status, Some(StatusArg::Canceled)) {
            ctx.app
                .guard()
                .outward_ended(task_id)
                .await
                .map_err(ToolError::failed)?;
        }
        ctx.app
            .work_items()
            .cascade_publish_after_task(room_id, "status")
            .await;
        if notes.is_empty() {
            Ok(ToolOutput::text(format!("Updated thread-{room_id}.")))
        } else {
            Ok(ToolOutput::text(notes.join(" ")))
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

async fn apply_thread_update_collections(
    ctx: &ToolContext,
    task_id: TaskId,
    a: &ThreadUpdateArgs,
    notes: &mut Vec<String>,
) -> Result<(), ToolError> {
    if let Some(items) = a.items.clone()
        && !items.is_empty()
    {
        let _ = delegate_room_tool(
            "task_progress",
            ctx,
            json!({ "parent_id": task_id.get(), "items": items }),
        )
        .await?;
        notes.push("progress synced".to_owned());
    }
    if let Some(findings) = a.findings.clone()
        && !findings.is_empty()
    {
        let out = delegate_room_tool(
            "task_findings",
            ctx,
            json!({ "scan_id": task_id.get(), "items": findings }),
        )
        .await?;
        if let Some(text) = out
            .content
            .first()
            .and_then(opensecond_api::mcp::Content::as_text)
        {
            notes.push(text.to_owned());
        }
    }
    Ok(())
}

fn build_thread_update_map(a: &ThreadUpdateArgs) -> Map<String, Value> {
    let mut update_map = serde_json::to_value(a)
        .ok()
        .and_then(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default();
    for key in [
        "thread",
        "summary",
        "stop",
        "items",
        "findings",
        "detached_unit",
        "parent_thread_id",
        "brief",
    ] {
        update_map.remove(key);
    }
    if let Some(brief) = a.brief.clone() {
        update_map.insert("body".to_owned(), Value::String(brief));
    }
    update_map
}

fn has_explicit_null_update(a: &ThreadUpdateArgs, clear_runner_via_room: bool) -> bool {
    a.channel_id == Some(None)
        || a.parent_thread_id == Some(None)
        || a.deadline == Some(None)
        || a.size == Some(None)
        || a.goal == Some(None)
        || a.parked_until == Some(None)
        || a.action == Some(None)
        || a.decide_by == Some(None)
        || a.model == Some(None)
        || clear_runner_via_room
}

async fn apply_detached_unit(
    ctx: &ToolContext,
    task_id: TaskId,
    unit_raw: &str,
    update_map: &mut Map<String, Value>,
    notes: &mut Vec<String>,
) -> Result<bool, ToolError> {
    let trimmed = unit_raw.trim();
    let runner_val = if trimmed.is_empty() {
        None
    } else {
        let runner = format!("unit:{trimmed}");
        if !valid_runner(&runner) {
            return Err(ToolError::refused(
                "detached_unit: letters, digits, @, ., :, _, and - only",
            ));
        }
        Some(runner)
    };
    if ctx.worker.is_some() || ctx.runner {
        let _ = ctx
            .app
            .tasks()
            .update(
                task_id,
                TaskChange {
                    runner: Some(runner_val.clone()),
                    ..TaskChange::default()
                },
                who_of(ctx),
                None,
            )
            .await?;
        notes.push(runner_val.map_or_else(
            || "detached unit cleared".to_owned(),
            |r| format!("detached unit set ({r})"),
        ));
        Ok(false)
    } else if let Some(runner) = runner_val {
        update_map.insert("runner".to_owned(), Value::String(runner));
        Ok(false)
    } else {
        update_map.insert("runner".to_owned(), Value::Null);
        Ok(true)
    }
}

/// Unified read for one Thread: transcript, live state, plan, card, artifacts, and sub-threads.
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
         plan, node card, artifacts, active sessions, and sub-threads. Omit `thread` inside a \
         worker or runner session to read your own Thread."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadReadArgs) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let (room_id, task_id) = resolve_thread(ctx, a.thread.as_ref(), false).await?;
        let tasks = ctx.app.tasks();
        let detail = tasks.detail(task_id).await?;
        let plan = tasks.plan_of(task_id).await?;
        let live = ctx.app.live().now(room_id);
        let limit = a.limit.unwrap_or(30);
        let around = a.around.map(MessageId::new);
        let (node, messages) = load_thread_read_messages(ctx, room_id, around, limit).await?;
        let all_rooms = ctx
            .app
            .rooms()
            .store()
            .list()
            .await
            .map_err(ToolError::failed)?;
        let sub_threads: Vec<Value> = all_rooms
            .iter()
            .filter(|r| r.parent == Some(room_id) && r.task.is_some())
            .map(|r| {
                json!({
                    "threadId": r.id.get(),
                    "handle": format!("thread-{}", r.id.get()),
                    "title": r.name,
                    "archived": r.is_archived(),
                })
            })
            .collect();
        let sessions = tasks
            .linked_sessions(task_id)
            .await
            .map_err(ToolError::failed)?;
        let delegation_json = load_thread_delegation_json(ctx, room_id).await?;
        let payload = json!({
            "thread_id": room_id.get(),
            "handle": format!("thread-{}", room_id.get()),
            "task_id": task_id.get(),
            "title": detail.as_ref().map(|d| d.task.title.clone()).or_else(|| node.as_ref().map(|n| n.target.name.clone())),
            "status": detail.as_ref().map(|d| d.task.status.as_str()),
            "brief": detail.as_ref().and_then(|d| d.task.body.clone()),
            "decision": detail.as_ref().and_then(|d| d.task.decision.clone()),
            "live": live,
            "plan": plan,
            "card": node.as_ref().and_then(|n| n.card.as_ref().map(|c| c.body.clone())),
            "links": node.as_ref().map_or_default(|n| n.links.clone()),
            "artifacts": detail.as_ref().map_or_default(|d| d.task.artifacts.clone()),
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
    let tasks = ctx.app.tasks();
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
    let mut stored_blocks = tasks
        .message_blocks()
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
                    "at": crate::convert::timestamp_to_api(m.created_at),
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

/// Lists Threads as trees, filtered by Space/Channel/status/owner, plus optional runner capacity.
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
    /// Filter by statuses (`needs_you`, `working`, `not_started`, `done`).
    #[garde(skip)]
    status: Option<Vec<StateArg>>,
    /// Filter by owner (`owner` or `assistant`).
    #[garde(skip)]
    owner: Option<OwnerArg>,
    /// Include runner machine and account capacity summary.
    #[garde(skip)]
    include_capacity: Option<bool>,
    /// Return structured JSON tree instead of compact outline text.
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
        "List Threads as trees (every line shows thread-<id>, state mark, and title), filtered \
         by space_id, channel_id, status (needs_you, working, not_started, done), owner, \
         assignee_agent_id, or delegation_state. Set include_capacity: true to also receive \
         runner machine and account capacity."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadListArgs) -> Result<ToolOutput, ToolError> {
        let tasks = ctx.app.tasks();
        let states: Vec<&str> = a.status.iter().flatten().map(|s| s.word()).collect();
        let owner = a.owner.map(Owner::from);
        let filter = crate::services::tasks::TaskService::filter(None, None, &states, owner)?;
        let space = a.space_id.and_then(whole);
        let channel = a.channel_id.and_then(whole);
        let include_capacity = a.include_capacity == Some(true);
        let has_delegation_filter = a.assignee_agent_id.is_some() || a.delegation_state.is_some();
        if a.full == Some(true) || include_capacity || has_delegation_filter {
            let raw_val = tasks.thread_list_json(space, channel, &filter).await?;
            let raw_threads = raw_val.as_array().cloned().unwrap_or_default();
            let mut threads = Vec::with_capacity(raw_threads.len());
            for mut item in raw_threads {
                let meta = item
                    .get("threadId")
                    .or_else(|| item.get("thread_id"))
                    .and_then(Value::as_i64)
                    .map(RoomId::new);
                if let Some(room_id) = meta
                    && let Ok(Some(d)) = ctx
                        .app
                        .delegation()
                        .store()
                        .get_thread_delegation_meta(room_id)
                        .await
                {
                    if let Some(ref wanted_agent) = a.assignee_agent_id
                        && d.assignee_agent_id
                            .as_ref()
                            .map(opensecond_core::agents::AgentId::as_str)
                            != Some(wanted_agent.as_str())
                    {
                        continue;
                    }
                    if let Some(ref wanted_state) = a.delegation_state
                        && d.delegation_state
                            .map(opensecond_core::delegation::DelegationState::as_str)
                            != Some(wanted_state.as_str())
                    {
                        continue;
                    }
                    if let Value::Object(ref mut map) = item {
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
                } else if has_delegation_filter {
                    continue;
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
                body["runnerAccounts"] =
                    serde_json::to_value(accounts).map_err(ToolError::failed)?;
                body["machines"] = serde_json::to_value(machines).map_err(ToolError::failed)?;
            }
            return ToolOutput::json(&body);
        }
        Ok(ToolOutput::text(
            tasks.thread_outline(space, channel, &filter).await?,
        ))
    }
}

/// Renders a "Proposed thread" card under the assistant reply.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadPropose;

/// `thread_propose`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadProposeArgs {
    /// Short card title.
    #[garde(length(chars, min = 1, max = 120))]
    title: String,
    /// One or two sentences describing what the Thread would do.
    #[garde(length(chars, min = 1, max = 600))]
    summary: String,
    /// One short line describing scope.
    #[garde(length(chars, max = 160))]
    scope: Option<String>,
    /// Rough time estimate (e.g. "about an hour").
    #[garde(length(chars, max = 60))]
    eta: Option<String>,
    /// `"thread"` (default), `"task"`, or `"routine"`.
    #[garde(length(max = 16))]
    kind: Option<String>,
    /// Full brief passed when the owner taps Start.
    #[garde(length(chars, max = 20_000))]
    brief: Option<String>,
}

impl Tool for ThreadPropose {
    type Args = ThreadProposeArgs;

    fn name(&self) -> &'static str {
        "thread_propose"
    }

    fn description(&self) -> &'static str {
        "Offer a proposed Thread as a card under your reply with Start and Not now. Tapping Start \
         opens the Thread directly. Use instead of asking \"should I?\" in prose."
    }

    fn call(
        &self,
        ctx: &ToolContext,
        a: ThreadProposeArgs,
    ) -> impl Future<Output = Result<ToolOutput, ToolError>> + Send {
        let title = a.title.trim().to_owned();
        let res = propose(
            ctx,
            ProposeTaskArgs {
                title: a.title,
                summary: a.summary,
                scope: a.scope,
                eta: a.eta,
                kind: a.kind,
                brief: a.brief,
            },
        )
        .map(|out| {
            if out.is_error {
                out
            } else {
                ToolOutput::text(format!(
                    "Proposed thread \"{title}\": it shows under your reply with Start and Not now. \
                     Nothing is opened until the user taps Start."
                ))
            }
        });
        std::future::ready(res)
    }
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
        use opensecond_api::canonical_threads::{AssignThreadRequest, ThreadAssigneeKind};
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        let (room_id, _) = resolve_thread(ctx, Some(&a.thread), false).await?;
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
    reg.register_room_eager(ThreadPropose, &[]);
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
