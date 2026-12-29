//! A runner session's own task tools on the runner endpoint (`POST /mcp/runner`): `task_note`,
//! `task_ask` and `task_done`. The task is found as the plan tools find it
//! ([`super::task_plan::task_of`]): a session linked to tasks writes only theirs (the task may be
//! left out when it is one), and a call naming no linked session writes the task it names. Each
//! does what the worker endpoint's tool of the same name does, written as the assistant: a
//! runner session works for the assistant.

use opensecond_core::task::{TaskId, Who};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::task_plan::{TaskArg, task_of};
use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::agents::scope::TaskOwner;
use crate::services::guard::ask_guard::TaskAsk as GuardAsk;

/// Whether a session/worker assigned `own` may write on `other`: its own task, or one its brief
/// names.
pub(super) async fn may_write(
    ctx: &ToolContext,
    own: TaskId,
    other: TaskId,
) -> Result<bool, ToolError> {
    if own == other {
        return Ok(true);
    }
    let guard = ctx.app.guard();
    let owner = guard.task_owner(own).await.map_err(ToolError::failed)?;
    if owner != TaskOwner::Owner
        && guard.task_owner(other).await.map_err(ToolError::failed)? != owner
    {
        return Ok(false);
    }
    let detail = ctx.app.tasks().detail(own).await?;
    let key = other.key();
    Ok(detail.is_some_and(|d| {
        let text = format!("{}\n{}", d.task.body.unwrap_or_default(), d.task.title);
        opensecond_core::guard::chat_ok::names_key(&text, &key)
    }))
}

/// Shared `task_ask` / `thread_ask` input passed through the ask guard.
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct WorkerAskArgs {
    /// What the owner should do, short: the card's headline.
    #[garde(length(min = 1, max = 300))]
    action: String,
    /// Your advice and what the cards don't say.
    #[garde(length(min = 1))]
    question: String,
    /// The answers: 2-3 plain strings, or cards (label, title, summary, fields, badge, pick +
    /// why, then, files) to compare.
    #[garde(length(min = 1, max = 6))]
    #[schema(value_type = Vec<Object>)]
    options: Vec<Value>,
    /// Why now, a line.
    #[garde(length(max = 400))]
    context: Option<String>,
    /// approve, choose or do.
    #[garde(skip)]
    kind: Option<String>,
    /// 2-4 short bullets: only what they need to decide.
    #[garde(length(max = 4), inner(length(max = 160)))]
    brief: Option<Vec<String>>,
    /// Plain answers: one line per option, what happens if they pick it.
    #[garde(inner(length(max = 140)))]
    notes: Option<Vec<String>>,
    /// The index of the option you advise.
    #[garde(skip)]
    recommend: Option<usize>,
    /// What backs the decision.
    #[garde(skip)]
    files: Option<Vec<String>>,
    /// The ask the owner already has, re-checked.
    #[garde(skip)]
    same: Option<bool>,
    /// The day the owner really has to decide by.
    #[garde(skip)]
    decide_by: Option<String>,
    /// The exact message the owner would send, plain text.
    #[garde(skip)]
    draft: Option<String>,
    /// Where the draft goes (a chat's id).
    #[garde(skip)]
    chat: Option<String>,
    /// Only after this ask came back "covered, do it" and the owner's quoted words really
    /// don't cover it: why. Then it reaches them, and your reason is noted on the task.
    #[garde(length(max = 300))]
    not_covered: Option<String>,
}

/// Calls the room endpoint's tool `name` with `args`, its task's id put in as `field`.
async fn room_call(
    ctx: &ToolContext,
    name: &str,
    args: &impl Serialize,
    field: &str,
    task: TaskId,
) -> Result<ToolOutput, ToolError> {
    let mut value = serde_json::to_value(args).map_err(ToolError::failed)?;
    if let Value::Object(map) = &mut value {
        map.retain(|_, v| !v.is_null());
        map.remove("task_id");
        map.insert(field.to_owned(), Value::from(task.get()));
    }
    let Some(tool) = ctx.app.plugins().tools().core_room_tool(name) else {
        return Err(ToolError::refused(format!("no tool {name}")));
    };
    tool.call(ctx, value).await
}

/// Asks `task`'s decision with `a`, as `by`: through the ask guard first (an ask the owner's
/// words already cover comes back unasked), then as the room endpoint's `task_ask` does.
pub(super) async fn ask(
    ctx: &ToolContext,
    task: TaskId,
    by: Who,
    a: &WorkerAskArgs,
) -> Result<ToolOutput, ToolError> {
    let options: Vec<String> = a
        .options
        .iter()
        .filter_map(|o| match o {
            Value::String(s) => Some(s.clone()),
            Value::Object(card) => card.get("label").and_then(Value::as_str).map(str::to_owned),
            _ => None,
        })
        .collect();
    let check = GuardAsk {
        action: Some(a.action.clone()),
        context: a.context.clone(),
        question: a.question.clone(),
        brief: a.brief.clone().unwrap_or_default(),
        options,
        draft: a.draft.clone(),
        chat: a.chat.clone(),
        kind: a.kind.clone(),
        same: a.same.unwrap_or(false),
        not_covered: a.not_covered.clone(),
    };
    let back = ctx
        .app
        .guard()
        .task_ask(task, by, &check)
        .await
        .map_err(ToolError::failed)?;
    if let Some(back) = back {
        return Ok(ToolOutput::text(back));
    }
    let asked = room_call(ctx, "task_ask", a, "id", task).await?;
    if asked.is_error {
        return Ok(asked);
    }
    Ok(ToolOutput::text(
        "Asked. Stop now; you'll be resumed with their answer.",
    ))
}

/// `task_note`'s arguments on the runner endpoint.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct RunnerNoteArgs {
    /// The task: its number or key (T-12). Left out: the task you work on.
    #[garde(skip)]
    task: Option<TaskArg>,
    /// One plain line: what you did or found.
    #[garde(length(min = 1, max = 20_000))]
    text: String,
    /// What it produced: files on this machine or https links.
    #[garde(skip)]
    files: Option<Vec<String>>,
}

/// A line in the session's task's history.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RunnerNote;

impl Tool for RunnerNote {
    type Args = RunnerNoteArgs;

    fn name(&self) -> &'static str {
        "task_note"
    }

    fn description(&self) -> &'static str {
        "Add one plain line to a task's history: what you did or found. files: what it produced \
         (files on this machine or https links). task: its number or key (T-12), left out for \
         the task you work on."
    }

    async fn call(&self, ctx: &ToolContext, a: RunnerNoteArgs) -> Result<ToolOutput, ToolError> {
        let task = task_of(ctx, a.task.as_ref(), true).await?;
        let tasks = ctx.app.tasks();
        tasks.note(task, Who::Assistant, &a.text, true).await?;
        let off = tasks
            .attach(task, a.files.as_deref().unwrap_or_default())
            .await?;
        Ok(ToolOutput::text(format!("Noted on {}.{off}", task.key())))
    }
}

/// `task_ask`'s arguments on the runner endpoint: the worker's, and the task.
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct RunnerAskArgs {
    /// The task: its number or key (T-12). Left out: the task you work on.
    #[garde(skip)]
    task: Option<TaskArg>,
    /// What the owner should do, short: the card's headline.
    #[garde(length(min = 1, max = 300))]
    action: String,
    /// Your advice and what the cards don't say.
    #[garde(length(min = 1))]
    question: String,
    /// The answers: 2-3 plain strings, or cards (label, title, summary, fields, badge, pick +
    /// why, then, files) to compare.
    #[garde(length(min = 1, max = 6))]
    #[schema(value_type = Vec<Object>)]
    options: Vec<Value>,
    /// Why now, a line.
    #[garde(length(max = 400))]
    context: Option<String>,
    /// approve, choose or do.
    #[garde(skip)]
    kind: Option<String>,
    /// 2-4 short bullets: only what they need to decide.
    #[garde(length(max = 4), inner(length(max = 160)))]
    brief: Option<Vec<String>>,
    /// Plain answers: one line per option, what happens if they pick it.
    #[garde(inner(length(max = 140)))]
    notes: Option<Vec<String>>,
    /// The index of the option you advise.
    #[garde(skip)]
    recommend: Option<usize>,
    /// What backs the decision.
    #[garde(skip)]
    files: Option<Vec<String>>,
    /// The ask the owner already has, re-checked.
    #[garde(skip)]
    same: Option<bool>,
    /// The day the owner really has to decide by.
    #[garde(skip)]
    decide_by: Option<String>,
    /// The exact message the owner would send, plain text.
    #[garde(skip)]
    draft: Option<String>,
    /// Where the draft goes (a chat's id).
    #[garde(skip)]
    chat: Option<String>,
    /// Only after this ask came back "covered, do it" and the owner's quoted words really
    /// don't cover it: why. Then it reaches them, and your reason is noted on the task.
    #[garde(length(max = 300))]
    not_covered: Option<String>,
}

/// The one decision the session's task needs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RunnerAsk;

impl Tool for RunnerAsk {
    type Args = RunnerAskArgs;

    fn name(&self) -> &'static str {
        "task_ask"
    }

    fn description(&self) -> &'static str {
        "Ask the owner the one decision your task needs; then end your turn and wait. Only when \
         they really have to act or decide: it puts the task under Needs you. action: what they \
         should do, short. context: why now. A real choice between things to compare: each \
         option a card; a yes/no: 2-3 plain strings. A message for them to send goes in draft, \
         with chat. The server checks the ask against the owner's words first: one they already \
         cover comes back \"Not asked: covered, do it\"; not_covered: why it truly isn't. task: \
         its number or key (T-12), left out for the task you work on."
    }

    async fn call(&self, ctx: &ToolContext, a: RunnerAskArgs) -> Result<ToolOutput, ToolError> {
        let task = task_of(ctx, a.task.as_ref(), true).await?;
        // The same fields as the worker's, the task left out.
        let mut fields = serde_json::to_value(&a).map_err(ToolError::failed)?;
        if let Value::Object(map) = &mut fields {
            map.remove("task");
        }
        let ask_args: WorkerAskArgs = serde_json::from_value(fields).map_err(ToolError::failed)?;
        ask(ctx, task, Who::Assistant, &ask_args).await
    }
}

/// `task_done`'s arguments on the runner endpoint.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct RunnerDoneArgs {
    /// The task: its number or key (T-12). Left out: the task you work on.
    #[garde(skip)]
    task: Option<TaskArg>,
    /// A short plain summary of the result.
    #[garde(length(min = 1, max = 20_000))]
    summary: String,
    /// Explicit opt-in for 0-check manual close by the assigned lead agent.
    #[serde(default, alias = "manualClose")]
    #[garde(skip)]
    manual_close: bool,
}

/// The session's task is finished.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RunnerDone;

impl Tool for RunnerDone {
    type Args = RunnerDoneArgs;

    fn name(&self) -> &'static str {
        "task_done"
    }

    fn description(&self) -> &'static str {
        "Record completion summary and evaluate Definition-of-Done checks; demotes to in_review \
         when required checks are unmet. task: its number or key (T-12), left out for the task \
         you work on."
    }

    async fn call(&self, ctx: &ToolContext, a: RunnerDoneArgs) -> Result<ToolOutput, ToolError> {
        let task = task_of(ctx, a.task.as_ref(), true).await?;
        let room_id = super::work_items::authorize_task_mutation(ctx, self.name(), task).await?;
        let actor = super::work_items::mcp_work_actor(ctx);
        let outcome = ctx
            .app
            .tasks()
            .done_with_actor(task, &a.summary, Who::Assistant, actor, a.manual_close)
            .await?;
        if matches!(
            outcome,
            crate::services::tasks::TaskDoneOutcome::Closed { .. }
        ) {
            ctx.app
                .guard()
                .outward_ended(task)
                .await
                .map_err(ToolError::failed)?;
        }
        super::work_items::format_done_outcome(
            ctx,
            room_id,
            outcome,
            format!("{} is done.", task.key()),
        )
        .await
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    use crate::plugins::tool_registry::CoreToolScope::Runner;
    reg.register_scoped(&[Runner], RunnerNote);
    reg.register_scoped(&[Runner], RunnerAsk);
    reg.register_scoped(&[Runner], RunnerDone);
}
