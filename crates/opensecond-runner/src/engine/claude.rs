//! Claude Code, through its own command line: `claude -p` with stream-json in and out, one
//! process per open session, its account chosen by `CLAUDE_CONFIG_DIR`.
//!
//! The runner writes user messages and control requests (`interrupt`, `initialize`,
//! `get_usage`) as JSON lines on its standard input and reads every message, control answer and
//! permission question (`can_use_tool`, sent because of `--permission-prompt-tool=stdio`) from its
//! standard output.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use super::{Agent, AgentOutput, Engine, EngineError, Launch, Pending, SessionStart};

/// The most of a line the runner reads: a message carrying a whole file or picture can be large.
const MAX_LINE: usize = 64 * 1024 * 1024;

/// Maximum serialized byte size for inline `--settings` or `--mcp-config` JSON arguments before
/// spilling to a private file (staying well below the 128 KiB Linux `MAX_ARG_STRLEN` limit).
const MAX_INLINE_JSON_ARG_BYTES: usize = 32 * 1024;

/// Lowercase hexadecimal digits for random temporary file suffixes.
const HEX: &[u8; 16] = b"0123456789abcdef";

/// Removes a session-scoped temporary argument file when dropped.
#[derive(Debug)]
struct TempFileGuard {
    path: PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.path));
    }
}

/// Prepared command-line arguments together with guards for any private files they reference.
#[derive(Debug)]
struct PreparedArgs {
    args: Vec<String>,
    guards: Vec<TempFileGuard>,
}

/// Claude Code's command line.
#[derive(Debug, Clone)]
pub struct ClaudeCode {
    command: PathBuf,
    prompts_dir: Option<PathBuf>,
}

impl ClaudeCode {
    /// The agent at `command` (`claude` on the `PATH`, or a path).
    #[must_use]
    pub fn new(command: PathBuf) -> Self {
        Self {
            command,
            prompts_dir: None,
        }
    }

    /// Stores session-scoped prompt and large JSON argument files inside `dir`.
    #[must_use]
    pub fn with_prompts_dir(mut self, dir: PathBuf) -> Self {
        self.prompts_dir = Some(dir);
        self
    }

    /// Best-effort cleanup of leftover regular files inside `dir` (never follows symlinks or
    /// descends into subdirectories).
    pub fn sweep_stale_prompt_files(dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|ft| ft.is_file()) {
                drop(std::fs::remove_file(entry.path()));
            }
        }
    }

    /// The arguments a launch becomes without writing any temporary files.
    #[must_use]
    pub fn args(launch: &Launch) -> Vec<String> {
        Self::build_args(launch, None, None, None)
    }

    fn build_args(
        launch: &Launch,
        prompt_file: Option<&Path>,
        mcp_file: Option<&Path>,
        settings_file: Option<&Path>,
    ) -> Vec<String> {
        let mut a: Vec<String> = launch.program_args.clone();
        a.extend(
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--input-format",
                "stream-json",
            ]
            .into_iter()
            .map(str::to_owned),
        );
        match launch.permission_mode.as_deref() {
            Some("dontAsk") => {
                a.extend([
                    "--permission-mode".to_owned(),
                    "dontAsk".to_owned(),
                    "--allowedTools".to_owned(),
                    "mcp__opensecond__*".to_owned(),
                ]);
            }
            Some("ask") => {
                a.extend([
                    "--permission-mode".to_owned(),
                    "default".to_owned(),
                    "--allowedTools".to_owned(),
                    "mcp__opensecond__*".to_owned(),
                ]);
            }
            _ => {
                // Every session runs with full access in its folder, as a terminal session with
                // the flag would; since `-p` without a mode starts in the asking mode, the mode
                // is always given.
                a.extend([
                    "--permission-mode".to_owned(),
                    "bypassPermissions".to_owned(),
                    "--allow-dangerously-skip-permissions".to_owned(),
                ]);
            }
        }
        if launch.partial_messages {
            a.push("--include-partial-messages".to_owned());
            a.extend([
                "--thinking=adaptive".to_owned(),
                "--thinking-display=summarized".to_owned(),
            ]);
        }
        if launch.ask_runner {
            a.push("--permission-prompt-tool=stdio".to_owned());
        }
        match &launch.session {
            SessionStart::Fresh => {}
            SessionStart::New(id) => a.extend(["--session-id".to_owned(), id.clone()]),
            SessionStart::Resume(id) => a.extend(["--resume".to_owned(), id.clone()]),
        }
        if let Some(m) = &launch.model {
            a.extend(["--model".to_owned(), m.clone()]);
        }
        if let Some(e) = &launch.effort {
            a.extend(["--effort".to_owned(), e.clone()]);
        }
        if !launch.disallowed_tools.is_empty() {
            a.push("--disallowedTools".to_owned());
            a.extend(launch.disallowed_tools.iter().cloned());
        }
        if let Some(path) = settings_file {
            a.extend(["--settings".to_owned(), path.display().to_string()]);
        } else if let Some(s) = &launch.settings {
            a.extend(["--settings".to_owned(), s.to_string()]);
        }
        if let Some(path) = prompt_file.or(launch.append_system_prompt_file.as_deref()) {
            a.extend([
                "--append-system-prompt-file".to_owned(),
                path.display().to_string(),
            ]);
        } else if let Some(p) = launch
            .append_system_prompt
            .as_deref()
            .filter(|p| !p.is_empty())
        {
            a.extend(["--append-system-prompt".to_owned(), p.to_owned()]);
        }
        if let Some(path) = mcp_file {
            a.extend(["--mcp-config".to_owned(), path.display().to_string()]);
        } else if let Some(m) = &launch.mcp_servers {
            a.extend([
                "--mcp-config".to_owned(),
                serde_json::json!({ "mcpServers": m }).to_string(),
            ]);
        }
        if launch.strict_mcp {
            a.push("--strict-mcp-config".to_owned());
        }
        for d in &launch.add_dirs {
            a.extend(["--add-dir".to_owned(), d.display().to_string()]);
        }
        a
    }

    fn resolved_prompts_dir(&self) -> PathBuf {
        if let Some(dir) = &self.prompts_dir {
            return dir.clone();
        }
        #[cfg(unix)]
        {
            std::env::temp_dir().join(format!(
                "opensecond-runner-prompts-{}",
                rustix::process::getuid().as_raw()
            ))
        }
        #[cfg(not(unix))]
        {
            std::env::temp_dir().join("opensecond-runner-prompts")
        }
    }

    fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir)?.permissions().mode();
            if mode & 0o777 != 0o700 {
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    }

    fn session_tag(launch: &Launch) -> String {
        let raw = launch
            .set_env
            .iter()
            .find(|(k, _)| k == crate::wire::SESSION_VAR)
            .map(|(_, v)| v.as_str())
            .or(match &launch.session {
                SessionStart::New(id) | SessionStart::Resume(id) => Some(id.as_str()),
                SessionStart::Fresh => None,
            })
            .unwrap_or("session");
        let sanitized: String = raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(48)
            .collect();
        if sanitized.is_empty() {
            "session".to_owned()
        } else {
            sanitized
        }
    }

    fn write_private_file(
        &self,
        launch: &Launch,
        kind: &str,
        ext: &str,
        contents: &[u8],
    ) -> std::io::Result<TempFileGuard> {
        let dir = self.resolved_prompts_dir();
        Self::ensure_private_dir(&dir)?;
        let mut rand_bytes = [0u8; 8];
        getrandom::getrandom(&mut rand_bytes)
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        let mut hex = String::with_capacity(16);
        for byte in rand_bytes {
            hex.push(char::from(HEX[usize::from(byte >> 4)]));
            hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        let tag = Self::session_tag(launch);
        let path = dir.join(format!("{tag}-{kind}-{hex}.{ext}"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut file = opts.open(&path)?;
        file.write_all(contents)?;
        file.flush()?;
        Ok(TempFileGuard { path })
    }

    fn prepare_args(&self, launch: &Launch) -> Result<PreparedArgs, EngineError> {
        let command_label = launch
            .program
            .as_ref()
            .unwrap_or(&self.command)
            .display()
            .to_string();
        let map_err = |source| EngineError::Start {
            command: command_label.clone(),
            source,
        };
        let mut guards = Vec::new();
        let prompt_path = if launch.append_system_prompt_file.is_none()
            && let Some(p) = launch
                .append_system_prompt
                .as_deref()
                .filter(|p| !p.is_empty())
        {
            let guard = self
                .write_private_file(launch, "append-system-prompt", "txt", p.as_bytes())
                .map_err(map_err)?;
            let path = guard.path.clone();
            guards.push(guard);
            Some(path)
        } else {
            None
        };
        let settings_path = if let Some(s) = &launch.settings {
            let json = s.to_string();
            if json.len() > MAX_INLINE_JSON_ARG_BYTES {
                let guard = self
                    .write_private_file(launch, "settings", "json", json.as_bytes())
                    .map_err(map_err)?;
                let path = guard.path.clone();
                guards.push(guard);
                Some(path)
            } else {
                None
            }
        } else {
            None
        };
        let mcp_path = if let Some(m) = &launch.mcp_servers {
            let json = serde_json::json!({ "mcpServers": m }).to_string();
            if json.len() > MAX_INLINE_JSON_ARG_BYTES {
                let guard = self
                    .write_private_file(launch, "mcp-config", "json", json.as_bytes())
                    .map_err(map_err)?;
                let path = guard.path.clone();
                guards.push(guard);
                Some(path)
            } else {
                None
            }
        } else {
            None
        };
        let args = Self::build_args(
            launch,
            prompt_path.as_deref(),
            mcp_path.as_deref(),
            settings_path.as_deref(),
        );
        Ok(PreparedArgs { args, guards })
    }
}

impl Engine for ClaudeCode {
    fn start(
        &self,
        launch: &Launch,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        let command = launch.program.as_ref().unwrap_or(&self.command);
        let prepared = self.prepare_args(launch)?;
        let mut cmd = Command::new(command);
        cmd.args(&prepared.args)
            .current_dir(&launch.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if launch.clear_env {
            cmd.env_clear();
        } else {
            for k in &launch.remove_env {
                cmd.env_remove(k);
            }
        }
        for (k, v) in &launch.set_env {
            cmd.env(k, v);
        }
        if let Some(window) = launch.auto_compact_window {
            cmd.env("CLAUDE_CODE_AUTO_COMPACT_WINDOW", window.to_string());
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
                source: std::io::Error::other("no pipes"),
            });
        };
        let pending: Pending = Arc::default();
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (kill_tx, kill_rx) = oneshot::channel::<()>();
        let agent = Agent::stream_json(Box::new(stdin), Arc::clone(&pending), kill_tx);

        let tail = super::keep_tail(stderr);

        let reading = tokio::spawn(read_lines(stdout, out_tx.clone(), Arc::clone(&pending)));

        let guards = prepared.guards;
        tokio::spawn(async move {
            tokio::select! {
                status = child.wait() => {
                    drop(reading.await);
                    let why = super::exit_words(status, &tail).await;
                    pending.lock().await.clear();
                    drop(out_tx.send(AgentOutput::Exited { why }));
                }
                _ = kill_rx => {
                    drop(child.start_kill());
                    drop(child.wait().await);
                    reading.abort();
                    pending.lock().await.clear();
                }
            }
            drop(guards);
        });
        Ok((agent, out_rx))
    }
}

/// Reads the agent's output, one JSON line at a time, until it ends.
async fn read_lines<R: tokio::io::AsyncRead + Unpin>(
    output: R,
    out: mpsc::UnboundedSender<AgentOutput>,
    pending: Pending,
) {
    let mut lines = BufReader::with_capacity(1 << 16, output);
    let mut line = Vec::new();
    loop {
        line.clear();
        match lines.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) if line.len() > MAX_LINE => continue,
            Ok(_) => {}
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        route(v, &out, &pending).await;
    }
}

/// An agent over any pair of pipes, speaking Claude Code's stream-json: the runner writes to
/// `input` and reads `output`; the agent ends when its output does. For a stand-in agent (the
/// tests'), or one reached some other way than a child process.
pub fn piped<W, R>(input: W, output: R) -> (Agent, mpsc::UnboundedReceiver<AgentOutput>)
where
    W: tokio::io::AsyncWrite + Send + Unpin + 'static,
    R: tokio::io::AsyncRead + Send + Unpin + 'static,
{
    let pending: Pending = Arc::default();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (kill_tx, kill_rx) = oneshot::channel::<()>();
    let agent = Agent::stream_json(Box::new(input), Arc::clone(&pending), kill_tx);
    let reading = tokio::spawn(read_lines(output, out_tx.clone(), Arc::clone(&pending)));
    tokio::spawn(async move {
        tokio::select! {
            _ = reading => {
                pending.lock().await.clear();
                drop(out_tx.send(AgentOutput::Exited { why: "its output ended".to_owned() }));
            }
            _ = kill_rx => pending.lock().await.clear(),
        }
    });
    (agent, out_rx)
}

/// One line from the agent: a control answer resolves its request, a permission question and every
/// other message go to the session.
async fn route(v: Value, out: &mpsc::UnboundedSender<AgentOutput>, pending: &Pending) {
    match v.get("type").and_then(Value::as_str) {
        Some("control_response") => {
            let r = v.get("response").cloned().unwrap_or(Value::Null);
            let Some(id) = r.get("request_id").and_then(Value::as_str) else {
                return;
            };
            if let Some(tx) = pending.lock().await.remove(id) {
                let answer = if r.get("subtype").and_then(Value::as_str) == Some("error") {
                    Err(r
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("refused")
                        .to_owned())
                } else {
                    Ok(r.get("response").cloned().unwrap_or(Value::Null))
                };
                drop(tx.send(answer));
            }
        }
        Some("control_request") => {
            let id = v
                .get("request_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let r = v.get("request").cloned().unwrap_or(Value::Null);
            if r.get("subtype").and_then(Value::as_str) == Some("can_use_tool") {
                drop(
                    out.send(AgentOutput::Permission {
                        request_id: id,
                        tool: r
                            .get("tool_name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        input: r.get("input").cloned().unwrap_or(Value::Null),
                        tool_use_id: r
                            .get("tool_use_id")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    }),
                );
            }
        }
        Some("keep_alive" | "control_cancel_request") => {}
        _ => drop(out.send(AgentOutput::Message(v))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_becomes_the_agents_arguments() {
        let launch = Launch {
            model: Some("opus".to_owned()),
            effort: Some("high".to_owned()),
            session: SessionStart::Resume("0000-1".to_owned()),
            disallowed_tools: vec!["AskUserQuestion".to_owned()],
            partial_messages: true,
            ..Launch::default()
        };
        let a = ClaudeCode::args(&launch).join(" ");
        assert!(a.starts_with("-p --output-format stream-json --verbose --input-format stream-json --permission-mode bypassPermissions"));
        assert!(
            a.contains("--resume 0000-1")
                && a.contains("--model opus")
                && a.contains("--effort high")
        );
        assert!(
            a.contains("--include-partial-messages")
                && a.contains("--disallowedTools AskUserQuestion")
        );
        assert!(!a.contains("--permission-prompt-tool"));
    }

    #[test]
    fn room_permission_modes_and_env_tokens_never_enter_cli_args() {
        let ask = Launch {
            ask_runner: true,
            permission_mode: Some("ask".to_owned()),
            set_env: vec![(
                "OPENSECOND_MCP_TOKEN".to_owned(),
                "tok-secret-123".to_owned(),
            )],
            ..Launch::default()
        };
        let ask_args = ClaudeCode::args(&ask).join(" ");
        assert!(ask_args.contains("--permission-mode default"));
        assert!(ask_args.contains("--allowedTools mcp__opensecond__*"));
        assert!(ask_args.contains("--permission-prompt-tool=stdio"));
        assert!(!ask_args.contains("bypassPermissions"));
        assert!(!ask_args.contains("tok-secret-123"));

        let dont_ask = Launch {
            ask_runner: false,
            permission_mode: Some("dontAsk".to_owned()),
            ..Launch::default()
        };
        let da_args = ClaudeCode::args(&dont_ask).join(" ");
        assert!(da_args.contains("--permission-mode dontAsk"));
        assert!(da_args.contains("--allowedTools mcp__opensecond__*"));
        assert!(!da_args.contains("--permission-prompt-tool"));
        assert!(!da_args.contains("bypassPermissions"));
    }

    #[test]
    fn large_append_system_prompt_uses_private_file_flag_and_never_enters_argv() {
        let dir = tempfile::tempdir().unwrap();
        let prompts_dir = dir.path().join("prompts");
        let prompt = "x".repeat(256 * 1024);
        let launch = Launch {
            append_system_prompt: Some(prompt.clone()),
            set_env: vec![(crate::wire::SESSION_VAR.to_owned(), "r-session1".to_owned())],
            ..Launch::default()
        };
        let engine = ClaudeCode::new(PathBuf::from("claude")).with_prompts_dir(prompts_dir.clone());
        let prepared = engine.prepare_args(&launch).unwrap();

        let idx = prepared
            .args
            .iter()
            .position(|a| a == "--append-system-prompt-file")
            .unwrap();
        let path = PathBuf::from(&prepared.args[idx + 1]);
        assert!(path.starts_with(&prompts_dir));
        assert!(!prepared.args.iter().any(|a| a == "--append-system-prompt"));
        assert!(prepared.args.iter().all(|a| a.len() < 4096));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), prompt);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            let dir_mode = std::fs::metadata(&prompts_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);
            assert_eq!(dir_mode, 0o700);
        }

        drop(prepared);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spawning_with_over_200kb_system_prompt_avoids_e2big() {
        use std::os::unix::fs::PermissionsExt as _;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let prompts_dir = dir.path().join("prompts");
        let script = dir.path().join("fake-claude.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\n\
             file=\"\"\n\
             while [ $# -gt 0 ]; do\n\
               if [ \"$1\" = \"--append-system-prompt-file\" ]; then\n\
                 file=\"$2\"\n\
                 shift 2\n\
                 continue\n\
               fi\n\
               shift\n\
             done\n\
             count=$(wc -c < \"$file\" | tr -d ' ')\n\
             printf '{\"type\":\"result\",\"bytes\":%s}\\n' \"$count\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let prompt = "p".repeat(256 * 1024);
        let launch = Launch {
            cwd: dir.path().to_path_buf(),
            append_system_prompt: Some(prompt),
            set_env: vec![(crate::wire::SESSION_VAR.to_owned(), "r-big".to_owned())],
            ..Launch::default()
        };
        let engine = ClaudeCode::new(script).with_prompts_dir(prompts_dir.clone());
        let (_agent, mut out) = engine.start(&launch).unwrap();

        let mut saw_bytes = None;
        let mut exited = false;
        while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_secs(5), out.recv()).await {
            match msg {
                AgentOutput::Message(v)
                    if v.get("type").and_then(Value::as_str) == Some("result") =>
                {
                    saw_bytes = v.get("bytes").and_then(Value::as_u64);
                }
                AgentOutput::Exited { .. } => {
                    exited = true;
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(saw_bytes, Some(256 * 1024));
        assert!(exited);

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let remaining = std::fs::read_dir(&prompts_dir).map_or(0, Iterator::count);
                if remaining == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }

    #[test]
    fn oversized_mcp_config_and_settings_spill_to_private_json_files() {
        let dir = tempfile::tempdir().unwrap();
        let prompts_dir = dir.path().join("prompts");
        let engine = ClaudeCode::new(PathBuf::from("claude")).with_prompts_dir(prompts_dir.clone());

        let small_launch = Launch {
            settings: Some(serde_json::json!({ "ok": true })),
            mcp_servers: Some(serde_json::json!({
                "srv": { "type": "http", "url": "http://127.0.0.1:8080/mcp" }
            })),
            ..Launch::default()
        };
        let small = engine.prepare_args(&small_launch).unwrap();
        let settings_idx = small.args.iter().position(|a| a == "--settings").unwrap();
        let mcp_idx = small.args.iter().position(|a| a == "--mcp-config").unwrap();
        assert!(small.args[settings_idx + 1].starts_with('{'));
        assert!(small.args[mcp_idx + 1].starts_with('{'));
        assert!(small.guards.is_empty());

        let big_val = "z".repeat(MAX_INLINE_JSON_ARG_BYTES + 1024);
        let big_launch = Launch {
            settings: Some(serde_json::json!({ "blob": big_val })),
            mcp_servers: Some(serde_json::json!({
                "srv": { "type": "http", "url": "http://127.0.0.1:8080/mcp", "note": big_val }
            })),
            ..Launch::default()
        };
        let big = engine.prepare_args(&big_launch).unwrap();
        let settings_idx = big.args.iter().position(|a| a == "--settings").unwrap();
        let mcp_idx = big.args.iter().position(|a| a == "--mcp-config").unwrap();
        let settings_path = PathBuf::from(&big.args[settings_idx + 1]);
        let mcp_path = PathBuf::from(&big.args[mcp_idx + 1]);
        assert!(settings_path.starts_with(&prompts_dir));
        assert!(mcp_path.starts_with(&prompts_dir));
        assert_eq!(
            settings_path.extension().and_then(|s| s.to_str()),
            Some("json")
        );
        assert_eq!(mcp_path.extension().and_then(|s| s.to_str()), Some("json"));

        let parsed_settings: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
        let parsed_mcp: Value =
            serde_json::from_str(&std::fs::read_to_string(&mcp_path).unwrap()).unwrap();
        assert_eq!(parsed_settings["blob"], big_val);
        assert_eq!(parsed_mcp["mcpServers"]["srv"]["note"], big_val);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for p in [&settings_path, &mcp_path] {
                let mode = std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }
        }

        drop(big);
        assert!(!settings_path.exists());
        assert!(!mcp_path.exists());
    }
}
