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
use opensecond_core::agents::{Agent, AgentId, PrincipalKind};
use opensecond_core::approvals::Sha256Digest;
use opensecond_core::scope::{AgentMode, Visibility};
use opensecond_core::{DeviceDetails, ManualClock, MessageId, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl, NewChannel, NewSpace};
use opensecond_plugin_beliefs::BeliefsPlugin;
use opensecond_plugin_beliefs::dto::BeliefsSummary;
use opensecond_plugin_memory::MemoryPlugin;
use opensecond_plugin_memory::dto::{MemoryGroundingResponse, MemoryRevisionsResponse};
use opensecond_plugin_perceive::backend::BackendKind;
use opensecond_plugin_perceive::dto::{
    PerceiveAnalyzeResponse, PerceiveCalibrationReloadResponse, PerceiveConfigView,
    PerceiveDecisionsResponse, PerceiveFeedbackResponse, PerceiveGrammarResponse,
    PerceiveProbeResponse, PerceiveSummaryResponse,
};
use opensecond_plugin_perceive::manifest::{RECOMMENDED_MODEL_ID, RECOMMENDED_MODEL_VERSION};
use opensecond_plugin_perceive::{PERCEIVE_PLUGIN_ID, PerceiveBootstrapConfig, PerceivePlugin};
use opensecond_plugin_sdk::{OpenSecondPlugin, TurnContextInput};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::{builtin_plugins, builtin_plugins_reading_with_perceive};
use opensecond_server::services::builtin_ai::BuiltinAi;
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

struct TestPerceiveArtifacts {
    gguf_path: std::path::PathBuf,
    manifest_path: std::path::PathBuf,
    calibration_path: std::path::PathBuf,
    digest: String,
}

async fn write_test_perceive_artifacts(
    dir: &std::path::Path,
    tau_high: f64,
) -> TestPerceiveArtifacts {
    tokio::fs::create_dir_all(dir).await.unwrap();
    let gguf_path = dir.join("perceive-1.7b-v2-q4_k_m.gguf");
    let synthetic_bytes = b"synthetic-gguf-header-no-repo-weights";
    tokio::fs::write(&gguf_path, synthetic_bytes).await.unwrap();
    let digest = sha256_hex(synthetic_bytes);

    let manifest_path = dir.join("manifest.json");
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

    let calibration_path = dir.join("calibration.json");
    tokio::fs::write(
        &calibration_path,
        serde_json::to_vec(&json!({
            "schema_version": 2,
            "model_id": RECOMMENDED_MODEL_ID,
            "model_version": RECOMMENDED_MODEL_VERSION,
            "quantization": "Q4_K_M",
            "gguf_sha256": digest,
            "tau_low": 0.33,
            "tau_high": tau_high,
            "platt": { "slope": 5.4, "intercept": -2.6 }
        }))
        .unwrap(),
    )
    .await
    .unwrap();

    TestPerceiveArtifacts {
        gguf_path,
        manifest_path,
        calibration_path,
        digest,
    }
}

#[derive(Default)]
struct MockPerceiveServerState {
    local_calls: Mutex<u32>,
    hosted_calls: Mutex<u32>,
    saw_v2_json_schema: Mutex<bool>,
    saw_v1_gbnf: Mutex<bool>,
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
                |State(st): State<Arc<MockPerceiveServerState>>, raw_body: String| async move {
                    let body: Value = serde_json::from_str(&raw_body).unwrap();
                    *st.local_calls.lock().unwrap() += 1;
                    let is_v2_req = body.get("response_format").is_some();
                    if is_v2_req {
                        let schema_props =
                            &body["response_format"]["json_schema"]["schema"]["properties"];
                        let wire_order_ok = raw_body.find("\"response_format\"").is_some_and(|rf| {
                            let rf_slice = &raw_body[rf..];
                            rf_slice.find("\"properties\":{").is_some_and(|rp| {
                                let root_props = &rf_slice[rp..];
                                match (
                                    root_props.find("\"track_b\":{"),
                                    root_props.find("\"track_a\":{"),
                                ) {
                                    (Some(b), Some(a)) if b < a => {
                                        let a_slice = &root_props[a..];
                                        a_slice.find("\"properties\":{").is_some_and(|ap| {
                                            let a_props = &a_slice[ap..];
                                            matches!(
                                                (
                                                    a_props.find("\"dialogue_act\":{"),
                                                    a_props.find("\"claims\":{"),
                                                ),
                                                (Some(act), Some(claims)) if act < claims
                                            )
                                        })
                                    }
                                    _ => false,
                                }
                            })
                        });
                        let valid_v2 = body.get("grammar").is_none()
                            && body.get("repeat_penalty").and_then(Value::as_f64) == Some(1.0)
                            && body.get("cache_prompt").and_then(Value::as_bool) == Some(true)
                            && body
                                .get("max_tokens")
                                .and_then(Value::as_u64)
                                .is_some_and(|n| n <= 256)
                            && body["response_format"]["type"] == "json_schema"
                            && body["response_format"]["json_schema"]["name"] == "perception_v2"
                            && body["response_format"]["json_schema"]["strict"] == true
                            && schema_props.get("track_b").is_some()
                            && schema_props.get("track_a").is_some()
                            && wire_order_ok;
                        if valid_v2 {
                            *st.saw_v2_json_schema.lock().unwrap() = true;
                        }
                    } else {
                        let has_grammar = body
                            .get("grammar")
                            .and_then(Value::as_str)
                            .is_some_and(|g| g.contains("track-b") && g.contains("track-a"));
                        if has_grammar {
                            *st.saw_v1_gbnf.lock().unwrap() = true;
                        }
                    }
                    let mod_fact = if is_v2_req { "Asserted" } else { "Fact" };
                    let pol_assert = if is_v2_req { "Affirmative" } else { "Assert" };
                    let mod_plan = if is_v2_req { "Proposed" } else { "Plan" };
                    let user_prompt = body["messages"][1]["content"].as_str().unwrap_or_default();
                    let atlas_value = if user_prompt.contains("Atlas oncall is Tariq") {
                        Some(("Tariq", "Atlas oncall is Tariq"))
                    } else if user_prompt.contains("Atlas oncall is Nadia") {
                        Some(("Nadia", "Atlas oncall is Nadia"))
                    } else {
                        None
                    };

                    let (lift_json, tokens) = if let Some((val, quote)) = atlas_value {
                        let json_str = format!(
                            r#"{{"track_b":{{"social_tone":"neutral","summary_notes":"Reported Atlas oncall {val}"}},"track_a":{{"dialogue_act":"Inform","modality":"{mod_fact}","polarity":"{pol_assert}","should_mutate_belief":true,"claims":[{{"entity":"Atlas","attribute":"oncall","value":"{val}","polarity":"{pol_assert}","evidence_quote":"{quote}"}}]}}}}"#
                        );
                        let tail = format!(
                            r#","claims":[{{"entity":"Atlas","attribute":"oncall","value":"{val}","polarity":"{pol_assert}","evidence_quote":"{quote}"}}]}}}}"#
                        );
                        let toks = json!([
                            { "token": format!(r#"{{"track_b":{{"social_tone":"neutral","summary_notes":"Reported Atlas oncall {val}"}},"track_a":{{"dialogue_act":""#), "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Inform", "logprob": -0.02, "top_logprobs": [{ "token": "Inform", "logprob": -0.02 }, { "token": "Request", "logprob": -4.90 }] },
                            { "token": "\",\"modality\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": mod_fact, "logprob": -0.02, "top_logprobs": [{ "token": mod_fact, "logprob": -0.02 }, { "token": mod_plan, "logprob": -4.90 }] },
                            { "token": "\",\"polarity\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": pol_assert, "logprob": -0.02, "top_logprobs": [{ "token": pol_assert, "logprob": -0.02 }, { "token": "Neutral", "logprob": -5.10 }] },
                            { "token": "\",\"should_mutate_belief\":", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "true", "logprob": -0.01, "top_logprobs": [{ "token": "true", "logprob": -0.01 }, { "token": "false", "logprob": -5.60 }] },
                            { "token": tail, "logprob": -0.01, "top_logprobs": [] }
                        ]);
                        (json_str, toks)
                    } else if user_prompt.contains("Meet at 6?") {
                        let json_str = format!(
                            r#"{{"track_b":{{"social_tone":"warm","summary_notes":"Confirmed meeting proposal"}},"track_a":{{"dialogue_act":"Confirm","modality":"{mod_fact}","polarity":"{pol_assert}","should_mutate_belief":true,"claims":[{{"entity":"Maya","attribute":"meeting_time","value":"18:00","polarity":"{pol_assert}","evidence_quote":"Meet at 6?"}}]}}}}"#
                        );
                        let tail = format!(
                            r#","claims":[{{"entity":"Maya","attribute":"meeting_time","value":"18:00","polarity":"{pol_assert}","evidence_quote":"Meet at 6?"}}]}}}}"#
                        );
                        let toks = json!([
                            { "token": "{\"track_b\":{\"social_tone\":\"warm\",\"summary_notes\":\"Confirmed meeting proposal\"},\"track_a\":{\"dialogue_act\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Confirm", "logprob": -0.03, "top_logprobs": [{ "token": "Confirm", "logprob": -0.03 }, { "token": "Inform", "logprob": -4.60 }] },
                            { "token": "\",\"modality\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": mod_fact, "logprob": -0.02, "top_logprobs": [{ "token": mod_fact, "logprob": -0.02 }, { "token": mod_plan, "logprob": -4.80 }] },
                            { "token": "\",\"polarity\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": pol_assert, "logprob": -0.02, "top_logprobs": [{ "token": pol_assert, "logprob": -0.02 }, { "token": "Neutral", "logprob": -5.10 }] },
                            { "token": "\",\"should_mutate_belief\":", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "true", "logprob": -0.02, "top_logprobs": [{ "token": "true", "logprob": -0.02 }, { "token": "false", "logprob": -5.50 }] },
                            { "token": tail, "logprob": -0.01, "top_logprobs": [] }
                        ]);
                        (json_str, toks)
                    } else {
                        let act_q = if is_v2_req { "Ask" } else { "Request" };
                        let mod_q = if is_v2_req { "Uncertain" } else { "Question" };
                        let json_str = format!(
                            r#"{{"track_b":{{"social_tone":"professional","summary_notes":"Requested verification of OPS-42"}},"track_a":{{"dialogue_act":"{act_q}","modality":"{mod_q}","polarity":"Neutral","should_mutate_belief":false,"claims":[]}}}}"#
                        );
                        let toks = json!([
                            { "token": "{\"track_b\":{\"social_tone\":\"professional\",\"summary_notes\":\"Requested verification of OPS-42\"},\"track_a\":{\"dialogue_act\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": act_q, "logprob": -0.04, "top_logprobs": [{ "token": act_q, "logprob": -0.04 }, { "token": "Inform", "logprob": -4.20 }] },
                            { "token": "\",\"modality\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": mod_q, "logprob": -0.03, "top_logprobs": [{ "token": mod_q, "logprob": -0.03 }, { "token": mod_fact, "logprob": -4.40 }] },
                            { "token": "\",\"polarity\":\"", "logprob": -0.01, "top_logprobs": [] },
                            { "token": "Neutral", "logprob": -0.02, "top_logprobs": [{ "token": "Neutral", "logprob": -0.02 }, { "token": pol_assert, "logprob": -4.90 }] },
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
                        r#"{"track_b":{"social_tone":"sarcastic","summary_notes":"Sarcastic hyperbole about freight"},"track_a":{"dialogue_act":"Joke","modality":"NonLiteral","polarity":"Neutral","should_mutate_belief":false,"claims":[{"entity":"freight","attribute":"transport","value":"private jet","polarity":"Assert","evidence_quote":"private jet"}]}}"#.to_owned()
                    } else if user_prompt.contains("Atlas oncall is Tariq") {
                        r#"{"track_b":{"social_tone":"neutral","summary_notes":"Reported Atlas oncall Tariq"},"track_a":{"dialogue_act":"Inform","modality":"Fact","polarity":"Assert","should_mutate_belief":true,"claims":[{"entity":"Atlas","attribute":"oncall","value":"Tariq","polarity":"Assert","evidence_quote":"Atlas oncall is Tariq"}]}}"#.to_owned()
                    } else if user_prompt.contains("Atlas oncall is Nadia") {
                        r#"{"track_b":{"social_tone":"neutral","summary_notes":"Reported Atlas oncall Nadia"},"track_a":{"dialogue_act":"Inform","modality":"Fact","polarity":"Assert","should_mutate_belief":true,"claims":[{"entity":"Atlas","attribute":"oncall","value":"Nadia","polarity":"Assert","evidence_quote":"Atlas oncall is Nadia"}]}}"#.to_owned()
                    } else {
                        r#"{"track_b":{"social_tone":"warm","summary_notes":"Hosted acknowledgement"},"track_a":{"dialogue_act":"Backchannel","modality":"Fact","polarity":"Neutral","should_mutate_belief":false,"claims":[]}}"#.to_owned()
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
    assert_eq!(page.plugins.len(), 26);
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
        "ops",
        "onboarding",
        "calendar",
        "voice",
        "routines",
        "notes",
        "family",
        "theme",
        "calls",
        "hands",
        "messaging",
        "lab",
        "connections",
        "workspace-transfer",
        "provisioning",
        "screen",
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
        actor_agent_id: None,
        readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
            space: opensecond_core::SpaceId::PERSONAL,
            room_cutoff: None,
        },
        has_guests_in_room: false,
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
        summary.artifact.manifest_version.as_deref(),
        Some(RECOMMENDED_MODEL_VERSION)
    );
    assert!(summary.artifact.manifest_sha256.is_some());
    assert!(summary.calibration.calibration_sha256.is_some());
    assert_eq!(
        summary.grounding.consumers,
        vec!["beliefs".to_owned(), "memory".to_owned()]
    );
    assert!(!summary.grounding.active);
    let initial_cal_sha = summary.calibration.calibration_sha256.clone().unwrap();
    assert_eq!(
        summary.artifact.actual_sha256.as_deref(),
        Some(digest.as_str())
    );
    assert!(summary.calibration.loaded);
    assert!((summary.calibration.tau_low - 0.33).abs() < 1e-9);
    assert!((summary.calibration.tau_high - 0.89).abs() < 1e-9);
    assert!((summary.calibration.platt_slope - 5.4).abs() < 1e-9);
    assert!((summary.calibration.platt_intercept + 2.6).abs() < 1e-9);

    // Reload updated calibration.json cleanly and verify new SHA-256 + Platt reset.
    tokio::fs::write(
        &cal_path,
        serde_json::to_vec(&json!({
            "schema_version": 2,
            "model_id": RECOMMENDED_MODEL_ID,
            "model_version": RECOMMENDED_MODEL_VERSION,
            "quantization": "Q4_K_M",
            "gguf_sha256": digest,
            "tau_low": 0.35,
            "tau_high": 0.91,
            "platt": { "slope": 5.6, "intercept": -2.7 }
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/calibration/reload",
        &bearer,
        json!({ "calibrationPath": cal_path.display().to_string(), "resetOnlinePlatt": true }),
    )
    .await;
    assert_eq!(st, 200, "reload error: {body}");
    let reloaded: PerceiveCalibrationReloadResponse = serde_json::from_str(&body).unwrap();
    assert!(reloaded.reloaded);
    assert!(reloaded.online_platt_reset);
    assert!((reloaded.calibration.tau_high - 0.91).abs() < 1e-9);
    assert_ne!(
        reloaded.calibration.calibration_sha256.as_deref(),
        Some(initial_cal_sha.as_str())
    );

    // Invalid reload returns 400 and leaves the active 0.91 calibration intact.
    let (st, _) = post_json(
        &router,
        "/api/plugins/perceive/calibration/reload",
        &bearer,
        json!({ "calibrationPath": model_dir.join("missing-cal.json").display().to_string() }),
    )
    .await;
    assert_eq!(st, 400);
    let (st, body) = get_json(&router, "/api/plugins/perceive/summary", &bearer).await;
    assert_eq!(st, 200);
    let preserved: PerceiveSummaryResponse = serde_json::from_str(&body).unwrap();
    assert!((preserved.calibration.tau_high - 0.91).abs() < 1e-9);
    assert_eq!(
        preserved.calibration.calibration_sha256,
        reloaded.calibration.calibration_sha256
    );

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
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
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
    assert!(*mock_state.saw_v2_json_schema.lock().unwrap());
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
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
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
    assert_eq!(evt.payload["dialogueAct"], "Question");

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
    let agent_token = h
        .state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: AgentId::MAIN,
                space_id: opensecond_core::SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: Some(RoomId::MAIN),
                run_id: None,
                session_id: None,
                runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                lane: opensecond_server::services::agent_turns::direct_dm_lane(
                    RoomId::MAIN,
                    AgentId::MAIN,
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
    let more_desc = tools
        .tools
        .iter()
        .find(|t| t.name == "more_tools")
        .map_or_default(|t| t.description.as_str());
    for name in ["perceive_status", "perceive_recent", "perceive_feedback"] {
        assert!(
            !tools.tools.iter().any(|t| t.name == name),
            "{name} should be lazy, not eager"
        );
        assert!(
            more_desc
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|tok| tok == name),
            "missing lazy tool {name} from more_tools: {more_desc}"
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

    // Verify modelVersion "v1" preserves legacy GBNF grammar fallback.
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({ "modelVersion": "v1" }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/analyze",
        &bearer,
        json!({
            "roomId": 1,
            "senderName": "Tariq",
            "text": "Please verify OPS-42 status",
            "persist": false
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert!(*mock_state.saw_v1_gbnf.lock().unwrap());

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
        ("GET", "/api/plugins/perceive/probe"),
        ("POST", "/api/plugins/perceive/calibration/reload"),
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

    // GET /probe 200 while disabled
    let (st, body) = get_json(&router, "/api/plugins/perceive/probe", &bearer).await;
    assert_eq!(st, 200);
    check("GET", "/api/plugins/perceive/probe", st, &body);

    // POST /calibration/reload 400 on missing file
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/calibration/reload",
        &bearer,
        json!({ "modelPath": h.dir.path().join("does-not-exist.gguf").display().to_string() }),
    )
    .await;
    assert_eq!(st, 400);
    check(
        "POST",
        "/api/plugins/perceive/calibration/reload",
        st,
        &body,
    );

    // POST /calibration/reload 200 with valid v2 artifacts
    let reload_arts =
        write_test_perceive_artifacts(&h.dir.path().join("openapi-reload"), 0.89).await;
    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/calibration/reload",
        &bearer,
        json!({
            "modelPath": reload_arts.gguf_path.display().to_string(),
            "manifestPath": reload_arts.manifest_path.display().to_string(),
            "calibrationPath": reload_arts.calibration_path.display().to_string(),
            "resetOnlinePlatt": true
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    check(
        "POST",
        "/api/plugins/perceive/calibration/reload",
        st,
        &body,
    );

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

#[tokio::test]
async fn perceive_live_chat_grounding_feeds_beliefs_and_space_partitioned_memory() {
    let h = setup_app().await;
    let bearer = sign_in_bearer(&h.state).await;
    let router = opensecond_server::app::router(h.state.clone(), Duration::from_secs(10));

    let arts = write_test_perceive_artifacts(&h.dir.path().join("grounding-v2"), 0.89).await;
    let mock_state = Arc::new(MockPerceiveServerState::default());
    let mock_router = build_mock_backend_router(Arc::clone(&mock_state));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_task = tokio::spawn(async move {
        drop(axum::serve(listener, mock_router).await);
    });
    let mock_base = format!("http://{mock_addr}");

    let (st, body) = post_json(
        &router,
        "/api/plugins/perceive/config",
        &bearer,
        json!({
            "backend": "local_llama_cpp",
            "localEndpointUrl": mock_base,
            "modelPath": arts.gguf_path.display().to_string(),
            "manifestPath": arts.manifest_path.display().to_string(),
            "calibrationPath": arts.calibration_path.display().to_string(),
            "quantization": "Q4_K_M"
        }),
    )
    .await;
    assert_eq!(st, 200, "{body}");

    let (st, body) = get_json(&router, "/api/plugins/perceive/probe", &bearer).await;
    assert_eq!(st, 200, "{body}");
    let probe: PerceiveProbeResponse = serde_json::from_str(&body).unwrap();
    assert!(probe.backend.reachable, "{probe:?}");
    assert!(probe.calibration_loaded, "{probe:?}");
    assert!(probe.artifact_verified, "{probe:?}");
    assert!(probe.grounding_active, "{probe:?}");

    // Create a second Space and channel so Space-partitioned chat grounding is exercised.
    let db =
        Database::connect(&DatabaseUrl::from_path(&h.dir.path().join("opensecond.db")).unwrap())
            .await
            .unwrap();
    let now = Timestamp::from_second(1_796_900_100).unwrap();
    let work_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Engineering".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let eng_lead = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("eng-lead").unwrap(),
                name: "Engineering Lead".to_owned(),
                principal: "owner".to_owned(),
                dm_room_id: Some(RoomId::MAIN),
                home_space: work_space.id,
                principal_kind: PrincipalKind::InternalSpecialist,
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();
    let work_room = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "eng-oncall".to_owned(),
                space: work_space.id,
                visibility: Visibility::Public,
                agents: vec![(eng_lead.id, AgentMode::Active)],
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    let work_space_id = work_space.id.get();

    // Personal Space turn (Room 1)
    let (st, _) = post_json(
        &router,
        paths::TALK,
        &bearer,
        json!({ "room": 1, "text": "Atlas oncall is Tariq" }),
    )
    .await;
    assert_eq!(st, 200);
    h.assistant.notify.notified().await;

    // Work Space turn
    let (st, _) = post_json(
        &router,
        paths::TALK,
        &bearer,
        json!({ "room": work_room.id.get(), "text": "Atlas oncall is Nadia" }),
    )
    .await;
    assert_eq!(st, 200);
    h.assistant.notify.notified().await;

    // Wait for downstream BeliefsPlugin + MemoryPlugin grounding fan-out to finish.
    let mut grounded_ok = false;
    let mut last_beliefs = None;
    let mut last_mem = None;
    for _ in 0..80 {
        let (_, b_body) = get_json(&router, "/api/plugins/beliefs/summary", &bearer).await;
        let beliefs: BeliefsSummary = serde_json::from_str(&b_body).unwrap();
        let (_, m_body) =
            get_json(&router, "/api/plugins/memory/grounding?limit=20", &bearer).await;
        let mem_ground: MemoryGroundingResponse = serde_json::from_str(&m_body).unwrap();
        let has_personal = mem_ground
            .receipts
            .iter()
            .any(|r| r.value == "Tariq" && r.slot_key.contains("/chat/"));
        let has_work = mem_ground.receipts.iter().any(|r| {
            r.value == "Nadia"
                && r.slot_key
                    .contains(&format!("/chat/space:{work_space_id}/"))
        });
        last_beliefs = Some(beliefs.clone());
        last_mem = Some(mem_ground);
        if beliefs.chat_beliefs >= 2 && has_personal && has_work {
            grounded_ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    if !grounded_ok {
        let (_, p_body) = get_json(&router, "/api/plugins/perceive/summary", &bearer).await;
        let (_, d_body) =
            get_json(&router, "/api/plugins/perceive/decisions?limit=10", &bearer).await;
        panic!(
            "grounding incomplete: beliefs={last_beliefs:?} mem={last_mem:?} perceive={p_body} decisions={d_body} mock_local_calls={}",
            *mock_state.local_calls.lock().unwrap()
        );
    }

    // Zero cross-space conflict: both claims expand in their own Space partitions.
    let (st, rev_body) = get_json(
        &router,
        "/api/plugins/memory/revisions?outcome=expanded&limit=20",
        &bearer,
    )
    .await;
    assert_eq!(st, 200);
    let revisions: MemoryRevisionsResponse = serde_json::from_str(&rev_body).unwrap();
    assert!(
        revisions.open_conflicts.is_empty(),
        "Space-partitioned chat facts must not collide: {:?}",
        revisions.open_conflicts
    );
    let (st, m_body) = get_json(&router, "/api/plugins/memory/grounding?limit=20", &bearer).await;
    assert_eq!(st, 200);
    let mem_ground: MemoryGroundingResponse = serde_json::from_str(&m_body).unwrap();
    let personal_receipt = mem_ground
        .receipts
        .iter()
        .find(|r| r.value == "Tariq")
        .unwrap();
    assert!(personal_receipt.source_ref.contains("space:1"));
    assert!(!personal_receipt.slot_key.contains("/space:"));
    let work_receipt = mem_ground
        .receipts
        .iter()
        .find(|r| r.value == "Nadia")
        .unwrap();
    assert!(
        work_receipt
            .source_ref
            .contains(&format!("space:{work_space_id}"))
    );
    assert!(
        work_receipt
            .slot_key
            .contains(&format!("/chat/space:{work_space_id}/"))
    );

    let (st, sum_body) = get_json(&router, "/api/plugins/perceive/summary", &bearer).await;
    assert_eq!(st, 200);
    let sum: PerceiveSummaryResponse = serde_json::from_str(&sum_body).unwrap();
    assert!(sum.grounding.active);
    assert_eq!(
        sum.grounding.consumers,
        vec!["beliefs".to_owned(), "memory".to_owned()]
    );
    assert!(sum.grounding.packets_emitted >= 2, "{:?}", sum.grounding);
    assert!(sum.grounding.packets_delivered >= 4, "{:?}", sum.grounding);

    // Abort backend and ensure live turns still fail-open promptly without blocking.
    mock_task.abort();
    let t0 = Instant::now();
    let (st, _) = post_json(
        &router,
        paths::TALK,
        &bearer,
        json!({ "room": 1, "text": "Talk while perceive is offline" }),
    )
    .await;
    assert_eq!(st, 200);
    h.assistant.notify.notified().await;
    assert!(t0.elapsed() < Duration::from_secs(3));

    h.state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn perceive_bootstrap_activates_configured_backend_and_calibration() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-06T12:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let assistant = Arc::new(RecordingAssistant::default());

    let arts = write_test_perceive_artifacts(&dir.path().join("bootstrap-v2"), 0.89).await;
    let mock_state = Arc::new(MockPerceiveServerState::default());
    let mock_router = build_mock_backend_router(mock_state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_task = tokio::spawn(async move {
        drop(axum::serve(listener, mock_router).await);
    });
    let mock_base = format!("http://{mock_addr}");

    let bootstrap = PerceiveBootstrapConfig {
        backend: Some(BackendKind::HostedHttp),
        hosted_endpoint_url: Some(mock_base),
        model_path: Some(arts.gguf_path.display().to_string()),
        expected_sha256: Some(arts.digest.clone()),
        manifest_path: Some(arts.manifest_path.display().to_string()),
        calibration_path: Some(arts.calibration_path.display().to_string()),
        quantization: Some("Q4_K_M".to_owned()),
        ..PerceiveBootstrapConfig::default()
    };

    let perceive = PerceivePlugin::with_bootstrap(bootstrap.clone());
    let plugins: Vec<Arc<dyn OpenSecondPlugin>> = vec![
        Arc::new(MemoryPlugin::with_grounding(Arc::new(
            perceive.ground_feed_for("memory"),
        ))),
        Arc::new(BeliefsPlugin::with_grounding(Arc::new(
            perceive.ground_feed_for("beliefs"),
        ))),
        Arc::new(perceive),
    ];

    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        assistant: Arc::clone(&assistant) as _,
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins,
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let bearer = sign_in_bearer(&state).await;

    let (st, body) = get_json(&router, "/api/plugins/perceive/summary", &bearer).await;
    assert_eq!(st, 200, "{body}");
    let sum: PerceiveSummaryResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(sum.backend.kind, BackendKind::HostedHttp);
    assert!(sum.backend.configured);
    assert!(sum.artifact.verified);
    assert_eq!(
        sum.artifact.manifest_version.as_deref(),
        Some(RECOMMENDED_MODEL_VERSION)
    );
    assert!(sum.calibration.loaded);
    assert!(sum.grounding.active);
    assert_eq!(
        sum.grounding.consumers,
        vec!["beliefs".to_owned(), "memory".to_owned()]
    );

    let (st, body) = get_json(&router, "/api/plugins/perceive/probe", &bearer).await;
    assert_eq!(st, 200, "{body}");
    let probe: PerceiveProbeResponse = serde_json::from_str(&body).unwrap();
    assert!(probe.backend.reachable);
    assert!(probe.calibration_loaded);
    assert!(probe.artifact_verified);
    assert!(probe.grounding_active);

    // Also confirm server helper `builtin_plugins_reading_with_perceive` wires without error.
    let ai = BuiltinAi::new(
        &opensecond_server::config::FocusExtractorConfig::default(),
        &dir.path().join("secrets"),
        &reqwest::Client::new(),
        opensecond_server::services::ember_lite::EmberLite::default(),
    );
    let wired = builtin_plugins_reading_with_perceive(&ai, bootstrap);
    assert!(wired.iter().any(|p| p.manifest().id == PERCEIVE_PLUGIN_ID));

    mock_task.abort();
    state.plugins().shutdown(Duration::from_secs(2)).await;
}
