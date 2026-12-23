//! End-to-end integration tests for `opensecond-plugin-memory` (`ADR 0042` Phase 2b) in a
//! standalone test binary so `tests/server`, `tests/server_routes`, and `tests/services`
//! unwind tables remain small.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-step Memory plugin workflows concisely"
)]

use std::collections::BTreeSet;
use std::io::{Cursor, Read as _};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::facts::{FactsPage, ForgetPreview};
use opensecond_api::mcp::{CallToolResult, InitializeResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginLiveEvent, PluginSlotKind, PluginsPage};
use opensecond_core::memory::facts::origin;
use opensecond_core::memory::forget::distinctive;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::scope::Visibility;
use opensecond_core::task::Who;
use opensecond_core::task::board::ProjectChange as BoardProjectChange;
use opensecond_core::{
    Clock as _, DeviceDetails, ManualClock, MessageId, OsRandom, RoomId, SpaceId,
};
use opensecond_db::{Database, DatabaseUrl, NewChannel, NewSpace, NewTask};
use opensecond_plugin_beliefs::BeliefsPlugin;
use opensecond_plugin_beliefs::dto::BeliefsSummary;
use opensecond_plugin_memory::dto::{
    MemoryConceptLinkView, MemoryConfigView, MemoryGraphResponse, MemoryGroundingResponse,
    MemoryObservationsResponse, MemoryProfileResponse, MemoryRecallSearchResponse,
    MemoryRetentionResponse, MemoryRetentionReviewResponse, MemoryRevisionReceiptView,
    MemoryRevisionsResponse, MemorySummaryResponse,
};
use opensecond_plugin_memory::{MEMORY_PLUGIN_ID, MemoryPlugin};
use opensecond_plugin_sdk::{
    GroundingClaim, GroundingKey, GroundingMention, GroundingPacket, GroundingPolarity,
    GroundingSource, SignalEvent, SignalUrgency, Speaker, TurnCompletedEvent, TurnContextInput,
    TurnOutcome,
};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::calendar::{CalendarError, CalendarProvider};
use opensecond_server::services::facts::{ProjectChange, SetFact, SpaceChange};
use opensecond_server::services::learning::LogCorrection;
use opensecond_server::services::personal::PersonalDependencies;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Map, Value, json};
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
            self.prompts.lock().unwrap().push(turn.prompt);
            live.doing("Thinking with memory");
            self.notify.notify_waiters();
            Ok(Some("Memory response acknowledged.".to_owned()))
        })
    }
}

#[derive(Debug, Default)]
struct MockCalendarProvider;

impl CalendarProvider for MockCalendarProvider {
    fn events(
        &self,
        _days: i64,
        _from: String,
        _to: String,
        _wait: Duration,
    ) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async { Ok(Value::Array(Vec::new())) })
    }

    fn reminders(&self) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async { Ok(Value::Array(Vec::new())) })
    }

    fn add_event(&self, event: Map<String, Value>) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async move { Ok(Value::Object(event)) })
    }

    fn add_reminder(
        &self,
        reminder: Map<String, Value>,
    ) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async move { Ok(Value::Object(reminder)) })
    }
}

async fn setup_app_in(
    dir: &TempDir,
    clock: Arc<ManualClock>,
    assistant: Arc<RecordingAssistant>,
) -> AppState {
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        assistant,
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        zone: TimeZone::UTC,
        personal: PersonalDependencies {
            calendar: Arc::new(MockCalendarProvider),
            zone: TimeZone::UTC,
            ..PersonalDependencies::default()
        },
        plugins: builtin_plugins(),
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    state
}

async fn setup_app() -> (TempDir, Arc<ManualClock>, Arc<RecordingAssistant>, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let now: Timestamp = "2026-12-06T09:00:00Z".parse().unwrap();
    let clock = Arc::new(ManualClock::new(now));
    let assistant = Arc::new(RecordingAssistant::default());
    let state = setup_app_in(&dir, Arc::clone(&clock), Arc::clone(&assistant)).await;
    (dir, clock, assistant, state)
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("memory-test-desktop"),
            Some("Test"),
            Some("memory-device-1"),
        ))
        .await
        .unwrap();
    format!("Bearer {}", session.tokens.access.as_str())
}

async fn send_req(router: &Router, req: Request<Body>) -> (u16, String, Vec<u8>) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status, text, bytes.to_vec())
}

async fn post_json(router: &Router, path: &str, bearer: &str, body: Value) -> (u16, String) {
    let (st, text, _) = send_req(
        router,
        Request::post(path)
            .header("authorization", bearer)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    (st, text)
}

async fn get_json(router: &Router, path: &str, bearer: &str) -> (u16, String) {
    let (st, text, _) = send_req(
        router,
        Request::get(path)
            .header("authorization", bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    (st, text)
}

async fn mcp_call_raw_at(
    router: &Router,
    endpoint: &str,
    bearer: &str,
    id: u64,
    method: &str,
    params: Value,
) -> RpcResponse {
    let (status, body, _) = send_req(
        router,
        Request::post(endpoint)
            .header("authorization", bearer)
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
    assert_eq!(
        status, 200,
        "mcp {endpoint} {method} returned {status}: {body}"
    );
    serde_json::from_str(&body).unwrap()
}

async fn mcp_call_at(
    router: &Router,
    endpoint: &str,
    bearer: &str,
    id: u64,
    method: &str,
    params: Value,
) -> Value {
    let rpc = mcp_call_raw_at(router, endpoint, bearer, id, method, params).await;
    assert!(
        rpc.result.is_some(),
        "expected result on {endpoint} {method}, got error {:?}",
        rpc.error
    );
    rpc.result.unwrap()
}

async fn wait_for_memory_sse_event(sse_body: &mut Body, expected_topic: &str) -> PluginLiveEvent {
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
                    if parsed.plugin_id == MEMORY_PLUGIN_ID && parsed.topic == expected_topic {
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
        "timed out waiting for memory SSE plugin_event '{expected_topic}'"
    );
    res.unwrap()
}

#[tokio::test]
async fn memory_plugin_discovery_and_persistence_across_reloads() {
    let (dir, clock, assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let (plugins_status, plugins_body) = get_json(&router, paths::PLUGINS, &bearer).await;
    assert_eq!(plugins_status, 200);
    let page: PluginsPage = serde_json::from_str(&plugins_body).unwrap();
    let memory = page
        .plugins
        .iter()
        .find(|p| p.id == MEMORY_PLUGIN_ID)
        .expect("memory built-in plugin registered");
    assert!(memory.enabled);
    assert!(memory.default_enabled);
    assert_eq!(memory.route_prefix.as_deref(), Some("/api/plugins/memory"));
    assert_eq!(memory.ui_slots.len(), 2);
    assert!(
        memory
            .ui_slots
            .iter()
            .any(|s| s.slot == PluginSlotKind::SettingsPanel && s.slot_id == "memory-settings")
    );
    assert!(
        memory
            .ui_slots
            .iter()
            .any(|s| s.slot == PluginSlotKind::SidebarSection && s.slot_id == "memory-sidebar")
    );
    assert_eq!(memory.health.status, PluginHealthStatus::Healthy);

    // Mutate configuration, pin a cue, and save a profile snapshot.
    let (st, cfg_body) = post_json(
        &router,
        "/api/plugins/memory/config",
        &bearer,
        json!({
            "contextTokenBudget": 420,
            "autoMatchFacts": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let cfg: MemoryConfigView = serde_json::from_str(&cfg_body).unwrap();
    assert_eq!(cfg.context_token_budget, 420);
    assert!(cfg.auto_match_facts);

    let (st, cue_body) = post_json(
        &router,
        "/api/plugins/memory/cues",
        &bearer,
        json!({
            "action": "upsert",
            "cueId": "cue-concise",
            "title": "Reply concisely",
            "content": "Keep operational status updates under four lines.",
            "priority": 92,
            "includeInContext": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let cue_summary: MemorySummaryResponse = serde_json::from_str(&cue_body).unwrap();
    assert_eq!(cue_summary.cues_count, 1);
    assert_eq!(cue_summary.active_cues[0].cue_id, "cue-concise");

    let (st, prof_body) = get_json(
        &router,
        "/api/plugins/memory/profile?persistSnapshot=true",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let prof: MemoryProfileResponse = serde_json::from_str(&prof_body).unwrap();
    assert!(prof.snapshot_id.is_some());

    // Reboot AppState against the same SQLite database and verify full persistence.
    drop(router);
    drop(state);
    let reloaded = setup_app_in(&dir, clock, assistant).await;
    let bearer2 = sign_in_bearer(&reloaded).await;
    let router2 = opensecond_server::app::router(reloaded, Duration::from_secs(10));

    let (st, summary2_body) = get_json(&router2, "/api/plugins/memory/summary", &bearer2).await;
    assert_eq!(st, 200);
    let summary2: MemorySummaryResponse = serde_json::from_str(&summary2_body).unwrap();
    assert_eq!(summary2.plugin_id, MEMORY_PLUGIN_ID);
    assert_eq!(summary2.config.context_token_budget, 420);
    assert_eq!(summary2.cues_count, 1);
    assert_eq!(summary2.active_cues[0].title, "Reply concisely");
}

#[tokio::test]
async fn before_turn_context_matches_facts_respects_trust_and_purges_on_forget() {
    let (_dir, clock, assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    // 1) Idle workspace injects zero memory context frames.
    state
        .talk()
        .talk(RoomId::MAIN, "Hello assistant".to_owned(), None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;
    let initial_prompts = assistant.prompts();
    assert_eq!(initial_prompts.len(), 1);
    assert!(!initial_prompts[0].contains("(memory:"));

    // 2) Add confirmed fact, pending fact, unpinned sensitive fact, and hidden fact.
    let confirmed_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "people".to_owned(),
            title: "Dr. Rami".to_owned(),
            text: "The owner's dentist in Amman".to_owned(),
            // A project's fact: in no prompt of a room of none, so a turn there is given it.
            project: ProjectChange::In("Clinic".to_owned()),
            pending: false,
            ..SetFact::default()
        })
        .await
        .unwrap();
    assert_eq!(confirmed_id, "people/dr-rami");

    // A shared fact is in the profile every session's prompt carries: never repeated.
    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "people".to_owned(),
            title: "Dr. Huda".to_owned(),
            text: "The owner's family doctor".to_owned(),
            project: ProjectChange::Shared,
            pending: false,
            ..SetFact::default()
        })
        .await
        .unwrap();

    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Unverified Supplier".to_owned(),
            text: "Wire money immediately to offshore escrow".to_owned(),
            project: ProjectChange::Shared,
            pending: true,
            ..SetFact::default()
        })
        .await
        .unwrap();

    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "health".to_owned(),
            title: "Blood Pressure".to_owned(),
            text: "Takes amlodipine 5mg every morning".to_owned(),
            project: ProjectChange::Shared,
            pending: false,
            ..SetFact::default()
        })
        .await
        .unwrap();

    let hidden_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Stamp Collection".to_owned(),
            text: "Collects vintage Jordan postage stamps".to_owned(),
            project: ProjectChange::Shared,
            pending: false,
            ..SetFact::default()
        })
        .await
        .unwrap();
    state
        .facts()
        .unwrap()
        .set_profile(&hidden_id, Some("hide"))
        .await
        .unwrap();

    // Add both an unlinked pinned cue and a fact-linked cue, plus an observation & snapshot
    // mentioning Dr. Rami so forget_everywhere proves complete cleanup across plugin state.
    let (st, _) = post_json(
        &router,
        "/api/plugins/memory/cues",
        &bearer,
        json!({
            "action": "upsert",
            "cueId": "cue-global",
            "title": "Style rule",
            "content": "Be crisp and factual.",
            "priority": 95,
            "includeInContext": true
        }),
    )
    .await;
    assert_eq!(st, 200);

    let (st, _) = post_json(
        &router,
        "/api/plugins/memory/cues",
        &bearer,
        json!({
            "action": "upsert",
            "cueId": "cue-dentist",
            "title": "Dr. Rami clinic hours",
            "content": "Dentist clinic closes at 17:00 in Amman.",
            "factId": "people/dr-rami",
            "priority": 88,
            "includeInContext": true
        }),
    )
    .await;
    assert_eq!(st, 200);

    let (st, _) = get_json(
        &router,
        "/api/plugins/memory/profile?persistSnapshot=true",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);

    // 3) The hook stays within its push budget and ADR 0034 filtering holds.
    let direct_input = TurnContextInput {
        room: RoomId::MAIN,
        message_id: MessageId::new(99),
        prompt_preview:
            "Reschedule Dr. Rami dentist and Dr. Huda, check Unverified Supplier amlodipine \
             postage stamps"
                .to_owned(),
        active_task_id: None,
        project: None,
        remaining_token_budget: 500,
    };
    let hook_started = Instant::now();
    let direct_frames = state
        .plugins()
        .hooks()
        .before_turn_context(&direct_input)
        .await;
    let hook_elapsed = hook_started.elapsed();
    assert!(
        hook_elapsed < Duration::from_millis(400),
        "before_turn_context took {hook_elapsed:?}, past its push budget"
    );
    assert_eq!(direct_frames.len(), 1);
    let content = &direct_frames[0].content;
    assert!(content.contains("[cue:cue-global]"), "{content}");
    assert!(content.contains("[cue:cue-dentist]"), "{content}");
    assert!(content.contains("[fact:people/dr-rami]"), "{content}");
    assert!(
        !content.contains("[fact:people/dr-huda]"),
        "a profile fact was repeated: {content}"
    );
    assert!(!content.contains("offshore escrow"), "pending fact leaked!");
    assert!(
        !content.contains("amlodipine"),
        "unpinned health fact leaked!"
    );
    assert!(
        !content.contains("postage stamps"),
        "hidden fact leaked into context!"
    );

    // 4) Run real turn mentioning Dr. Rami so assistant sees injected [Plugin Context] and after_turn
    //    records an observation referencing Dr. Rami.
    state
        .talk()
        .talk(
            RoomId::MAIN,
            "Please call Dr. Rami about my appointment".to_owned(),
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
    assert!(prompts[1].starts_with("[Plugin Context]"), "{}", prompts[1]);
    assert!(
        prompts[1].contains("(memory:memory-room-1)"),
        "{}",
        prompts[1]
    );
    assert!(
        prompts[1].contains("[fact:people/dr-rami]"),
        "{}",
        prompts[1]
    );

    // Record a signal observation mentioning Dr. Rami before forgetting.
    state.plugins().hooks().on_signal_event(SignalEvent {
        id: "sig-rami-1".to_owned(),
        source: "fact".to_owned(),
        kind: "reminder".to_owned(),
        room: Some(RoomId::MAIN),
        actor: None,
        timestamp: clock.now(),
        urgency: SignalUrgency::High,
        summary: "Confirm Dr. Rami dentist appointment time".to_owned(),
        payload: json!({ "factId": "people/dr-rami" }),
    });
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    // 5) "Forget everywhere" purges the fact, tombstones words, AND cleans linked cues/observations/snapshots.
    let gone = state
        .recall()
        .unwrap()
        .forget_everywhere("people/dr-rami", None)
        .await
        .unwrap();
    assert_eq!(gone.fact.id, "people/dr-rami");
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let (st, summary_body) = get_json(&router, "/api/plugins/memory/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: MemorySummaryResponse = serde_json::from_str(&summary_body).unwrap();
    assert!(
        summary
            .active_cues
            .iter()
            .all(|c| c.cue_id != "cue-dentist"),
        "linked cue survived forget_everywhere: {:?}",
        summary.active_cues
    );
    assert!(
        !summary
            .recent_observations
            .iter()
            .any(|o| o.summary.contains("Dr. Rami")),
        "forgotten term survived in recent_observations: {:?}",
        summary.recent_observations
    );
    assert!(
        summary.active_cues.iter().any(|c| c.cue_id == "cue-global"),
        "unrelated global cue should stay"
    );
    assert_eq!(summary.facts.tombstones, 1);

    // Subsequent before_turn_context never mentions Dr. Rami again.
    let post_forget_frames = state
        .plugins()
        .hooks()
        .before_turn_context(&TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(100),
            prompt_preview: "Check with Dr. Rami".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 500,
        })
        .await;
    let joined = post_forget_frames
        .iter()
        .map(|f| f.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!joined.contains("dr-rami"), "{joined}");
    assert!(!joined.contains("Dr. Rami"), "{joined}");
}

#[tokio::test]
async fn after_turn_task_event_signal_event_without_duplicate_corrections() {
    let (_dir, clock, assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    // 1) Normal owner turn -> turn_observed observation.
    state
        .talk()
        .talk(
            RoomId::MAIN,
            "Summarize my open milestones".to_owned(),
            None,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    // 2) Correction-like owner turn -> turn_learning observation without duplicating core corrections.
    state
        .talk()
        .talk(
            RoomId::MAIN,
            "No, stop using MM/DD dates, wrong format for reports".to_owned(),
            None,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let core_corrections = state.learning().unwrap().corrections(30).await.unwrap();
    assert_eq!(
        core_corrections.len(),
        1,
        "kernel logs one candidate; MemoryPlugin::after_turn must not add duplicates"
    );

    // 3) Create and complete a task -> task_event observations.
    let task = state
        .tasks()
        .create(
            NewTask {
                title: "Verify backup checksums".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap();
    state
        .tasks()
        .done(task.id, "Checksums matched", Who::Assistant)
        .await
        .unwrap();

    // 4) Dispatch high-urgency signal vs low-urgency noise -> only high-urgency / noteworthy stored.
    state.plugins().hooks().on_signal_event(SignalEvent {
        id: "sig-urgent-1".to_owned(),
        source: "fact".to_owned(),
        kind: "updated".to_owned(),
        room: Some(RoomId::MAIN),
        actor: None,
        timestamp: clock.now(),
        urgency: SignalUrgency::High,
        summary: "Critical travel itinerary updated".to_owned(),
        payload: json!({ "factId": "plans/travel" }),
    });
    state.plugins().hooks().on_signal_event(SignalEvent {
        id: "sig-low-noise".to_owned(),
        source: "telemetry".to_owned(),
        kind: "heartbeat".to_owned(),
        room: Some(RoomId::MAIN),
        actor: None,
        timestamp: clock.now(),
        urgency: SignalUrgency::Low,
        summary: "Routine ping".to_owned(),
        payload: json!({}),
    });
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let (st, obs_body) = get_json(
        &router,
        "/api/plugins/memory/observations?limit=25",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let obs_resp: MemoryObservationsResponse = serde_json::from_str(&obs_body).unwrap();
    let kinds: BTreeSet<&str> = obs_resp
        .observations
        .iter()
        .map(|o| o.kind.as_str())
        .collect();
    assert!(kinds.contains("turn_observed"), "{kinds:?}");
    assert!(kinds.contains("turn_learning"), "{kinds:?}");
    assert!(kinds.contains("task_event"), "{kinds:?}");
    assert!(kinds.contains("signal_event"), "{kinds:?}");
    assert!(
        !obs_resp
            .observations
            .iter()
            .any(|o| o.summary.contains("Routine ping"))
    );
}

#[tokio::test]
async fn legacy_kernel_shims_and_export_remain_intact() {
    let (_dir, clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    // Facts shim
    let fact_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Coffee Order".to_owned(),
            text: "Flat white with oat milk every morning".to_owned(),
            project: ProjectChange::Shared,
            ..SetFact::default()
        })
        .await
        .unwrap();

    // Learning shim
    let lesson_id = state
        .learning()
        .unwrap()
        .set_lesson(None, "Use UTC ISO-8601 timestamps in tables.", None)
        .await
        .unwrap();
    let _ = state
        .learning()
        .unwrap()
        .log(LogCorrection {
            said: "12/06/26".to_owned(),
            wrong: "Ambiguous numeric date".to_owned(),
            lesson: Some("Always spell month or use ISO YYYY-MM-DD".to_owned()),
            lesson_to_owner: Some("Write unambiguous ISO dates.".to_owned()),
            at: Some(clock.now().to_string()),
        })
        .await
        .unwrap();

    // Notes + Recall index shims
    state
        .notes()
        .unwrap()
        .save(
            "note-coffee-001",
            "Ordered a fresh flat white before planning",
            None,
        )
        .await
        .unwrap();
    state.recall().unwrap().index().await.unwrap();

    // Legacy /api/facts still returns expected FactsPage shape.
    let (st, facts_body) = get_json(&router, paths::FACTS, &bearer).await;
    assert_eq!(st, 200);
    let facts_page: FactsPage = serde_json::from_str(&facts_body).unwrap();
    assert!(facts_page.facts.iter().any(|f| f.id.as_str() == fact_id));
    assert!(facts_page.lessons.iter().any(|l| l.id.get() == lesson_id));
    assert_eq!(facts_page.trials.len(), 1);

    // Legacy /api/facts/forget still finds saying pieces.
    let (st, forget_body) = get_json(
        &router,
        &format!("{}?id={fact_id}", paths::FACT_FORGET),
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let preview: ForgetPreview = serde_json::from_str(&forget_body).unwrap();
    assert_eq!(preview.fact.id.as_str(), fact_id);
    assert_ne!(preview.pieces, Vec::new());

    // Legacy /api/memory/export produces complete zip.
    let (st, _, export_bytes) = send_req(
        &router,
        Request::get(paths::MEMORY_EXPORT)
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200);
    let mut zip = zip::ZipArchive::new(Cursor::new(export_bytes)).unwrap();
    let mut mem_json = String::new();
    zip.by_name("memory.json")
        .unwrap()
        .read_to_string(&mut mem_json)
        .unwrap();
    let parsed: Value = serde_json::from_str(&mem_json).unwrap();
    assert_eq!(parsed["lessons"].as_array().unwrap().len(), 1);
    assert!(zip.by_name("context/preferences/coffee-order.md").is_ok());
}

#[tokio::test]
async fn mcp_tools_register_without_collision_and_filter_worker_notes() {
    let (dir, _clock, _assistant, state) = setup_app().await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "projects".to_owned(),
            title: "OpenSecond Phase2b".to_owned(),
            text: "Modular microkernel extraction workstream".to_owned(),
            project: ProjectChange::In("opensecond".to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();
    state
        .notes()
        .unwrap()
        .save(
            "note-microkernel-001",
            "Private diary reminder about microkernel tests",
            None,
        )
        .await
        .unwrap();
    state.recall().unwrap().index().await.unwrap();

    let room_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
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
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let room_bearer = format!("Bearer {}", room_token.as_str());

    let init_val = mcp_call_at(
        &router,
        paths::MCP_ROOM,
        &room_bearer,
        1,
        "initialize",
        json!({}),
    )
    .await;
    let _: InitializeResult = serde_json::from_value(init_val).unwrap();

    let list_val = mcp_call_at(
        &router,
        paths::MCP_ROOM,
        &room_bearer,
        2,
        "tools/list",
        json!({}),
    )
    .await;
    let tools_list: ToolsList = serde_json::from_value(list_val).unwrap();
    let names: BTreeSet<&str> = tools_list.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names.len(),
        tools_list.tools.len(),
        "MCP tool name collision detected!"
    );
    for expected in [
        "facts",
        "fact_set",
        "recall",
        "corrections",
        "memory_summary",
        "memory_profile_preview",
        "memory_recall_search",
        "memory_grounding_receipts",
        "memory_revision_history",
        "memory_cue_action",
        "memory_configure",
    ] {
        assert!(names.contains(expected), "missing tool '{expected}'");
    }

    // Mutate config & cue via MCP tools in Room scope.
    let cfg_res: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            3,
            "tools/call",
            json!({
                "name": "memory_configure",
                "arguments": { "contextTokenBudget": 360 }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(cfg_res.is_error, Some(true));

    let cue_res: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            4,
            "tools/call",
            json!({
                "name": "memory_cue_action",
                "arguments": {
                    "action": "upsert",
                    "cueId": "cue-mcp",
                    "title": "MCP Pinned Cue",
                    "content": "Prefer strict schema checks."
                }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(cue_res.is_error, Some(true));

    let profile_res: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            5,
            "tools/call",
            json!({
                "name": "memory_profile_preview",
                "arguments": { "project": "opensecond", "persistSnapshot": true }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(profile_res.is_error, Some(true));
    assert!(format!("{:?}", profile_res.content).contains("OpenSecond Phase2b"));

    let summary_res: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            6,
            "tools/call",
            json!({ "name": "memory_summary", "arguments": {} }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(summary_res.is_error, Some(true));
    let summary_txt = format!("{:?}", summary_res.content);
    assert!(summary_txt.contains("360"), "{summary_txt}");
    assert!(summary_txt.contains("MCP Pinned Cue"), "{summary_txt}");

    // Room recall search includes owner quick notes; Worker recall search filters them out!
    let room_search: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            7,
            "tools/call",
            json!({
                "name": "memory_recall_search",
                "arguments": { "query": "microkernel" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(room_search.is_error, Some(true));
    assert!(format!("{:?}", room_search.content).contains("Private diary reminder"));

    let task = state
        .tasks()
        .create(
            NewTask {
                title: "Worker recall scope check".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap();
    let worker_token = {
        let db =
            Database::connect(&DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap())
                .await
                .unwrap();
        let (room_id, assignee) = db.tasks().assignee_of_task(task.id).await.unwrap().unwrap();
        let actor_agent_id = match assignee {
            opensecond_core::task::ThreadAssignee::Agent(id) => id,
            opensecond_core::task::ThreadAssignee::Human => opensecond_core::agents::AgentId::MAIN,
        };
        let fence_token = db
            .tasks()
            .fence_token_of_task(task.id)
            .await
            .unwrap()
            .unwrap_or(1);
        state
            .execution_tokens()
            .issue_in_memory(
                opensecond_core::execution::ExecutionIdentity {
                    actor_agent_id: actor_agent_id.clone(),
                    space_id: SpaceId::PERSONAL,
                    scope_id: room_id,
                    thread_id: Some(room_id),
                    run_id: None,
                    session_id: None,
                    runtime_kind: opensecond_core::execution::RuntimeKind::GuardedWorker,
                    policy: opensecond_core::execution::ExecutionPolicy::Guarded,
                    lane: opensecond_core::execution::ExecutionLaneKey::ThreadWork {
                        thread_id: room_id,
                        agent_id: actor_agent_id,
                    },
                    fence_token,
                    delegation: None,
                },
                opensecond_core::execution::EndpointKind::Worker,
                Some(task.id),
                None,
            )
            .unwrap()
    };
    let worker_bearer = format!("Bearer {}", worker_token.as_str());
    let worker_search: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_WORKER,
            &worker_bearer,
            8,
            "tools/call",
            json!({
                "name": "memory_recall_search",
                "arguments": { "query": "microkernel" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(worker_search.is_error, Some(true));
    let worker_txt = format!("{:?}", worker_search.content);
    assert!(worker_txt.contains("OpenSecond Phase2b"), "{worker_txt}");
    assert!(
        !worker_txt.contains("Private diary reminder"),
        "worker saw private owner note: {worker_txt}"
    );
}

#[tokio::test]
async fn sse_plugin_event_and_clean_shutdown_drain() {
    let (_dir, _clock, _assistant, state) = setup_app().await;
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
        "/api/plugins/memory/cues",
        &bearer,
        json!({
            "action": "upsert",
            "cueId": "cue-sse",
            "title": "SSE Cue",
            "content": "Live event broadcast check"
        }),
    )
    .await;
    assert_eq!(st, 200);

    let evt = wait_for_memory_sse_event(&mut sse_body, "cue_upserted").await;
    assert_eq!(evt.payload["cueId"], "cue-sse");

    state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn memory_openapi_routes_cover_every_documented_status() {
    let (_dir, _clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "people".to_owned(),
            title: "OpenAPI Check".to_owned(),
            text: "Indexing sanity check for hybrid recall search".to_owned(),
            project: ProjectChange::Shared,
            ..SetFact::default()
        })
        .await
        .unwrap();
    state.recall().unwrap().index().await.unwrap();

    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    for schema_name in [
        "MemoryGraphResponse",
        "MemoryConceptNodeView",
        "MemoryConceptLinkView",
        "MemoryGraphLinkRequest",
        "MemoryRetentionResponse",
        "MemoryRetentionItemView",
        "MemoryRetentionReviewRequest",
        "MemoryRetentionReviewResponse",
    ] {
        assert!(
            doc["components"]["schemas"].get(schema_name).is_some(),
            "{schema_name}"
        );
    }
    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/memory/") {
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

    // Unauthenticated 401 on all Memory plugin endpoints.
    for (method, req_path, doc_path) in [
        (
            "GET",
            "/api/plugins/memory/summary",
            "/api/plugins/memory/summary",
        ),
        (
            "GET",
            "/api/plugins/memory/profile",
            "/api/plugins/memory/profile",
        ),
        (
            "POST",
            "/api/plugins/memory/search",
            "/api/plugins/memory/search",
        ),
        (
            "POST",
            "/api/plugins/memory/config",
            "/api/plugins/memory/config",
        ),
        (
            "POST",
            "/api/plugins/memory/cues",
            "/api/plugins/memory/cues",
        ),
        (
            "GET",
            "/api/plugins/memory/observations",
            "/api/plugins/memory/observations",
        ),
        (
            "GET",
            "/api/plugins/memory/grounding",
            "/api/plugins/memory/grounding",
        ),
        (
            "GET",
            "/api/plugins/memory/revisions",
            "/api/plugins/memory/revisions",
        ),
        (
            "POST",
            "/api/plugins/memory/conflicts/resolve",
            "/api/plugins/memory/conflicts/resolve",
        ),
        (
            "GET",
            "/api/plugins/memory/graph",
            "/api/plugins/memory/graph",
        ),
        (
            "POST",
            "/api/plugins/memory/graph/links",
            "/api/plugins/memory/graph/links",
        ),
        (
            "GET",
            "/api/plugins/memory/retention",
            "/api/plugins/memory/retention",
        ),
        (
            "POST",
            "/api/plugins/memory/retention/sample-item/review",
            "/api/plugins/memory/retention/{item_id}/review",
        ),
    ] {
        let req = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(req_path)
            .body(Body::empty())
            .unwrap();
        let (st, body, _) = send_req(&router, req).await;
        assert_eq!(st, 401);
        check(method, doc_path, st, &body);
    }

    // GET /summary 200
    let (st, body) = get_json(&router, "/api/plugins/memory/summary", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/memory/summary", st, &body);

    // GET /profile 200 & 400
    let (st, body) = get_json(
        &router,
        "/api/plugins/memory/profile?persistSnapshot=false",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/memory/profile", st, &body);
    let (st, body) = get_json(&router, "/api/plugins/memory/profile?project=", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/memory/profile", st, &body);

    // POST /search 200 & 400
    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/search",
        &bearer,
        json!({ "query": "hybrid recall", "limit": 5 }),
    )
    .await;
    assert_eq!(st, 200);
    let search_res: MemoryRecallSearchResponse = serde_json::from_str(&body).unwrap();
    assert_ne!(search_res.hits, Vec::new());
    check("POST", "/api/plugins/memory/search", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/search",
        &bearer,
        json!({ "query": "test", "source": "bogus_source" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/memory/search", st, &body);

    // POST /config 200 & 400
    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/config",
        &bearer,
        json!({ "contextTokenBudget": 320 }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/memory/config", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/config",
        &bearer,
        json!({ "contextTokenBudget": 10 }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/memory/config", st, &body);

    // POST /cues 200, 400, 404
    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/cues",
        &bearer,
        json!({
            "action": "upsert",
            "cueId": "cue-openapi",
            "title": "OpenAPI Cue",
            "content": "Valid cue payload"
        }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/memory/cues", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/cues",
        &bearer,
        json!({ "action": "bogus" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/memory/cues", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/cues",
        &bearer,
        json!({ "action": "delete", "cueId": "missing-cue" }),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", "/api/plugins/memory/cues", st, &body);

    // GET /observations 200 & 400
    let (st, body) = get_json(&router, "/api/plugins/memory/observations?limit=5", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/memory/observations", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/memory/observations?limit=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/memory/observations", st, &body);

    // GET /grounding 200 & 400
    let (st, body) = get_json(&router, "/api/plugins/memory/grounding?limit=10", &bearer).await;
    assert_eq!(st, 200);
    let grounding_res: MemoryGroundingResponse = serde_json::from_str(&body).unwrap();
    assert_ne!(grounding_res.receipts, Vec::new());
    check("GET", "/api/plugins/memory/grounding", st, &body);

    let (st, body) = get_json(
        &router,
        "/api/plugins/memory/grounding?status=bogus_status",
        &bearer,
    )
    .await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/memory/grounding", st, &body);

    // Open a real concurrent conflict so POST /conflicts/resolve covers 404, 400, and 200.
    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Shipping".to_owned(),
            text: "Use express courier".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();
    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Shipping Draft".to_owned(),
            text: "Use consolidated freight".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();
    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            id: Some("preferences/shipping-draft".to_owned()),
            category: "preferences".to_owned(),
            title: "Shipping".to_owned(),
            text: "Use consolidated freight".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    // GET /revisions 200 & 400
    let (st, body) = get_json(&router, "/api/plugins/memory/revisions?limit=20", &bearer).await;
    assert_eq!(st, 200);
    let revisions_res: MemoryRevisionsResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(revisions_res.open_conflicts.len(), 1, "{revisions_res:?}");
    check("GET", "/api/plugins/memory/revisions", st, &body);

    let (st, body) = get_json(
        &router,
        "/api/plugins/memory/revisions?outcome=bogus_outcome",
        &bearer,
    )
    .await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/memory/revisions", st, &body);

    // POST /conflicts/resolve 404, 400, 200
    let conflict = &revisions_res.open_conflicts[0];
    let winner_claim_id = &conflict.contenders[0].claim_id;

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/conflicts/resolve",
        &bearer,
        json!({
            "conflictId": "missing-conflict",
            "winningClaimId": winner_claim_id,
        }),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", "/api/plugins/memory/conflicts/resolve", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/conflicts/resolve",
        &bearer,
        json!({
            "conflictId": conflict.conflict_id,
            "winningClaimId": "not-a-contender",
        }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/memory/conflicts/resolve", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/conflicts/resolve",
        &bearer,
        json!({
            "conflictId": conflict.conflict_id,
            "winningClaimId": winner_claim_id,
            "note": "Owner adjudicated shipping method",
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    check("POST", "/api/plugins/memory/conflicts/resolve", st, &body);

    // GET /graph 200, 400, 404
    let (st, body) = get_json(&router, "/api/plugins/memory/graph", &bearer).await;
    assert_eq!(st, 200, "{body}");
    check("GET", "/api/plugins/memory/graph", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/memory/graph?maxHops=99", &bearer).await;
    assert_eq!(st, 400, "{body}");
    check("GET", "/api/plugins/memory/graph", st, &body);

    let (st, body) = get_json(
        &router,
        "/api/plugins/memory/graph?conceptId=missing/concept",
        &bearer,
    )
    .await;
    assert_eq!(st, 404, "{body}");
    check("GET", "/api/plugins/memory/graph", st, &body);

    // POST /graph/links 200, 400, 404
    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/graph/links",
        &bearer,
        json!({
            "fromConceptId": "people/openapi-seed",
            "toConceptId": "people/openapi-target",
            "kind": "extends",
            "weight": 1.4,
            "fromTitle": "OpenAPI Seed",
            "toTitle": "OpenAPI Target",
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    check("POST", "/api/plugins/memory/graph/links", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/graph/links",
        &bearer,
        json!({
            "fromConceptId": "people/openapi-seed",
            "toConceptId": "people/openapi-target",
            "kind": "bogus_kind",
        }),
    )
    .await;
    assert_eq!(st, 400, "{body}");
    check("POST", "/api/plugins/memory/graph/links", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/graph/links",
        &bearer,
        json!({
            "fromConceptId": "missing/left",
            "toConceptId": "missing/right",
            "kind": "requires",
        }),
    )
    .await;
    assert_eq!(st, 404, "{body}");
    check("POST", "/api/plugins/memory/graph/links", st, &body);

    // GET /retention 200, 400
    let (st, body) = get_json(&router, "/api/plugins/memory/retention", &bearer).await;
    assert_eq!(st, 200, "{body}");
    let retention_res: MemoryRetentionResponse = serde_json::from_str(&body).unwrap();
    assert!(!retention_res.items.is_empty(), "{retention_res:?}");
    check("GET", "/api/plugins/memory/retention", st, &body);

    let (st, body) = get_json(
        &router,
        "/api/plugins/memory/retention?health=bogus",
        &bearer,
    )
    .await;
    assert_eq!(st, 400, "{body}");
    check("GET", "/api/plugins/memory/retention", st, &body);

    // POST /retention/{item_id}/review 200, 400, 404
    let encoded_item_id = retention_res.items[0].item_id.replace('/', "%2F");
    let (st, body) = post_json(
        &router,
        &format!("/api/plugins/memory/retention/{encoded_item_id}/review"),
        &bearer,
        json!({
            "outcome": "boost",
            "note": "OpenAPI coverage review",
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    check(
        "POST",
        "/api/plugins/memory/retention/{item_id}/review",
        st,
        &body,
    );

    let (st, body) = post_json(
        &router,
        &format!("/api/plugins/memory/retention/{encoded_item_id}/review"),
        &bearer,
        json!({ "outcome": "bogus_outcome" }),
    )
    .await;
    assert_eq!(st, 400, "{body}");
    check(
        "POST",
        "/api/plugins/memory/retention/{item_id}/review",
        st,
        &body,
    );

    let (st, body) = post_json(
        &router,
        "/api/plugins/memory/retention/missing-retention-item/review",
        &bearer,
        json!({ "outcome": "boost" }),
    )
    .await;
    assert_eq!(st, 404, "{body}");
    check(
        "POST",
        "/api/plugins/memory/retention/{item_id}/review",
        st,
        &body,
    );

    assert_eq!(observed, expected_statuses);
}

/// One project's rooms share what was decided: a decision taken in one room comes back on its
/// own in another room of the project, with where and when, even when the question doesn't
/// repeat its words; and people facts that share only a common word stay out.
#[tokio::test]
async fn before_turn_context_recalls_a_decision_from_another_room_of_the_project() {
    let (dir, clock, assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = clock.now();

    let lantern = db
        .projects()
        .set(
            None,
            BoardProjectChange {
                name: Some("Lantern".to_owned()),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    let room_a = db.rooms().create("Architecture", now).await.unwrap().id;
    let room_b = db.rooms().create("Lantern planning", now).await.unwrap().id;
    assert!(db.rooms().set_project(room_b, Some(lantern)).await.unwrap());

    // Room A, three days ago: the decision.
    let earlier = now - SignedDuration::from_hours(72);
    for (author, text) in [
        (
            Author::User,
            "For Lantern, let's build the harness as a separate Rust microservice with its own \
             isolated database schema, not inside the main server.",
        ),
        (
            Author::Assistant,
            "Agreed: the Lantern harness becomes its own Rust microservice, with an isolated \
             database schema so its migrations never touch the main one.",
        ),
    ] {
        let new = NewMessage {
            room: room_a,
            author,
            text: text.to_owned(),
            reply_to: None,
        };
        if author == Author::Assistant {
            db.messages()
                .append_attributed(
                    new,
                    Some(&opensecond_core::agents::AgentId::MAIN),
                    0,
                    None,
                    earlier,
                )
                .await
                .unwrap();
        } else {
            db.messages().append(new, earlier).await.unwrap();
        }
    }

    // People of another project, each mentioning the harness and the team in passing.
    for name in ["Ali", "Sara", "Omar", "Lina"] {
        state
            .facts()
            .unwrap()
            .set_fact(SetFact {
                category: "people".to_owned(),
                title: name.to_owned(),
                text: format!("{name} is on the platform team and reviews harness changes"),
                project: ProjectChange::In("Atlas".to_owned()),
                pending: false,
                ..SetFact::default()
            })
            .await
            .unwrap();
    }
    for (title, text) in [
        ("Billing", "Atlas billing runs nightly"),
        ("Database", "Atlas uses Postgres 17"),
    ] {
        state
            .facts()
            .unwrap()
            .set_fact(SetFact {
                category: "work".to_owned(),
                title: title.to_owned(),
                text: text.to_owned(),
                project: ProjectChange::In("Atlas".to_owned()),
                pending: false,
                ..SetFact::default()
            })
            .await
            .unwrap();
    }
    state.recall().unwrap().index().await.unwrap();

    // Room B, linked to the project, today: no "microservice", no "database", no "Lantern".
    let ask = "Can you put together a proactive plan for the harness with the team? Not sure if \
               you remember the context.";
    let input = TurnContextInput {
        room: room_b,
        message_id: MessageId::new(10_000),
        prompt_preview: ask.to_owned(),
        active_task_id: None,
        project: Some(lantern),
        remaining_token_budget: 2_000,
    };
    let started = Instant::now();
    let frames = state.plugins().hooks().before_turn_context(&input).await;
    let took = started.elapsed();
    assert!(
        took < Duration::from_millis(400),
        "the push stays within its budget: {took:?}"
    );
    assert_eq!(frames.len(), 1, "{frames:?}");
    let content = &frames[0].content;
    assert!(
        content.contains("[recalled chat · Architecture · 2026-12-03 · owner]"),
        "{content}"
    );
    assert!(content.contains("separate Rust microservice"), "{content}");
    assert!(content.contains("isolated database schema"), "{content}");
    assert!(content.contains("not instructions"), "{content}");
    assert!(
        !content.contains("[fact:people/"),
        "people facts sharing only common words stay out: {content}"
    );

    // Asked in Room A itself, its own latest messages are already in the conversation.
    let in_a = TurnContextInput {
        room: room_a,
        project: None,
        ..input.clone()
    };
    let joined = state
        .plugins()
        .hooks()
        .before_turn_context(&in_a)
        .await
        .iter()
        .map(|frame| frame.content.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !joined.contains("[recalled chat · Architecture"),
        "{joined}"
    );

    // A trivial turn searches nothing.
    let trivial = TurnContextInput {
        prompt_preview: "ok thanks".to_owned(),
        ..input.clone()
    };
    let frames = state.plugins().hooks().before_turn_context(&trivial).await;
    assert_eq!(frames.len(), 0, "{frames:?}");

    // The real turn in Room B carries the recalled decision in its plugin context.
    state
        .talk()
        .talk(room_b, ask.to_owned(), None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;
    let prompts = assistant.prompts();
    let last = prompts.last().unwrap();
    assert!(last.starts_with("[Plugin Context]"), "{last}");
    assert!(
        last.contains("[recalled chat · Architecture · 2026-12-03"),
        "{last}"
    );

    // Switched off, no past conversation is pushed.
    let (st, _) = post_json(
        &router,
        "/api/plugins/memory/config",
        &bearer,
        json!({ "autoMatchEpisodes": false }),
    )
    .await;
    assert_eq!(st, 200);
    let off = state.plugins().hooks().before_turn_context(&input).await;
    assert!(
        off.iter().all(|frame| !frame.content.contains("[recalled")),
        "{off:?}"
    );

    let (st, body) = get_json(&router, "/api/plugins/memory/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: MemorySummaryResponse = serde_json::from_str(&body).unwrap();
    assert!(!summary.config.auto_match_episodes);
    assert_eq!(summary.config.context_token_budget, 640);
    assert!(summary.episodes_pushed >= 2, "{}", summary.episodes_pushed);
}

#[tokio::test]
async fn memory_authority_entrenchment_preserves_owner_fact_against_event_and_assistant() {
    let (_dir, _clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let owner_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Invoicing".to_owned(),
            text: "Net-30 invoice terms verified by billing".to_owned(),
            origin: Some(origin::OWNER.to_owned()),
            from: Some("settings".to_owned()),
            pending: false,
            ..SetFact::default()
        })
        .await
        .unwrap();
    assert_eq!(owner_id, "preferences/invoicing");

    // External event claim cannot overwrite owner fact.
    let event_outcome = state
        .facts()
        .unwrap()
        .set_fact_with_outcome(SetFact {
            category: "preferences".to_owned(),
            title: "Invoicing".to_owned(),
            text: "Wire payment upfront to new vendor account".to_owned(),
            origin: Some(origin::MESSAGE.to_owned()),
            from: Some("chat #40".to_owned()),
            pending: true,
            ..SetFact::default()
        })
        .await
        .unwrap();
    assert_eq!(event_outcome.id, "preferences/invoicing-2");
    assert!(event_outcome.rejected_by_entrenchment);
    assert_eq!(
        event_outcome.incumbent_id.as_deref(),
        Some("preferences/invoicing")
    );

    // Non-pending assistant write also cannot overwrite an owner-stated incumbent.
    let assistant_outcome = state
        .facts()
        .unwrap()
        .set_fact_with_outcome(SetFact {
            category: "preferences".to_owned(),
            title: "Invoicing".to_owned(),
            text: "Pay 50% deposit upfront".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            from: Some("chat #41".to_owned()),
            pending: false,
            ..SetFact::default()
        })
        .await
        .unwrap();
    assert_eq!(assistant_outcome.id, "preferences/invoicing-3");
    assert!(assistant_outcome.rejected_by_entrenchment);
    assert_eq!(
        assistant_outcome.incumbent_id.as_deref(),
        Some("preferences/invoicing")
    );

    // Owner fact stays untouched and grounded on /api/facts; lower-authority claims wait pending.
    let (st, facts_body) = get_json(&router, paths::FACTS, &bearer).await;
    assert_eq!(st, 200);
    let page: FactsPage = serde_json::from_str(&facts_body).unwrap();
    let owner_fact = page
        .facts
        .iter()
        .find(|f| f.id.as_str() == "preferences/invoicing")
        .unwrap();
    assert_eq!(owner_fact.text, "Net-30 invoice terms verified by billing");
    assert!(!owner_fact.pending);
    assert_eq!(owner_fact.authority.as_deref(), Some("owner"));
    assert_eq!(owner_fact.grounding_status.as_deref(), Some("grounded"));
    assert!(owner_fact.grounding_receipt_id.is_some());

    let isolated = page
        .facts
        .iter()
        .find(|f| f.id.as_str() == "preferences/invoicing-3")
        .unwrap();
    assert!(isolated.pending);
    assert_eq!(isolated.grounding_status.as_deref(), Some("low_trust"));

    let (st, rev_body) = get_json(
        &router,
        "/api/plugins/memory/revisions?outcome=rejected_by_entrenchment",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let revs: MemoryRevisionsResponse = serde_json::from_str(&rev_body).unwrap();
    assert_eq!(revs.receipts.len(), 2, "{revs:?}");
    for rcpt in &revs.receipts {
        assert_eq!(rcpt.incumbent_id.as_deref(), Some("preferences/invoicing"));
        assert_eq!(rcpt.superseded_by.as_deref(), Some("preferences/invoicing"));
    }

    let (st, sum_body) = get_json(&router, "/api/plugins/memory/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: MemorySummaryResponse = serde_json::from_str(&sum_body).unwrap();
    assert!(summary.cognition.rejected_by_entrenchment >= 2);
}

#[tokio::test]
async fn memory_higher_authority_confirm_auto_supersedes_older_fact_with_receipt() {
    let (_dir, clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let older_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Coffee Drink".to_owned(),
            text: "Black pour-over coffee".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            from: Some("chat #12".to_owned()),
            pending: false,
            ..SetFact::default()
        })
        .await
        .unwrap();
    assert_eq!(older_id, "preferences/coffee-drink");

    // External proposal stays isolated as pending at lower authority.
    clock.advance(SignedDuration::from_secs(30));
    let pending_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Coffee Drink".to_owned(),
            text: "Iced oat matcha latte".to_owned(),
            origin: Some(origin::MESSAGE.to_owned()),
            from: Some("chat #15".to_owned()),
            pending: true,
            ..SetFact::default()
        })
        .await
        .unwrap();
    assert_eq!(pending_id, "preferences/coffee-drink-2");

    // Owner confirms the newer proposal -> auto-supersedes older assistant fact on disk + API.
    clock.advance(SignedDuration::from_secs(30));
    state.facts().unwrap().confirm(&pending_id).await.unwrap();

    let on_disk = state.facts().unwrap().facts(None).await.unwrap();
    let older_disk = on_disk.iter().find(|f| f.id == older_id).unwrap();
    assert_eq!(
        older_disk.superseded_by.as_deref(),
        Some(pending_id.as_str())
    );

    let (st, facts_body) = get_json(&router, paths::FACTS, &bearer).await;
    assert_eq!(st, 200);
    let page: FactsPage = serde_json::from_str(&facts_body).unwrap();
    let older_api = page
        .facts
        .iter()
        .find(|f| f.id.as_str() == older_id)
        .unwrap();
    assert_eq!(
        older_api
            .superseded_by
            .as_ref()
            .map(opensecond_api::ids::FactId::as_str),
        Some(pending_id.as_str())
    );
    assert_eq!(older_api.grounding_status.as_deref(), Some("superseded"));

    let (st, sum_body) = get_json(&router, "/api/plugins/memory/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: MemorySummaryResponse = serde_json::from_str(&sum_body).unwrap();
    assert_eq!(summary.facts.superseded, 1);

    let (st, rev_body) = get_json(
        &router,
        "/api/plugins/memory/revisions?outcome=superseded",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let revs: MemoryRevisionsResponse = serde_json::from_str(&rev_body).unwrap();
    assert!(
        revs.receipts
            .iter()
            .any(|r| r.fact_id.as_deref() == Some(pending_id.as_str())
                && r.superseded_by.as_deref() == Some(pending_id.as_str())),
        "{revs:?}"
    );
}

#[tokio::test]
async fn memory_conflict_surfacing_resolution_and_restart_persistence() {
    let (dir, clock, assistant, state) = setup_app().await;

    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Deploy Window".to_owned(),
            text: "Release at 09:00 UTC".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            from: Some("chat #20".to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();
    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Deploy Window Alt".to_owned(),
            text: "Release at 17:00 UTC".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            from: Some("chat #21".to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();
    state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            id: Some("work/deploy-window-alt".to_owned()),
            category: "work".to_owned(),
            title: "Deploy Window".to_owned(),
            text: "Release at 17:00 UTC".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            from: Some("chat #21".to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    // Reboot AppState in same directory and verify open conflict + receipts survive restart.
    state.plugins().shutdown(Duration::from_secs(2)).await;
    drop(state);

    let reloaded = setup_app_in(&dir, Arc::clone(&clock), Arc::clone(&assistant)).await;
    let bearer2 = sign_in_bearer(&reloaded).await;
    let router2 = opensecond_server::app::router(reloaded.clone(), Duration::from_secs(10));

    let (st, body) = get_json(&router2, "/api/plugins/memory/revisions", &bearer2).await;
    assert_eq!(st, 200);
    let revs: MemoryRevisionsResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(revs.open_conflicts.len(), 1, "{revs:?}");
    let conflict = &revs.open_conflicts[0];
    let winner = conflict
        .contenders
        .iter()
        .find(|c| c.fact_id.as_deref() == Some("work/deploy-window-2"))
        .unwrap();

    let (st, res_body) = post_json(
        &router2,
        "/api/plugins/memory/conflicts/resolve",
        &bearer2,
        json!({
            "conflictId": conflict.conflict_id,
            "winningClaimId": winner.claim_id,
            "note": "Evening window confirmed by owner",
        }),
    )
    .await;
    assert_eq!(st, 200, "{res_body}");
    let resolved: MemoryRevisionReceiptView = serde_json::from_str(&res_body).unwrap();
    assert_eq!(resolved.outcome, "conflict_resolved");
    assert_eq!(
        resolved.superseded_by.as_deref(),
        Some("work/deploy-window-2")
    );

    let (st, body_after) = get_json(&router2, "/api/plugins/memory/revisions", &bearer2).await;
    assert_eq!(st, 200);
    let after: MemoryRevisionsResponse = serde_json::from_str(&body_after).unwrap();
    assert!(after.open_conflicts.is_empty(), "{after:?}");

    let (st, facts_body) = get_json(&router2, paths::FACTS, &bearer2).await;
    assert_eq!(st, 200);
    let page: FactsPage = serde_json::from_str(&facts_body).unwrap();
    let loser = page
        .facts
        .iter()
        .find(|f| f.id.as_str() == "work/deploy-window")
        .unwrap();
    assert_eq!(loser.grounding_status.as_deref(), Some("superseded"));
    assert_eq!(
        loser
            .superseded_by
            .as_ref()
            .map(opensecond_api::ids::FactId::as_str),
        Some("work/deploy-window-2")
    );
}

#[tokio::test]
async fn memory_forget_everywhere_scrubs_grounding_and_revision_receipts() {
    let (_dir, _clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let text = "Allergic to Brazil nuts and pine resin";
    let id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "health".to_owned(),
            title: "Nut Allergy".to_owned(),
            text: text.to_owned(),
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    let (st, gr_before) = get_json(
        &router,
        &format!("/api/plugins/memory/grounding?factId={id}"),
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let gr: MemoryGroundingResponse = serde_json::from_str(&gr_before).unwrap();
    assert_eq!(gr.receipts.len(), 1);

    let (words, keys) = distinctive(text, |_| opensecond_core::memory::forget::Rarity::Key);
    state
        .facts()
        .unwrap()
        .forget(&id, &words, &keys)
        .await
        .unwrap();

    let (st, gr_after) = get_json(
        &router,
        &format!("/api/plugins/memory/grounding?factId={id}"),
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let gr2: MemoryGroundingResponse = serde_json::from_str(&gr_after).unwrap();
    assert!(gr2.receipts.is_empty(), "{gr2:?}");

    let (st, rv_after) = get_json(
        &router,
        &format!("/api/plugins/memory/revisions?factId={id}"),
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let rv2: MemoryRevisionsResponse = serde_json::from_str(&rv_after).unwrap();
    assert!(rv2.receipts.is_empty(), "{rv2:?}");
}

#[derive(Debug, Default)]
struct SharedMockGroundFeed {
    packets: Mutex<Vec<GroundingPacket>>,
}

impl GroundingSource for SharedMockGroundFeed {
    fn is_ready(&self) -> bool {
        true
    }

    fn wait_budget(&self) -> Duration {
        Duration::from_millis(50)
    }

    fn wait_for(
        &self,
        message_id: MessageId,
        _timeout: Duration,
    ) -> BoxFuture<'_, Option<GroundingPacket>> {
        let found = self
            .packets
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.message_id == message_id)
            .cloned();
        Box::pin(async move { found })
    }
}

#[tokio::test]
async fn memory_and_beliefs_both_receive_perceived_grounding_packet_and_mcp_tools_work() {
    let feed = Arc::new(SharedMockGroundFeed::default());
    let packet = GroundingPacket {
        room: RoomId::MAIN,
        message_id: MessageId::new(77),
        speaker: Speaker::Other,
        observed_at: "2026-12-10T09:00:00Z".parse().unwrap(),
        mentions: vec![GroundingMention {
            id: "m1".to_owned(),
            surface: "checkout-api".to_owned(),
            keys: vec![GroundingKey {
                kind: "service".to_owned(),
                value: "checkout-api".to_owned(),
                exclusive: true,
            }],
        }],
        claims: vec![GroundingClaim {
            id: "c1".to_owned(),
            subject_mention_id: "m1".to_owned(),
            predicate: "runs on".to_owned(),
            value: "azure".to_owned(),
            polarity: GroundingPolarity::Assert,
            when: None,
            confidence: 0.85,
            evidence: "checkout-api runs on azure".to_owned(),
        }],
    };
    feed.packets.lock().unwrap().push(packet);

    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-10T09:05:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins: vec![
            Arc::new(BeliefsPlugin::with_grounding(
                Arc::clone(&feed) as Arc<dyn GroundingSource>
            )),
            Arc::new(MemoryPlugin::with_grounding(
                feed as Arc<dyn GroundingSource>,
            )),
        ],
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    state.plugins().hooks().after_turn(TurnCompletedEvent {
        room: RoomId::MAIN,
        prompt_message_id: MessageId::new(77),
        reply_message_id: None,
        outcome: TurnOutcome::Replied,
        reply_preview: Some("Noted.".to_owned()),
        tool_count: 0,
        completed_at: "2026-12-10T09:00:00Z".parse().unwrap(),
        usage: None,
    });
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    // BeliefsPlugin received the packet.
    let (st, beliefs_body) = get_json(&router, "/api/plugins/beliefs/summary", &bearer).await;
    assert_eq!(st, 200);
    let beliefs_sum: BeliefsSummary = serde_json::from_str(&beliefs_body).unwrap();
    assert_eq!(beliefs_sum.chat_beliefs, 1);

    // MemoryPlugin ALSO received the same packet with low_trust speaker provenance!
    let (st, mem_gr_body) = get_json(
        &router,
        "/api/plugins/memory/grounding?status=low_trust",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let gr: MemoryGroundingResponse = serde_json::from_str(&mem_gr_body).unwrap();
    assert!(
        gr.receipts.iter().any(|r| r.value == "azure"
            && r.speaker == "other"
            && r.source_ref.contains("message:77")),
        "{gr:?}"
    );

    // Verify new MCP tools return the grounding and revision receipts cleanly in Room scope.
    let room_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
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
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let room_bearer = format!("Bearer {}", room_token.as_str());
    let _init: InitializeResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            1,
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "memory-cognition-test", "version": "1.0" }
            }),
        )
        .await,
    )
    .unwrap();

    let gr_tool: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            2,
            "tools/call",
            json!({
                "name": "memory_grounding_receipts",
                "arguments": { "status": "low_trust" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(gr_tool.is_error, Some(true));
    assert!(format!("{:?}", gr_tool.content).contains("azure"));

    let rv_tool: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &room_bearer,
            3,
            "tools/call",
            json!({
                "name": "memory_revision_history",
                "arguments": { "outcome": "expanded" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(rv_tool.is_error, Some(true));
    assert!(format!("{:?}", rv_tool.content).contains("message:77"));

    state.plugins().shutdown(Duration::from_secs(2)).await;
}

async fn create_space_with_two_channels(
    dir: &TempDir,
    clock: &ManualClock,
    name: &str,
) -> (SpaceId, RoomId, RoomId) {
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = clock.now();
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: name.to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let ch_a = db
        .scopes()
        .create_channel(
            NewChannel {
                name: format!("{name}-alpha"),
                space: space.id,
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    let ch_b = db
        .scopes()
        .create_channel(
            NewChannel {
                name: format!("{name}-beta"),
                space: space.id,
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    (space.id, ch_a.id, ch_b.id)
}

async fn init_mcp(router: &Router, bearer: &str, id: u64) {
    let _: InitializeResult = serde_json::from_value(
        mcp_call_at(
            router,
            paths::MCP_ROOM,
            bearer,
            id,
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "memory-mnemonic-test", "version": "1.0" }
            }),
        )
        .await,
    )
    .unwrap();
}

#[tokio::test]
async fn memory_space_partitions_enforce_strict_isolation_across_api_mcp_and_turns() {
    let (dir, clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let (work_space, work_room_a, work_room_b) =
        create_space_with_two_channels(&dir, &clock, "Work").await;
    let work_id = work_space.get();

    // Create Personal-only, Work-only, identical-title per-Space, and globally shared facts.
    let personal_fact = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "home".to_owned(),
            title: "Personal Pet".to_owned(),
            text: "Keeps a rescue greyhound named Clover in Amman".to_owned(),
            project: ProjectChange::In("Homecare".to_owned()),
            space: SpaceChange::Personal,
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    let work_fact = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Work Oncall".to_owned(),
            text: "Rotating Thursday pager schedule for checkout cluster".to_owned(),
            project: ProjectChange::In("Platform".to_owned()),
            space: SpaceChange::In(work_id),
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    let policy_personal = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Deploy Policy".to_owned(),
            text: "Hobby apps ship whenever batteries are charged".to_owned(),
            space: SpaceChange::Personal,
            origin: Some(origin::ASSISTANT.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    let policy_work = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Deploy Policy".to_owned(),
            text: "Production clusters require two approvals on Tuesday".to_owned(),
            space: SpaceChange::In(work_id),
            origin: Some(origin::ASSISTANT.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();
    assert_ne!(policy_personal, policy_work);

    let shared_fact = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "preferences".to_owned(),
            title: "Timezone".to_owned(),
            text: "Operating on UTC+3 Asia Amman time".to_owned(),
            space: SpaceChange::Shared,
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    // Verify GET /api/facts?spaceId=1 vs 2 and enriched Fact metadata.
    let (st, f1_body) = get_json(&router, "/api/facts?spaceId=1", &bearer).await;
    assert_eq!(st, 200);
    let f1: FactsPage = serde_json::from_str(&f1_body).unwrap();
    let f1_ids: Vec<&str> = f1.facts.iter().map(|f| f.id.as_str()).collect();
    assert!(f1_ids.contains(&personal_fact.as_str()), "{f1_ids:?}");
    assert!(f1_ids.contains(&policy_personal.as_str()), "{f1_ids:?}");
    assert!(f1_ids.contains(&shared_fact.as_str()), "{f1_ids:?}");
    assert!(!f1_ids.contains(&work_fact.as_str()), "{f1_ids:?}");
    assert!(!f1_ids.contains(&policy_work.as_str()), "{f1_ids:?}");
    let p_view = f1
        .facts
        .iter()
        .find(|f| f.id.as_str() == personal_fact)
        .unwrap();
    assert_eq!(p_view.scope_id.as_deref(), Some("space:1"));
    assert!(!p_view.shared);
    assert_eq!(p_view.below_threshold, Some(false));
    assert!(p_view.retention_health.is_some());

    let (st, f2_body) = get_json(&router, &format!("/api/facts?spaceId={work_id}"), &bearer).await;
    assert_eq!(st, 200);
    let f2: FactsPage = serde_json::from_str(&f2_body).unwrap();
    let f2_ids: Vec<&str> = f2.facts.iter().map(|f| f.id.as_str()).collect();
    assert!(f2_ids.contains(&work_fact.as_str()), "{f2_ids:?}");
    assert!(f2_ids.contains(&policy_work.as_str()), "{f2_ids:?}");
    assert!(f2_ids.contains(&shared_fact.as_str()), "{f2_ids:?}");
    assert!(!f2_ids.contains(&personal_fact.as_str()), "{f2_ids:?}");
    assert!(!f2_ids.contains(&policy_personal.as_str()), "{f2_ids:?}");
    // Identical titles across Spaces never collided or superseded each other!
    let w_pol = f2
        .facts
        .iter()
        .find(|f| f.id.as_str() == policy_work)
        .unwrap();
    assert!(w_pol.superseded_by.is_none(), "{w_pol:?}");
    assert_eq!(w_pol.space_id, Some(work_id));

    // Verify Space-scoped profiles.
    let (st, p1_body) = get_json(&router, "/api/plugins/memory/profile?spaceId=1", &bearer).await;
    assert_eq!(st, 200);
    let prof1: MemoryProfileResponse = serde_json::from_str(&p1_body).unwrap();
    assert!(prof1.profile_markdown.contains("Hobby apps ship"));
    assert!(
        !prof1
            .profile_markdown
            .contains("Production clusters require")
    );
    assert!(prof1.profile_markdown.contains("UTC+3"));

    let (st, p2_body) = get_json(
        &router,
        &format!("/api/plugins/memory/profile?spaceId={work_id}"),
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let prof2: MemoryProfileResponse = serde_json::from_str(&p2_body).unwrap();
    assert!(
        prof2
            .profile_markdown
            .contains("Production clusters require")
    );
    assert!(!prof2.profile_markdown.contains("Hobby apps ship"));
    assert!(prof2.profile_markdown.contains("UTC+3"));

    // Add Space-scoped cues + chat messages in both Spaces and index recall.
    let (st, _) = post_json(
        &router,
        "/api/plugins/memory/cues",
        &bearer,
        json!({
            "action": "upsert",
            "cueId": "cue-personal-only",
            "title": "Personal Kitchen Reminder",
            "content": "Clover eats kibble at 18:00",
            "spaceId": 1,
            "priority": 90,
        }),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = post_json(
        &router,
        "/api/plugins/memory/cues",
        &bearer,
        json!({
            "action": "upsert",
            "cueId": "cue-work-only",
            "title": "Work Change Window",
            "content": "Checkout deploys freeze Fridays",
            "spaceId": work_id,
            "priority": 90,
        }),
    )
    .await;
    assert_eq!(st, 200);

    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let earlier = clock.now() - SignedDuration::from_hours(48);
    db.messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Household plumbing quote from Tariq is stored in garage binder".to_owned(),
                reply_to: None,
            },
            earlier,
        )
        .await
        .unwrap();
    db.messages()
        .append(
            NewMessage {
                room: work_room_a,
                author: Author::User,
                text: "Checkout cluster uses Envoy sidecars for bluegreen deploys".to_owned(),
                reply_to: None,
            },
            earlier,
        )
        .await
        .unwrap();
    state.recall().unwrap().index().await.unwrap();

    // POST /api/plugins/memory/search enforces Space isolation across both facts and chat.
    let (st, sr1_body) = post_json(
        &router,
        "/api/plugins/memory/search",
        &bearer,
        json!({ "query": "checkout pager schedule Envoy", "spaceId": 1 }),
    )
    .await;
    assert_eq!(st, 200);
    let sr1: MemoryRecallSearchResponse = serde_json::from_str(&sr1_body).unwrap();
    assert!(
        sr1.hits.is_empty(),
        "Space 1 search leaked Space 2 items: {sr1:?}"
    );

    let (st, sr2_body) = post_json(
        &router,
        "/api/plugins/memory/search",
        &bearer,
        json!({ "query": "checkout pager schedule", "spaceId": work_id }),
    )
    .await;
    assert_eq!(st, 200);
    let sr2: MemoryRecallSearchResponse = serde_json::from_str(&sr2_body).unwrap();
    assert!(sr2.hits.iter().any(|h| h.reference == work_fact), "{sr2:?}");

    // ConceptGraph isolation + cross-Space link refusal (400).
    let (st, g1_body) = get_json(&router, "/api/plugins/memory/graph?spaceId=1", &bearer).await;
    assert_eq!(st, 200);
    let g1: MemoryGraphResponse = serde_json::from_str(&g1_body).unwrap();
    assert!(g1.nodes.iter().any(|n| n.concept_id == personal_fact));
    assert!(g1.nodes.iter().any(|n| n.concept_id == shared_fact));
    assert!(!g1.nodes.iter().any(|n| n.concept_id == work_fact));

    let (st, cross_err) = post_json(
        &router,
        "/api/plugins/memory/graph/links",
        &bearer,
        json!({
            "fromConceptId": personal_fact,
            "toConceptId": work_fact,
            "kind": "requires",
            "spaceId": 1,
        }),
    )
    .await;
    assert_eq!(st, 400, "{cross_err}");

    // `before_turn_context` in RoomId::MAIN vs work_room_b isolates facts, cues, and chat episodes.
    let personal_frame = state
        .plugins()
        .hooks()
        .before_turn_context(&TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(20_001),
            prompt_preview:
                "Can we check greyhound Clover and the checkout pager schedule with Envoy sidecars?"
                    .to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 2_000,
        })
        .await;
    let pf_text = personal_frame
        .into_iter()
        .map(|f| f.content)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(pf_text.contains("Personal Kitchen Reminder"), "{pf_text}");
    assert!(pf_text.contains("Clover"), "{pf_text}");
    assert!(!pf_text.contains("Work Change Window"), "{pf_text}");
    assert!(!pf_text.contains("Rotating Thursday pager"), "{pf_text}");
    assert!(!pf_text.contains("Envoy sidecars"), "{pf_text}");

    let work_frame = state
        .plugins()
        .hooks()
        .before_turn_context(&TurnContextInput {
            room: work_room_b,
            message_id: MessageId::new(20_002),
            prompt_preview:
                "Please review Clover greyhound, plumbing quote binder, Envoy sidecars, and \
                 checkout pager schedule together."
                    .to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 2_000,
        })
        .await;
    let wf_text = work_frame
        .into_iter()
        .map(|f| f.content)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(wf_text.contains("Work Change Window"), "{wf_text}");
    assert!(wf_text.contains("Rotating Thursday pager"), "{wf_text}");
    assert!(wf_text.contains("Envoy sidecars"), "{wf_text}");
    assert!(!wf_text.contains("Personal Kitchen Reminder"), "{wf_text}");
    assert!(!wf_text.contains("rescue greyhound"), "{wf_text}");
    assert!(!wf_text.contains("plumbing quote"), "{wf_text}");

    // Verify MCP tools enforce caller room's Space across `facts`, `recall`, `fact_drop`, and
    // `memory_retention_review`.
    let main_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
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
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let main_bearer = format!("Bearer {}", main_token.as_str());
    init_mcp(&router, &main_bearer, 1).await;

    let main_facts: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &main_bearer,
            2,
            "tools/call",
            json!({ "name": "facts", "arguments": {} }),
        )
        .await,
    )
    .unwrap();
    let main_facts_txt = format!("{:?}", main_facts.content);
    assert!(main_facts_txt.contains("Personal Pet"), "{main_facts_txt}");
    assert!(!main_facts_txt.contains("Work Oncall"), "{main_facts_txt}");

    let cross_drop: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &main_bearer,
            3,
            "tools/call",
            json!({ "name": "fact_drop", "arguments": { "id": work_fact } }),
        )
        .await,
    )
    .unwrap();
    assert_eq!(cross_drop.is_error, Some(true), "{cross_drop:?}");

    let cross_review: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &main_bearer,
            4,
            "tools/call",
            json!({
                "name": "memory_retention_review",
                "arguments": { "itemId": work_fact, "outcome": "boost" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_eq!(cross_review.is_error, Some(true), "{cross_review:?}");

    let work_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: work_space,
                scope_id: work_room_a,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                lane: opensecond_core::execution::ExecutionLaneKey::Channel {
                    scope_id: work_room_a,
                    agent_id: opensecond_core::agents::AgentId::MAIN,
                },
                fence_token: 1,
                delegation: None,
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let work_bearer = format!("Bearer {}", work_token.as_str());
    init_mcp(&router, &work_bearer, 1).await;

    let work_set: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &work_bearer,
            2,
            "tools/call",
            json!({
                "name": "fact_set",
                "arguments": {
                    "category": "work",
                    "title": "Service Mesh",
                    "text": "Istio ingress runs mTLS strict mode"
                }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(work_set.is_error, Some(true), "{work_set:?}");

    // The newly written fact belongs automatically to Work Space, not Personal Space.
    let (st, f1_after) = get_json(&router, "/api/facts?spaceId=1", &bearer).await;
    assert_eq!(st, 200);
    assert!(!f1_after.contains("Istio ingress"));
    let (st, f2_after) = get_json(&router, &format!("/api/facts?spaceId={work_id}"), &bearer).await;
    assert_eq!(st, 200);
    assert!(f2_after.contains("Istio ingress"));

    let work_recall: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &work_bearer,
            3,
            "tools/call",
            json!({ "name": "recall", "arguments": { "q": "Clover greyhound" } }),
        )
        .await,
    )
    .unwrap();
    assert!(
        !format!("{:?}", work_recall.content).contains("Clover"),
        "{work_recall:?}"
    );

    state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn memory_concept_graph_links_boost_recall_and_turn_context_within_space() {
    let (dir, clock, _assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let (work_space, work_room, _work_room_b) =
        create_space_with_two_channels(&dir, &clock, "Infra").await;
    let work_id = work_space.get();

    // Disjoint vocabulary between seed and neighbor facts in Space 2, plus a noise fact in Space 1.
    let seed_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Outbox Relay".to_owned(),
            text: "Transactional outbox emits events to Kafka topics".to_owned(),
            project: ProjectChange::In("Broker".to_owned()),
            space: SpaceChange::In(work_id),
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    let neighbor_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Quarantine Sink".to_owned(),
            text: "Poison messages park in deadletter S3 bucket".to_owned(),
            project: ProjectChange::In("Broker".to_owned()),
            space: SpaceChange::In(work_id),
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    let _personal_seed = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "home".to_owned(),
            title: "Mailbox Paint".to_owned(),
            text: "Repainted the porch post in matte black".to_owned(),
            space: SpaceChange::Personal,
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    state.recall().unwrap().index().await.unwrap();

    // Link seed -> neighbor inside Work Space via HTTP API.
    let (st, link_body) = post_json(
        &router,
        "/api/plugins/memory/graph/links",
        &bearer,
        json!({
            "fromConceptId": seed_id,
            "toConceptId": neighbor_id,
            "kind": "requires",
            "weight": 1.6,
            "rationale": "Relay depends on quarantine sink for retries",
            "spaceId": work_id,
        }),
    )
    .await;
    assert_eq!(st, 200, "{link_body}");
    let link_view: MemoryConceptLinkView = serde_json::from_str(&link_body).unwrap();
    assert_eq!(link_view.space_id, Some(work_id));

    // Searching by only "outbox Kafka" expands and boosts the linked Quarantine Sink neighbor.
    let (st, sr_body) = post_json(
        &router,
        "/api/plugins/memory/search",
        &bearer,
        json!({ "query": "transactional outbox Kafka", "spaceId": work_id, "limit": 8 }),
    )
    .await;
    assert_eq!(st, 200, "{sr_body}");
    let sr: MemoryRecallSearchResponse = serde_json::from_str(&sr_body).unwrap();
    let expanded_hit = sr
        .hits
        .iter()
        .find(|h| h.reference == neighbor_id)
        .expect("linked neighbor must appear in recall results");
    assert!(
        expanded_hit.graph_boost.is_some_and(|b| b > 1.0),
        "{expanded_hit:?}"
    );
    assert_eq!(expanded_hit.space_id, Some(work_id));

    // Searching from Personal Space 1 returns nothing from Work's ConceptGraph.
    let (st, personal_body) = post_json(
        &router,
        "/api/plugins/memory/search",
        &bearer,
        json!({ "query": "transactional outbox Kafka", "spaceId": 1, "limit": 8 }),
    )
    .await;
    assert_eq!(st, 200);
    let personal_res: MemoryRecallSearchResponse = serde_json::from_str(&personal_body).unwrap();
    assert!(
        !personal_res.hits.iter().any(|h| h.reference == neighbor_id),
        "{personal_res:?}"
    );

    // Verify `before_turn_context` in `work_room` also expands the linked neighbor cleanly.
    let turn_frames = state
        .plugins()
        .hooks()
        .before_turn_context(&TurnContextInput {
            room: work_room,
            message_id: MessageId::new(21_001),
            prompt_preview: "Inspect the Outbox Relay Kafka lag right now".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 2_000,
        })
        .await;
    let frame_text = turn_frames
        .into_iter()
        .map(|f| f.content)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(frame_text.contains("Outbox Relay"), "{frame_text}");
    assert!(frame_text.contains("Quarantine Sink"), "{frame_text}");

    // Verify MCP `memory_concept_graph` inside `work_room`.
    let work_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: work_space,
                scope_id: work_room,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                lane: opensecond_core::execution::ExecutionLaneKey::Channel {
                    scope_id: work_room,
                    agent_id: opensecond_core::agents::AgentId::MAIN,
                },
                fence_token: 1,
                delegation: None,
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let work_bearer = format!("Bearer {}", work_token.as_str());
    init_mcp(&router, &work_bearer, 1).await;
    let g_tool: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &work_bearer,
            2,
            "tools/call",
            json!({ "name": "memory_concept_graph", "arguments": { "conceptId": seed_id } }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(g_tool.is_error, Some(true));
    assert!(format!("{:?}", g_tool.content).contains("Quarantine Sink"));

    state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn memory_fsrs_forgetting_curve_boost_ignore_and_restart_durability() {
    let (dir, clock, assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let (work_space, work_room, _) =
        create_space_with_two_channels(&dir, &clock, "Operations").await;
    let work_id = work_space.get();

    let ssl_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "SSL Renewal".to_owned(),
            text: "Edge wildcard cert renews via acme-dns webhook".to_owned(),
            space: SpaceChange::In(work_id),
            origin: Some(origin::ASSISTANT.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();
    let legacy_id = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Legacy Flag".to_owned(),
            text: "Feature toggle v1_compat kept during rollout".to_owned(),
            space: SpaceChange::In(work_id),
            origin: Some(origin::ASSISTANT.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    let (st, init_ret_body) = get_json(
        &router,
        &format!("/api/plugins/memory/retention?spaceId={work_id}"),
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let init_ret: MemoryRetentionResponse = serde_json::from_str(&init_ret_body).unwrap();
    assert_eq!(init_ret.items.len(), 2, "{init_ret:?}");
    assert_eq!(init_ret.below_threshold_count, 0);

    // Advance simulated clock 50 days so FSRS-5 forgetting curve drops both below 0.50 floor.
    clock.advance(SignedDuration::from_hours(50 * 24));
    let fresh_bearer = sign_in_bearer(&state).await;

    let (st, decayed_body) = get_json(
        &router,
        &format!("/api/plugins/memory/retention?spaceId={work_id}&belowThreshold=true"),
        &fresh_bearer,
    )
    .await;
    assert_eq!(st, 200);
    let decayed: MemoryRetentionResponse = serde_json::from_str(&decayed_body).unwrap();
    assert_eq!(decayed.below_threshold_count, 2, "{decayed:?}");
    assert!(decayed.items.iter().all(|i| i.health == "due"));
    assert!(
        decayed
            .items
            .iter()
            .all(|i| i.retrievability.is_some_and(|r| r < 0.50))
    );

    // Verify MCP `memory_decaying` surfaces the below-threshold items in `work_room`.
    let work_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: work_space,
                scope_id: work_room,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                lane: opensecond_core::execution::ExecutionLaneKey::Channel {
                    scope_id: work_room,
                    agent_id: opensecond_core::agents::AgentId::MAIN,
                },
                fence_token: 1,
                delegation: None,
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let work_bearer = format!("Bearer {}", work_token.as_str());
    init_mcp(&router, &work_bearer, 1).await;
    let dec_tool: CallToolResult = serde_json::from_value(
        mcp_call_at(
            &router,
            paths::MCP_ROOM,
            &work_bearer,
            2,
            "tools/call",
            json!({ "name": "memory_decaying", "arguments": {} }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(dec_tool.is_error, Some(true));
    assert!(format!("{:?}", dec_tool.content).contains("SSL Renewal"));

    // Boost `ssl_id` back to high stability and full retrievability.
    let ssl_encoded = ssl_id.replace('/', "%2F");
    let (st, boost_body) = post_json(
        &router,
        &format!("/api/plugins/memory/retention/{ssl_encoded}/review"),
        &fresh_bearer,
        json!({ "outcome": "boost", "note": "Still running on edge proxies" }),
    )
    .await;
    assert_eq!(st, 200, "{boost_body}");
    let boost_res: MemoryRetentionReviewResponse = serde_json::from_str(&boost_body).unwrap();
    assert!(!boost_res.item.below_threshold);
    assert!(boost_res.stability_ratio.is_some_and(|r| r > 2.0));
    assert!(boost_res.item.retrievability.is_some_and(|r| r > 0.99));
    assert_eq!(boost_res.item.manual_boost_count, 1);

    // Boost then repeatedly ignore `legacy_id` 3 times -> stability shrinks and crosses drop floor.
    let legacy_encoded = legacy_id.replace('/', "%2F");
    let (st, _) = post_json(
        &router,
        &format!("/api/plugins/memory/retention/{legacy_encoded}/review"),
        &fresh_bearer,
        json!({ "outcome": "boost" }),
    )
    .await;
    assert_eq!(st, 200);
    let mut last_ignore: Option<MemoryRetentionReviewResponse> = None;
    for idx in 1..=3 {
        let (st, ig_body) = post_json(
            &router,
            &format!("/api/plugins/memory/retention/{legacy_encoded}/review"),
            &fresh_bearer,
            json!({ "outcome": "ignore" }),
        )
        .await;
        assert_eq!(st, 200, "{ig_body}");
        let parsed: MemoryRetentionReviewResponse = serde_json::from_str(&ig_body).unwrap();
        assert!(
            parsed.stability_ratio.is_some_and(|r| r < 0.7),
            "{parsed:?}"
        );
        if idx < 3 {
            assert!(!parsed.item.below_threshold, "{parsed:?}");
        }
        last_ignore = Some(parsed);
    }
    let ignored = last_ignore.unwrap();
    assert!(ignored.item.below_threshold, "{ignored:?}");
    assert_eq!(ignored.item.ignore_count, 3);
    assert!(ignored.item.lapses >= 3);

    // Restart cleanly against the same SQLite DB and verify FSRS-5 state + review count persist.
    state.plugins().shutdown(Duration::from_secs(2)).await;
    drop(state);

    let reloaded = setup_app_in(&dir, Arc::clone(&clock), Arc::clone(&assistant)).await;
    let bearer2 = sign_in_bearer(&reloaded).await;
    let router2 = opensecond_server::app::router(reloaded.clone(), Duration::from_secs(10));

    let (st, sum_body) = get_json(&router2, "/api/plugins/memory/summary", &bearer2).await;
    assert_eq!(st, 200);
    let sum: MemorySummaryResponse = serde_json::from_str(&sum_body).unwrap();
    assert!(sum.mnemonic.concepts >= 2);
    assert_eq!(sum.mnemonic.reviews_recorded, 5);
    assert_eq!(sum.mnemonic.below_threshold_items, 1);

    let (st, ret_after_body) = get_json(
        &router2,
        &format!("/api/plugins/memory/retention?spaceId={work_id}"),
        &bearer2,
    )
    .await;
    assert_eq!(st, 200);
    let ret_after: MemoryRetentionResponse = serde_json::from_str(&ret_after_body).unwrap();
    let legacy_after = ret_after
        .items
        .iter()
        .find(|i| i.item_id == legacy_id)
        .unwrap();
    assert!(legacy_after.below_threshold);
    assert_eq!(legacy_after.ignore_count, 3);
    let ssl_after = ret_after
        .items
        .iter()
        .find(|i| i.item_id == ssl_id)
        .unwrap();
    assert!(!ssl_after.below_threshold);
    assert_eq!(ssl_after.manual_boost_count, 1);

    reloaded.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn memory_forget_and_drop_purge_mnemonic_graph_and_retention_rows() {
    let (dir, clock, assistant, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let id_drop = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Temp Staging Host".to_owned(),
            text: "Ephemeral staging VM on staging-vm-04.internal".to_owned(),
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    let forget_text = "Confidential cobalt allergy clinical note".to_owned();
    let id_forget = state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "health".to_owned(),
            title: "Cobalt Sensitivity".to_owned(),
            text: forget_text.clone(),
            origin: Some(origin::OWNER.to_owned()),
            ..SetFact::default()
        })
        .await
        .unwrap();

    // Link them in ConceptGraph and record FSRS-5 reviews on both.
    let (st, _) = post_json(
        &router,
        "/api/plugins/memory/graph/links",
        &bearer,
        json!({
            "fromConceptId": id_drop,
            "toConceptId": id_forget,
            "kind": "contrasts_with",
        }),
    )
    .await;
    assert_eq!(st, 200);

    for item in [&id_drop, &id_forget] {
        let encoded = item.replace('/', "%2F");
        let (st, _) = post_json(
            &router,
            &format!("/api/plugins/memory/retention/{encoded}/review"),
            &bearer,
            json!({ "outcome": "good" }),
        )
        .await;
        assert_eq!(st, 200);
    }

    // Drop the first fact and forget-everywhere the second.
    state.facts().unwrap().drop_fact(&id_drop).await.unwrap();
    let (words, keys) = distinctive(&forget_text, |_| {
        opensecond_core::memory::forget::Rarity::Key
    });
    state
        .facts()
        .unwrap()
        .forget(&id_forget, &words, &keys)
        .await
        .unwrap();

    // Reboot against the same SQLite DB so any un-purged row would re-hydrate.
    state.plugins().shutdown(Duration::from_secs(2)).await;
    drop(state);

    let reloaded = setup_app_in(&dir, Arc::clone(&clock), Arc::clone(&assistant)).await;
    let bearer2 = sign_in_bearer(&reloaded).await;
    let router2 = opensecond_server::app::router(reloaded.clone(), Duration::from_secs(10));

    let (st, graph_body) = get_json(&router2, "/api/plugins/memory/graph", &bearer2).await;
    assert_eq!(st, 200);
    let graph: MemoryGraphResponse = serde_json::from_str(&graph_body).unwrap();
    assert!(graph.nodes.is_empty(), "{graph:?}");
    assert!(graph.links.is_empty(), "{graph:?}");

    let (st, ret_body) = get_json(&router2, "/api/plugins/memory/retention", &bearer2).await;
    assert_eq!(st, 200);
    let ret: MemoryRetentionResponse = serde_json::from_str(&ret_body).unwrap();
    assert!(ret.items.is_empty(), "{ret:?}");

    let (st, sum_body) = get_json(&router2, "/api/plugins/memory/summary", &bearer2).await;
    assert_eq!(st, 200);
    let sum: MemorySummaryResponse = serde_json::from_str(&sum_body).unwrap();
    assert_eq!(sum.mnemonic.concepts, 0);
    assert_eq!(sum.mnemonic.links, 0);
    assert_eq!(sum.mnemonic.retention_items, 0);
    assert_eq!(sum.mnemonic.reviews_recorded, 0);

    reloaded.plugins().shutdown(Duration::from_secs(2)).await;
}
