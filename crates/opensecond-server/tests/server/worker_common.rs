//! Shared worker runtime helpers for task-worker integration tests.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::sync::Arc;
use std::time::Duration;

use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_core::task::{Owner, TaskChange, TaskId, Who};
use opensecond_db::NewTask;
use opensecond_server::app::{Dependencies, WorkerSetup};
use opensecond_server::config::AuthMode;
use opensecond_server::services::claude::worker::WorkerConfig;
use opensecond_server::services::workers::WorkerRuntime;
use serde_json::{Value, json};

use crate::common::{Answer, Call, TestApp};
use crate::fake_cli::{FakeCli, init, is_user, result, step};

/// The worker endpoint's path.
pub(crate) const WORKER: &str = opensecond_api::paths::MCP_WORKER;

/// How the tests run workers.
pub(crate) fn worker_config() -> WorkerConfig {
    WorkerConfig {
        command: "agent-cli".into(),
        args: Vec::new(),
        model: Some("a-model".to_owned()),
        permission_mode: None,
        accounts: Vec::new(),
        mcp_url: format!("http://127.0.0.1:18990{WORKER}"),
        gate_url: format!(
            "http://127.0.0.1:18990{}",
            opensecond_api::paths::ULTRA_GATE
        ),
        workdir: Some("/work".into()),
        provider: None,
    }
}

/// An app whose workers run on `cli`.
pub(crate) async fn worker_app(cli: &Arc<FakeCli>) -> TestApp {
    let spawner = Arc::clone(cli);
    TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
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

/// A CLI that answers a worker's brief with its session, a step and its answer.
pub(crate) fn answering_cli(answer: &'static str) -> Arc<FakeCli> {
    FakeCli::new(move |_, line| {
        if is_user(line) {
            vec![
                init("s-77"),
                step("Reading the code.", "Bash"),
                result(answer),
            ]
        } else {
            Vec::new()
        }
    })
}

/// An assistant's task with a brief; `ultra` turns ultra mode on.
pub(crate) async fn assistant_task(app: &TestApp, title: &str, ultra: bool) -> TaskId {
    let new = NewTask {
        title: title.to_owned(),
        body: Some(format!("Do {title} end to end.")),
        owner: Some(Owner::Assistant),
        ..NewTask::default()
    };
    let task = app.state.tasks().create(new, Who::Assistant).await.unwrap();
    if ultra {
        let change = TaskChange {
            ultra: Some(true),
            ..TaskChange::default()
        };
        app.state
            .tasks()
            .update(task.id, change, Who::Assistant, None)
            .await
            .unwrap();
    }
    task.id
}

/// Waits (polling) until the task's worker isn't running.
pub(crate) async fn until_ended(app: &TestApp, task: TaskId) {
    for _ in 0..500 {
        if !app.state.workers().is_running(task) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the worker didn't end");
}

/// A JSON-RPC request to the worker endpoint as `task`'s worker.
pub(crate) async fn worker_rpc(app: &TestApp, task: TaskId, method: &str, params: Value) -> Answer {
    let token = app.issue_worker_token(task).await;
    let body = json!({ "jsonrpc": "2.0", "id": 9, "method": method, "params": params });
    app.call(
        Call::post(WORKER)
            .header("authorization", &format!("Bearer {}", token.as_str()))
            .json(&body),
    )
    .await
}

/// `tools/call` of `name` as `task`'s worker: its result.
pub(crate) async fn worker_tool(
    app: &TestApp,
    task: TaskId,
    name: &str,
    arguments: Value,
) -> CallToolResult {
    let answer = worker_rpc(
        app,
        task,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let reply: RpcResponse = answer.read_as();
    serde_json::from_value(reply.result.unwrap()).unwrap()
}
