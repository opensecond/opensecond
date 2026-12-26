//! End-to-end integration tests for `opensecond-plugin-briefings` (`ADR 0042` Phase 2a) in a
//! standalone test binary so `tests/server` and `tests/server_routes` unwind tables remain small.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-step Briefings workflows concisely"
)]

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::civil::Weekday;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::mcp::{CallToolResult, InitializeResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginLiveEvent, PluginSlotKind, PluginsPage};
use opensecond_core::task::{TaskId, Who};
use opensecond_core::{Clock as _, DeviceDetails, ManualClock, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_briefings::BRIEFINGS_PLUGIN_ID;
use opensecond_plugin_briefings::dto::{
    BriefingsConfigView, BriefingsDigestResponse, BriefingsRunsResponse, BriefingsSummaryResponse,
};
use opensecond_plugin_sdk::{SignalEvent, SignalUrgency};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::calendar::{CalendarError, CalendarProvider};
use opensecond_server::services::learning::LogCorrection;
use opensecond_server::services::personal::PersonalDependencies;
use opensecond_server::services::routines::Routine;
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
            live.doing("Preparing brief");
            self.notify.notify_waiters();
            Ok(Some("Briefings response acknowledged.".to_owned()))
        })
    }
}

#[derive(Debug, Default)]
struct MockCalendarProvider {
    events: Mutex<Vec<Value>>,
}

impl MockCalendarProvider {
    fn set_events(&self, events: Vec<Value>) {
        *self.events.lock().unwrap() = events;
    }
}

impl CalendarProvider for MockCalendarProvider {
    fn events(
        &self,
        _days: i64,
        _from: String,
        _to: String,
        _wait: Duration,
    ) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async move { Ok(Value::Array(self.events.lock().unwrap().clone())) })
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
    calendar: Arc<MockCalendarProvider>,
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
            calendar,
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

async fn setup_app_at(
    now: Timestamp,
) -> (
    TempDir,
    Arc<ManualClock>,
    Arc<RecordingAssistant>,
    Arc<MockCalendarProvider>,
    AppState,
) {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(now));
    let assistant = Arc::new(RecordingAssistant::default());
    let calendar = Arc::new(MockCalendarProvider::default());
    let state = setup_app_in(
        &dir,
        Arc::clone(&clock),
        Arc::clone(&assistant),
        Arc::clone(&calendar),
    )
    .await;
    (dir, clock, assistant, calendar, state)
}

async fn setup_app() -> (
    TempDir,
    Arc<ManualClock>,
    Arc<RecordingAssistant>,
    Arc<MockCalendarProvider>,
    AppState,
) {
    let now: Timestamp = "2026-12-06T09:00:00Z".parse().unwrap();
    setup_app_at(now).await
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("briefings-test-desktop"),
            Some("Test"),
            Some("briefings-device-1"),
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

async fn mcp_call_raw(
    router: &Router,
    agent_bearer: &str,
    id: u64,
    method: &str,
    params: Value,
) -> RpcResponse {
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
    serde_json::from_str(&body).unwrap()
}

async fn mcp_call(
    router: &Router,
    agent_bearer: &str,
    id: u64,
    method: &str,
    params: Value,
) -> Value {
    let rpc = mcp_call_raw(router, agent_bearer, id, method, params).await;
    assert!(
        rpc.result.is_some(),
        "expected result on {method}, got error {:?}",
        rpc.error
    );
    rpc.result.unwrap()
}

async fn wait_for_briefings_sse_event(
    sse_body: &mut Body,
    expected_topic: &str,
) -> PluginLiveEvent {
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
                    if parsed.plugin_id == BRIEFINGS_PLUGIN_ID && parsed.topic == expected_topic {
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
        "timed out waiting for briefings SSE plugin_event '{expected_topic}'"
    );
    res.unwrap()
}

#[tokio::test]
async fn briefings_plugin_discovery_and_persistence_across_reloads() {
    let (dir, clock, assistant, calendar, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let (plugins_status, plugins_body) = get_json(&router, paths::PLUGINS, &bearer).await;
    assert_eq!(plugins_status, 200);
    let page: PluginsPage = serde_json::from_str(&plugins_body).unwrap();
    let briefings = page
        .plugins
        .iter()
        .find(|p| p.id == BRIEFINGS_PLUGIN_ID)
        .expect("briefings built-in plugin registered");
    assert!(briefings.enabled);
    assert_eq!(
        briefings.route_prefix.as_deref(),
        Some("/api/plugins/briefings")
    );
    assert_eq!(briefings.ui_slots.len(), 2);
    assert!(
        briefings
            .ui_slots
            .iter()
            .any(|s| s.slot == PluginSlotKind::SettingsPanel && s.slot_id == "briefings-settings")
    );
    assert!(
        briefings
            .ui_slots
            .iter()
            .any(|s| s.slot == PluginSlotKind::SidebarSection && s.slot_id == "briefings-sidebar")
    );
    assert_eq!(briefings.health.status, PluginHealthStatus::Healthy);

    // Mutate configuration, create manual prep, and persist a pinned digest.
    let (st, cfg_body) = post_json(
        &router,
        "/api/plugins/briefings/config",
        &bearer,
        json!({
            "contextTokenBudget": 480,
            "reportDigestEnabled": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let cfg: BriefingsConfigView = serde_json::from_str(&cfg_body).unwrap();
    assert_eq!(cfg.context_token_budget, 480);
    assert!(cfg.report_digest_enabled);

    let (st, prep_body) = post_json(
        &router,
        "/api/plugins/briefings/preps",
        &bearer,
        json!({
            "action": "create",
            "meetingTitle": "Quarterly Planning",
            "meetingStart": "2026-12-06T10:00:00Z",
            "location": "Studio B",
            "peopleCount": 4,
            "notes": "Review Q1 milestones"
        }),
    )
    .await;
    assert_eq!(st, 200);
    let prep_summary: BriefingsSummaryResponse = serde_json::from_str(&prep_body).unwrap();
    assert_eq!(prep_summary.active_preps_count, 1);
    assert_eq!(
        prep_summary.active_preps[0].meeting_title,
        "Quarterly Planning"
    );

    let (st, digest_body) = post_json(
        &router,
        "/api/plugins/briefings/digests",
        &bearer,
        json!({
            "kind": "morning_brief",
            "roomId": 1,
            "persist": true,
            "includeInContext": true
        }),
    )
    .await;
    assert_eq!(st, 200);
    let digest: BriefingsDigestResponse = serde_json::from_str(&digest_body).unwrap();
    assert!(digest.persisted);
    assert!(digest.include_in_context);
    assert!(digest.run_id.is_some());

    // Reboot AppState on the same SQLite database and verify full persistence.
    drop(router);
    drop(state);
    let reloaded = setup_app_in(&dir, clock, assistant, calendar).await;
    let bearer2 = sign_in_bearer(&reloaded).await;
    let router2 = opensecond_server::app::router(reloaded, Duration::from_secs(10));

    let (st, summary2_body) = get_json(&router2, "/api/plugins/briefings/summary", &bearer2).await;
    assert_eq!(st, 200);
    let summary2: BriefingsSummaryResponse = serde_json::from_str(&summary2_body).unwrap();
    assert_eq!(summary2.config.context_token_budget, 480);
    assert_eq!(summary2.active_preps_count, 1);
    assert_eq!(summary2.active_preps[0].meeting_title, "Quarterly Planning");

    let (st, runs_body) = get_json(
        &router2,
        "/api/plugins/briefings/runs?kind=morning_brief&limit=10",
        &bearer2,
    )
    .await;
    assert_eq!(st, 200);
    let runs: BriefingsRunsResponse = serde_json::from_str(&runs_body).unwrap();
    assert_eq!(runs.runs.len(), 1);
    assert!(runs.runs[0].include_in_context);
}

#[tokio::test]
async fn meeting_prep_shim_delegates_to_plugin_and_respects_toggles() {
    let (_dir, clock, _assistant, calendar, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let now = clock.now();
    let meeting_start = (now + SignedDuration::from_mins(50)).to_string();
    let meeting_end = (now + SignedDuration::from_mins(80)).to_string();
    let focus_start = (now + SignedDuration::from_mins(55)).to_string();
    let focus_end = (now + SignedDuration::from_mins(75)).to_string();
    let later_start = (now + SignedDuration::from_hours(3)).to_string();
    let later_end = (now + SignedDuration::from_hours(4)).to_string();

    calendar.set_events(vec![
        json!({
            "calendar": "Work",
            "title": "Architecture Sync",
            "start": meeting_start,
            "end": meeting_end,
            "location": "Boardroom A",
            "people": 3,
            "notes": "Review schemas",
            "allDay": false
        }),
        json!({
            "calendar": "Work",
            "title": "Focus Time",
            "start": focus_start,
            "end": focus_end,
            "people": 0,
            "allDay": false
        }),
        json!({
            "calendar": "Work",
            "title": "Late Sync",
            "start": later_start,
            "end": later_end,
            "people": 2,
            "allDay": false
        }),
    ]);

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

    let created = state.meeting_prep().unwrap().tick().await.unwrap();
    assert_eq!(created, 1);

    let prep_evt = wait_for_briefings_sse_event(&mut sse_body, "prep_created").await;
    assert_eq!(prep_evt.payload["meetingTitle"], "Architecture Sync");

    // Second tick in same window deduplicates existing prep.
    let deduped = state.meeting_prep().unwrap().tick().await.unwrap();
    assert_eq!(deduped, 0);

    let (st, summary_body) = get_json(&router, "/api/plugins/briefings/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: BriefingsSummaryResponse = serde_json::from_str(&summary_body).unwrap();
    assert_eq!(summary.active_preps_count, 1);
    assert_eq!(summary.upcoming_meetings_count, 1);
    assert_eq!(summary.active_preps[0].meeting_title, "Architecture Sync");
    assert!(summary.active_preps[0].task_id.is_some());
    assert!(
        summary
            .recent_runs
            .iter()
            .any(|r| r.kind == "meeting_prep" && r.status == "dispatched")
    );

    // Disable via plugin HTTP config endpoint -> shim honors override.
    let (st, _) = post_json(
        &router,
        "/api/plugins/briefings/config",
        &bearer,
        json!({ "meetingPrepEnabled": false }),
    )
    .await;
    assert_eq!(st, 200);
    assert!(!state.meeting_prep().unwrap().is_enabled().await.unwrap());

    // Advance clock past CalendarService's 1m read_mac cache and add another meeting.
    clock.advance(SignedDuration::from_secs(65));
    let sec_start = (clock.now() + SignedDuration::from_mins(50)).to_string();
    let sec_end = (clock.now() + SignedDuration::from_mins(80)).to_string();
    calendar.set_events(vec![json!({
        "calendar": "Work",
        "title": "Security Sync",
        "start": sec_start,
        "end": sec_end,
        "people": 2,
        "allDay": false
    })]);
    assert_eq!(state.meeting_prep().unwrap().tick().await.unwrap(), 0);

    // Re-enable via MCP tool `set_routines` -> shim + plugin config stay synchronized.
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
    let _: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            1,
            "tools/call",
            json!({
                "name": "set_routines",
                "arguments": { "meeting_prep": true }
            }),
        )
        .await,
    )
    .unwrap();
    assert!(state.meeting_prep().unwrap().is_enabled().await.unwrap());
    assert_eq!(state.meeting_prep().unwrap().tick().await.unwrap(), 1);

    // Disable via shim directly -> summary config reflects toggle.
    state
        .meeting_prep()
        .unwrap()
        .set_enabled(false)
        .await
        .unwrap();
    let (st, after_body) = get_json(&router, "/api/plugins/briefings/summary", &bearer).await;
    assert_eq!(st, 200);
    let after: BriefingsSummaryResponse = serde_json::from_str(&after_body).unwrap();
    assert!(!after.config.meeting_prep_enabled);
}

#[tokio::test]
async fn nightly_shim_delegates_to_plugin_and_records_runs() {
    let sunday_now: Timestamp = "2026-12-06T04:00:00Z".parse().unwrap();
    assert_eq!(
        sunday_now.to_zoned_datetime(TimeZone::UTC).weekday(),
        Weekday::Sunday
    );
    let (_dir, _clock, assistant, _calendar, state) = setup_app_at(sunday_now).await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let trial_start = (sunday_now - SignedDuration::from_hours(13 * 24 + 12)).to_string();
    let recent_repeat = (sunday_now - SignedDuration::from_hours(2)).to_string();

    // 1) Quiet rule near end of trial -> promoted cleanly.
    let kept_id = state
        .learning()
        .unwrap()
        .log(LogCorrection {
            said: "Header typography was too small".to_owned(),
            wrong: "Used 10pt heading font".to_owned(),
            lesson: Some("Always format headers in 12pt monospace".to_owned()),
            lesson_to_owner: Some("Format headers in 12pt monospace.".to_owned()),
            at: Some(trial_start.clone()),
        })
        .await
        .unwrap();

    // 2) Repeated rule with overlapping mistake -> held on weekly card.
    let held_id = state
        .learning()
        .unwrap()
        .log(LogCorrection {
            said: "Wrong deploy region selected".to_owned(),
            wrong: "Deployed API service to us-west".to_owned(),
            lesson: Some("Always deploy API service to eu-central".to_owned()),
            lesson_to_owner: Some("Deploy API service to eu-central.".to_owned()),
            at: Some(trial_start),
        })
        .await
        .unwrap();
    state
        .learning()
        .unwrap()
        .log(LogCorrection {
            said: "API service deployed to wrong region again".to_owned(),
            wrong: "Deployed API service outside eu-central".to_owned(),
            lesson: None,
            lesson_to_owner: None,
            at: Some(recent_repeat),
        })
        .await
        .unwrap();

    // 3) Untriaged noticed candidate -> queued for triage in Main.
    let noticed = state
        .learning()
        .unwrap()
        .notice(
            "No, you didn't check the migration script before running tests",
            Some("Finished updating"),
        )
        .await
        .unwrap();
    assert!(noticed.is_some());

    let night = state.nightly().unwrap().run().await.unwrap();
    assert_eq!(night.kept, vec![kept_id]);
    assert_eq!(night.held, vec![held_id]);
    assert!(night.triage >= 1);
    assert!(night.weekly);
    assert!(night.asked.is_some());

    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    let prompts = assistant.prompts();
    assert_ne!(prompts.first(), None, "expected Main room nightly prompt");
    let nightly_prompt = prompts.last().unwrap();
    assert!(
        nightly_prompt.contains("Nightly memory review")
            || nightly_prompt.contains("What I learned"),
        "{nightly_prompt}"
    );

    let (st, runs_body) = get_json(
        &router,
        "/api/plugins/briefings/runs?kind=nightly_review&limit=5",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let runs: BriefingsRunsResponse = serde_json::from_str(&runs_body).unwrap();
    assert_eq!(runs.runs.len(), 1);
    assert_eq!(runs.runs[0].kind, "nightly_review");
    assert!(runs.runs[0].summary.contains("Kept 1 quiet trial(s)"));
    assert!(runs.runs[0].summary.contains("held 1 repeated trial(s)"));

    // Bidirectional toggle sync via POST /api/settings and POST /api/plugins/briefings/config.
    let (st, _) = post_json(
        &router,
        paths::SETTINGS,
        &bearer,
        json!({ "memoryNightly": false }),
    )
    .await;
    assert_eq!(st, 200);
    assert!(!state.nightly().unwrap().is_on().await.unwrap());

    let (st, summary_body) = get_json(&router, "/api/plugins/briefings/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: BriefingsSummaryResponse = serde_json::from_str(&summary_body).unwrap();
    assert!(!summary.config.nightly_review_enabled);

    let (st, _) = post_json(
        &router,
        "/api/plugins/briefings/config",
        &bearer,
        json!({ "nightlyReviewEnabled": true }),
    )
    .await;
    assert_eq!(st, 200);
    assert!(state.nightly().unwrap().is_on().await.unwrap());
}

#[tokio::test]
async fn report_log_shim_shares_tracker_with_briefings_digest() {
    let (_dir, clock, _assistant, _calendar, state) = setup_app().await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    let peer_ip = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7));
    let peer = Some(peer_ip);
    assert!(state.report_log().note(peer, "/api/state"));
    assert!(!state.report_log().note(peer, "/api/tasks"));

    clock.advance(SignedDuration::from_mins(60));
    assert!(state.report_log().note(peer, "/api/settings"));

    let bearer = sign_in_bearer(&state).await;
    let (st, summary_body) = get_json(&router, "/api/plugins/briefings/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: BriefingsSummaryResponse = serde_json::from_str(&summary_body).unwrap();
    assert_eq!(summary.report_digest.total_noted, 2);
    assert_eq!(summary.report_digest.total_suppressed, 1);
    assert_eq!(summary.report_digest.unique_peers, 1);
    assert_eq!(summary.report_digest.recent.len(), 2);

    let (st, digest_body) = post_json(
        &router,
        "/api/plugins/briefings/digests",
        &bearer,
        json!({
            "kind": "report_digest",
            "persist": false
        }),
    )
    .await;
    assert_eq!(st, 200);
    let digest: BriefingsDigestResponse = serde_json::from_str(&digest_body).unwrap();
    assert!(!digest.persisted);
    assert!(digest.markdown.contains(&peer_ip.to_string()));
    assert!(digest.markdown.contains("Total noted hits: 2"));
    assert!(digest.markdown.contains("Hourly suppressed repeats: 1"));
}

#[tokio::test]
async fn hooks_before_turn_context_task_event_and_signal_event() {
    let (_dir, clock, assistant, calendar, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));

    // 1) Fresh workspace injects zero Briefings context frames.
    state
        .talk()
        .talk(RoomId::MAIN, "Hello assistant".to_owned(), None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;
    let fresh_prompts = assistant.prompts();
    assert_eq!(fresh_prompts.len(), 1);
    assert!(!fresh_prompts[0].contains("(briefings:"));

    // 2) Create upcoming meeting prep + pinned morning brief digest -> before_turn_context
    //    injects compact bounded frame quickly (< 150ms).
    let now = clock.now();
    calendar.set_events(vec![json!({
        "calendar": "Work",
        "title": "Design Review",
        "start": (now + SignedDuration::from_mins(45)).to_string(),
        "end": (now + SignedDuration::from_mins(75)).to_string(),
        "location": "Main Conference",
        "people": 4,
        "allDay": false
    })]);
    assert_eq!(state.meeting_prep().unwrap().tick().await.unwrap(), 1);

    let (st, _) = post_json(
        &router,
        "/api/plugins/briefings/digests",
        &bearer,
        json!({
            "kind": "morning_brief",
            "roomId": 1,
            "persist": true,
            "includeInContext": true
        }),
    )
    .await;
    assert_eq!(st, 200);

    let turn_started = Instant::now();
    state
        .talk()
        .talk(
            RoomId::MAIN,
            "What is next on my schedule?".to_owned(),
            None,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), assistant.notify.notified())
        .await
        .unwrap();
    assert!(turn_started.elapsed() < Duration::from_millis(150) * 5);
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let prompts = assistant.prompts();
    assert_eq!(prompts.len(), 2);
    let injected = &prompts[1];
    assert!(injected.starts_with("[Plugin Context]"), "{injected}");
    assert!(
        injected.contains("(briefings:briefings-active)"),
        "{injected}"
    );
    assert!(injected.contains("Design Review"), "{injected}");
    assert!(injected.contains("Morning Brief"), "{injected}");

    // 3) Completing the linked prep task fires on_task_event and closes the active prep.
    let (st, summary_body) = get_json(&router, "/api/plugins/briefings/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: BriefingsSummaryResponse = serde_json::from_str(&summary_body).unwrap();
    assert_eq!(summary.active_preps_count, 1);
    assert!(summary.context_frames_served >= 1);
    let prep_task_id = summary.active_preps[0].task_id.unwrap();

    state
        .tasks()
        .done(
            TaskId::new(prep_task_id),
            "Prepared talking points",
            Who::Person,
        )
        .await
        .unwrap();
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let (st, after_task_body) = get_json(&router, "/api/plugins/briefings/summary", &bearer).await;
    assert_eq!(st, 200);
    let after_task: BriefingsSummaryResponse = serde_json::from_str(&after_task_body).unwrap();
    assert_eq!(after_task.active_preps_count, 0);
    assert!(after_task.task_events_observed >= 1);

    // 4) on_signal_event captures routine triggers & calendar signals while ignoring noise.
    let local = clock.now().to_zoned_datetime(TimeZone::UTC);
    let at_hh_mm = format!("{:02}:{:02}", local.hour(), local.minute());
    state
        .routines()
        .unwrap()
        .set(
            Some(&[Routine {
                at: at_hh_mm,
                what: "Send morning brief".to_owned(),
                day: None,
            }]),
            None,
        )
        .await
        .unwrap();
    let woke = state.routines().unwrap().tick(state.rooms()).await.unwrap();
    assert_eq!(woke, 1);

    state.plugins().hooks().on_signal_event(SignalEvent {
        id: "cal-alert-1".to_owned(),
        source: "calendar".to_owned(),
        kind: "meeting".to_owned(),
        room: Some(RoomId::MAIN),
        actor: None,
        timestamp: clock.now(),
        urgency: SignalUrgency::High,
        summary: "Updated meeting invite for Design Review".to_owned(),
        payload: json!({ "event": "Design Review" }),
    });
    state.plugins().hooks().on_signal_event(SignalEvent {
        id: "noise-ping-1".to_owned(),
        source: "messaging:chat".to_owned(),
        kind: "ping".to_owned(),
        room: Some(RoomId::MAIN),
        actor: None,
        timestamp: clock.now(),
        urgency: SignalUrgency::Low,
        summary: "Unrelated ping".to_owned(),
        payload: json!({}),
    });
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let (st, sig_body) = get_json(&router, "/api/plugins/briefings/summary", &bearer).await;
    assert_eq!(st, 200);
    let sig_summary: BriefingsSummaryResponse = serde_json::from_str(&sig_body).unwrap();
    assert_eq!(sig_summary.signals_count, 2);
    assert!(
        sig_summary
            .recent_signals
            .iter()
            .any(|s| s.source == "routine" && s.classified_as == "routine_trigger")
    );
    assert!(
        sig_summary
            .recent_signals
            .iter()
            .any(|s| s.source == "calendar" && s.classified_as == "calendar_trigger")
    );
    assert!(
        !sig_summary
            .recent_signals
            .iter()
            .any(|s| s.signal_id == "noise-ping-1")
    );
}

#[tokio::test]
async fn mcp_tools_list_and_invoke_briefings_tools() {
    let (_dir, _clock, _assistant, _calendar, state) = setup_app().await;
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
    let unique_names: BTreeSet<&str> = tools_list.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(unique_names.len(), tools_list.tools.len());
    let more_desc = tools_list
        .tools
        .iter()
        .find(|t| t.name == "more_tools")
        .map_or_default(|t| t.description.as_str());
    for expected in [
        "briefings_status",
        "briefings_generate_digest",
        "briefings_configure",
        "briefings_prep_action",
        "set_routines",
    ] {
        assert!(
            !unique_names.contains(expected),
            "{expected} should be lazy, not eager"
        );
        assert!(
            more_desc
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|tok| tok == expected),
            "missing tool {expected} from more_tools: {more_desc}"
        );
    }

    let cfg_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            3,
            "tools/call",
            json!({
                "name": "briefings_configure",
                "arguments": { "contextTokenBudget": 420 }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(cfg_res.is_error, Some(true));

    let prep_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            4,
            "tools/call",
            json!({
                "name": "briefings_prep_action",
                "arguments": {
                    "action": "create",
                    "dedupKey": "Roadshow@2026-12-06T12:00:00Z",
                    "meetingTitle": "Roadshow",
                    "meetingStart": "2026-12-06T12:00:00Z"
                }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(prep_res.is_error, Some(true));

    let digest_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            5,
            "tools/call",
            json!({
                "name": "briefings_generate_digest",
                "arguments": { "kind": "evening_wrap", "persist": true }
            }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(digest_res.is_error, Some(true));

    let status_res: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            6,
            "tools/call",
            json!({ "name": "briefings_status", "arguments": {} }),
        )
        .await,
    )
    .unwrap();
    assert_ne!(status_res.is_error, Some(true));
    let status_text = format!("{:?}", status_res.content);
    assert!(status_text.contains("Roadshow"));
    assert!(status_text.contains("420"));

    // Invalid inputs yield clean tool errors rather than crashing.
    let bad_digest: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            7,
            "tools/call",
            json!({
                "name": "briefings_generate_digest",
                "arguments": { "kind": "unknown_kind" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_eq!(bad_digest.is_error, Some(true));

    let missing_prep: CallToolResult = serde_json::from_value(
        mcp_call(
            &router,
            &agent_bearer,
            8,
            "tools/call",
            json!({
                "name": "briefings_prep_action",
                "arguments": { "action": "complete", "dedupKey": "missing@none" }
            }),
        )
        .await,
    )
    .unwrap();
    assert_eq!(missing_prep.is_error, Some(true));
}

#[tokio::test]
async fn briefings_openapi_routes_cover_every_documented_status() {
    let (_dir, _clock, _assistant, _calendar, state) = setup_app().await;
    let bearer = sign_in_bearer(&state).await;
    let router = opensecond_server::app::router(state, Duration::from_secs(10));

    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/briefings/") {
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

    // Unauthenticated 401 on all 5 Briefings endpoints.
    for (method, path) in [
        ("GET", "/api/plugins/briefings/summary"),
        ("GET", "/api/plugins/briefings/runs"),
        ("POST", "/api/plugins/briefings/config"),
        ("POST", "/api/plugins/briefings/digests"),
        ("POST", "/api/plugins/briefings/preps"),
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

    // GET /summary 200
    let (st, body) = get_json(&router, "/api/plugins/briefings/summary", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/briefings/summary", st, &body);

    // GET /runs 200 & 400
    let (st, body) = get_json(&router, "/api/plugins/briefings/runs?limit=5", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/briefings/runs", st, &body);
    let (st, body) = get_json(&router, "/api/plugins/briefings/runs?limit=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/briefings/runs", st, &body);

    // POST /config 200 & 400
    let (st, body) = post_json(
        &router,
        "/api/plugins/briefings/config",
        &bearer,
        json!({ "contextTokenBudget": 320 }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/briefings/config", st, &body);
    let (st, body) = post_json(
        &router,
        "/api/plugins/briefings/config",
        &bearer,
        json!({ "contextTokenBudget": 10 }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/briefings/config", st, &body);

    // POST /digests 200 & 400
    let (st, body) = post_json(
        &router,
        "/api/plugins/briefings/digests",
        &bearer,
        json!({ "kind": "morning_brief", "persist": true }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/briefings/digests", st, &body);
    let (st, body) = post_json(
        &router,
        "/api/plugins/briefings/digests",
        &bearer,
        json!({ "kind": "unknown_kind" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/briefings/digests", st, &body);

    // POST /preps 200, 400, 404
    let (st, body) = post_json(
        &router,
        "/api/plugins/briefings/preps",
        &bearer,
        json!({
            "action": "create",
            "dedupKey": "OpenAPI Check@2026-12-06T11:00:00Z",
            "meetingTitle": "OpenAPI Check",
            "meetingStart": "2026-12-06T11:00:00Z"
        }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/briefings/preps", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/briefings/preps",
        &bearer,
        json!({ "action": "bogus" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/briefings/preps", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/briefings/preps",
        &bearer,
        json!({ "action": "complete", "dedupKey": "missing@none" }),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", "/api/plugins/briefings/preps", st, &body);

    assert_eq!(observed, expected_statuses);
}

#[tokio::test]
async fn a_morning_brief_says_what_it_skipped_while_a_calendar_needs_sign_in() {
    let (dir, clock, _assistant, _calendar, state) = setup_app().await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let bearer = sign_in_bearer(&state).await;
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let links = db.dependencies();
    links
        .declare(
            opensecond_db::SubjectKind::Routine,
            "morning_brief",
            &[(
                "google-calendar:work".to_owned(),
                "read_calendar".to_owned(),
            )]
            .into_iter()
            .collect(),
            clock.now(),
        )
        .await
        .unwrap();
    let brief = |router: Router, bearer: String| async move {
        let (st, body) = post_json(
            &router,
            "/api/plugins/briefings/digests",
            &bearer,
            json!({ "kind": "morning_brief", "persist": false }),
        )
        .await;
        assert_eq!(st, 200, "{body}");
        serde_json::from_str::<BriefingsDigestResponse>(&body)
            .unwrap()
            .markdown
    };
    let quiet = brief(router.clone(), bearer.clone()).await;
    assert!(!quiet.contains("Skipped"), "{quiet}");

    links
        .put_outage(&opensecond_db::ConnectionOutage {
            connection_id: "google-calendar:work".to_owned(),
            reason: "auth_expired".to_owned(),
            label: "Work Calendar".to_owned(),
            since: clock.now(),
            alert_task: None,
            alert_snoozed: false,
        })
        .await
        .unwrap();
    let skipped = brief(router, bearer).await;
    assert!(
        skipped.contains("- Skipped calendar check because Work Calendar needs sign-in."),
        "{skipped}"
    );
}
