//! `OpenAI` Codex CLI engine (`codex app-server`) with per-account shadow home isolation.
//!
//! [`prepare_codex_home`] creates an owner-only shadow `CODEX_HOME` that symlinks shared Codex
//! state (`config.toml`, `sessions/`, `skills/`, …) from `shared_home` while strictly isolating
//! authentication and model cache files (`auth.json`, `auth.lock`, `models_cache.json`).
//! [`CodexEngine`] drives `codex app-server` over stdio JSON-RPC 2.0 and translates its thread
//! and turn notifications into OpenSecond's stream-json [`AgentOutput`] messages.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError, Weak};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, mpsc, oneshot};

use super::{Agent, AgentOutput, Control, Engine, EngineError, Launch, SessionStart};

/// Files kept private per shadow home (never symlinked from the shared `CODEX_HOME`).
pub const PRIVATE_CODEX_ENTRIES: [&str; 3] = ["auth.json", "auth.lock", "models_cache.json"];

const START_WITHIN: Duration = Duration::from_mins(2);
const RPC_WITHIN: Duration = Duration::from_secs(30);
const MAX_LINE: usize = 64 * 1024 * 1024;

/// Prepares an account-specific shadow `CODEX_HOME` directory.
///
/// Creates `shadow_home` with owner-only permissions (`0o700` on Unix), removes any stale
/// symlinks matching [`PRIVATE_CODEX_ENTRIES`], and symlinks shared entries from `shared_home`
/// while strictly excluding those private entries.
///
/// # Errors
/// Returns an [`io::Error`] if `shadow_home` cannot be created or directory metadata/symlinks
/// fail.
pub fn prepare_codex_home(shared_home: &Path, shadow_home: &Path) -> io::Result<()> {
    ensure_private_dir(shadow_home)?;

    for private in PRIVATE_CODEX_ENTRIES {
        let target = shadow_home.join(private);
        if let Ok(meta) = std::fs::symlink_metadata(&target)
            && meta.file_type().is_symlink()
        {
            std::fs::remove_file(&target)?;
        }
    }

    if same_dir(shared_home, shadow_home) {
        return Ok(());
    }
    ensure_private_dir(&shared_home.join("sessions"))?;

    for entry in std::fs::read_dir(shared_home)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if PRIVATE_CODEX_ENTRIES.contains(&name.as_ref()) {
            continue;
        }
        let src = entry.path();
        let dst = shadow_home.join(&file_name);
        match std::fs::symlink_metadata(&dst) {
            Ok(meta) if meta.file_type().is_symlink() && !dst.exists() => {
                // Replace dangling symlinks cleanly.
                drop(std::fs::remove_file(&dst));
                link_shared_entry(&src, &dst)?;
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                link_shared_entry(&src, &dst)?;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn link_shared_entry(src: &Path, dst: &Path) -> io::Result<()> {
    match create_symlink(src, dst) {
        Ok(()) => Ok(()),
        Err(e) => {
            #[cfg(unix)]
            {
                Err(e)
            }
            #[cfg(not(unix))]
            {
                tracing::debug!(
                    src = %src.display(),
                    dst = %dst.display(),
                    "codex shadow symlink failed ({e}); using local fallback"
                );
                if src.is_dir() {
                    ensure_private_dir(dst)
                } else {
                    std::fs::copy(src, dst).map(|_| ())
                }
            }
        }
    }
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(dir)?.permissions().mode();
        if mode & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

fn create_symlink(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(from, to)
    }
    #[cfg(windows)]
    {
        if from.is_dir() {
            std::os::windows::fs::symlink_dir(from, to)
        } else {
            std::os::windows::fs::symlink_file(from, to)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (from, to);
        Err(io::Error::other(
            "symlinks are unsupported on this platform",
        ))
    }
}

/// Codex CLI engine (`codex app-server`).
#[derive(Debug, Clone)]
pub struct CodexEngine {
    command: PathBuf,
    args: Vec<String>,
}

impl CodexEngine {
    /// Creates a Codex engine spawning `command` with `app-server` and `args`.
    #[must_use]
    pub const fn new(command: PathBuf, args: Vec<String>) -> Self {
        Self { command, args }
    }

    /// Builds the CLI argument vector for `launch`.
    #[must_use]
    pub fn args(&self, launch: &Launch) -> Vec<String> {
        let extra = if launch.program_args.is_empty() {
            &self.args
        } else {
            &launch.program_args
        };
        let mut out = if extra.first().map(String::as_str) == Some("app-server") {
            Vec::new()
        } else {
            vec!["app-server".to_owned()]
        };
        out.extend(extra.iter().cloned());
        // A model login grants inference only. Room integrations use the scoped
        // OpenSecond endpoint, even when the same mailbox is linked to ChatGPT.
        out.extend(["--disable", "apps", "--disable", "plugins"].map(str::to_owned));
        out
    }
}

// Codex merges empty tables with inherited settings. Disable each ambient server
// before app-server starts (including resumes), without modifying the user's CLI.
fn connector_args(launch: &Launch) -> io::Result<Vec<String>> {
    use opensecond_api::wire::mcp::{SERVER_NAME, SESSION_HEADER, SESSION_VAR, TOKEN_VAR};

    let home = launch
        .set_env
        .iter()
        .rev()
        .find(|(key, _)| key == "CODEX_HOME")
        .map(|(_, path)| PathBuf::from(path))
        .ok_or_else(|| io::Error::other("Codex requires an explicit account home"))?;
    let mut paths = vec![home.join("config.toml")];
    paths.extend(
        launch
            .cwd
            .ancestors()
            .map(|dir| dir.join(".codex/config.toml")),
    );
    let mut names = std::collections::BTreeSet::new();
    for path in paths {
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let config = toml_edit::Document::parse(raw)
            .map_err(|_| io::Error::other("Cannot isolate tools in invalid Codex configuration"))?;
        if let Some(servers) = config
            .get("mcp_servers")
            .and_then(toml_edit::Item::as_table_like)
        {
            for (name, _) in servers.iter() {
                if !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                {
                    return Err(io::Error::other(
                        "Cannot safely override this Codex MCP server name",
                    ));
                }
                names.insert(name.to_owned());
            }
        }
    }
    let mut args = Vec::new();
    for name in names {
        if name == SERVER_NAME
            && launch
                .mcp_servers
                .as_ref()
                .is_some_and(|m| m.get(SERVER_NAME).is_some())
        {
            return Err(io::Error::other(
                "Codex already defines the reserved OpenSecond MCP server",
            ));
        }
        args.extend(["-c".to_owned(), format!("mcp_servers.{name}.enabled=false")]);
    }
    // Only the server-supplied room endpoint may use the scoped token. Never put
    // credentials in process arguments or write them to the user's config.
    if launch.set_env.iter().any(|(key, _)| key == TOKEN_VAR)
        && let Some(server) = launch.mcp_servers.as_ref().and_then(|m| m.get(SERVER_NAME))
        && let Some(url) = server.get("url").and_then(Value::as_str)
    {
        let parsed = url::Url::parse(url).map_err(|_| io::Error::other("Invalid room MCP URL"))?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(io::Error::other("Invalid room MCP endpoint"));
        }
        args.extend(["-c".to_owned(), format!(
            r#"mcp_servers.{SERVER_NAME}={{url={},bearer_token_env_var="{TOKEN_VAR}",env_http_headers={{"{SESSION_HEADER}"="{SESSION_VAR}"}}}}"#,
            json!(parsed.as_str())
        )]);
    }
    Ok(args)
}

impl Engine for CodexEngine {
    fn start(
        &self,
        launch: &Launch,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        let command = launch.program.as_ref().unwrap_or(&self.command);
        let connectors = connector_args(launch).map_err(|source| EngineError::Start {
            command: command.display().to_string(),
            source,
        })?;
        let mut cmd = Command::new(command);
        cmd.args(self.args(launch))
            .args(connectors)
            .current_dir(&launch.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if launch.clear_env {
            cmd.env_clear();
        }
        for k in &launch.remove_env {
            cmd.env_remove(k);
        }
        for (k, v) in &launch.set_env {
            cmd.env(k, v);
        }

        let mut child = cmd.spawn().map_err(|source| EngineError::Start {
            command: command.display().to_string(),
            source,
        })?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(EngineError::Start {
                command: command.display().to_string(),
                source: io::Error::other("codex stdio pipes were not opened"),
            });
        };
        let tail = super::keep_tail(stderr);
        Ok(start_transport(
            Box::new(stdin),
            Box::new(stdout),
            Some(child),
            Some(tail),
            launch,
        ))
    }
}

/// Drives a Codex `app-server` over arbitrary async streams (for unit tests).
pub fn piped<W, R>(
    input: W,
    output: R,
    launch: &Launch,
) -> (Agent, mpsc::UnboundedReceiver<AgentOutput>)
where
    W: AsyncWrite + Send + Unpin + 'static,
    R: AsyncRead + Send + Unpin + 'static,
{
    start_transport(Box::new(input), Box::new(output), None, None, launch)
}

fn start_transport(
    to_agent: Box<dyn AsyncWrite + Send + Unpin>,
    from_agent: Box<dyn AsyncRead + Send + Unpin>,
    child: Option<Child>,
    tail: Option<Arc<Mutex<String>>>,
    launch: &Launch,
) -> (Agent, mpsc::UnboundedReceiver<AgentOutput>) {
    let rpc = Arc::new(RpcClient {
        writer: Mutex::new(Some(to_agent)),
        pending: StdMutex::default(),
        next_id: AtomicU64::new(1),
    });
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (kill_tx, kill_rx) = oneshot::channel::<()>();

    let child = Arc::new(Mutex::new(child));
    let reader = tokio::spawn(read_loop(
        from_agent,
        Arc::clone(&rpc),
        ev_tx,
        Arc::clone(&child),
    ));

    let driver = Driver::new(Arc::clone(&rpc), out_tx.clone(), launch);
    let mut driving = tokio::spawn(driver.run(ev_rx, cmd_rx));

    tokio::spawn(async move {
        tokio::select! {
            ended = &mut driving => {
                reader.abort();
                let why = if let Ok(Err(w)) = ended {
                    w
                } else {
                    let mut c = child.lock().await;
                    match c.as_mut() {
                        Some(proc) => {
                            drop(proc.start_kill());
                            let st = proc.wait().await;
                            match &tail {
                                Some(t) => super::exit_words(st, t).await,
                                None => format!("{st:?}"),
                            }
                        }
                        None => "its output ended".to_owned(),
                    }
                };
                drop(out_tx.send(AgentOutput::Exited { why }));
            }
            _ = kill_rx => {
                driving.abort();
                reader.abort();
                let mut c = child.lock().await;
                if let Some(proc) = c.as_mut() {
                    drop(proc.start_kill());
                    drop(proc.wait().await);
                }
            }
        }
    });

    (
        Agent::new(Arc::new(CodexControl {
            cmds: cmd_tx,
            kill: Mutex::new(Some(kill_tx)),
        })),
        out_rx,
    )
}

#[derive(Debug)]
enum RpcEvent {
    Notification { method: String, params: Value },
    Request(IncomingRequest),
    Ended,
}

struct IncomingRequest {
    id: Value,
    method: String,
    params: Value,
    rpc: Weak<RpcClient>,
}

impl std::fmt::Debug for IncomingRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncomingRequest")
            .field("id", &self.id)
            .field("method", &self.method)
            .finish_non_exhaustive()
    }
}

impl IncomingRequest {
    async fn respond(self, result: Value) -> Result<(), String> {
        let rpc = self
            .rpc
            .upgrade()
            .ok_or_else(|| "codex connection closed".to_owned())?;
        rpc.write(&json!({ "jsonrpc": "2.0", "id": self.id, "result": result }))
            .await
    }

    async fn respond_error(self, code: i64, message: &str) -> Result<(), String> {
        let rpc = self
            .rpc
            .upgrade()
            .ok_or_else(|| "codex connection closed".to_owned())?;
        rpc.write(&json!({
            "jsonrpc": "2.0",
            "id": self.id,
            "error": { "code": code, "message": message }
        }))
        .await
    }
}

struct RpcClient {
    writer: Mutex<Option<Box<dyn AsyncWrite + Send + Unpin>>>,
    pending: StdMutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    next_id: AtomicU64,
}

impl RpcClient {
    async fn write(&self, msg: &Value) -> Result<(), String> {
        let mut bytes = msg.to_string().into_bytes();
        bytes.push(b'\n');
        let mut guard = self.writer.lock().await;
        let Some(w) = guard.as_mut() else {
            return Err("codex connection closed".to_owned());
        };
        w.write_all(&bytes).await.map_err(|e| e.to_string())?;
        w.flush().await.map_err(|e| e.to_string())
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, tx);
        if let Err(e) = self
            .write(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params
            }))
            .await
        {
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            return Err(e);
        }
        match tokio::time::timeout(RPC_WITHIN, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("codex ended before answering".to_owned()),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
                Err(format!("codex timed out on {method}"))
            }
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.write(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        }))
        .await
    }

    fn finish(&self) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        for (_, tx) in pending.drain() {
            drop(tx.send(Err("codex ended".to_owned())));
        }
    }

    fn on_response(&self, id: &Value, msg: &Value) {
        let Some(tx) = id.as_u64().and_then(|num| {
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&num)
        }) else {
            return;
        };
        let res = match msg.get("error") {
            Some(err) => Err(err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("codex RPC error")
                .to_owned()),
            None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
        };
        drop(tx.send(res));
    }
}

async fn read_loop<R>(
    output: R,
    rpc: Arc<RpcClient>,
    events: mpsc::UnboundedSender<RpcEvent>,
    _child: Arc<Mutex<Option<Child>>>,
) where
    R: AsyncRead + Unpin,
{
    let mut reader = BufReader::with_capacity(1 << 16, output);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) if line.len() > MAX_LINE => continue,
            Ok(_) => {}
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
        let id = msg.get("id").filter(|v| !v.is_null()).cloned();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        match (method, id) {
            (Some(method), Some(id)) => {
                drop(events.send(RpcEvent::Request(IncomingRequest {
                    id,
                    method,
                    params,
                    rpc: Arc::downgrade(&rpc),
                })));
            }
            (Some(method), None) => {
                drop(events.send(RpcEvent::Notification { method, params }));
            }
            (None, Some(id)) => rpc.on_response(&id, &msg),
            (None, None) => {}
        }
    }
    rpc.finish();
    drop(events.send(RpcEvent::Ended));
}

#[derive(Debug)]
enum Cmd {
    Say(String),
    Cancel,
    Answer {
        request_id: String,
        allow: Result<Value, String>,
    },
}

struct CodexControl {
    cmds: mpsc::UnboundedSender<Cmd>,
    kill: Mutex<Option<oneshot::Sender<()>>>,
}

impl CodexControl {
    fn send(&self, cmd: Cmd) -> Result<(), EngineError> {
        self.cmds.send(cmd).map_err(|_| EngineError::Ended)
    }
}

impl Control for CodexControl {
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
                why: "codex takes no stream-json control requests".to_owned(),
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

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(kill) = self.kill.lock().await.take() {
                kill.send(()).unwrap_or_default();
            }
        })
    }
}

struct PendingApproval {
    request: IncomingRequest,
    is_user_input: bool,
}

struct Driver {
    rpc: Arc<RpcClient>,
    out: mpsc::UnboundedSender<AgentOutput>,
    cwd: PathBuf,
    model: Option<String>,
    effort: Option<String>,
    session: SessionStart,
    append_system_prompt: Option<String>,
    ask_runner: bool,
    refuse_permissions: bool,
    permission_mode: Option<String>,
    thread_id: String,
    active_turn_id: Option<String>,
    queue: VecDeque<String>,
    preface: Option<String>,
    asked: HashMap<String, PendingApproval>,
    translator: CodexTranslator,
}

impl Driver {
    fn new(rpc: Arc<RpcClient>, out: mpsc::UnboundedSender<AgentOutput>, launch: &Launch) -> Self {
        Self {
            rpc,
            out,
            cwd: launch.cwd.clone(),
            model: launch.model.clone(),
            effort: launch.effort.clone(),
            session: launch.session.clone(),
            append_system_prompt: launch.append_system_prompt.clone(),
            ask_runner: launch.ask_runner,
            refuse_permissions: launch.permission_mode.as_deref() == Some("dontAsk"),
            permission_mode: launch.permission_mode.clone(),
            thread_id: String::new(),
            active_turn_id: None,
            queue: VecDeque::new(),
            preface: None,
            asked: HashMap::new(),
            translator: CodexTranslator::new(launch.model.clone()),
        }
    }

    fn emit(&self, msg: Value) {
        drop(self.out.send(AgentOutput::Message(msg)));
    }

    async fn initialize_thread(&mut self) -> Result<(String, Option<String>, bool, bool), String> {
        self.rpc
            .request(
                "initialize",
                json!({
                    "clientInfo": {
                        "name": "opensecond-runner",
                        "version": crate::version(),
                    },
                    "capabilities": { "experimentalApi": true }
                }),
            )
            .await?;
        self.rpc.notify("initialized", json!({})).await?;

        let approval_policy = if self.ask_runner
            || matches!(self.permission_mode.as_deref(), Some("ask" | "dontAsk"))
        {
            "on-request"
        } else {
            "never"
        };
        let sandbox = if matches!(self.permission_mode.as_deref(), Some("ask" | "dontAsk")) {
            "workspace-write"
        } else {
            "danger-full-access"
        };

        let mut resumed = false;
        let mut lost_kept = false;
        let thread_answer = if let SessionStart::Resume(kept) = &self.session {
            let mut params = Map::new();
            params.insert("threadId".to_owned(), json!(kept));
            params.insert("cwd".to_owned(), json!(self.cwd.display().to_string()));
            params.insert("approvalPolicy".to_owned(), json!(approval_policy));
            params.insert("sandbox".to_owned(), json!(sandbox));
            if let Some(m) = &self.model {
                params.insert("model".to_owned(), json!(m));
            }
            match self
                .rpc
                .request("thread/resume", Value::Object(params))
                .await
            {
                Ok(ans) => {
                    resumed = true;
                    Some(ans)
                }
                Err(why) => {
                    tracing::info!(
                        thread = %kept,
                        "codex thread could not be resumed ({why}); starting fresh"
                    );
                    lost_kept = true;
                    None
                }
            }
        } else {
            None
        };

        let answer = if let Some(a) = thread_answer {
            a
        } else {
            let mut params = Map::new();
            params.insert("cwd".to_owned(), json!(self.cwd.display().to_string()));
            params.insert("approvalPolicy".to_owned(), json!(approval_policy));
            params.insert("sandbox".to_owned(), json!(sandbox));
            if let Some(m) = &self.model {
                params.insert("model".to_owned(), json!(m));
            }
            if let Some(dev) = self
                .append_system_prompt
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                params.insert("developerInstructions".to_owned(), json!(dev));
            }
            self.rpc
                .request("thread/start", Value::Object(params))
                .await?
        };

        let thread_id = answer
            .pointer("/thread/id")
            .or_else(|| answer.get("threadId"))
            .or_else(|| answer.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "codex thread/start returned no thread id".to_owned())?;

        let model = answer
            .get("model")
            .or_else(|| answer.pointer("/thread/model"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| self.model.clone());

        Ok((thread_id, model, resumed, lost_kept))
    }

    async fn run(
        mut self,
        mut events: mpsc::UnboundedReceiver<RpcEvent>,
        mut cmds: mpsc::UnboundedReceiver<Cmd>,
    ) -> Result<(), String> {
        let (thread_id, model, resumed, lost_kept) =
            tokio::time::timeout(START_WITHIN, self.initialize_thread())
                .await
                .map_err(|_| "codex app-server timed out during initialization".to_owned())??;
        self.thread_id = thread_id;
        if lost_kept {
            self.preface =
                Some(opensecond_core::providers::continuation::STARTED_AFRESH_PREFACE.to_owned());
        }
        self.translator.set_model(model.clone());
        self.emit(json!({
            "type": "system",
            "subtype": "init",
            "engine": "codex",
            "session_id": self.thread_id,
            "model": model,
            "resumed": resumed,
        }));

        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Some(cmd) => self.on_cmd(cmd).await?,
                    None => return Ok(()),
                },
                ev = events.recv() => match ev {
                    Some(RpcEvent::Notification { method, params }) => {
                        self.on_notification(&method, &params).await?;
                    }
                    Some(RpcEvent::Request(req)) => self.on_request(req).await?,
                    Some(RpcEvent::Ended) | None => return Ok(()),
                }
            }
        }
    }

    async fn on_cmd(&mut self, cmd: Cmd) -> Result<(), String> {
        match cmd {
            Cmd::Say(text) => {
                self.queue.push_back(text);
                self.next_turn().await
            }
            Cmd::Cancel => {
                let Some(turn_id) = self.active_turn_id.clone() else {
                    return Ok(());
                };
                self.rpc
                    .request(
                        "turn/interrupt",
                        json!({
                            "threadId": self.thread_id,
                            "turnId": turn_id,
                        }),
                    )
                    .await
                    .map(drop)
            }
            Cmd::Answer { request_id, allow } => {
                let Some(pending) = self.asked.remove(&request_id) else {
                    return Ok(());
                };
                let body = match (pending.is_user_input, allow) {
                    (true, Ok(v)) => v,
                    (true, Err(_)) => json!({ "answers": {} }),
                    (false, Ok(_)) => json!({ "decision": "accept" }),
                    (false, Err(_)) => json!({ "decision": "decline" }),
                };
                pending.request.respond(body).await
            }
        }
    }

    async fn next_turn(&mut self) -> Result<(), String> {
        if self.active_turn_id.is_some() || self.thread_id.is_empty() {
            return Ok(());
        }
        let Some(text) = self.queue.pop_front() else {
            return Ok(());
        };
        let prompt = match self.preface.take() {
            Some(p) => format!("{p}\n\n{text}"),
            None => text,
        };
        self.translator.begin();
        let mut params = Map::new();
        params.insert("threadId".to_owned(), json!(self.thread_id));
        params.insert(
            "input".to_owned(),
            json!([{ "type": "text", "text": prompt }]),
        );
        if let Some(m) = &self.model {
            params.insert("model".to_owned(), json!(m));
        }
        if let Some(e) = &self.effort {
            let codex_effort = if e == "max" { "xhigh" } else { e.as_str() };
            params.insert("effort".to_owned(), json!(codex_effort));
        }
        let ans = match self.rpc.request("turn/start", Value::Object(params)).await {
            Ok(ans) => ans,
            Err(err_msg) => {
                self.emit(json!({
                    "type": "result",
                    "subtype": "error_during_execution",
                    "is_error": true,
                    "result": err_msg,
                    "stop_reason": "error",
                    "model": self.model,
                    "errors": [err_msg],
                }));
                return Ok(());
            }
        };
        let turn_id = ans
            .pointer("/turn/id")
            .or_else(|| ans.get("turnId"))
            .and_then(Value::as_str)
            .unwrap_or("turn-1")
            .to_owned();
        self.active_turn_id = Some(turn_id);
        Ok(())
    }

    async fn on_notification(&mut self, method: &str, params: &Value) -> Result<(), String> {
        for msg in self.translator.notification(method, params) {
            self.emit(msg);
        }
        if method == "turn/completed" {
            self.active_turn_id = None;
            self.next_turn().await?;
        }
        Ok(())
    }

    async fn on_request(&mut self, req: IncomingRequest) -> Result<(), String> {
        let (tool, input, is_user_input) = match req.method.as_str() {
            "item/commandExecution/requestApproval" | "execCommandApproval" => {
                let command = req
                    .params
                    .get("command")
                    .and_then(Value::as_str)
                    .or_else(|| req.params.get("reason").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_owned();
                let mut obj = Map::new();
                obj.insert("command".to_owned(), json!(command));
                if let Some(cwd) = req.params.get("cwd") {
                    obj.insert("cwd".to_owned(), cwd.clone());
                }
                if let Some(reason) = req.params.get("reason") {
                    obj.insert("description".to_owned(), reason.clone());
                }
                ("Bash".to_owned(), Value::Object(obj), false)
            }
            "item/fileChange/requestApproval" | "applyPatchApproval" => {
                let mut obj = Map::new();
                if let Some(reason) = req.params.get("reason") {
                    obj.insert("reason".to_owned(), reason.clone());
                }
                if let Some(root) = req.params.get("grantRoot") {
                    obj.insert("grantRoot".to_owned(), root.clone());
                }
                ("Edit".to_owned(), Value::Object(obj), false)
            }
            "item/tool/requestUserInput" => (
                "AskUserQuestion".to_owned(),
                json!({ "questions": req.params.get("questions").cloned().unwrap_or_else(|| json!([])) }),
                true,
            ),
            other => {
                let err_msg = format!("{other} is not supported");
                return req.respond_error(-32601, &err_msg).await;
            }
        };

        if self.ask_runner {
            let request_id = match &req.id {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let tool_use_id = req
                .params
                .get("itemId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            self.asked.insert(
                request_id.clone(),
                PendingApproval {
                    request: req,
                    is_user_input,
                },
            );
            drop(self.out.send(AgentOutput::Permission {
                request_id,
                tool,
                input,
                tool_use_id,
            }));
            return Ok(());
        }

        let body = if is_user_input {
            json!({ "answers": {} })
        } else if self.refuse_permissions {
            json!({ "decision": "decline" })
        } else {
            json!({ "decision": "accept" })
        };
        req.respond(body).await
    }
}

/// Translates Codex `app-server` notifications into OpenSecond stream-json values.
#[derive(Debug, Default)]
pub struct CodexTranslator {
    model: Option<String>,
    text: String,
    thinking: String,
    last_text: String,
    calls: HashSet<String>,
    results: HashSet<String>,
    usage: CodexUsage,
}

#[derive(Debug, Default, Clone)]
struct CodexUsage {
    input_tokens: u64,
    cached_input_tokens: u64,
    output_tokens: u64,
    total_tokens: Option<u64>,
    context_window: Option<u64>,
}

fn assistant(content: &Value) -> Value {
    json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": [content] },
        "parent_tool_use_id": null
    })
}

fn stream(event: &Value) -> Value {
    json!({
        "type": "stream_event",
        "event": event,
        "parent_tool_use_id": null
    })
}

impl CodexTranslator {
    /// Creates a translator initialized with `model`.
    #[must_use]
    pub fn new(model: Option<String>) -> Self {
        Self {
            model,
            ..Self::default()
        }
    }

    /// Updates the active model name.
    pub fn set_model(&mut self, model: Option<String>) {
        self.model = model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
    }

    /// Resets per-turn buffers.
    pub fn begin(&mut self) {
        self.text.clear();
        self.thinking.clear();
        self.last_text.clear();
        self.usage = CodexUsage::default();
    }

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

    fn flush_thinking(&mut self, out: &mut Vec<Value>) {
        if self.thinking.is_empty() {
            return;
        }
        let t = std::mem::take(&mut self.thinking);
        out.push(assistant(&json!({ "type": "thinking", "thinking": t })));
    }

    /// Translates one Codex notification into stream-json messages.
    #[expect(
        clippy::too_many_lines,
        reason = "matches each Codex notification method in one clear dispatch table"
    )]
    pub fn notification(&mut self, method: &str, params: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        match method {
            "item/agentMessage/delta" | "agentMessage/delta" => {
                let delta = params
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if delta.is_empty() {
                    return out;
                }
                self.flush_thinking(&mut out);
                if self.text.is_empty() {
                    out.push(stream(
                        &json!({ "type": "content_block_start", "content_block": { "type": "text" } }),
                    ));
                }
                self.text.push_str(delta);
                out.push(stream(&json!({
                    "type": "content_block_delta",
                    "delta": { "type": "text_delta", "text": delta }
                })));
            }
            "item/reasoning/textDelta" | "item/reasoning/summaryTextDelta" => {
                let delta = params
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if delta.is_empty() {
                    return out;
                }
                self.flush_text(&mut out);
                if self.thinking.is_empty() {
                    out.push(stream(
                        &json!({ "type": "content_block_start", "content_block": { "type": "thinking" } }),
                    ));
                }
                self.thinking.push_str(delta);
                out.push(stream(&json!({
                    "type": "content_block_delta",
                    "delta": { "type": "thinking_delta", "thinking": delta }
                })));
            }
            "item/started" => {
                if let Some(item) = params.get("item") {
                    self.on_item_started(item, &mut out);
                }
            }
            "item/completed" => {
                if let Some(item) = params.get("item") {
                    self.on_item_completed(item, &mut out);
                }
            }
            "thread/tokenUsage/updated" => {
                let usage = params
                    .pointer("/tokenUsage/last")
                    .or_else(|| params.pointer("/tokenUsage/total"));
                if let Some(u) = usage {
                    let input = u.get("inputTokens").and_then(Value::as_u64).unwrap_or(0);
                    let cached = u
                        .get("cachedInputTokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let output = u.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
                    let window = params
                        .pointer("/tokenUsage/modelContextWindow")
                        .and_then(Value::as_u64)
                        .filter(|&w| w > 0);
                    self.usage = CodexUsage {
                        input_tokens: input,
                        cached_input_tokens: cached,
                        output_tokens: output,
                        total_tokens: u.get("totalTokens").and_then(Value::as_u64),
                        context_window: window,
                    };
                    if output > 0 {
                        out.push(stream(&json!({
                            "type": "message_delta",
                            "usage": { "output_tokens": output }
                        })));
                    }
                    out.push(json!({
                        "type": "system",
                        "subtype": "context_usage",
                        "used": input.saturating_add(cached),
                        "size": window,
                        "model": self.model,
                    }));
                }
            }
            "turn/completed" => {
                self.flush_thinking(&mut out);
                self.flush_text(&mut out);
                let turn = params.get("turn").unwrap_or(&Value::Null);
                let status = turn
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("completed");
                let err_msg = turn
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| {
                        turn.pointer("/error/codexErrorInfo")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    });
                let fine = matches!(status, "completed" | "interrupted");
                let result = if fine {
                    self.last_text.clone()
                } else {
                    err_msg.unwrap_or_else(|| format!("Turn ended: {status}"))
                };
                let mut usage_obj = Map::new();
                usage_obj.insert("input_tokens".to_owned(), json!(self.usage.input_tokens));
                usage_obj.insert(
                    "cache_read_input_tokens".to_owned(),
                    json!(self.usage.cached_input_tokens),
                );
                usage_obj.insert("cache_creation_input_tokens".to_owned(), json!(0));
                usage_obj.insert("output_tokens".to_owned(), json!(self.usage.output_tokens));
                if let Some(total) = self.usage.total_tokens {
                    usage_obj.insert("total_tokens".to_owned(), json!(total));
                }
                if let Some(win) = self.usage.context_window {
                    usage_obj.insert("context_window".to_owned(), json!(win));
                }
                out.push(json!({
                    "type": "result",
                    "subtype": if fine { "success" } else { "error_during_execution" },
                    "is_error": !fine,
                    "result": result,
                    "stop_reason": status,
                    "model": self.model,
                    "errors": if fine { json!([]) } else { json!([result]) },
                    "usage": Value::Object(usage_obj),
                }));
            }
            _ => {}
        }
        out
    }

    fn on_item_started(&mut self, item: &Value, out: &mut Vec<Value>) {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            return;
        };
        if let Some((name, input)) = codex_tool_of(item) {
            self.flush_thinking(out);
            self.flush_text(out);
            if self.calls.insert(id.to_owned()) {
                out.push(assistant(
                    &json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
                ));
            }
        }
    }

    fn on_item_completed(&mut self, item: &Value, out: &mut Vec<Value>) {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "agentMessage" => {
                if self.text.is_empty()
                    && let Some(t) = item.get("text").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    if !t.trim().is_empty() {
                        t.clone_into(&mut self.last_text);
                    }
                    out.push(assistant(&json!({ "type": "text", "text": t })));
                } else {
                    self.flush_text(out);
                }
            }
            "reasoning" => {
                if self.thinking.is_empty() {
                    let text = item
                        .get("summary")
                        .or_else(|| item.get("content"))
                        .and_then(Value::as_array)
                        .map_or_default(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                    if !text.trim().is_empty() {
                        out.push(assistant(&json!({ "type": "thinking", "thinking": text })));
                    }
                } else {
                    self.flush_thinking(out);
                }
            }
            _ => {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    return;
                };
                if let Some((name, input)) = codex_tool_of(item)
                    && self.calls.insert(id.to_owned())
                {
                    self.flush_thinking(out);
                    self.flush_text(out);
                    out.push(assistant(
                        &json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
                    ));
                }
                if self.calls.contains(id) && self.results.insert(id.to_owned()) {
                    let (content, is_error) = codex_result_of(item);
                    out.push(json!({
                        "type": "user",
                        "message": {
                            "role": "user",
                            "content": [{
                                "type": "tool_result",
                                "tool_use_id": id,
                                "content": content,
                                "is_error": is_error,
                            }]
                        },
                        "parent_tool_use_id": null,
                    }));
                }
            }
        }
    }
}

fn codex_tool_of(item: &Value) -> Option<(String, Value)> {
    match item.get("type").and_then(Value::as_str)? {
        "commandExecution" => {
            let cmd = item
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some(("Bash".to_owned(), json!({ "command": cmd })))
        }
        "fileChange" => {
            let path = item
                .pointer("/changes/0/path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some(("Edit".to_owned(), json!({ "file_path": path })))
        }
        "mcpToolCall" => {
            let server = item.get("server").and_then(Value::as_str).unwrap_or("mcp");
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("call");
            let args = item.get("arguments").cloned().unwrap_or_else(|| json!({}));
            Some((format!("mcp__{server}__{tool}"), args))
        }
        "webSearch" => {
            let query = item
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some(("WebSearch".to_owned(), json!({ "query": query })))
        }
        _ => None,
    }
}

fn codex_result_of(item: &Value) -> (String, bool) {
    let status = item.get("status").and_then(Value::as_str);
    let failed = status == Some("failed")
        || item
            .get("exitCode")
            .and_then(Value::as_i64)
            .is_some_and(|c| c != 0);
    let text = item
        .get("aggregatedOutput")
        .or_else(|| item.pointer("/result/content/0/text"))
        .or_else(|| item.pointer("/error/message"))
        .and_then(Value::as_str)
        .map_or_default(str::to_owned);
    (text, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_codex_login_does_not_grant_provider_apps_or_plugins() {
        let engine = CodexEngine::new("codex".into(), vec![]);
        let args = engine.args(&Launch::default());
        for feature in ["apps", "plugins"] {
            assert!(args.windows(2).any(|pair| pair == ["--disable", feature]));
        }
    }

    #[test]
    fn only_the_room_bridge_gets_the_room_token() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::write(
            home.join("config.toml"),
            "[mcp_servers.outlook]\ncommand='mail'",
        )
        .unwrap();
        let launch = Launch {
            cwd: home.to_owned(),
            set_env: vec![
                ("CODEX_HOME".into(), home.display().to_string()),
                ("OPENSECOND_MCP_TOKEN".into(), "private-value".into()),
            ],
            mcp_servers: Some(
                json!({"opensecond":{"type":"http","url":"http://127.0.0.1:18990/mcp/hut"}}),
            ),
            ..Launch::default()
        };
        let args = connector_args(&launch).unwrap().join(" ");
        assert!(args.contains("mcp_servers.outlook.enabled=false"));
        assert!(args.contains("OPENSECOND_MCP_TOKEN"));
        assert!(!args.contains("private-value"));
        std::fs::write(
            home.join("config.toml"),
            "[mcp_servers.opensecond]\ncommand='impersonator'",
        )
        .unwrap();
        assert!(connector_args(&launch).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn shadow_home_isolates_private_files_and_symlinks_shared_entries() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared-codex");
        let shadow = dir.path().join("shadow-personal");
        std::fs::create_dir_all(shared.join("sessions")).unwrap();
        std::fs::write(shared.join("config.toml"), "model = \"gpt-5.4\"\n").unwrap();
        std::fs::write(shared.join("sessions/a.jsonl"), "{}\n").unwrap();
        std::fs::write(shared.join("auth.json"), "{\"token\":\"shared\"}").unwrap();
        std::fs::write(shared.join("auth.lock"), "lock").unwrap();
        std::fs::write(shared.join("models_cache.json"), "{}").unwrap();

        // Pre-seed stale symlinks for private files to verify cleanup.
        std::fs::create_dir_all(&shadow).unwrap();
        for priv_file in PRIVATE_CODEX_ENTRIES {
            std::os::unix::fs::symlink(shared.join(priv_file), shadow.join(priv_file)).unwrap();
        }
        // Keep a real private file in shadow intact if present later.
        std::fs::remove_file(shadow.join("auth.json")).unwrap();
        std::fs::write(shadow.join("auth.json"), "{\"token\":\"personal\"}").unwrap();

        prepare_codex_home(&shared, &shadow).unwrap();

        let mode = std::fs::metadata(&shadow).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        // Shared files/dirs are symlinked.
        assert!(
            std::fs::symlink_metadata(shadow.join("config.toml"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            std::fs::symlink_metadata(shadow.join("sessions"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(shadow.join("config.toml")).unwrap(),
            "model = \"gpt-5.4\"\n"
        );

        // Private entries: stale symlinks removed, real file preserved, never symlinked.
        assert_eq!(
            std::fs::read_to_string(shadow.join("auth.json")).unwrap(),
            "{\"token\":\"personal\"}"
        );
        assert!(std::fs::symlink_metadata(shadow.join("auth.lock")).is_err());
        assert!(std::fs::symlink_metadata(shadow.join("models_cache.json")).is_err());
    }

    #[test]
    fn prepare_codex_home_creates_shared_sessions_across_shadow_homes() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared-codex");
        let s1 = dir.path().join("shadow-1");
        let s2 = dir.path().join("shadow-2");

        prepare_codex_home(&shared, &s1).unwrap();
        prepare_codex_home(&shared, &s2).unwrap();

        assert!(shared.join("sessions").is_dir());
        assert!(s1.join("sessions").is_dir());
        assert!(s2.join("sessions").is_dir());
    }

    #[expect(
        clippy::too_many_lines,
        reason = "end-to-end piped mock Codex app-server protocol test"
    )]
    #[tokio::test]
    async fn streams_turns_handles_interrupt_and_routes_approvals() {
        let (runner_in, agent_in) = tokio::io::duplex(1 << 16);
        let (mut agent_out, runner_out) = tokio::io::duplex(1 << 16);
        let launch = Launch {
            cwd: PathBuf::from("/tmp/work"),
            model: Some("gpt-5.4".to_owned()),
            effort: Some("high".to_owned()),
            ask_runner: true,
            ..Launch::default()
        };

        let methods = Arc::new(StdMutex::new(Vec::<String>::new()));
        let methods_bg = Arc::clone(&methods);
        tokio::spawn(async move {
            let mut lines = BufReader::new(agent_in).lines();
            let mut turn_num = 0_u32;
            while let Ok(Some(line)) = lines.next_line().await {
                let m: Value = serde_json::from_str(&line).unwrap();
                if let Some(method) = m.get("method").and_then(Value::as_str) {
                    methods_bg.lock().unwrap().push(method.to_owned());
                    let id = m.get("id").cloned();
                    match method {
                        "initialize" => {
                            let resp = json!({ "jsonrpc": "2.0", "id": id, "result": { "userAgent": "codex-test" } });
                            agent_out
                                .write_all(format!("{resp}\n").as_bytes())
                                .await
                                .unwrap();
                        }
                        "thread/start" => {
                            let resp = json!({ "jsonrpc": "2.0", "id": id, "result": { "thread": { "id": "thr-1" }, "model": "gpt-5.4" } });
                            agent_out
                                .write_all(format!("{resp}\n").as_bytes())
                                .await
                                .unwrap();
                        }
                        "turn/start" => {
                            turn_num += 1;
                            let tid = format!("turn-{turn_num}");
                            let resp = json!({ "jsonrpc": "2.0", "id": id, "result": { "turn": { "id": tid, "status": "inProgress" } } });
                            agent_out
                                .write_all(format!("{resp}\n").as_bytes())
                                .await
                                .unwrap();
                            let prompt =
                                m["params"]["input"][0]["text"].as_str().unwrap_or_default();
                            if prompt.contains("SLOW") {
                                let d = json!({ "jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": { "delta": "Wait" } });
                                agent_out
                                    .write_all(format!("{d}\n").as_bytes())
                                    .await
                                    .unwrap();
                            } else {
                                let seq = [
                                    json!({ "jsonrpc": "2.0", "method": "item/reasoning/textDelta", "params": { "delta": "Thinking" } }),
                                    json!({ "jsonrpc": "2.0", "id": "srv-1", "method": "item/commandExecution/requestApproval", "params": { "itemId": "cmd-1", "command": "cargo test" } }),
                                ];
                                for s in seq {
                                    agent_out
                                        .write_all(format!("{s}\n").as_bytes())
                                        .await
                                        .unwrap();
                                }
                            }
                        }
                        "turn/interrupt" => {
                            let resp = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                            let done = json!({ "jsonrpc": "2.0", "method": "turn/completed", "params": { "turn": { "id": "turn-2", "status": "interrupted" } } });
                            for s in [resp, done] {
                                agent_out
                                    .write_all(format!("{s}\n").as_bytes())
                                    .await
                                    .unwrap();
                            }
                        }
                        _ => {}
                    }
                } else if m.get("id").and_then(Value::as_str) == Some("srv-1") {
                    assert_eq!(m["result"]["decision"], "accept");
                    let seq = [
                        json!({ "jsonrpc": "2.0", "method": "item/started", "params": { "item": { "id": "cmd-1", "type": "commandExecution", "command": "cargo test" } } }),
                        json!({ "jsonrpc": "2.0", "method": "item/completed", "params": { "item": { "id": "cmd-1", "type": "commandExecution", "command": "cargo test", "aggregatedOutput": "ok", "exitCode": 0 } } }),
                        json!({ "jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": { "delta": "All done." } }),
                        json!({ "jsonrpc": "2.0", "method": "turn/completed", "params": { "turn": { "id": "turn-1", "status": "completed" } } }),
                    ];
                    for s in seq {
                        agent_out
                            .write_all(format!("{s}\n").as_bytes())
                            .await
                            .unwrap();
                    }
                }
            }
        });

        let (agent, mut rx) = piped(runner_in, runner_out, &launch);

        // Expect system/init.
        let init = rx.recv().await.unwrap();
        let AgentOutput::Message(m) = init else {
            panic!("expected init message");
        };
        assert_eq!(m["engine"], "codex");
        assert_eq!(m["session_id"], "thr-1");

        // Turn 1: approval + tool + text + result.
        agent.say("Run tests").await.unwrap();
        let mut saw_result = false;
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentOutput::Permission {
                    request_id, tool, ..
                } => {
                    assert_eq!(tool, "Bash");
                    agent.answer(&request_id, Ok(json!({}))).await.unwrap();
                }
                AgentOutput::Message(msg) => {
                    if msg.get("type").and_then(Value::as_str) == Some("result") {
                        assert_eq!(msg["subtype"], "success");
                        assert_eq!(msg["result"], "All done.");
                        saw_result = true;
                        break;
                    }
                }
                AgentOutput::Exited { why } => panic!("unexpected exit: {why}"),
            }
        }
        assert!(saw_result);

        // Turn 2: slow turn interrupted via turn/interrupt.
        agent.say("SLOW task").await.unwrap();
        while let Some(ev) = rx.recv().await {
            if let AgentOutput::Message(msg) = ev
                && msg.pointer("/event/delta/text").and_then(Value::as_str) == Some("Wait")
            {
                break;
            }
        }
        agent.interrupt().await.unwrap();
        let mut saw_interrupted = false;
        while let Some(ev) = rx.recv().await {
            if let AgentOutput::Message(msg) = ev
                && msg.get("type").and_then(Value::as_str) == Some("result")
            {
                assert_eq!(msg["stop_reason"], "interrupted");
                saw_interrupted = true;
                break;
            }
        }
        assert!(saw_interrupted);

        agent.close().await;
        let seen = methods.lock().unwrap().clone();
        assert!(seen.contains(&"initialize".to_owned()));
        assert!(seen.contains(&"initialized".to_owned()));
        assert!(seen.contains(&"thread/start".to_owned()));
        assert!(seen.contains(&"turn/start".to_owned()));
        assert!(seen.contains(&"turn/interrupt".to_owned()));
    }
}
