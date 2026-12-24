//! End-to-end integration tests for `opensecond-plugin-compact`: shadow mode defaults, Stage A
//! observation masking and predicted net-saving receipts, Lab Compact trace/scoreboard
//! visibility, 1-week shadow gate enforcement, active anti-drift checkpoint fresh sessions,
//! fail-open `before_turn_compact` isolation, and `OpenAPI` schema coverage.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-turn workflows concisely"
)]

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::lab::{LabScoreboard, LabStage, LabTrace};
use opensecond_core::room_context::TurnUsage;
use opensecond_core::{Clock, DeviceDetails, ManualClock, MessageId, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl, SqlValue};
use opensecond_plugin_compact::CompactPlugin;
use opensecond_plugin_sdk::{
    BeforeTurnCompactHook, Capability, HookKind, HookRegistrar, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginManifest, SessionCompactAction, TurnContextInput,
};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::room_context::RoomContextService;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt as _;

#[derive(Clone, Debug)]
struct UsageSpec {
    session_id: String,
    input_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    output_tokens: u64,
    context_tokens: u64,
    tool_outputs: Vec<u32>,
}

impl Default for UsageSpec {
    fn default() -> Self {
        Self {
            session_id: "sess-1".to_owned(),
            input_tokens: 100,
            cache_read_tokens: 20_000,
            cache_write_tokens: 2_000,
            output_tokens: 300,
            context_tokens: 22_000,
            tool_outputs: Vec::new(),
        }
    }
}

#[derive(Debug, Default)]
struct ScriptedAssistant {
    room_context: OnceLock<RoomContextService>,
    clock: OnceLock<Arc<dyn Clock>>,
    next_usage: Mutex<UsageSpec>,
    seen_turns: Mutex<Vec<(bool, String)>>,
}

impl ScriptedAssistant {
    fn set_usage(&self, spec: UsageSpec) {
        *self.next_usage.lock().unwrap() = spec;
    }

    fn turns(&self) -> Vec<(bool, String)> {
        self.seen_turns.lock().unwrap().clone()
    }
}

impl Assistant for ScriptedAssistant {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            self.seen_turns
                .lock()
                .unwrap()
                .push((turn.fresh_session, turn.prompt.clone()));
            live.doing("Thinking");
            if let (Some(rc), Some(clock)) = (self.room_context.get(), self.clock.get()) {
                let spec = self.next_usage.lock().unwrap().clone();
                let usage = TurnUsage {
                    room: turn.room,
                    session_id: Some(spec.session_id),
                    at: clock.now(),
                    input_tokens: spec.input_tokens,
                    cache_read_tokens: spec.cache_read_tokens,
                    cache_write_tokens: spec.cache_write_tokens,
                    cache_write_1h_tokens: 0,
                    output_tokens: spec.output_tokens,
                    api_calls: 1,
                    context_tokens: spec.context_tokens,
                    model: Some("claude-opus-5-5".to_owned()),
                    compacted: false,
                    fresh_session: turn.fresh_session,
                    tool_outputs: spec.tool_outputs,
                };
                rc.record_turn(usage).await.unwrap();
            }
            Ok(Some("Handled turn cleanly.".to_owned()))
        })
    }
}

struct Harness {
    _dir: TempDir,
    clock: Arc<ManualClock>,
    db: Database,
    assistant: Arc<ScriptedAssistant>,
    state: AppState,
    router: Router,
    bearer: String,
}

async fn setup_with_plugins(plugins: Vec<Arc<dyn OpenSecondPlugin>>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-10T09:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let assistant = Arc::new(ScriptedAssistant::default());
    let deps = Dependencies {
        clock: Arc::clone(&clock) as _,
        random: Arc::new(OsRandom),
        assistant: Arc::clone(&assistant) as Arc<dyn Assistant>,
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins,
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    assistant
        .room_context
        .set(state.room_context().clone())
        .unwrap();
    assistant
        .clock
        .set(Arc::clone(&clock) as Arc<dyn Clock>)
        .unwrap();
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("compact-test"),
            Some("Test"),
            Some("compact-device-1"),
        ))
        .await
        .unwrap();
    let bearer = format!("Bearer {}", session.tokens.access.as_str());
    Harness {
        _dir: dir,
        clock,
        db,
        assistant,
        state,
        router,
        bearer,
    }
}

async fn send_req(router: &Router, req: Request<Body>) -> (u16, String) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn get_json(h: &Harness, path: &str) -> (u16, Value) {
    let (status, body) = send_req(
        &h.router,
        Request::get(path)
            .header("authorization", &h.bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    (status, parsed)
}

async fn post_json(h: &Harness, path: &str, payload: &Value) -> (u16, Value) {
    let (status, body) = send_req(
        &h.router,
        Request::post(path)
            .header("authorization", &h.bearer)
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
    )
    .await;
    let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    (status, parsed)
}

#[expect(
    clippy::panic,
    reason = "polling helper fails the test explicitly on timeout"
)]
async fn run_turn_and_wait(h: &Harness, prompt: &str, expected_turns: u64) {
    h.state
        .talk()
        .talk(RoomId::MAIN, prompt.to_owned(), None)
        .await
        .unwrap();
    h.state.talk().idle().await;
    for _ in 0..100 {
        let (st, stats) = get_json(h, "/api/plugins/compact/stats?days=30").await;
        if st == 200 && stats["all"]["turns"].as_u64() >= Some(expected_turns) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for plugin_compact_turns >= {expected_turns}");
}

#[tokio::test]
async fn shadow_mode_scores_stage_a_masking_and_publishes_lab_receipts() {
    let h = setup_with_plugins(builtin_plugins()).await;

    let (st, summary) = get_json(&h, "/api/plugins/compact/summary").await;
    assert_eq!(st, 200);
    assert_eq!(summary["settings"]["mode"], "shadow");
    assert_eq!(summary["shadowGate"]["ready"], false);
    assert_eq!(summary["week"]["all"]["turns"], 0);

    // Narrow observation window so turn 1's large tool outputs become maskable by turn 3.
    let (st, cfg) = post_json(
        &h,
        "/api/plugins/compact/config",
        &json!({ "observationWindowTurns": 1, "minMaskTokens": 200 }),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(cfg["observationWindowTurns"], 1);

    // Turn 1: establishes session baseline and records bulky tool outputs.
    h.assistant.set_usage(UsageSpec {
        session_id: "sess-shadow".to_owned(),
        input_tokens: 150,
        cache_read_tokens: 0,
        cache_write_tokens: 150_000,
        output_tokens: 400,
        context_tokens: 150_000,
        tool_outputs: vec![12_000, 14_000],
    });
    run_turn_and_wait(&h, "Inspect deployment logs across services", 1).await;

    // Turn 2 (short idle gap): scored in shadow mode against turn 1.
    h.clock.advance(SignedDuration::from_secs(60));
    h.assistant.set_usage(UsageSpec {
        session_id: "sess-shadow".to_owned(),
        input_tokens: 80,
        cache_read_tokens: 148_000,
        cache_write_tokens: 20_000,
        output_tokens: 350,
        context_tokens: 180_000,
        tool_outputs: vec![8_000],
    });
    run_turn_and_wait(&h, "Check database migration timings", 2).await;

    // Turn 3 (idle past 5m cache TTL, huge bloated context): predicted saving triggers `fire` in shadow.
    h.clock.advance(SignedDuration::from_secs(900));
    h.assistant.set_usage(UsageSpec {
        session_id: "sess-shadow".to_owned(),
        input_tokens: 180_000,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        output_tokens: 300,
        context_tokens: 182_000,
        tool_outputs: Vec::new(),
    });
    run_turn_and_wait(&h, "Summarize next deployment steps", 3).await;

    // Shadow mode never switches the live session or alters the prompt.
    let turns = h.assistant.turns();
    assert_eq!(turns.len(), 3);
    assert!(turns.iter().all(|(fresh, _)| !*fresh));
    assert!(
        turns
            .iter()
            .all(|(_, prompt)| !prompt.contains("Fresh session started"))
    );

    let (st, receipts) = get_json(&h, "/api/plugins/compact/receipts").await;
    assert_eq!(st, 200);
    let list = receipts["receipts"].as_array().unwrap();
    assert_eq!(list.len(), 2, "turns 2 and 3 are scored: {receipts}");

    let newest = &list[0];
    assert_eq!(newest["mode"], "shadow");
    assert_eq!(newest["receipt"]["decision"], "fire");
    assert_eq!(newest["receipt"]["acted"], false);
    assert_eq!(newest["receipt"]["anomaly"], true);
    let num = |k: &str| {
        newest["receipt"]["numbers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["key"] == k)
            .and_then(|n| n["value"].as_f64())
    };
    assert!(
        num("masked_count").unwrap_or(0.0) >= 2.0,
        "expected Stage A masking on old tool outputs: {newest}"
    );
    assert!(num("tokens_saved_by_masking").unwrap_or(0.0) >= 20_000.0);
    assert!(num("net_saving_usd").unwrap_or(0.0) > 0.0);

    // Compact stats + Lab Inspector trace and scoreboard reflect shadow mode cleanly.
    let (st, stats) = get_json(&h, "/api/plugins/compact/stats").await;
    assert_eq!(st, 200);
    assert_eq!(stats["all"]["turns"], 3);
    assert_eq!(stats["shadow"]["turns"], 3);
    assert_eq!(stats["shadow"]["scored"], 2);
    assert!(stats["shadow"]["fired"].as_u64().unwrap() >= 1);
    assert_eq!(stats["shadow"]["acted"], 0);
    assert_eq!(stats["active"]["turns"], 0);

    let (st, trace_val) = get_json(&h, "/api/lab/trace?stage=compact").await;
    assert_eq!(st, 200);
    let trace: LabTrace = serde_json::from_value(trace_val).unwrap();
    assert_eq!(trace.total, 2);
    assert_eq!(trace.receipts[0].stage, LabStage::Compact);
    assert!(!trace.receipts[0].acted);
    assert!(
        trace
            .sources
            .iter()
            .any(|s| s.stage == LabStage::Compact && s.live && s.receipts == 2)
    );

    let (st, board_val) = get_json(&h, "/api/lab/scoreboard").await;
    assert_eq!(st, 200);
    let board: LabScoreboard = serde_json::from_value(board_val).unwrap();
    assert_eq!(board.compact.turns, 3);
    assert_eq!(board.compact.scored, 2);
    assert_eq!(board.compact.acted, 0);
    assert!(board.compact.shadow_tokens_per_turn.is_some());
    assert!(board.compact.active_tokens_per_turn.is_none());
}

#[tokio::test]
async fn shadow_gate_blocks_early_activation_and_active_mode_compiles_fresh_checkpoint() {
    let h = setup_with_plugins(vec![Arc::new(CompactPlugin::new())]).await;

    // 1. Fresh server cannot enter active mode without forceActive.
    let (st, err) = post_json(
        &h,
        "/api/plugins/compact/config",
        &json!({ "mode": "active" }),
    )
    .await;
    assert_eq!(st, 400, "{err}");
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains("1-week shadow gate"),
        "{err}"
    );

    // 2. Seed 20 low-surprise shadow turns spanning 8 days into plugin_compact_turns and verify
    //    the shadow gate now opens naturally.
    let store = h.db.plugin_store("compact").unwrap();
    let now = h.clock.now().as_second();
    for i in 0..20_i64 {
        let at = now - (19 - i) * 38_000 - 60;
        let receipt = json!({
            "decision": if i == 19 { "fire" } else { "hold" },
            "acted": false,
            "summary": "Shadow turn",
            "anomaly": false,
            "numbers": [],
            "facts": [{ "key": "cache_surprise", "value": "false" }]
        });
        store
            .execute(
                "INSERT INTO plugin_compact_turns (room_id, session_id, turn_index, message_id, \
                 at_secs, mode, model, input_tokens, cache_read_tokens, cache_write_tokens, \
                 cache_write_1h_tokens, output_tokens, api_calls, context_tokens, tool_outputs_json, \
                 compacted, fresh_session, decision, action, net_saving_usd, tokens_saved_per_turn, \
                 receipt_json) \
                 VALUES (1, 'sess-gate', ?, ?, ?, 'shadow', 'claude-opus-5-5', 100, 18000, 1900, 0, \
                 200, 1, 22000, '[]', 0, 0, ?, 'resume_warm', 0.0, 0, ?)",
                vec![
                    SqlValue::Integer(i + 1),
                    SqlValue::Integer(1_000 + i),
                    SqlValue::Integer(at),
                    SqlValue::Text(if i == 19 { "fire" } else { "hold" }.to_owned()),
                    SqlValue::Text(receipt.to_string()),
                ],
            )
            .await
            .unwrap();
    }

    let (st, summary) = get_json(&h, "/api/plugins/compact/summary").await;
    assert_eq!(st, 200);
    assert_eq!(summary["shadowGate"]["ready"], true, "{summary}");

    let (st, cfg) = post_json(
        &h,
        "/api/plugins/compact/config",
        &json!({
            "mode": "active",
            "observationWindowTurns": 1,
            "minMaskTokens": 200
        }),
    )
    .await;
    assert_eq!(st, 200, "{cfg}");
    assert_eq!(cfg["mode"], "active");

    // 3. Turn in active mode after an idle gap + high context bloat triggers ColdResetCheckpoint.
    h.assistant.set_usage(UsageSpec {
        session_id: "sess-active-1".to_owned(),
        input_tokens: 150,
        cache_read_tokens: 0,
        cache_write_tokens: 165_000,
        output_tokens: 300,
        context_tokens: 175_000,
        tool_outputs: vec![15_000, 15_000],
    });
    run_turn_and_wait(
        &h,
        "Inspect active session memory usage and open alerts",
        21,
    )
    .await;

    h.clock.advance(SignedDuration::from_secs(900));
    h.assistant.set_usage(UsageSpec {
        session_id: "sess-active-2".to_owned(),
        input_tokens: 22_000,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        output_tokens: 250,
        context_tokens: 24_000,
        tool_outputs: Vec::new(),
    });
    run_turn_and_wait(&h, "Continue with the release checklist", 22).await;

    let turns = h.assistant.turns();
    assert_eq!(turns.len(), 2);
    assert!(!turns[0].0, "first active turn sets session context");
    assert!(
        turns[1].0,
        "second turn should reset fresh_session=true in active mode"
    );
    assert!(
        turns[1]
            .1
            .starts_with("(Fresh session started from a compiled context checkpoint:)"),
        "expected anti-drift checkpoint prefix in prompt: {}",
        turns[1].1
    );
    assert!(turns[1].1.contains("Continue with the release checklist"));

    // Verify receipt marks `acted: true` and stats report separate shadow ("before") vs active ("after").
    let (st, receipts) = get_json(&h, "/api/plugins/compact/receipts").await;
    assert_eq!(st, 200);
    let latest = &receipts["receipts"][0];
    assert_eq!(latest["mode"], "active");
    assert_eq!(latest["receipt"]["decision"], "fire");
    assert_eq!(latest["receipt"]["acted"], true);

    let (st, stats) = get_json(&h, "/api/plugins/compact/stats?days=30").await;
    assert_eq!(st, 200);
    assert_eq!(stats["shadow"]["turns"], 20);
    assert_eq!(stats["active"]["turns"], 2);
    assert_eq!(stats["active"]["acted"], 1);
    assert!(stats["shadow"]["promptTokensPerTurn"].as_f64().unwrap() > 0.0);
    assert!(stats["active"]["promptTokensPerTurn"].as_f64().unwrap() > 0.0);
}

#[tokio::test]
async fn force_active_overrides_shadow_gate_when_explicitly_requested() {
    let h = setup_with_plugins(vec![Arc::new(CompactPlugin::new())]).await;
    let (st, cfg) = post_json(
        &h,
        "/api/plugins/compact/config",
        &json!({ "mode": "active", "forceActive": true }),
    )
    .await;
    assert_eq!(st, 200, "{cfg}");
    assert_eq!(cfg["mode"], "active");
}

#[derive(Debug)]
struct FaultyCompactPlugin {
    manifest: PluginManifest,
    kind: FaultKind,
}

#[derive(Clone, Copy, Debug)]
enum FaultKind {
    Panic,
    Slow,
}

const COMPACT_CAPS: &[Capability] = &[Capability::CompactSessions];
const COMPACT_HOOKS: &[HookKind] = &[HookKind::BeforeTurnCompact];

fn faulty_plugin(id: &'static str, kind: FaultKind) -> Arc<dyn OpenSecondPlugin> {
    Arc::new(FaultyCompactPlugin {
        manifest: PluginManifest {
            id: Cow::Borrowed(id),
            name: Cow::Borrowed("Faulty compact hook"),
            version: Cow::Borrowed("0.1.0"),
            description: Cow::Borrowed("Panics or exceeds hook timeout."),
            capabilities: Cow::Borrowed(COMPACT_CAPS),
            hooks: Cow::Borrowed(COMPACT_HOOKS),
            migrations: Cow::Borrowed(&[]),
            ui_slots: Cow::Borrowed(&[]),
            settings_schema: None,
            default_enabled: true,
        },
        kind,
    })
}

#[derive(Debug)]
struct FaultyCompactHook(FaultKind);

impl BeforeTurnCompactHook for FaultyCompactHook {
    fn before_turn_compact<'a>(
        &'a self,
        _input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<SessionCompactAction, PluginError>> {
        Box::pin(async move {
            match self.0 {
                FaultKind::Panic => {
                    #[expect(
                        clippy::panic,
                        reason = "verifies that a panicking before_turn_compact hook fails open"
                    )]
                    {
                        panic!("intentional panic inside before_turn_compact");
                    }
                }
                FaultKind::Slow => {
                    tokio::time::sleep(Duration::from_secs(6)).await;
                    Ok(SessionCompactAction::FreshSession {
                        checkpoint: "too late".to_owned(),
                    })
                }
            }
        })
    }
}

impl OpenSecondPlugin for FaultyCompactPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        hooks.on_before_turn_compact(
            Arc::new(FaultyCompactHook(self.kind)) as Arc<dyn BeforeTurnCompactHook>
        )
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async { PluginHealth::healthy() })
    }
}

#[tokio::test]
async fn before_turn_compact_panics_and_timeouts_fail_open_to_keep() {
    let h = setup_with_plugins(vec![
        faulty_plugin("compact-panic", FaultKind::Panic),
        faulty_plugin("compact-slow", FaultKind::Slow),
    ])
    .await;

    let input = TurnContextInput {
        room: RoomId::MAIN,
        message_id: MessageId::new(1),
        prompt_preview: "hello".to_owned(),
        active_task_id: None,
        project: None,
        remaining_token_budget: 2_000,
        actor_agent_id: None,
        readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
            space: opensecond_core::SpaceId::PERSONAL,
            room_cutoff: None,
        },
        has_guests_in_room: false,
    };
    let started = Instant::now();
    let action = h.state.plugins().hooks().before_turn_compact(&input).await;
    assert_eq!(action, SessionCompactAction::Keep);
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "slow compact hook exceeded fail-open budget"
    );
}

#[tokio::test]
async fn compact_openapi_routes_cover_every_documented_status() {
    let h = setup_with_plugins(builtin_plugins()).await;
    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();

    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/compact/") {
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

    // Unauthenticated 401 on every endpoint.
    for (method, path) in [
        ("GET", "/api/plugins/compact/summary"),
        ("POST", "/api/plugins/compact/config"),
        ("GET", "/api/plugins/compact/stats"),
        ("GET", "/api/plugins/compact/receipts"),
    ] {
        let req = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let (st, body) = send_req(&h.router, req).await;
        assert_eq!(st, 401);
        check(method, path, st, &body);
    }

    // Authenticated 200 & 400 checks.
    for path in [
        "/api/plugins/compact/summary",
        "/api/plugins/compact/stats",
        "/api/plugins/compact/receipts",
    ] {
        let (st, raw) = send_req(
            &h.router,
            Request::get(path)
                .header("authorization", &h.bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, 200);
        check("GET", path, st, &raw);
    }

    let (st, raw) = send_req(
        &h.router,
        Request::post("/api/plugins/compact/config")
            .header("authorization", &h.bearer)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "checkpointTokens": 6000 }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/compact/config", st, &raw);

    let (st, raw) = send_req(
        &h.router,
        Request::post("/api/plugins/compact/config")
            .header("authorization", &h.bearer)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "mode": "active" }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/compact/config", st, &raw);

    assert_eq!(observed, expected_statuses);
}
