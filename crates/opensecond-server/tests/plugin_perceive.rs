//! End-to-end integration tests for `opensecond-plugin-perceive` (`ADR 0042` Phase 2d) in a
//! standalone test binary so `tests/server` and `tests/server_routes` unwind tables stay small.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise multi-step Perceive workflows concisely"
)]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Request};
use axum::routing::{get, post};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::mcp::{CallToolResult, InitializeResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginLiveEvent, PluginSlotKind, PluginsPage};
use opensecond_core::approvals::Sha256Digest;
use opensecond_core::{DeviceDetails, ManualClock, MessageId, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_perceive::PERCEIVE_PLUGIN_ID;
use opensecond_plugin_perceive::backend::BackendKind;
use opensecond_plugin_perceive::dto::{
    PerceiveAnalyzeResponse, PerceiveConfigView, PerceiveDecisionsResponse,
    PerceiveFeedbackResponse, PerceiveGrammarResponse, PerceiveSummaryResponse,
};
use opensecond_plugin_perceive::manifest::{RECOMMENDED_MODEL_ID, RECOMMENDED_MODEL_VERSION};
use opensecond_plugin_sdk::TurnContextInput;
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::Notify;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct RecordingAssistant {
    notify: Notify,
}

impl Assistant for RecordingAssistant {
    fn respond(
        &self,
        _turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            live.doing("Processing turn");
            self.notify.notify_waiters();
            Ok(Some("Handled.".to_owned()))
        })
    }
}

struct TestHarness {
    dir: TempDir,
    assistant: Arc<RecordingAssistant>,
    state: AppState,
}

async fn setup_app() -> TestHarness {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-06T12:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let assistant = Arc::new(RecordingAssistant::default());

    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        assistant: Arc::clone(&assistant) as _,
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins: builtin_plugins(),
        ..Dependencies::default()
    };

    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();

    TestHarness {
        dir,
        assistant,
        state,
    }
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("perceive-test-desktop"),
            Some("Test"),
            Some("perceive-device-1"),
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

async fn mcp_call(router: &Router, bearer: &str, id: u64, method: &str, params: Value) -> Value {
    let (status, body) = send_req(
        router,
        Request::post(paths::MCP_ROOM)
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
    assert_eq!(status, 200, "mcp {method} returned {status}: {body}");
    let rpc: RpcResponse = serde_json::from_str(&body).unwrap();
    assert!(
        rpc.result.is_some(),
        "expected result on {method}, got error {:?}",
        rpc.error
    );
    rpc.result.unwrap()
}

async fn wait_for_perceive_sse_event(sse_body: &mut Body, expected_topic: &str) -> PluginLiveEvent {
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
                    if parsed.plugin_id == PERCEIVE_PLUGIN_ID && parsed.topic == expected_topic {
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
        "timed out waiting for perceive SSE plugin_event '{expected_topic}'"
    );
    res.unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256Digest::of(bytes).to_hex()
}

#[derive(Default)]
struct MockPerceiveServerState {
    local_calls: Mutex<u32>,
    hosted_calls: Mutex<u32>,
    saw_gbnf: Mutex<bool>,
}

#[expect(
    clippy::disallowed_methods,
    reason = "in-process mock HTTP test server outside OpenAPI"
)]
fn build_mock_backend_router(state: Arc<MockPerceiveServerState>) -> Router {
    Router::new()
        .route("/health", get(|| async { Json(json!({ "status": "ok" })) }))
        .route(
            "/v1/chat/completions",
            post(
                |State(st): State<Arc<MockPerceiveServerState>>, Json(body): Json<Value>| async move {
                    *st.local_calls.lock().unwrap() += 1;
                    let has_grammar = body
                        .get("grammar")
                        .and_then(Value::as_str)
                        .is_some_and(|g| g.contains("track-b") && g.contains("track-a"));
                    *st.saw_gbnf.lock().unwrap() = has_grammar;
                    let user_prompt = body["messages"][1]["content"].as_str().unwrap_or_default();
                    let is_confirm = user_prompt.contains("Meet at 6?");

                    let (lift_json, tokens) = if is_confirm {
                        let json_str = r#"{"track_b":{"social_tone":"warm","summary_notes":"Confirmed meeting proposal"},"track_a":{"dialogue_act":"Confirm","modality":"Fact","polarity":"Assert","should_mutate_belief":true,"claims":[{"entity":"Maya","attribute":"meeting_time","value":"18:00","polarity":"Assert","evidence_quote":"Meet at 6?"}]}}"#;
                        let toks = json!([
                            { "token": "{\"track_b\":{\"social_tone\":\"warm\",\"summary_notes\":\"Confirmed meeting proposal\"},\"track_a\":{\"dialogue_act\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Confirm", "logprob": -0.03, "top_logprobs": [{ "token": "Confirm", "logprob": -0.03 }, { "token": "Inform", "logprob": -4.60 }] },
                            { "token": "\",\"modality\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Fact", "logprob": -0.02, "top_logprobs": [{ "token": "Fact", "logprob": -0.02 }, { "token": "Plan", "logprob": -4.80 }] },
                            { "token": "\",\"polarity\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Assert", "logprob": -0.02, "top_logprobs": [{ "token": "Assert", "logprob": -0.02 }, { "token": "Neutral", "logprob": -5.10 }] },
                            { "token": "\",\"should_mutate_belief\":", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "true", "logprob": -0.02, "top_logprobs": [{ "token": "true", "logprob": -0.02 }, { "token": "false", "logprob": -5.50 }] },
                            { "token": ",\"claims\":[{\"entity\":\"Maya\",\"attribute\":\"meeting_time\",\"value\":\"18:00\",\"polarity\":\"Assert\",\"evidence_quote\":\"Meet at 6?\"}]}}", "logprob": -0.01, "top_logprobs": [] }
                        ]);
                        (json_str, toks)
                    } else {
                        let json_str = r#"{"track_b":{"social_tone":"professional","summary_notes":"Requested verification of OPS-42"},"track_a":{"dialogue_act":"Request","modality":"Question","polarity":"Neutral","should_mutate_belief":false,"claims":[]}}"#;
                        let toks = json!([
                            { "token": "{\"track_b\":{\"social_tone\":\"professional\",\"summary_notes\":\"Requested verification of OPS-42\"},\"track_a\":{\"dialogue_act\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Request", "logprob": -0.04, "top_logprobs": [{ "token": "Request", "logprob": -0.04 }, { "token": "Inform", "logprob": -4.20 }] },
                            { "token": "\",\"modality\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Question", "logprob": -0.03, "top_logprobs": [{ "token": "Question", "logprob": -0.03 }, { "token": "Fact", "logprob": -4.40 }] },
                            { "token": "\",\"polarity\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Neutral", "logprob": -0.02, "top_logprobs": [{ "token": "Neutral", "logprob": -0.02 }, { "token": "Assert", "logprob": -4.90 }] },
                            { "token": "\",\"should_mutate_belief\":", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "false", "logprob": -0.02, "top_logprobs": [{ "token": "false", "logprob": -0.02 }, { "token": "true", "logprob": -5.20 }] },
                            { "token": ",\"claims\":[]}}", "logprob": -0.01, "top_logprobs": [] }
                        ]);
                        (json_str, toks)
                    };

                    Json(json!({
                        "choices": [{
                            "message": { "content": lift_json },
                            "logprobs": { "content": tokens }
                        }]
                    }))
                },
            ),
        )
        .route(
            "/v1/perceive/lift",
            post(
                |State(st): State<Arc<MockPerceiveServerState>>, Json(body): Json<Value>| async move {
                    *st.hosted_calls.lock().unwrap() += 1;
                    let user_prompt = body["user_prompt"].as_str().unwrap_or_default();
                    let raw_json = if user_prompt.contains("private jet") {
                        // Simulate a 1.7B model leaking a candidate claim while flagging joke/false.
                        r#"{"track_b":{"social_tone":"sarcastic","summary_notes":"Sarcastic hyperbole about freight"},"track_a":{"dialogue_act":"Joke","modality":"NonLiteral","polarity":"Neutral","should_mutate_belief":false,"claims":[{"entity":"freight","attribute":"transport","value":"private jet","polarity":"Assert","evidence_quote":"private jet"}]}}"#
                    } else {
                        r#"{"track_b":{"social_tone":"warm","summary_notes":"Hosted acknowledgement"},"track_a":{"dialogue_act":"Backchannel","modality":"Fact","polarity":"Neutral","should_mutate_belief":false,"claims":[]}}"#
                    };

                    Json(json!({
                        "raw_json": raw_json,
                        "precomputed_signal": {
                            "key_field_min_prob": 0.94,
                            "key_field_min_margin": 4.8,
                            "key_field_mean_margin": 5.1,
                            "gate_geom_prob": 0.96,
                            "gate_joint_prob": 0.85,
                            "mutation_gate_prob": 0.98,
                            "mutation_gate_margin": 5.4,
                            "seq_mean_logprob": -0.02,
                            "seq_conf": 0.98,
                            "forced_syntax_token_fraction": 0.72
                        },
                        "model_meta": {
                            "model_id": RECOMMENDED_MODEL_ID,
                            "model_version": RECOMMENDED_MODEL_VERSION,
                            "gbnf_constrained": true
                        }
                    }))
                },
            ),
        )
        .with_state(state)
}

#[tokio::test]
async fn all_ten_builtin_plugins_register_and_perceive_defaults_fail_open() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let (st, body) = get_json(&router, paths::PLUGINS, &bearer).await;
    assert_eq!(st, 200);
    let page: PluginsPage = serde_json::from_str(&body).unwrap();
    assert_eq!(page.plugins.len(), 11);
    for id in [
        "focus",
        "briefings",
        "memory",
        "health",
        "dark",
        "perceive",
        "jisr",
        "beliefs",
        "wake",
        "compact",
        "onboarding",
    ] {
        let plugin = page.plugins.iter().find(|p| p.id == id).unwrap();
        assert!(plugin.enabled, "{id} should be enabled");
        assert_eq!(plugin.health.status, PluginHealthStatus::Healthy, "{id}");
    }

    let perceive = page
        .plugins
        .iter()
        .find(|p| p.id == PERCEIVE_PLUGIN_ID)
        .unwrap();
    assert_eq!(
        perceive.route_prefix.as_deref(),
        Some("/api/plugins/perceive")
    );
    assert!(
        perceive
            .ui_slots
            .iter()
            .any(|s| s.slot == PluginSlotKind::SettingsPanel && s.slot_id == "perceive-settings")
    );

    let (st, body) = get_json(&router, "/api/plugins/perceive/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: PerceiveSummaryResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(summary.backend.kind, BackendKind::Disabled);
    assert!(!summary.backend.configured);
    assert!(!summary.artifact.weights_bundled);
    assert_eq!(summary.artifact.recommended_model_id, RECOMMENDED_MODEL_ID);
    assert_eq!(
        summary.artifact.recommended_model_version,
        RECOMMENDED_MODEL_VERSION
    );

    let input = TurnContextInput {
        room: RoomId::MAIN,
        message_id: MessageId::new(1),
        prompt_preview: "hello world".to_owned(),
        active_task_id: None,
        project: None,
        remaining_token_budget: 500,
    };
    let t0 = Instant::now();
    let frames = h.state.plugins().hooks().before_turn_context(&input).await;
    assert!(
        t0.elapsed() < Duration::from_millis(250),
        "before_turn_context elapsed: {:?}",
        t0.elapsed()
    );
    assert!(
        !frames.iter().any(|f| f.source_plugin == PERCEIVE_PLUGIN_ID),
        "disabled perceive backend must emit zero context frames"
    );

    let (st, _) = post_json(
        &router,
        "/api/plugins/perceive/analyze",
        &bearer,
        json!({ "text": "sounds good" }),
    )
    .await;
    assert_eq!(st, 503);

    let (st, body) = get_json(&router, "/api/plugins/perceive/grammar", &bearer).await;
    assert_eq!(st, 200);
    let grammar: PerceiveGrammarResponse = serde_json::from_str(&body).unwrap();
    assert!(!grammar.weights_bundled);
    let b_idx = grammar.gbnf_grammar.find("track-b").unwrap();
    let a_idx = grammar.gbnf_grammar.find("track-a").unwrap();
    assert!(b_idx < a_idx);

    let (st, _) = post_json(
        &router,
        paths::TALK,
        &bearer,
        json!({ "room": 1, "text": "hello perceive fail-open" }),
    )
    .await;
    assert_eq!(st, 200);
    h.assistant.notify.notified().await;
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn perceive_manifest_calibration_and_sha256_verification() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let model_dir = h.dir.path().join("perceive-v2");
    tokio::fs::create_dir_all(&model_dir).await.unwrap();
    let gguf_path = model_dir.join("perceive-1.7b-v2-q4_k_m.gguf");
    let synthetic_bytes = b"synthetic-gguf-header-no-repo-weights";
    tokio::fs::write(&gguf_path, synthetic_bytes).await.unwrap();
    let digest = sha256_hex(synthetic_bytes);

    let manifest_path = model_dir.join("manifest.json");
    tokio::fs::write(
        &manifest_path,
        serde_json::to_vec(&json!({
            "schema_version": 2,
            "model_id": RECOMMENDED_MODEL_ID,
            "model_version": RECOMMENDED_MODEL_VERSION,
            "artifacts": [{
                "filename": "perceive-1.7b-v2-q4_k_m.gguf",
                "quantization": "Q4_K_M",
                "sha256": digest,
                "size_bytes": synthetic_bytes.len(),
                "calibration_file": "calibration.json"
            }]
        }))
        .unwrap(),
    )
    .await
    .unwrap();

    let cal_path = model_dir.join("calibration.json");
    tokio::fs::write(
        &cal_path,
        serde_json::to_vec(&json!({
            "schema_version": 2,
            "model_id": RECOMMENDED_MODEL_ID,
            "model_version": RECOMMENDED_MODEL_VERSION,
            "quantization": "Q4_K_M",
            "gguf_sha256": digest,
            "tau_low": 0.33,
            "tau_high": 0.89,
            "platt": { "slope": 5.4, "intercept": -2.6 }
        }))
        .unwrap(),
    )
    .await
    .unwrap();

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({
            "modelPath": gguf_path.display().to_string(),
            "quantization": "Q4_K_M"
        }),
    )
    .await;
    assert_eq!(st, 200, "config error: {body}");

    let (st, body) = get_json(&router, "/api/plugins/perceive/summary", &bearer).await;
    assert_eq!(st, 200);
    let summary: PerceiveSummaryResponse = serde_json::from_str(&body).unwrap();
    assert!(summary.artifact.verified);
    assert!(summary.artifact.manifest_loaded);
    assert!(!summary.artifact.weights_bundled);
    assert_eq!(
        summary.artifact.actual_sha256.as_deref(),
        Some(digest.as_str())
    );
    assert!(summary.calibration.loaded);
    assert!((summary.calibration.tau_low - 0.33).abs() < 1e-9);
    assert!((summary.calibration.tau_high - 0.89).abs() < 1e-9);
    assert!((summary.calibration.platt_slope - 5.4).abs() < 1e-9);
    assert!((summary.calibration.platt_intercept + 2.6).abs() < 1e-9);

    // Mismatched expectedSha256 flips artifact.verified false & degrades health without breaking turns.
    let bad_digest = "0".repeat(64);
    let (st, _) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({ "expectedSha256": bad_digest }),
    )
    .await;
    assert_eq!(st, 200);

    let (st, body) = get_json(&router, "/api/plugins/perceive/summary", &bearer).await;
    assert_eq!(st, 200);
    let degraded_sum: PerceiveSummaryResponse = serde_json::from_str(&body).unwrap();
    assert!(!degraded_sum.artifact.verified);
    assert!(degraded_sum.artifact.error.is_some());

    let (st, body) = get_json(&router, paths::PLUGINS, &bearer).await;
    assert_eq!(st, 200);
    let page: PluginsPage = serde_json::from_str(&body).unwrap();
    let perceive = page
        .plugins
        .iter()
        .find(|p| p.id == PERCEIVE_PLUGIN_ID)
        .unwrap();
    assert_eq!(perceive.health.status, PluginHealthStatus::Degraded);

    let t0 = Instant::now();
    let _ = h
        .state
        .plugins()
        .hooks()
        .before_turn_context(&TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(2),
            prompt_preview: "status check".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 400,
        })
        .await;
    assert!(t0.elapsed() < Duration::from_millis(250));

    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn perceive_local_and_hosted_backends_hooks_mcp_and_sse() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let mock_state = Arc::new(MockPerceiveServerState::default());
    let mock_router = build_mock_backend_router(Arc::clone(&mock_state));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_task = tokio::spawn(async move {
        drop(axum::serve(listener, mock_router).await);
    });
    let mock_base = format!("http://{mock_addr}");

    // Reject remote plaintext http:// hostedEndpointUrl and raw apiKeyEnv values.
    let (st, _) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({ "hostedEndpointUrl": "http://perceive.example.com" }),
    )
    .await;
    assert_eq!(st, 400);
    let (st, _) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({ "apiKeyEnv": "sk-not-an-env-var-name" }),
    )
    .await;
    assert_eq!(st, 400);

    // Open SSE stream for live plugin_event verification.
    let sse_resp = router
        .clone()
        .oneshot(
            Request::get(format!("{}?room=1", paths::LIVE))
                .header("authorization", &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_resp.status().as_u16(), 200);
    let mut sse_body = sse_resp.into_body();

    // Switch to LocalLlamaCpp backend targeting mock llama-server.
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({
            "backend": "local_llama_cpp",
            "localEndpointUrl": mock_base,
            "quantization": "Q4_K_M"
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let cfg: PerceiveConfigView = serde_json::from_str(&body).unwrap();
    assert_eq!(cfg.backend, BackendKind::LocalLlamaCpp);
    let _ = wait_for_perceive_sse_event(&mut sse_body, "config_updated").await;

    // Analyze proposal confirmation via LocalLlamaCpp -> grounded claim + SSE event.
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/analyze",
        &bearer,
        json!({
            "roomId": 1,
            "senderName": "Tariq",
            "text": "sounds good",
            "openProposals": [{
                "proposalId": "p-meet",
                "proposer": "Maya",
                "text": "Meet at 6?"
            }],
            "persist": true
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let analyzed: PerceiveAnalyzeResponse = serde_json::from_str(&body).unwrap();
    assert!(analyzed.gbnf_constrained);
    assert_eq!(analyzed.decision.social_tone, "warm");
    assert_eq!(analyzed.decision.dialogue_act.as_deref(), Some("Confirm"));
    assert_eq!(analyzed.decision.cascade_action, "accept_local");
    assert_eq!(analyzed.accepted_claims.len(), 1);
    assert_eq!(analyzed.accepted_claims[0].evidence_quote, "Meet at 6?");
    assert!(*mock_state.saw_gbnf.lock().unwrap());
    let _ = wait_for_perceive_sse_event(&mut sse_body, "perception_recorded").await;

    // before_turn_context injects recent dual-track frame + deterministic anchor within 250 ms.
    let t0 = Instant::now();
    let frames = h
        .state
        .plugins()
        .hooks()
        .before_turn_context(&TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(10),
            prompt_preview: "Can you check OPS-402?".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 800,
        })
        .await;
    assert!(
        t0.elapsed() < Duration::from_millis(250),
        "before_turn_context took {:?}",
        t0.elapsed()
    );
    let perceive_frame = frames
        .iter()
        .find(|f| f.source_plugin == PERCEIVE_PLUGIN_ID)
        .expect("perceive frame injected");
    assert!(
        perceive_frame
            .content
            .contains("Confirmed meeting proposal")
    );
    assert!(perceive_frame.content.contains("OPS-402"));

    // Talk turn triggers asynchronous after_turn observation without blocking reply.
    let (st, _) = post_json(
        &router,
        paths::TALK,
        &bearer,
        json!({ "room": 1, "text": "Please verify OPS-42 status" }),
    )
    .await;
    assert_eq!(st, 200);
    h.assistant.notify.notified().await;
    let evt = wait_for_perceive_sse_event(&mut sse_body, "perception_recorded").await;
    assert_eq!(evt.payload["dialogueAct"], "Request");

    let (st, body) = get_json(
        &router,
        "/api/plugins/perceive/decisions?roomId=1&limit=10",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let decisions: PerceiveDecisionsResponse = serde_json::from_str(&body).unwrap();
    assert!(decisions.decisions.len() >= 2);

    // MCP tools: perceive_status, perceive_recent, perceive_feedback.
    let agent_token = h.state.agent_tokens().for_room(RoomId::MAIN).unwrap();
    let agent_bearer = format!("Bearer {}", agent_token.as_str());
    let init_val = mcp_call(
        &router,
        &agent_bearer,
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "perceive-test", "version": "1.0" }
        }),
    )
    .await;
    let _init: InitializeResult = serde_json::from_value(init_val).unwrap();
    let list_val = mcp_call(&router, &agent_bearer, 2, "tools/list", json!({})).await;
    let tools: ToolsList = serde_json::from_value(list_val).unwrap();
    for name in ["perceive_status", "perceive_recent", "perceive_feedback"] {
        assert!(
            tools.tools.iter().any(|t| t.name == name),
            "missing tool {name}"
        );
    }

    let call_val = mcp_call(
        &router,
        &agent_bearer,
        3,
        "tools/call",
        json!({
            "name": "perceive_feedback",
            "arguments": {
                "roomId": 1,
                "decisionId": analyzed.decision.decision_id,
                "wasCorrect": true
            }
        }),
    )
    .await;
    let call_res: CallToolResult = serde_json::from_value(call_val).unwrap();
    assert_ne!(call_res.is_error, Some(true));

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/feedback",
        &bearer,
        json!({
            "roomId": 1,
            "decisionId": analyzed.decision.decision_id,
            "wasCorrect": true
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let fb: PerceiveFeedbackResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(fb.feedback_count, 2);

    let (st, _) = post_json(
        &router,
        "/api/plugins/perceive/feedback",
        &bearer,
        json!({
            "roomId": 1,
            "decisionId": "dec:missing:999",
            "wasCorrect": false
        }),
    )
    .await;
    assert_eq!(st, 404);

    // Switch to HostedHttp backend and verify strict mutation gate quarantines leaked joke claims.
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({
            "backend": "hosted_http",
            "hostedEndpointUrl": mock_base
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/analyze",
        &bearer,
        json!({
            "roomId": 1,
            "senderName": "Nadia",
            "text": "Oh sure, let's just buy a private jet for the cartons"
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let joke_res: PerceiveAnalyzeResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(joke_res.decision.social_tone, "sarcastic");
    assert_eq!(joke_res.decision.mutated_claims, 0);
    assert!(joke_res.decision.quarantined_claims >= 1);
    assert_eq!(joke_res.accepted_claims, Vec::new());
    assert!(*mock_state.hosted_calls.lock().unwrap() >= 1);

    // Fail-open when hosted server drops offline: turns still complete and before_turn_context stays fast.
    mock_task.abort();
    let (st, _) = post_json(
        &router,
        paths::TALK,
        &bearer,
        json!({ "room": 1, "text": "Message while perceive backend is down" }),
    )
    .await;
    assert_eq!(st, 200);
    h.assistant.notify.notified().await;
    let _ = wait_for_perceive_sse_event(&mut sse_body, "perception_backend_error").await;

    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn perceive_plugin_openapi_statuses_match_document() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    let mut expected_statuses = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/perceive/") {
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
        ("GET", "/api/plugins/perceive/summary"),
        ("POST", "/api/plugins/perceive/config"),
        ("GET", "/api/plugins/perceive/decisions"),
        ("POST", "/api/plugins/perceive/analyze"),
        ("POST", "/api/plugins/perceive/feedback"),
        ("GET", "/api/plugins/perceive/grammar"),
    ] {
        let req = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let (st, body) = send_req(&router, req).await;
        assert_eq!(st, 401, "{method} {path} expected 401");
        check(method, path, st, &body);
    }

    let (st, body) = get_json(&router, "/api/plugins/perceive/summary", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/perceive/summary", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/perceive/grammar", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/perceive/grammar", st, &body);

    // 503 when disabled
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/analyze",
        &bearer,
        json!({ "text": "hello" }),
    )
    .await;
    assert_eq!(st, 503);
    check("POST", "/api/plugins/perceive/analyze", st, &body);

    // 400 invalid config, decisions, analyze, feedback
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({ "hostedEndpointUrl": "http://remote.example.com" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/perceive/config", st, &body);

    let (st, body) = get_json(&router, "/api/plugins/perceive/decisions?limit=0", &bearer).await;
    assert_eq!(st, 400);
    check("GET", "/api/plugins/perceive/decisions", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/analyze",
        &bearer,
        json!({ "text": "" }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/perceive/analyze", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/feedback",
        &bearer,
        json!({ "decisionId": "", "wasCorrect": true }),
    )
    .await;
    assert_eq!(st, 400);
    check("POST", "/api/plugins/perceive/feedback", st, &body);

    // 404 unknown decisionId
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/feedback",
        &bearer,
        json!({ "decisionId": "dec:nonexistent:1", "wasCorrect": false }),
    )
    .await;
    assert_eq!(st, 404);
    check("POST", "/api/plugins/perceive/feedback", st, &body);

    // Configure mock backend and test 200s for config, analyze, decisions, feedback.
    let mock_state = Arc::new(MockPerceiveServerState::default());
    let mock_router = build_mock_backend_router(mock_state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_task = tokio::spawn(async move {
        drop(axum::serve(listener, mock_router).await);
    });

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({
            "backend": "hosted_http",
            "hostedEndpointUrl": format!("http://{mock_addr}")
        }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/perceive/config", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/analyze",
        &bearer,
        json!({ "text": "sounds good", "persist": true }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/perceive/analyze", st, &body);
    let analyzed: PerceiveAnalyzeResponse = serde_json::from_str(&body).unwrap();

    let (st, body) = get_json(&router, "/api/plugins/perceive/decisions", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/perceive/decisions", st, &body);

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/feedback",
        &bearer,
        json!({ "decisionId": analyzed.decision.decision_id, "wasCorrect": true }),
    )
    .await;
    assert_eq!(st, 200);
    check("POST", "/api/plugins/perceive/feedback", st, &body);

    assert_eq!(
        observed, expected_statuses,
        "Perceive plugin OpenAPI statuses mismatch"
    );

    mock_task.abort();
    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}
