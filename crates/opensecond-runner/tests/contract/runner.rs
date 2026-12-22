//! The runner's side of the runner protocol, against the server's own types (`opensecond-api`):
//! a whole runner in-process, driven over its HTTP API like the server drives it, with a stand-in
//! agent that speaks Claude Code's stream-json and a stand-in server that keeps everything it is
//! sent. Each answer and each event is read with the types the server and the apps read it with.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse as _, Response};
use futures_util::StreamExt as _;
use opensecond_api::machines::{Cpu, Memory};
use opensecond_api::runner::actions::SentToSession;
use opensecond_api::runner::new_session::{BranchList, FolderList, OpenedSession};
use opensecond_api::runner::steps::StepKind;
use opensecond_api::runner::transcript::{SessionLive, Transcript};
use opensecond_runner::config::Config;
use opensecond_runner::engine::claude::piped;
use opensecond_runner::engine::{Agent, AgentOutput, Engine, EngineError, Launch, SessionStart};
use opensecond_runner::runner::{Options, Runner};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::sync::mpsc;

pub(crate) const TOKEN: &str = "test-token-0123456789";

// ── The stand-in agent ──────────────────────────────────────────────────────────────────────────

/// Speaks Claude Code's stream-json. A message with `LIMIT` in it ends on a usage limit when the
/// session runs on the account whose folder is `limited`; one with `SLOW` waits for an interrupt;
/// any other gets an answer with thinking, words as they're typed, a tool call and its result.
#[derive(Debug, Default)]
struct Scripted {
    limited: Option<PathBuf>,
    launches: Mutex<Vec<Launch>>,
}

impl Engine for Scripted {
    fn start(
        &self,
        launch: &Launch,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        self.launches.lock().unwrap().push(launch.clone());
        let (runner_in, agent_in) = tokio::io::duplex(1 << 20);
        let (mut agent_out, runner_out) = tokio::io::duplex(1 << 20);
        let dir = launch
            .set_env
            .iter()
            .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
            .map(|(_, v)| PathBuf::from(v));
        let limited = self.limited.is_some() && dir == self.limited;
        let session = match &launch.session {
            SessionStart::New(id) | SessionStart::Resume(id) => id.clone(),
            SessionStart::Fresh => "00000000-0000-4000-8000-000000000000".to_owned(),
        };
        if launch.permission_mode.is_some()
            && let Some(ref config_dir) = dir
        {
            let proj = config_dir.join("projects").join("stub");
            drop(std::fs::create_dir_all(&proj));
            drop(std::fs::write(proj.join(format!("{session}.jsonl")), ""));
        }
        tokio::spawn(async move {
            let mut lines = BufReader::new(agent_in).lines();
            let mut waiting = false;
            while let Ok(Some(line)) = lines.next_line().await {
                let m: Value = serde_json::from_str(&line).unwrap();
                let mut say = Vec::new();
                match m["type"].as_str() {
                    Some("control_request") => {
                        let id = m["request_id"].clone();
                        let answer = match m["request"]["subtype"].as_str() {
                            Some("initialize") => {
                                json!({ "account": { "email": "one@example.com", "subscriptionType": "max" } })
                            }
                            Some("get_usage") => {
                                json!({ "rate_limits": { "five_hour": { "utilization": 12.0, "resets_at": "2099-01-01T00:00:00Z" } } })
                            }
                            _ => json!({}),
                        };
                        say.push(json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": answer } }));
                        if m["request"]["subtype"] == "interrupt" && waiting {
                            waiting = false;
                            say.push(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "result": "" }));
                        }
                    }
                    Some("user") => {
                        let text = m["message"]["content"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned();
                        say.push(
                            json!({ "type": "system", "subtype": "init", "session_id": session }),
                        );
                        if text.contains("LIMIT") && limited {
                            say.push(json!({ "type": "result", "subtype": "success", "is_error": true, "result": "You've hit your limit · resets 3pm" }));
                        } else if text.contains("SLOW") {
                            say.push(json!({ "type": "assistant", "message": { "content": [ { "type": "text", "text": "Starting." } ] } }));
                            waiting = true;
                        } else if text.contains("SECRET") {
                            let long_new = "line\n".repeat(1200);
                            say.extend([
                                json!({ "type": "assistant", "message": { "content": [
                                    { "type": "tool_use", "id": "c-sec", "name": "Read", "input": { "file_path": "/work/.env" } },
                                ] } }),
                                json!({ "type": "user", "message": { "content": [
                                    { "type": "tool_result", "tool_use_id": "c-sec", "content": "PRIVATE_VALUE_DO_NOT_LEAK" },
                                ] } }),
                                json!({ "type": "assistant", "message": { "content": [
                                    { "type": "tool_use", "id": "c-edit", "name": "Edit", "input": { "file_path": "/work/big.txt", "old_string": "old", "new_string": long_new } },
                                ] } }),
                                json!({ "type": "user", "message": { "content": [
                                    { "type": "tool_result", "tool_use_id": "c-edit", "content": "ok" },
                                ] } }),
                                json!({ "type": "assistant", "message": { "content": [ { "type": "text", "text": "Room answer." } ] } }),
                                json!({ "type": "result", "subtype": "success", "is_error": false, "result": "Room answer." }),
                            ]);
                        } else {
                            say.extend(answer());
                        }
                    }
                    _ => {}
                }
                for s in say {
                    let mut b = s.to_string().into_bytes();
                    b.push(b'\n');
                    if agent_out.write_all(&b).await.is_err() {
                        return;
                    }
                }
            }
        });
        Ok(piped(runner_in, runner_out))
    }
}

fn answer() -> Vec<Value> {
    let ev = |e: Value| json!({ "type": "stream_event", "event": e });
    vec![
        ev(json!({ "type": "content_block_start", "content_block": { "type": "thinking" } })),
        ev(
            json!({ "type": "content_block_delta", "delta": { "type": "thinking_delta", "thinking": "Looking at it" } }),
        ),
        json!({ "type": "assistant", "message": { "content": [
            { "type": "thinking", "thinking": "Looking at it." },
            { "type": "tool_use", "id": "call-1", "name": "Bash", "input": { "command": "cargo test" } },
        ] } }),
        json!({ "type": "user", "message": { "content": [ { "type": "tool_result", "tool_use_id": "call-1", "content": "test result: ok" } ] } }),
        ev(json!({ "type": "content_block_start", "content_block": { "type": "text" } })),
        ev(
            json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": "All " } }),
        ),
        ev(
            json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": "green." } }),
        ),
        ev(json!({ "type": "message_delta", "usage": { "output_tokens": 9 } })),
        json!({ "type": "assistant", "message": { "content": [ { "type": "text", "text": "All green.\nSTATUS: done" } ] } }),
        json!({ "type": "result", "subtype": "success", "is_error": false, "result": "All green.\nSTATUS: done",
                "usage": { "input_tokens": 10, "output_tokens": 9 }, "total_cost_usd": 0.01 }),
    ]
}

/// Speaks the Agent Client Protocol as `agy acp` does: a session is `acp-1` (resumed when asked
/// for by that id), and each prompt gets thinking, words, a shell command and its output, a plan
/// and an answer. A prompt with `SLOW` in it waits for `session/cancel`.
#[derive(Debug, Default)]
struct ScriptedAcp {
    launches: Mutex<Vec<Launch>>,
    /// Each request's method and params, in order.
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    next_session: Arc<std::sync::atomic::AtomicUsize>,
}

fn scripted_acp_prompt(id: Value, sid: &str, text: &str, slow: &mut Option<Value>) -> Vec<Value> {
    let update = |u: Value| json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": sid, "update": u } });
    if text.contains("SLOW") {
        *slow = Some(id);
        return vec![update(
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Starting." } }),
        )];
    }
    if text.contains("NOT_FOUND_ALWAYS") || (text.contains("NOT_FOUND_ONCE") && sid == "acp-1") {
        let mut say = Vec::new();
        if text.contains("NOT_FOUND_ONCE") {
            say.push(update(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call-nf",
                "name": "edit_file",
                "kind": "edit",
                "status": "completed",
                "title": "Cargo.toml",
                "rawInput": { "TargetFile": "Cargo.toml" }
            })));
        }
        say.extend([
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n" } })),
            json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
        ]);
        return say;
    }
    if text.contains("NOT_FOUND_ONCE") {
        return vec![
            update(
                json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Recovered cleanly.\n" } }),
            ),
            update(
                json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "STATUS: done" } }),
            ),
            json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn", "usage": { "inputTokens": 12, "outputTokens": 7 } } }),
        ];
    }
    if text.contains("INVALID_ARG_ALWAYS") || (text.contains("INVALID_ARG_TWICE") && sid == "acp-1")
    {
        let mut say = Vec::new();
        if text.contains("INVALID_ARG_TWICE") && text.contains("second") {
            say.push(update(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call-ia",
                "name": "edit_file",
                "kind": "edit",
                "status": "completed",
                "title": "config.toml",
                "rawInput": { "TargetFile": "config.toml" }
            })));
        }
        say.extend([
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "\n⚠ INVALID_ARGUMENT (code 400): Request contains an invalid argument.\n" } })),
            json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
        ]);
        return say;
    }
    if text.contains("INVALID_ARG_TWICE") {
        return vec![
            update(
                json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Recovered from 400.\n" } }),
            ),
            update(
                json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "STATUS: done" } }),
            ),
            json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn", "usage": { "inputTokens": 12, "outputTokens": 7 } } }),
        ];
    }
    vec![
        update(
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Looking at it." } }),
        ),
        update(
            json!({ "sessionUpdate": "tool_call", "toolCallId": "call-1", "name": "run_command", "kind": "execute", "status": "in_progress",
            "title": "cargo test", "rawInput": { "CommandLine": "cargo test" } }),
        ),
        update(
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "call-1", "status": "completed",
            "content": [{ "type": "content", "content": { "type": "text", "text": "test result: ok" } }] }),
        ),
        update(
            json!({ "sessionUpdate": "plan", "entries": [{ "content": "Run the tests", "status": "completed", "priority": "high" }] }),
        ),
        update(
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "All green.\n" } }),
        ),
        update(
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "STATUS: done" } }),
        ),
        json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn", "usage": { "inputTokens": 10, "outputTokens": 9 } } }),
    ]
}

impl Engine for ScriptedAcp {
    fn start(
        &self,
        launch: &Launch,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        self.launches.lock().unwrap().push(launch.clone());
        let (runner_in, agent_in) = tokio::io::duplex(1 << 20);
        let (mut agent_out, runner_out) = tokio::io::duplex(1 << 20);
        let calls = Arc::clone(&self.calls);
        let next_session = Arc::clone(&self.next_session);
        tokio::spawn(async move {
            let mut lines = BufReader::new(agent_in).lines();
            let mut slow: Option<Value> = None;
            let mut active_session = String::from("acp-1");
            while let Ok(Some(line)) = lines.next_line().await {
                let m: Value = serde_json::from_str(&line).unwrap();
                let method = m["method"].as_str().unwrap_or_default().to_owned();
                calls
                    .lock()
                    .unwrap()
                    .push((method.clone(), m["params"].clone()));
                let id = m["id"].clone();
                let mut say = Vec::new();
                match method.as_str() {
                    "initialize" => say.push(json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } })),
                    "session/new" => {
                        let n = next_session.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        active_session = format!("acp-{n}");
                        say.push(json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": active_session,
                            "models": { "currentModelId": "gemini-4-neon-medium", "availableModels": [{ "modelId": "gemini-4-neon-high" }, { "modelId": "gemini-4-neon-medium" }] } } }));
                    }
                    "session/resume" if m["params"]["sessionId"] == "acp-1" => {
                        active_session = String::from("acp-1");
                        say.push(json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
                    }
                    "session/resume" => say.push(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32002, "message": "no such session" } })),
                    "session/set_model" => say.push(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
                    "session/cancel" => {
                        if let Some(id) = slow.take() {
                            say.push(json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "cancelled" } }));
                        }
                    }
                    "session/prompt" => {
                        let sid = m["params"]["sessionId"]
                            .as_str()
                            .unwrap_or(&active_session)
                            .to_owned();
                        let text = m["params"]["prompt"][0]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned();
                        say.extend(scripted_acp_prompt(id, &sid, &text, &mut slow));
                    }
                    _ => {}
                }
                for s in say {
                    let mut b = s.to_string().into_bytes();
                    b.push(b'\n');
                    if agent_out.write_all(&b).await.is_err() {
                        return;
                    }
                }
            }
        });
        Ok(opensecond_runner::engine::acp::piped(
            runner_in, runner_out, launch,
        ))
    }
}

// ── The stand-in server ─────────────────────────────────────────────────────────────────────────

pub(crate) type Heard = Arc<Mutex<Vec<(String, Value)>>>;

/// The runner's connections the stand-in server took, as they came.
pub(crate) type Sockets = Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<WebSocket>>>;

/// What the stand-in server keeps: what it was sent, and the `Authorization` of each
/// connection the runner opened.
#[derive(Clone)]
struct Kept {
    heard: Heard,
    dialed: Arc<Mutex<Vec<String>>>,
    sockets: mpsc::UnboundedSender<WebSocket>,
}

/// A stand-in server that keeps everything it is sent, and takes the runner's connection when
/// it carries the runner's token (401 otherwise), handing each one to the test.
async fn server() -> (String, Heard, Arc<Mutex<Vec<String>>>, Sockets) {
    async fn take(
        State(kept): State<Kept>,
        uri: Uri,
        headers: HeaderMap,
        upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
        body: Bytes,
    ) -> Response {
        if uri.path() == "/api/runner/connect" {
            let said = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            kept.dialed.lock().unwrap().push(said.clone());
            if said != format!("Bearer {TOKEN}") {
                return (
                    StatusCode::UNAUTHORIZED,
                    r#"{"error":"runners use their token"}"#,
                )
                    .into_response();
            }
            let Ok(upgrade) = upgrade else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            let sockets = kept.sockets.clone();
            return upgrade.on_upgrade(move |socket| async move {
                drop(sockets.send(socket));
            });
        }
        let v = serde_json::from_slice(&body).unwrap_or(Value::Null);
        kept.heard.lock().unwrap().push((uri.path().to_owned(), v));
        if uri.path() == "/api/runner/mcp" {
            r#"{"mcpServers":{}}"#.into_response()
        } else {
            r#"{"ok":true}"#.into_response()
        }
    }
    let heard: Heard = Arc::default();
    let dialed = Arc::default();
    let (sockets, taken) = mpsc::unbounded_channel();
    let kept = Kept {
        heard: Arc::clone(&heard),
        dialed: Arc::clone(&dialed),
        sockets,
    };
    let app = axum::Router::new().fallback(take).with_state(kept);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        format!("http://{at}"),
        heard,
        dialed,
        Arc::new(tokio::sync::Mutex::new(taken)),
    )
}

pub(crate) fn events(heard: &Heard, kind: &str) -> Vec<Value> {
    heard
        .lock()
        .unwrap()
        .iter()
        .filter(|(p, v)| p == "/api/runner/events" && v["kind"] == kind)
        .map(|(_, v)| v.clone())
        .collect()
}

// ── The runner ──────────────────────────────────────────────────────────────────────────────────

pub(crate) struct Hut {
    _dir: tempfile::TempDir,
    pub(crate) work: PathBuf,
    base: String,
    http: reqwest::Client,
    pub(crate) heard: Heard,
    /// The `Authorization` of each connection the runner opened to the stand-in server.
    pub(crate) dialed: Arc<Mutex<Vec<String>>>,
    /// The runner's connections, as the stand-in server took them.
    pub(crate) sockets: Sockets,
    engine: Arc<Scripted>,
    acp: Arc<ScriptedAcp>,
    pub(crate) runner: Option<Runner>,
}

pub(crate) async fn hut(limit_first: bool) -> Hut {
    Box::pin(hut_with_inner(limit_first, None)).await
}

/// A real server's address and a pairing code it made.
pub(crate) struct Pairing {
    pub(crate) server: String,
    pub(crate) code: String,
}

/// A runner that reports to the stand-in server with its token already written, or, with
/// `pairing`, one that pairs with a real server first (as `laptop`, with no address of its own)
/// and reports there.
pub(crate) async fn hut_with(limit_first: bool, pairing: Option<Pairing>) -> Hut {
    Box::pin(hut_with_inner(limit_first, pairing)).await
}

async fn hut_with_inner(limit_first: bool, pairing: Option<Pairing>) -> Hut {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let (stand_in, heard, dialed, sockets) = server().await;
    let server = pairing
        .as_ref()
        .map_or(stand_in, |pairing| pairing.server.clone());
    let accounts: Vec<Value> = ["a", "b"]
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let folder = dir.path().join(format!("agent-{id}"));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(".credentials.json"), "{}").unwrap();
            json!({ "id": id, "name": format!("Account {id}"), "configDir": folder, "order": i + 1 })
        })
        .collect();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("accounts.json"),
        serde_json::to_string(&accounts).unwrap(),
    )
    .unwrap();
    if pairing.is_none() {
        std::fs::write(home.join("token"), TOKEN).unwrap();
    }
    std::fs::write(
        home.join("config.json"),
        json!({ "name": "build", "server": server, "port": 0, "listen": ["127.0.0.1"], "machineEvery": 1000,
                "worktreesDir": dir.path().join("worktrees") })
        .to_string(),
    )
    .unwrap();
    let h = home.display().to_string();
    let user = dir.path().display().to_string();
    let env = move |k: &str| match k {
        "OPENSECOND_RUNNER_HOME" => Some(h.clone()),
        "HOME" => Some(user.clone()),
        _ => None,
    };
    let mut config = Config::load(&env, "build").unwrap();
    if let Some(pairing) = pairing {
        let ask = opensecond_runner::pair::PairAsk {
            server: pairing.server,
            code: pairing.code,
            name: Some("laptop".to_owned()),
            place: Some("Laptop".to_owned()),
            advertise: None,
        };
        let paired = opensecond_runner::pair::pair(
            &config,
            &ask,
            &opensecond_runner::client::client().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(paired.url, None, "no address of its own: it dials out");
        config = Config::load(&env, "build").unwrap();
    }
    let engine = Arc::new(Scripted {
        limited: limit_first.then(|| dir.path().join("agent-a")),
        ..Scripted::default()
    });
    let acp = Arc::new(ScriptedAcp::default());
    let options = Options {
        engine: Some(engine.clone()),
        acp_engine: Some(acp.clone()),
        credential_files: true,
        no_probe: true,
        no_samples: false,
        tmp: Some(dir.path().join("tmp")),
        ..Options::default()
    };
    let runner = Box::pin(Runner::start(config, options)).await.unwrap();
    let base = format!("http://127.0.0.1:{}", runner.port());
    Hut {
        _dir: dir,
        work,
        base,
        http: opensecond_runner::client::client().unwrap(),
        heard,
        dialed,
        sockets,
        engine,
        acp,
        runner: Some(runner),
    }
}

impl Hut {
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut r = self
            .http
            .request(method.parse().unwrap(), format!("{}{path}", self.base))
            .bearer_auth(TOKEN);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap_or(Value::Null))
    }

    pub(crate) async fn until(&self, what: &str, done: impl Fn(&Hut) -> bool) {
        for _ in 0..200 {
            if done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never: {what}; heard {:#?}", self.heard.lock().unwrap());
    }

    pub(crate) async fn close(mut self) {
        if let Some(r) = self.runner.take() {
            r.close().await;
        }
    }
}

fn git_repo(at: &Path) {
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "first",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(&args)
                .current_dir(at)
                .status()
                .unwrap()
                .success()
        );
    }
}

// ── The tests ───────────────────────────────────────────────────────────────────────────────────

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one session's whole life, checked step by step"
)]
async fn a_turn_reports_and_reads_back_in_the_servers_shapes() {
    let h = hut(false).await;
    let (status, opened) = h
        .call("POST", "/sessions", Some(json!({ "cwd": h.work, "title": "Tidy", "prompt": "Run the tests", "meta": { "direct": true }, "by": "owner", "effort": "high" })))
        .await;
    assert_eq!(status, 200, "{opened}");
    let reply: OpenedSession = serde_json::from_value(
        json!({ "ok": true, "id": opened["id"], "turn": opened["turn"], "session": opened }),
    )
    .unwrap();
    let id = reply
        .session
        .as_ref()
        .expect("the opened session")
        .id
        .to_string();
    assert!(opensecond_runner::wire::is_session_id(&id));
    assert_eq!(opened["turn"], format!("{id}:1"));

    h.until("the turn ends", |h| {
        !events(&h.heard, "turn_finished").is_empty()
    })
    .await;
    for kind in [
        "session",
        "turn_queued",
        "turn_started",
        "activity",
        "turn_finished",
    ] {
        let e = events(&h.heard, kind);
        assert!(!e.is_empty(), "no {kind} event");
        assert_eq!(e[0]["machine"], "build");
        assert_eq!(e[0]["session"]["id"], id.as_str());
        assert!(e[0]["at"].as_str().unwrap().ends_with('Z'));
    }
    let finished = &events(&h.heard, "turn_finished")[0];
    assert_eq!(finished["turn"]["outcome"], "completed");
    assert_eq!(finished["turn"]["last"], "All green.\nSTATUS: done");
    assert_eq!(finished["session"]["meta"]["direct"], true);
    assert_eq!(events(&h.heard, "turn_queued")[0]["turn"]["by"], "owner");

    let (_, t) = h
        .call(
            "GET",
            &format!("/sessions/{id}/transcript?after=&limit="),
            None,
        )
        .await;
    let transcript: Transcript = serde_json::from_value(t.clone()).unwrap();
    let kinds: Vec<StepKind> = transcript.events.iter().map(|s| s.kind.clone()).collect();
    for k in [
        StepKind::User,
        StepKind::Thinking,
        StepKind::Tool,
        StepKind::Result,
        StepKind::Text,
        StepKind::End,
    ] {
        assert!(kinds.contains(&k), "no {k:?} step in {kinds:?}");
    }
    let tool = transcript
        .events
        .iter()
        .find(|s| s.kind == StepKind::Tool)
        .unwrap();
    assert_eq!(tool.summary.as_deref(), Some("cargo test"));
    assert_eq!(
        tool.call.as_ref().map(ToString::to_string).as_deref(),
        Some("call-1")
    );
    assert!(!transcript.earlier);
    assert_eq!(transcript.session.status, "completed");

    // The live stream: the head first, then every step after the one asked for.
    let r = h
        .http
        .get(format!("{}/sessions/{id}/live?after=1", h.base))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["content-type"], "text/event-stream");
    let mut body = r.bytes_stream();
    let mut text = String::new();
    while !text.contains("\"end\"") {
        text.push_str(&String::from_utf8_lossy(
            &tokio::time::timeout(Duration::from_secs(5), body.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
        ));
    }
    let live: Vec<SessionLive> = text
        .split("\n\n")
        .filter_map(|f| f.strip_prefix("data: "))
        .map(|d| serde_json::from_str(d).unwrap())
        .collect();
    assert!(matches!(live[0], SessionLive::Head { .. }));
    assert!(
        live.iter()
            .skip(1)
            .all(|e| matches!(e, SessionLive::Step { step } if step.seq > 1))
    );

    let (_, sent) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({ "prompt": "Again", "by": "assistant" })),
        )
        .await;
    let sent: SentToSession = serde_json::from_value(sent).unwrap();
    assert_eq!(sent.turn.map(|t| t.to_string()), Some(format!("{id}:2")));
    h.until("the second turn ends", |h| {
        events(&h.heard, "turn_finished").len() >= 2
    })
    .await;
    let second = h.engine.launches.lock().unwrap().len();
    assert_eq!(second, 1, "the second turn runs in the same agent process");
    let launched = h.engine.launches.lock().unwrap()[0].clone();
    assert!(
        launched
            .set_env
            .iter()
            .any(|(k, v)| k == opensecond_api::wire::mcp::SESSION_VAR && *v == id),
        "the agent gets its session's id, which the shared MCP list's session header names"
    );

    let (_, settings) = h
        .call(
            "POST",
            &format!("/sessions/{id}/settings"),
            Some(json!({ "effort": "max" })),
        )
        .await;
    assert_eq!(settings["id"], id.as_str());
    assert_eq!(settings["effort"], "max");

    git_repo(&h.work);
    let (_, folders) = h
        .call("GET", &format!("/folders?path={}", h.work.display()), None)
        .await;
    let folders: FolderList = serde_json::from_value(folders).unwrap();
    assert!(folders.git == Some(true), "{folders:?}");
    let (_, root) = h.call("GET", "/folders", None).await;
    let _root: FolderList = serde_json::from_value(root).unwrap();
    let (_, branches) = h
        .call("GET", &format!("/branches?cwd={}", h.work.display()), None)
        .await;
    let branches: BranchList = serde_json::from_value(branches).unwrap();
    assert_eq!(branches.current, "main");

    h.until("a machine sample", |h| {
        h.heard
            .lock()
            .unwrap()
            .iter()
            .any(|(p, _)| p == "/api/runner/machine")
    })
    .await;
    let sample = h
        .heard
        .lock()
        .unwrap()
        .iter()
        .find(|(p, _)| p == "/api/runner/machine")
        .map(|(_, v)| v.clone())
        .unwrap();
    assert_eq!(sample["machine"], "build");
    let _cpu: Cpu = serde_json::from_value(sample["cpu"].clone()).unwrap();
    if !sample["memory"].is_null() {
        let _memory: Memory = serde_json::from_value(sample["memory"].clone()).unwrap();
    }
    h.close().await;
}

#[tokio::test]
async fn at_a_limit_the_session_moves_to_the_next_account_and_carries_on() {
    let h = hut(true).await;
    let (status, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({ "cwd": h.work, "prompt": "LIMIT test", "title": "Limits" })),
        )
        .await;
    assert_eq!(status, 200, "{opened}");
    // The reply shows the session as it is once its first turn is on its way, and the stand-in
    // agent answers at once: the move may already have happened. The move below says it began on a.
    assert!(
        matches!(opened["account"].as_str(), Some("a" | "b")),
        "{opened}"
    );
    h.until("the turn ends", |h| {
        !events(&h.heard, "turn_finished").is_empty()
    })
    .await;
    let moved = &events(&h.heard, "account")[0];
    assert_eq!(
        (moved["from"].as_str(), moved["to"].as_str()),
        (Some("a"), Some("b"))
    );
    assert_eq!(moved["continuationFamily"], "claude");
    assert_eq!(moved["driver"], "claude");
    assert_eq!(moved["poolId"], "direct");
    assert!(
        matches!(
            moved["outcome"].as_str(),
            Some("relinked" | "started_afresh")
        ),
        "{moved}"
    );
    let finished = &events(&h.heard, "turn_finished")[0];
    assert_eq!(finished["turn"]["outcome"], "completed");
    assert_eq!(finished["turn"]["accounts"], json!(["a", "b"]));
    assert_eq!(finished["session"]["account"], "b");
    let (_, accounts) = h.call("GET", "/accounts", None).await;
    let a = accounts["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "a")
        .unwrap()
        .clone();
    assert!(
        a["limitedUntil"].is_string() && a["limitedWhy"].as_str().unwrap().contains("limit"),
        "{a}"
    );
    h.close().await;
}

#[tokio::test]
async fn an_interrupt_ends_the_running_turn_and_the_next_one_runs() {
    let h = hut(false).await;
    let (_, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({ "cwd": h.work, "prompt": "SLOW work" })),
        )
        .await;
    let id = opened["id"].as_str().unwrap().to_owned();
    h.until("the turn starts", |h| {
        !events(&h.heard, "turn_started").is_empty()
    })
    .await;
    let (_, queued) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({ "prompt": "after it" })),
        )
        .await;
    assert_eq!(queued["queued"], true);
    let (_, stopped) = h
        .call("POST", &format!("/sessions/{id}/interrupt"), None)
        .await;
    assert_eq!(stopped["running"], true);
    h.until("both turns end", |h| {
        events(&h.heard, "turn_finished").len() >= 2
    })
    .await;
    let outcomes: Vec<Value> = events(&h.heard, "turn_finished")
        .iter()
        .map(|e| e["turn"]["outcome"].clone())
        .collect();
    assert_eq!(outcomes, [json!("interrupted"), json!("completed")]);
    h.close().await;
}

#[tokio::test]
async fn only_the_token_gets_in_and_refusals_are_words() {
    let h = hut(false).await;
    let r = h
        .http
        .get(format!("{}/health", h.base))
        .send()
        .await
        .unwrap();
    let health: Value = r.json().await.unwrap();
    assert_eq!(
        (health["ok"].as_bool(), health["machine"].as_str()),
        (Some(true), Some("build"))
    );
    let r = h
        .http
        .get(format!("{}/accounts", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
    let r = h
        .http
        .get(format!("{}/accounts", h.base))
        .bearer_auth("wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
    let (status, refused) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({ "cwd": "/no/such/folder", "prompt": "x" })),
        )
        .await;
    assert_eq!(status, 400);
    assert!(
        refused["error"].as_str().unwrap().starts_with("no folder"),
        "{refused}"
    );
    let (status, _) = h.call("GET", "/sessions/r-00000000/transcript", None).await;
    assert_eq!(status, 404);
    let (status, refused) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({ "cwd": h.work, "prompt": "x", "effort": "loud" })),
        )
        .await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("no effort loud"))
    );
    h.close().await;
}

#[tokio::test]
async fn removing_an_account_takes_it_off_the_list_and_keeps_its_folder() {
    let h = hut(false).await;
    let r = h
        .http
        .delete(format!("{}/providers/a", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401, "the token is needed");
    let (legacy_status, _) = h.call("DELETE", "/accounts/a", None).await;
    assert_eq!(legacy_status, 404, "legacy DELETE /accounts/{{id}} removed");
    let (status, removed) = h.call("DELETE", "/providers/a", None).await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(
        (removed["ok"].as_bool(), removed["removed"].as_str()),
        (Some(true), Some("a"))
    );
    let (_, listed) = h.call("GET", "/accounts", None).await;
    let ids: Vec<&str> = listed["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["id"].as_str())
        .collect();
    assert_eq!(ids, ["b"]);
    assert!(
        h.work
            .parent()
            .unwrap()
            .join("agent-a/.credentials.json")
            .exists(),
        "its folder and login stay"
    );
    let (status, again) = h.call("DELETE", "/providers/a", None).await;
    assert_eq!(status, 404, "{again}");
    h.close().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one instance through its whole life: added, refused, changed, removed"
)]
async fn a_provider_is_added_configured_and_removed_with_its_secrets() {
    let h = hut(false).await;
    let secrets = h.runner.as_ref().unwrap().config.secrets_dir();
    let (status, made) = h
        .call(
            "POST",
            "/providers",
            Some(json!({
                "id": "dsh", "driver": "acp", "label": "Dev shell", "accent": "#7C3AED",
                "config": { "command": "dsh", "args": ["acp", "--fast"], "models": ["qwen-coder"] },
                "env": [
                    { "name": "DSH_KEY", "value": "dsh-0123456789abcdef", "sensitive": true },
                    { "name": "LOG", "value": "info", "sensitive": false }
                ],
                "modes": ["supervised", "auto-edits"]
            })),
        )
        .await;
    assert_eq!(status, 201, "{made}");
    assert_eq!(
        made["config"],
        json!({ "command": "dsh", "args": ["acp", "--fast"], "models": ["qwen-coder"] })
    );
    assert_eq!(
        made["env"],
        json!([
            { "name": "DSH_KEY", "sensitive": true, "secret": { "set": true, "hint": "dsh-••••" } },
            { "name": "LOG", "sensitive": false, "value": "info" }
        ])
    );
    assert_eq!(made["modes"], json!(["supervised", "auto-edits"]));
    assert_eq!(
        (&made["device"], &made["accent"]),
        (&json!("build"), &json!("#7c3aed"))
    );
    let (_, listed) = h.call("GET", "/providers", None).await;
    for text in [made.to_string(), listed.to_string()] {
        assert!(
            !text.contains("0123456789abcdef"),
            "no secret on the wire: {text}"
        );
    }
    let file = std::fs::read_to_string(&h.runner.as_ref().unwrap().config.providers_file).unwrap();
    assert!(
        !file.contains("0123456789abcdef"),
        "no secret in the file: {file}"
    );
    let stored = secrets.join("provider.dsh.env.DSH_KEY");
    assert_eq!(
        std::fs::read_to_string(&stored).unwrap(),
        "dsh-0123456789abcdef"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let bits = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(bits(&stored), 0o600);
        assert_eq!(bits(&secrets), 0o700);
    }

    // What breaks a rule is refused, and nothing is written.
    for (body, says) in [
        (
            json!({ "id": "x", "driver": "acp", "label": "X", "config": { "command": "x" },
                    "env": [{ "name": "LD_PRELOAD", "value": "/tmp/x.so" }] }),
            "LD_PRELOAD",
        ),
        (
            json!({ "id": "x", "driver": "acp", "label": "X" }),
            "required",
        ),
        (
            json!({ "id": "x", "driver": "acp", "label": "X", "config": { "command": "x", "apiKey": "k" } }),
            "apiKey",
        ),
        (
            json!({ "id": "dsh", "driver": "acp", "label": "X", "config": { "command": "x" } }),
            "already",
        ),
        (
            json!({ "id": "-x", "driver": "acp", "label": "X" }),
            "instance id",
        ),
        (
            json!({ "id": "x", "driver": "acp", "label": "X", "config": { "command": "x" }, "modes": ["root"] }),
            "access mode",
        ),
    ] {
        let (status, refused) = h.call("POST", "/providers", Some(body.clone())).await;
        assert_eq!(status, 400, "{body}: {refused}");
        assert!(
            refused["error"].as_str().unwrap().contains(says),
            "{body}: {refused}"
        );
    }
    assert!(!secrets.join("provider.x.env.LD_PRELOAD").exists());

    // An API key is write-only: set, with a hint, never its value.
    let (status, api) = h
        .call(
            "POST",
            "/providers",
            Some(json!({ "id": "team", "driver": "http", "label": "Team API",
                         "config": { "endpoint": "api", "apiKey": "sk-ant-0123456789abcdef" } })),
        )
        .await;
    assert_eq!(status, 201, "{api}");
    assert_eq!(
        api["secrets"],
        json!({ "apiKey": { "set": true, "hint": "sk-a••••" } })
    );
    assert!(!api.to_string().contains("0123456789"), "{api}");

    // A sensitive variable sent without a value keeps the one stored; a P1/P4 policy change writes too.
    let (status, kept) = h
        .call(
            "PUT",
            "/providers/dsh",
            Some(json!({
                "env": [{ "name": "DSH_KEY", "sensitive": true }],
                "label": "Shell",
                "order": 3,
                "groups": ["ops"],
                "groupsOnly": true,
                "optIn": true
            })),
        )
        .await;
    assert_eq!(status, 200, "{kept}");
    assert_eq!(kept["env"].as_array().unwrap().len(), 1);
    assert_eq!(kept["env"][0]["secret"]["set"], true);
    assert_eq!(kept["label"], "Shell");
    assert_eq!(kept["order"], 3);
    assert_eq!(kept["groups"], json!(["ops"]));
    assert_eq!(kept["groupsOnly"], true);
    assert_eq!(kept["optIn"], true);
    assert_eq!(kept["continuationFamily"], "acp:dsh");
    let (status, off) = h
        .call("PUT", "/providers/dsh", Some(json!({ "enabled": false })))
        .await;
    assert_eq!((status, &off["enabled"]), (200, &json!(false)), "{off}");
    let (status, refused) = h
        .call(
            "PUT",
            "/providers/dsh",
            Some(json!({ "env": [{ "name": "PATH", "value": "/tmp" }] })),
        )
        .await;
    assert_eq!(status, 400, "{refused}");
    let (status, _) = h
        .call(
            "PUT",
            "/providers/nobody",
            Some(json!({ "modes": ["auto"] })),
        )
        .await;
    assert_eq!(status, 404);

    // Removing it removes its secrets.
    let (status, gone) = h.call("DELETE", "/providers/dsh", None).await;
    assert_eq!(status, 200, "{gone}");
    assert_eq!(gone["removed"], "dsh");
    assert!(!stored.exists());
    let (status, _) = h.call("DELETE", "/providers/dsh", None).await;
    assert_eq!(status, 404);
    let (status, _) = h.call("DELETE", "/providers/team", None).await;
    assert_eq!(status, 200);
    assert!(!secrets.join("provider.team.apiKey").exists());
    h.close().await;
}

#[tokio::test]
async fn the_providers_list_in_failover_order_and_take_the_owners_change() {
    let h = hut(false).await;
    let (status, listed) = h.call("GET", "/providers", None).await;
    assert_eq!(status, 200, "{listed}");
    let ids: Vec<&str> = listed["instances"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["id"].as_str())
        .collect();
    assert_eq!(ids, ["a", "b"]);
    let a = &listed["instances"][0];
    assert_eq!(
        (
            &a["driver"],
            &a["device"],
            &a["label"],
            &a["initials"],
            &a["source"]
        ),
        (
            &json!("claude"),
            &json!("build"),
            &json!("Account a"),
            &json!("AA"),
            &json!("runner")
        )
    );
    assert_eq!(a["health"]["auth"], "unknown", "no usage look yet");
    assert!(a.get("configDir").is_none(), "no folder on the wire");

    let (status, changed) = h
        .call(
            "PUT",
            "/providers/b",
            Some(json!({ "enabled": false, "accent": "#C2410C", "label": "Spare" })),
        )
        .await;
    assert_eq!(status, 200, "{changed}");
    assert_eq!(
        (
            &changed["id"],
            &changed["enabled"],
            &changed["accent"],
            &changed["initials"]
        ),
        (&json!("b"), &json!(false), &json!("#c2410c"), &json!("SP"))
    );
    let (_, accounts) = h.call("GET", "/accounts", None).await;
    let b = accounts["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "b")
        .unwrap();
    assert_eq!(
        (&b["enabled"], &b["name"]),
        (&json!(false), &json!("Spare"))
    );
    assert_eq!(accounts["engines"][0]["kind"], "claude");
    assert!(accounts["engines"][1].get("extra").is_none());

    let (status, refused) = h
        .call("PUT", "/providers/b", Some(json!({ "accent": "red" })))
        .await;
    assert_eq!(status, 400, "{refused}");
    assert!(refused["error"].as_str().unwrap().contains("#rrggbb"));
    let (status, _) = h
        .call("PUT", "/providers/nobody", Some(json!({ "enabled": true })))
        .await;
    assert_eq!(status, 404);
    let (status, _) = h
        .call("PUT", "/providers/b", Some(json!({ "enabled": "yes" })))
        .await;
    assert_eq!(status, 400);

    // A turned-off ACP instance refuses its models instead of moving them to Claude Code.
    let file = h.runner.as_ref().unwrap().config.providers_file.clone();
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    doc["instances"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "acp", "driver": "acp", "label": "agy", "enabled": false }));
    std::fs::write(&file, doc.to_string()).unwrap();
    let (status, refused) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({ "cwd": h.work, "prompt": "Hi", "model": "gemini-4-neon" })),
        )
        .await;
    assert_eq!(status, 409, "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("turned off"),
        "{refused}"
    );
    h.close().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one ACP session's whole life, checked step by step"
)]
async fn a_gemini_session_runs_on_the_acp_agent_without_an_account() {
    let h = hut(false).await;
    let (status, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(
                json!({ "cwd": h.work, "title": "Tidy", "prompt": "Run the tests",
            "model": "gemini-4-neon", "effort": "high" }),
            ),
        )
        .await;
    assert_eq!(status, 200, "{opened}");
    assert_eq!(opened["account"], Value::Null, "no Claude account is taken");
    assert_eq!(opened["engine"], "acp");
    let id = opened["id"].as_str().unwrap().to_owned();
    h.until("the turn ends", |h| {
        !events(&h.heard, "turn_finished").is_empty()
    })
    .await;
    let finished = &events(&h.heard, "turn_finished")[0];
    assert_eq!(finished["turn"]["outcome"], "completed", "{finished}");
    assert_eq!(finished["turn"]["last"], "All green.\nSTATUS: done");
    assert!(
        h.engine.launches.lock().unwrap().is_empty(),
        "Claude Code never started"
    );
    let calls: Vec<(String, Value)> = h.acp.calls.lock().unwrap().clone();
    let methods: Vec<&str> = calls.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "session/new",
            "session/set_model",
            "session/prompt"
        ]
    );
    assert_eq!(
        calls[2].1["modelId"], "gemini-4-neon-high",
        "the model at the session's effort"
    );
    assert!(calls[1].1["_meta"]["antigravity"]["systemPrompt"]["append"].is_string());

    let (_, t) = h
        .call(
            "GET",
            &format!("/sessions/{id}/transcript?after=&limit="),
            None,
        )
        .await;
    let transcript: Transcript = serde_json::from_value(t.clone()).unwrap();
    let kinds: Vec<StepKind> = transcript.events.iter().map(|s| s.kind.clone()).collect();
    for k in [
        StepKind::User,
        StepKind::Thinking,
        StepKind::Tool,
        StepKind::Result,
        StepKind::Text,
        StepKind::End,
    ] {
        assert!(kinds.contains(&k), "no {k:?} step in {kinds:?}");
    }
    let tool = transcript
        .events
        .iter()
        .find(|s| s.kind == StepKind::Tool)
        .unwrap();
    assert_eq!(tool.summary.as_deref(), Some("cargo test"));

    // Effort changes apply in-place via session/set_model without respawning the ACP process.
    let (_, settings) = h
        .call(
            "POST",
            &format!("/sessions/{id}/settings"),
            Some(json!({ "effort": "medium" })),
        )
        .await;
    assert_eq!(settings["effort"], "medium");
    assert_eq!(h.acp.launches.lock().unwrap().len(), 1);
    assert!(
        h.acp
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(m, p)| m == "session/set_model" && p["modelId"] == "gemini-4-neon-medium")
    );
    let (_, refused) = h
        .call(
            "POST",
            &format!("/sessions/{id}/settings"),
            Some(json!({ "account": "a" })),
        )
        .await;
    assert!(
        refused["error"]
            .as_str()
            .unwrap_or_default()
            .contains("own sign-in"),
        "{refused}"
    );
    // Stop closes the idle process so the next turn exercises session/resume.
    let (status, _) = h.call("POST", &format!("/sessions/{id}/stop"), None).await;
    assert_eq!(status, 200);
    h.call(
        "POST",
        &format!("/sessions/{id}/send"),
        Some(json!({ "prompt": "SLOW then stop" })),
    )
    .await;
    h.until("the second process resumes", |h| {
        h.acp
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(m, _)| m == "session/resume")
    })
    .await;
    let launches = h.acp.launches.lock().unwrap().clone();
    assert_eq!(launches.len(), 2);
    assert!(matches!(&launches[1].session, SessionStart::Resume(k) if k == "acp-1"));
    h.until("the slow prompt runs", |h| {
        h.acp
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == "session/prompt")
            .count()
            >= 2
    })
    .await;
    let (status, _) = h
        .call("POST", &format!("/sessions/{id}/interrupt"), None)
        .await;
    assert_eq!(status, 200);
    h.until("the stopped turn ends", |h| {
        events(&h.heard, "turn_finished").len() >= 2
    })
    .await;
    let stopped = &events(&h.heard, "turn_finished")[1];
    assert_eq!(stopped["turn"]["outcome"], "interrupted", "{stopped}");
    assert!(
        h.acp
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(m, _)| m == "session/cancel")
    );
    let (_, info) = h.call("GET", "/info", None).await;
    assert_eq!(info["engines"][1]["kind"], "acp");
    assert_eq!(info["engines"][1]["available"], true);
    assert_eq!(info["engines"][1]["models"][0], "gemini-4-neon-high");
    h.close().await;
}

fn assert_room_transcript(tr: &Value) {
    let tr_str = tr.to_string();
    assert!(!tr_str.contains("PRIVATE_VALUE_DO_NOT_LEAK"), "{tr_str}");
    let steps = tr["events"].as_array().unwrap();
    let sec_step = steps
        .iter()
        .find(|s| s["kind"] == "tool" && s["name"] == "Read")
        .unwrap();
    assert!(sec_step.get("input").is_none());
    let edit_step = steps
        .iter()
        .find(|s| s["kind"] == "tool" && s["name"] == "Edit")
        .unwrap();
    let diff = edit_step["diff"].as_str().unwrap();
    assert!(
        diff.len() > 4000 && diff.len() <= 16 * 1024 + 16,
        "len={}",
        diff.len()
    );
}

#[tokio::test]
async fn room_session_isolates_token_hides_from_list_scrubs_secrets_and_respawns_on_rotation() {
    let h = hut(false).await;
    let tok_one = format!("{}{}", "hut_tok_", "alpha1111");
    let tok_two = format!("{}{}", "hut_tok_", "beta2222");
    let mcp = json!({
        "opensecond": {
            "type": "http",
            "url": "http://127.0.0.1:18990/mcp/hut",
            "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
        }
    });
    let (status, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({
                "kind": "room",
                "room": 7,
                "cwd": h.work,
                "text": "SECRET turn one",
                "by": "owner",
                "system": "Stay strictly inside /work.",
                "mcp": mcp,
                "token": tok_one,
                "permission": "ask",
            })),
        )
        .await;
    assert_eq!(status, 200, "{opened}");
    let id = opened["id"].as_str().unwrap().to_owned();
    assert_eq!(opened["kind"], "room");

    h.until("room turn 1 finishes", |h| {
        events(&h.heard, "turn_finished").len() == 1
    })
    .await;

    let l1 = h.engine.launches.lock().unwrap()[0].clone();
    assert!(
        l1.set_env
            .contains(&("OPENSECOND_MCP_TOKEN".to_owned(), tok_one.clone()))
    );
    assert_eq!(
        l1.append_system_prompt.as_deref(),
        Some("Stay strictly inside /work.")
    );
    assert_eq!(
        opensecond_runner::wire::SERVER_NAME,
        opensecond_api::mcp::SERVER_NAME
    );
    assert!(
        l1.set_env
            .contains(&(opensecond_runner::wire::SESSION_VAR.to_owned(), id.clone()))
    );
    assert_eq!(l1.mcp_servers, Some(mcp));
    assert_eq!(l1.permission_mode.as_deref(), Some("ask"));
    assert!(l1.ask_runner);

    let (_, sessions_list) = h.call("GET", "/sessions", None).await;
    assert_eq!(sessions_list["sessions"].as_array().unwrap().len(), 0);
    let (_, head) = h.call("GET", &format!("/sessions/{id}"), None).await;
    assert!(!head.to_string().contains(&tok_one));
    assert!(
        events(&h.heard, "session")
            .iter()
            .all(|e| e["session"]["kind"] == "room" && !e.to_string().contains(&tok_one))
    );

    let (_, tr) = h
        .call("GET", &format!("/sessions/{id}/transcript"), None)
        .await;
    assert_room_transcript(&tr);

    let (status2, sent2) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({
                "text": "Normal turn two",
                "by": "wake",
                "token": tok_two,
                "permission": "dontAsk",
            })),
        )
        .await;
    assert_eq!(status2, 200, "{sent2}");
    h.until("room turn 2 finishes", |h| {
        events(&h.heard, "turn_finished").len() == 2
    })
    .await;

    let launches = h.engine.launches.lock().unwrap().clone();
    assert_eq!(launches.len(), 2);
    assert!(matches!(&launches[1].session, SessionStart::Resume(_)));
    assert!(
        launches[1]
            .set_env
            .contains(&("OPENSECOND_MCP_TOKEN".to_owned(), tok_two))
    );
    assert_eq!(launches[1].permission_mode.as_deref(), Some("dontAsk"));
    assert!(!launches[1].ask_runner);
    h.close().await;
}

#[tokio::test]
async fn room_session_normalizes_legacy_flat_mcp_for_claude_and_acp() {
    let h = hut(false).await;
    let tok = format!("{}{}", "hut_tok_", "legacy999");
    let flat_mcp = json!({
        "url": "http://127.0.0.1:18990/mcp/hut",
        "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
    });
    let (status, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({
                "kind": "room",
                "room": 8,
                "cwd": h.work,
                "text": "Ping tools",
                "by": "owner",
                "mcp": flat_mcp,
                "token": tok,
                "permission": "ask",
            })),
        )
        .await;
    assert_eq!(status, 200, "{opened}");
    let id = opened["id"].as_str().unwrap().to_owned();
    h.until("legacy flat mcp room turn finishes", |h| {
        events(&h.heard, "turn_finished").len() == 1
    })
    .await;

    let l1 = h.engine.launches.lock().unwrap()[0].clone();
    assert_eq!(
        l1.mcp_servers,
        Some(json!({
            "opensecond": {
                "type": "http",
                "url": "http://127.0.0.1:18990/mcp/hut",
                "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
            }
        }))
    );
    assert!(
        l1.set_env
            .contains(&(opensecond_runner::wire::SESSION_VAR.to_owned(), id))
    );
    assert!(
        l1.set_env
            .contains(&("OPENSECOND_MCP_TOKEN".to_owned(), tok.clone()))
    );

    let claude_args = opensecond_runner::engine::claude::ClaudeCode::args(&l1);
    let idx = claude_args
        .iter()
        .position(|a| a == "--mcp-config")
        .unwrap();
    let cli_mcp: Value = serde_json::from_str(&claude_args[idx + 1]).unwrap();
    assert_eq!(cli_mcp["mcpServers"]["opensecond"]["type"], "http");
    assert_eq!(
        cli_mcp["mcpServers"]["opensecond"]["url"],
        "http://127.0.0.1:18990/mcp/hut"
    );

    let acp_list =
        opensecond_runner::engine::acp::mcp_servers(l1.mcp_servers.as_ref(), &l1.set_env);
    let entries = acp_list.as_array().unwrap();
    assert_eq!(entries.len(), 1, "{acp_list}");
    assert_eq!(entries[0]["name"], "opensecond");
    assert_eq!(entries[0]["type"], "http");
    assert_eq!(entries[0]["url"], "http://127.0.0.1:18990/mcp/hut");
    let headers = entries[0]["headers"].as_array().unwrap();
    assert!(
        headers.contains(&json!({ "name": "Authorization", "value": format!("Bearer {tok}") }))
    );

    h.close().await;
}

#[tokio::test]
async fn acp_resumed_session_recovers_from_not_found_404_with_fresh_session_handoff() {
    let h = hut(false).await;
    let (status, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({
                "cwd": h.work,
                "title": "Rebase PR #365",
                "prompt": "Wire bayt-fleet",
                "model": "gemini-4-neon",
                "effort": "high"
            })),
        )
        .await;
    assert_eq!(status, 200, "{opened}");
    let id = opened["id"].as_str().unwrap().to_owned();
    h.until("turn 1 ends", |h| {
        !events(&h.heard, "turn_finished").is_empty()
    })
    .await;
    assert_eq!(
        events(&h.heard, "turn_finished")[0]["turn"]["outcome"],
        "completed"
    );

    // Stop the idle process between turns so turn 2 exercises `SessionStart::Resume("acp-1")`.
    let (status, _) = h.call("POST", &format!("/sessions/{id}/stop"), None).await;
    assert_eq!(status, 200);

    let (status, sent) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({ "prompt": "NOT_FOUND_ONCE Rebase PR #365" })),
        )
        .await;
    assert_eq!(status, 200, "{sent}");

    h.until("turn 2 completes after fresh-session recovery", |h| {
        events(&h.heard, "turn_finished").len() >= 2
    })
    .await;

    let finished_turns = events(&h.heard, "turn_finished");
    assert_eq!(finished_turns.len(), 2, "{finished_turns:?}");
    let turn2 = &finished_turns[1];
    assert_eq!(turn2["turn"]["outcome"], "completed", "{turn2}");
    assert_eq!(turn2["turn"]["last"], "Recovered cleanly.\nSTATUS: done");
    assert_eq!(turn2["session"]["meta"]["acpSession"], "acp-2");

    let launches = h.acp.launches.lock().unwrap().clone();
    assert_eq!(launches.len(), 3, "open + resumed + fresh retry");
    assert!(matches!(&launches[1].session, SessionStart::Resume(k) if k == "acp-1"));
    assert!(matches!(&launches[2].session, SessionStart::Fresh));

    let calls = h.acp.calls.lock().unwrap().clone();
    let retry_prompt = calls
        .iter()
        .find(|(method, params)| method == "session/prompt" && params["sessionId"] == "acp-2")
        .map(|(_, params)| params["prompt"][0]["text"].as_str().unwrap().to_owned())
        .expect("fresh retry prompt on acp-2");
    assert!(
        retry_prompt.contains("NOT_FOUND (code 404)"),
        "{retry_prompt}"
    );
    assert!(
        retry_prompt.contains("Session: Rebase PR #365"),
        "{retry_prompt}"
    );
    assert!(retry_prompt.contains("Wire bayt-fleet"), "{retry_prompt}");
    assert!(retry_prompt.contains("All green."), "{retry_prompt}");
    assert!(retry_prompt.contains("Cargo.toml"), "{retry_prompt}");
    assert!(
        retry_prompt.contains("do not repeat already-applied edits"),
        "{retry_prompt}"
    );
    assert!(
        retry_prompt.ends_with("NOT_FOUND_ONCE Rebase PR #365"),
        "{retry_prompt}"
    );

    let (_, tr) = h
        .call("GET", &format!("/sessions/{id}/transcript"), None)
        .await;
    let transcript: Transcript = serde_json::from_value(tr).unwrap();
    assert!(
        transcript
            .events
            .iter()
            .filter(|s| s.kind == StepKind::Text)
            .all(|s| !s.text.as_deref().unwrap_or_default().contains('⚠')),
        "raw ⚠ leaked into transcript steps"
    );

    h.close().await;
}

#[tokio::test]
async fn acp_persistent_not_found_404_fails_cleanly_after_single_fresh_retry() {
    let h = hut(false).await;
    let (status, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({
                "cwd": h.work,
                "title": "Persistent 404",
                "prompt": "Warmup",
                "model": "gemini-4-neon"
            })),
        )
        .await;
    assert_eq!(status, 200, "{opened}");
    let id = opened["id"].as_str().unwrap().to_owned();
    h.until("turn 1 finishes", |h| {
        !events(&h.heard, "turn_finished").is_empty()
    })
    .await;

    let (status, sent) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({ "prompt": "NOT_FOUND_ALWAYS finish" })),
        )
        .await;
    assert_eq!(status, 200, "{sent}");

    h.until("turn 2 fails cleanly after single fresh retry", |h| {
        events(&h.heard, "turn_finished").len() >= 2
    })
    .await;

    let finished_turns = events(&h.heard, "turn_finished");
    assert_eq!(finished_turns.len(), 2, "{finished_turns:?}");
    let turn2 = &finished_turns[1];
    assert_eq!(turn2["turn"]["outcome"], "failed", "{turn2}");
    let last = turn2["turn"]["last"].as_str().unwrap_or_default();
    assert!(!last.contains('⚠'), "{last}");
    assert!(last.contains("NOT_FOUND, HTTP 404"), "{last}");
    assert!(
        turn2["session"]["meta"].get("acpSession").is_none()
            || turn2["session"]["meta"]["acpSession"].is_null(),
        "stale acpSession must be cleared: {}",
        turn2["session"]["meta"]
    );

    let launches = h.acp.launches.lock().unwrap().clone();
    assert_eq!(launches.len(), 2, "initial open + at most 1 fresh retry");
    assert!(matches!(&launches[1].session, SessionStart::Fresh));

    h.close().await;
}

#[tokio::test]
async fn acp_repeated_invalid_argument_400_recovers_in_fresh_session_with_handoff() {
    let h = hut(false).await;
    let (status, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({
                "cwd": h.work,
                "title": "Status check",
                "prompt": "Warmup",
                "model": "gemini-4-neon",
                "effort": "high"
            })),
        )
        .await;
    assert_eq!(status, 200, "{opened}");
    let id = opened["id"].as_str().unwrap().to_owned();
    h.until("turn 1 finishes", |h| {
        !events(&h.heard, "turn_finished").is_empty()
    })
    .await;
    assert_eq!(
        events(&h.heard, "turn_finished")[0]["session"]["meta"]["acpSession"],
        "acp-1"
    );

    // First INVALID_ARGUMENT (400) keeps acp-1 for one resume attempt.
    let (status, sent2) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({ "prompt": "INVALID_ARG_TWICE first" })),
        )
        .await;
    assert_eq!(status, 200, "{sent2}");
    h.until("turn 2 fails with 400", |h| {
        events(&h.heard, "turn_finished").len() >= 2
    })
    .await;
    let turn2 = &events(&h.heard, "turn_finished")[1];
    assert_eq!(turn2["turn"]["outcome"], "failed", "{turn2}");
    let last2 = turn2["turn"]["last"].as_str().unwrap_or_default();
    assert!(!last2.contains('⚠'), "{last2}");
    assert!(last2.contains("INVALID_ARGUMENT, HTTP 400"), "{last2}");
    assert_eq!(turn2["session"]["meta"]["acpSession"], "acp-1");

    // Second consecutive INVALID_ARGUMENT (400) on acp-1 resets to fresh acp-2 with handoff.
    let (status, sent3) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({ "prompt": "INVALID_ARG_TWICE second" })),
        )
        .await;
    assert_eq!(status, 200, "{sent3}");
    h.until("turn 3 recovers on fresh session", |h| {
        events(&h.heard, "turn_finished").len() >= 3
    })
    .await;

    let turn3 = &events(&h.heard, "turn_finished")[2];
    assert_eq!(turn3["turn"]["outcome"], "completed", "{turn3}");
    assert_eq!(turn3["turn"]["last"], "Recovered from 400.\nSTATUS: done");
    assert_eq!(turn3["session"]["meta"]["acpSession"], "acp-2");

    let launches = h.acp.launches.lock().unwrap().clone();
    assert_eq!(
        launches.len(),
        3,
        "open + resumed after 1st 400 + fresh retry after 2nd 400"
    );
    assert!(matches!(&launches[1].session, SessionStart::Resume(k) if k == "acp-1"));
    assert!(matches!(&launches[2].session, SessionStart::Fresh));

    let calls = h.acp.calls.lock().unwrap().clone();
    let retry_prompt = calls
        .iter()
        .find(|(method, params)| method == "session/prompt" && params["sessionId"] == "acp-2")
        .map(|(_, params)| params["prompt"][0]["text"].as_str().unwrap().to_owned())
        .expect("fresh retry prompt on acp-2");
    assert!(
        retry_prompt.contains("INVALID_ARGUMENT (code 400)"),
        "{retry_prompt}"
    );
    assert!(retry_prompt.contains("Warmup"), "{retry_prompt}");
    assert!(retry_prompt.contains("All green."), "{retry_prompt}");
    assert!(retry_prompt.contains("config.toml"), "{retry_prompt}");
    assert!(
        retry_prompt.ends_with("INVALID_ARG_TWICE second"),
        "{retry_prompt}"
    );

    h.close().await;
}

#[tokio::test]
async fn acp_persistent_invalid_argument_400_fails_cleanly_after_single_fresh_retry() {
    let h = hut(false).await;
    let (status, opened) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({
                "cwd": h.work,
                "title": "Persistent 400",
                "prompt": "Warmup",
                "model": "gemini-4-neon"
            })),
        )
        .await;
    assert_eq!(status, 200, "{opened}");
    let id = opened["id"].as_str().unwrap().to_owned();
    h.until("turn 1 finishes", |h| {
        !events(&h.heard, "turn_finished").is_empty()
    })
    .await;

    // First 400 keeps acp-1.
    let (status, sent2) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({ "prompt": "INVALID_ARG_ALWAYS one" })),
        )
        .await;
    assert_eq!(status, 200, "{sent2}");
    h.until("turn 2 fails with 400", |h| {
        events(&h.heard, "turn_finished").len() >= 2
    })
    .await;
    assert_eq!(
        events(&h.heard, "turn_finished")[1]["session"]["meta"]["acpSession"],
        "acp-1"
    );

    // Second 400 triggers 1 fresh retry, which also fails with 400 and clears acpSession.
    let (status, sent3) = h
        .call(
            "POST",
            &format!("/sessions/{id}/send"),
            Some(json!({ "prompt": "INVALID_ARG_ALWAYS two" })),
        )
        .await;
    assert_eq!(status, 200, "{sent3}");
    h.until("turn 3 fails cleanly after single fresh retry", |h| {
        events(&h.heard, "turn_finished").len() >= 3
    })
    .await;

    let turn3 = &events(&h.heard, "turn_finished")[2];
    assert_eq!(turn3["turn"]["outcome"], "failed", "{turn3}");
    let last = turn3["turn"]["last"].as_str().unwrap_or_default();
    assert!(!last.contains('⚠'), "{last}");
    assert!(last.contains("INVALID_ARGUMENT, HTTP 400"), "{last}");
    assert!(
        turn3["session"]["meta"].get("acpSession").is_none()
            || turn3["session"]["meta"]["acpSession"].is_null(),
        "stale acpSession must be cleared: {}",
        turn3["session"]["meta"]
    );

    let launches = h.acp.launches.lock().unwrap().clone();
    assert_eq!(launches.len(), 3, "open + resumed + at most 1 fresh retry");
    assert!(matches!(&launches[1].session, SessionStart::Resume(k) if k == "acp-1"));
    assert!(matches!(&launches[2].session, SessionStart::Fresh));

    h.close().await;
}

#[expect(
    clippy::too_many_lines,
    reason = "end-to-end contract test covering ACP in-place updates and Claude restart in one harness"
)]
#[tokio::test]
async fn acp_room_reconfigure_in_place_while_claude_restarts() {
    let h = hut(false).await;
    let acp_tok = format!("{}{}", "room_tok_", "acp1111");
    let claude_tok = format!("{}{}", "room_tok_", "claude1111");
    let mcp = json!({
        "opensecond": {
            "type": "http",
            "url": "http://127.0.0.1:18990/mcp/room",
            "headers": { "Authorization": "Bearer ${OPENSECOND_MCP_TOKEN}" }
        }
    });

    // ACP room: model/effort switch and permission toggles keep the live process open.
    let (status, opened_acp) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({
                "kind": "room",
                "room": 41,
                "cwd": h.work,
                "model": "gemini-4-neon",
                "effort": "high",
                "text": "Room turn 1",
                "by": "owner",
                "mcp": mcp,
                "token": acp_tok,
                "permission": "ask",
            })),
        )
        .await;
    assert_eq!(status, 200, "{opened_acp}");
    let acp_id = opened_acp["id"].as_str().unwrap().to_owned();
    h.until("acp room turn 1 finishes", |h| {
        events(&h.heard, "turn_finished").len() == 1
    })
    .await;

    let (status, _) = h
        .call(
            "POST",
            &format!("/sessions/{acp_id}/settings"),
            Some(json!({ "effort": "medium" })),
        )
        .await;
    assert_eq!(status, 200);
    for (perm, label, expected_turns) in [
        (Some("dontAsk"), "dontAsk", 2),
        (None, "bypass", 3),
        (Some("ask"), "ask", 4),
    ] {
        let mut body = json!({
            "text": format!("Room turn {label}"),
            "by": "wake",
            "token": acp_tok,
        });
        if let Some(mode) = perm {
            body["permission"] = json!(mode);
        }
        let (status, sent) = h
            .call("POST", &format!("/sessions/{acp_id}/send"), Some(body))
            .await;
        assert_eq!(status, 200, "{sent}");
        h.until(&format!("acp room turn {label} finishes"), |h| {
            events(&h.heard, "turn_finished").len() == expected_turns
        })
        .await;
    }
    assert_eq!(h.acp.launches.lock().unwrap().len(), 1);
    assert!(
        h.acp
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(m, p)| m == "session/set_model" && p["modelId"] == "gemini-4-neon-medium")
    );

    // Claude room: permission toggle with the same token still restarts Claude.
    let (status, opened_claude) = h
        .call(
            "POST",
            "/sessions",
            Some(json!({
                "kind": "room",
                "room": 42,
                "cwd": h.work,
                "text": "Claude room turn 1",
                "by": "owner",
                "mcp": mcp,
                "token": claude_tok,
                "permission": "ask",
            })),
        )
        .await;
    assert_eq!(status, 200, "{opened_claude}");
    let claude_id = opened_claude["id"].as_str().unwrap().to_owned();
    h.until("claude room turn 1 finishes", |h| {
        events(&h.heard, "turn_finished").len() == 5
    })
    .await;
    assert_eq!(h.engine.launches.lock().unwrap().len(), 1);

    let (status, sent) = h
        .call(
            "POST",
            &format!("/sessions/{claude_id}/send"),
            Some(json!({
                "text": "Claude room turn 2",
                "by": "wake",
                "token": claude_tok,
                "permission": "dontAsk",
            })),
        )
        .await;
    assert_eq!(status, 200, "{sent}");
    h.until("claude room turn 2 finishes", |h| {
        events(&h.heard, "turn_finished").len() == 6
    })
    .await;
    let claude_launches = h.engine.launches.lock().unwrap().clone();
    assert_eq!(claude_launches.len(), 2);
    assert!(matches!(
        &claude_launches[1].session,
        SessionStart::Resume(_)
    ));
    assert_eq!(
        claude_launches[1].permission_mode.as_deref(),
        Some("dontAsk")
    );
    assert!(!claude_launches[1].ask_runner);
    h.close().await;
}
