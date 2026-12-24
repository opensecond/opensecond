//! The coding agent a session runs, behind [`Engine`]: Claude Code ([`claude::ClaudeCode`],
//! through its own command line) or an agent speaking the Agent Client Protocol
//! ([`acp::AcpAgent`], such as `agy acp`); [`switch::Engines`] picks one per session by its model.
//!
//! An engine starts an [`Agent`]: one process that takes the session's turns as user messages,
//! streams back what it does as JSON messages, answers control requests (interrupt, its account,
//! its use) and asks for permission when a tool needs someone to answer. The messages are
//! Claude Code's stream-json; the ACP engine translates its own into the same shapes, and how
//! each call reaches the process is the engine's [`Control`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::{Mutex, mpsc, oneshot};

pub mod acp;
pub mod claude;
pub mod codex;
pub mod opencode;
pub mod sandbox;
pub mod strategy;
pub mod switch;

pub use strategy::{
    CompactStrategy, DEFAULT_ACP_AUTO_COMPACT_WINDOW, DriverStrategy, ReconfigureStrategy,
};

/// What an agent process is started with.
#[derive(Debug, Clone, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent launch flags matching the runner wire protocol"
)]
pub struct Launch {
    /// The folder it works in.
    pub cwd: PathBuf,
    /// Variables to set, on top of the runner's own environment.
    pub set_env: Vec<(String, String)>,
    /// Variables to remove from the runner's environment.
    pub remove_env: Vec<String>,
    /// The model, as the agent takes it.
    pub model: Option<String>,
    /// The effort (`low` … `max`).
    pub effort: Option<String>,
    /// Resume this agent session (its transcript exists), or start one with this id.
    pub session: SessionStart,
    /// Text appended to the agent's own system prompt.
    pub append_system_prompt: Option<String>,
    /// Path to a file whose contents are appended to the agent's own system prompt
    /// (`--append-system-prompt-file`). When set, Claude Code reads the prompt from disk instead
    /// of taking it inline in `argv`.
    pub append_system_prompt_file: Option<PathBuf>,
    /// Settings on top of the account's own, as JSON.
    pub settings: Option<Value>,
    /// MCP servers it gets, as an `mcpServers` object.
    pub mcp_servers: Option<Value>,
    /// Folders it may reach besides its own.
    pub add_dirs: Vec<PathBuf>,
    /// Tools taken out of its reach.
    pub disallowed_tools: Vec<String>,
    /// Whether permission questions come to the runner (`can_use_tool`), so a question for the
    /// owner can go to their app.
    pub ask_runner: bool,
    /// Permission mode override (e.g. `"ask"` or `"dontAsk"` for room sessions); `None` uses
    /// `bypassPermissions`.
    pub permission_mode: Option<String>,
    /// Whether its words and thinking stream as they're written.
    pub partial_messages: bool,
    /// Only the MCP servers given here, none of the folder's or the account's (a probe).
    pub strict_mcp: bool,
    /// The provider instance it runs as: an account's id (none: the ACP agent's instance is
    /// found by its model). [`switch::Engines`] gives it that instance's program, arguments and
    /// environment.
    pub instance: Option<String>,
    /// The program to start in place of the engine's own (an instance's).
    pub program: Option<PathBuf>,
    /// An instance's literal arguments, given before the engine's own (so the runner's own
    /// flags have the last word).
    pub program_args: Vec<String>,
    /// Clear inherited environment variables, keeping only `set_env`.
    pub clear_env: bool,
    /// OS sandbox mode to wrap the spawned process in.
    pub sandbox: Option<opensecond_core::providers::SandboxMode>,
    /// Read-only install directory mounted into the sandbox for the tool binaries.
    pub sandbox_install_dir: Option<PathBuf>,
    /// Isolated writable home directory mounted into the sandbox.
    pub sandbox_home: Option<PathBuf>,
    /// Claude Code auto-compact window in tokens (`CLAUDE_CODE_AUTO_COMPACT_WINDOW`).
    pub auto_compact_window: Option<u32>,
    /// Model ids previously advertised by the agent, used to resolve reasoning variants on resume.
    pub known_models: Vec<String>,
}

/// How an agent session starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SessionStart {
    /// A new session the agent picks the id of (a probe).
    #[default]
    Fresh,
    /// A new session with this id.
    New(String),
    /// The session with this id, from its transcript.
    Resume(String),
}

/// What an agent process sends the runner.
#[derive(Debug)]
pub enum AgentOutput {
    /// A stream-json message (system, assistant, user, result, `stream_event`, rate limits…).
    Message(Value),
    /// A tool needs permission: answer it with [`Agent::answer`].
    Permission {
        /// The request's id.
        request_id: String,
        /// The tool.
        tool: String,
        /// Its input.
        input: Value,
        /// Its call's id, when the agent gives it.
        tool_use_id: Option<String>,
    },
    /// The process ended.
    Exited {
        /// Why, in words (its exit status and the end of what it wrote to stderr).
        why: String,
    },
}

/// An engine failure.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EngineError {
    /// The agent's command didn't start.
    #[error("cannot start {command}: {source}")]
    Start {
        /// The command.
        command: String,
        /// Why.
        source: std::io::Error,
    },
    /// Writing to the agent failed (it has ended).
    #[error("the agent isn't taking input: {0}")]
    Write(std::io::Error),
    /// A control request got no answer in time.
    #[error("the agent didn't answer {0} in time")]
    Timeout(String),
    /// A control request was refused.
    #[error("the agent refused {subtype}: {why}")]
    Refused {
        /// The request.
        subtype: String,
        /// What it said.
        why: String,
    },
    /// The agent ended before answering.
    #[error("the agent ended")]
    Ended,
}

/// A coding agent the runner can start sessions on.
pub trait Engine: Send + Sync + std::fmt::Debug {
    /// Starts an agent process; its output comes on the returned receiver.
    ///
    /// # Errors
    /// The process can't be started.
    fn start(
        &self,
        launch: &Launch,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError>;
}

/// Where the runner writes to an agent.
pub(crate) type Input = Box<dyn tokio::io::AsyncWrite + Send + Unpin>;

pub(crate) type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>>;

/// Permission policy applied on a live agent session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionPolicy {
    /// Permission mode override (`"ask"`, `"dontAsk"`, or `None` for full access).
    pub mode: Option<String>,
    /// Whether permission prompts are forwarded to the runner.
    pub ask_runner: bool,
}

/// A live configuration update requested for a running agent session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveReconfigure {
    /// Switch the active model and optional reasoning effort.
    Model {
        /// The model id to select.
        model: String,
        /// Optional reasoning/effort level.
        effort: Option<String>,
    },
    /// Update the runtime permission policy.
    Permission(PermissionPolicy),
}

/// Outcome of attempting to reconfigure a live agent session in-place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconfigureResult {
    /// The change was applied directly on the running agent without restarting.
    Applied {
        /// Resolved model identifier when a model change succeeded.
        model: Option<String>,
    },
    /// This agent requires a process restart to apply the change.
    RestartRequired,
}

/// How the runner drives one kind of agent process: what [`Agent`]'s calls become on its
/// protocol (Claude Code's stream-json, the Agent Client Protocol's JSON-RPC).
pub trait Control: Send + Sync {
    /// Sends a user message: the agent takes it as its next turn (queued behind a running one).
    fn say<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<(), EngineError>>;
    /// Sends a control request and waits (up to `within`) for its answer.
    fn request(
        &self,
        request: Value,
        within: Duration,
    ) -> BoxFuture<'_, Result<Value, EngineError>>;
    /// Ends the running turn (queued messages stay).
    fn interrupt(&self) -> BoxFuture<'_, Result<(), EngineError>>;
    /// Answers a permission question: allowed as asked, or denied with words the agent reads.
    fn answer<'a>(
        &'a self,
        request_id: &'a str,
        allow: Result<Value, String>,
    ) -> BoxFuture<'a, Result<(), EngineError>>;
    /// Applies a live model or permission update when supported by the driver protocol.
    fn reconfigure(
        &self,
        _change: LiveReconfigure,
    ) -> BoxFuture<'_, Result<ReconfigureResult, EngineError>> {
        Box::pin(async { Ok(ReconfigureResult::RestartRequired) })
    }
    /// Stops the process now (a running turn is cut off).
    fn close(&self) -> BoxFuture<'_, ()>;
}

/// A running agent process, whichever protocol it speaks.
#[derive(Clone)]
pub struct Agent {
    control: Arc<dyn Control>,
}

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent").finish_non_exhaustive()
    }
}

impl Agent {
    /// The agent `control` drives.
    #[must_use]
    pub fn new(control: Arc<dyn Control>) -> Self {
        Self { control }
    }

    /// An agent speaking Claude Code's stream-json on `stdin`.
    pub(crate) fn stream_json(stdin: Input, pending: Pending, kill: oneshot::Sender<()>) -> Self {
        Self::new(Arc::new(StreamJson {
            stdin: Arc::new(Mutex::new(Some(stdin))),
            pending,
            next_id: Arc::new(AtomicU64::new(1)),
            kill: Arc::new(Mutex::new(Some(kill))),
        }))
    }

    /// Sends a user message: the agent takes it as its next turn (queued behind a running one).
    ///
    /// # Errors
    /// The agent has ended.
    pub async fn say(&self, text: &str) -> Result<(), EngineError> {
        self.control.say(text).await
    }

    /// Sends a control request and waits (up to `within`) for its answer.
    ///
    /// # Errors
    /// The agent has ended, refused, or didn't answer in time.
    pub async fn request(&self, request: Value, within: Duration) -> Result<Value, EngineError> {
        self.control.request(request, within).await
    }

    /// Ends the running turn (queued messages stay).
    ///
    /// # Errors
    /// The agent has ended or didn't take it.
    pub async fn interrupt(&self) -> Result<(), EngineError> {
        self.control.interrupt().await
    }

    /// Answers a permission question: allowed as asked, or denied with words the agent reads.
    ///
    /// # Errors
    /// The agent has ended.
    pub async fn answer(
        &self,
        request_id: &str,
        allow: Result<Value, String>,
    ) -> Result<(), EngineError> {
        self.control.answer(request_id, allow).await
    }

    /// Applies a live model or permission change when the running agent supports it.
    ///
    /// # Errors
    /// The agent ended, timed out, or refused the in-place update.
    pub async fn reconfigure(
        &self,
        change: LiveReconfigure,
    ) -> Result<ReconfigureResult, EngineError> {
        self.control.reconfigure(change).await
    }

    /// Stops the process now (a running turn is cut off).
    pub async fn close(&self) {
        self.control.close().await;
    }
}

/// Claude Code's side of an agent: JSON lines on its input, control requests answered by id.
struct StreamJson {
    stdin: Arc<Mutex<Option<Input>>>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
    kill: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

impl StreamJson {
    async fn write(&self, line: &Value) -> Result<(), EngineError> {
        write_line(&self.stdin, line).await
    }

    async fn ask(&self, request: Value, within: Duration) -> Result<Value, EngineError> {
        let subtype = request
            .get("subtype")
            .and_then(Value::as_str)
            .unwrap_or("request")
            .to_owned();
        let id = format!("runner-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), tx);
        self.write(&json!({ "type": "control_request", "request_id": id, "request": request }))
            .await?;
        match tokio::time::timeout(within, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(why))) => Err(EngineError::Refused { subtype, why }),
            Ok(Err(_)) => Err(EngineError::Ended),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(EngineError::Timeout(subtype))
            }
        }
    }
}

impl Control for StreamJson {
    fn say<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<(), EngineError>> {
        let line = json!({ "type": "user", "message": { "role": "user", "content": text }, "parent_tool_use_id": null, "session_id": "" });
        Box::pin(async move { self.write(&line).await })
    }

    fn request(
        &self,
        request: Value,
        within: Duration,
    ) -> BoxFuture<'_, Result<Value, EngineError>> {
        Box::pin(self.ask(request, within))
    }

    fn interrupt(&self) -> BoxFuture<'_, Result<(), EngineError>> {
        Box::pin(async move {
            self.ask(json!({ "subtype": "interrupt" }), Duration::from_secs(15))
                .await
                .map(drop)
        })
    }

    fn answer<'a>(
        &'a self,
        request_id: &'a str,
        allow: Result<Value, String>,
    ) -> BoxFuture<'a, Result<(), EngineError>> {
        let response = match allow {
            Ok(input) => json!({ "behavior": "allow", "updatedInput": input }),
            Err(message) => json!({ "behavior": "deny", "message": message }),
        };
        Box::pin(async move {
            self.write(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } }))
                .await
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(close_pipes(&self.stdin, &self.kill))
    }
}

/// Writes `line` and a newline to `stdin`, and flushes it.
pub(crate) async fn write_line(
    stdin: &Mutex<Option<Input>>,
    line: &Value,
) -> Result<(), EngineError> {
    let mut guard = stdin.lock().await;
    let stdin = guard.as_mut().ok_or(EngineError::Ended)?;
    let mut bytes = line.to_string().into_bytes();
    bytes.push(b'\n');
    stdin.write_all(&bytes).await.map_err(EngineError::Write)?;
    stdin.flush().await.map_err(EngineError::Write)
}

/// Closes the agent's input and tells its process task to stop it.
pub(crate) async fn close_pipes(
    stdin: &Mutex<Option<Input>>,
    kill: &Mutex<Option<oneshot::Sender<()>>>,
) {
    stdin.lock().await.take();
    if let Some(kill) = kill.lock().await.take() {
        // The process task may have ended already; nothing then to stop.
        kill.send(()).unwrap_or_default();
    }
}

/// How much of an agent's standard error is kept for saying why it ended.
const STDERR_TAIL: usize = 2000;

/// Reads an agent's standard error to its end, keeping its last part.
pub(crate) fn keep_tail<R>(stderr: R) -> Arc<Mutex<String>>
where
    R: tokio::io::AsyncRead + Send + Unpin + 'static,
{
    use tokio::io::AsyncReadExt as _;
    let tail = Arc::new(Mutex::new(String::new()));
    let tail_w = Arc::clone(&tail);
    tokio::spawn(async move {
        let mut buf = Vec::new();
        let mut stderr = stderr;
        let mut chunk = [0_u8; 4096];
        while let Ok(n) = stderr.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > STDERR_TAIL * 4 {
                buf.drain(..buf.len() - STDERR_TAIL);
            }
        }
        let text = String::from_utf8_lossy(&buf);
        let start = text.len().saturating_sub(STDERR_TAIL);
        *tail_w.lock().await = text.get(start..).unwrap_or_default().trim().to_owned();
    });
    tail
}

/// Why an agent process ended, in words: its exit status and the end of its standard error.
pub(crate) async fn exit_words(
    status: std::io::Result<std::process::ExitStatus>,
    tail: &Mutex<String>,
) -> String {
    let why = match status {
        Ok(s) => s.code().map_or_else(
            || "ended by a signal".to_owned(),
            |c| format!("exited with status {c}"),
        ),
        Err(e) => format!("couldn't be waited on: {e}"),
    };
    let tail = tail.lock().await.clone();
    if tail.is_empty() {
        why
    } else {
        format!("{why}: {tail}")
    }
}
