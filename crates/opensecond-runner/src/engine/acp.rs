//! An agent that speaks the Agent Client Protocol (ACP) over its standard input and output,
//! such as `agy acp`: JSON-RPC 2.0, one message per line, one process per open session. The
//! process, the protocol's handshake and its calls are opensecond-acp's [`Client`]; this module
//! drives a session's life on it and translates what the agent streams.
//!
//! - **Starting.** `initialize`, then the session's kept id taken up again: `session/resume`
//!   (or `session/load` when the agent loads sessions but doesn't say it resumes them, its
//!   replay set aside), and a new one with `session/new` when there is no kept id, or it can't
//!   be taken up. The session gets its folder, its MCP servers (an `http` one with its headers,
//!   the runner's session variable filled in, and flat tool schemas asked for) and the runner's
//!   system prompt appended to the agent's own (`_meta.antigravity.systemPrompt.append`). Then
//!   `session/set_model` when the session names a model (with its effort, when the agent has
//!   that model at that effort). An agent that wants a sign-in first fails the start with the
//!   sign-in methods it offers; the runner doesn't sign in for it.
//! - **Turns.** Each user message is one `session/prompt`, queued behind a running one. What
//!   the agent streams (`session/update`) is translated into Claude Code's stream-json shapes
//!   ([`Translator`]), so the session store, its transcript and the live head read it as they
//!   read Claude Code's: words and thinking as they are typed, tool calls and their results, and
//!   the plan as a to-do list. The prompt's answer ends the turn with a `result`.
//! - **Stopping.** An interrupt is `session/cancel`; the turn ends when the agent answers the
//!   prompt (`stopReason: cancelled`).
//! - **Permission.** A `session/request_permission` goes to the runner as a question when the
//!   launch asks for that ([`Launch::ask_runner`]); otherwise it gets its first allowing option.
//!   Requests for the client's files or terminal (it is told it has none) are refused.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_acp::{
    AuthMethod, Client, Event, Events, IncomingRequest, Initialized, METHOD_NOT_FOUND, Options,
    PendingPrompt, PromptAnswer, SessionAnswer, SessionParams, Spawn, Stderr, permission,
    text_block,
};
use opensecond_core::providers::{AcpModelError, is_invalid_argument_error, is_not_found_error};
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, mpsc, oneshot};

use super::{
    Agent, AgentOutput, Control, Engine, EngineError, Launch, LiveReconfigure, PermissionPolicy,
    ReconfigureResult, SessionStart,
};

/// How long the agent gets to start a session (initialize, then new or resume, and its model).
const START_WITHIN: Duration = Duration::from_mins(2);
/// How long an in-place reconfigure call (`session/set_model` or permission update) may wait.
const RECONFIGURE_WITHIN: Duration = Duration::from_secs(30);
/// The most of a line the runner reads.
const MAX_LINE: usize = 64 * 1024 * 1024;
/// The header that asks the server's MCP endpoint for flat tool schemas: an ACP agent's function
/// calling drops a tool whose schema has a reference or a choice of types.
pub const SCHEMAS_HEADER: &str = "x-opensecond-schemas";

/// An agent on the Agent Client Protocol: its command and arguments.
#[derive(Debug, Clone)]
pub struct AcpAgent {
    command: PathBuf,
    args: Vec<String>,
}

impl AcpAgent {
    /// The agent at `command`, started with `args` (`agy` with `acp
    /// --dangerously-skip-permissions`).
    #[must_use]
    pub const fn new(command: PathBuf, args: Vec<String>) -> Self {
        Self { command, args }
    }

    /// The arguments a launch becomes: the configured ones, and each folder it may reach.
    #[must_use]
    pub fn args(&self, launch: &Launch) -> Vec<String> {
        let mut a = self.args.clone();
        for d in &launch.add_dirs {
            a.extend(["--add-dir".to_owned(), d.display().to_string()]);
        }
        a
    }
}

/// A sandboxed agent's own home in its working folder: `.opensecond-sandbox-home`, or the one made
/// before the rename (`.emberhut-sandbox-home`, with the agent's sign-in and settings) while only
/// that one is there.
fn sandbox_home_in(cwd: &std::path::Path) -> PathBuf {
    let current = cwd.join(".opensecond-sandbox-home");
    let legacy = cwd.join(".emberhut-sandbox-home");
    if !current.exists() && legacy.is_dir() {
        legacy
    } else {
        current
    }
}

/// The client's name and version, and the longest line it reads.
fn options() -> Options {
    Options::new("opensecond-runner", crate::version()).max_line(MAX_LINE)
}

impl Engine for AcpAgent {
    fn start(
        &self,
        launch: &Launch,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        let base_command = launch.program.as_ref().unwrap_or(&self.command);
        let base_args = self.args(launch);
        let (program, args) = if let Some(mode) = launch.sandbox {
            let isolated_home = launch
                .sandbox_home
                .clone()
                .unwrap_or_else(|| sandbox_home_in(&launch.cwd));
            let spec = super::sandbox::SandboxSpec {
                program: base_command.clone(),
                args: base_args,
                cwd: launch.cwd.clone(),
                add_dirs: launch.add_dirs.clone(),
                install_dir: launch.sandbox_install_dir.clone(),
                isolated_home,
                mode,
            };
            super::sandbox::wrap_command(&spec).map_err(|e| EngineError::Start {
                command: base_command.display().to_string(),
                source: std::io::Error::other(e.to_string()),
            })?
        } else {
            (base_command.clone(), base_args)
        };
        let spawn = Spawn::new(program).args(args).cwd(launch.cwd.clone());
        let spawn = if launch.clear_env {
            spawn.only_env(launch.set_env.clone())
        } else {
            spawn.inherit_env(launch.remove_env.clone(), launch.set_env.clone())
        }
        .stderr(Stderr::Piped);
        let (client, events) =
            Client::spawn(&spawn, options()).map_err(|e| EngineError::Start {
                command: base_command.display().to_string(),
                source: match e {
                    opensecond_acp::Error::Spawn { source, .. } => source,
                    other => std::io::Error::other(other.to_string()),
                },
            })?;
        let tail = client
            .take_stderr()
            .map_or_else(|| Arc::new(Mutex::new(String::new())), super::keep_tail);
        let client = Arc::new(client);
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (kill_tx, kill_rx) = oneshot::channel::<()>();
        let driver = Driver::new(Arc::clone(&client), out_tx.clone(), launch);
        let mut driving = tokio::spawn(driver.run(events, cmd_rx));
        tokio::spawn(async move {
            tokio::select! {
                // The driver ends when the agent's output does, or when it failed (then the
                // process is stopped here).
                ended = &mut driving => {
                    let status = client
                        .kill()
                        .await
                        .unwrap_or_else(|| Err(std::io::Error::other("no process")));
                    let why = match ended {
                        Ok(Err(why)) => why,
                        _ => super::exit_words(status, &tail).await,
                    };
                    drop(out_tx.send(AgentOutput::Exited { why }));
                }
                _ = kill_rx => {
                    drop(client.kill().await);
                    driving.abort();
                }
            }
        });
        Ok((
            Agent::new(Arc::new(AcpControl::new(cmd_tx, kill_tx))),
            out_rx,
        ))
    }
}

/// An ACP agent over any pair of pipes: the runner writes to `input` and reads `output`; the
/// agent ends when its output does. For a stand-in agent (the tests').
pub fn piped<W, R>(
    input: W,
    output: R,
    launch: &Launch,
) -> (Agent, mpsc::UnboundedReceiver<AgentOutput>)
where
    W: tokio::io::AsyncWrite + Send + Unpin + 'static,
    R: tokio::io::AsyncRead + Send + Unpin + 'static,
{
    let (client, events) = Client::over(input, output, options());
    let client = Arc::new(client);
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (kill_tx, kill_rx) = oneshot::channel::<()>();
    let driver = Driver::new(Arc::clone(&client), out_tx.clone(), launch);
    let mut driving = tokio::spawn(driver.run(events, cmd_rx));
    tokio::spawn(async move {
        tokio::select! {
            ended = &mut driving => {
                let why = match ended {
                    Ok(Err(why)) => why,
                    _ => "its output ended".to_owned(),
                };
                drop(out_tx.send(AgentOutput::Exited { why }));
            }
            _ = kill_rx => {
                drop(client.kill().await);
                driving.abort();
            }
        }
    });
    (
        Agent::new(Arc::new(AcpControl::new(cmd_tx, kill_tx))),
        out_rx,
    )
}

/// What the runner asks of a running ACP agent.
#[derive(Debug)]
enum Cmd {
    Say(String),
    Cancel,
    Answer {
        request_id: String,
        allow: Result<Value, String>,
    },
    SetModel {
        model: String,
        effort: Option<String>,
        reply: oneshot::Sender<Result<String, EngineError>>,
    },
    SetPermission {
        policy: PermissionPolicy,
        reply: oneshot::Sender<Result<(), EngineError>>,
    },
}

/// The runner's side of an ACP agent: its asks go to the driver, which owns the client.
struct AcpControl {
    cmds: mpsc::UnboundedSender<Cmd>,
    kill: Mutex<Option<oneshot::Sender<()>>>,
}

impl AcpControl {
    fn new(cmds: mpsc::UnboundedSender<Cmd>, kill: oneshot::Sender<()>) -> Self {
        Self {
            cmds,
            kill: Mutex::new(Some(kill)),
        }
    }

    fn send(&self, cmd: Cmd) -> Result<(), EngineError> {
        self.cmds.send(cmd).map_err(|_| EngineError::Ended)
    }
}

impl Control for AcpControl {
    fn say<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<(), EngineError>> {
        let sent = self.send(Cmd::Say(text.to_owned()));
        Box::pin(async move { sent })
    }

    fn request(
        &self,
        request: Value,
        _within: Duration,
    ) -> BoxFuture<'_, Result<Value, EngineError>> {
        let subtype = request
            .get("subtype")
            .and_then(Value::as_str)
            .unwrap_or("request")
            .to_owned();
        Box::pin(async move {
            Err(EngineError::Refused {
                subtype,
                why: "an ACP agent takes no control requests".to_owned(),
            })
        })
    }

    fn interrupt(&self) -> BoxFuture<'_, Result<(), EngineError>> {
        let sent = self.send(Cmd::Cancel);
        Box::pin(async move { sent })
    }

    fn answer<'a>(
        &'a self,
        request_id: &'a str,
        allow: Result<Value, String>,
    ) -> BoxFuture<'a, Result<(), EngineError>> {
        let sent = self.send(Cmd::Answer {
            request_id: request_id.to_owned(),
            allow,
        });
        Box::pin(async move { sent })
    }

    fn reconfigure(
        &self,
        change: LiveReconfigure,
    ) -> BoxFuture<'_, Result<ReconfigureResult, EngineError>> {
        Box::pin(async move {
            match change {
                LiveReconfigure::Model { model, effort } => {
                    let (reply, rx) = oneshot::channel();
                    self.send(Cmd::SetModel {
                        model,
                        effort,
                        reply,
                    })?;
                    match tokio::time::timeout(RECONFIGURE_WITHIN, rx).await {
                        Ok(Ok(Ok(resolved))) => Ok(ReconfigureResult::Applied {
                            model: Some(resolved),
                        }),
                        Ok(Ok(Err(err))) => Err(err),
                        Ok(Err(_)) => Err(EngineError::Ended),
                        Err(_) => Err(EngineError::Timeout("session/set_model".to_owned())),
                    }
                }
                LiveReconfigure::Permission(policy) => {
                    let (reply, rx) = oneshot::channel();
                    self.send(Cmd::SetPermission { policy, reply })?;
                    match tokio::time::timeout(RECONFIGURE_WITHIN, rx).await {
                        Ok(Ok(Ok(()))) => Ok(ReconfigureResult::Applied { model: None }),
                        Ok(Ok(Err(err))) => Err(err),
                        Ok(Err(_)) => Err(EngineError::Ended),
                        Err(_) => Err(EngineError::Timeout("permission".to_owned())),
                    }
                }
            }
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(kill) = self.kill.lock().await.take() {
                // The process task may have ended already; nothing then to stop.
                kill.send(()).unwrap_or_default();
            }
        })
    }
}

/// A permission question the runner was asked to answer.
#[derive(Debug)]
struct Asked {
    request: IncomingRequest,
    options: Vec<Value>,
}

/// A permission request's answer.
fn permission_answer(options: &[Value], allow: bool) -> Value {
    permission::answer(options, allow)
}

/// `${NAME}` in `value` as the launch's variable `NAME` (left as it is when it has none).
fn fill(value: &str, env: &[(String, String)]) -> String {
    let mut out = value.to_owned();
    for (k, v) in env {
        out = out.replace(&format!("${{{k}}}"), v);
    }
    out
}

/// The launch's MCP servers (Claude Code's `mcpServers` object) as ACP's list: an `http` server
/// with its headers as name and value pairs (variables filled in, flat schemas asked for), a
/// command with its arguments and variables.
#[must_use]
pub fn mcp_servers(servers: Option<&Value>, env: &[(String, String)]) -> Value {
    let Some(servers) = servers.and_then(Value::as_object) else {
        return json!([]);
    };
    let mut list = Vec::new();
    for (name, s) in servers {
        let pairs = |key: &str| -> Vec<Value> {
            s.get(key)
                .and_then(Value::as_object)
                .map_or_else(Vec::new, |m| {
                    m.iter()
                        .map(|(k, v)| {
                            json!({ "name": k, "value": fill(v.as_str().unwrap_or_default(), env) })
                        })
                        .collect()
                })
        };
        let kind = s.get("type").and_then(Value::as_str).unwrap_or_default();
        if let Some(url) = s.get("url").and_then(Value::as_str) {
            let mut headers = pairs("headers");
            if !headers
                .iter()
                .any(|h| h.get("name").and_then(Value::as_str) == Some(SCHEMAS_HEADER))
            {
                headers.push(json!({ "name": SCHEMAS_HEADER, "value": "flat" }));
            }
            list.push(json!({
                "type": if kind == "sse" { "sse" } else { "http" },
                "name": name, "url": fill(url, env), "headers": headers,
            }));
        } else if let Some(command) = s.get("command").and_then(Value::as_str) {
            let args: Vec<String> =
                s.get("args")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|x| fill(x, env))
                            .collect()
                    });
            list.push(json!({ "name": name, "command": fill(command, env), "args": args, "env": pairs("env") }));
        }
    }
    Value::Array(list)
}

/// The model the agent is asked for: `model` at the session's effort when the agent has that
/// (`gemini-4-neon` at `high` is `gemini-4-neon-high`), else `model` itself. Claude's `max` is
/// an agent's `xhigh`; the rule itself is
/// [`acp_model_at`](opensecond_core::providers::models::acp_model_at).
#[must_use]
pub fn model_at(model: &str, effort: Option<&str>, available: &[String]) -> String {
    let level = effort.map(|e| if e == "max" { "xhigh" } else { e });
    opensecond_core::providers::models::acp_model_at(model, level, available)
}

/// What a session starts with: its parameters, the kept id to take up, its model and effort.
#[derive(Debug, Clone)]
struct Plan {
    params: SessionParams,
    session: SessionStart,
    model: Option<String>,
    effort: Option<String>,
    known_models: Vec<String>,
}

/// A started session: its id, the agent's models, the one it runs on, whether it was taken up
/// again, and whether a kept one couldn't be (so this one is new).
#[derive(Debug)]
struct Opened {
    id: String,
    available: Vec<String>,
    model: Option<String>,
    resumed: bool,
    lost_kept: bool,
}

/// The agent's own words for a failure (its error's message), else the failure's.
fn words(e: &opensecond_acp::Error) -> String {
    e.rpc_message().map_or_else(|| e.to_string(), str::to_owned)
}

/// Whether a failure is the connection's (the agent ended, or isn't taking input), not an
/// answer.
const fn broken(e: &opensecond_acp::Error) -> bool {
    e.is_ended() || matches!(e, opensecond_acp::Error::Io(_))
}

/// Why `method` failed to start the session: the agent ended or isn't taking input, else
/// `refused` with its own words.
fn failed(method: &str, e: &opensecond_acp::Error, refused: impl FnOnce(&str) -> String) -> String {
    match e {
        e if e.is_ended() => format!("the agent ended before answering {method}"),
        opensecond_acp::Error::Io(_) => e.to_string(),
        e => refused(&words(e)),
    }
}

/// Why a session can't start until someone signs the agent in, with the ways it offers.
fn sign_in_needed(methods: &[AuthMethod], e: &opensecond_acp::Error) -> String {
    let ways: Vec<String> = methods
        .iter()
        .map(|m| format!("{} ({})", m.name, m.id))
        .collect();
    format!(
        "the agent needs signing in before it opens a session ({}): sign in with the agent's own \
         command on this machine, then start the session again ({})",
        ways.join(", "),
        words(e)
    )
}

/// What a write to the agent comes to: nothing when it has ended (its end is reported when its
/// output ends), else why it failed.
fn sent(written: Result<(), opensecond_acp::Error>) -> Result<(), String> {
    match written {
        Ok(()) => Ok(()),
        Err(e) if e.is_ended() => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

async fn open_new_session(
    client: &Client,
    init: &Initialized,
    params: &SessionParams,
) -> Result<SessionAnswer, String> {
    match client.new_session(params).await {
        Ok(answer) => Ok(answer),
        Err(e) if e.is_auth_required() && !init.auth_methods.is_empty() => {
            Err(sign_in_needed(&init.auth_methods, &e))
        }
        Err(e) => Err(failed("session/new", &e, |w| {
            format!("the agent refused a new session: {w}")
        })),
    }
}

/// Starts the agent's session: initialized, taken up again (or new), on its model.
async fn open(client: Arc<Client>, plan: Plan) -> Result<Opened, String> {
    let init = client.initialize().await.map_err(|e| {
        failed("initialize", &e, |w| {
            format!("the agent refused to start: {w}")
        })
    })?;
    let mut kept_answer = None;
    let mut lost_kept = false;
    if let SessionStart::Resume(kept) = &plan.session {
        // An agent that says neither is still asked to resume: some resume without saying.
        let (method, tried) = if init.load_session && !init.resume {
            let loaded = client.load_session(kept, &plan.params).await;
            ("session/load", loaded.map(|l| l.session))
        } else {
            let resumed = client.resume_session(kept, &plan.params).await;
            ("session/resume", resumed)
        };
        match tried {
            Ok(answer) => kept_answer = Some(answer),
            Err(e) if broken(&e) => return Err(failed(method, &e, str::to_owned)),
            Err(e) => {
                tracing::info!(
                    "the kept ACP session {kept} wasn't taken up ({}): a new one",
                    words(&e)
                );
                lost_kept = true;
            }
        }
    }
    let (mut answer, mut resumed) = match kept_answer {
        Some(answer) => (answer, true),
        None => (open_new_session(&client, &init, &plan.params).await?, false),
    };
    let mut available = answer.available_models();
    if available.is_empty() {
        available.clone_from(&plan.known_models);
    }
    let mut model = None;
    if let Some(asked) = &plan.model {
        let mut m = model_at(asked, plan.effort.as_deref(), &available);
        if let Err(e) = client.set_model(&answer.id, &m).await {
            if resumed && !broken(&e) && is_not_found_error(&words(&e)) {
                tracing::info!(
                    "the resumed ACP session failed set_model with NOT_FOUND ({}): opening a fresh session",
                    words(&e)
                );
                answer = open_new_session(&client, &init, &plan.params).await?;
                resumed = false;
                lost_kept = true;
                available = answer.available_models();
                if available.is_empty() {
                    available.clone_from(&plan.known_models);
                }
                m = model_at(asked, plan.effort.as_deref(), &available);
                client.set_model(&answer.id, &m).await.map_err(|err| {
                    failed("session/set_model", &err, |w| {
                        format!("the agent has no model {m}: {w}")
                    })
                })?;
            } else {
                return Err(failed("session/set_model", &e, |w| {
                    format!("the agent has no model {m}: {w}")
                }));
            }
        }
        model = Some(m);
    }
    let model = model.or_else(|| answer.current_model().map(str::to_owned));
    Ok(Opened {
        id: answer.id,
        available,
        model,
        resumed,
        lost_kept,
    })
}

/// The running prompt's answer, when there is one; never otherwise.
async fn turn_end(
    running: &mut Option<PendingPrompt>,
) -> Result<PromptAnswer, opensecond_acp::Error> {
    match running {
        Some(prompt) => prompt.await,
        None => std::future::pending().await,
    }
}

/// The client's owner: it starts the agent's session, sends each turn's prompt, answers its
/// requests and translates what it streams.
struct Driver {
    client: Arc<Client>,
    out: mpsc::UnboundedSender<AgentOutput>,
    plan: Plan,
    ask_runner: bool,
    refuse_permissions: bool,
    asked: HashMap<String, Asked>,
    queue: VecDeque<String>,
    /// The running prompt.
    running: Option<PendingPrompt>,
    /// Words put before the next prompt (the earlier conversation couldn't be resumed).
    preface: Option<String>,
    id: String,
    available: Vec<String>,
    current_model: Option<String>,
    translator: Translator,
}

fn acp_tool_allowed_dont_ask(tool: &str) -> bool {
    tool.starts_with("mcp__opensecond__") || tool.starts_with("opensecond")
}

impl Driver {
    fn new(client: Arc<Client>, out: mpsc::UnboundedSender<AgentOutput>, launch: &Launch) -> Self {
        let servers: Vec<String> = launch
            .mcp_servers
            .as_ref()
            .and_then(Value::as_object)
            .map_or_else(Vec::new, |m| m.keys().cloned().collect());
        let list = match mcp_servers(launch.mcp_servers.as_ref(), &launch.set_env) {
            Value::Array(list) => list,
            _ => Vec::new(),
        };
        let mut params = SessionParams::new(launch.cwd.clone()).mcp_servers(list);
        if let Some(p) = launch
            .append_system_prompt
            .as_ref()
            .filter(|p| !p.is_empty())
        {
            params = params.meta(json!({ "antigravity": { "systemPrompt": { "append": p } } }));
        }
        Self {
            client,
            out,
            plan: Plan {
                params,
                session: launch.session.clone(),
                model: launch.model.clone(),
                effort: launch.effort.clone(),
                known_models: launch.known_models.clone(),
            },
            ask_runner: launch.ask_runner,
            refuse_permissions: launch.permission_mode.as_deref() == Some("dontAsk"),
            asked: HashMap::new(),
            queue: VecDeque::new(),
            running: None,
            preface: None,
            id: String::new(),
            available: Vec::new(),
            current_model: None,
            translator: Translator::new(servers),
        }
    }

    fn emit(&self, m: Value) {
        drop(self.out.send(AgentOutput::Message(m)));
    }

    /// Takes one thing the agent sent on its own: a running turn's update, or a request.
    async fn on_event(&mut self, event: Event) -> Result<(), String> {
        match event {
            Event::Update { update, .. } if self.running.is_some() => {
                for m in self.translator.update(&update) {
                    self.emit(m);
                }
                Ok(())
            }
            Event::Request(request) => self.on_request(request).await,
            _ => Ok(()),
        }
    }

    /// Answers a request from the agent: a permission question goes to the runner (when it
    /// asks for them) or gets its first allowing option; anything else is refused.
    async fn on_request(&mut self, request: IncomingRequest) -> Result<(), String> {
        if request.method() != "session/request_permission" {
            let said = format!("{} is not offered", request.method());
            return sent(request.respond_error(METHOD_NOT_FOUND, &said).await);
        }
        let options = permission::options_of(request.params());
        let call = request
            .params()
            .get("toolCall")
            .cloned()
            .unwrap_or(Value::Null);
        if self.ask_runner {
            let (tool, input) = self.translator.tool_of(&call);
            let request_id = match request.id() {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            self.asked
                .insert(request_id.clone(), Asked { request, options });
            drop(
                self.out.send(AgentOutput::Permission {
                    request_id,
                    tool,
                    input,
                    tool_use_id: call
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }),
            );
            return Ok(());
        }
        let allow = if self.refuse_permissions {
            let (tool, _) = self.translator.tool_of(&call);
            acp_tool_allowed_dont_ask(&tool)
        } else {
            true
        };
        sent(request.respond(permission_answer(&options, allow)).await)
    }

    /// Sends the next queued prompt when none runs.
    async fn next_prompt(&mut self) -> Result<(), String> {
        if self.running.is_some() || self.id.is_empty() {
            return Ok(());
        }
        let Some(text) = self.queue.pop_front() else {
            return Ok(());
        };
        let text = match self.preface.take() {
            Some(p) => format!("{p}\n\n{text}"),
            None => text,
        };
        self.translator.begin();
        match self
            .client
            .send_prompt(&self.id, vec![text_block(&text)])
            .await
        {
            Ok(prompt) => {
                self.running = Some(prompt);
                Ok(())
            }
            Err(e) => sent(Err(e)),
        }
    }

    /// Ends the running turn with its prompt's answer, after what the agent sent before the
    /// answer; whether the agent goes on (it hasn't ended).
    async fn end_turn(
        &mut self,
        answer: Result<PromptAnswer, opensecond_acp::Error>,
        events: &mut Events,
    ) -> Result<bool, String> {
        // The client queues what the agent sent before it hands over the answer.
        while let Ok(event) = events.try_recv() {
            self.on_event(event).await?;
        }
        self.running = None;
        let result = match answer {
            Ok(answer) => Ok(answer.raw),
            Err(e) if e.is_ended() => return Ok(false),
            Err(e @ opensecond_acp::Error::Io(_)) => return Err(e.to_string()),
            Err(e) => Err(words(&e)),
        };
        for m in self.translator.end(&result) {
            self.emit(m);
        }
        self.next_prompt().await?;
        Ok(true)
    }

    async fn on_cmd(&mut self, cmd: Cmd) -> Result<(), String> {
        match cmd {
            Cmd::Say(text) => {
                self.queue.push_back(text);
                self.next_prompt().await
            }
            Cmd::Cancel => {
                if self.running.is_none() || self.id.is_empty() {
                    return Ok(());
                }
                sent(self.client.cancel(&self.id).await)
            }
            Cmd::Answer { request_id, allow } => {
                let Some(asked) = self.asked.remove(&request_id) else {
                    return Ok(());
                };
                let result = permission_answer(&asked.options, allow.is_ok());
                sent(asked.request.respond(result).await)
            }
            Cmd::SetModel {
                model,
                effort,
                reply,
            } => {
                if self.id.is_empty() {
                    drop(reply.send(Err(EngineError::Ended)));
                    return Ok(());
                }
                let resolved = model_at(&model, effort.as_deref(), &self.available);
                if self.current_model.as_deref() == Some(resolved.as_str()) {
                    drop(reply.send(Ok(resolved)));
                    return Ok(());
                }
                match tokio::time::timeout(
                    RECONFIGURE_WITHIN,
                    self.client.set_model(&self.id, &resolved),
                )
                .await
                {
                    Ok(Ok(_)) => {
                        self.current_model = Some(resolved.clone());
                        self.translator.set_model(Some(resolved.clone()));
                        drop(reply.send(Ok(resolved)));
                    }
                    Ok(Err(e)) if broken(&e) => {
                        drop(reply.send(Err(EngineError::Ended)));
                    }
                    Ok(Err(e)) => {
                        drop(reply.send(Err(EngineError::Refused {
                            subtype: "session/set_model".to_owned(),
                            why: words(&e),
                        })));
                    }
                    Err(_) => {
                        drop(reply.send(Err(EngineError::Timeout("session/set_model".to_owned()))));
                    }
                }
                Ok(())
            }
            Cmd::SetPermission { policy, reply } => {
                self.ask_runner = policy.ask_runner;
                self.refuse_permissions = policy.mode.as_deref() == Some("dontAsk");
                drop(reply.send(Ok(())));
                Ok(())
            }
        }
    }

    /// Drives the agent until its output ends or the runner lets it go; why it failed, when it
    /// did.
    async fn run(
        mut self,
        mut events: Events,
        mut cmds: mpsc::UnboundedReceiver<Cmd>,
    ) -> Result<(), String> {
        let opening = tokio::time::timeout(
            START_WITHIN,
            open(Arc::clone(&self.client), self.plan.clone()),
        );
        tokio::pin!(opening);
        let mut listening = true;
        // The agent's requests are answered while the session starts.
        let opened = loop {
            tokio::select! {
                opened = &mut opening => break opened,
                event = events.recv(), if listening => match event {
                    Some(event) => self.on_event(event).await?,
                    // Its output ended: the start fails with that.
                    None => listening = false,
                },
            }
        };
        let opened = match opened {
            Ok(Ok(opened)) => opened,
            Ok(Err(why)) => return Err(why),
            Err(_) => return Err("the agent didn't start its session in time".to_owned()),
        };
        self.id = opened.id;
        self.available.clone_from(&opened.available);
        self.current_model.clone_from(&opened.model);
        if opened.lost_kept {
            self.preface = Some(
                "(This session's earlier conversation couldn't be resumed; this is a new \
                 one. Its transcript is in the session's history.)"
                    .to_owned(),
            );
        }
        self.translator.set_model(opened.model.clone());
        self.emit(json!({
            "type": "system", "subtype": "init", "engine": "acp", "session_id": self.id,
            "model": opened.model, "models": opened.available, "resumed": opened.resumed,
        }));
        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Some(cmd) => self.on_cmd(cmd).await?,
                    None => return Ok(()),
                },
                event = events.recv() => match event {
                    Some(event) => self.on_event(event).await?,
                    None => return Ok(()),
                },
                answer = turn_end(&mut self.running) => {
                    if !self.end_turn(answer, &mut events).await? {
                        return Ok(());
                    }
                }
            }
        }
    }
}

/// What the agent streams in a turn, as Claude Code's stream-json messages.
#[derive(Debug, Default)]
pub struct Translator {
    /// The MCP servers' names, to read their tools' names (`mcp_opensecond_task` is
    /// `mcp__opensecond__task`).
    servers: Vec<String>,
    model: Option<String>,
    text: String,
    thinking: String,
    last_text: String,
    calls: HashMap<String, String>,
    results: HashSet<String>,
    plans: u64,
}

fn assistant(content: &Value) -> Value {
    json!({ "type": "assistant", "message": { "role": "assistant", "content": [content] }, "parent_tool_use_id": null })
}

fn stream(event: &Value) -> Value {
    json!({ "type": "stream_event", "event": event, "parent_tool_use_id": null })
}

/// The text of a tool call's content (its text blocks), else of its raw output.
fn output_of(update: &Value) -> String {
    let parts: Vec<String> =
        update
            .get("content")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |c| {
                c.iter()
                    .filter_map(|x| {
                        let inner = x.get("content").unwrap_or(x);
                        (inner.get("type").and_then(Value::as_str) == Some("text"))
                            .then(|| inner.get("text").and_then(Value::as_str))
                            .flatten()
                            .map(str::to_owned)
                    })
                    .collect()
            });
    if !parts.is_empty() {
        return parts.join("\n");
    }
    match update.get("rawOutput") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o
            .get("output")
            .or_else(|| o.get("content"))
            .or_else(|| o.get("error"))
            .and_then(Value::as_str)
            .map_or_else(|| Value::Object(o.clone()).to_string(), str::to_owned),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

impl Translator {
    /// A translator for a session with these MCP servers.
    #[must_use]
    pub fn new(servers: Vec<String>) -> Self {
        Self {
            servers,
            ..Self::default()
        }
    }

    /// Records the active model identifier for translated context usage events.
    pub fn set_model(&mut self, model: Option<String>) {
        self.model = model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
    }

    /// A new turn begins: nothing of the last one carries over but the tool calls' names.
    pub fn begin(&mut self) {
        self.text.clear();
        self.thinking.clear();
        self.last_text.clear();
    }

    /// The words written so far, as a finished text block.
    fn flush_text(&mut self, out: &mut Vec<Value>) {
        if self.text.is_empty() {
            return;
        }
        let t = std::mem::take(&mut self.text);
        if !t.trim().is_empty() {
            self.last_text.clone_from(&t);
        }
        out.push(assistant(&json!({ "type": "text", "text": t })));
    }

    /// The thinking written so far, as a finished thinking block.
    fn flush_thinking(&mut self, out: &mut Vec<Value>) {
        if self.thinking.is_empty() {
            return;
        }
        let t = std::mem::take(&mut self.thinking);
        out.push(assistant(&json!({ "type": "thinking", "thinking": t })));
    }

    /// A tool's name and input as Claude Code's would read: a shell command is `Bash` with its
    /// `command`, a file read `Read` with its `file_path`, an edit `Edit` (old and new text when
    /// the agent gives its diff), a search `Grep`, a fetch `WebFetch`; an MCP tool is
    /// `mcp__server__tool`; anything else keeps its name and raw input.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per kind of tool, each reading its input in place"
    )]
    pub fn tool_of(&self, call: &Value) -> (String, Value) {
        let raw = call
            .get("rawInput")
            .or_else(|| call.get("args"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut input = match &raw {
            Value::Object(o) => o.clone(),
            Value::Null => Map::new(),
            other => {
                let mut m = Map::new();
                m.insert("input".to_owned(), other.clone());
                m
            }
        };
        let s = |k: &str| raw.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
        let title = call
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let name = call
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map_or_else(|| title.clone(), str::to_owned);
        for server in &self.servers {
            if let Some(tool) = name.strip_prefix(&format!("mcp_{server}_")) {
                return (format!("mcp__{server}__{tool}"), Value::Object(input));
            }
        }
        let path = call
            .pointer("/locations/0/path")
            .and_then(Value::as_str)
            .or_else(|| {
                [
                    "AbsolutePath",
                    "TargetFile",
                    "FilePath",
                    "file_path",
                    "path",
                ]
                .iter()
                .find_map(|k| s(k))
            })
            .map(str::to_owned);
        let summary = s("toolSummary").map(str::to_owned);
        let mut put = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                input.insert(k.to_owned(), json!(v));
            }
        };
        let kind = call.get("kind").and_then(Value::as_str).unwrap_or_default();
        let claude = match kind {
            "execute" => {
                let command = ["CommandLine", "command", "cmd"]
                    .iter()
                    .find_map(|k| s(k))
                    .map_or_else(|| title.clone(), str::to_owned);
                put("command", Some(command));
                put("description", summary);
                "Bash"
            }
            "read" => {
                put("file_path", path.or_else(|| Some(title.clone())));
                "Read"
            }
            "edit" | "delete" | "move" => {
                let diff = call
                    .get("content")
                    .and_then(Value::as_array)
                    .and_then(|c| {
                        c.iter()
                            .find(|x| x.get("type").and_then(Value::as_str) == Some("diff"))
                    })
                    .cloned();
                let diff_path = diff
                    .as_ref()
                    .and_then(|d| d.get("path"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                put(
                    "file_path",
                    path.or(diff_path).or_else(|| Some(title.clone())),
                );
                match diff {
                    Some(d) if d.get("oldText").is_none_or(Value::is_null) => {
                        put(
                            "content",
                            d.get("newText").and_then(Value::as_str).map(str::to_owned),
                        );
                        "Write"
                    }
                    Some(d) => {
                        put(
                            "old_string",
                            d.get("oldText").and_then(Value::as_str).map(str::to_owned),
                        );
                        put(
                            "new_string",
                            d.get("newText").and_then(Value::as_str).map(str::to_owned),
                        );
                        "Edit"
                    }
                    None => "Edit",
                }
            }
            "search" => {
                let pattern = ["Query", "query", "Pattern", "pattern"]
                    .iter()
                    .find_map(|k| s(k))
                    .map_or_else(|| title.clone(), str::to_owned);
                put("pattern", Some(pattern));
                "Grep"
            }
            "fetch" => {
                let url = ["Url", "url", "URL"]
                    .iter()
                    .find_map(|k| s(k))
                    .map_or_else(|| title.clone(), str::to_owned);
                put("url", Some(url));
                "WebFetch"
            }
            _ => {
                put(
                    "description",
                    summary.or_else(|| (title != name).then(|| title.clone())),
                );
                return (name, Value::Object(input));
            }
        };
        (claude.to_owned(), Value::Object(input))
    }

    /// Translates an ACP `plan` entries array or `update_steps` `steps` array into a synthetic
    /// `TodoWrite` call + result pair so the runner session tracks one unified checklist.
    fn emit_todos(&mut self, todos: &[Value], out: &mut Vec<Value>) {
        self.plans += 1;
        let id = format!("acp-plan-{}", self.plans);
        out.push(assistant(&json!({
            "type": "tool_use",
            "id": id,
            "name": "TodoWrite",
            "input": { "todos": todos }
        })));
        out.push(json!({
            "type": "user",
            "message": { "role": "user", "content": [{
                "type": "tool_result",
                "tool_use_id": id,
                "content": "Plan updated",
                "is_error": false
            }] },
            "parent_tool_use_id": null,
        }));
    }

    fn plan_todos(u: &Value) -> Vec<Value> {
        u.get("entries")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |entries| {
                entries
                    .iter()
                    .map(|x| {
                        let content = x.get("content").and_then(Value::as_str).unwrap_or_default();
                        let status = x
                            .get("status")
                            .and_then(Value::as_str)
                            .filter(|s| matches!(*s, "in_progress" | "completed"))
                            .unwrap_or("pending");
                        json!({ "content": content, "status": status, "activeForm": content })
                    })
                    .collect()
            })
    }

    fn update_steps_todos(update: &Value) -> Option<Vec<Value>> {
        let name = update
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name != "update_steps" {
            return None;
        }
        let steps = update
            .get("rawInput")
            .or_else(|| update.get("args"))
            .and_then(|v| v.get("steps"))
            .and_then(Value::as_array)?;
        let todos = steps
            .iter()
            .filter_map(|step| {
                let title = step
                    .get("title")
                    .or_else(|| step.get("content"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?;
                let status = match step.get("status").and_then(Value::as_str) {
                    Some("done" | "completed") => "completed",
                    Some("in_progress" | "doing" | "running") => "in_progress",
                    _ => "pending",
                };
                Some(json!({
                    "content": title,
                    "status": status,
                    "activeForm": title
                }))
            })
            .collect();
        Some(todos)
    }

    /// A tool call's result, once it has ended (completed or failed), sent once.
    fn result_of(&mut self, id: &str, update: &Value, out: &mut Vec<Value>) {
        let status = update.get("status").and_then(Value::as_str);
        if !matches!(status, Some("completed" | "failed")) || !self.results.insert(id.to_owned()) {
            return;
        }
        out.push(json!({
            "type": "user",
            "message": { "role": "user", "content": [{
                "type": "tool_result", "tool_use_id": id, "content": output_of(update),
                "is_error": status == Some("failed"),
            }] },
            "parent_tool_use_id": null,
        }));
    }

    /// One `session/update`, as the messages it becomes.
    pub fn update(&mut self, u: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        let chunk = || {
            u.get("content")
                .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
                .and_then(|c| c.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        match u.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => {
                let t = chunk();
                if t.is_empty() {
                    return out;
                }
                self.flush_thinking(&mut out);
                if self.text.is_empty() {
                    out.push(stream(&json!({ "type": "content_block_start", "content_block": { "type": "text" } })));
                }
                self.text.push_str(&t);
                out.push(stream(&json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": t } })));
            }
            Some("agent_thought_chunk") => {
                let t = chunk();
                if t.is_empty() {
                    return out;
                }
                self.flush_text(&mut out);
                if self.thinking.is_empty() {
                    out.push(stream(&json!({ "type": "content_block_start", "content_block": { "type": "thinking" } })));
                }
                self.thinking.push_str(&t);
                out.push(stream(&json!({ "type": "content_block_delta", "delta": { "type": "thinking_delta", "thinking": t } })));
            }
            Some("tool_call") => {
                self.flush_thinking(&mut out);
                self.flush_text(&mut out);
                let Some(id) = u.get("toolCallId").and_then(Value::as_str) else {
                    return out;
                };
                if let Some(todos) = Self::update_steps_todos(u) {
                    self.calls
                        .entry(id.to_owned())
                        .or_insert_with(|| "update_steps".to_owned());
                    self.emit_todos(&todos, &mut out);
                    return out;
                }
                if self.calls.contains_key(id) {
                    self.result_of(id, u, &mut out);
                    return out;
                }
                let (name, input) = self.tool_of(u);
                self.calls.insert(id.to_owned(), name.clone());
                out.push(assistant(
                    &json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
                ));
                self.result_of(id, u, &mut out);
            }
            Some("tool_call_update") => {
                let Some(id) = u.get("toolCallId").and_then(Value::as_str) else {
                    return out;
                };
                let is_update_steps = self.calls.get(id).map(String::as_str)
                    == Some("update_steps")
                    || u.get("name").and_then(Value::as_str) == Some("update_steps");
                if is_update_steps {
                    if let Some(todos) = Self::update_steps_todos(u) {
                        self.calls
                            .entry(id.to_owned())
                            .or_insert_with(|| "update_steps".to_owned());
                        self.emit_todos(&todos, &mut out);
                    }
                    return out;
                }
                if !self.calls.contains_key(id) {
                    // An update for a call never announced: it is announced now.
                    self.flush_thinking(&mut out);
                    self.flush_text(&mut out);
                    let (name, input) = self.tool_of(u);
                    self.calls.insert(id.to_owned(), name.clone());
                    out.push(assistant(
                        &json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
                    ));
                }
                self.result_of(id, u, &mut out);
            }
            Some("plan") => self.emit_todos(&Self::plan_todos(u), &mut out),
            Some("usage_update") => self.push_usage_update(u, &mut out),
            _ => {}
        }
        out
    }

    fn push_usage_update(&self, u: &Value, out: &mut Vec<Value>) {
        let Some(used) = u
            .get("used")
            .or_else(|| u.get("usedTokens"))
            .and_then(Value::as_u64)
        else {
            return;
        };
        let size = u
            .get("size")
            .or_else(|| u.get("maxTokens"))
            .or_else(|| u.get("contextWindow"))
            .and_then(Value::as_u64)
            .filter(|&s| s > 0);
        let model = u
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| self.model.clone());
        out.push(json!({
            "type": "system",
            "subtype": "context_usage",
            "used": used,
            "size": size,
            "model": model,
        }));
    }

    /// The prompt's answer: what is left of the turn's words and thinking, its usage, and its
    /// `result`.
    #[expect(
        clippy::too_many_lines,
        reason = "flushes buffered output, checks inline ACP model errors, and builds result payload"
    )]
    pub fn end(&mut self, answer: &Result<Value, String>) -> Vec<Value> {
        let mut out = Vec::new();
        self.flush_thinking(&mut out);
        let mut inline_error: Option<AcpModelError> = None;
        if !self.text.is_empty() {
            if let Some((err, before)) = AcpModelError::split_from_text(&self.text) {
                self.text.clear();
                if !before.is_empty() {
                    self.last_text.clone_from(&before);
                    out.push(assistant(&json!({ "type": "text", "text": before })));
                }
                inline_error = Some(err);
            } else {
                self.flush_text(&mut out);
            }
        } else if let Some((err, before)) = AcpModelError::split_from_text(&self.last_text) {
            self.last_text = before;
            inline_error = Some(err);
        }
        let (ok, stop, usage) = match answer {
            Ok(v) => (
                true,
                v.get("stopReason")
                    .and_then(Value::as_str)
                    .unwrap_or("end_turn")
                    .to_owned(),
                v.get("usage").cloned().unwrap_or(Value::Null),
            ),
            Err(why) => (false, why.clone(), Value::Null),
        };
        let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
        let output = n("outputTokens") + n("thoughtTokens");
        if output > 0 {
            out.push(stream(
                &json!({ "type": "message_delta", "usage": { "output_tokens": output } }),
            ));
        }
        let mut usage_obj = Map::new();
        usage_obj.insert("input_tokens".to_owned(), json!(n("inputTokens")));
        usage_obj.insert(
            "cache_read_input_tokens".to_owned(),
            json!(n("cachedReadTokens")),
        );
        usage_obj.insert(
            "cache_creation_input_tokens".to_owned(),
            json!(n("cachedWriteTokens")),
        );
        usage_obj.insert("output_tokens".to_owned(), json!(output));
        if let Some(total) = usage.get("totalTokens").and_then(Value::as_u64) {
            usage_obj.insert("total_tokens".to_owned(), json!(total));
        }
        if let Some(window) = usage
            .get("size")
            .or_else(|| usage.get("contextWindow"))
            .and_then(Value::as_u64)
            .filter(|&w| w > 0)
        {
            usage_obj.insert("context_window".to_owned(), json!(window));
        }

        if ok
            && stop != "cancelled"
            && let Some(err) = inline_error
        {
            let err_text = err.to_string();
            let result = if self.last_text.is_empty() {
                err_text.clone()
            } else {
                format!("{}\n\n{err_text}", self.last_text)
            };
            out.push(json!({
                "type": "result",
                "subtype": "error_during_execution",
                "is_error": true,
                "result": result,
                "stop_reason": err.status,
                "model": self.model,
                "errors": [err_text],
                "acp_model_error": {
                    "status": err.status,
                    "code": err.code,
                    "message": err.message,
                    "not_found": err.is_not_found(),
                    "invalid_argument": err.is_invalid_argument(),
                },
                "usage": Value::Object(usage_obj),
            }));
            return out;
        }

        let fine = ok && matches!(stop.as_str(), "end_turn" | "cancelled");
        let result = if !self.last_text.is_empty() {
            self.last_text.clone()
        } else if ok {
            String::new()
        } else {
            format!("The agent refused the turn: {stop}")
        };
        let mut result_msg = json!({
            "type": "result",
            "subtype": if fine { "success" } else { "error_during_execution" },
            "is_error": !fine,
            "result": result,
            "stop_reason": stop,
            "model": self.model,
            "errors": if fine { json!([]) } else { json!([format!("Turn ended: {stop}")]) },
            "usage": Value::Object(usage_obj),
        });
        if !ok && let Some(map) = result_msg.as_object_mut() {
            if is_not_found_error(&stop) {
                map.insert(
                    "acp_model_error".to_owned(),
                    json!({
                        "status": "NOT_FOUND",
                        "code": 404,
                        "message": stop,
                        "not_found": true,
                        "invalid_argument": false,
                    }),
                );
            } else if is_invalid_argument_error(&stop) {
                map.insert(
                    "acp_model_error".to_owned(),
                    json!({
                        "status": "INVALID_ARGUMENT",
                        "code": 400,
                        "message": stop,
                        "not_found": false,
                        "invalid_argument": true,
                    }),
                );
            }
        }
        out.push(result_msg);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandbox_home_from_before_the_rename_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            sandbox_home_in(dir.path()),
            dir.path().join(".opensecond-sandbox-home")
        );
        std::fs::create_dir(dir.path().join(".emberhut-sandbox-home")).unwrap();
        assert_eq!(
            sandbox_home_in(dir.path()),
            dir.path().join(".emberhut-sandbox-home")
        );
        std::fs::create_dir(dir.path().join(".opensecond-sandbox-home")).unwrap();
        assert_eq!(
            sandbox_home_in(dir.path()),
            dir.path().join(".opensecond-sandbox-home")
        );
    }

    fn kinds(ms: &[Value]) -> Vec<String> {
        ms.iter()
            .map(|m| {
                let t = m.get("type").and_then(Value::as_str).unwrap_or_default();
                let inner = m
                    .pointer("/event/type")
                    .or_else(|| m.pointer("/message/content/0/type"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                format!("{t}:{inner}")
            })
            .collect()
    }

    #[test]
    fn a_turns_updates_become_stream_json() {
        let mut t = Translator::new(vec!["opensecond".to_owned()]);
        t.begin();
        let mut all = Vec::new();
        for u in [
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Hmm" } }),
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Run" } }),
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "ning it" } }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "name": "run_command", "kind": "execute", "status": "in_progress",
                    "title": "ls", "rawInput": { "CommandLine": "ls", "toolSummary": "List files" } }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
                    "content": [{ "type": "content", "content": { "type": "text", "text": "a b" } }] }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed" }),
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "done" } }),
        ] {
            all.extend(t.update(&u));
        }
        all.extend(t.end(&Ok(
            json!({ "stopReason": "end_turn", "usage": { "inputTokens": 10, "outputTokens": 5 } }),
        )));
        assert_eq!(
            kinds(&all),
            [
                "stream_event:content_block_start",
                "stream_event:content_block_delta",
                "assistant:thinking",
                "stream_event:content_block_start",
                "stream_event:content_block_delta",
                "stream_event:content_block_delta",
                "assistant:text",
                "assistant:tool_use",
                "user:tool_result",
                "stream_event:content_block_start",
                "stream_event:content_block_delta",
                "assistant:text",
                "stream_event:message_delta",
                "result:",
            ]
        );
        let tool = &all[7];
        assert_eq!(
            tool.pointer("/message/content/0/name"),
            Some(&json!("Bash"))
        );
        assert_eq!(
            tool.pointer("/message/content/0/input/command"),
            Some(&json!("ls"))
        );
        assert_eq!(
            tool.pointer("/message/content/0/input/description"),
            Some(&json!("List files"))
        );
        assert_eq!(
            all[8].pointer("/message/content/0/content"),
            Some(&json!("a b"))
        );
        let result = all.last().cloned().unwrap_or_default();
        assert_eq!(result.get("subtype"), Some(&json!("success")));
        assert_eq!(result.get("result"), Some(&json!("done")));
        assert_eq!(result.pointer("/usage/input_tokens"), Some(&json!(10)));
    }

    #[test]
    fn tools_read_as_claude_codes() {
        let t = Translator::new(vec!["opensecond".to_owned()]);
        let (name, input) =
            t.tool_of(&json!({ "name": "mcp_opensecond_plan_read", "rawInput": { "task": 3 } }));
        assert_eq!(
            (name.as_str(), input),
            ("mcp__opensecond__plan_read", json!({ "task": 3 }))
        );
        let (name, input) = t.tool_of(&json!({ "kind": "edit", "title": "Edit a.rs",
            "content": [{ "type": "diff", "path": "/w/a.rs", "oldText": "x", "newText": "y" }] }));
        assert_eq!(name, "Edit");
        assert_eq!(input.get("file_path"), Some(&json!("/w/a.rs")));
        assert_eq!(input.get("new_string"), Some(&json!("y")));
        let (name, _) = t.tool_of(&json!({ "kind": "read", "locations": [{ "path": "/w/b.rs" }] }));
        assert_eq!(name, "Read");
    }

    #[test]
    fn a_plan_is_a_todo_list_and_a_refusal_fails_the_turn() {
        let mut t = Translator::default();
        let out = t.update(&json!({ "sessionUpdate": "plan", "entries": [
            { "content": "Read", "status": "completed" }, { "content": "Fix", "status": "in_progress" }] }));
        assert_eq!(
            out[0].pointer("/message/content/0/name"),
            Some(&json!("TodoWrite"))
        );
        assert_eq!(
            out[0].pointer("/message/content/0/input/todos/1/status"),
            Some(&json!("in_progress"))
        );
        let end = t.end(&Err("quota exhausted".to_owned()));
        let r = end.last().cloned().unwrap_or_default();
        assert_eq!(r.get("is_error"), Some(&json!(true)));
        assert!(
            r.get("result")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .contains("quota")
        );
    }

    #[test]
    fn update_steps_becomes_todo_write_across_calls_and_updates() {
        let mut t = Translator::default();
        let out = t.update(&json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "u-1",
            "name": "update_steps",
            "status": "in_progress",
            "rawInput": {
                "steps": [
                    { "status": "done", "title": "Inspect" },
                    { "status": "in_progress", "title": "Implement" }
                ]
            }
        }));
        assert_eq!(
            out[0].pointer("/message/content/0/name"),
            Some(&json!("TodoWrite"))
        );
        assert_eq!(
            out[0].pointer("/message/content/0/input/todos/0/status"),
            Some(&json!("completed"))
        );
        assert_eq!(
            out[0].pointer("/message/content/0/input/todos/1/status"),
            Some(&json!("in_progress"))
        );
    }

    #[test]
    fn mcp_servers_become_acps_list_with_flat_schemas() {
        let servers = json!({ "opensecond": { "type": "http", "url": "http://s/mcp/runner",
            "headers": { "Authorization": "Bearer t", "x-opensecond-session": "${OPENSECOND_SESSION}" } } });
        let list = mcp_servers(
            Some(&servers),
            &[("OPENSECOND_SESSION".to_owned(), "r-1".to_owned())],
        );
        assert_eq!(list.pointer("/0/type"), Some(&json!("http")));
        assert_eq!(list.pointer("/0/name"), Some(&json!("opensecond")));
        let headers = list.pointer("/0/headers").cloned().unwrap_or_default();
        assert!(headers.as_array().is_some_and(|h| {
            h.contains(&json!({ "name": "x-opensecond-session", "value": "r-1" }))
        }));
        assert!(
            headers
                .as_array()
                .is_some_and(|h| h.contains(&json!({ "name": SCHEMAS_HEADER, "value": "flat" })))
        );
    }

    #[test]
    fn a_model_takes_its_effort_when_the_agent_has_it() {
        let available = vec![
            "gemini-4-neon-high".to_owned(),
            "gemini-4-neon-xhigh".to_owned(),
        ];
        assert_eq!(
            model_at("gemini-4-neon", Some("high"), &available),
            "gemini-4-neon-high"
        );
        assert_eq!(
            model_at("gemini-4-neon", Some("max"), &available),
            "gemini-4-neon-xhigh"
        );
        assert_eq!(
            model_at("gemini-pro-orchestrator-neon", Some("high"), &available),
            "gemini-pro-orchestrator-neon"
        );
    }

    #[test]
    fn permission_answers_pick_their_option() {
        let options = vec![
            json!({ "optionId": "a", "kind": "allow_always" }),
            json!({ "optionId": "b", "kind": "allow_once" }),
            json!({ "optionId": "c", "kind": "reject_once" }),
        ];
        assert_eq!(
            permission_answer(&options, true),
            json!({ "outcome": { "outcome": "selected", "optionId": "b" } })
        );
        assert_eq!(
            permission_answer(&options, false),
            json!({ "outcome": { "outcome": "selected", "optionId": "c" } })
        );
        assert_eq!(
            permission_answer(&[], true),
            json!({ "outcome": { "outcome": "cancelled" } })
        );
    }

    #[test]
    fn dont_ask_mode_allows_only_opensecond_tools() {
        let options = vec![
            json!({ "optionId": "a", "kind": "allow_once" }),
            json!({ "optionId": "r", "kind": "reject_once" }),
        ];
        assert!(acp_tool_allowed_dont_ask("mcp__opensecond__send_file"));
        assert!(!acp_tool_allowed_dont_ask("Bash"));
        assert!(!acp_tool_allowed_dont_ask("Edit"));
        assert_eq!(
            permission_answer(&options, acp_tool_allowed_dont_ask("Bash")),
            json!({ "outcome": { "outcome": "selected", "optionId": "r" } })
        );
    }

    #[test]
    fn usage_update_and_prompt_usage_translate_context_messages() {
        let mut t = Translator::new(vec!["opensecond".to_owned()]);
        t.set_model(Some("gemini-pro-orchestrator-neon".to_owned()));
        t.begin();
        let with_size = t.update(&json!({
            "sessionUpdate": "usage_update",
            "used": 14_388,
            "size": 1_000_000,
        }));
        assert_eq!(with_size.len(), 1);
        assert_eq!(with_size[0]["type"], "system");
        assert_eq!(with_size[0]["subtype"], "context_usage");
        assert_eq!(with_size[0]["used"], 14_388);
        assert_eq!(with_size[0]["size"], 1_000_000);
        assert_eq!(with_size[0]["model"], "gemini-pro-orchestrator-neon");

        let without_size = t.update(&json!({
            "sessionUpdate": "usage_update",
            "used": 16_000,
        }));
        assert_eq!(without_size.len(), 1);
        assert_eq!(without_size[0]["used"], 16_000);
        assert!(without_size[0]["size"].is_null());

        let end = t.end(&Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 1200,
                "cachedReadTokens": 800,
                "cachedWriteTokens": 100,
                "outputTokens": 50,
                "totalTokens": 2150
            }
        })));
        let res = end.last().unwrap();
        assert_eq!(res["model"], "gemini-pro-orchestrator-neon");
        assert_eq!(res["usage"]["total_tokens"], 2150);
    }

    /// The agent's side of a piped ACP agent: what the runner sent, and a way to answer.
    struct StandIn {
        from_runner: tokio::io::Lines<tokio::io::BufReader<tokio::io::DuplexStream>>,
        to_runner: tokio::io::DuplexStream,
    }

    impl StandIn {
        async fn recv(&mut self) -> Value {
            let line = tokio::time::timeout(Duration::from_secs(5), self.from_runner.next_line())
                .await
                .expect("the runner sent nothing")
                .unwrap()
                .expect("the runner's input ended");
            serde_json::from_str(&line).unwrap()
        }

        /// The next request, which must be `method`: its id and params.
        async fn expect(&mut self, method: &str) -> (Value, Value) {
            let m = self.recv().await;
            assert_eq!(m["method"], method, "{m}");
            (m["id"].clone(), m["params"].clone())
        }

        async fn send(&mut self, m: Value) {
            use tokio::io::AsyncWriteExt as _;
            let mut b = m.to_string().into_bytes();
            b.push(b'\n');
            self.to_runner.write_all(&b).await.unwrap();
        }

        async fn answer(&mut self, id: &Value, result: Value) {
            self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
                .await;
        }

        async fn fail(&mut self, id: &Value, code: i64, message: &str) {
            self.send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }))
                .await;
        }

        async fn update(&mut self, update: Value) {
            self.send(json!({ "jsonrpc": "2.0", "method": "session/update",
                "params": { "sessionId": "s-1", "update": update } }))
                .await;
        }

        /// Answers `initialize` with `answer`, and the new session with `s-1`.
        async fn start(&mut self, answer: Value) {
            let (id, params) = self.expect("initialize").await;
            assert_eq!(params["protocolVersion"], 2);
            assert_eq!(params["clientInfo"]["name"], "opensecond-runner");
            self.answer(&id, answer).await;
            let (id, _) = self.expect("session/new").await;
            self.answer(
                &id,
                json!({ "sessionId": "s-1",
                "models": { "currentModelId": "m", "availableModels": [{ "modelId": "m" }] } }),
            )
            .await;
        }
    }

    fn launched(launch: &Launch) -> (Agent, mpsc::UnboundedReceiver<AgentOutput>, StandIn) {
        use tokio::io::AsyncBufReadExt as _;
        let (runner_in, agent_in) = tokio::io::duplex(1 << 16);
        let (agent_out, runner_out) = tokio::io::duplex(1 << 16);
        let (agent, out) = piped(runner_in, runner_out, launch);
        let stand_in = StandIn {
            from_runner: tokio::io::BufReader::new(agent_in).lines(),
            to_runner: agent_out,
        };
        (agent, out, stand_in)
    }

    async fn next(out: &mut mpsc::UnboundedReceiver<AgentOutput>) -> AgentOutput {
        tokio::time::timeout(Duration::from_secs(5), out.recv())
            .await
            .expect("the runner heard nothing")
            .expect("the output ended")
    }

    async fn message(out: &mut mpsc::UnboundedReceiver<AgentOutput>) -> Value {
        match next(out).await {
            AgentOutput::Message(m) => m,
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_kept_session_that_cant_be_resumed_is_new_with_a_preface() {
        let launch = Launch {
            cwd: PathBuf::from("/w"),
            session: SessionStart::Resume("old".to_owned()),
            model: Some("gemini-4-neon".to_owned()),
            effort: Some("high".to_owned()),
            append_system_prompt: Some("Be brief.".to_owned()),
            ..Launch::default()
        };
        let (agent, mut out, mut a) = launched(&launch);
        let (id, _) = a.expect("initialize").await;
        a.answer(&id, json!({ "protocolVersion": 1 })).await;
        let (id, p) = a.expect("session/resume").await;
        assert_eq!(p["sessionId"], "old");
        assert_eq!(p["cwd"], "/w");
        assert_eq!(
            p["_meta"]["antigravity"]["systemPrompt"]["append"],
            "Be brief."
        );
        a.fail(&id, -32002, "no such session").await;
        let (id, p) = a.expect("session/new").await;
        assert!(p.get("sessionId").is_none());
        a.answer(&id, json!({ "sessionId": "s-1", "models": { "currentModelId": "gemini-4-neon",
            "availableModels": [{ "modelId": "gemini-4-neon-high" }, { "modelId": "gemini-4-neon" }] } }))
            .await;
        let (id, p) = a.expect("session/set_model").await;
        assert_eq!(
            p,
            json!({ "sessionId": "s-1", "modelId": "gemini-4-neon-high" })
        );
        a.answer(&id, json!({})).await;
        let init = message(&mut out).await;
        assert_eq!(init["subtype"], "init");
        assert_eq!(init["session_id"], "s-1");
        assert_eq!(init["resumed"], false);
        assert_eq!(init["model"], "gemini-4-neon-high");
        assert_eq!(
            init["models"],
            json!(["gemini-4-neon-high", "gemini-4-neon"])
        );
        agent.say("Hello").await.unwrap();
        let (_, p) = a.expect("session/prompt").await;
        let text = p["prompt"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("(This session's earlier conversation couldn't be resumed"));
        assert!(text.ends_with("\n\nHello"));
    }

    #[tokio::test]
    async fn a_kept_session_is_loaded_when_the_agent_loads_but_doesnt_resume() {
        let launch = Launch {
            session: SessionStart::Resume("old".to_owned()),
            ..Launch::default()
        };
        let (agent, mut out, mut a) = launched(&launch);
        let (id, _) = a.expect("initialize").await;
        a.answer(
            &id,
            json!({ "protocolVersion": 2, "agentCapabilities": { "loadSession": true } }),
        )
        .await;
        let (id, p) = a.expect("session/load").await;
        assert_eq!(p["sessionId"], "old");
        a.send(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "old",
            "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "from before" } } } }))
            .await;
        a.answer(&id, json!({ "models": { "currentModelId": "m" } }))
            .await;
        let init = message(&mut out).await;
        assert_eq!(init["session_id"], "old");
        assert_eq!(init["resumed"], true);
        assert_eq!(init["model"], "m");
        // The replay isn't a turn: the next message is the new turn's.
        agent.say("Next").await.unwrap();
        let (id, p) = a.expect("session/prompt").await;
        assert_eq!(p["prompt"][0]["text"], "Next", "no preface after a load");
        a.answer(&id, json!({ "stopReason": "end_turn" })).await;
        let result = message(&mut out).await;
        assert_eq!(result["type"], "result");
    }

    #[tokio::test]
    async fn an_agent_that_says_it_resumes_is_resumed() {
        let launch = Launch {
            session: SessionStart::Resume("old".to_owned()),
            ..Launch::default()
        };
        let (_agent, mut out, mut a) = launched(&launch);
        let (id, _) = a.expect("initialize").await;
        a.answer(
            &id,
            json!({ "protocolVersion": 1, "agentCapabilities": {
            "loadSession": true, "sessionCapabilities": { "resume": {} } } }),
        )
        .await;
        let (id, _) = a.expect("session/resume").await;
        a.answer(&id, json!({})).await;
        let init = message(&mut out).await;
        assert_eq!(init["resumed"], true);
    }

    #[tokio::test]
    async fn a_session_that_needs_signing_in_names_the_ways() {
        let (_agent, mut out, mut a) = launched(&Launch::default());
        let (id, _) = a.expect("initialize").await;
        a.answer(
            &id,
            json!({ "protocolVersion": 1, "authMethods": [
            { "id": "oauth-personal", "name": "Log in with Google" }] }),
        )
        .await;
        let (id, _) = a.expect("session/new").await;
        a.fail(
            &id,
            opensecond_acp::AUTH_REQUIRED,
            "Authentication required",
        )
        .await;
        let AgentOutput::Exited { why } = next(&mut out).await else {
            panic!("the agent didn't end");
        };
        assert!(why.contains("signing in"), "{why}");
        assert!(why.contains("Log in with Google (oauth-personal)"), "{why}");
        // No sign-in is attempted for it.
        let sent =
            tokio::time::timeout(Duration::from_millis(100), a.from_runner.next_line()).await;
        assert!(!matches!(sent, Ok(Ok(Some(_)))), "{sent:?}");
    }

    #[tokio::test]
    async fn a_refused_start_says_why() {
        let (_agent, mut out, mut a) = launched(&Launch::default());
        let (id, _) = a.expect("initialize").await;
        a.answer(&id, json!({ "protocolVersion": 7 })).await;
        let AgentOutput::Exited { why } = next(&mut out).await else {
            panic!("the agent didn't end");
        };
        assert!(why.starts_with("the agent refused to start:"), "{why}");
        assert!(why.contains("version 7"), "{why}");

        let (_agent, mut out, mut a) = launched(&Launch::default());
        a.start(json!({ "protocolVersion": 1 })).await;
        drop(message(&mut out).await);
        drop(a);
        let AgentOutput::Exited { why } = next(&mut out).await else {
            panic!("the agent didn't end");
        };
        assert_eq!(why, "its output ended");
    }

    #[tokio::test]
    async fn a_turn_streams_then_ends_and_an_interrupt_cancels_it() {
        let (agent, mut out, mut a) = launched(&Launch::default());
        a.start(json!({ "protocolVersion": 1 })).await;
        assert_eq!(message(&mut out).await["model"], "m");
        // Updates outside a turn are not the turn's.
        a.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "stray" } }))
            .await;
        // A request answered after it: the driver has taken the update before the turn begins.
        a.send(json!({ "jsonrpc": "2.0", "id": "sync", "method": "_x/ping", "params": {} }))
            .await;
        assert_eq!(a.recv().await["id"], "sync");
        agent.say("Go").await.unwrap();
        agent.say("Then this").await.unwrap();
        let (id, _) = a.expect("session/prompt").await;
        a.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Working" } }))
            .await;
        agent.interrupt().await.unwrap();
        let cancel = a.recv().await;
        assert_eq!(cancel["method"], "session/cancel");
        assert_eq!(cancel["params"]["sessionId"], "s-1");
        a.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": " stopped" } }))
            .await;
        a.answer(&id, json!({ "stopReason": "cancelled" })).await;
        let mut seen = Vec::new();
        loop {
            let m = message(&mut out).await;
            let done = m["type"] == "result";
            seen.push(m);
            if done {
                break;
            }
        }
        let text: String = seen
            .iter()
            .filter_map(|m| m.pointer("/event/delta/text").and_then(Value::as_str))
            .collect();
        assert_eq!(
            text, "Working stopped",
            "every update before the answer, none before the turn"
        );
        let result = seen.last().unwrap();
        assert_eq!(result["subtype"], "success");
        assert_eq!(result["stop_reason"], "cancelled");
        assert_eq!(result["result"], "Working stopped");
        // The queued message is the next turn.
        let (id, p) = a.expect("session/prompt").await;
        assert_eq!(p["prompt"][0]["text"], "Then this");
        a.fail(&id, -32603, "quota exhausted").await;
        let result = message(&mut out).await;
        assert_eq!(result["is_error"], true);
        assert_eq!(result["stop_reason"], "quota exhausted");
    }

    #[tokio::test]
    async fn permissions_follow_the_launch() {
        let permission = |id: u64, tool: &str| {
            json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": {
                "sessionId": "s-1", "toolCall": { "toolCallId": format!("c{id}"), "name": tool, "kind": "other" },
                "options": [{ "optionId": "yes", "kind": "allow_once" }, { "optionId": "no", "kind": "reject_once" }] } })
        };
        // Bypassing: every tool is allowed.
        let (_agent, mut out, mut a) = launched(&Launch::default());
        a.start(json!({ "protocolVersion": 1 })).await;
        drop(message(&mut out).await);
        a.send(permission(1, "run_command")).await;
        assert_eq!(a.recv().await["result"]["outcome"]["optionId"], "yes");
        // Files and terminals are refused, and so is a request the runner doesn't know.
        for (id, method) in [
            (2, "fs/read_text_file"),
            (3, "terminal/create"),
            (4, "_x/ask"),
        ] {
            a.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": {} }))
                .await;
            let m = a.recv().await;
            assert_eq!(m["id"], id);
            assert_eq!(m["error"]["code"], METHOD_NOT_FOUND);
        }

        // Don't ask: only opensecond's tools.
        let launch = Launch {
            permission_mode: Some("dontAsk".to_owned()),
            mcp_servers: Some(json!({ "opensecond": { "type": "http", "url": "http://s" } })),
            ..Launch::default()
        };
        let (_agent, mut out, mut a) = launched(&launch);
        a.start(json!({ "protocolVersion": 1 })).await;
        drop(message(&mut out).await);
        a.send(permission(1, "run_command")).await;
        assert_eq!(a.recv().await["result"]["outcome"]["optionId"], "no");
        a.send(permission(2, "mcp_opensecond_task_note")).await;
        assert_eq!(a.recv().await["result"]["outcome"]["optionId"], "yes");

        // Asking the runner: the question goes out, and its answer comes back.
        let launch = Launch {
            ask_runner: true,
            ..Launch::default()
        };
        let (agent, mut out, mut a) = launched(&launch);
        a.start(json!({ "protocolVersion": 1 })).await;
        drop(message(&mut out).await);
        a.send(permission(5, "run_command")).await;
        let AgentOutput::Permission {
            request_id,
            tool,
            tool_use_id,
            ..
        } = next(&mut out).await
        else {
            panic!("no question");
        };
        assert_eq!(request_id, "5");
        assert_eq!(tool, "run_command");
        assert_eq!(tool_use_id.as_deref(), Some("c5"));
        agent
            .answer(&request_id, Err("no".to_owned()))
            .await
            .unwrap();
        let m = a.recv().await;
        assert_eq!(m["id"], 5);
        assert_eq!(m["result"]["outcome"]["optionId"], "no");
    }

    #[tokio::test]
    async fn the_agents_requests_are_answered_while_it_starts() {
        let (_agent, mut out, mut a) = launched(&Launch::default());
        let (id, _) = a.expect("initialize").await;
        a.send(
            json!({ "jsonrpc": "2.0", "id": "early", "method": "session/request_permission",
            "params": { "options": [{ "optionId": "ok", "kind": "allow_once" }] } }),
        )
        .await;
        let m = a.recv().await;
        assert_eq!(m["id"], "early");
        assert_eq!(m["result"]["outcome"]["optionId"], "ok");
        a.answer(&id, json!({ "protocolVersion": 1 })).await;
        let (id, _) = a.expect("session/new").await;
        a.answer(&id, json!({ "sessionId": "s-1" })).await;
        assert_eq!(message(&mut out).await["subtype"], "init");
    }

    #[test]
    fn translator_converts_inline_acp_not_found_to_structured_error_without_assistant_leak() {
        let mut tr = Translator::new(Vec::new());
        tr.begin();
        let _ = tr.update(&json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n" }
        }));
        let end = tr.end(&Ok(json!({ "stopReason": "end_turn" })));
        assert!(
            !end.iter().any(|m| m["type"] == "assistant"),
            "raw ⚠ line must not be emitted as assistant text: {end:?}"
        );
        let result = end.last().unwrap();
        assert_eq!(result["type"], "result");
        assert_eq!(result["subtype"], "error_during_execution");
        assert_eq!(result["is_error"], true);
        assert_eq!(result["acp_model_error"]["not_found"], true);
        assert_eq!(result["acp_model_error"]["code"], 404);
        assert!(!result["result"].as_str().unwrap().contains('⚠'));

        // Partial prose before the inline error is preserved while stripping the raw warning line.
        let mut tr_partial = Translator::new(Vec::new());
        tr_partial.begin();
        let _ = tr_partial.update(&json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "Partial update.\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n" }
        }));
        let end_partial = tr_partial.end(&Ok(json!({ "stopReason": "end_turn" })));
        let assistant_msg = end_partial
            .iter()
            .find(|m| m["type"] == "assistant")
            .expect("partial text preserved");
        assert_eq!(
            assistant_msg["message"]["content"][0]["text"],
            "Partial update."
        );
        assert_eq!(end_partial.last().unwrap()["is_error"], true);

        // Normal prose mentioning NOT_FOUND without the leading warning marker stays successful.
        let mut tr_prose = Translator::new(Vec::new());
        tr_prose.begin();
        let _ = tr_prose.update(&json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "Investigated NOT_FOUND (code 404): Requested entity was not found." }
        }));
        let end_prose = tr_prose.end(&Ok(json!({ "stopReason": "end_turn" })));
        assert_eq!(end_prose.last().unwrap()["is_error"], false);
        assert_eq!(end_prose.last().unwrap()["subtype"], "success");
    }

    #[test]
    fn translator_converts_inline_and_rpc_invalid_argument_to_structured_error() {
        let mut tr_inline = Translator::new(Vec::new());
        tr_inline.begin();
        let _ = tr_inline.update(&json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "\n⚠ INVALID_ARGUMENT (code 400): Request contains an invalid argument.\n" }
        }));
        let end_inline = tr_inline.end(&Ok(json!({ "stopReason": "end_turn" })));
        assert!(
            !end_inline.iter().any(|m| m["type"] == "assistant"),
            "raw ⚠ line must not be emitted as assistant text: {end_inline:?}"
        );
        let result_inline = end_inline.last().unwrap();
        assert_eq!(result_inline["is_error"], true);
        assert_eq!(result_inline["acp_model_error"]["invalid_argument"], true);
        assert_eq!(result_inline["acp_model_error"]["not_found"], false);
        assert_eq!(result_inline["acp_model_error"]["code"], 400);
        assert!(!result_inline["result"].as_str().unwrap().contains('⚠'));

        let mut tr_rpc = Translator::new(Vec::new());
        tr_rpc.begin();
        let end_rpc = tr_rpc.end(&Err(
            "transport error (InvalidArgument, HTTP 400): Request contains an invalid argument."
                .to_owned(),
        ));
        let result_rpc = end_rpc.last().unwrap();
        assert_eq!(result_rpc["is_error"], true);
        assert_eq!(result_rpc["acp_model_error"]["invalid_argument"], true);
        assert_eq!(result_rpc["acp_model_error"]["not_found"], false);
        assert_eq!(result_rpc["acp_model_error"]["code"], 400);
        assert!(!result_rpc["result"].as_str().unwrap().contains('⚠'));
    }

    #[tokio::test]
    async fn resumed_session_opens_fresh_when_set_model_returns_not_found() {
        let launch = Launch {
            session: SessionStart::Resume("stale-id".to_owned()),
            model: Some("gemini-4-neon".to_owned()),
            ..Launch::default()
        };
        let (agent, mut out, mut a) = launched(&launch);
        let (id, _) = a.expect("initialize").await;
        a.answer(&id, json!({ "protocolVersion": 1 })).await;
        let (id, p) = a.expect("session/resume").await;
        assert_eq!(p["sessionId"], "stale-id");
        a.answer(&id, json!({})).await;
        let (id, p) = a.expect("session/set_model").await;
        assert_eq!(p["sessionId"], "stale-id");
        a.fail(
            &id,
            -32002,
            "NOT_FOUND (code 404): Requested entity was not found.",
        )
        .await;

        let (id, _) = a.expect("session/new").await;
        a.answer(&id, json!({ "sessionId": "fresh-1" })).await;
        let (id, p) = a.expect("session/set_model").await;
        assert_eq!(p["sessionId"], "fresh-1");
        a.answer(&id, json!({})).await;

        let init = message(&mut out).await;
        assert_eq!(init["subtype"], "init");
        assert_eq!(init["session_id"], "fresh-1");
        assert_eq!(init["resumed"], false);
        agent.say("Continue").await.unwrap();
        let (_, p) = a.expect("session/prompt").await;
        assert!(
            p["prompt"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("(This session's earlier conversation couldn't be resumed")
        );
    }

    #[tokio::test]
    async fn in_place_set_model_resolves_effort_updates_translator_and_skips_noop() {
        let launch = Launch {
            model: Some("gemini-helium".to_owned()),
            effort: Some("low".to_owned()),
            ..Launch::default()
        };
        let (agent, mut out, mut a) = launched(&launch);
        let (id, _) = a.expect("initialize").await;
        a.answer(&id, json!({ "protocolVersion": 1 })).await;
        let (id, _) = a.expect("session/new").await;
        a.answer(
            &id,
            json!({
                "sessionId": "s-1",
                "models": {
                    "currentModelId": "gemini-helium-low",
                    "availableModels": [
                        { "modelId": "gemini-helium-low" },
                        { "modelId": "gemini-helium-medium" },
                        { "modelId": "gemini-4-neon-medium" }
                    ]
                }
            }),
        )
        .await;
        let (id, p) = a.expect("session/set_model").await;
        assert_eq!(p["modelId"], "gemini-helium-low");
        a.answer(&id, json!({})).await;
        assert_eq!(message(&mut out).await["model"], "gemini-helium-low");

        // Same resolved model is a no-op with no RPC traffic.
        let noop = agent
            .reconfigure(LiveReconfigure::Model {
                model: "gemini-helium".to_owned(),
                effort: Some("low".to_owned()),
            })
            .await
            .unwrap();
        assert_eq!(
            noop,
            ReconfigureResult::Applied {
                model: Some("gemini-helium-low".to_owned()),
            }
        );

        let agent_c = agent.clone();
        let switch_helium = tokio::spawn(async move {
            agent_c
                .reconfigure(LiveReconfigure::Model {
                    model: "gemini-helium".to_owned(),
                    effort: Some("medium".to_owned()),
                })
                .await
        });
        let (id, p) = a.expect("session/set_model").await;
        assert_eq!(
            p,
            json!({ "sessionId": "s-1", "modelId": "gemini-helium-medium" })
        );
        a.answer(&id, json!({})).await;
        assert_eq!(
            switch_helium.await.unwrap().unwrap(),
            ReconfigureResult::Applied {
                model: Some("gemini-helium-medium".to_owned()),
            }
        );

        let agent_c = agent.clone();
        let switch_neon = tokio::spawn(async move {
            agent_c
                .reconfigure(LiveReconfigure::Model {
                    model: "gemini-4-neon".to_owned(),
                    effort: Some("medium".to_owned()),
                })
                .await
        });
        let (id, p) = a.expect("session/set_model").await;
        assert_eq!(
            p,
            json!({ "sessionId": "s-1", "modelId": "gemini-4-neon-medium" })
        );
        a.answer(&id, json!({})).await;
        assert_eq!(
            switch_neon.await.unwrap().unwrap(),
            ReconfigureResult::Applied {
                model: Some("gemini-4-neon-medium".to_owned()),
            }
        );

        agent.say("Hi").await.unwrap();
        let (id, _) = a.expect("session/prompt").await;
        a.answer(&id, json!({ "stopReason": "end_turn" })).await;
        let result = message(&mut out).await;
        assert_eq!(result["type"], "result");
        assert_eq!(result["model"], "gemini-4-neon-medium");
    }

    #[tokio::test]
    async fn in_place_set_model_failure_returns_error_without_killing_driver() {
        let (agent, mut out, mut a) = launched(&Launch::default());
        a.start(json!({ "protocolVersion": 1 })).await;
        drop(message(&mut out).await);

        let agent_c = agent.clone();
        let fail_call = tokio::spawn(async move {
            agent_c
                .reconfigure(LiveReconfigure::Model {
                    model: "missing-model".to_owned(),
                    effort: None,
                })
                .await
        });
        let (id, p) = a.expect("session/set_model").await;
        assert_eq!(p["modelId"], "missing-model");
        a.fail(&id, -32601, "method not found").await;
        match fail_call.await.unwrap() {
            Err(EngineError::Refused { subtype, why }) => {
                assert_eq!(subtype, "session/set_model");
                assert!(why.contains("method not found"), "{why}");
            }
            other => panic!("expected refused set_model error, got {other:?}"),
        }

        // The live session remains healthy after a refused set_model call.
        agent.say("Still alive").await.unwrap();
        let (id, _) = a.expect("session/prompt").await;
        a.answer(&id, json!({ "stopReason": "end_turn" })).await;
        let result = message(&mut out).await;
        assert_eq!(result["subtype"], "success");
    }

    #[tokio::test]
    async fn in_place_permission_toggle_switches_ask_dont_ask_and_bypass_without_restart() {
        let permission = |id: u64, tool: &str| {
            json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": {
                "sessionId": "s-1", "toolCall": { "toolCallId": format!("c{id}"), "name": tool, "kind": "other" },
                "options": [{ "optionId": "yes", "kind": "allow_once" }, { "optionId": "no", "kind": "reject_once" }] } })
        };
        let launch = Launch {
            ask_runner: true,
            permission_mode: Some("ask".to_owned()),
            mcp_servers: Some(json!({ "opensecond": { "type": "http", "url": "http://s" } })),
            ..Launch::default()
        };
        let (agent, mut out, mut a) = launched(&launch);
        a.start(json!({ "protocolVersion": 1 })).await;
        drop(message(&mut out).await);

        // ask -> forwards to runner
        a.send(permission(1, "run_command")).await;
        let AgentOutput::Permission { request_id, .. } = next(&mut out).await else {
            panic!("expected runner permission prompt");
        };
        agent
            .answer(&request_id, Err("denied".to_owned()))
            .await
            .unwrap();
        assert_eq!(a.recv().await["result"]["outcome"]["optionId"], "no");

        // dontAsk -> rejects non-opensecond tool without prompting runner
        assert_eq!(
            agent
                .reconfigure(LiveReconfigure::Permission(PermissionPolicy {
                    mode: Some("dontAsk".to_owned()),
                    ask_runner: false,
                }))
                .await
                .unwrap(),
            ReconfigureResult::Applied { model: None }
        );
        a.send(permission(2, "run_command")).await;
        assert_eq!(a.recv().await["result"]["outcome"]["optionId"], "no");
        a.send(permission(3, "mcp_opensecond_task_note")).await;
        assert_eq!(a.recv().await["result"]["outcome"]["optionId"], "yes");

        // None (bypass) -> allows tools directly
        assert_eq!(
            agent
                .reconfigure(LiveReconfigure::Permission(PermissionPolicy {
                    mode: None,
                    ask_runner: false,
                }))
                .await
                .unwrap(),
            ReconfigureResult::Applied { model: None }
        );
        a.send(permission(4, "run_command")).await;
        assert_eq!(a.recv().await["result"]["outcome"]["optionId"], "yes");

        // Back to ask -> forwards to runner again on the same connection
        assert_eq!(
            agent
                .reconfigure(LiveReconfigure::Permission(PermissionPolicy {
                    mode: Some("ask".to_owned()),
                    ask_runner: true,
                }))
                .await
                .unwrap(),
            ReconfigureResult::Applied { model: None }
        );
        a.send(permission(5, "run_command")).await;
        let AgentOutput::Permission { request_id, .. } = next(&mut out).await else {
            panic!("expected runner permission prompt after switching back to ask");
        };
        agent.answer(&request_id, Ok(json!({}))).await.unwrap();
        assert_eq!(a.recv().await["result"]["outcome"]["optionId"], "yes");
    }
}
