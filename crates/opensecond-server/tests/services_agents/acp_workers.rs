//! Workers on the ACP agent, with a driven agent in place of the real one (the test speaks
//! for it): a task on a Gemini model runs on it with the worker endpoint (flat schemas, its
//! task's token) and no Claude account; its permission requests go through the server's rules
//! for workers (an outward command refused, another held for the owner's OK, a plain one let
//! through); its session is kept and resumed with the owner's answer; a stopped run is
//! cancelled; and a task on no Gemini model, an ultra run, or a server with no ACP agent stays
//! as it was.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use opensecond_api::mcp::RpcResponse;
use opensecond_core::compute::{ComputeTarget, CostClass, DriverKind};
use opensecond_core::task::{TaskChange, TaskId, Who};
use opensecond_db::Database;
use opensecond_server::app::{Dependencies, WorkerSetup};
use opensecond_server::config::AuthMode;
use opensecond_server::services::acp::worker::{AcpWorkerConfig, AcpWorkers, SKIP_PERMISSIONS};
use opensecond_server::services::claude::{CliPipes, CliSpawner, Launch, SpawnError};
use opensecond_server::services::workers::WorkerRuntime;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::common::{Call, TestApp};
use crate::fake_cli::FakeCli;
use crate::worker_common::{
    answering_cli, assistant_task, until_ended, worker_config, worker_tool,
};

const NEON: &str = "gemini-pro-orchestrator-neon";
const WORKER: &str = opensecond_api::paths::MCP_WORKER;

/// One start of the driven agent: what it was started with, and its two ends.
struct Wire {
    launch: Launch,
    heard: mpsc::UnboundedReceiver<String>,
    say: mpsc::UnboundedSender<String>,
    stop: CancellationToken,
}

impl Wire {
    /// The next line the server wrote.
    async fn next(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(5), self.heard.recv())
            .await
            .expect("the server wrote nothing")
            .expect("the server closed the agent");
        serde_json::from_str(&line).unwrap()
    }

    /// The server's next request, which has to be `method`.
    async fn expect(&mut self, method: &str) -> Value {
        let line = self.next().await;
        assert_eq!(line["method"], method, "{line}");
        line
    }

    fn send(&self, line: &Value) {
        self.say.send(line.to_string()).unwrap();
    }

    fn reply(&self, request: &Value, result: &Value) {
        self.send(&json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }));
    }

    fn update(&self, update: &Value) {
        self.send(&json!({ "jsonrpc": "2.0", "method": "session/update",
            "params": { "sessionId": "g-1", "update": update } }));
    }

    /// Answers the session's start: initialize, then `opened` (session/new or
    /// session/resume), then the model. The open request's params and the prompt.
    async fn start(&mut self, opened: &str, model: &str) -> (Value, Value) {
        let init = self.expect("initialize").await;
        self.reply(&init, &json!({ "protocolVersion": 1 }));
        let open = self.expect(opened).await;
        self.reply(&open, &json!({ "sessionId": "g-1" }));
        let chosen = self.expect("session/set_model").await;
        assert_eq!(chosen["params"]["modelId"], model);
        self.reply(&chosen, &json!({}));
        let prompt = self.expect("session/prompt").await;
        (open["params"].clone(), prompt)
    }

    /// Asks permission to run `command`: the option the server chose.
    async fn ask_to_run(&mut self, id: u64, command: &str) -> String {
        let call = json!({
            "sessionUpdate": "tool_call", "toolCallId": format!("call_{id}"),
            "name": "run_command", "kind": "execute", "title": command, "status": "pending",
            "rawInput": { "CommandLine": command, "toolSummary": "a step" },
        });
        self.update(&call);
        self.send(
            &json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission",
            "params": { "sessionId": "g-1", "toolCall": call, "options": [
                { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
                { "optionId": "deny", "name": "Deny", "kind": "reject_once" },
            ] } }),
        );
        let answer = self.next().await;
        assert_eq!(answer["id"], id, "{answer}");
        answer["result"]["outcome"]["optionId"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

/// An ACP agent each start of which the test is handed.
#[derive(Debug)]
struct Driven {
    wires: Mutex<mpsc::UnboundedSender<Wire>>,
}

impl Driven {
    fn new() -> (Arc<Self>, mpsc::UnboundedReceiver<Wire>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (
            Arc::new(Self {
                wires: Mutex::new(tx),
            }),
            rx,
        )
    }
}

impl CliSpawner for Driven {
    fn spawn(&self, launch: &Launch) -> Result<CliPipes, SpawnError> {
        let (input, heard) = mpsc::unbounded_channel();
        let (say, output) = mpsc::unbounded_channel();
        let (stop, exited, killed) = (
            CancellationToken::new(),
            CancellationToken::new(),
            CancellationToken::new(),
        );
        let (stopped, gone, signalled) = (stop.clone(), exited.clone(), killed.clone());
        tokio::spawn(async move {
            stopped.cancelled().await;
            signalled.cancel();
            gone.cancel();
        });
        self.wires
            .lock()
            .unwrap()
            .send(Wire {
                launch: launch.clone(),
                heard,
                say,
                stop: stop.clone(),
            })
            .unwrap();
        Ok(CliPipes {
            input,
            output,
            exited,
            killed,
            stop,
        })
    }
}

fn acp_config() -> AcpWorkerConfig {
    AcpWorkerConfig {
        command: "agy".into(),
        args: vec!["acp".to_owned(), SKIP_PERMISSIONS.to_owned()],
        models: vec![NEON.to_owned()],
        worker_model: None,
        mcp_url: format!("http://127.0.0.1:18990{WORKER}"),
        workdir: Some("/work".into()),
        permission_mode: Some("bypassPermissions".to_owned()),
    }
}

/// An app whose workers run on `cli`, and on `acp` for a Gemini model when there is one.
async fn app_on(cli: &Arc<FakeCli>, acp: Option<&Arc<Driven>>) -> TestApp {
    let spawner = Arc::clone(cli);
    let acp = acp.map(|driven| AcpWorkers {
        spawner: Arc::clone(driven) as _,
        config: acp_config(),
    });
    TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        worker_setup: WorkerSetup {
            runtime: Some(WorkerRuntime {
                spawner,
                config: worker_config(),
            }),
            acp,
            ..WorkerSetup::default()
        },
        ..deps
    })
    .await
}

/// An assistant's task on `model`.
async fn task_on(app: &TestApp, title: &str, model: Option<&str>, ultra: bool) -> TaskId {
    let task = assistant_task(app, title, ultra).await;
    if let Some(model) = model {
        let change = TaskChange {
            model: Some(Some(model.to_owned())),
            ..TaskChange::default()
        };
        app.state
            .tasks()
            .update(task, change, Who::Assistant, None)
            .await
            .unwrap();
    }
    task
}

async fn next_wire(wires: &mut mpsc::UnboundedReceiver<Wire>) -> Wire {
    tokio::time::timeout(Duration::from_secs(5), wires.recv())
        .await
        .expect("the ACP agent wasn't started")
        .unwrap()
}

/// The session the task's worker keeps.
async fn kept(app: &TestApp, task: TaskId) -> Option<String> {
    let db = Database::connect(&app.url).await.unwrap();
    db.tasks().get(task).await.unwrap().unwrap().session
}

async fn history(app: &TestApp, task: TaskId) -> Vec<String> {
    app.state
        .tasks()
        .history_of(task)
        .await
        .unwrap()
        .into_iter()
        .map(|h| h.text)
        .collect()
}

#[tokio::test]
async fn a_task_on_a_gemini_model_runs_on_the_acp_agent_with_the_worker_tools() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;
    let task = task_on(&app, "the parser review", Some(NEON), false).await;
    app.state.tasks().start_worker(task).await.unwrap();
    let mut wire = next_wire(&mut wires).await;

    // Its own permission prompts stay on; the task's folder is in its workspace.
    assert!(
        !wire.launch.args.iter().any(|a| a == SKIP_PERMISSIONS),
        "{:?}",
        wire.launch.args
    );
    assert!(
        wire.launch
            .args
            .iter()
            .any(|a| a.starts_with("--add-dir=") && a.ends_with(&task.key())),
        "{:?}",
        wire.launch.args
    );
    let (open, prompt) = wire.start("session/new", NEON).await;

    // The worker endpoint, with the task's token and flat schemas, over the protocol only.
    let server = &open["mcpServers"][0];
    assert!(
        server["url"].as_str().unwrap().ends_with(WORKER),
        "{server}"
    );
    let headers = server["headers"].as_array().unwrap();
    assert!(headers.contains(&json!({ "name": "x-opensecond-schemas", "value": "flat" })));
    let auth_value = headers
        .iter()
        .find(|h| h["name"] == "Authorization")
        .and_then(|h| h["value"].as_str())
        .expect("Authorization header");
    let token = auth_value
        .strip_prefix("Bearer ")
        .expect("Bearer token prefix");
    let resolved = app
        .state
        .execution_tokens()
        .resolve(token, opensecond_core::execution::EndpointKind::Worker)
        .expect("worker token resolves");
    assert_eq!(resolved.task_id, Some(task));
    assert!(
        !wire.launch.args.iter().any(|a| a.contains(token)),
        "the token stays off the command line"
    );
    let rules = open["_meta"]["antigravity"]["systemPrompt"]["append"]
        .as_str()
        .unwrap();
    assert!(rules.contains("you own exactly one Thread"), "{rules}");
    let brief = prompt["params"]["prompt"][0]["text"].as_str().unwrap();
    let thread_room = app
        .state
        .rooms()
        .store()
        .of_task(task)
        .await
        .unwrap()
        .unwrap();
    assert!(
        brief.contains(&format!(
            "Thread: the parser review (thread-{})",
            thread_room.id.get()
        )),
        "{brief}"
    );

    // As the agent: its tools, flat, on the worker endpoint.
    let listed = app
        .call(
            Call::post(WORKER)
                .header("authorization", &format!("Bearer {token}"))
                .header("x-opensecond-schemas", "flat")
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
        )
        .await;
    assert_eq!(listed.status, 200, "{}", listed.text);
    let reply: RpcResponse = listed.read_as();
    let tools = reply.result.unwrap()["tools"].clone();
    let names: Vec<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for wanted in [
        "task",
        "task_note",
        "task_ask",
        "task_findings",
        "task_done",
    ] {
        assert!(names.contains(&wanted), "{wanted} in {names:?}");
    }
    let schemas = tools.to_string();
    assert!(
        !schemas.contains("$ref") && !schemas.contains("oneOf") && !schemas.contains("anyOf"),
        "flat: {schemas}"
    );
    worker_tool(
        &app,
        task,
        "task_note",
        json!({ "text": "Read the parser." }),
    )
    .await;
    wire.update(&json!({ "sessionUpdate": "agent_message_chunk",
        "content": { "type": "text", "text": "Reviewed; " } }));
    wire.update(&json!({ "sessionUpdate": "agent_message_chunk",
        "content": { "type": "text", "text": "two fixes noted." } }));
    wire.update(
        &json!({ "sessionUpdate": "tool_call", "toolCallId": "call_9",
        "name": "mcp_opensecond_task_done", "kind": "other", "status": "in_progress",
        "rawInput": { "summary": "Two fixes noted." } }),
    );
    worker_tool(
        &app,
        task,
        "task_done",
        json!({ "summary": "Two fixes noted." }),
    )
    .await;
    wire.update(
        &json!({ "sessionUpdate": "tool_call_update", "toolCallId": "call_9",
        "status": "completed", "rawOutput": { "output": "Done." } }),
    );
    wire.reply(&prompt, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;

    assert!(cli.launches().is_empty(), "no Claude CLI ran");
    let issue = app.state.tasks().issue(task).await.unwrap().unwrap();
    assert_eq!(issue.status, opensecond_api::tasks::TaskStatus::Done);
    let said = history(&app, task).await;
    assert!(
        said.iter()
            .any(|h| h == "A worker started on it, on Gemini Neon"),
        "{said:?}"
    );
    assert!(said.iter().any(|h| h == "Read the parser."), "{said:?}");
    assert_eq!(kept(&app, task).await.as_deref(), Some("acp:g-1"));
    assert!(wire.stop.is_cancelled(), "the agent was ended");

    // Its steps read back as the CLI's: its words, its tool call and what came of it.
    let session = app.sign_in().await;
    let answer = app
        .call(
            Call::get(&format!("/api/runner/sessions/w-{}/transcript", task.get())).token(&session),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let events = answer.json()["events"].to_string();
    assert!(events.contains("Reviewed; two fixes noted."), "{events}");
    assert!(events.contains("task_done"), "{events}");
}

#[tokio::test]
async fn an_acp_workers_shell_commands_go_through_the_servers_rules() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;
    let task = task_on(&app, "the release notes", Some(NEON), false).await;
    app.state.tasks().start_worker(task).await.unwrap();
    let mut wire = next_wire(&mut wires).await;
    let (_, prompt) = wire.start("session/new", NEON).await;

    // A push is refused outright: the owner's words don't cover this task's outward steps.
    assert_eq!(
        wire.ask_to_run(101, "cd /work && git push origin main")
            .await,
        "deny"
    );
    // A plain command goes through the gate and runs.
    assert_eq!(wire.ask_to_run(102, "git status").await, "allow");
    // An outward step the list doesn't name is held by the gate: the owner gets its card.
    assert_eq!(wire.ask_to_run(103, "npm publish").await, "deny");
    wire.reply(&prompt, &json!({ "stopReason": "end_turn" }));

    // The agent ends its turn at a refusal: the same session is told what was held back.
    let follow = wire.expect("session/prompt").await;
    assert_eq!(follow["params"]["sessionId"], "g-1");
    let told = follow["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(told.contains("held back"), "{told}");
    assert!(
        told.contains("`cd /work && git push origin main`"),
        "{told}"
    );
    assert!(told.contains("`npm publish`"), "{told}");
    assert!(!told.contains("git status"), "{told}");
    wire.reply(&follow, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;

    let issue = app.state.tasks().issue(task).await.unwrap().unwrap();
    assert_eq!(issue.status, opensecond_api::tasks::TaskStatus::Waiting);
    let detail = app.state.tasks().detail(task).await.unwrap().unwrap();
    let question = detail.task.decision.unwrap().question;
    assert!(question.contains("npm publish"), "{question}");

    // The run's steps say what was held back, and why.
    let folder = app.state.workers().folder(task);
    let mut turns = String::new();
    for entry in std::fs::read_dir(&folder).unwrap() {
        turns.push_str(&std::fs::read_to_string(entry.unwrap().path()).unwrap());
    }
    assert!(turns.contains("Held back: `git push`"), "{turns}");
}

#[tokio::test]
async fn the_owners_answer_resumes_the_acp_session() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;
    let task = task_on(&app, "the vendor pick", Some(NEON), false).await;
    let workers = app.state.workers();
    workers.start(task, None).await.unwrap();
    let mut wire = next_wire(&mut wires).await;
    let (_, prompt) = wire.start("session/new", NEON).await;
    wire.reply(&prompt, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;

    workers
        .start(task, Some("The owner answered: the second one.".to_owned()))
        .await
        .unwrap();
    let mut wire = next_wire(&mut wires).await;
    let (open, prompt) = wire.start("session/resume", NEON).await;
    assert_eq!(open["sessionId"], "g-1");
    let brief = prompt["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(
        brief.starts_with("The owner answered: the second one."),
        "{brief}"
    );
    assert!(brief.contains("Carry on with"), "{brief}");
    wire.reply(&prompt, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;
    assert_eq!(cli.launches().len(), 0);
}

#[tokio::test]
async fn a_session_that_cant_be_resumed_starts_anew_with_a_note() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;
    let task = task_on(&app, "the follow-up", Some(NEON), false).await;
    let workers = app.state.workers();
    workers.start(task, None).await.unwrap();
    let mut wire = next_wire(&mut wires).await;
    let (_, prompt) = wire.start("session/new", NEON).await;
    wire.reply(&prompt, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;

    workers
        .start(task, Some("The owner answered: yes.".to_owned()))
        .await
        .unwrap();
    let mut wire = next_wire(&mut wires).await;
    let init = wire.expect("initialize").await;
    wire.reply(&init, &json!({ "protocolVersion": 1 }));
    let resume = wire.expect("session/resume").await;
    wire.send(&json!({ "jsonrpc": "2.0", "id": resume["id"],
        "error": { "code": -32000, "message": "no such session" } }));
    let new = wire.expect("session/new").await;
    wire.reply(&new, &json!({ "sessionId": "g-2" }));
    let chosen = wire.expect("session/set_model").await;
    wire.reply(&chosen, &json!({}));
    let prompt = wire.expect("session/prompt").await;
    let brief = prompt["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(brief.contains("couldn't be resumed"), "{brief}");
    wire.reply(&prompt, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;
    assert_eq!(kept(&app, task).await.as_deref(), Some("acp:g-2"));
}

#[tokio::test]
async fn a_stopped_acp_worker_cancels_its_turn() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;
    let task = task_on(&app, "the long scan", Some(NEON), false).await;
    app.state.tasks().start_worker(task).await.unwrap();
    let mut wire = next_wire(&mut wires).await;
    let (_, prompt) = wire.start("session/new", NEON).await;

    app.state.tasks().stop_worker(task).await.unwrap();
    let cancel = wire.expect("session/cancel").await;
    assert_eq!(cancel["params"]["sessionId"], "g-1");
    assert!(cancel.get("id").is_none(), "a notification");
    wire.reply(&prompt, &json!({ "stopReason": "cancelled" }));
    until_ended(&app, task).await;
    assert!(wire.stop.is_cancelled(), "the agent was ended");
}

#[tokio::test]
async fn the_default_tasks_model_puts_a_task_with_none_on_the_acp_agent() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;
    let gemini = ComputeTarget {
        device: "server".to_owned(),
        instance_id: "server-acp".to_owned(),
        driver: DriverKind::Acp,
        continuation_family: "acp:server-acp".to_owned(),
        model: NEON.to_owned(),
        options: std::collections::BTreeMap::new(),
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: false,
        supports_guarded_gate: true,
    };
    app.state
        .compute()
        .set_personal_coding_default(Some(gemini))
        .await
        .unwrap();
    let task = task_on(&app, "the inbox sweep", None, false).await;
    app.state.tasks().start_worker(task).await.unwrap();
    let mut wire = next_wire(&mut wires).await;
    let (_, prompt) = wire.start("session/new", NEON).await;
    wire.reply(&prompt, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;
    assert_eq!(cli.launches().len(), 0);

    // Set back to Claude, the next task runs on the CLI.
    let claude = ComputeTarget {
        device: "server".to_owned(),
        instance_id: "server-claude".to_owned(),
        driver: DriverKind::Claude,
        continuation_family: "claude".to_owned(),
        model: "claude-sonnet-5-5".to_owned(),
        options: std::collections::BTreeMap::new(),
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: true,
        supports_guarded_gate: true,
    };
    app.state
        .compute()
        .set_personal_coding_default(Some(claude))
        .await
        .unwrap();
    let other = task_on(&app, "the calendar sweep", None, false).await;
    app.state.tasks().start_worker(other).await.unwrap();
    until_ended(&app, other).await;
    assert_eq!(cli.launches().len(), 1);
    assert_eq!(cli.launches()[0].flag("--model"), Some("claude-sonnet-5-5"));
}

#[tokio::test]
async fn a_task_on_no_gemini_model_and_an_ultra_run_stay_on_the_cli() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;

    let plain = task_on(&app, "the plain one", None, false).await;
    app.state.tasks().start_worker(plain).await.unwrap();
    until_ended(&app, plain).await;
    assert_eq!(cli.launches().len(), 1);
    assert_eq!(cli.launches()[0].flag("--model"), Some("a-model"));

    let ultra = task_on(&app, "the big one", Some(NEON), true).await;
    app.state.tasks().start_worker(ultra).await.unwrap();
    until_ended(&app, ultra).await;
    assert_eq!(cli.launches().len(), 2);
    assert_ne!(
        cli.launches()[1].flag("--model"),
        Some(NEON),
        "the CLI never gets a Gemini model"
    );
    assert!(wires.try_recv().is_err(), "the ACP agent never started");
}

#[tokio::test]
async fn a_configured_agents_task_on_a_gemini_model_stays_on_the_cli() {
    let cli = answering_cli("Drafted it.");
    let (driven, mut wires) = Driven::new();
    let acp = AcpWorkers {
        spawner: Arc::clone(&driven) as _,
        config: acp_config(),
    };
    let desk = crate::agent_desk::AgentDesk::with_acp_workers(&["task_create"], &cli, acp).await;
    let made = desk
        .call(
            "task_create",
            json!({ "title": "Draft the launch post", "requested_by": "Example person",
                "brief": "Draft the launch post, word for word." }),
        )
        .await;
    assert!(crate::common::text(&made).contains("created"), "{made:?}");
    let task = desk.app.state.tasks().in_room(desk.room).await.unwrap()[0].id;
    let change = TaskChange {
        model: Some(Some(NEON.to_owned())),
        ..TaskChange::default()
    };
    desk.app
        .state
        .tasks()
        .update(task, change, Who::Assistant, None)
        .await
        .unwrap();
    desk.app.state.tasks().start_worker(task).await.unwrap();
    until_ended(&desk.app, task).await;
    let launch = &cli.launches()[0];
    assert_eq!(
        launch.flag("--tools"),
        Some("Read,Glob,Grep,Write,Edit"),
        "its agent's own setup, on the CLI"
    );
    assert!(wires.try_recv().is_err(), "the ACP agent never started");
}

#[tokio::test]
async fn a_gemini_task_on_a_server_with_no_acp_agent_says_so() {
    let cli = answering_cli("Claude did it.");
    let app = app_on(&cli, None).await;
    let task = task_on(&app, "the gemini one", Some(NEON), false).await;
    let refused = app.state.workers().start(task, None).await.unwrap_err();
    assert!(refused.to_string().contains("isn't set up"), "{refused}");
    assert_eq!(cli.launches().len(), 0);
    assert!(!app.state.workers().is_running(task));
}

#[tokio::test]
async fn an_acp_worker_recovers_from_inline_not_found_with_a_fresh_session() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;
    let task = task_on(&app, "the 404 recovery", Some(NEON), false).await;
    app.state.tasks().start_worker(task).await.unwrap();

    let mut wire = next_wire(&mut wires).await;
    let (_, prompt1) = wire.start("session/new", NEON).await;
    wire.update(&json!({
        "sessionUpdate": "agent_message_chunk",
        "content": { "type": "text", "text": "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n" }
    }));
    wire.reply(&prompt1, &json!({ "stopReason": "end_turn" }));

    // The same worker process immediately opens a fresh session/new (g-2) and retries.
    let new_req = wire.expect("session/new").await;
    wire.reply(&new_req, &json!({ "sessionId": "g-2" }));
    let set_model = wire.expect("session/set_model").await;
    assert_eq!(set_model["params"]["sessionId"], "g-2");
    assert_eq!(set_model["params"]["modelId"], NEON);
    wire.reply(&set_model, &json!({}));

    let prompt2 = wire.expect("session/prompt").await;
    assert_eq!(prompt2["params"]["sessionId"], "g-2");
    let brief2 = prompt2["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(brief2.contains("NOT_FOUND (404)"), "{brief2}");
    assert!(brief2.contains("the 404 recovery"), "{brief2}");

    wire.send(&json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": "g-2",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Recovered cleanly." }
            }
        }
    }));
    wire.reply(&prompt2, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;

    assert_eq!(kept(&app, task).await.as_deref(), Some("acp:g-2"));
    assert_eq!(cli.launches().len(), 0);
}

#[tokio::test]
async fn a_resumed_acp_worker_recovers_from_invalid_argument_with_a_fresh_session() {
    let cli = answering_cli("Claude did it.");
    let (driven, mut wires) = Driven::new();
    let app = app_on(&cli, Some(&driven)).await;
    let task = task_on(&app, "the 400 recovery", Some(NEON), false).await;
    let workers = app.state.workers();

    // First run establishes kept session acp:g-1.
    workers.start(task, None).await.unwrap();
    let mut first_wire = next_wire(&mut wires).await;
    let (_, prompt1) = first_wire.start("session/new", NEON).await;
    first_wire.update(&json!({
        "sessionUpdate": "agent_message_chunk",
        "content": { "type": "text", "text": "Waiting on answer." }
    }));
    first_wire.reply(&prompt1, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;
    assert_eq!(kept(&app, task).await.as_deref(), Some("acp:g-1"));

    // Second run resumes g-1, hits INVALID_ARGUMENT (400), and retries once in fresh g-2.
    workers
        .start(task, Some("Carry on.".to_owned()))
        .await
        .unwrap();
    let mut second_wire = next_wire(&mut wires).await;
    let (_, prompt2) = second_wire.start("session/resume", NEON).await;
    second_wire.update(&json!({
        "sessionUpdate": "agent_message_chunk",
        "content": { "type": "text", "text": "\n⚠ INVALID_ARGUMENT (code 400): Request contains an invalid argument.\n" }
    }));
    second_wire.reply(&prompt2, &json!({ "stopReason": "end_turn" }));

    let new_req = second_wire.expect("session/new").await;
    second_wire.reply(&new_req, &json!({ "sessionId": "g-2" }));
    let set_model = second_wire.expect("session/set_model").await;
    assert_eq!(set_model["params"]["sessionId"], "g-2");
    assert_eq!(set_model["params"]["modelId"], NEON);
    second_wire.reply(&set_model, &json!({}));

    let prompt3 = second_wire.expect("session/prompt").await;
    assert_eq!(prompt3["params"]["sessionId"], "g-2");
    let brief3 = prompt3["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(brief3.contains("INVALID_ARGUMENT (400)"), "{brief3}");
    assert!(brief3.contains("Carry on."), "{brief3}");
    assert!(brief3.contains("Carry on with T-1."), "{brief3}");

    second_wire.send(&json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": "g-2",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Recovered cleanly from 400." }
            }
        }
    }));
    second_wire.reply(&prompt3, &json!({ "stopReason": "end_turn" }));
    until_ended(&app, task).await;

    assert_eq!(kept(&app, task).await.as_deref(), Some("acp:g-2"));
    assert_eq!(cli.launches().len(), 0);
}
