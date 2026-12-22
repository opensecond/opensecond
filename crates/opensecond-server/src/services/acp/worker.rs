//! A worker's run on an agent that speaks the Agent Client Protocol (ACP), in place of the
//! agent CLI's ([`crate::services::claude::worker`]): [`AcpWorkerSession`].
//!
//! - **The same worker.** Its session gets the worker's rules appended to the agent's own
//!   system prompt, and the server's worker endpoint (`POST /mcp/worker`, its tools act on its
//!   own task) with its task's token and the flat-schemas header, sent over the protocol
//!   (never on a command line or in a file). Its brief is the session's one prompt; the run
//!   ends with that prompt's end.
//! - **The same steps.** What it does is written as the agent CLI's stream-json lines (an
//!   `init` with its session, its words, each tool call and what came of it, a `result`), so
//!   the task's turn file, its steps in the apps and its live status read it as they read the
//!   CLI's. Its session's id is kept as `acp:<id>` ([`SESSION_PREFIX`]): a follow-up run (the
//!   owner's answer, a new brief) resumes it (`session/resume`), and a session of the other
//!   engine is never handed to this one.
//! - **The same gate.** The agent runs with its own permission prompts on (the configured
//!   arguments' `--dangerously-skip-permissions` is dropped), and each `session/request_permission`
//!   is answered by the server's rules for workers ([`verdict`]): the outward commands of
//!   [`DENY`] refused outright unless the owner's words cover them, each shell command then
//!   through the gate ([`WorkerGate`], as `POST /ultra/gate` answers the agent CLI's hook) when
//!   it has to be, and only the server's own MCP tools from outside the agent. A configured
//!   agent's file tools go through the gate path by path, which keeps them to the agent's
//!   folders.
//! - **Stopping.** A stopped run sends `session/cancel` and gives the agent a moment to end
//!   its turn before its process group is ended.
//!
//! What the protocol leaves out: a permission's answer carries no reason, and the agent this
//! was built against ends its turn at a refused step. So the reason is written to the run's
//! steps, and when a turn ends with steps held back the same session is sent what was held
//! back and why, to carry on with the rest (a few times a run at most). And an agent asks only about the steps it wants to ask about
//! (the ACP agent this was built against asks before every shell command and before files
//! outside its workspace, never before files in its workspace or the temporary folder, or
//! before reading the web). So a configured agent's task, whose files must stay in its own
//! folders, and an ultra run, whose lead's sub-agents are counted from the CLI's stream, run
//! on the agent CLI.

use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_acp::{Client, Event, Events, PendingPrompt, PromptAnswer, StopReason, text_block};
use opensecond_core::providers::{AcpModelError, is_invalid_argument_error, is_not_found_error};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::wire;
use crate::services::claude::worker::{AgentWorker, DENY, WORKER_RULES};
use crate::services::claude::{CliPipes, CliSpawner, Launch, SpawnError};

/// What a kept session id of an ACP worker starts with.
pub const SESSION_PREFIX: &str = "acp:";

/// The argument that answers every permission request inside the agent: never a worker's.
pub const SKIP_PERMISSIONS: &str = "--dangerously-skip-permissions";

/// How long the agent gets to start the session (initialize, then resume or new, the model).
const START_WITHIN: Duration = Duration::from_secs(120);

/// How long a step waits for the gate before it is refused (as the CLI's hook does).
const GATE_WITHIN: Duration = Duration::from_secs(50);

/// How long a stopped run waits for the agent to end its turn before it is ended.
const CANCEL_GRACE: Duration = Duration::from_secs(10);

/// The most characters of a tool's result kept in the run's steps.
const RESULT_CHARS: usize = 4000;

/// The most follow-up prompts a run sends to say what was held back.
const FOLLOW_UPS: usize = 3;

/// What the gate says when it can't be asked in time.
const GATE_DOWN: &str = "The server didn't answer the gate; wait a minute and try again.";

/// The agent's request for a step's permission.
const PERMISSION: &str = "session/request_permission";

/// What an ACP worker is told about refusals, after [`WORKER_RULES`].
const ACP_RULES: &str = "A tool call the server refuses fails with no reason given: it was \
held back (an outward step waits for the owner's OK, which the server asks them for itself; a \
tool or folder that isn't yours). Don't retry it or work around it: carry on with the rest, \
and say in task_note what was held back.";

/// The agent's own tools that only plan or report, run without asking the gate.
const PLANNING: [&str; 4] = [
    "exit_plan_mode",
    "update_steps",
    "task_boundary",
    "notify_user",
];

/// The session id an ACP worker's kept `session` names, when it is one.
#[must_use]
pub fn acp_session(kept: &str) -> Option<&str> {
    kept.strip_prefix(SESSION_PREFIX)
        .filter(|id| !id.is_empty())
}

/// How workers run on the ACP agent.
#[derive(Clone, Debug)]
pub struct AcpWorkerConfig {
    /// Its program (`agy`, or a path).
    pub command: PathBuf,
    /// Its arguments ([`SKIP_PERMISSIONS`] among them is left out).
    pub args: Vec<String>,
    /// The ACP agent's models (the first is the default for a task on it that names none).
    pub models: Vec<String>,
    /// The model workers run on when their task names none and no setting chooses: one of
    /// [`Self::models`] when workers run on the ACP agent by default.
    pub worker_model: Option<String>,
    /// The worker endpoint, as the agent reaches it.
    pub mcp_url: String,
    /// Where workers run when their task names no folder; the server's when none.
    pub workdir: Option<PathBuf>,
    /// The workers' permission mode (as the agent CLI's): `bypassPermissions` lets every step
    /// the gate lets through run; any other refuses the agent's steps that ask, but its shell
    /// commands' gate and the server's tools.
    pub permission_mode: Option<String>,
}

impl AcpWorkerConfig {
    /// Whether `model` is the ACP agent's: one of its models, or one of the ACP driver's
    /// families ([`crate::services::providers::runs_on_acp`]).
    #[must_use]
    pub fn runs(&self, model: &str) -> bool {
        crate::services::providers::runs_on_acp(model, &self.models)
    }

    /// Whether the permission mode lets through the steps the gate does.
    #[must_use]
    pub fn open(&self) -> bool {
        crate::services::agent_permissions::resolve(
            &opensecond_api::agent_permissions::AgentPermissionMode::Full,
            self.permission_mode.as_deref(),
        )
        .allows_all()
    }

    /// What the agent runs with for a worker in `folder`: the configured arguments, without
    /// [`SKIP_PERMISSIONS`], and the task's folder in its workspace.
    #[must_use]
    pub fn launch(&self, folder: &std::path::Path) -> Launch {
        let mut args: Vec<String> = self
            .args
            .iter()
            .filter(|arg| arg.as_str() != SKIP_PERMISSIONS)
            .cloned()
            .collect();
        args.push(format!("--add-dir={}", folder.display()));
        Launch {
            program: self.command.clone(),
            args,
            env: Vec::new(),
            env_remove: vec!["CLAUDECODE".to_owned()],
            env_remove_prefixed: Vec::new(),
            cwd: self.workdir.clone(),
            bridge: None,
        }
    }
}

/// The ACP agent the server's workers can run on, and what starts it.
#[derive(Clone)]
pub struct AcpWorkers {
    /// What starts the agent.
    pub spawner: Arc<dyn CliSpawner>,
    /// How it runs.
    pub config: AcpWorkerConfig,
}

impl fmt::Debug for AcpWorkers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcpWorkers")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// The server's rules a worker's steps go by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpPolicy {
    /// Its outward commands are refused, and each shell command goes through the gate.
    pub deny_outward: bool,
    /// On a configured agent's task: only the file tools (and the shell when its agent allows
    /// one), each through the gate.
    pub agent: Option<AgentWorker>,
    /// The permission mode lets through what the gate does ([`AcpWorkerConfig::open`]).
    pub open: bool,
}

/// The gate before a worker's step: the server's answer to a hook input (`tool_name`,
/// `tool_input`, `tool_use_id`, `cwd`), as `POST /ultra/gate` gives it to the agent CLI.
pub trait WorkerGate: Send + Sync + fmt::Debug {
    /// None lets the step run; otherwise why not.
    fn check(&self, hook: Value) -> BoxFuture<'_, Option<String>>;
}

/// What the server says to a step the agent asks about.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// It runs.
    Allow,
    /// It doesn't, and why.
    Refuse(String),
    /// It runs if the gate lets each of these hook inputs through.
    Gate(Vec<Value>),
}

/// A step the agent asks about, as the server's rules see it.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// One of the server's own MCP tools.
    Own,
    /// Another MCP server's tool.
    Foreign(String),
    /// A shell command, and where it runs when it says.
    Shell {
        command: String,
        cwd: Option<String>,
    },
    /// A file tool, as the agent CLI's would be named (`Read`, `Grep`, `Write`, `Edit`), on
    /// these paths.
    Files {
        tool: &'static str,
        paths: Vec<String>,
    },
    /// The agent planning or reporting.
    Planning,
    /// Anything else (the web, a sub-agent, a browser), by its name.
    Other(String),
}

/// The step `call` (a permission request's `toolCall`) is.
fn step_of(call: &Value) -> Step {
    let name = call.get("name").and_then(Value::as_str).unwrap_or_default();
    let kind = call.get("kind").and_then(Value::as_str).unwrap_or_default();
    let input = raw_input(call);
    let server = opensecond_api::mcp::SERVER_NAME;
    if name.starts_with(&format!("mcp_{server}_")) || name.starts_with(&format!("mcp__{server}__"))
    {
        return Step::Own;
    }
    if name.starts_with("mcp_") {
        return Step::Foreign(name.to_owned());
    }
    if PLANNING.contains(&name) || kind == "think" {
        return Step::Planning;
    }
    let field = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| input.get(*key).and_then(Value::as_str))
            .map(str::to_owned)
    };
    if kind == "execute" || name == "run_command" {
        let command = field(&["CommandLine", "command", "Command", "cmd"])
            .or_else(|| call.get("title").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default();
        return Step::Shell {
            command,
            cwd: field(&["Cwd", "cwd"]),
        };
    }
    let tool = match (kind, name) {
        ("read", _) | (_, "read_file" | "view_file" | "list_dir") => "Read",
        ("search", _) | (_, "grep_search" | "find_by_name") => "Grep",
        ("edit" | "delete" | "move", _) | (_, "edit_file" | "replace_file_content") => "Edit",
        (_, "write_file" | "write_to_file") => "Write",
        _ => return Step::Other(if name.is_empty() { kind } else { name }.to_owned()),
    };
    let mut paths: Vec<String> = call
        .get("locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|location| location.get("path").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    for key in [
        "Path",
        "AbsolutePath",
        "DirectoryPath",
        "SearchPath",
        "TargetFile",
        "path",
        "file_path",
    ] {
        if let Some(path) = input.get(key).and_then(Value::as_str)
            && !paths.iter().any(|known| known == path)
        {
            paths.push(path.to_owned());
        }
    }
    Step::Files { tool, paths }
}

/// A tool call's input as the agent gives it.
fn raw_input(call: &Value) -> Value {
    call.get("rawInput")
        .or_else(|| call.get("args"))
        .cloned()
        .unwrap_or(Value::Null)
}

/// The first of [`DENY`]'s outward commands `command` runs, in any of its parts (`a && b`,
/// `a; b`, `a | b`, `$(a)`), past a leading `sudo`, `env` or variable.
#[must_use]
pub fn outward_denied(command: &str) -> Option<&'static str> {
    command
        .split(['\n', ';', '|', '&', '(', ')', '`', '{', '}'])
        .find_map(|part| {
            let words: Vec<&str> = part
                .split_whitespace()
                .skip_while(|word| {
                    matches!(
                        *word,
                        "sudo" | "env" | "command" | "exec" | "nohup" | "time"
                    ) || (word.contains('=') && !word.starts_with('-'))
                })
                .collect();
            let said = words.join(" ");
            DENY.iter().copied().find(|denied| {
                said == *denied
                    || said
                        .strip_prefix(denied)
                        .is_some_and(|rest| rest.starts_with(' '))
            })
        })
}

/// What the server says to `call` (a permission request's `toolCall`) under `policy`, the
/// session working in `cwd`.
#[must_use]
pub fn verdict(policy: &AcpPolicy, call: &Value, cwd: &str) -> Verdict {
    let id = call
        .get("toolCallId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let hook = |tool: &str, input: Value, at: Option<&str>| {
        json!({
            "tool_name": tool,
            "tool_input": input,
            "tool_use_id": id,
            "cwd": at.unwrap_or(cwd),
        })
    };
    match step_of(call) {
        Step::Own | Step::Planning => Verdict::Allow,
        Step::Foreign(name) => Verdict::Refuse(format!(
            "{name} is another server's tool: a worker has only its own server's."
        )),
        Step::Shell { command, cwd: at } => {
            if policy.agent.is_some_and(|agent| !agent.shell) {
                return Verdict::Refuse("This agent's workers run no shell commands.".to_owned());
            }
            if policy.deny_outward
                && policy.agent.is_none()
                && let Some(denied) = outward_denied(&command)
            {
                return Verdict::Refuse(format!(
                    "`{denied}` is an outward step this task's request doesn't cover: prepare \
                     it and ask with task_ask."
                ));
            }
            if policy.agent.is_none() && !policy.open {
                return Verdict::Refuse(
                    "This server's workers run no shell commands that have to ask.".to_owned(),
                );
            }
            if policy.agent.is_some() || policy.deny_outward {
                Verdict::Gate(vec![hook(
                    "Bash",
                    json!({ "command": command }),
                    at.as_deref(),
                )])
            } else {
                Verdict::Allow
            }
        }
        Step::Files { tool, paths } => {
            if policy.agent.is_none() {
                return if policy.open {
                    Verdict::Allow
                } else {
                    Verdict::Refuse(format!(
                        "This server's workers don't use {tool} where it has to ask."
                    ))
                };
            }
            if paths.is_empty() {
                return Verdict::Refuse(format!(
                    "{tool} names no file: an agent's worker works only in its own folders."
                ));
            }
            Verdict::Gate(
                paths
                    .into_iter()
                    .map(|path| {
                        let input = if tool == "Grep" {
                            json!({ "pattern": ".", "path": path })
                        } else {
                            json!({ "file_path": path })
                        };
                        hook(tool, input, None)
                    })
                    .collect(),
            )
        }
        Step::Other(name) => {
            if policy.agent.is_none() && policy.open {
                Verdict::Allow
            } else {
                Verdict::Refuse(format!("{name} is not a tool this worker runs."))
            }
        }
    }
}

/// One worker run to start on the ACP agent.
#[derive(Clone, Debug)]
pub struct AcpRun {
    /// The brief: the session's prompt.
    pub brief: String,
    /// The ACP session to resume (its id, without [`SESSION_PREFIX`]).
    pub resume: Option<String>,
    /// The model; the agent's default when none.
    pub model: Option<String>,
    /// The task's folder.
    pub folder: PathBuf,
    /// The worker's token for the worker endpoint.
    pub token: String,
    /// The rules its steps go by.
    pub policy: AcpPolicy,
}

/// A worker's run on the ACP agent: its steps as the agent CLI's stream-json lines, written by
/// a task of its own that drives the agent.
pub struct AcpWorkerSession {
    /// The run's lines as they are written; they end with the run.
    lines: mpsc::UnboundedReceiver<String>,
    /// Cancelled to stop the run's turn.
    stop: CancellationToken,
    /// The task driving the agent.
    driver: Option<JoinHandle<()>>,
    /// The agent's process: closing them stops it.
    pipes: Option<CliPipes>,
}

impl fmt::Debug for AcpWorkerSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcpWorkerSession")
            .field("stopped", &self.stop.is_cancelled())
            .finish_non_exhaustive()
    }
}

impl Drop for AcpWorkerSession {
    fn drop(&mut self) {
        if let Some(driver) = self.driver.take() {
            driver.abort();
        }
    }
}

impl AcpWorkerSession {
    /// Starts the agent for `run` on `workers`, its steps asked of `gate`; the session itself
    /// starts on a task of its own, its lines read with [`Self::line`].
    ///
    /// # Errors
    ///
    /// [`SpawnError`] when the agent could not start.
    pub fn start(
        workers: &AcpWorkers,
        run: AcpRun,
        gate: Arc<dyn WorkerGate>,
    ) -> Result<Self, SpawnError> {
        let launch = workers.config.launch(&run.folder);
        let cwd = launch
            .cwd
            .as_ref()
            .map_or_else(|| ".".to_owned(), |dir| dir.display().to_string());
        let mut pipes = workers.spawner.spawn(&launch)?;
        let (client, events) = wire::connect(&mut pipes);
        let (out, lines) = mpsc::unbounded_channel();
        let stop = CancellationToken::new();
        let base_brief = run.brief.clone();
        let driver = Driver {
            client,
            events,
            out,
            run,
            base_brief,
            mcp_url: workers.config.mcp_url.clone(),
            cwd,
            gate,
            session: None,
            text: String::new(),
            answer: String::new(),
            last_model_error: None,
            resumed_kept: false,
            retried_not_found: false,
            retried_invalid_argument: false,
            open_calls: HashSet::new(),
            held: Vec::new(),
            follow_ups: 0,
        };
        let driver = tokio::spawn(driver.drive(stop.clone()));
        Ok(Self {
            lines,
            stop,
            driver: Some(driver),
            pipes: Some(pipes),
        })
    }

    /// The next line of its run, as the agent CLI's stream-json; none once it has ended. A
    /// permission it asks for is answered as it comes.
    pub async fn line(&mut self) -> Option<String> {
        self.lines.recv().await
    }

    /// Stops it: a turn under way is cancelled and given a few seconds to end, then the
    /// agent's process group is ended. Resolves once it has exited.
    pub async fn close(mut self) {
        self.stop.cancel();
        if let Some(driver) = self.driver.take()
            && let Err(error) = driver.await
        {
            tracing::debug!(%error, "the ACP worker's run ended badly");
        }
        if let Some(pipes) = self.pipes.take() {
            pipes.close().await;
        }
    }
}

/// How a turn ended.
enum TurnEnd {
    /// The agent answered the prompt, or why it couldn't.
    Answered(Result<PromptAnswer, String>),
    /// The run was stopped.
    Stopped,
}

/// The agent's own words for a failure, else the failure's.
fn words(error: &opensecond_acp::Error) -> String {
    error
        .rpc_message()
        .map_or_else(|| error.to_string(), str::to_owned)
}

/// Why a request failed, in a few words: the agent stopped answering (it ended, or isn't
/// taking input), else `refused` with its own words.
fn said(error: &opensecond_acp::Error, refused: impl FnOnce(&str) -> String) -> String {
    match error {
        e if e.is_ended() => "it stopped answering".to_owned(),
        opensecond_acp::Error::Io(_) | opensecond_acp::Error::Timeout { .. } => {
            "it stopped answering".to_owned()
        }
        e => refused(&words(e)),
    }
}

/// The run on its own task: the session started, the brief sent, the agent's updates written
/// as the CLI's lines and its permission requests answered by the server's rules.
struct Driver {
    client: Client,
    events: Events,
    /// Where the run's lines go.
    out: mpsc::UnboundedSender<String>,
    run: AcpRun,
    base_brief: String,
    mcp_url: String,
    cwd: String,
    gate: Arc<dyn WorkerGate>,
    session: Option<String>,
    /// The words since the last tool call.
    text: String,
    /// The last words written: the run's answer.
    answer: String,
    /// Parsed inline ACP error on the turn's last line, if any.
    last_model_error: Option<AcpModelError>,
    /// Whether the session was resumed from a kept session id.
    resumed_kept: bool,
    /// Whether this run has already retried once after a `NOT_FOUND (404)` failure.
    retried_not_found: bool,
    /// Whether this run has already retried once after an `INVALID_ARGUMENT (400)` failure.
    retried_invalid_argument: bool,
    /// The tool calls whose end has not been written.
    open_calls: HashSet<String>,
    /// The steps held back in the turn under way: what each was and why.
    held: Vec<String>,
    /// The follow-up prompts sent so far.
    follow_ups: usize,
}

impl Driver {
    /// Runs the session to its end, or until `stop`.
    async fn drive(mut self, stop: CancellationToken) {
        let started = tokio::select! {
            () = stop.cancelled() => return,
            started = tokio::time::timeout(START_WITHIN, self.open()) => started,
        };
        match started {
            Ok(Ok(())) => {}
            Ok(Err(why)) => return self.fail(&why),
            Err(_) => return self.fail("it didn't start in time"),
        }
        loop {
            match self.turn(&stop).await {
                TurnEnd::Answered(Ok(done)) => {
                    if let Some(err) = self.last_model_error.take() {
                        if err.is_not_found() && !self.retried_not_found {
                            self.retried_not_found = true;
                            self.resumed_kept = false;
                            if self.recover_fresh(&stop, "NOT_FOUND (404)").await {
                                continue;
                            }
                            return;
                        }
                        if err.is_invalid_argument()
                            && self.resumed_kept
                            && !self.retried_invalid_argument
                        {
                            self.retried_invalid_argument = true;
                            self.resumed_kept = false;
                            if self.recover_fresh(&stop, "INVALID_ARGUMENT (400)").await {
                                continue;
                            }
                            return;
                        }
                        return self.fail(&err.to_string());
                    }
                    if done.stop_reason == StopReason::EndTurn
                        && !self.held.is_empty()
                        && self.follow_ups < FOLLOW_UPS
                    {
                        self.follow_up();
                    } else {
                        return self.end(&done);
                    }
                }
                TurnEnd::Answered(Err(why)) => {
                    if is_not_found_error(&why) && !self.retried_not_found {
                        self.retried_not_found = true;
                        self.resumed_kept = false;
                        if self.recover_fresh(&stop, "NOT_FOUND (404)").await {
                            continue;
                        }
                        return;
                    }
                    if is_invalid_argument_error(&why)
                        && self.resumed_kept
                        && !self.retried_invalid_argument
                    {
                        self.retried_invalid_argument = true;
                        self.resumed_kept = false;
                        if self.recover_fresh(&stop, "INVALID_ARGUMENT (400)").await {
                            continue;
                        }
                        return;
                    }
                    return self.fail(&why);
                }
                TurnEnd::Stopped => return,
            }
        }
    }

    async fn recover_fresh(&mut self, stop: &CancellationToken, reason: &str) -> bool {
        let reopened = tokio::select! {
            () = stop.cancelled() => return false,
            reopened = tokio::time::timeout(START_WITHIN, self.open_fresh(reason)) => reopened,
        };
        match reopened {
            Ok(Ok(())) => true,
            Ok(Err(why)) => {
                self.fail(&why);
                false
            }
            Err(_) => {
                self.fail("it didn't start in time");
                false
            }
        }
    }

    /// Writes one of the run's lines.
    fn push(&self, line: String) {
        if self.out.send(line).is_err() {
            tracing::debug!("a line of an ACP worker's run had no reader");
        }
    }

    fn worker_session_params(&self) -> opensecond_acp::SessionParams {
        wire::session_params(
            &self.cwd,
            &self.mcp_url,
            Some(&self.run.token),
            &format!("{WORKER_RULES}\n\n{ACP_RULES}"),
        )
    }

    fn emit_init(&self, id: &str) {
        self.push(
            json!({
                "type": "system",
                "subtype": "init",
                "session_id": format!("{SESSION_PREFIX}{id}"),
                "model": self.run.model,
                "engine": "acp",
            })
            .to_string(),
        );
    }

    async fn open_fresh(&mut self, reason: &str) -> Result<(), String> {
        self.session = None;
        let params = self.worker_session_params();
        let id = match self.client.new_session(&params).await {
            Ok(made) => made.id,
            Err(opensecond_acp::Error::Protocol(_)) => {
                return Err("it gave no session id".to_owned());
            }
            Err(e) => return Err(said(&e, |w| format!("it couldn't open a session ({w})"))),
        };
        if let Some(model) = &self.run.model {
            self.client
                .set_model(&id, model)
                .await
                .map_err(|e| said(&e, |w| format!("it couldn't run on {model} ({w})")))?;
        }
        self.text.clear();
        self.answer.clear();
        self.last_model_error = None;
        self.open_calls.clear();
        self.held.clear();
        self.session = Some(id.clone());
        self.emit_init(&id);
        self.run.brief = format!(
            "(Your earlier ACP session hit {reason} and was reset to a fresh session. \
             Read your task with the task tool and inspect current workspace state before continuing \
             so completed edits or side effects are not repeated.)\n\n{}",
            self.base_brief
        );
        Ok(())
    }

    /// Starts the session: initialized, the kept one resumed or a new one, on its model.
    async fn open(&mut self) -> Result<(), String> {
        self.client
            .initialize()
            .await
            .map_err(|e| said(&e, |w| format!("it couldn't start ({w})")))?;
        let params = self.worker_session_params();
        let mut id = None;
        let mut resumed = false;
        if let Some(kept) = self.run.resume.clone() {
            match self.client.resume_session(&kept, &params).await {
                Ok(_) => {
                    id = Some(kept);
                    resumed = true;
                }
                Err(e) if e.rpc_message().is_some() => {
                    let message = words(&e);
                    tracing::info!(%message, "the ACP worker's session wasn't resumed: a new one");
                    self.run.brief = format!(
                        "(Your earlier session couldn't be resumed: read your task with the task \
                         tool first.)\n\n{}",
                        self.run.brief
                    );
                }
                Err(e) => return Err(said(&e, |w| format!("it couldn't open a session ({w})"))),
            }
        }
        let mut id = match id {
            Some(id) => id,
            None => match self.client.new_session(&params).await {
                Ok(made) => made.id,
                Err(opensecond_acp::Error::Protocol(_)) => {
                    return Err("it gave no session id".to_owned());
                }
                Err(e) => return Err(said(&e, |w| format!("it couldn't open a session ({w})"))),
            },
        };
        if let Some(model) = &self.run.model
            && let Err(e) = self.client.set_model(&id, model).await
        {
            if resumed && is_not_found_error(&words(&e)) {
                tracing::info!(
                    "the resumed ACP worker failed set_model with NOT_FOUND: opening a fresh session"
                );
                id = match self.client.new_session(&params).await {
                    Ok(made) => made.id,
                    Err(opensecond_acp::Error::Protocol(_)) => {
                        return Err("it gave no session id".to_owned());
                    }
                    Err(err) => {
                        return Err(said(&err, |w| format!("it couldn't open a session ({w})")));
                    }
                };
                self.client
                    .set_model(&id, model)
                    .await
                    .map_err(|err| said(&err, |w| format!("it couldn't run on {model} ({w})")))?;
                resumed = false;
                self.run.brief = format!(
                    "(Your earlier session couldn't be resumed: read your task with the task \
                     tool first.)\n\n{}",
                    self.run.brief
                );
            } else {
                return Err(said(&e, |w| format!("it couldn't run on {model} ({w})")));
            }
        }
        self.emit_init(&id);
        self.resumed_kept = resumed;
        self.session = Some(id);
        Ok(())
    }

    /// Sends the brief and reads the session until the prompt's end, or until `stop`.
    async fn turn(&mut self, stop: &CancellationToken) -> TurnEnd {
        self.last_model_error = None;
        let Some(id) = self.session.clone() else {
            return TurnEnd::Answered(Err("it gave no session id".to_owned()));
        };
        let prompt = vec![text_block(&self.run.brief)];
        let mut answer = match self.client.send_prompt(&id, prompt).await {
            Ok(answer) => answer,
            Err(e) => return TurnEnd::Answered(Err(said(&e, str::to_owned))),
        };
        // Once the agent's events end, only the prompt's answer (its failure) is left.
        let mut listening = true;
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => {
                    self.cancel(&id, answer).await;
                    return TurnEnd::Stopped;
                }
                event = self.events.recv(), if listening => match event {
                    Some(event) => self.on_event(event, stop).await,
                    None => listening = false,
                },
                done = &mut answer => {
                    // What the agent sent before its answer is read first.
                    while let Ok(event) = self.events.try_recv() {
                        self.on_event(event, stop).await;
                    }
                    self.flush();
                    return TurnEnd::Answered(done.map_err(|e| said(&e, str::to_owned)));
                }
            }
        }
    }

    /// Stops session `id`'s turn: `session/cancel`, then a few seconds for the agent to end
    /// it, every step it asks about meanwhile refused.
    async fn cancel(&mut self, id: &str, mut answer: PendingPrompt) {
        if let Err(error) = self.client.cancel(id).await {
            tracing::debug!(%error, "the ACP worker was gone when its run was stopped");
            return;
        }
        let ended = tokio::time::timeout(CANCEL_GRACE, async {
            loop {
                tokio::select! {
                    biased;
                    _ = &mut answer => return,
                    event = self.events.recv() => match event {
                        Some(Event::Request(r)) if r.method() == PERMISSION => {
                            wire::answer_permission(r, false).await;
                        }
                        Some(Event::Request(r)) => wire::not_offered(r).await,
                        Some(_) => {}
                        None => {
                            drop((&mut answer).await);
                            return;
                        }
                    },
                }
            }
        })
        .await;
        if ended.is_err() {
            tracing::info!(session = %id, "the ACP worker didn't end its stopped turn in time");
        }
    }

    /// Takes one thing the agent sent on its own.
    async fn on_event(&mut self, event: Event, stop: &CancellationToken) {
        match event {
            Event::Update { update, .. } => self.update(&update),
            Event::Request(request) if request.method() == PERMISSION => {
                let params = request.params().clone();
                let held = tokio::select! {
                    held = self.decide(&params) => held,
                    () = stop.cancelled() => {
                        wire::answer_permission(request, false).await;
                        return;
                    }
                };
                wire::answer_permission(request, held.is_none()).await;
                if let Some(why) = held {
                    let call = params
                        .pointer("/toolCall/toolCallId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    tracing::info!(%why, "a step of an ACP worker was held back");
                    self.held.push(format!("{}: {why}", step_title(&params)));
                    self.open_calls.remove(&call);
                    self.push(tool_result(&call, &format!("Held back: {why}"), true));
                }
            }
            Event::Request(request) => wire::not_offered(request).await,
            _ => {}
        }
    }

    /// The server's answer to a permission request: none lets it run, otherwise why not.
    async fn decide(&self, params: &Value) -> Option<String> {
        let call = params.get("toolCall").cloned().unwrap_or(Value::Null);
        match verdict(&self.run.policy, &call, &self.cwd) {
            Verdict::Allow => None,
            Verdict::Refuse(why) => Some(why),
            Verdict::Gate(hooks) => {
                for hook in hooks {
                    match tokio::time::timeout(GATE_WITHIN, self.gate.check(hook)).await {
                        Ok(None) => {}
                        Ok(Some(why)) => return Some(why),
                        Err(_) => return Some(GATE_DOWN.to_owned()),
                    }
                }
                None
            }
        }
    }

    /// The turn ended after the server held steps back: the agent ends its turn at a refusal,
    /// without its reason, so the same session is told what was held back and why, to carry
    /// on with the rest.
    fn follow_up(&mut self) {
        let held: Vec<String> = self
            .held
            .drain(..)
            .map(|step| format!("- {step}"))
            .collect();
        self.follow_ups += 1;
        self.run.brief = format!(
            "The server held back these steps, so they didn't run:\n{}\n\nDon't retry them or \
             work around them. Carry on with the rest of your task, then finish with task_done \
             or task_ask (for an outward step, prepare it and ask). If you finished already, \
             stop here.",
            held.join("\n")
        );
    }

    /// The prompt ended (`done`): the run's `result` line.
    fn end(&self, done: &PromptAnswer) {
        let stop = done.stop_reason.as_str();
        let usage = done.raw.get("usage").cloned().unwrap_or(Value::Null);
        let line = if done.stop_reason == StopReason::EndTurn {
            json!({
                "type": "result",
                "subtype": "success",
                "is_error": false,
                "result": self.answer,
                "session_id": self.kept_id(),
                "stop_reason": stop,
                "usage": usage,
            })
        } else {
            let why = match &done.stop_reason {
                StopReason::Cancelled => "it was stopped".to_owned(),
                StopReason::MaxTokens => "it reached its output limit".to_owned(),
                StopReason::MaxTurnRequests => "it reached its limit of steps".to_owned(),
                StopReason::Refusal => "the model refused to carry on".to_owned(),
                other => format!("it stopped ({})", other.as_str()),
            };
            json!({
                "type": "result",
                "subtype": "error_during_execution",
                "is_error": true,
                "errors": [why],
                "session_id": self.kept_id(),
                "stop_reason": stop,
                "usage": usage,
            })
        };
        self.push(line.to_string());
    }

    /// The run fails (`why`, in a few words): its `result` line says so.
    fn fail(&mut self, why: &str) {
        self.flush();
        self.push(
            json!({
                "type": "result",
                "subtype": "error_during_execution",
                "is_error": true,
                "errors": [format!("The ACP agent failed: {why}")],
                "session_id": self.kept_id(),
            })
            .to_string(),
        );
    }

    fn kept_id(&self) -> Value {
        self.session.as_ref().map_or(Value::Null, |id| {
            Value::String(format!("{SESSION_PREFIX}{id}"))
        })
    }

    /// Writes the words since the last tool call as an assistant message, intercepting any
    /// inline ACP model refusal/error on the final line.
    fn flush(&mut self) {
        let words = self.text.trim();
        if !words.is_empty() {
            if let Some((err, before)) = AcpModelError::split_from_text(words) {
                self.last_model_error = Some(err);
                if !before.is_empty() {
                    self.answer.clone_from(&before);
                    self.push(
                        json!({
                            "type": "assistant",
                            "message": { "role": "assistant", "content": [{ "type": "text", "text": before }] },
                            "session_id": self.kept_id(),
                        })
                        .to_string(),
                    );
                }
            } else {
                self.answer = words.to_owned();
                self.last_model_error = None;
                self.push(
                    json!({
                        "type": "assistant",
                        "message": { "role": "assistant", "content": [{ "type": "text", "text": words }] },
                        "session_id": self.kept_id(),
                    })
                    .to_string(),
                );
            }
        }
        self.text.clear();
    }

    /// Takes one `session/update` into the run's lines.
    fn update(&mut self, update: &Value) {
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => {
                if let Some(text) = update
                    .get("content")
                    .filter(|content| content.get("type").and_then(Value::as_str) == Some("text"))
                    .and_then(|content| content.get("text"))
                    .and_then(Value::as_str)
                {
                    self.text.push_str(text);
                }
            }
            Some("tool_call") => {
                self.flush();
                let id = update
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if !self.open_calls.insert(id.clone()) {
                    return;
                }
                let (name, input) = tool_view(update);
                self.push(
                    json!({
                        "type": "assistant",
                        "message": { "role": "assistant", "content": [{
                            "type": "tool_use", "id": id, "name": name, "input": input,
                        }] },
                        "session_id": self.kept_id(),
                    })
                    .to_string(),
                );
                self.finished(update);
            }
            Some("tool_call_update") => self.finished(update),
            _ => {}
        }
    }

    /// A tool call's update: when it ended, what came of it.
    fn finished(&mut self, update: &Value) {
        let status = update.get("status").and_then(Value::as_str);
        if !matches!(status, Some("completed" | "failed")) {
            return;
        }
        let id = update
            .get("toolCallId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if !self.open_calls.remove(&id) {
            return;
        }
        let text = result_text(update);
        self.push(tool_result(&id, &text, status == Some("failed")));
    }
}

/// What a permission request's step is, in a few words: its command, or its title.
fn step_title(params: &Value) -> String {
    let call = params.get("toolCall").unwrap_or(&Value::Null);
    let said = match step_of(call) {
        Step::Shell { command, .. } if !command.is_empty() => command,
        _ => call
            .get("title")
            .or_else(|| call.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("a step")
            .to_owned(),
    };
    format!("`{}`", said.chars().take(200).collect::<String>())
}

/// A tool call's end, as the agent CLI's stream writes it.
fn tool_result(id: &str, text: &str, failed: bool) -> String {
    let text: String = text.chars().take(RESULT_CHARS).collect();
    json!({
        "type": "user",
        "message": { "role": "user", "content": [{
            "type": "tool_result", "tool_use_id": id, "content": text, "is_error": failed,
        }] },
    })
    .to_string()
}

/// What a tool call's update says came of it.
fn result_text(update: &Value) -> String {
    if let Some(output) = update
        .get("rawOutput")
        .and_then(|raw| raw.get("output").or_else(|| raw.get("content")))
        .and_then(Value::as_str)
        .filter(|output| !output.trim().is_empty())
    {
        return output.to_owned();
    }
    update
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.pointer("/content/text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A tool call as the agent CLI's would read, for the run's steps and live status: a shell
/// command is `Bash`, a file tool `Read`, `Grep`, `Write` or `Edit`, the server's own tools
/// `mcp__<server>__<tool>`; any other keeps its name.
fn tool_view(call: &Value) -> (String, Value) {
    let input = raw_input(call);
    let summary = input.get("toolSummary").cloned().unwrap_or(Value::Null);
    let name = call.get("name").and_then(Value::as_str).unwrap_or_default();
    let server = opensecond_api::mcp::SERVER_NAME;
    if let Some(tool) = name.strip_prefix(&format!("mcp_{server}_")) {
        return (format!("mcp__{server}__{tool}"), input);
    }
    match step_of(call) {
        Step::Shell { command, .. } => (
            "Bash".to_owned(),
            json!({ "command": command, "description": summary }),
        ),
        Step::Files { tool, paths } => {
            let path = paths.into_iter().next().unwrap_or_default();
            let input = if tool == "Grep" {
                json!({ "path": path, "description": summary })
            } else {
                json!({ "file_path": path })
            };
            (tool.to_owned(), input)
        }
        _ if name.is_empty() => (
            call.get("title")
                .and_then(Value::as_str)
                .unwrap_or("a tool")
                .to_owned(),
            input,
        ),
        _ => (name.to_owned(), input),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: AcpPolicy = AcpPolicy {
        deny_outward: true,
        agent: None,
        open: true,
    };

    fn shell(command: &str) -> Value {
        json!({
            "toolCallId": "call_1", "name": "run_command", "kind": "execute", "title": command,
            "rawInput": { "CommandLine": command, "toolSummary": "a step" },
        })
    }

    fn file(name: &str, kind: &str, path: &str) -> Value {
        json!({
            "toolCallId": "call_2", "name": name, "kind": kind,
            "locations": [{ "path": path }], "rawInput": { "Path": path },
        })
    }

    #[test]
    fn outward_commands_are_found_in_any_part() {
        assert_eq!(outward_denied("git push origin main"), Some("git push"));
        assert_eq!(outward_denied("cd /x && git push"), Some("git push"));
        assert_eq!(
            outward_denied("echo hi; gh pr merge 3"),
            Some("gh pr merge")
        );
        assert_eq!(
            outward_denied("FOO=1 sudo gh pr create -t x"),
            Some("gh pr create")
        );
        assert_eq!(outward_denied("echo $(gh api /user)"), Some("gh api"));
        assert_eq!(outward_denied("git pushy"), None);
        assert_eq!(outward_denied("git status && gh pr view 3"), None);
        assert_eq!(outward_denied("echo 'git log'"), None);
    }

    #[test]
    fn an_outward_command_is_refused_and_another_goes_through_the_gate() {
        let Verdict::Refuse(why) = verdict(&OWNER, &shell("git push origin main"), "/work") else {
            panic!("a push isn't refused");
        };
        assert!(why.contains("git push"), "{why}");
        let Verdict::Gate(hooks) = verdict(&OWNER, &shell("cargo test"), "/work") else {
            panic!("a shell command doesn't go through the gate");
        };
        assert_eq!(
            hooks,
            vec![json!({
                "tool_name": "Bash", "tool_input": { "command": "cargo test" },
                "tool_use_id": "call_1", "cwd": "/work",
            })]
        );
    }

    #[test]
    fn a_covered_task_runs_its_commands_ungated() {
        let covered = AcpPolicy {
            deny_outward: false,
            ..OWNER
        };
        assert_eq!(
            verdict(&covered, &shell("git push origin main"), "/w"),
            Verdict::Allow
        );
    }

    #[test]
    fn a_closed_permission_mode_refuses_what_asks_but_the_servers_tools() {
        let closed = AcpPolicy {
            open: false,
            ..OWNER
        };
        assert!(matches!(
            verdict(&closed, &shell("ls"), "/w"),
            Verdict::Refuse(_)
        ));
        assert!(matches!(
            verdict(&closed, &file("read_file", "read", "/etc/hosts"), "/w"),
            Verdict::Refuse(_)
        ));
        let own = json!({ "toolCallId": "c", "name": "mcp_opensecond_task_note", "kind": "other" });
        assert_eq!(verdict(&closed, &own, "/w"), Verdict::Allow);
    }

    #[test]
    fn another_servers_tools_are_refused() {
        let foreign = json!({ "toolCallId": "c", "name": "mcp_github_create_pr", "kind": "other" });
        assert!(matches!(
            verdict(&OWNER, &foreign, "/w"),
            Verdict::Refuse(_)
        ));
    }

    #[test]
    fn an_agents_worker_has_its_file_tools_gated_path_by_path_and_no_shell_unless_allowed() {
        let agent = AcpPolicy {
            deny_outward: true,
            agent: Some(AgentWorker { shell: false }),
            open: true,
        };
        assert!(matches!(
            verdict(&agent, &shell("ls"), "/t"),
            Verdict::Refuse(_)
        ));
        let Verdict::Gate(hooks) =
            verdict(&agent, &file("write_file", "edit", "/elsewhere/x"), "/t")
        else {
            panic!("a file tool isn't gated");
        };
        assert_eq!(hooks[0]["tool_name"], "Edit");
        assert_eq!(
            hooks[0]["tool_input"],
            json!({ "file_path": "/elsewhere/x" })
        );
        let web = json!({ "toolCallId": "c", "name": "search_web", "kind": "fetch" });
        assert!(matches!(verdict(&agent, &web, "/t"), Verdict::Refuse(_)));
        let with_shell = AcpPolicy {
            agent: Some(AgentWorker { shell: true }),
            ..agent
        };
        assert!(matches!(
            verdict(&with_shell, &shell("ls"), "/t"),
            Verdict::Gate(_)
        ));
        // An outward command goes to the gate too, which decides it by the agent's policy.
        assert!(matches!(
            verdict(&with_shell, &shell("git push"), "/t"),
            Verdict::Gate(_)
        ));
    }

    #[test]
    fn the_skip_permissions_argument_never_reaches_a_worker() {
        let config = AcpWorkerConfig {
            command: "agy".into(),
            args: vec!["acp".to_owned(), SKIP_PERMISSIONS.to_owned()],
            models: vec!["gemini-pro-orchestrator-neon".to_owned()],
            worker_model: None,
            mcp_url: "http://127.0.0.1:1/mcp/worker".to_owned(),
            workdir: Some("/srv/work".into()),
            permission_mode: Some("bypassPermissions".to_owned()),
        };
        let launch = config.launch(std::path::Path::new("/work/T-1"));
        assert_eq!(launch.args, vec!["acp", "--add-dir=/work/T-1"]);
        assert!(config.runs("gemini-pro-orchestrator-neon") && config.runs("gemini-4-neon-high"));
        assert!(!config.runs("claude-opus-5-5"));
        assert!(config.open());
    }

    #[test]
    fn tool_calls_read_as_the_clis() {
        assert_eq!(
            tool_view(&shell("cargo test")),
            (
                "Bash".to_owned(),
                json!({ "command": "cargo test", "description": "a step" })
            )
        );
        let own = json!({ "name": "mcp_opensecond_task_note", "rawInput": { "text": "x" } });
        assert_eq!(
            tool_view(&own),
            (
                "mcp__opensecond__task_note".to_owned(),
                json!({ "text": "x" })
            )
        );
        assert_eq!(
            tool_view(&file("read_file", "read", "/a/b.rs")).0,
            "Read".to_owned()
        );
        assert_eq!(acp_session("acp:abc"), Some("abc"));
        assert_eq!(acp_session("abc"), None);
    }
}
