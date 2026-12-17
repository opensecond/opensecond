//! End-to-end integration tests for `opensecond-plugin-wake` in its own test binary.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-step Wake gate workflows concisely"
)]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::{SignedDuration, Timestamp};
use opensecond_core::wake::ASK_LINE;
use opensecond_core::{Clock as _, DeviceDetails, ManualClock, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_sdk::OpenSecondPlugin;
use opensecond_plugin_wake::WakePlugin;
use opensecond_plugin_wake::dto::{
    WakeConfigView, WakeFitApplyResponse, WakeFitResponse, WakeReceiptsResponse,
    WakeSummaryResponse,
};
use opensecond_plugin_wake::gate::WakeMode;
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::Notify;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct ConfigurableAssistant {
    prompts: Mutex<Vec<String>>,
    notify: Notify,
}

impl Assistant for ConfigurableAssistant {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            let prompt = turn.prompt.clone();
            self.prompts.lock().unwrap().push(prompt.clone());
            live.doing("Reading wake batch");
            self.notify.notify_waiters();
            if prompt.contains("Reply please") {
                Ok(Some("Handled turn cleanly.".to_owned()))
            } else {
                Ok(None)
            }
        })
    }
}

struct WakeHarness {
    dir: TempDir,
    clock: Arc<ManualClock>,
    db: Database,
    assistant: Arc<ConfigurableAssistant>,
    state: AppState,
    router: Router,
    bearer: String,
}

impl WakeHarness {
    async fn boot_fresh() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(
            "2026-12-10T10:00:00Z".parse::<Timestamp>().unwrap(),
        ));
        Self::boot_in(dir, clock).await
    }

    async fn boot_in(dir: TempDir, clock: Arc<ManualClock>) -> Self {
        let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let assistant = Arc::new(ConfigurableAssistant::default());
        let deps = Dependencies {
            clock: Arc::clone(&clock) as _,
            random: Arc::new(OsRandom),
            assistant: Arc::clone(&assistant) as Arc<dyn Assistant>,
            secrets_dir: dir.path().join("secrets"),
            home: Some(dir.path().join("home")),
            plugins: vec![Arc::new(WakePlugin::new()) as Arc<dyn OpenSecondPlugin>],
            ..Dependencies::default()
        };
        let state = AppState::new(&db, deps, AuthMode::Enforce);
        state.plugins().boot().await.unwrap();
        let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
        let session = state
            .auth()
            .open_session(&DeviceDetails::new(
                Some("wake-test-desktop"),
                Some("Test"),
                Some("wake-device-1"),
            ))
            .await
            .unwrap();
        let bearer = format!("Bearer {}", session.tokens.access.as_str());
        Self {
            dir,
            clock,
            db,
            assistant,
            state,
            router,
            bearer,
        }
    }

    async fn refresh_session(&mut self) {
        let session = self
            .state
            .auth()
            .open_session(&DeviceDetails::new(
                Some("wake-test-desktop"),
                Some("Test"),
                Some("wake-device-1"),
            ))
            .await
            .unwrap();
        self.bearer = format!("Bearer {}", session.tokens.access.as_str());
    }

    async fn restart(self) -> Self {
        self.state.plugins().shutdown(Duration::from_secs(2)).await;
        Self::boot_in(self.dir, self.clock).await
    }

    async fn summary(&self) -> WakeSummaryResponse {
        let (st, body) = get_json(&self.router, "/api/plugins/wake/summary", &self.bearer).await;
        assert_eq!(st, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    }

    async fn receipts(&self) -> WakeReceiptsResponse {
        let (st, body) = get_json(&self.router, "/api/plugins/wake/receipts", &self.bearer).await;
        assert_eq!(st, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    }

    async fn run_wake_batch(&self, room: RoomId, kind: &str, text: &str, step_mins: i64) {
        self.state.wake().event(room, kind, text).await.unwrap();
        self.clock.advance(SignedDuration::from_mins(step_mins));
        self.state.wake().tick().await.unwrap();
        self.state.talk().idle().await;
    }

    async fn wait_for_joined(&self, min_joined: u64) -> WakeSummaryResponse {
        let mut last = self.summary().await;
        for _ in 0..80 {
            if last.score.joined >= min_joined {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            last = self.summary().await;
        }
        assert!(
            last.score.joined >= min_joined,
            "timed out waiting for joined >= {min_joined}; last={:?}",
            last.score
        );
        last
    }
}

async fn send_req(router: &Router, req: Request<Body>) -> (u16, String) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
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

#[tokio::test]
async fn wake_defaults_to_active_and_persists_shadow_off_mode_switches() {
    let h = WakeHarness::boot_fresh().await;

    // Wake starts in Active mode by default with forgetting enabled and a 6h hold cap.
    let summary = h.summary().await;
    assert_eq!(summary.config.mode, WakeMode::Active);
    assert!(summary.config.forgetting);
    assert!(summary.config.forgetting_half_life_secs > 0.0);
    assert!(summary.config.cusum_threshold > 0.0);
    assert_eq!(summary.config.digest_after_secs, 6 * 3_600);
    assert_eq!(summary.config.min_fit_samples, 20);

    // Switch to Shadow and verify persistence across restart.
    let (st, body) = post_json(
        &h.router,
        "/api/plugins/wake/config",
        &h.bearer,
        json!({ "mode": "shadow" }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let cfg: WakeConfigView = serde_json::from_str(&body).unwrap();
    assert_eq!(cfg.mode, WakeMode::Shadow);

    let h = h.restart().await;
    assert_eq!(h.summary().await.config.mode, WakeMode::Shadow);

    // Switch to Off and confirm low-value events wake without recording new receipts.
    let (st, body) = post_json(
        &h.router,
        "/api/plugins/wake/config",
        &h.bearer,
        json!({ "mode": "off" }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    h.run_wake_batch(RoomId::MAIN, "recheck", "Off check Reply please", 2)
        .await;
    assert_eq!(h.assistant.prompts.lock().unwrap().len(), 1);
    assert_eq!(h.receipts().await.receipts.len(), 0);

    // Re-enable Active cleanly.
    let (st, _) = post_json(
        &h.router,
        "/api/plugins/wake/config",
        &h.bearer,
        json!({ "mode": "active" }),
    )
    .await;
    assert_eq!(st, 200);
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn wake_active_applies_hold_always_wake_ask_and_six_hour_cap() {
    let mut h = WakeHarness::boot_fresh().await;

    // 1. Noise batch ("recheck") in its own room is held by default Active mode.
    let room_hold =
        h.db.rooms()
            .create("HoldRoom", h.clock.now())
            .await
            .unwrap()
            .id;
    h.run_wake_batch(room_hold, "recheck", "Quiet background check", 2)
        .await;
    assert!(
        h.assistant
            .prompts
            .lock()
            .unwrap()
            .iter()
            .all(|p| !p.contains("Quiet background check")),
        "active mode should hold recheck: {:?}",
        h.assistant.prompts.lock().unwrap()
    );
    assert_eq!(h.state.wake().pending().await.unwrap(), 1);
    let mut initial_receipt = None;
    for _ in 0..40 {
        let recs = h.receipts().await;
        if let Some(r) = recs
            .receipts
            .into_iter()
            .find(|r| r.room_id == room_hold.get())
        {
            initial_receipt = Some(r);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let held = initial_receipt.expect("held receipt stored");
    assert_eq!(held.mode, WakeMode::Active);
    assert_eq!(held.applied, "hold");

    // 2. Advancing past the 6-hour digest_after_secs cap releases the held batch with overrideReason.
    h.clock.advance(SignedDuration::from_hours(6));
    h.refresh_session().await;
    h.state.wake().tick().await.unwrap();
    h.state.talk().idle().await;
    assert_eq!(h.state.wake().pending().await.unwrap(), 0);
    assert!(
        h.assistant
            .prompts
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.contains("Quiet background check"))
    );
    let mut flushed = None;
    for _ in 0..60 {
        let recs = h.receipts().await;
        if let Some(r) = recs
            .receipts
            .into_iter()
            .find(|r| r.room_id == room_hold.get() && r.outcome.is_some())
        {
            flushed = Some(r);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let flushed = flushed.expect("flushed hold receipt joined");
    assert_eq!(flushed.applied, "wake");
    assert_eq!(
        flushed.override_reason.as_deref(),
        Some("the hold has run out")
    );

    // 3. always_wake_kinds ("checkin") wakes immediately without wait.
    let room_always =
        h.db.rooms()
            .create("Checkin", h.clock.now())
            .await
            .unwrap()
            .id;
    h.run_wake_batch(room_always, "checkin", "Scheduled checkin Reply please", 1)
        .await;
    assert!(
        h.assistant
            .prompts
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.contains("Scheduled checkin"))
    );

    // 4. Ask flow on "important": first event wakes and returns NO_REPLY -> drops p <= act_threshold;
    // second "important" triggers Ask framing (ASK_LINE), replies, and updates Ask source stats.
    let room_ask =
        h.db.rooms()
            .create("Important", h.clock.now())
            .await
            .unwrap()
            .id;
    h.run_wake_batch(room_ask, "important", "Initial status notice", 3)
        .await;
    for _ in 0..60 {
        let recs = h.receipts().await;
        if recs
            .receipts
            .iter()
            .any(|r| r.room_id == room_ask.get() && r.outcome.is_some())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    h.run_wake_batch(
        room_ask,
        "important",
        "Followup needs check Reply please",
        3,
    )
    .await;
    let prompts = h.assistant.prompts.lock().unwrap().clone();
    assert!(
        prompts.iter().any(|p| p.contains(ASK_LINE)),
        "expected ASK_LINE in wake prompt: {prompts:?}"
    );
    let mut summary = h.summary().await;
    for _ in 0..80 {
        if summary.score.applied_ask >= 1 && summary.score.ask_replied >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        summary = h.summary().await;
    }
    assert!(summary.score.applied_ask >= 1, "{:?}", summary.score);
    assert!(summary.score.ask_replied >= 1, "{:?}", summary.score);

    // Restart and confirm Ask calibration source state survived on disk.
    let h = h.restart().await;
    let summary_after = h.summary().await;
    let src = summary_after
        .sources
        .iter()
        .find(|s| s.source == format!("room:{}/important", room_ask.get()))
        .expect("Ask source retained across restart");
    assert_eq!(src.acted, 1);
    assert_eq!(src.no_reply, 1);
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn wake_fit_and_guarded_fit_apply_persist_across_restart() {
    let mut h = WakeHarness::boot_fresh().await;

    // Under-sampled fit cannot be applied (canApply=false, POST /fit/apply -> 422).
    let (st, fit_body) = get_json(&h.router, "/api/plugins/wake/fit", &h.bearer).await;
    assert_eq!(st, 200, "{fit_body}");
    let early_fit: WakeFitResponse = serde_json::from_str(&fit_body).unwrap();
    assert!(!early_fit.can_apply);
    assert_eq!(early_fit.min_samples, 20);

    let (st, _) = post_json(
        &h.router,
        "/api/plugins/wake/fit/apply",
        &h.bearer,
        json!({}),
    )
    .await;
    assert_eq!(st, 422);

    // Invalid parameters -> 400.
    let (st, _) = post_json(
        &h.router,
        "/api/plugins/wake/fit/apply",
        &h.bearer,
        json!({ "minSamples": 5 }),
    )
    .await;
    assert_eq!(st, 400);
    let (st, _) = post_json(
        &h.router,
        "/api/plugins/wake/fit/apply",
        &h.bearer,
        json!({ "applyBaseCost": false, "applyQuietHoursPenalty": false }),
    )
    .await;
    assert_eq!(st, 400);

    // Switch to Shadow and collect 24 labelled wakes (14 thread NO_REPLY + 10 ask Replied).
    let (st, _) = post_json(
        &h.router,
        "/api/plugins/wake/config",
        &h.bearer,
        json!({ "mode": "shadow" }),
    )
    .await;
    assert_eq!(st, 200);

    for i in 0..14_i64 {
        h.run_wake_batch(
            RoomId::MAIN,
            "thread",
            &format!("Quiet thread update #{i}"),
            6,
        )
        .await;
    }
    for i in 0..10_i64 {
        h.run_wake_batch(
            RoomId::MAIN,
            "ask",
            &format!("Question #{i} Reply please"),
            6,
        )
        .await;
    }
    h.refresh_session().await;
    let _ = h.wait_for_joined(24).await;

    let (st, fit_body) = get_json(&h.router, "/api/plugins/wake/fit", &h.bearer).await;
    assert_eq!(st, 200, "{fit_body}");
    let fit: WakeFitResponse = serde_json::from_str(&fit_body).unwrap();
    assert!(fit.samples >= 24, "{fit:?}");
    assert!(fit.daytime_samples >= 24, "{fit:?}");
    assert!(fit.can_apply, "{fit:?}");
    assert!(fit.base_cost.is_some(), "{fit:?}");

    let (st, apply_body) = post_json(
        &h.router,
        "/api/plugins/wake/fit/apply",
        &h.bearer,
        json!({}),
    )
    .await;
    assert_eq!(st, 200, "{apply_body}");
    let applied: WakeFitApplyResponse = serde_json::from_str(&apply_body).unwrap();
    assert!(applied.applied);
    assert!(applied.fitted_loss <= applied.current_loss + 1e-9);
    let new_base = applied.applied_base_cost.expect("fitted baseCost applied");
    assert!((applied.config.base_cost - new_base).abs() < 1e-9);

    // Restart and confirm fitted baseCost persisted.
    let h = h.restart().await;
    assert!((h.summary().await.config.base_cost - new_base).abs() < 1e-9);
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn wake_forgetting_cusum_drift_and_calibration_survive_restart() {
    let mut h = WakeHarness::boot_fresh().await;
    let (st, _) = post_json(
        &h.router,
        "/api/plugins/wake/config",
        &h.bearer,
        json!({ "mode": "shadow" }),
    )
    .await;
    assert_eq!(st, 200);

    // Feed 30 NO_REPLY observations on room:1/check (6 mins apart avoids the 20/hr room budget cap).
    for i in 0..30_i64 {
        h.run_wake_batch(RoomId::MAIN, "check", &format!("Check #{i}"), 6)
            .await;
    }
    h.refresh_session().await;
    let _ = h.wait_for_joined(30).await;

    let before_decay = h.summary().await;
    let src_now = before_decay
        .sources
        .iter()
        .find(|s| s.source == "room:1/check")
        .expect("check source tracked");
    assert_eq!(src_now.no_reply, 30);
    assert!(src_now.weighted_no_reply > 20.0, "{src_now:?}");
    assert!(src_now.effective_threshold_offset > 0.0, "{src_now:?}");

    // Advance 7 days (1 half-life) and confirm read-time forgetting halves effective offset.
    h.clock.advance(SignedDuration::from_hours(7 * 24));
    h.refresh_session().await;
    let week_later = h.summary().await;
    let src_later = week_later
        .sources
        .iter()
        .find(|s| s.source == "room:1/check")
        .unwrap();
    assert!(
        src_later.effective_threshold_offset < src_now.effective_threshold_offset * 0.55,
        "now={src_now:?} later={src_later:?}"
    );
    assert!(
        src_later.effective_posterior > src_now.effective_posterior,
        "decay back toward prior expected: now={src_now:?} later={src_later:?}"
    );

    // Regime shift: feed 10 Replied turns to trigger CUSUM change-point detection.
    for i in 0..10_i64 {
        h.run_wake_batch(
            RoomId::MAIN,
            "check",
            &format!("Check #{i} Reply please"),
            6,
        )
        .await;
    }
    h.refresh_session().await;
    for _ in 0..80 {
        let (st, body) = get_json(&h.router, "/api/plugins/wake/summary?days=30", &h.bearer).await;
        assert_eq!(st, 200, "{body}");
        let s: WakeSummaryResponse = serde_json::from_str(&body).unwrap();
        if s.sources
            .iter()
            .any(|src| src.source == "room:1/check" && src.acted >= 10)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Restart immediately and confirm CUSUM change points + counts persisted without a 60s delay.
    let h = h.restart().await;
    let persisted = h.summary().await;
    let src_persisted = persisted
        .sources
        .iter()
        .find(|s| s.source == "room:1/check")
        .unwrap();
    assert_eq!(src_persisted.acted, 10);
    assert_eq!(src_persisted.no_reply, 30);
    assert!(src_persisted.change_points > 0, "{src_persisted:?}");
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn wake_openapi_schema_covers_all_routes_and_statuses() {
    let mut h = WakeHarness::boot_fresh().await;

    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/wake/") {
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
    assert_ne!(expected_statuses, BTreeSet::new());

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
            assert_eq!(
                errs,
                Vec::<String>::new(),
                "{method} {path} {status} schema errors"
            );
        }
    };

    for (method, path) in [
        ("GET", "/api/plugins/wake/summary"),
        ("GET", "/api/plugins/wake/receipts"),
        ("GET", "/api/plugins/wake/fit"),
        ("POST", "/api/plugins/wake/fit/apply"),
        ("POST", "/api/plugins/wake/config"),
    ] {
        let req = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let (st, body) = send_req(&h.router, req).await;
        assert_eq!(st, 401, "{method} {path} expected 401");
        check(method, path, st, &body);
    }

    let (st, body) = get_json(&h.router, "/api/plugins/wake/summary", &h.bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/wake/summary", st, &body);

    let (st, body) = get_json(&h.router, "/api/plugins/wake/receipts", &h.bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/wake/receipts", st, &body);

    let (st, body) = get_json(&h.router, "/api/plugins/wake/fit", &h.bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/wake/fit", st, &body);

    let (st, body) = post_json(
        &h.router,
        "/api/plugins/wake/config",
        &h.bearer,
        json!({ "baseCost": -1.0 }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/wake/config", st, &body);

    let (st, body) = post_json(
        &h.router,
        "/api/plugins/wake/fit/apply",
        &h.bearer,
        json!({ "minSamples": 5 }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/wake/fit/apply", st, &body);

    let (st, body) = post_json(
        &h.router,
        "/api/plugins/wake/fit/apply",
        &h.bearer,
        json!({}),
    )
    .await;
    assert_eq!(st, 422);
    check("POST", "/api/plugins/wake/fit/apply", st, &body);

    let (st, body) = post_json(
        &h.router,
        "/api/plugins/wake/config",
        &h.bearer,
        json!({ "mode": "shadow" }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/wake/config", st, &body);

    for i in 0..12_i64 {
        h.run_wake_batch(RoomId::MAIN, "thread", &format!("Quiet #{i}"), 6)
            .await;
    }
    for i in 0..10_i64 {
        h.run_wake_batch(RoomId::MAIN, "ask", &format!("Reply please #{i}"), 6)
            .await;
    }
    h.refresh_session().await;
    let _ = h.wait_for_joined(22).await;

    let (st, body) = post_json(
        &h.router,
        "/api/plugins/wake/fit/apply",
        &h.bearer,
        json!({}),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    check("POST", "/api/plugins/wake/fit/apply", st, &body);

    assert_eq!(
        observed, expected_statuses,
        "Wake plugin OpenAPI statuses mismatch"
    );
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}
