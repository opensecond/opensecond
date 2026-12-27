//! End-to-end integration tests for `opensecond-plugin-focus` (`ADR 0042` Phase 1) in a
//! standalone test binary so `tests/server` and `tests/server_routes` unwind tables remain small.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-step Focus workflows concisely"
)]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::mcp::{CallToolResult, InitializeResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginLiveEvent, PluginsPage};
use opensecond_core::task::plan::{NewStep, StepState};
use opensecond_core::task::{Owner, Status, TaskChange, Who};
use opensecond_core::{DeviceDetails, ManualClock, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl, NewTask};
use opensecond_plugin_focus::dto::{
    FocusRoomStateResponse, FocusSummaryResponse, FocusSweepResponse,
};
use opensecond_plugin_focus::semantic::{
    ExtractionError, ExtractionInput, StructuredTurnExtractor,
};
use opensecond_plugin_sdk::{SignalEvent, SignalUrgency};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::{builtin_plugins, builtin_plugins_with};
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::Notify;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct RecordingAssistant {
    prompts: Mutex<Vec<String>>,
    notify: Notify,
}

impl RecordingAssistant {
    fn prompts(&self) -> Vec<String> {
        self.prompts.lock().unwrap().clone()
    }
}

impl Assistant for RecordingAssistant {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            self.prompts.lock().unwrap().push(turn.prompt.clone());
            live.doing("Focusing");
            self.notify.notify_waiters();
            Ok(Some("Acknowledged turn cleanly.".to_owned()))
        })
    }
}

/// A stand-in structured model: a fixed JSON answer per owner message.
#[derive(Debug, Default)]
struct ScriptedExtractor {
    answers: Vec<(&'static str, Value)>,
}

impl StructuredTurnExtractor for ScriptedExtractor {
    fn extract<'a>(
        &'a self,
        input: &'a ExtractionInput,
    ) -> BoxFuture<'a, Result<String, ExtractionError>> {
        let answer = self
            .answers
            .iter()
            .find(|(turn, _)| *turn == input.turn_text)
            .map(|(_, json)| json.to_string())
            .ok_or_else(|| ExtractionError::Unavailable("no scripted answer".to_owned()));
        Box::pin(async move { answer })
    }
}

async fn setup_app_in(
    dir: &TempDir,
    clock: Arc<ManualClock>,
    assistant: Arc<RecordingAssistant>,
) -> AppState {
    setup_app_with(dir, clock, assistant, builtin_plugins()).await
}

async fn setup_app_with(
    dir: &TempDir,
    clock: Arc<ManualClock>,
    assistant: Arc<RecordingAssistant>,
    plugins: Vec<Arc<dyn opensecond_plugin_sdk::OpenSecondPlugin>>,
) -> AppState {
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        assistant,
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins,
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    state
}

async fn setup_app() -> (TempDir, Arc<ManualClock>, Arc<RecordingAssistant>, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(Timestamp::now()));
    let assistant = Arc::new(RecordingAssistant::default());
    let state = setup_app_in(&dir, Arc::clone(&clock), Arc::clone(&assistant)).await;
    (dir, clock, assistant, state)
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("focus-test-desktop"),
            Some("Test"),
            Some("focus-device-1"),
        ))
        .await
        .unwrap();
    format!("Bearer {}", session.tokens.access.as_str())
}

async fn send_req(router: &Router, req: Request<Body>) -> (u16, String) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn post_json(router: &Router, path: &str, bearer: &str, body: Value) -> (u16, String) {
    send_req(
        router,
        Request::post(path)
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn get_json(router: &Router, path: &str, bearer: &str) -> (u16, String) {
    send_req(
        router,
        Request::get(path)
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

async fn mcp_call(
    router: &Router,
    agent_bearer: &str,
    id: u64,
    method: &str,
    params: Value,
) -> Value {
    let (status, body) = send_req(
        router,
        Request::post(paths::MCP_ROOM)
            .header("authorization", agent_bearer)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(Body::from(
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": method,
                    "params": params,
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "mcp {method} returned {status}: {body}");
    let rpc: RpcResponse = serde_json::from_str(&body).unwrap();
    assert!(
        rpc.result.is_some(),
        "expected result on {method}, got error {:?}",
        rpc.error
    );
    rpc.result.unwrap()
}

async fn wait_for_sse_plugin_event(sse_body: &mut Body, expected_topic: &str) -> PluginLiveEvent {
    let mut buffer = String::new();
    let res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            while let Some(end) = buffer.find("\n\n") {
                let block: String = buffer.drain(..end + 2).collect();
                let mut evt_name: Option<String> = None;
                let mut data_lines: Vec<String> = Vec::new();
                for line in block.lines() {
                    if let Some(ev) = line.strip_prefix("event: ") {
                        evt_name = Some(ev.to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data_lines.push(d.to_owned());
                    }
                }
                if evt_name.as_deref() == Some(opensecond_api::plugins::PLUGIN_EVENT) {
                    let parsed: PluginLiveEvent =
                        serde_json::from_str(&data_lines.join("\n")).unwrap();
                    if parsed.plugin_id == "focus" && parsed.topic == expected_topic {
                        return parsed;
                    }
                }
            }
            let frame = sse_body.frame().await.unwrap().unwrap();
            if let Ok(chunk) = frame.into_data() {
                buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    })
    .await;
    assert!(
        res.is_ok(),
        "timed out waiting for focus SSE plugin_event '{expected_topic}'"
    );
    res.unwrap()
}

#[tokio::test]
async fn focus_plugin_persists_stack_and_dag_across_server_reloads() {
    let (dir, clock, assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    // GET /api/plugins lists focus plugin with 4 UI slots and healthy status.
    let (plugins_status, plugins_body) = get_json(&router, paths::PLUGINS, &bearer).await;
    assert_eq!(plugins_status, 200);
    let page: PluginsPage = serde_json::from_str(&plugins_body).unwrap();
    let focus = page
        .plugins
        .iter()
        .find(|p| p.id == "focus")
        .expect("focus built-in plugin registered");
    assert!(focus.enabled);
    assert_eq!(focus.route_prefix.as_deref(), Some("/api/plugins/focus"));
    assert_eq!(focus.ui_slots.len(), 4);
    assert_eq!(focus.health.status, PluginHealthStatus::Healthy);

    // Create base frame, add steps + precedence edge, then push urgent frame.
    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 1,
            "action": "create",
            "frameId": "rel-v2",
            "title": "Release v2",
            "summary": "Ship v2 API gateway",
            "pinned": true,
            "push": true
        }),
    )
    .await;
    assert_eq!(st, 200);

    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/steps",
        &bearer,
        json!({
            "roomId": 1,
            "action": "add",
            "frameId": "rel-v2",
            "stepId": "s-build",
            "title": "Build artifact"
        }),
    )
    .await;
    assert_eq!(st, 200);

    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/steps",
        &bearer,
        json!({
            "roomId": 1,
            "action": "add",
            "frameId": "rel-v2",
            "stepId": "s-tag",
            "title": "Tag release"
        }),
    )
    .await;
    assert_eq!(st, 200);

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/edges",
        &bearer,
        json!({
            "roomId": 1,
            "kind": "precedence",
            "fromKind": "step",
            "fromId": "s-build",
            "toKind": "step",
            "toId": "s-tag"
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 1,
            "action": "create",
            "frameId": "hotfix",
            "title": "Hotfix Cache",
            "push": true
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");

    state.plugins().shutdown(Duration::from_secs(2)).await;
    drop(router);
    drop(state);

    // Reload against the same SQLite database file and verify complete state recovery.
    let reloaded = setup_app_in(&dir, clock, assistant).await;
    let reloaded_bearer = sign_in_bearer(&reloaded).await;
    let reloaded_router = opensecond_server::app::router(reloaded.clone(), Duration::from_secs(10));

    let (st, state_body) = get_json(
        &reloaded_router,
        "/api/plugins/focus/state?room=1",
        &reloaded_bearer,
    )
    .await;
    assert_eq!(st, 200);
    let view: FocusRoomStateResponse = serde_json::from_str(&state_body).unwrap();
    assert_eq!(view.active_frame_id.as_deref(), Some("hotfix"));
    assert_eq!(view.stack, vec!["rel-v2", "hotfix"]);
    assert_eq!(view.return_stack.len(), 1);
    assert_eq!(view.return_stack[0].frame_id, "rel-v2");
    assert_eq!(view.edges.len(), 1);
    let tag_step = view.steps.iter().find(|s| s.id == "s-tag").unwrap();
    assert!(!tag_step.ready);
    assert_eq!(tag_step.blocked_by, vec!["step:s-build"]);
}

#[tokio::test]
async fn before_turn_context_injects_mckp_focus_and_skips_empty_rooms() {
    let (_dir, _clock, assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    // Room with no Focus frames produces zero prompt injection.
    state
        .talk()
        .talk(RoomId::MAIN, "Hello there".to_owned(), None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;
    let first_prompts = assistant.prompts();
    assert_eq!(first_prompts.len(), 1);
    assert!(!first_prompts[0].contains("[Plugin Context]"));

    // Create base + active interruption frames + steps, then run a turn.
    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 1,
            "action": "create",
            "frameId": "rel-v2",
            "title": "Release v2",
            "summary": "Ship API gateway and release notes",
            "pinned": true,
            "push": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 1,
            "action": "create",
            "frameId": "hotfix",
            "title": "Hotfix Cache Timeout",
            "summary": "Fix p99 timeout in Redis pool",
            "push": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/steps",
        &bearer,
        json!({
            "roomId": 1,
            "action": "add",
            "frameId": "hotfix",
            "stepId": "patch-pool",
            "title": "Increase pool idle timeout",
            "status": "doing"
        }),
    )
    .await;
    assert_eq!(st, 200);

    state
        .talk()
        .talk(
            RoomId::MAIN,
            "Where are we with the hotfix cache timeout?".to_owned(),
            None,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let prompts = assistant.prompts();
    assert_eq!(prompts.len(), 2);
    let p = &prompts[1];
    assert!(p.starts_with("[Plugin Context]"), "{p}");
    assert!(p.contains("(focus:focus-room-1)"), "{p}");
    assert!(
        p.contains("Active Focus: Hotfix Cache Timeout [hotfix]"),
        "{p}"
    );
    assert!(p.contains("Return stack: Release v2"), "{p}");
    assert!(p.contains("Increase pool idle timeout"), "{p}");
}

#[tokio::test]
async fn after_turn_routes_sticky_crp_and_streams_sse_plugin_events() {
    let extractor = ScriptedExtractor {
        answers: vec![
            (
                "Deploy API gateway canary rate limiter config now",
                json!({
                    "speech_act": "continue_active",
                    "confidence": 0.9,
                    "frame_scores": { "gateway": 0.92 },
                }),
            ),
            (
                "By the way, review Q4 travel budget spreadsheet receipt totals",
                json!({
                    "speech_act": "new_workstream",
                    "confidence": 0.7,
                    "frame_scores": { "gateway": 0.05 },
                    "synthesized_title": "Q4 travel budget review",
                    "goal_summary": "Check the Q4 travel budget receipt totals.",
                    "steps": ["Collect receipts", "Reconcile totals"],
                }),
            ),
            (
                "yes please",
                json!({ "speech_act": "chitchat_ack", "confidence": 0.97 }),
            ),
            (
                "gateway cache",
                json!({
                    "speech_act": "resume_frame",
                    "confidence": 0.62,
                    "target_frame_id": "alpha-cache",
                    "frame_scores": { "alpha-cache": 0.6, "beta-cache": 0.6 },
                }),
            ),
        ],
    };
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(Timestamp::now()));
    let assistant = Arc::new(RecordingAssistant::default());
    let state = setup_app_with(
        &dir,
        clock,
        Arc::clone(&assistant),
        builtin_plugins_with(Some(Arc::new(extractor))),
    )
    .await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let sse_resp = router
        .clone()
        .oneshot(
            Request::get("/api/live?room=1&v=3")
                .header("authorization", &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let mut sse_body = sse_resp.into_body();

    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 1,
            "action": "create",
            "frameId": "gateway",
            "title": "API Gateway Rollout",
            "summary": "Deploy API gateway canary and rate limiter config",
            "push": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let created_evt = wait_for_sse_plugin_event(&mut sse_body, "stack_updated").await;
    assert_eq!(created_evt.payload["activeFrameId"], "gateway");

    // 1) On-topic turn attaches to active frame -> emits stack_updated (attach).
    state
        .talk()
        .talk(
            RoomId::MAIN,
            "Deploy API gateway canary rate limiter config now".to_owned(),
            None,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let attach_evt = wait_for_sse_plugin_event(&mut sse_body, "stack_updated").await;
    assert_eq!(attach_evt.payload["decision"], "attach");
    assert_eq!(attach_evt.payload["frameId"], "gateway");

    // 2) Off-topic tangent turn creates provisional candidate without replacing active focus.
    state
        .talk()
        .talk(
            RoomId::MAIN,
            "By the way, review Q4 travel budget spreadsheet receipt totals".to_owned(),
            None,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let cand_evt = wait_for_sse_plugin_event(&mut sse_body, "candidate_created").await;
    assert_eq!(cand_evt.payload["decision"], "create_candidate");
    assert_eq!(cand_evt.payload["activeFrameId"], "gateway");
    assert_eq!(cand_evt.payload["mode"], "llm_structured");

    let (_, body) = get_json(&router, "/api/plugins/focus/state?room=1", &bearer).await;
    let view: FocusRoomStateResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(view.candidates.len(), 1);
    assert_eq!(
        view.candidates[0].provisional_title,
        "Q4 travel budget review"
    );
    assert_eq!(view.candidates[0].steps.len(), 2);
    assert_eq!(view.extraction.label, "Your own model");

    // An acknowledgement abstains: nothing on the stack or the candidate list changes.
    state
        .talk()
        .talk(RoomId::MAIN, "yes please".to_owned(), None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;
    let ack_evt = wait_for_sse_plugin_event(&mut sse_body, "abstained").await;
    assert_eq!(ack_evt.payload["roomId"], 1);
    assert!(
        ack_evt.payload["reason"]
            .as_str()
            .unwrap()
            .contains("chitchat_ack")
    );
    let (_, after_body) = get_json(&router, "/api/plugins/focus/state?room=1", &bearer).await;
    let after: FocusRoomStateResponse = serde_json::from_str(&after_body).unwrap();
    assert_eq!(after.frames.len(), view.frames.len());
    assert_eq!(after.candidates.len(), 1);
    assert_eq!(after.active_frame_id.as_deref(), Some("gateway"));

    // 3) Ambiguous tie between two competing frames -> emits `abstained` (on room 2).
    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 2,
            "action": "create",
            "frameId": "alpha-cache",
            "title": "Alpha Gateway Cache",
            "keywords": ["alpha", "gateway", "cache"],
            "push": false
        }),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 2,
            "action": "create",
            "frameId": "beta-cache",
            "title": "Beta Gateway Cache",
            "keywords": ["beta", "gateway", "cache"],
            "push": false
        }),
    )
    .await;
    assert_eq!(st, 200);

    // Create room 2 in DB so TalkService can accept a turn in room 2.
    let url_rooms =
        Database::connect(&DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap())
            .await
            .unwrap();
    let r2 = url_rooms
        .rooms()
        .create("Room Two", Timestamp::now())
        .await
        .unwrap();
    assert_eq!(r2.id.get(), 2);
    url_rooms.close().await.unwrap();

    state
        .talk()
        .talk(r2.id, "gateway cache".to_owned(), None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let abstain_evt = wait_for_sse_plugin_event(&mut sse_body, "abstained").await;
    assert_eq!(abstain_evt.payload["decision"], "abstain");
    assert_eq!(abstain_evt.payload["roomId"], 2);
}

#[tokio::test]
async fn on_task_event_syncs_frames_and_dominance_dag_rollup() {
    let (dir, _clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let parent = state
        .tasks()
        .create(
            NewTask {
                title: "Ship Plugin Architecture".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap();
    let child = state
        .tasks()
        .create(
            NewTask {
                title: "Implement Focus Hooks".to_owned(),
                parent: Some(parent.id),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();

    // The child's thread room is where its plan becomes a frame.
    let db = Database::connect(&DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap())
        .await
        .unwrap();
    let thread = db
        .rooms()
        .create_thread(
            opensecond_db::NewThreadRoom {
                parent: RoomId::MAIN,
                task: child.id,
                anchor: None,
                name: "Implement Focus Hooks".to_owned(),
                project: None,
            },
            Timestamp::now(),
        )
        .await
        .unwrap();
    db.close().await.unwrap();

    state
        .tasks()
        .set_plan(
            child.id,
            vec![NewStep {
                title: "Wire hook bus".to_owned(),
                state: Some(StepState::Doing),
                note: None,
                link: None,
                steps: Vec::new(),
            }],
            None,
            Who::Assistant,
        )
        .await
        .unwrap();
    state
        .tasks()
        .done(child.id, "All verified", Who::Person)
        .await
        .unwrap();

    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    // The main room gains no placeholder task frames.
    let (st, main_body) = get_json(&router, "/api/plugins/focus/state?room=1", &bearer).await;
    assert_eq!(st, 200);
    let main_state: FocusRoomStateResponse = serde_json::from_str(&main_body).unwrap();
    assert!(main_state.frames.iter().all(|f| f.task_id.is_none()));

    let (st, state_body) = get_json(
        &router,
        &format!("/api/plugins/focus/state?room={}", thread.id.get()),
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let room_state: FocusRoomStateResponse = serde_json::from_str(&state_body).unwrap();

    let parent_room = state
        .rooms()
        .store()
        .of_task(parent.id)
        .await
        .unwrap()
        .expect("parent has thread room");
    let parent_fid = format!("thread-{}", parent_room.id.get());
    let child_fid = format!("thread-{}", thread.id.get());
    let parent_frame = room_state
        .frames
        .iter()
        .find(|f| f.id == parent_fid)
        .expect("parent task frame synced");
    let child_frame = room_state
        .frames
        .iter()
        .find(|f| f.id == child_fid)
        .expect("child thread frame synced");

    assert_eq!(child_frame.status, "completed");
    assert_eq!(child_frame.task_id, Some(child.id.get()));
    assert_eq!(child_frame.origin, "thread");
    let plan_steps: Vec<_> = room_state
        .steps
        .iter()
        .filter(|s| s.frame_id == child_fid)
        .collect();
    assert_eq!(plan_steps.len(), 1);
    assert_eq!(plan_steps[0].title, "Wire hook bus");
    assert!((child_frame.progress - 1.0).abs() < 1e-6);
    assert!((parent_frame.progress - 1.0).abs() < 1e-6);
    assert_eq!(parent_frame.descendant_count, 1);
    assert!(
        room_state
            .edges
            .iter()
            .any(|e| { e.kind == "dominance" && e.from_id == parent_fid && e.to_id == child_fid })
    );

    let (st, sum_body) = get_json(&router, "/api/plugins/focus/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: FocusSummaryResponse = serde_json::from_str(&sum_body).unwrap();
    assert!(summary.initialized);
    assert!(summary.task_syncs >= 4);
    assert!(
        summary
            .task_frontiers
            .iter()
            .any(|tf| tf.task_id == parent.id.get() && tf.frame_id == parent_fid)
    );
}

/// The frame ids of the task frames in `room`'s Focus state, with their plan step titles.
async fn task_frames_in(router: &Router, bearer: &str, room: RoomId) -> Vec<(String, Vec<String>)> {
    let (st, body) = get_json(
        router,
        &format!("/api/plugins/focus/state?room={}", room.get()),
        bearer,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let state: FocusRoomStateResponse = serde_json::from_str(&body).unwrap();
    state
        .frames
        .iter()
        .filter(|f| f.task_id.is_some())
        .map(|f| {
            let steps = state
                .steps
                .iter()
                .filter(|s| s.frame_id == f.id)
                .map(|s| s.title.clone())
                .collect();
            (f.id.clone(), steps)
        })
        .collect()
}

#[tokio::test]
async fn task_plans_sync_into_their_project_room_not_only_the_thread_or_main() {
    let (dir, _clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let now = Timestamp::now();
    let db = Database::connect(&DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap())
        .await
        .unwrap();
    let project = db
        .projects()
        .set(
            None,
            opensecond_core::task::board::ProjectChange {
                name: Some("Lantern".to_owned()),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    let project_room = db.rooms().create("Lantern", now).await.unwrap().id;
    assert!(
        db.rooms()
            .set_project(project_room, Some(project))
            .await
            .unwrap()
    );
    let threaded = state
        .tasks()
        .create(
            NewTask {
                title: "Split the task details".to_owned(),
                pid: Some(project),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    // Its thread sits under the project's room, as a runner session's task thread does.
    let thread = db
        .rooms()
        .create_thread(
            opensecond_db::NewThreadRoom {
                parent: project_room,
                task: threaded.id,
                anchor: None,
                name: "Split the task details".to_owned(),
                project: Some(project),
            },
            now,
        )
        .await
        .unwrap()
        .id;
    // A worker's task: in the project, no thread of its own.
    let unthreaded = state
        .tasks()
        .create(
            NewTask {
                title: "Measure the gallery".to_owned(),
                pid: Some(project),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    db.close().await.unwrap();

    for (task, title) in [(threaded.id, "Wire the split"), (unthreaded.id, "Time it")] {
        state
            .tasks()
            .set_plan(
                task,
                vec![NewStep {
                    title: title.to_owned(),
                    state: Some(StepState::Doing),
                    note: None,
                    link: None,
                    steps: Vec::new(),
                }],
                None,
                Who::Assistant,
            )
            .await
            .unwrap();
    }
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let unthreaded_room = state
        .rooms()
        .store()
        .of_task(unthreaded.id)
        .await
        .unwrap()
        .expect("task has thread room");
    let threaded_fid = format!("thread-{}", thread.get());
    let unthreaded_fid = format!("thread-{}", unthreaded_room.id.get());
    let in_project = task_frames_in(&router, &bearer, project_room).await;
    assert!(
        in_project.contains(&(threaded_fid.clone(), vec!["Wire the split".to_owned()])),
        "{in_project:?}"
    );
    assert!(
        in_project.contains(&(unthreaded_fid.clone(), vec!["Time it".to_owned()])),
        "{in_project:?}"
    );
    // The thread keeps its own frame; Main gets none.
    let in_thread = task_frames_in(&router, &bearer, thread).await;
    assert!(in_thread.iter().any(|(id, _)| *id == threaded_fid));
    assert!(in_thread.iter().all(|(id, _)| *id != unthreaded_fid));
    assert_eq!(
        task_frames_in(&router, &bearer, RoomId::MAIN).await,
        Vec::new()
    );
}

#[tokio::test]
async fn on_signal_event_scores_against_stack_and_handles_empty_rooms() {
    let (_dir, _clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    // Signal into room 2 (zero frames) must not fail or bloat.
    state.plugins().hooks().on_signal_event(SignalEvent {
        id: "sig-empty".to_owned(),
        source: "wake:note".to_owned(),
        kind: "note".to_owned(),
        room: Some(RoomId::new(2)),
        actor: None,
        timestamp: Timestamp::now(),
        urgency: SignalUrgency::Normal,
        summary: "Background ping with no focus frames".to_owned(),
        payload: json!({}),
    });

    // Seed an active frame in room 1, then deliver matching high-urgency signal.
    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 1,
            "action": "create",
            "frameId": "lat-bug",
            "title": "Redis Latency Spike",
            "summary": "Investigate p99 latency spikes in Redis cluster",
            "push": true
        }),
    )
    .await;
    assert_eq!(st, 200);

    state.plugins().hooks().on_signal_event(SignalEvent {
        id: "sig-redis".to_owned(),
        source: "messaging:important".to_owned(),
        kind: "important".to_owned(),
        room: Some(RoomId::MAIN),
        actor: Some("oncall".to_owned()),
        timestamp: Timestamp::now(),
        urgency: SignalUrgency::High,
        summary: "Redis cluster latency alert on p99".to_owned(),
        payload: json!({ "p99_ms": 940 }),
    });
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let (st, r2_body) = get_json(&router, "/api/plugins/focus/state?room=2", &bearer).await;
    assert_eq!(st, 200);
    let r2_state: FocusRoomStateResponse = serde_json::from_str(&r2_body).unwrap();
    assert_eq!(r2_state.recent_signals.len(), 1);
    assert_eq!(r2_state.recent_signals[0].top_frame_id, None);

    let (st, r1_body) = get_json(&router, "/api/plugins/focus/state?room=1", &bearer).await;
    assert_eq!(st, 200);
    let r1_state: FocusRoomStateResponse = serde_json::from_str(&r1_body).unwrap();
    assert_eq!(r1_state.recent_signals.len(), 1);
    assert_eq!(
        r1_state.recent_signals[0].top_frame_id.as_deref(),
        Some("lat-bug")
    );
    assert!(r1_state.recent_signals[0].top_affinity > 0.0);
}

#[tokio::test]
async fn focus_mcp_tools_execute_end_to_end_and_coexist_with_legacy_watch_tools() {
    let (_dir, _clock, _assistant, state) = setup_app().await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let agent_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: opensecond_core::SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: Some(RoomId::MAIN),
                run_id: None,
                session_id: None,
                runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                lane: opensecond_server::services::agent_turns::direct_dm_lane(
                    RoomId::MAIN,
                    opensecond_core::agents::AgentId::MAIN,
                ),
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let agent_bearer = format!("Bearer {}", agent_token.as_str());

    let init_val = mcp_call(&router, &agent_bearer, 1, "initialize", json!({})).await;
    let _: InitializeResult = serde_json::from_value(init_val).unwrap();

    let list_val = mcp_call(&router, &agent_bearer, 2, "tools/list", json!({})).await;
    let tools_list: ToolsList = serde_json::from_value(list_val).unwrap();
    let tool_names: BTreeSet<&str> = tools_list.tools.iter().map(|t| t.name.as_str()).collect();
    let more_desc = tools_list
        .tools
        .iter()
        .find(|t| t.name == "more_tools")
        .map_or_default(|t| t.description.as_str());
    for expected in ["focus_set", "focus_drop"] {
        assert!(
            tool_names.contains(expected),
            "missing eager tool {expected}"
        );
    }
    for expected in [
        "focus_stack_status",
        "focus_stack_push",
        "focus_stack_pop",
        "focus_frame_create",
        "focus_step_update",
        "focus_dag_link",
    ] {
        assert!(
            !tool_names.contains(expected),
            "{expected} should be lazy, not eager"
        );
        assert!(
            more_desc
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|tok| tok == expected),
            "missing lazy tool {expected} from more_tools: {more_desc}"
        );
    }

    // Create base frame + two steps + precedence link + cycle rejection.
    let _: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            3,
            "tools/call",
            json!({
                "name": "focus_frame_create",
                "arguments": { "frameId": "base", "title": "Base Project", "push": true }
            }),
        )
        .await,
    )
    .unwrap();

    let _: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            4,
            "tools/call",
            json!({
                "name": "focus_step_update",
                "arguments": { "frameId": "base", "stepId": "step-1", "title": "First step" }
            }),
        )
        .await,
    )
    .unwrap();
    let _: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            5,
            "tools/call",
            json!({
                "name": "focus_step_update",
                "arguments": { "frameId": "base", "stepId": "step-2", "title": "Second step" }
            }),
        )
        .await,
    )
    .unwrap();
    let link_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            6,
            "tools/call",
            json!({
                "name": "focus_dag_link",
                "arguments": {
                    "kind": "precedence",
                    "fromKind": "step",
                    "fromId": "step-1",
                    "toKind": "step",
                    "toId": "step-2"
                }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(link_res.is_error, Some(true));

    let cycle_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            7,
            "tools/call",
            json!({
                "name": "focus_dag_link",
                "arguments": {
                    "kind": "precedence",
                    "fromKind": "step",
                    "fromId": "step-2",
                    "toKind": "step",
                    "toId": "step-1"
                }
            }),
        )
        .await,
    )
    .unwrap();
    assert_eq!(cycle_res.is_error, Some(true), "cycle must be refused");

    // Push urgent interruption, pop it, verify base resumed, and push explicitly.
    let _: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            8,
            "tools/call",
            json!({
                "name": "focus_frame_create",
                "arguments": { "frameId": "urgent", "title": "Urgent Bug", "push": true }
            }),
        )
        .await,
    )
    .unwrap();

    let pop_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            9,
            "tools/call",
            json!({ "name": "focus_stack_pop", "arguments": { "targetStatus": "completed" } }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(pop_res.is_error, Some(true));
    let after_pop: FocusRoomStateResponse =
        serde_json::from_str(pop_res.content[0].as_text().unwrap()).unwrap();
    assert_eq!(after_pop.active_frame_id.as_deref(), Some("base"));

    let _: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            10,
            "tools/call",
            json!({
                "name": "focus_step_update",
                "arguments": { "stepId": "step-1", "status": "done", "notes": "Verified" }
            }),
        )
        .await,
    )
    .unwrap();

    let _: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            11,
            "tools/call",
            json!({
                "name": "focus_frame_create",
                "arguments": { "frameId": "side", "title": "Side Quest", "push": false }
            }),
        )
        .await,
    )
    .unwrap();
    let _: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            12,
            "tools/call",
            json!({ "name": "focus_stack_push", "arguments": { "frameId": "side" } }),
        )
        .await,
    )
    .unwrap();

    let status_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            13,
            "tools/call",
            json!({ "name": "focus_stack_status", "arguments": {} }),
        )
        .await,
    )
    .unwrap();
    let status_view: FocusRoomStateResponse =
        serde_json::from_str(status_res.content[0].as_text().unwrap()).unwrap();
    assert_eq!(status_view.active_frame_id.as_deref(), Some("side"));
    assert_eq!(status_view.return_stack[0].frame_id, "base");

    // Legacy watch-list tool `focus_set` still runs cleanly without collision.
    let watch_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            14,
            "tools/call",
            json!({
                "name": "focus_set",
                "arguments": { "title": "Launch watch item", "line": "Tracking" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(watch_res.is_error, Some(true));
}

#[tokio::test]
async fn focus_http_routes_cover_all_documented_openapi_statuses_and_schemas() {
    let (_dir, _clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state, Duration::from_secs(10));

    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/focus/") {
            continue;
        }
        for (method, op) in item.as_object().unwrap() {
            for status in op["responses"].as_object().unwrap().keys() {
                expected_statuses.insert((
                    method.to_uppercase(),
                    path.clone(),
                    status.parse::<u16>().unwrap(),
                ));
            }
        }
    }
    assert!(!expected_statuses.is_empty());

    let mut observed = BTreeSet::new();
    let mut check = |method: &str, path: &str, status: u16, body: &str| {
        observed.insert((method.to_owned(), path.to_owned(), status));
        let op = &doc["paths"][path][method.to_lowercase()];
        let resp = &op["responses"][&status.to_string()];
        assert!(
            resp.is_object(),
            "undocumented {method} {path} {status}: {body}"
        );
        if let Some(schema) = resp["content"]["application/json"]["schema"].as_object() {
            let mut root = doc.clone();
            for (k, v) in schema {
                root[k] = v.clone();
            }
            let validator = jsonschema::validator_for(&root).unwrap();
            let parsed: Value = serde_json::from_str(body).unwrap();
            let errs: Vec<String> = validator
                .iter_errors(&parsed)
                .map(|e| format!("{e} at {}", e.instance_path()))
                .collect();
            assert!(
                errs.is_empty(),
                "{method} {path} {status} schema errors: {errs:#?}"
            );
        }
    };

    // Unauthenticated 401 on all 5 Focus endpoints.
    for (method, path) in [
        ("GET", "/api/plugins/focus/state"),
        ("GET", "/api/plugins/focus/summary"),
        ("POST", "/api/plugins/focus/frames"),
        ("POST", "/api/plugins/focus/steps"),
        ("POST", "/api/plugins/focus/edges"),
    ] {
        let req = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let (st, body) = send_req(&router, req).await;
        assert_eq!(st, 401);
        check(method, path, st, &body);
    }
    let sweep_doc_path = "/api/plugins/focus/rooms/{id}/sweep";
    let (st, body) = send_req(
        &router,
        Request::post("/api/plugins/focus/rooms/1/sweep")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, 401);
    check("POST", sweep_doc_path, st, &body);

    // POST /rooms/{id}/sweep 200 (clears a legacy word-sliced frame) & 400
    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": 1,
            "action": "create",
            "frameId": "frame-cand-room:1-3",
            "title": "Yes please",
            "push": true
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/rooms/1/sweep",
        &bearer,
        json!({}),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    check("POST", sweep_doc_path, st, &body);
    let swept: FocusSweepResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(swept.report.legacy_frames, 1);
    assert_eq!(swept.state.frames.len(), 0);
    assert!(swept.state.active_frame_id.is_none());
    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/rooms/1/sweep",
        &bearer,
        json!({}),
    )
    .await;
    assert_eq!(st, 200);
    let again: FocusSweepResponse = serde_json::from_str(&body).unwrap();
    assert!(!again.report.changed());
    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/rooms/0/sweep",
        &bearer,
        json!({}),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", sweep_doc_path, st, &body);

    // GET /state 200 & 400
    let (st, body) = get_json(&router, "/api/plugins/focus/state?room=1", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/focus/state", st, &body);
    let (st, body) = get_json(&router, "/api/plugins/focus/state?room=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/focus/state", st, &body);

    // GET /summary 200
    let (st, body) = get_json(&router, "/api/plugins/focus/summary", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/focus/summary", st, &body);

    // POST /frames 200, 400, 404
    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({ "roomId": 1, "action": "create", "frameId": "f1", "title": "Frame One" }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/focus/frames", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({ "roomId": 1, "action": "bogus" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/focus/frames", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({ "roomId": 1, "action": "activate", "frameId": "missing" }),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", "/api/plugins/focus/frames", st, &body);

    // POST /steps 200, 400, 404
    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/steps",
        &bearer,
        json!({
            "roomId": 1,
            "action": "add",
            "frameId": "f1",
            "stepId": "s1",
            "title": "Step 1"
        }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/focus/steps", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/steps",
        &bearer,
        json!({
            "roomId": 1,
            "action": "add",
            "frameId": "f1",
            "stepId": "s2",
            "title": "Step 2"
        }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/focus/steps", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/steps",
        &bearer,
        json!({ "roomId": 1, "action": "bogus" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/focus/steps", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/steps",
        &bearer,
        json!({ "roomId": 1, "action": "update", "stepId": "missing", "status": "done" }),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", "/api/plugins/focus/steps", st, &body);

    // POST /edges 200, 400, 404
    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/edges",
        &bearer,
        json!({
            "roomId": 1,
            "kind": "precedence",
            "fromKind": "step",
            "fromId": "s1",
            "toKind": "step",
            "toId": "s2"
        }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/focus/edges", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/edges",
        &bearer,
        json!({
            "roomId": 1,
            "kind": "precedence",
            "fromKind": "step",
            "fromId": "s2",
            "toKind": "step",
            "toId": "s1"
        }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/focus/edges", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/focus/edges",
        &bearer,
        json!({
            "roomId": 1,
            "kind": "precedence",
            "fromKind": "step",
            "fromId": "s1",
            "toKind": "step",
            "toId": "missing"
        }),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", "/api/plugins/focus/edges", st, &body);

    // Focus on/off: not here without a switch, and signed-in only.
    let config_routes = [
        (Method::GET, "/api/plugins/focus/config"),
        (Method::PUT, "/api/plugins/focus/config"),
    ];
    let mode = json!({ "enabled": false });
    for (method, path) in &config_routes {
        let body = (*method != Method::GET).then(|| mode.clone());
        let (st, text) =
            send_req(&router, request(method, path, Some(&bearer), body.clone())).await;
        assert_eq!(st, 404, "{method} {path}: {text}");
        check(method.as_str(), path, st, &text);
        let (st, text) = send_req(&router, request(method, path, None, body)).await;
        assert_eq!(st, 401, "{method} {path}: {text}");
        check(method.as_str(), path, st, &text);
    }
    // And on a server built around the built-in AI setting.
    let reader_dir = tempfile::tempdir().unwrap();
    let (reader_state, _) = reader_app(
        &reader_dir,
        opensecond_server::services::ember_lite::EmberLite::default(),
    )
    .await;
    let reader_bearer = sign_in_bearer(&reader_state).await;
    let reader_router = opensecond_server::app::router(reader_state, Duration::from_secs(10));
    let calls = [
        (Method::GET, "/api/plugins/focus/config", None, 200),
        (
            Method::PUT,
            "/api/plugins/focus/config",
            Some(mode.clone()),
            200,
        ),
        (
            Method::PUT,
            "/api/plugins/focus/config",
            Some(json!({ "enabled": "sometimes" })),
            400,
        ),
    ];
    for (method, path, body, want) in calls {
        let (st, text) = send_req(
            &reader_router,
            request(&method, path, Some(&reader_bearer), body),
        )
        .await;
        assert_eq!(st, want, "{method} {path}: {text}");
        check(method.as_str(), path, st, &text);
    }

    assert_eq!(observed, expected_statuses);
}

fn request(
    method: &Method,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method.clone()).uri(path);
    if let Some(bearer) = bearer {
        builder = builder.header("authorization", bearer);
    }
    match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

/// An app whose Focus reads under the built-in AI setting, with Ember Lite as `lite`.
async fn reader_app(
    dir: &TempDir,
    lite: opensecond_server::services::ember_lite::EmberLite,
) -> (AppState, Database) {
    let reader = opensecond_server::services::builtin_ai::BuiltinAi::new(
        &opensecond_server::config::FocusExtractorConfig::default(),
        &dir.path().join("secrets"),
        &reqwest::Client::new(),
        lite.clone(),
    );
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let deps = Dependencies {
        clock: Arc::new(ManualClock::new(Timestamp::now())),
        random: Arc::new(OsRandom),
        assistant: Arc::new(RecordingAssistant::default()),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins: opensecond_server::plugins::builtin_plugins_reading(&reader),
        ember_lite: lite,
        builtin_ai: Some(reader),
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    (state, db)
}

#[expect(
    clippy::disallowed_methods,
    reason = "a stand-in Ember Lite endpoint for the test, not an API route"
)]
async fn stand_in_lite() -> String {
    let app = Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(
            |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(body["model"], "ember-lite");
                assert_eq!(headers["x-ember-purpose"], "focus");
                assert_eq!(headers["authorization"], "Bearer tok-1");
                let content = json!({
                    "speech_act": "new_workstream",
                    "confidence": 0.9,
                    "synthesized_title": "Nightly photo backups",
                    "goal_summary": "Back up the photo library every night.",
                    "steps": ["Pick a backup target"],
                })
                .to_string();
                axum::Json(json!({ "choices": [{ "message": { "content": content } }] }))
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/v1")
}

async fn put_json(router: &Router, path: &str, bearer: &str, body: Value) -> (u16, String) {
    send_req(
        router,
        Request::builder()
            .method(Method::PUT)
            .uri(path)
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

#[tokio::test]
async fn focus_reads_with_ember_lite_by_default_once_an_app_forwards_its_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let lite = opensecond_server::services::ember_lite::EmberLite::new(
        reqwest::Client::new(),
        &stand_in_lite().await,
    );
    let (state, db) = reader_app(&dir, lite).await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    // Default: Ember Lite chosen, but nothing reads until an app forwards a sign-in.
    let (st, body) = get_json(&router, "/api/plugins/focus/config", &bearer).await;
    assert_eq!(st, 200, "{body}");
    let config: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(config["enabled"], true);
    assert_eq!(config["status"]["mode"], "manual_and_tasks_only");
    assert_eq!(config["status"]["configuredMode"], "auto_lite");
    assert_eq!(
        config["status"]["hint"],
        "Sign in to enable automatic Focus with Ember Lite"
    );
    let (_, body) = get_json(&router, paths::BUILTIN_AI, &bearer).await;
    let ai: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(ai["mode"], "ember_lite");
    assert_eq!(ai["inEffect"], "off");
    let (_, body) = send_req(
        &router,
        request(&Method::POST, paths::BUILTIN_AI_TEST, Some(&bearer), None),
    )
    .await;
    let test: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(test["ok"], false);
    assert!(test["message"].as_str().unwrap().starts_with("Sign in"));

    // An app forwards its sign-in: Ember Lite reads, and the room's state says so.
    let (st, body) = put_json(
        &router,
        paths::LITE_TOKEN,
        &bearer,
        json!({ "token": "tok-1" }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["signedIn"],
        true
    );
    let (_, body) = get_json(&router, "/api/plugins/focus/state?room=1", &bearer).await;
    let room: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(room["extraction"]["mode"], "auto_lite");
    assert_eq!(room["extraction"]["label"], "Ember Lite");
    assert!(room["extraction"].get("hint").is_none());
    let (_, body) = send_req(
        &router,
        request(&Method::POST, paths::BUILTIN_AI_TEST, Some(&bearer), None),
    )
    .await;
    let test: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(test["ok"], true, "{test}");
    assert!(
        test["message"]
            .as_str()
            .unwrap()
            .starts_with("Ember Lite read a sample message")
    );

    // Your own model needs its address; its key is kept as a secret and never sent back.
    let (st, _) = put_json(
        &router,
        paths::BUILTIN_AI,
        &bearer,
        json!({ "mode": "custom" }),
    )
    .await;
    assert_eq!(st, 400);
    let (st, body) = put_json(
        &router,
        paths::BUILTIN_AI,
        &bearer,
        json!({
            "mode": "custom",
            "customUrl": "https://models.example/v1",
            "customModel": "small",
            "customKey": "sk-test-key",
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert!(!body.contains("sk-test-key"));
    let saved: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(saved["customKeySaved"], true);
    assert_eq!(saved["inEffect"], "custom");
    let (_, body) = get_json(&router, "/api/plugins/focus/config", &bearer).await;
    let config: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(config["status"]["mode"], "custom_endpoint");
    assert_eq!(config["status"]["label"], "Your own model");

    // Off, and the choice is kept in the settings.
    let (_, body) = put_json(
        &router,
        paths::BUILTIN_AI,
        &bearer,
        json!({ "mode": "off", "clearCustomKey": true }),
    )
    .await;
    let off: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(off["inEffect"], "off");
    assert_eq!(off["customKeySaved"], false);
    let kept = db
        .settings()
        .get(&opensecond_db::SettingKey::<Value>::new("builtinAi"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept["mode"], "off");
    assert_eq!(kept["customUrl"], "https://models.example/v1");

    // Focus itself off: it says so, and the choice is kept.
    let (st, body) = put_json(
        &router,
        "/api/plugins/focus/config",
        &bearer,
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let focus: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(focus["enabled"], false);
    assert_eq!(focus["status"]["enabled"], false);
    assert_eq!(focus["status"]["label"], "Off");
    let kept_on = db
        .settings()
        .get(&opensecond_db::SettingKey::<bool>::new("focusEnabled"))
        .await
        .unwrap();
    assert_eq!(kept_on, Some(false));

    // Signing out forgets the token.
    let (_, body) = put_json(
        &router,
        paths::LITE_TOKEN,
        &bearer,
        json!({ "token": null }),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["signedIn"],
        false
    );
}

#[tokio::test]
async fn terminal_tasks_are_pruned_from_focus_return_stack_via_bayt_durable() {
    let (dir, _clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let now = Timestamp::now();
    let db_url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&db_url).await.unwrap();
    let project = db
        .projects()
        .set(
            None,
            opensecond_core::task::board::ProjectChange {
                name: Some("Reconcile".to_owned()),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    let project_room = db.rooms().create("Reconcile", now).await.unwrap().id;
    assert!(
        db.rooms()
            .set_project(project_room, Some(project))
            .await
            .unwrap()
    );
    db.close().await.unwrap();

    let create_working = |title: &str| {
        let state = state.clone();
        let title = title.to_owned();
        async move {
            let task = state
                .tasks()
                .create(
                    NewTask {
                        title,
                        owner: Some(Owner::Assistant),
                        pid: Some(project),
                        ..NewTask::default()
                    },
                    Who::Assistant,
                )
                .await
                .unwrap();
            state
                .tasks()
                .update(
                    task.id,
                    TaskChange::status(Status::Working),
                    Who::Assistant,
                    None,
                )
                .await
                .unwrap();
            task.id
        }
    };

    let t1 = create_working("Completed step task").await;
    let t2 = create_working("Canceled task").await;
    let t3 = create_working("Active task").await;
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    // t1 has 100% done plan steps (ready=0) and sits suspended on return_stack beneath t3.
    for (task_id, step_title, step_state) in [
        (t1, "Finish step", StepState::Done),
        (t2, "Cancel step", StepState::Doing),
        (t3, "Active step", StepState::Doing),
    ] {
        state
            .tasks()
            .set_plan(
                task_id,
                vec![NewStep {
                    title: step_title.to_owned(),
                    state: Some(step_state),
                    note: None,
                    link: None,
                    steps: Vec::new(),
                }],
                None,
                Who::Assistant,
            )
            .await
            .unwrap();
    }
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let state_path = format!("/api/plugins/focus/state?room={}", project_room.get());
    let (st, body) = get_json(&router, &state_path, &bearer).await;
    assert_eq!(st, 200, "{body}");
    let before: FocusRoomStateResponse = serde_json::from_str(&body).unwrap();
    let fid_of = |tid: opensecond_core::task::TaskId| {
        let state = state.clone();
        async move {
            let room = state
                .rooms()
                .store()
                .of_task(tid)
                .await
                .unwrap()
                .expect("task has thread room");
            format!("thread-{}", room.id.get())
        }
    };
    let f1 = fid_of(t1).await;
    let f2 = fid_of(t2).await;
    let f3 = fid_of(t3).await;
    assert_eq!(before.active_frame_id.as_deref(), Some(f3.as_str()));
    let suspended_t1 = before
        .return_stack
        .iter()
        .find(|entry| entry.frame_id == f1)
        .expect("t1 sits suspended on return stack before completion");
    assert!((suspended_t1.progress - 1.0).abs() < 1e-6);
    assert_eq!(suspended_t1.ready_step_count, 0);
    assert!(before.return_stack.iter().any(|entry| entry.frame_id == f2));

    // Closing t1 (Done) and canceling t2 (Canceled) prunes both from active & return_stack.
    state
        .tasks()
        .done(t1, "All done", Who::Person)
        .await
        .unwrap();
    state
        .tasks()
        .update(
            t2,
            TaskChange::status(Status::Canceled),
            Who::Assistant,
            None,
        )
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let (st, body) = get_json(&router, &state_path, &bearer).await;
    assert_eq!(st, 200, "{body}");
    let after: FocusRoomStateResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(after.active_frame_id.as_deref(), Some(f3.as_str()));
    assert_eq!(after.stack, vec![f3.clone()]);
    assert!(
        after.return_stack.is_empty(),
        "done and canceled tasks must be pruned from return stack: {:?}",
        after.return_stack
    );
    assert_eq!(
        after
            .frames
            .iter()
            .find(|f| f.id == f1)
            .map(|f| f.status.as_str()),
        Some("completed")
    );
    assert_eq!(
        after
            .frames
            .iter()
            .find(|f| f.id == f2)
            .map(|f| f.status.as_str()),
        Some("archived")
    );

    // Also simulate a pre-fix persisted snapshot where a suspended frame on the stack belongs to
    // a task already marked `done` in DB (without a live hook firing): load_clean prunes it via
    // opensecond_durable::reconcile.
    let t4 = create_working("Pre-existing done suspended task").await;
    state
        .tasks()
        .set_plan(
            t4,
            vec![NewStep {
                title: "Wrapped step".to_owned(),
                state: Some(StepState::Done),
                note: None,
                link: None,
                steps: Vec::new(),
            }],
            None,
            Who::Assistant,
        )
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;
    // Re-activate t3 so t4 sits suspended beneath it on the return stack.
    let (st, _) = post_json(
        &router,
        "/api/plugins/focus/frames",
        &bearer,
        json!({
            "roomId": project_room.get(),
            "action": "activate",
            "frameId": f3,
        }),
    )
    .await;
    assert_eq!(st, 200);
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let f4 = fid_of(t4).await;
    let (_, mid_body) = get_json(&router, &state_path, &bearer).await;
    let mid: FocusRoomStateResponse = serde_json::from_str(&mid_body).unwrap();
    assert!(
        mid.return_stack.iter().any(|entry| entry.frame_id == f4),
        "expected {f4} in return_stack, got mid={mid:?}"
    );

    let raw_db = Database::connect(&db_url).await.unwrap();
    raw_db
        .tasks()
        .update(
            t4,
            TaskChange::status(Status::Done),
            Who::Assistant,
            None,
            Timestamp::now(),
        )
        .await
        .unwrap();
    raw_db.close().await.unwrap();

    let (st, reloaded_body) = get_json(&router, &state_path, &bearer).await;
    assert_eq!(st, 200, "{reloaded_body}");
    let reloaded: FocusRoomStateResponse = serde_json::from_str(&reloaded_body).unwrap();
    assert_eq!(reloaded.active_frame_id.as_deref(), Some(f3.as_str()));
    assert_eq!(reloaded.stack, vec![f3]);
    assert!(
        reloaded.return_stack.is_empty(),
        "stale DB-done frame must be pruned on state reload: {:?}",
        reloaded.return_stack
    );
    assert_eq!(
        reloaded
            .frames
            .iter()
            .find(|f| f.id == f4)
            .map(|f| f.status.as_str()),
        Some("completed")
    );
}
