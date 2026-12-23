//! Background task workers' browser (`browser_*`, `chrome_pair`) and Mac (`mac_*`) tools:
//! unified registration, task-id auto-scoping and cross-task refusal, per-browser locking and
//! lease release, security/approval gate parity, and worker wakeup on owner hand-back.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use opensecond_api::chrome::extension as native;
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::session::Session;
use opensecond_core::task::{Owner, Status, TaskId, Who};
use opensecond_db::{Database, NewTask};
use opensecond_server::app::{Dependencies, WorkerSetup};
use opensecond_server::config::AuthMode;
use opensecond_server::mcp::flat::{FLAT_HEADER, MORE_TOOLS, USE_TOOL};
use opensecond_server::services::workers::WorkerRuntime;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::agent_desk::AgentDesk;
use crate::common::{Call, TestApp, text};
use crate::fake_browser::{FakeElement, FakePage};
use crate::fake_cli::{FakeCli, init, is_user, result};
use crate::worker_common::{
    WORKER, answering_cli, assistant_task, until_ended, worker_app, worker_config, worker_rpc,
    worker_tool,
};

const LOGIN_URL: &str = "https://example.com/login";
const SECRET_KEY: &str = "xoxb-123456789012-abcdef";
const TAB_URL: &str = "https://example.com/";

const ALL_BROWSER_TOOLS: [&str; 18] = [
    "browser_open",
    "browser_snapshot",
    "browser_click",
    "browser_plan",
    "browser_gate",
    "browser_type",
    "browser_press",
    "browser_autofill",
    "browser_scroll",
    "browser_wait_for",
    "browser_tabs",
    "browser_close",
    "browser_handoff",
    "browser_takeback",
    "browser_save_secret",
    "browser_upload",
    "browser_download",
    "chrome_pair",
];

const ALL_MAC_TOOLS: [&str; 7] = [
    "mac_apps",
    "mac_app_open",
    "mac_app_snapshot",
    "mac_app_click",
    "mac_app_type",
    "mac_app_menu",
    "mac_screen",
];

fn login_page() -> FakePage {
    FakePage {
        secrets: vec!["hunter2-secret".to_owned()],
        keys: vec![SECRET_KEY.to_owned()],
        ..FakePage::new(
            LOGIN_URL,
            "Sign in",
            &format!(
                "- heading \"Sign in\" [ref=e1]\n- textbox \"Email\" [ref=e2]: a@b.c\n- textbox \
                 \"Password\" [ref=e3]: hunter2-secret\n- text: your token {SECRET_KEY} \
                 [ref=e4]\n- button \"Submit order\" [ref=e5]\n- button \"Upload\" [ref=e6]\n- \
                 button \"Create app\" [ref=e7]\n- button \"Pay now\" [ref=e8]\n- button \
                 \"Send\" [ref=e9]"
            ),
        )
    }
    .with(
        "e1",
        FakeElement {
            label: "Sign in".into(),
            ..FakeElement::default()
        },
    )
    .with(
        "e2",
        FakeElement {
            label: "a@b.c".into(),
            field: "email email user".into(),
            file_kind: "other".into(),
            ..FakeElement::default()
        },
    )
    .with(
        "e3",
        FakeElement {
            field: "password current-password pw".into(),
            key_at: json!({ "why": "password" }),
            ..FakeElement::default()
        },
    )
    .with(
        "e4",
        FakeElement {
            key_at: json!({ "value": SECRET_KEY }),
            ..FakeElement::default()
        },
    )
    .with(
        "e5",
        FakeElement {
            label: "Submit order".into(),
            ..FakeElement::default()
        },
    )
    .with(
        "e6",
        FakeElement {
            label: "Upload".into(),
            file_kind: "field".into(),
            ..FakeElement::default()
        },
    )
    .with(
        "e7",
        FakeElement {
            label: "Create app".into(),
            ..FakeElement::default()
        },
    )
    .with(
        "e8",
        FakeElement {
            label: "Pay now".into(),
            ..FakeElement::default()
        },
    )
    .with(
        "e9",
        FakeElement {
            label: "Send".into(),
            written: vec!["Unapproved message".to_owned()],
            ..FakeElement::default()
        },
    )
}

/// Builds a `TestApp` wired with real `GuardDesk`, real `GuardGate`, `FakeBrowser`, `FakeMac`,
/// and `FakeCli` for end-to-end worker tests.
async fn real_guard_worker_app(cli: &Arc<FakeCli>) -> TestApp {
    let spawner = Arc::clone(cli);
    TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        desk: None,
        gate: None,
        worker_setup: WorkerSetup {
            runtime: Some(WorkerRuntime {
                spawner,
                config: worker_config(),
            }),
            ..WorkerSetup::default()
        },
        ..deps
    })
    .await
}

struct MiniExtension {
    out: mpsc::UnboundedSender<Message>,
    told: mpsc::UnboundedReceiver<Value>,
}

impl MiniExtension {
    async fn connect(url: &str) -> Self {
        let (socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let (mut sink, mut stream) = socket.split();
        let (out, mut outgoing) = mpsc::unbounded_channel::<Message>();
        let (tell, told) = mpsc::unbounded_channel::<Value>();
        let answers = out.clone();
        tokio::spawn(async move {
            while let Some(message) = outgoing.recv().await {
                if sink.send(message).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                let Message::Text(raw) = message else {
                    continue;
                };
                let msg: Value = serde_json::from_str(raw.as_str()).unwrap();
                if let Some(id) = msg.get("id").cloned() {
                    let p = &msg["params"];
                    let result = match msg["method"].as_str().unwrap_or_default() {
                        "chrome.debugger.sendCommand" => match p[1].as_str().unwrap_or_default() {
                            "Runtime.evaluate" => {
                                let expr = p[2]["expression"].as_str().unwrap_or_default();
                                let value = if expr.contains("location.href") {
                                    json!([TAB_URL, "Example"])
                                } else if expr.contains("document.readyState") {
                                    json!("complete")
                                } else if expr.contains("contentType") {
                                    json!(false)
                                } else if expr.contains("querySelectorAll(\"input\")")
                                    || expr.contains("createTreeWalker")
                                {
                                    json!([])
                                } else {
                                    Value::Null
                                };
                                json!({ "result": { "type": "object", "value": value } })
                            }
                            "Accessibility.getFullAXTree" => json!({
                                "nodes": [
                                    { "nodeId": "1", "role": { "value": "RootWebArea" }, "name": { "value": "Example" }, "childIds": ["2"], "backendDOMNodeId": 1 },
                                    { "nodeId": "2", "parentId": "1", "role": { "value": "heading" }, "name": { "value": "Hello" }, "backendDOMNodeId": 2 }
                                ]
                            }),
                            "Target.getTargetInfo" => {
                                json!({ "targetInfo": { "url": TAB_URL, "title": "Example", "targetId": "T1" } })
                            }
                            "Page.captureScreenshot" => json!({ "data": "/9j/" }),
                            _ => json!({}),
                        },
                        "chrome.tabs.create" => json!({ "id": 6, "url": p[0]["url"] }),
                        _ => json!({}),
                    };
                    let answer = json!({ "id": id, "result": result });
                    drop(answers.send(Message::text(answer.to_string())));
                    continue;
                }
                if msg["method"] == native::START {
                    let created = json!({
                        "method": "chrome.tabs.onCreated",
                        "params": [{ "id": 5, "url": TAB_URL, "title": "Example" }]
                    });
                    drop(answers.send(Message::text(created.to_string())));
                    let ready = json!({ "method": "extension.initialized", "params": {} });
                    drop(answers.send(Message::text(ready.to_string())));
                }
                drop(tell.send(msg));
            }
        });
        Self { out, told }
    }

    #[expect(clippy::needless_pass_by_value, reason = "constructed inline in tests")]
    fn send(&self, message: Value) {
        self.out.send(Message::text(message.to_string())).unwrap();
    }

    async fn told(&mut self, method: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let message = self.told.recv().await.unwrap();
                if message["method"] == method {
                    return message;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("extension was never told {method}"))
    }
}

async fn connect_chrome_profile(app: &TestApp, session: &Session, label: &str) -> MiniExtension {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = app.router();
    tokio::spawn(async move { axum::serve(listener, router).await });
    let ws_url = format!("ws://{addr}{}", paths::CHROME_WS);

    let added = app
        .call(
            Call::post(paths::CHROME)
                .token(session)
                .json(&json!({ "kind": "add", "label": label })),
        )
        .await;
    assert_eq!(added.status, 200, "{}", added.text);
    let code = added.json()["pairing"]["code"].as_str().unwrap().to_owned();
    let mut ext = MiniExtension::connect(&ws_url).await;
    ext.send(json!({
        "method": "pair",
        "params": {
            "protocol": native::PROTOCOL,
            "code": code,
            "version": "0.6.5",
            "email": "worker@example.com",
            "os": "mac"
        }
    }));
    let paired = ext.told(native::PAIRED).await;
    let token = paired["params"]["token"].as_str().unwrap().to_owned();
    drop(ext);

    let mut conn = MiniExtension::connect(&ws_url).await;
    conn.send(json!({
        "method": "hello",
        "params": {
            "protocol": native::PROTOCOL,
            "token": token,
            "version": "0.6.5"
        }
    }));
    conn.told(native::HELLO).await;
    for _ in 0..50 {
        let state = app
            .call(Call::get(paths::STATE).token(session))
            .await
            .json();
        if state["chrome"]
            .as_array()
            .is_some_and(|list| list.iter().any(|c| c["connected"] == true))
        {
            return conn;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("paired Chrome profile never showed connected");
}

#[tokio::test]
async fn worker_lists_browser_and_mac_tools_in_standard_and_flat_modes_without_agent_leak() {
    let cli = answering_cli("done");
    let app = worker_app(&cli).await;
    let task = assistant_task(&app, "browse and inspect", false).await;

    let listed = worker_rpc(&app, task, "tools/list", json!({})).await;
    assert_eq!(listed.status, 200, "{}", listed.text);
    let names: Vec<String> = listed.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    for expected in ALL_BROWSER_TOOLS.iter().chain(ALL_MAC_TOOLS.iter()) {
        assert!(
            names.iter().any(|n| n == expected),
            "{expected} missing from worker tools: {names:?}"
        );
    }
    for excluded in [
        "task_create",
        "slack_send",
        "whatsapp_send",
        "wa_group_reply",
        "room_send",
        "tell_owner",
        "gmail_connect",
    ] {
        assert!(
            !names.iter().any(|n| n == excluded),
            "{excluded} leaked into worker tools"
        );
    }

    assert_flat_mode_works(&app, task).await;
    assert_configured_agent_worker_excludes_browser_and_mac(&cli).await;
}

async fn assert_flat_mode_works(app: &TestApp, task: TaskId) {
    // Flat schema mode (`x-opensecond-schemas: flat`) serves valid flat schemas and executes
    // overflow tools cleanly via `use_tool` / `more_tools`.
    let token = app.issue_worker_token(task).await;
    let flat_reply = app
        .call(
            Call::post(WORKER)
                .header("authorization", &format!("Bearer {}", token.as_str()))
                .header(FLAT_HEADER, "flat")
                .json(&json!({ "jsonrpc": "2.0", "id": 11, "method": "tools/list", "params": {} })),
        )
        .await;
    assert_eq!(flat_reply.status, 200, "{}", flat_reply.text);
    let flat_tools = flat_reply.json()["result"]["tools"].clone();
    let flat_text = flat_tools.to_string();
    assert!(
        !flat_text.contains("$ref")
            && !flat_text.contains("$defs")
            && !flat_text.contains("oneOf")
            && !flat_text.contains("anyOf"),
        "flat schemas contained forbidden keywords: {flat_text}"
    );
    let flat_names: Vec<&str> = flat_tools
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(flat_names.contains(&"browser_handoff"));

    app.browser.site(login_page());
    let flat_open_req = if flat_names.contains(&"browser_open") {
        json!({ "name": "browser_open", "arguments": { "url": LOGIN_URL } })
    } else {
        assert!(flat_names.contains(&MORE_TOOLS) && flat_names.contains(&USE_TOOL));
        json!({
            "name": USE_TOOL,
            "arguments": { "name": "browser_open", "arguments": { "url": LOGIN_URL } }
        })
    };
    let flat_call = app
        .call(
            Call::post(WORKER)
                .header("authorization", &format!("Bearer {}", token.as_str()))
                .header(FLAT_HEADER, "flat")
                .json(&json!({ "jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": flat_open_req })),
        )
        .await;
    assert_eq!(flat_call.status, 200, "{}", flat_call.text);
    let flat_result: CallToolResult =
        serde_json::from_value(flat_call.read_as::<RpcResponse>().result.unwrap()).unwrap();
    assert!(text(&flat_result).starts_with("Sign in · https://example.com/login"));
}

async fn assert_configured_agent_worker_excludes_browser_and_mac(cli: &Arc<FakeCli>) {
    // Configured non-main agent workers must NEVER receive browser or Mac tools.
    let desk = AgentDesk::with_workers(&["task_create"], cli).await;
    let created = desk
        .call(
            "task_create",
            json!({
                "title": "Client chore",
                "requested_by": "Client requester",
                "brief": "Handle client chore."
            }),
        )
        .await;
    assert!(text(&created).contains("created"), "{created:?}");
    let agent_task = desk.app.state.tasks().in_room(desk.room).await.unwrap()[0].id;
    let agent_list = worker_rpc(&desk.app, agent_task, "tools/list", json!({})).await;
    let agent_names: Vec<String> = agent_list.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    for forbidden in ALL_BROWSER_TOOLS.iter().chain(ALL_MAC_TOOLS.iter()) {
        assert!(
            !agent_names.iter().any(|n| n == forbidden),
            "{forbidden} leaked to configured-agent worker"
        );
    }
    let denied = worker_tool(
        &desk.app,
        agent_task,
        "browser_open",
        json!({ "url": LOGIN_URL }),
    )
    .await;
    assert_eq!(denied.is_error, Some(true));
}

#[tokio::test]
async fn worker_auto_scopes_task_id_and_refuses_cross_task_calls() {
    let cli = answering_cli("done");
    let app = real_guard_worker_app(&cli).await;
    let own = assistant_task(&app, "own browser work", false).await;
    let other = assistant_task(&app, "other task", false).await;

    app.browser.site(login_page());
    let home = app.dir().join("home");
    std::fs::create_dir_all(home.join("Documents")).unwrap();
    std::fs::write(home.join("Documents/doc.pdf"), b"%PDF-1.7 test").unwrap();
    app.browser.file(
        "https://example.com/files/report.pdf",
        "application/pdf",
        "",
        b"%PDF-1.7 report",
    );

    assert_own_task_tools_scoped(&app, own, other).await;
    assert_cross_task_calls_refused(&app, own, other).await;
}

async fn assert_own_task_tools_scoped(app: &TestApp, own: TaskId, other: TaskId) {
    // Omitting task_id automatically binds logs, notes (Who::Worker), attachments, and gates to `own`.
    let opened = worker_tool(app, own, "browser_open", json!({ "url": LOGIN_URL })).await;
    assert!(text(&opened).starts_with("Sign in · "));
    assert!(
        app.dir()
            .join(format!("browser/logs/task-{}.md", own.get()))
            .exists()
    );
    assert!(
        !app.dir()
            .join(format!("browser/logs/task-{}.md", other.get()))
            .exists()
    );

    let uploaded = worker_tool(
        app,
        own,
        "browser_upload",
        json!({ "path": "~/Documents/doc.pdf", "ref": "e6" }),
    )
    .await;
    assert!(text(&uploaded).contains("Put doc.pdf"));

    let downloaded = worker_tool(
        app,
        own,
        "browser_download",
        json!({ "url": "/files/report.pdf", "dest": "~/Downloads/" }),
    )
    .await;
    assert!(text(&downloaded).contains("Saved report.pdf"));

    let saved = worker_tool(
        app,
        own,
        "browser_save_secret",
        json!({ "ref": "e4", "name": "worker-api-token" }),
    )
    .await;
    assert!(
        text(&saved).starts_with("Saved worker-api-token:"),
        "{}",
        text(&saved)
    );

    let own_history = app.state.tasks().history_of(own).await.unwrap();
    assert!(
        own_history
            .iter()
            .any(|h| h.who == Who::Worker && h.text.contains("Saved a key from example.com")),
        "{own_history:?}"
    );

    let planned = worker_tool(
        app,
        own,
        "browser_plan",
        json!({ "job": "Create the app", "steps": ["Create app"] }),
    )
    .await;
    assert!(
        text(&planned).contains("Asked the owner once for the whole job"),
        "{}",
        text(&planned)
    );
    let detail = app.state.tasks().detail(own).await.unwrap().unwrap();
    assert!(detail.task.decision.is_some());

    let cleared = worker_tool(app, own, "browser_gate", json!({ "do": "clear" })).await;
    assert!(text(&cleared).contains("Cleared the pending Go ahead"));

    // Passing own task_id explicitly succeeds.
    let explicit = worker_tool(
        app,
        own,
        "browser_snapshot",
        json!({ "task_id": own.get() }),
    )
    .await;
    assert!(text(&explicit).starts_with("Sign in · "));

    // Mac tools auto-scope `task_id` to `own` as well.
    app.mac.hands_answer("/which", json!({ "name": "Pages" }));
    let mac_asked = worker_tool(app, own, "mac_app_open", json!({ "app": "pages" })).await;
    assert!(
        text(&mac_asked).starts_with("Paused: the owner was asked first"),
        "{}",
        text(&mac_asked)
    );
    let own_detail = app.state.tasks().detail(own).await.unwrap().unwrap();
    assert!(
        own_detail
            .task
            .decision
            .as_ref()
            .is_some_and(|d| d.question.contains("Pages"))
    );
}

async fn assert_cross_task_calls_refused(app: &TestApp, own: TaskId, other: TaskId) {
    let other_history_before = app.state.tasks().history_of(other).await.unwrap().len();
    // Passing another task's `task_id` is refused across browser and Mac tools without touching
    // `other`.
    for (tool, args) in [
        (
            "browser_open",
            json!({ "url": LOGIN_URL, "task_id": other.get() }),
        ),
        (
            "browser_click",
            json!({ "ref": "e5", "task_id": other.get() }),
        ),
        (
            "browser_plan",
            json!({ "job": "Tamper", "steps": ["Save"], "task_id": other.get() }),
        ),
        (
            "browser_gate",
            json!({ "do": "clear", "task_id": other.get() }),
        ),
        (
            "browser_handoff",
            json!({ "reason": "Tamper", "task_id": other.get() }),
        ),
        (
            "mac_app_open",
            json!({ "app": "pages", "task_id": other.get() }),
        ),
        (
            "mac_screen",
            json!({ "action": "start", "reason": "Tamper", "task_id": other.get() }),
        ),
    ] {
        let refused = worker_tool(app, own, tool, args).await;
        assert_eq!(
            refused.is_error,
            Some(true),
            "{tool} should refuse cross-task call"
        );
        assert!(
            text(&refused).contains(&own.key()),
            "{tool}: {}",
            text(&refused)
        );
    }

    let other_detail = app.state.tasks().detail(other).await.unwrap().unwrap();
    assert_eq!(other_detail.task.decision, None);
    assert_eq!(
        app.state.tasks().history_of(other).await.unwrap().len(),
        other_history_before
    );
    assert!(
        !app.dir()
            .join(format!("browser/logs/task-{}.md", other.get()))
            .exists()
    );
}

#[tokio::test]
async fn browser_locking_isolates_concurrent_workers_and_rooms_per_surface() {
    let cli = answering_cli("done");
    let app = worker_app(&cli).await;
    let session = app.sign_in().await;
    let _ext = connect_chrome_profile(&app, &session, "Work").await;
    let worker_a = assistant_task(&app, "worker A", false).await;
    let worker_b = assistant_task(&app, "worker B", false).await;

    app.browser.site(login_page());

    // Worker A acquires `assistant` browser.
    let a_open = worker_tool(&app, worker_a, "browser_open", json!({ "url": LOGIN_URL })).await;
    assert!(text(&a_open).starts_with("Sign in · "));
    let steps_after_a = app.browser.steps().len();

    // Worker B is blocked from `assistant` with a clear busy message naming worker A.
    let b_busy = worker_tool(&app, worker_b, "browser_snapshot", json!({})).await;
    assert!(
        text(&b_busy).starts_with("Browser busy:") && text(&b_busy).contains(&worker_a.key()),
        "{}",
        text(&b_busy)
    );
    assert_eq!(app.browser.steps().len(), steps_after_a);

    // Room session is also blocked from `assistant` while worker A holds it.
    let room_busy = app.call_tool("browser_snapshot", json!({})).await;
    assert!(
        text(&room_busy).starts_with("Browser busy:") && text(&room_busy).contains(&worker_a.key()),
        "{}",
        text(&room_busy)
    );

    // Meanwhile, Worker B can drive `chrome:work` concurrently (per-browser lock).
    let b_chrome = worker_tool(
        &app,
        worker_b,
        "browser_snapshot",
        json!({ "browser": "chrome:work" }),
    )
    .await;
    assert!(
        text(&b_chrome).starts_with("Example · https://example.com/"),
        "{}",
        text(&b_chrome)
    );

    // Worker A finishing via `task_done` releases `assistant` immediately.
    let a_done = worker_tool(
        &app,
        worker_a,
        "task_done",
        json!({ "summary": "Finished." }),
    )
    .await;
    assert_eq!(text(&a_done), "Done.");

    let b_now = worker_tool(&app, worker_b, "browser_snapshot", json!({})).await;
    assert!(text(&b_now).starts_with("Sign in · "), "{}", text(&b_now));

    // After LEASE_TTL (120s) expires without further calls, another caller takes over cleanly
    // without inheriting Worker B's `surface.task`.
    app.advance_minutes(3);
    let room_now = app.call_tool("browser_snapshot", json!({})).await;
    assert!(
        text(&room_now).starts_with("Sign in · "),
        "{}",
        text(&room_now)
    );
    assert_eq!(app.state.browser().unwrap().summary().await.task, None);

    // Cross-task `browser_takeback` refusal: when Worker A hands off `assistant`, Worker B
    // cannot take it back, while Worker A can.
    app.state.browser().unwrap().release_room(RoomId::MAIN);
    let handed = worker_tool(
        &app,
        worker_a,
        "browser_handoff",
        json!({ "reason": "Sign in" }),
    )
    .await;
    assert!(text(&handed).starts_with("The owner has the browser now"));

    let b_steal = worker_tool(
        &app,
        worker_b,
        "browser_takeback",
        json!({ "reason": "My turn" }),
    )
    .await;
    assert!(
        text(&b_steal).starts_with("Cannot take back") && text(&b_steal).contains(&worker_a.key()),
        "{}",
        text(&b_steal)
    );

    let a_back = worker_tool(
        &app,
        worker_a,
        "browser_takeback",
        json!({ "reason": "Signed in" }),
    )
    .await;
    assert!(
        text(&a_back).starts_with("Took the browser back from the owner"),
        "{}",
        text(&a_back)
    );
}

#[tokio::test]
async fn worker_browser_and_mac_preserve_all_security_and_approval_gates() {
    let cli = answering_cli("done");
    let app = real_guard_worker_app(&cli).await;
    app.browser.site(login_page());

    let task = assistant_task(&app, "browser gate checks", false).await;
    assert_browser_gates_preserved(&app, task).await;
    assert_mac_gates_preserved(&app, task).await;
    assert_standing_rule_4_preserved(&app, task).await;
}

async fn assert_browser_gates_preserved(app: &TestApp, task: TaskId) {
    // 1. Ordinary final step pauses on a Go ahead card on the worker's task and passes after Go ahead.
    worker_tool(app, task, "browser_open", json!({ "url": LOGIN_URL })).await;
    let paused = worker_tool(app, task, "browser_click", json!({ "ref": "e5" })).await;
    assert!(text(&paused).starts_with("Paused:"), "{}", text(&paused));
    app.advance_minutes(1);
    app.state.tasks().decide(task, "Go ahead").await.unwrap();
    let clicked = worker_tool(app, task, "browser_click", json!({ "ref": "e5" })).await;
    assert!(
        text(&clicked).starts_with("Clicked \"Submit order\" (OK'd:"),
        "{}",
        text(&clicked)
    );

    // 2. Hard step ("Pay now") still asks every time even after browser_plan + ordinary Go ahead.
    let planned = worker_tool(
        app,
        task,
        "browser_plan",
        json!({ "job": "Complete checkout", "steps": ["Create app", "Pay now"] }),
    )
    .await;
    assert!(
        text(&planned).contains("\"Pay now\" still asks"),
        "{}",
        text(&planned)
    );
    let pay_paused = worker_tool(app, task, "browser_click", json!({ "ref": "e8" })).await;
    assert!(
        text(&pay_paused).contains("money or account security"),
        "{}",
        text(&pay_paused)
    );
    app.advance_minutes(1);
    app.state.tasks().decide(task, "Go ahead").await.unwrap();
    let pay_ok = worker_tool(app, task, "browser_click", json!({ "ref": "e8" })).await;
    assert!(
        text(&pay_ok).starts_with("Clicked \"Pay now\""),
        "{}",
        text(&pay_ok)
    );
    let pay_again = worker_tool(app, task, "browser_click", json!({ "ref": "e8" })).await;
    assert!(
        text(&pay_again).starts_with("Paused:"),
        "hard step must ask again every time: {}",
        text(&pay_again)
    );

    // 3. Password fields are refused in browser_type and browser_save_secret; OWN_SECRETS and
    //    blocked sites are refused.
    let pw_type = worker_tool(
        app,
        task,
        "browser_type",
        json!({ "ref": "e3", "text": "secret" }),
    )
    .await;
    assert!(
        text(&pw_type).starts_with("That field wants a secret"),
        "{}",
        text(&pw_type)
    );
    let pw_save = worker_tool(
        app,
        task,
        "browser_save_secret",
        json!({ "ref": "e3", "name": "bad-pw" }),
    )
    .await;
    assert!(text(&pw_save).starts_with("That's a password field"));
    let own_secret = worker_tool(
        app,
        task,
        "browser_save_secret",
        json!({ "ref": "e4", "name": "browser-control" }),
    )
    .await;
    assert!(text(&own_secret).contains("not one of the server's own keys"));
    let blocked = worker_tool(
        app,
        task,
        "browser_open",
        json!({ "url": "https://my.1password.com/vault" }),
    )
    .await;
    assert!(text(&blocked).contains("blocked"), "{}", text(&blocked));
}

async fn assert_mac_gates_preserved(app: &TestApp, task: TaskId) {
    // Mac gates: `mac_app_open` asks once on `task`, remembers; `Terminal` is view-only;
    // Chrome redirects to extension; `mac_screen` passes worker-specific `who`.
    app.mac.hands_answer("/which", json!({ "name": "Pages" }));
    app.mac
        .hands_answer("/open", json!({ "text": "Opened Pages (hidden)." }));
    let ask_pages = worker_tool(app, task, "mac_app_open", json!({ "app": "pages" })).await;
    assert!(
        text(&ask_pages).starts_with("Paused:"),
        "{}",
        text(&ask_pages)
    );
    app.advance_minutes(1);
    app.state.tasks().decide(task, "Go ahead").await.unwrap();
    let open_pages = worker_tool(app, task, "mac_app_open", json!({ "app": "pages" })).await;
    assert_eq!(text(&open_pages), "Opened Pages (hidden).");

    app.mac
        .hands_answer("/which", json!({ "name": "Terminal" }));
    let term_click = worker_tool(
        app,
        task,
        "mac_app_click",
        json!({ "app": "Terminal", "ref": "a1" }),
    )
    .await;
    assert!(
        text(&term_click).contains("is only looked at on the Mac"),
        "{}",
        text(&term_click)
    );

    let chrome_redirect =
        worker_tool(app, task, "mac_app_open", json!({ "app": "Google Chrome" })).await;
    assert!(
        text(&chrome_redirect).starts_with("Chrome goes through the browser extension"),
        "{}",
        text(&chrome_redirect)
    );

    app.mac.hands_answer("/health", json!({ "idle": 600 }));
    app.mac
        .hands_answer("/screen/start", json!({ "text": "Driving screen." }));
    let started = worker_tool(
        app,
        task,
        "mac_screen",
        json!({ "action": "start", "reason": "drag item" }),
    )
    .await;
    assert_eq!(text(&started), "Driving screen.");
    let start_call = app
        .mac
        .hands_calls()
        .into_iter()
        .rfind(|(path, _)| path == "/screen/start")
        .unwrap();
    assert_eq!(
        start_call.1["who"],
        json!(format!("the assistant's worker ({})", task.key()))
    );
}

async fn assert_standing_rule_4_preserved(app: &TestApp, first_task: TaskId) {
    // Standing Rule 4: an owner's request grants ordinary steps on the worker's task while still
    // gating hard steps and unsanctioned outward sends.
    worker_tool(
        app,
        first_task,
        "task_done",
        json!({ "summary": "First task done." }),
    )
    .await;
    let db = Database::connect(&app.url).await.unwrap();
    db.messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "create the store app, do it end to end".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let req_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Set up store app".to_owned(),
                body: Some("Do the store app setup.".to_owned()),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id;
    assert!(
        app.state
            .guard()
            .mark_requested(req_task, RoomId::MAIN)
            .await
            .unwrap()
    );
    worker_tool(app, req_task, "browser_open", json!({ "url": LOGIN_URL })).await;

    let ordinary_ok = worker_tool(app, req_task, "browser_click", json!({ "ref": "e7" })).await;
    assert!(
        text(&ordinary_ok).starts_with("Clicked \"Create app\" (OK'd: approved by your request"),
        "{}",
        text(&ordinary_ok)
    );
    let hard_gated = worker_tool(app, req_task, "browser_click", json!({ "ref": "e8" })).await;
    assert!(
        text(&hard_gated).contains("money or account security"),
        "{}",
        text(&hard_gated)
    );
    let send_gated = worker_tool(app, req_task, "browser_click", json!({ "ref": "e9" })).await;
    assert!(
        text(&send_gated).contains("says something as the owner"),
        "{}",
        text(&send_gated)
    );
}

#[tokio::test]
async fn browser_handoff_wakes_worker_on_handback_without_waking_main() {
    let cli = FakeCli::new(|_, line| {
        if is_user(line) {
            vec![init("s-handoff"), result("Resumed and finished.")]
        } else {
            Vec::new()
        }
    });
    let app = real_guard_worker_app(&cli).await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    assert_assistant_browser_handback_wakes_worker(&app, &cli, &db, &session).await;
    assert_chrome_profile_handback_wakes_resumed_worker(&app, &cli, &db, &session).await;
    assert_eq!(Status::Working.as_str(), "working");
}

async fn assert_assistant_browser_handback_wakes_worker(
    app: &TestApp,
    cli: &FakeCli,
    db: &Database,
    session: &Session,
) {
    // Part A: server's own `assistant` browser handoff -> handback wakes worker directly.
    app.browser.site(login_page());
    let task_a = assistant_task(app, "portal login", false).await;
    worker_tool(app, task_a, "browser_open", json!({ "url": LOGIN_URL })).await;
    let handed = worker_tool(
        app,
        task_a,
        "browser_handoff",
        json!({ "reason": "Sign in to portal" }),
    )
    .await;
    assert!(
        text(&handed).starts_with("The owner has the browser now")
            && text(&handed).contains("resumed automatically"),
        "{}",
        text(&handed)
    );
    assert!(app.browser.owner_driving());
    let detail_a = app.state.tasks().detail(task_a).await.unwrap().unwrap();
    assert_eq!(
        detail_a.task.status,
        opensecond_api::tasks::TaskStatus::Waiting
    );
    assert_eq!(
        detail_a.task.action.as_deref(),
        Some("In the assistant's browser: Sign in to portal")
    );

    let back = app
        .call(
            Call::post(paths::BROWSER_INPUT)
                .token(session)
                .json(&json!({ "kind": "handback" })),
        )
        .await;
    assert_eq!(back.status, 200, "{}", back.text);
    until_ended(app, task_a).await;

    let said = cli.said();
    assert!(
        said.iter().any(|m| m
            .contains("The owner handed the browser back (you asked: Sign in to portal)")
            && m.contains(&format!("for task {}", task_a.get()))),
        "worker was never woken with handback message: {said:?}"
    );
    let log_a = std::fs::read_to_string(
        app.dir()
            .join(format!("browser/logs/task-{}.md", task_a.get())),
    )
    .unwrap();
    assert!(
        log_a.contains("The owner handed the browser back"),
        "{log_a}"
    );
    let history_a = app.state.tasks().history_of(task_a).await.unwrap();
    assert!(
        history_a
            .iter()
            .any(|h| h.text == "Picked up again after the owner handed the browser back"),
        "{history_a:?}"
    );
    let main_events = db.events().waiting(RoomId::MAIN, 50).await.unwrap();
    assert!(
        main_events.iter().all(|e| e.kind != "browser"),
        "Main room should not receive a browser wake when a worker handed off: {main_events:?}"
    );
}

async fn assert_chrome_profile_handback_wakes_resumed_worker(
    app: &TestApp,
    cli: &FakeCli,
    db: &Database,
    session: &Session,
) {
    // Part B: paired Chrome profile (`chrome:work`) handoff -> extension Handback wakes worker
    // directly with its session resumed.
    let mut ext = connect_chrome_profile(app, session, "Work").await;
    let task_b = assistant_task(app, "chrome profile 2fa", false).await;

    // Seed one initial worker turn so task_b holds a resumable session id (`s-handoff`).
    app.state.tasks().start_worker(task_b).await.unwrap();
    until_ended(app, task_b).await;
    let launches_before = cli.launches().len();

    let handed_chrome = worker_tool(
        app,
        task_b,
        "browser_handoff",
        json!({ "browser": "chrome:work", "reason": "Enter 2FA code" }),
    )
    .await;
    assert!(
        text(&handed_chrome).starts_with("The owner has their Work Chrome now")
            && text(&handed_chrome).contains("resumed automatically"),
        "{}",
        text(&handed_chrome)
    );
    ext.told(native::HANDOFF).await;
    let detail_b = app.state.tasks().detail(task_b).await.unwrap().unwrap();
    assert_eq!(
        detail_b.task.status,
        opensecond_api::tasks::TaskStatus::Waiting
    );
    assert_eq!(
        detail_b.task.action.as_deref(),
        Some("In your Work Chrome: Enter 2FA code")
    );

    ext.send(json!({ "method": native::HANDBACK, "params": {} }));
    for _ in 0..80 {
        if cli.launches().len() > launches_before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    until_ended(app, task_b).await;

    let resumed = &cli.launches()[launches_before];
    assert_eq!(resumed.flag("--resume"), Some("s-handoff"));
    let said_after = cli.said();
    assert!(
        said_after.iter().any(|m| {
            m.contains("The owner handed their Work Chrome back (you asked: Enter 2FA code)")
                && m.contains(&format!("for task {}", task_b.get()))
        }),
        "{said_after:?}"
    );
    let history_b = app.state.tasks().history_of(task_b).await.unwrap();
    assert!(
        history_b
            .iter()
            .any(|h| h.text == "Picked up again after the owner handed the browser back"),
        "{history_b:?}"
    );
    let main_events_after = db.events().waiting(RoomId::MAIN, 50).await.unwrap();
    assert!(
        main_events_after.iter().all(|e| e.kind != "browser"),
        "Main room should not receive a browser wake for Chrome worker handback: {main_events_after:?}"
    );
    let after_resume = app.state.tasks().detail(task_b).await.unwrap().unwrap();
    assert_ne!(
        after_resume.task.status,
        opensecond_api::tasks::TaskStatus::Todo,
        "resumed worker left Todo"
    );
}
