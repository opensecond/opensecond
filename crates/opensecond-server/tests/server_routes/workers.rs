//! The assistant's workers: a task's worker started on the scripted CLI with the worker
//! endpoint and its token, its stream kept and read back as `w-<task>`, its tools on the
//! worker endpoint (`POST /mcp/worker`), and the state's `working`.

use std::sync::Arc;
use std::time::Duration;

use opensecond_core::task::Status;
use opensecond_durable::{DurableError, FenceToken, LeaseConfig, LeaseError};
use opensecond_server::services::workers::WorkerError;
use serde_json::json;

use crate::common::{Call, text};
use crate::fake_cli::{FakeCli, init, is_user};
use crate::worker_common::{
    WORKER, answering_cli, assistant_task, until_ended, worker_app, worker_rpc, worker_tool,
};

#[tokio::test]
async fn a_worker_runs_its_task_on_the_worker_endpoint_and_its_stream_is_its_transcript() {
    let cli = answering_cli("Read it all; nothing left.");
    let app = worker_app(&cli).await;
    let task = assistant_task(&app, "the parser review", false).await;
    app.state.tasks().start_worker(task).await.unwrap();
    until_ended(&app, task).await;

    let launch = &cli.launches()[0];
    let mcp = launch.flag("--mcp-config").unwrap();
    assert!(mcp.contains(WORKER), "{mcp}");
    assert!(
        mcp.contains("${OPENSECOND_MCP_TOKEN}"),
        "the token stays off the command line"
    );
    let token = launch
        .var("OPENSECOND_MCP_TOKEN")
        .expect("OPENSECOND_MCP_TOKEN env var");
    assert!(!token.is_empty(), "worker token must be non-empty");
    assert!(
        launch.args.iter().all(|a| !a.contains(token)),
        "the token stays off the command line"
    );
    assert_eq!(launch.flag("--permission-mode"), Some("bypassPermissions"));
    assert!(
        launch.args.iter().any(|a| a == "Bash(git push:*)"),
        "outward commands are refused: {:?}",
        launch.args
    );
    let brief = &cli.said()[0];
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
    assert!(
        brief.contains("Do the parser review end to end."),
        "{brief}"
    );

    // It ended without task_done: the owner is asked whether to try again, Main hears it.
    let issue = app.state.tasks().issue(task).await.unwrap().unwrap();
    assert_eq!(issue.status, opensecond_api::tasks::TaskStatus::Waiting);
    let history = app.state.tasks().history_of(task).await.unwrap();
    assert!(history.iter().any(|h| h.text == "A worker started on it"));
    assert!(
        history
            .iter()
            .any(|h| h.text == "Stopped without finishing: Read it all; nothing left."),
        "{history:?}"
    );

    // Its steps, read back from its own stream, as the session w-<task>.
    let session = app.sign_in().await;
    let answer = app
        .call(
            Call::get(&format!("/api/runner/sessions/w-{}/transcript", task.get())).token(&session),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let body = answer.json();
    assert_eq!(body["session"]["id"], format!("w-{}", task.get()));
    assert_eq!(body["session"]["running"], false);
    let kinds: Vec<&str> = body["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["text", "tool", "end"]);
    assert_eq!(body["events"][1]["doing"], "Running: ls");
}

#[tokio::test]
pub(crate) async fn the_worker_endpoint_serves_a_worker_s_own_task_tools() {
    let app = worker_app(&answering_cli("done")).await;
    let task = assistant_task(&app, "the report", false).await;
    let other = assistant_task(&app, "something else", false).await;

    let refused = app
        .call(
            Call::post(WORKER)
                .header("authorization", "Bearer nope")
                .json(&json!({})),
        )
        .await;
    assert_eq!(refused.status, 401);

    let list = worker_rpc(&app, task, "tools/list", json!({})).await;
    let names: Vec<String> = list.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    for name in [
        "task",
        "task_note",
        "task_ask",
        "task_findings",
        "task_runner",
        "task_done",
        "recall",
    ] {
        assert!(names.iter().any(|n| n == name), "{name}: {names:?}");
    }
    assert!(
        !names.iter().any(|n| n == "ultra_plan"),
        "not an ultra task"
    );
    assert!(
        !names.iter().any(|n| n == "task_create"),
        "nothing that acts beyond its task"
    );

    let noted = worker_tool(
        &app,
        task,
        "task_note",
        json!({ "text": "Read the numbers." }),
    )
    .await;
    assert_eq!(text(&noted), format!("Noted on {}.", task.key()));
    let elsewhere = worker_tool(
        &app,
        task,
        "task_note",
        json!({ "text": "x", "task_id": other.get() }),
    )
    .await;
    assert!(
        text(&elsewhere).starts_with("Not noted:"),
        "{}",
        text(&elsewhere)
    );

    let runner = worker_tool(
        &app,
        task,
        "task_runner",
        json!({ "unit": "render-1.service" }),
    )
    .await;
    assert_eq!(
        text(&runner),
        format!(
            "{} runs on render-1: it shows Running while the unit is active.",
            task.key()
        )
    );
    let detail = app.state.tasks().detail(task).await.unwrap().unwrap();
    assert!(
        detail
            .history
            .iter()
            .any(|h| h.text == "Runs in the background as render-1"),
        "{:?}",
        detail.history
    );
    let bad = worker_tool(&app, task, "task_runner", json!({ "unit": "a b" })).await;
    assert_eq!(bad.is_error, Some(true));

    let mine = worker_tool(&app, task, "task", json!({})).await;
    assert!(text(&mine).contains("the report"));

    let done = worker_tool(
        &app,
        task,
        "task_done",
        json!({ "summary": "Sent the report." }),
    )
    .await;
    assert_eq!(text(&done), "Done.");
    assert_eq!(
        app.state.tasks().status_of(task).await.unwrap(),
        Some(Status::Done)
    );
}

#[tokio::test]
async fn the_state_shows_the_work_in_flight_waiting_first() {
    let app = worker_app(&answering_cli("done")).await;
    let queued = assistant_task(&app, "a queued job", false).await;
    let asking = assistant_task(&app, "a job that asks", false).await;
    worker_tool(
        &app,
        asking,
        "task_ask",
        json!({ "action": "Pick a name", "question": "Which name?", "options": ["Alpha", "Beta"] }),
    )
    .await;
    let session = app.sign_in().await;
    let state = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(state.status, 200, "{}", state.text);
    let working = state.json()["working"].clone();
    let rows = working.as_array().unwrap();
    assert_eq!(rows[0]["task"], asking.get(), "{working}");
    assert_eq!(rows[0]["state"], "waiting");
    assert_eq!(rows[0]["action"], "Pick a name");
    assert_eq!(rows[0]["options"], json!(["Alpha", "Beta"]));
    assert!(
        rows.iter()
            .any(|r| r["task"] == queued.get() && r["state"] == "queued"),
        "{working}"
    );
    assert_eq!(state.json()["agentsNow"], json!([]));
}

#[tokio::test]
pub(crate) async fn the_worker_endpoint_reads_its_messages_as_the_room_s_does() {
    let app = worker_app(&answering_cli("done")).await;
    let task = assistant_task(&app, "a job", false).await;
    let token = app.issue_worker_token(task).await;
    let bearer = format!("Bearer {}", token.as_str());
    let notified = app
        .call(
            Call::post(WORKER)
                .header("authorization", &bearer)
                .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
        )
        .await;
    assert_eq!(notified.status, 202);
    let garbled = app
        .call(
            Call::post(WORKER)
                .header("authorization", &bearer)
                .raw("{ not json"),
        )
        .await;
    assert_eq!(garbled.status, 400);
    let huge = json!({ "jsonrpc": "2.0", "id": 1, "method": "x".repeat(3 * 1024 * 1024) });
    let big = app
        .call(
            Call::post(WORKER)
                .header("authorization", &bearer)
                .json(&huge),
        )
        .await;
    assert_eq!(big.status, 413);
}

/// A CLI that opens its session and then works on, never answering.
fn busy_cli() -> Arc<FakeCli> {
    FakeCli::new(|_, line| {
        if is_user(line) {
            vec![init("s-busy")]
        } else {
            Vec::new()
        }
    })
}

#[tokio::test]
async fn two_starts_of_one_task_at_once_spawn_one_worker() {
    let cli = busy_cli();
    let app = worker_app(&cli).await;
    let task = assistant_task(&app, "the importer", false).await;
    let workers = app.state.workers();
    let (first, second) = tokio::join!(workers.start(task, None), workers.start(task, None));
    first.unwrap();
    second.unwrap();
    assert_eq!(cli.launches().len(), 1, "exactly one CLI started");
    assert!(workers.is_running(task));
    workers.close_all(Duration::from_secs(5)).await;
}

#[tokio::test]
async fn closing_the_workers_stops_each_one_and_waits_for_it() {
    let cli = busy_cli();
    let app = worker_app(&cli).await;
    let one = assistant_task(&app, "the importer", false).await;
    let two = assistant_task(&app, "the exporter", false).await;
    let workers = app.state.workers();
    workers.start(one, None).await.unwrap();
    workers.start(two, None).await.unwrap();
    assert!(workers.is_running(one) && workers.is_running(two));

    workers.close_all(Duration::from_secs(5)).await;
    assert!(!workers.is_running(one) && !workers.is_running(two));
    assert_eq!(cli.stopped(), [0, 1], "each CLI was stopped");

    let three = assistant_task(&app, "the report", false).await;
    workers.start(three, None).await.unwrap();
    assert_eq!(cli.launches().len(), 2, "none starts once they are closed");
}

#[tokio::test]
async fn the_tick_gives_no_worker_to_a_task_a_runner_session_works_on() {
    let cli = answering_cli("Done.");
    let app = worker_app(&cli).await;
    let workers = app.state.workers();
    let linked = assistant_task(&app, "the build", false).await;
    let starting = assistant_task(&app, "the import", false).await;
    let plain = assistant_task(&app, "the review", false).await;

    // Just made: the tick waits, as a session for it may be on its way.
    workers.tick().await.unwrap();
    assert!(cli.launches().is_empty(), "a new task waits a moment");

    // One task gets its session's link, another has a session being started for it.
    app.state
        .tasks()
        .link_session(&[linked], "r-1a2b3c4d", "pc")
        .await
        .unwrap();
    let mark = app.state.runners().starting_for(starting);
    app.advance_minutes(2);
    workers.tick().await.unwrap();
    until_ended(&app, plain).await;
    assert_eq!(cli.launches().len(), 1, "only the task no session works on");
    assert!(!workers.is_running(linked) && !workers.is_running(starting));
    let brief = &cli.said()[0];
    assert!(brief.contains("Do the review end to end."), "{brief}");
    for task in [linked, starting] {
        let issue = app.state.tasks().issue(task).await.unwrap().unwrap();
        assert_eq!(issue.status, opensecond_api::tasks::TaskStatus::Todo);
    }

    // The session didn't open after all: the next tick takes the task.
    drop(mark);
    workers.tick().await.unwrap();
    until_ended(&app, starting).await;
    assert_eq!(cli.launches().len(), 2);
    assert!(!workers.is_running(linked));
}

#[tokio::test]
async fn a_worker_never_starts_beside_a_runner_session() {
    // One task, one live session (ADR 0044): the session linked to the task holds it, so an
    // explicit start is refused instead of putting a second agent on the same work.
    let cli = answering_cli("A runner session already works on this; I changed nothing.");
    let app = worker_app(&cli).await;
    let task = assistant_task(&app, "the deploy notes", false).await;
    app.state
        .tasks()
        .link_session(&[task], "r-5e6f7a8b", "pc")
        .await
        .unwrap();
    let refused = app.state.tasks().start_worker(task).await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("worked by a runner session: send to that session instead"),
        "{refused}"
    );
    assert!(cli.launches().is_empty(), "no second agent on the task");
    assert!(!app.state.workers().is_running(task));

    let issue = app.state.tasks().issue(task).await.unwrap().unwrap();
    assert_ne!(
        issue.status,
        opensecond_api::tasks::TaskStatus::Waiting,
        "no Try again? card"
    );
    let history = app.state.tasks().history_of(task).await.unwrap();
    assert!(
        !history.iter().any(|h| h.text.contains("Try again?")),
        "{history:?}"
    );
}

#[tokio::test]
async fn stale_fence_from_superseded_worker_is_rejected_and_cannot_clobber_reclaimed_task() {
    let app = worker_app(&answering_cli("done")).await;
    let task = assistant_task(&app, "fenced deploy", false).await;
    let workers = app.state.workers();

    workers
        .set_lease_config(LeaseConfig {
            ttl_secs: 60,
            max_ttl_secs: 300,
        })
        .unwrap();

    // Worker A acquires fence 1.
    let claim_a = workers.claim_fence(task, "worker-a").unwrap();
    assert_eq!(claim_a.fence, FenceToken::new(1));
    assert_eq!(workers.active_fence(task), Some(FenceToken::new(1)));

    // Concurrent unexpired claim by Worker B is rejected while Worker A's lease is active.
    assert!(matches!(
        workers.claim_fence(task, "worker-b"),
        Err(DurableError::Lease(LeaseError::AlreadyLeased { .. }))
    ));

    // Advance clock past Worker A's 60s lease TTL and reclaim via opensecond_durable::reconcile.
    app.advance_minutes(2);
    assert_eq!(workers.reclaim_expired_claims().unwrap(), 1);

    // Worker B acquires fence 2.
    let claim_b = workers.claim_fence(task, "worker-b").unwrap();
    assert_eq!(claim_b.fence, FenceToken::new(2));
    assert_eq!(workers.active_fence(task), Some(FenceToken::new(2)));

    // Superseded Worker A (fence 1) cannot renew, append notes, or complete the task.
    assert_eq!(
        workers.renew_claim(&claim_a),
        Err(LeaseError::StaleFence {
            presented: FenceToken::new(1),
            current: FenceToken::new(2),
        })
    );
    assert!(matches!(
        workers.apply_fenced_note(&claim_a, "zombie overwrite").await,
        Err(WorkerError::StaleFence(LeaseError::StaleFence {
            presented,
            current,
        })) if presented == FenceToken::new(1) && current == FenceToken::new(2)
    ));
    assert!(matches!(
        workers.complete_fenced(&claim_a, "zombie completion").await,
        Err(WorkerError::StaleFence(LeaseError::StaleFence {
            presented,
            current,
        })) if presented == FenceToken::new(1) && current == FenceToken::new(2)
    ));

    let history = app.state.tasks().history_of(task).await.unwrap();
    assert!(
        !history
            .iter()
            .any(|h| h.text.contains("zombie overwrite") || h.text.contains("zombie completion")),
        "stale worker mutated history: {history:?}"
    );
    assert_eq!(workers.active_fence(task), Some(FenceToken::new(2)));

    // Current holder Worker B (fence 2) renews, writes notes, and completes cleanly.
    workers.renew_claim(&claim_b).unwrap();
    workers
        .apply_fenced_note(&claim_b, "legitimate progress")
        .await
        .unwrap();
    workers
        .complete_fenced(&claim_b, "legitimate done")
        .await
        .unwrap();

    let history = app.state.tasks().history_of(task).await.unwrap();
    assert!(history.iter().any(|h| h.text == "legitimate progress"));
    assert!(history.iter().any(|h| h.text == "legitimate done"));
    assert!(
        !history
            .iter()
            .any(|h| h.text.contains("zombie overwrite") || h.text.contains("zombie completion")),
        "{history:?}"
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "exercises 403/409 gate statuses across /mcp/runner, /mcp/worker, and /mcp/hut"
)]
pub(crate) async fn mcp_runner_worker_and_hut_enforce_gate_statuses() {
    use crate::common::TestApp;
    use opensecond_api::paths;
    use opensecond_core::agents::AgentId;
    use opensecond_core::execution::{
        EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
    };
    use opensecond_core::task::Who;
    use opensecond_db::{Database, NewTask};

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });

    assert_eq!(
        app.call(Call::post(paths::AGENTS).token(&session).json(&json!({
            "id": "gate-bot",
            "name": "Gate Bot",
            "principal": "owner",
            "createDmRoom": false
        })))
        .await
        .status,
        200
    );
    let agent_id = AgentId::parse("gate-bot").unwrap();
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Gate status check".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();
    let thread_room = db.rooms().of_task(task.id).await.unwrap().unwrap().id;
    let sid = "r-deadbeef00112233";

    let runner_tok = app
        .state
        .execution_tokens()
        .issue(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: opensecond_core::SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: Some(thread_room),
                run_id: None,
                session_id: Some(sid.to_owned()),
                runtime_kind: RuntimeKind::CodingRunner,
                policy: ExecutionPolicy::Coding,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: thread_room,
                    agent_id: agent_id.clone(),
                },
                fence_token: 1,
                delegation: None,
            },
            EndpointKind::Runner,
            Some(task.id),
            Some("box".to_owned()),
            None,
        )
        .await
        .unwrap();
    let worker_tok = app
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: opensecond_core::SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: Some(thread_room),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::GuardedWorker,
                policy: ExecutionPolicy::Guarded,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: thread_room,
                    agent_id: agent_id.clone(),
                },
                fence_token: 1,
                delegation: None,
            },
            EndpointKind::Worker,
            Some(task.id),
            None,
        )
        .unwrap();
    let hut_tok = app
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: opensecond_core::SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: Some(thread_room),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: thread_room,
                    agent_id: agent_id.clone(),
                },
                fence_token: 1,
                delegation: None,
            },
            EndpointKind::Hut,
            Some(task.id),
            Some("box".to_owned()),
        )
        .unwrap();

    // /mcp/runner 403 on missing session header.
    assert_eq!(
        app.call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {}", runner_tok.as_str()))
                .json(&ping),
        )
        .await
        .status,
        403
    );

    // Disable agent -> 403 on /mcp/worker and /mcp/hut.
    let mut agent = db.agents().get(&agent_id).await.unwrap().unwrap();
    agent.enabled = false;
    db.agents().update(&agent, app.clock_now()).await.unwrap();
    assert_eq!(
        app.call(
            Call::post(paths::MCP_WORKER)
                .header("authorization", &format!("Bearer {}", worker_tok.as_str()))
                .json(&ping),
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &format!("Bearer {}", hut_tok.as_str()))
                .json(&ping),
        )
        .await
        .status,
        403
    );

    // Re-enable agent and bump DB fence -> 409 on /mcp/runner and /mcp/hut.
    agent.enabled = true;
    db.agents().update(&agent, app.clock_now()).await.unwrap();
    db.tasks().bump_fence_token_for_task(task.id).await.unwrap();
    assert_eq!(
        app.call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {}", runner_tok.as_str()))
                .header("x-opensecond-session", sid)
                .header("x-opensecond-thread", &thread_room.get().to_string())
                .json(&ping),
        )
        .await
        .status,
        409
    );
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &format!("Bearer {}", hut_tok.as_str()))
                .json(&ping),
        )
        .await
        .status,
        409
    );
}
