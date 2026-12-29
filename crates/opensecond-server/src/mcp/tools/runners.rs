//! The runners, as the assistant drives them: `thread_start` (a session for a piece of work,
//! followed), `session_read`, `session_send`, `session_send_file` and `session_stop` on a
//! runner session (`r-…`), `machines` (what each runner machine has left) and the account tool
//! ([`opensecond_api::wire::mcp::ACCOUNT_TOOL`]: the account the assistant runs on, and switching it
//! when the user asks).
//!
//! A session's id from a tool's arguments goes to a runner only as a
//! [`crate::services::runners::SessionId`], so it can't name another of the runner's
//! endpoints.
//!
//! `thread_start` takes the folder and machine it is given, names the task in the session's
//! meta and follows the session; `session_send`'s `task_id` is ignored. On a server that keeps
//! plans, every session works for a task: `thread_start` with no `task_id` works for its parent
//! session's tasks (`parent`, else the calling session), else for a task made for it, and
//! `session_move` moves a session to another task. A session whose title or brief's first line
//! names another task, its own `task_id`'s key named nowhere in either, is not started: it was
//! briefed for that other task.

use opensecond_api::wire::session_meta;
use opensecond_core::task::session as task_session;
use opensecond_core::task::{Owner, TaskId, Who};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::compute::roles::WorkResolution;
use crate::services::runner_api::by;
use crate::services::runners::{SessionId, WorkSession};
use crate::services::tasks::{SessionMoveError, SessionTask};
use crate::services::transfer::mb;

/// What each runner machine has left.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Machines;

/// `machines`' arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct MachinesArgs {
    /// Only this machine.
    #[garde(length(max = 64))]
    machine: Option<String>,
    /// Its last 24 h too, in 5-minute points.
    #[serde(default)]
    #[garde(skip)]
    history: bool,
}

impl Tool for Machines {
    type Args = MachinesArgs;

    fn name(&self) -> &'static str {
        "machines"
    }

    fn description(&self) -> &'static str {
        "How much power is left on each of the user's runner machines, live from their runners \
         every 20 s: state (ok, warn, low: no new sessions placed there, stale, offline, \
         unknown: a runner that sends no samples), CPU load and cores, memory available (and \
         pressure), each GPU's use and memory and which processes hold it, free disk, battery, \
         the runner's sessions, agent processes and memory cap, its warnings, and the sessions \
         on it with their account's use. thread_start skips a machine that's offline or low \
         and says why. machine: only that one; history: true adds its last 24 h in 5-minute \
         points."
    }

    async fn call(&self, ctx: &ToolContext, args: MachinesArgs) -> Result<ToolOutput, ToolError> {
        let machines = ctx.app.machines();
        let only = args
            .machine
            .as_deref()
            .filter(|machine| !machine.is_empty());
        let view = machines
            .view(args.history)
            .await
            .map_err(ToolError::failed)?;
        let listed: Vec<_> = view
            .machines
            .into_iter()
            .filter(|machine| only.is_none_or(|only| machine.id.as_str() == only))
            .collect();
        if let Some(only) = only
            && listed.is_empty()
        {
            return Ok(ToolOutput::text(format!(
                "No runner machine {only} (there are {}).",
                ctx.app.runners().machines().join(", ")
            )));
        }
        let summary = machines.summaries(only).await.map_err(ToolError::failed)?;
        ToolOutput::json(&json!({
            "summary": summary,
            "machines": listed,
            "thresholds": view.thresholds,
        }))
    }
}

/// The account the assistant runs on, and switching it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AssistantAccount;

/// The account tool's arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct AccountArgs {
    /// An account id, or auto.
    #[garde(length(max = 128))]
    account: Option<String>,
}

impl Tool for AssistantAccount {
    type Args = AccountArgs;

    fn name(&self) -> &'static str {
        opensecond_api::wire::mcp::ACCOUNT_TOOL
    }

    fn description(&self) -> &'static str {
        "The account you yourself run on (the main room and the others), and switching it when \
         the user asks. account: an account id pins you there until they set auto again; \
         \"auto\" goes back to the account with the most room. Leave it out to only look. You \
         move between turns: say in one line where you'll be."
    }

    async fn call(&self, ctx: &ToolContext, args: AccountArgs) -> Result<ToolOutput, ToolError> {
        let accounts = ctx.app.accounts();
        let Some(account) = args.account else {
            let mine = accounts.assistant().await.map_err(ToolError::failed)?;
            let usage = accounts.usage_card().await.map_err(ToolError::failed)?;
            let mut answer = serde_json::to_value(mine).map_err(ToolError::failed)?;
            answer["accounts"] = serde_json::to_value(usage).map_err(ToolError::failed)?;
            return ToolOutput::json(&answer);
        };
        match accounts.use_account(Some(&account)).await {
            Ok(mine) => ToolOutput::json(&mine),
            Err(crate::services::accounts::AccountError::Refused(why)) => Ok(ToolOutput::text(why)),
            Err(error) => Err(ToolError::failed(error)),
        }
    }
}

/// A runner session's last steps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SessionRead;

/// `session_read`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct SessionReadArgs {
    /// The session's id (`r-…`).
    #[garde(length(min = 1, max = 128))]
    thread: String,
    /// How many steps (default 60).
    #[garde(range(min = 5, max = 400))]
    #[schema(minimum = 5, maximum = 400)]
    limit: Option<u32>,
}

impl Tool for SessionRead {
    type Args = SessionReadArgs;

    fn name(&self) -> &'static str {
        "session_read"
    }

    fn description(&self) -> &'static str {
        "Read a session on one of your runners (thread id r-…), yours or one the user opened \
         themselves (direct): what it was asked, said and ran, its last steps first cut. \
         limit: how many steps (default 60)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: SessionReadArgs,
    ) -> Result<ToolOutput, ToolError> {
        let limit = args.limit.map_or(60, |limit| limit as usize);
        let read = async {
            let id = SessionId::parse(&args.thread)?;
            ctx.app.runners().read(&id, limit).await
        };
        Ok(match read.await {
            Ok(text) => ToolOutput::text(text),
            Err(error) => ToolOutput::text(format!("Couldn't read it: {error}")),
        })
    }
}

/// Writes into a runner session, as its next turn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SessionSend;

/// `session_send`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct SessionSendArgs {
    /// The session's id (`r-…`).
    #[garde(length(min = 1, max = 128))]
    thread: String,
    /// What to write.
    #[garde(length(min = 1))]
    message: String,
}

impl Tool for SessionSend {
    type Args = SessionSendArgs;

    fn name(&self) -> &'static str {
        "session_send"
    }

    fn description(&self) -> &'static str {
        "Write into a session on one of your runners (thread id r-…), above all one the user \
         opened themselves (direct in threads): to pass on what they asked you to tell it, \
         answer its question for them when they told you the answer, or relay news it needs. \
         It's its next turn (queued behind a running one), shown in their session as from you."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: SessionSendArgs,
    ) -> Result<ToolOutput, ToolError> {
        let runners = ctx.app.runners();
        let sent = async {
            let id = SessionId::parse(&args.thread)?;
            let machine = runners.machine_of(&id).await?;
            let direct = runners
                .session(id.as_str())
                .await?
                .is_some_and(|thread| thread.direct);
            let answer = runners
                .send_turn(&machine, &id, &args.message, by::ASSISTANT, &[])
                .await?;
            Ok::<_, crate::services::runners::SessionError>((direct, answer))
        }
        .await;
        Ok(match sent {
            Ok((direct, answer)) => {
                let whose = if direct {
                    "the user's own session"
                } else {
                    "runner session"
                };
                let title = runners
                    .session(&args.thread)
                    .await
                    .ok()
                    .flatten()
                    .map_or_else(|| args.thread.clone(), |thread| thread.title);
                if let Err(error) = ctx
                    .app
                    .activity()
                    .note(format!("Wrote in {whose} {title}"))
                    .await
                {
                    tracing::warn!(%error, "an activity line could not be written");
                }
                let queued = if truthy(answer.get("queued")) {
                    " (queued behind the running turn)"
                } else {
                    ""
                };
                ToolOutput::text(format!("Sent to {whose} {}{queued}.", args.thread))
            }
            Err(error) => ToolOutput::text(format!(
                "Not sent: {error}. Check the session's id with the threads tool."
            )),
        })
    }
}

/// Puts a file into a runner session's inbox.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SessionSendFile;

/// `session_send_file`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct SessionSendFileArgs {
    /// The session's id (`r-…`).
    #[garde(length(min = 1, max = 128))]
    thread: String,
    /// The file on this machine.
    #[garde(length(min = 1, max = 4096))]
    path: String,
}

impl Tool for SessionSendFile {
    type Args = SessionSendFileArgs;

    fn name(&self) -> &'static str {
        "session_send_file"
    }

    fn description(&self) -> &'static str {
        "Put a file into a session on one of your runners (thread id r-…): a design, a CSV, a \
         screenshot the user sent you (its path in the uploads folder), anything on this \
         machine in the home folder or /tmp (never secrets). It lands in that session's inbox \
         folder on its machine (the answer says where); the session is told on its next turn, \
         so send it one with session_send if it's idle (name the path). 200 MB at most."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: SessionSendFileArgs,
    ) -> Result<ToolOutput, ToolError> {
        let runners = ctx.app.runners();
        let Ok(id) = SessionId::parse(&args.thread) else {
            return Ok(ToolOutput::text(format!(
                "Not sent: {} is not a runner session's id",
                args.thread
            )));
        };
        let machine = match runners.session(id.as_str()).await {
            Ok(Some(thread)) => thread.machine,
            Ok(None) => {
                return Ok(ToolOutput::text(format!(
                    "Not sent: no session {} on your runners",
                    args.thread
                )));
            }
            Err(error) => return Err(ToolError::failed(error)),
        };
        Ok(
            match ctx
                .app
                .transfer()
                .push(&machine, &id, &args.path, by::ASSISTANT)
                .await
            {
                Ok(pushed) => ToolOutput::text(format!(
                    "Landed at {} ({}) on the {}, in session {}'s inbox; it's told on its next \
                     turn.",
                    pushed.path,
                    mb(pushed.size),
                    runners.place(&pushed.machine),
                    args.thread
                )),
                Err(error) => ToolOutput::text(format!("Not sent: {error}")),
            },
        )
    }
}

/// Stops a runner session.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SessionStop;

/// `session_stop`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct SessionStopArgs {
    /// The session's id (`r-…`).
    #[garde(length(min = 1, max = 128))]
    thread: String,
    /// Also drop the turns queued behind it, and close it.
    #[serde(default)]
    #[garde(skip)]
    stop: bool,
}

impl Tool for SessionStop {
    type Args = SessionStopArgs;

    fn name(&self) -> &'static str {
        "session_stop"
    }

    fn description(&self) -> &'static str {
        "Stop a session on one of your runners (thread id r-…): its running turn ends now. \
         stop: true also drops the turns queued behind it and closes it (a later session_send \
         carries it on). Only when the user asks, or it's clearly going wrong."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: SessionStopArgs,
    ) -> Result<ToolOutput, ToolError> {
        let halted = async {
            let id = SessionId::parse(&args.thread)?;
            ctx.app.runners().halt(&id, args.stop).await
        };
        Ok(match halted.await {
            Ok(answer) if truthy(answer.get("running")) => ToolOutput::text("Stopping it now."),
            Ok(_) => ToolOutput::text("Nothing was running."),
            Err(error) => ToolOutput::text(format!("Couldn't stop it: {error}")),
        })
    }
}

/// The name of the tool that moves a session to another task, which only a server that keeps
/// plans lists.
pub(crate) const SESSION_MOVE: &str = "session_move";

/// Moves a runner session to another task.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SessionMove;

/// `session_move`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct SessionMoveArgs {
    /// The session's id (`r-…`).
    #[garde(length(min = 1, max = 128))]
    thread: String,
    /// The task it works for from now on.
    #[garde(range(min = 1))]
    task_id: i64,
}

impl Tool for SessionMove {
    type Args = SessionMoveArgs;

    fn name(&self) -> &'static str {
        SESSION_MOVE
    }

    fn description(&self) -> &'static str {
        "Move a session on one of your runners (thread id r-…) to another task, when its work \
         belongs there: its turns count on that task from now on, both tasks' histories say \
         so, and a task that was made for the session and holds nothing else is archived. \
         Not to a task that is done or archived."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: SessionMoveArgs,
    ) -> Result<ToolOutput, ToolError> {
        let Ok(id) = SessionId::parse(&args.thread) else {
            return Ok(ToolOutput::text(format!(
                "Not moved: {} is not a runner session's id (r-…).",
                args.thread
            )));
        };
        let to = TaskId::new(args.task_id);
        Ok(
            match ctx
                .app
                .runners()
                .move_session(&id, to, Who::Assistant)
                .await
            {
                Ok(from) if from.is_empty() => {
                    ToolOutput::text(format!("{id} works for {} now.", to.key()))
                }
                Ok(from) => {
                    let keys: Vec<String> = from.iter().map(|task| task.key()).collect();
                    ToolOutput::text(format!(
                        "{id} moved from {} to {}.",
                        keys.join(", "),
                        to.key()
                    ))
                }
                Err(SessionMoveError::Task(error)) => return Err(ToolError::failed(error)),
                Err(error) => ToolOutput::text(format!("Not moved: {error}.")),
            },
        )
    }
}

/// Starts a session on a runner for a piece of work, and follows it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadStart;

/// `thread_start`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadStartArgs {
    /// The task the work is for. Where tasks carry plans it may be left out: the session then
    /// works for its parent session's task, else for a new task made for it.
    #[garde(inner(range(min = 1)))]
    pub(super) task_id: Option<i64>,
    /// The session that starts this one (`r-…`), where tasks carry plans: its task is this
    /// one's when `task_id` is left out (default: the session calling, when it names itself).
    #[garde(length(max = 64))]
    pub(super) parent: Option<String>,
    /// The session's title.
    #[garde(length(min = 1, max = 200))]
    pub(super) title: String,
    /// The full brief, as you'd write it to a colleague.
    #[garde(length(min = 1))]
    pub(super) message: String,
    /// The runner machine (default: the first one).
    #[garde(length(max = 64))]
    pub(super) machine: Option<String>,
    /// The folder on that machine.
    #[garde(length(max = 4096))]
    pub(super) cwd: Option<String>,
    /// `true` for a git worktree of its own, or a branch name.
    #[garde(skip)]
    #[schema(value_type = Option<String>)]
    pub(super) worktree: Option<Value>,
    /// An account id, only to insist on one (the runner picks the one with the most room).
    #[garde(length(max = 128))]
    pub(super) account: Option<String>,
    /// low, medium, high, xhigh or max (default high).
    #[garde(custom(effort_word))]
    pub(super) effort: Option<String>,
    /// A model id, only when the user asks for one.
    #[garde(length(max = 128))]
    pub(super) model: Option<String>,
    /// Start on this machine even though it's low or offline; only when the user asks.
    #[serde(default)]
    #[garde(skip)]
    pub(super) force: bool,
}

impl Tool for ThreadStart {
    type Args = ThreadStartArgs;

    fn name(&self) -> &'static str {
        "thread_start"
    }

    fn description(&self) -> &'static str {
        "Start a session on one of your runners for a task's work (code, repos, work the user \
         may want to carry on themselves), followed, so its end reaches you at once; the user \
         reads and answers it in the app. task_id: the task it works for; where tasks carry \
         plans it may be left out, and the session then works for its parent session's task \
         (parent: the session starting it, by default the session calling) or else a new task \
         made for it. message: the full brief, as you'd write it to a \
         colleague. machine: the runner (machines tool; default the first); cwd: the folder \
         there. worktree: true for a git worktree of its own (or a branch name), when the work \
         shouldn't touch the main checkout. account: the runner picks the account with the \
         most room and moves the session when one runs out; pass an id only to insist. effort: \
         low…max (default high). model: only when the user asks for one. A machine that's \
         offline or low is skipped (force: true starts there anyway, only when the user asks)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: ThreadStartArgs,
    ) -> Result<ToolOutput, ToolError> {
        let runners = ctx.app.runners();
        let (machine, cwd) = match pick_thread_machine(ctx, &args).await? {
            Ok(target) => target,
            Err(why) => return Ok(ToolOutput::text(why)),
        };
        let worktree = worktree_of(args.worktree);
        let plans = ctx.app.task_plans();
        let parent = plans
            .then(|| {
                args.parent
                    .clone()
                    .filter(|parent| !parent.is_empty())
                    .or_else(|| ctx.session.clone())
            })
            .flatten();
        let work = match args.task_id {
            Some(task) => match named_task(ctx, plans, task, &args.title, &args.message).await? {
                Ok(task) => Work::Named(task),
                Err(why) => return Ok(ToolOutput::text(why)),
            },
            None if !plans => {
                return Ok(ToolOutput::text(
                    "Not started: pass task_id, the task the work is for.",
                ));
            }
            None => {
                let place = runners.place(&machine);
                work_for(ctx, parent.as_deref(), &args.title, &args.message, &place).await?
            }
        };
        let mut meta = Map::new();
        if let Work::Named(task) | Work::Made(task) = work {
            meta.insert(session_meta::TASK.to_owned(), json!(task.get()));
        }
        let launch = match resolve_thread_compute(
            ctx,
            &machine,
            work.task(),
            args.model,
            args.account,
            args.effort,
        )
        .await?
        {
            Ok(launch) => launch,
            Err(why) => return Ok(ToolOutput::text(why)),
        };
        let why: String = args.title.chars().take(80).collect();
        let ask_preview = opensecond_core::runner::asked(&args.message);
        // No worker takes the task while its session is being opened, and the link is made
        // as soon as it is, not when the runner's first event comes back.
        let starting = runners.starting_for(work.task());
        let started = runners
            .start_work(
                WorkSession {
                    machine: machine.clone(),
                    cwd,
                    project: None,
                    title: args.title.clone(),
                    message: brief_for(ctx, work.task(), args.message).await,
                    account: launch.account,
                    model: launch.model,
                    effort: launch.effort,
                    worktree,
                    meta,
                    parent,
                    compute_directive: launch.compute_directive,
                },
                &why,
            )
            .await;
        if let Work::Made(task) = work {
            made_for(ctx, task, &started).await?;
        }
        let opened = match started {
            Ok(opened) => opened,
            Err(error) => return Ok(ToolOutput::text(format!("Not started: {error}"))),
        };
        link_now(ctx, work.task(), &opened.id, &machine, &ask_preview).await?;
        drop(starting);
        started_line(ctx, &machine, &args.title, &opened, work).await
    }
}

/// Picks and checks the runner machine and working folder for `thread_start` / `thread_open`.
pub(super) async fn pick_thread_machine(
    ctx: &ToolContext,
    args: &ThreadStartArgs,
) -> Result<Result<(String, String), String>, ToolError> {
    let runners = ctx.app.runners();
    let Some(machine) = args
        .machine
        .clone()
        .filter(|machine| !machine.is_empty())
        .or_else(|| runners.machines().into_iter().next())
    else {
        return Ok(Err(
            "Not started: no runner is set up on this server.".to_owned()
        ));
    };
    if !runners.is_runner(&machine) {
        return Ok(Err(format!(
            "Not started: no runner called {machine} (there are {}).",
            runners.machines().join(", ")
        )));
    }
    if !args.force
        && let Err(why) = ctx
            .app
            .machines()
            .can_place(&machine)
            .await
            .map_err(ToolError::failed)?
    {
        return Ok(Err(format!(
            "Not started: the {} ({machine}) was skipped: {why}. Wait and try again \
             (machines tool), start it elsewhere with machine and cwd, or pass force: true \
             to start there anyway.",
            runners.place(&machine)
        )));
    }
    let Some(cwd) = args.cwd.clone().filter(|cwd| !cwd.is_empty()) else {
        return Ok(Err(format!(
            "Not started: pass cwd, the folder on {machine} the work is in."
        )));
    };
    Ok(Ok((machine, cwd)))
}

pub(super) struct ThreadCompute {
    pub(super) model: Option<String>,
    pub(super) account: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) compute_directive: Option<opensecond_api::compute::ComputeDirectiveDto>,
}

/// Resolves model, account, effort, and strict directive for `thread_start`, honoring explicit
/// per-call/task overrides first and falling back to the owning agent's `work` role.
pub(super) async fn resolve_thread_compute(
    ctx: &ToolContext,
    machine: &str,
    task: TaskId,
    asked_model: Option<String>,
    asked_account: Option<String>,
    asked_effort: Option<String>,
) -> Result<Result<ThreadCompute, String>, ToolError> {
    let explicit_model = asked_model.filter(|m| !m.is_empty());
    let explicit_account = asked_account.filter(|a| !a.is_empty());
    let task_model = if explicit_model.is_none() {
        ctx.app
            .tasks()
            .model_of(task)
            .await
            .map_err(ToolError::failed)?
    } else {
        None
    };
    let mut out = ThreadCompute {
        model: explicit_model.clone().or_else(|| task_model.clone()),
        account: explicit_account.clone(),
        effort: asked_effort.clone(),
        compute_directive: None,
    };
    if explicit_model.is_some() || explicit_account.is_some() || task_model.is_some() {
        return Ok(Ok(out));
    }

    let compute = ctx.app.compute();
    let runners = ctx.app.runners();
    let (task_agent, task_space) = compute.task_agent_and_space(task).await.unwrap_or((
        opensecond_core::agents::AgentId::MAIN,
        opensecond_core::SpaceId::PERSONAL,
    ));
    let agent = if ctx.runner {
        task_agent
    } else {
        compute
            .scope_agent(ctx.room)
            .await
            .unwrap_or(opensecond_core::agents::AgentId::MAIN)
    };
    let resolved = match compute
        .resolve_agent_work(&agent, Some(ctx.room), machine)
        .await
    {
        Ok(resolved) => resolved,
        Err(why) => return Ok(Err(format!("Not started: {why}"))),
    };
    match resolved {
        WorkResolution::Target(agent_work) => {
            let chosen_model = if agent_work.target.driver
                == opensecond_core::compute::DriverKind::Acp
                && let Some(level) = asked_effort.as_deref()
            {
                let acp_models = runners.engines(machine).acp_models;
                opensecond_core::providers::models::acp_model_at(
                    &agent_work.target.model,
                    Some(level),
                    &acp_models,
                )
            } else {
                agent_work.target.model.clone()
            };
            out.model = Some(chosen_model.clone());
            out.account = agent_work.account();
            out.effort = asked_effort.or_else(|| agent_work.effort());
            if agent_work.strict_provider {
                let mut directive_work = agent_work;
                directive_work.target.model = chosen_model;
                out.compute_directive = Some(compute.directive_for_work(
                    task_space,
                    task.get(),
                    opensecond_core::compute::WorkerProfile::Coding,
                    &directive_work,
                ));
            }
        }
        WorkResolution::LockedDriver { driver } => {
            if driver == opensecond_core::compute::DriverKind::Acp
                && !runners.runs_acp(machine).await
            {
                return Ok(Err(format!(
                    "Not started: agent `{agent}` is locked to provider `acp`, which is not available on `{machine}`."
                )));
            }
        }
        WorkResolution::PolicyDefault => {}
    }
    Ok(Ok(out))
}

/// What the runner is asked for `thread_start`'s `worktree`: `true` for one of its own, a branch
/// name for that branch, anything else for none.
pub(super) fn worktree_of(worktree: Option<Value>) -> Option<Value> {
    match worktree {
        Some(Value::Bool(true)) => Some(Value::Bool(true)),
        Some(Value::String(word)) if word.trim().eq_ignore_ascii_case("true") => {
            Some(Value::Bool(true))
        }
        Some(Value::String(word)) if word.trim().eq_ignore_ascii_case("false") => None,
        Some(Value::String(branch)) if !branch.is_empty() => Some(json!({ "branch": branch })),
        _ => None,
    }
}

/// Links the session `id` on `machine`, just opened, to `task` and opens its running turn
/// right away so live state and SSE updates reflect it before the runner's first event arrives.
pub(super) async fn link_now(
    ctx: &ToolContext,
    task: TaskId,
    id: &str,
    machine: &str,
    ask_preview: &str,
) -> Result<(), ToolError> {
    let tasks = ctx.app.tasks();
    tasks
        .link_session(&[task], id, machine)
        .await
        .map_err(ToolError::failed)?;
    let asked_ref = (!ask_preview.is_empty()).then_some(ask_preview);
    tasks
        .session_turn(
            task,
            machine,
            id,
            crate::services::tasks::SessionTurn::Running { asked: asked_ref },
            false,
        )
        .await
        .map_err(ToolError::failed)?;
    Ok(())
}

/// The task `thread_start`'s `task_id` names; on a server that keeps plans, refused (why, in
/// words) when the session's title or brief is for another task (its parent's key counts as
/// its own): its turns would be runs of the wrong one ([`task_session::brief_names_other`]).
async fn named_task(
    ctx: &ToolContext,
    plans: bool,
    task: i64,
    title: &str,
    brief: &str,
) -> Result<Result<TaskId, String>, ToolError> {
    let task = TaskId::new(task);
    if !plans {
        return Ok(Ok(task));
    }
    let parent = ctx
        .app
        .tasks()
        .parent_of(task)
        .await
        .map_err(ToolError::failed)?;
    Ok(
        match task_session::brief_names_other(task, parent, title, brief) {
            Some(other) => Err(format!(
                "Not started: {}",
                task_session::wrong_task(task, other)
            )),
            None => Ok(task),
        },
    )
}

/// Marks `task`, made for the session `thread_start` just started, as made for it; with no
/// session started, puts it away.
async fn made_for(
    ctx: &ToolContext,
    task: TaskId,
    started: &Result<crate::services::runners::Opened, crate::services::runners::SessionError>,
) -> Result<(), ToolError> {
    match started {
        Ok(opened) => ctx
            .app
            .tasks()
            .made_for_session(task, &opened.id)
            .await
            .map_err(ToolError::failed),
        Err(error) => {
            ctx.app.runners().not_started(task, error).await;
            Ok(())
        }
    }
}

/// `thread_start`'s answer for the session `opened` on `machine`, titled `title`, working for
/// `work`; the activity log says it started.
async fn started_line(
    ctx: &ToolContext,
    machine: &str,
    title: &str,
    opened: &crate::services::runners::Opened,
    work: Work,
) -> Result<ToolOutput, ToolError> {
    let runners = ctx.app.runners();
    let account = runners
        .account_name(machine, opened.account.as_deref())
        .await
        .map_err(ToolError::failed)?
        .unwrap_or_else(|| "null".to_owned());
    let model = opened
        .model
        .as_deref()
        .map_or_default(|model| format!(", {model}"));
    let branch = opened
        .branch
        .as_deref()
        .filter(|branch| !branch.is_empty())
        .map_or_default(|branch| format!(" on branch {branch}"));
    let place = runners.place(machine);
    if let Err(error) = ctx
        .app
        .activity()
        .note(format!("Started a session on the {place}: \"{title}\""))
        .await
    {
        tracing::warn!(%error, "an activity line could not be written");
    }
    let task = match work {
        Work::Named(_) => String::new(),
        Work::Inherited(task) => format!(" It works for {}, its parent's task.", task.key()),
        Work::Made(task) => format!(" It works for {}, a task made for it.", task.key()),
    };
    Ok(ToolOutput::text(format!(
        "Session {} started on the runner on the {place} ({account}{model}) in {}{branch}, \
         followed. The user can read it and reply in the app.{task}",
        opened.id,
        opened.cwd.as_deref().unwrap_or_default()
    )))
}

/// The task a session `thread_start` starts works for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    /// The one the call named.
    Named(TaskId),
    /// Its parent session's (the first, when it has several: the session is linked to each
    /// when its runner first reports it).
    Inherited(TaskId),
    /// One made for it now.
    Made(TaskId),
}

impl Work {
    /// The task, as its brief names it.
    fn task(self) -> TaskId {
        match self {
            Self::Named(task) | Self::Inherited(task) | Self::Made(task) => task,
        }
    }
}

/// The task a session started with no task named works for: its parent session's, else a new
/// one made for it, the assistant's, titled from its title (else its brief; else after
/// `place`, where it runs).
async fn work_for(
    ctx: &ToolContext,
    parent: Option<&str>,
    title: &str,
    message: &str,
    place: &str,
) -> Result<Work, ToolError> {
    let tasks = ctx.app.tasks();
    if let Some(parent) = parent
        && let Some(task) = tasks
            .session_tasks(parent)
            .await
            .map_err(ToolError::failed)?
            .first()
    {
        return Ok(Work::Inherited(*task));
    }
    let title = Some(title.trim())
        .filter(|title| !title.is_empty() && title.chars().count() <= task_session::TITLE_MAX)
        .map(str::to_owned)
        .or_else(|| task_session::title_from(title))
        .or_else(|| task_session::title_from(message))
        .unwrap_or_else(|| task_session::session_title("", place));
    let made = tasks
        .make_session_task(SessionTask {
            title,
            owner: Owner::Assistant,
            why: task_session::MADE_FOR_SESSION.to_owned(),
            session: None,
        })
        .await
        .map_err(ToolError::failed)?;
    Ok(Work::Made(made.id))
}

/// A work session's brief: `message`, and on a server that keeps plans, what the session is
/// asked about its Thread's plan.
pub(super) async fn brief_for(ctx: &ToolContext, task: TaskId, message: String) -> String {
    if ctx.app.task_plans() {
        let handle = match ctx.app.rooms().store().of_task(task).await {
            Ok(Some(room)) => format!("thread-{}", room.id.get()),
            _ => task.key(),
        };
        format!(
            "{message}\n\n{}",
            crate::services::tasks::session_rule(&handle)
        )
    } else {
        message
    }
}

/// The efforts a session takes.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// `effort` is one of [`EFFORTS`], when given.
#[expect(
    clippy::ref_option,
    clippy::trivially_copy_pass_by_ref,
    reason = "garde's signature for a custom rule"
)]
fn effort_word(effort: &Option<String>, _context: &()) -> garde::Result {
    match effort {
        Some(word) if !EFFORTS.contains(&word.as_str()) => {
            Err(garde::Error::new("not low, medium, high, xhigh or max"))
        }
        _ => Ok(()),
    }
}

/// Whether a JSON value is truthy, as JavaScript reads it.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    reg.register_room_eager(ThreadStart, &[]);
    reg.register_room_eager(Machines, &[]);
    reg.register_room_eager(AssistantAccount, &[]);
    reg.register_room_lazy(SessionRead, &[]);
    reg.register_room_lazy(SessionSend, &[]);
    reg.register_room_lazy(SessionSendFile, &[]);
    reg.register_room_lazy(SessionStop, &[]);
    reg.register_room_lazy(SessionMove, &[]);
}
