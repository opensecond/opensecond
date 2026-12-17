//! Per-room conversation context window tracking: Claude Code `stream-json`, ACP `usage_update`
//! and `session/prompt` fallback, compaction, unresumable reset, SQLite persistence across restarts,
//! room-scoped live SSE `room_context` events across v1/v2/v3, and the `showContextIndicator`
//! synced setting.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests assert explicit HTTP, SSE, and DB expectations directly"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end context tracking scenarios verify multi-turn flows in sequence"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use http_body_util::BodyExt as _;
use opensecond_api::error::ErrorBody;
use opensecond_api::paths;
use opensecond_api::room_context::{ROOM_CONTEXT_EVENT, RoomContextEvent};
use opensecond_api::settings::SettingsReply;
use opensecond_api::state::State;
use opensecond_core::session::Session;
use opensecond_core::{ManualClock, RoomId};
use opensecond_db::Database;
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::acp::engine::EngineSwitch;
use opensecond_server::services::acp::{AcpAssistant, AcpConfig};
use opensecond_server::services::claude::ClaudeAssistant;
use opensecond_server::services::ember_model::{Catalog, EmberModels, ModelChoice, Provider};
use opensecond_server::services::room_context::ContextInput;
use opensecond_server::services::talk::Assistant;
use serde_json::{Value, json};

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, config, error_result, init, is_user, result};

fn api_room_id(room: RoomId) -> opensecond_api::ids::RoomId {
    opensecond_api::ids::RoomId::from(room.get())
}

fn assistant_step_usage(
    model: &str,
    input_tokens: u64,
    cache_write_tokens: u64,
    cache_read_tokens: u64,
    parent_tool_use_id: Option<&str>,
    text: &str,
) -> String {
    json!({
        "type": "assistant",
        "parent_tool_use_id": parent_tool_use_id,
        "message": {
            "model": model,
            "usage": {
                "input_tokens": input_tokens,
                "cache_creation_input_tokens": cache_write_tokens,
                "cache_read_input_tokens": cache_read_tokens
            },
            "content": [{ "type": "text", "text": text }]
        }
    })
    .to_string()
}

fn result_with_model_windows(text: &str, model: &str, context_window: u64) -> String {
    json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": text,
        "num_turns": 1,
        "modelUsage": {
            model: {
                "contextWindow": context_window
            }
        }
    })
    .to_string()
}

fn compact_boundary(post_tokens: Option<u64>) -> String {
    let meta = post_tokens.map_or_else(
        || json!({ "trigger": "manual" }),
        |tokens| json!({ "trigger": "auto", "postTokens": tokens }),
    );
    json!({
        "type": "system",
        "subtype": "compact_boundary",
        "compactMetadata": meta
    })
    .to_string()
}

fn claude_agent(
    cli: &Arc<FakeCli>,
) -> impl FnOnce(&Database, Arc<ManualClock>) -> Arc<dyn Assistant> {
    let cli = Arc::clone(cli);
    move |db, clock| {
        Arc::new(ClaudeAssistant::new(
            config(&[]),
            cli,
            db.settings(),
            db.rooms(),
            clock as _,
        )) as Arc<dyn Assistant>
    }
}

async fn switch_app(cli: Arc<FakeCli>) -> TestApp {
    let made: Arc<std::sync::Mutex<Option<EmberModels>>> = Arc::default();
    let kept = Arc::clone(&made);
    TestApp::with_agent_and(
        move |db, clock, _| {
            let claude = Arc::new(ClaudeAssistant::new(
                config(&[]),
                Arc::clone(&cli) as _,
                db.settings(),
                db.rooms(),
                Arc::clone(&clock) as _,
            ));
            let acp = Arc::new(AcpAssistant::new(
                AcpConfig {
                    command: "acp-agent".into(),
                    args: vec!["acp".to_owned()],
                    model: None,
                    workdir: Some("/work".into()),
                    mcp_url: format!("http://127.0.0.1:18990{}", paths::MCP_ROOM),
                    max_sessions: 4,
                },
                cli as _,
                db.settings(),
                Arc::clone(&clock) as _,
            ));
            let catalog = Catalog::default()
                .with(
                    Provider::Claude,
                    &["claude-sonnet-4-6=Claude Sonnet 4.6".to_owned()],
                    vec![],
                )
                .with(
                    Provider::Gemini,
                    &["gemini-pro-orchestrator-neon=Gemini Neon".to_owned()],
                    vec!["Standard".to_owned()],
                );
            let models = EmberModels::new(
                db.settings(),
                db.rooms(),
                db.messages(),
                clock as _,
                catalog,
                Some(Arc::clone(&claude)),
            )
            .with_prefs(db.prefs());
            *made.lock().unwrap() = Some(models.clone());
            Arc::new(EngineSwitch::new(claude, Some(acp), models)) as Arc<dyn Assistant>
        },
        move |dependencies, _| Dependencies {
            ember_models: kept.lock().unwrap().clone(),
            ..dependencies
        },
    )
    .await
}

async fn say(app: &TestApp, session: &Session, text: &str) {
    let said = app
        .call(
            Call::post(paths::TALK)
                .token(session)
                .json(&json!({ "text": text })),
        )
        .await;
    assert_eq!(said.status, 200, "{}", said.text);
    app.settle().await;
}

async fn fetch_state(app: &TestApp, session: &Session) -> State {
    let answer = app.call(Call::get(paths::STATE).token(session)).await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    answer.read_as()
}

struct SseStream {
    body: Body,
    buffer: String,
}

impl SseStream {
    async fn open(app: &TestApp, path: &str, session: &Session) -> Self {
        let response = app.send(Call::get(path).token(session).request()).await;
        assert_eq!(response.status(), 200);
        Self {
            body: response.into_body(),
            buffer: String::new(),
        }
    }

    async fn next_named(&mut self) -> (Option<String>, String) {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let mut event_name = None;
                let mut data = Vec::new();
                for line in block.lines() {
                    if let Some(name) = line.strip_prefix("event: ") {
                        event_name = Some(name.trim().to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data.push(d);
                    }
                }
                if data.is_empty() {
                    continue;
                }
                return (event_name, data.join("\n"));
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), self.body.frame())
                .await
                .expect("SSE frame within 5 s")
                .expect("stream stays open")
                .expect("valid body frame");
            if let Ok(chunk) = frame.into_data() {
                self.buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    }

    async fn next_room_context(&mut self) -> RoomContextEvent {
        loop {
            let (name, data) = self.next_named().await;
            if name.as_deref() == Some(ROOM_CONTEXT_EVENT) {
                return serde_json::from_str(&data)
                    .unwrap_or_else(|e| panic!("invalid RoomContextEvent ({e}): {data}"));
            }
        }
    }
}

#[tokio::test]
pub(crate) async fn claude_stream_json_tracks_latest_top_level_step_ignores_subagents_and_refines_window()
 {
    let turn = Arc::new(AtomicUsize::new(0));
    let turn_counter = Arc::clone(&turn);
    let cli = FakeCli::new(move |_, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let n = turn_counter.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            vec![
                init("s-ctx-1"),
                assistant_step_usage("claude-sonnet-4-6", 1_000, 500, 3_500, None, "Step 1"),
                // Nested subagent step must never pollute parent room context usage.
                assistant_step_usage(
                    "claude-haiku-4-5",
                    50_000,
                    0,
                    100_000,
                    Some("toolu_sub_1"),
                    "Subagent step",
                ),
                assistant_step_usage("claude-sonnet-4-6", 2_000, 1_000, 7_000, None, "Step 2"),
                // Omit modelUsage on first turn to verify fallback window (`estimated = true`).
                result("First answer."),
            ]
        } else {
            vec![
                init("s-ctx-1"),
                assistant_step_usage("claude-sonnet-4-6", 3_000, 0, 247_000, None, "Big turn"),
                result_with_model_windows("Second answer.", "claude-sonnet-4-6", 1_000_000),
            ]
        }
    });

    let app = TestApp::with_agent(claude_agent(&cli)).await;
    let session = app.sign_in().await;
    assert_eq!(fetch_state(&app, &session).await.room_context, None);

    say(&app, &session, "First").await;
    let first = fetch_state(&app, &session)
        .await
        .room_context
        .expect("turn 1 context recorded");
    assert_eq!(first.used_tokens, 10_000);
    assert_eq!(first.max_tokens, 200_000);
    assert_eq!(first.percent, 5);
    assert_eq!(first.input_tokens, Some(2_000));
    assert_eq!(first.cache_write_tokens, Some(1_000));
    assert_eq!(first.cache_read_tokens, Some(7_000));
    assert_eq!(first.model.as_deref(), Some("claude-sonnet-4-6"));
    assert!(first.estimated);
    assert_eq!(first.compacted_at, None);

    say(&app, &session, "Second").await;
    let refined = fetch_state(&app, &session)
        .await
        .room_context
        .expect("turn 2 refined context recorded");
    assert_eq!(refined.used_tokens, 250_000);
    assert_eq!(refined.max_tokens, 1_000_000);
    assert_eq!(refined.percent, 25);
    assert_eq!(refined.input_tokens, Some(3_000));
    assert_eq!(refined.cache_write_tokens, Some(0));
    assert_eq!(refined.cache_read_tokens, Some(247_000));
    assert!(!refined.estimated);
}

#[tokio::test]
pub(crate) async fn claude_compaction_persistence_across_restart_and_unresumable_session_reset() {
    let turn = Arc::new(AtomicUsize::new(0));
    let turn_counter = Arc::clone(&turn);
    let cli = FakeCli::new(move |_, line| {
        if !is_user(line) {
            return Vec::new();
        }
        match turn_counter.fetch_add(1, Ordering::SeqCst) {
            0 => vec![
                init("s-compact-1"),
                assistant_step_usage("claude-sonnet-4-6", 2_000, 8_000, 110_000, None, "Full"),
                result_with_model_windows("Loaded.", "claude-sonnet-4-6", 200_000),
            ],
            1 => vec![
                init("s-compact-1"),
                compact_boundary(Some(18_000)),
                result("Compacted cleanly."),
            ],
            2 => vec![
                init("s-compact-1"),
                assistant_step_usage("claude-sonnet-4-6", 4_000, 0, 20_000, None, "Post"),
                result("After compaction."),
            ],
            _ => vec![
                init("s-compact-1"),
                compact_boundary(None),
                result("Manual compaction."),
            ],
        }
    });

    let app = TestApp::with_agent(claude_agent(&cli)).await;
    let session = app.sign_in().await;

    say(&app, &session, "Load context").await;
    let initial = fetch_state(&app, &session).await.room_context.unwrap();
    assert_eq!(initial.used_tokens, 120_000);
    assert_eq!(initial.max_tokens, 200_000);
    assert_eq!(initial.percent, 60);
    assert!(!initial.estimated);
    assert_eq!(initial.compacted_at, None);

    app.advance_minutes(2);
    say(&app, &session, "Compact").await;
    let compacted = fetch_state(&app, &session).await.room_context.unwrap();
    assert_eq!(compacted.used_tokens, 18_000);
    assert_eq!(compacted.max_tokens, 200_000);
    assert_eq!(compacted.percent, 9);
    assert!(!compacted.estimated);
    assert!(compacted.compacted_at.is_some());
    let compacted_at = compacted.compacted_at.clone();

    app.advance_minutes(1);
    say(&app, &session, "Next turn").await;
    let post = fetch_state(&app, &session).await.room_context.unwrap();
    assert_eq!(post.used_tokens, 24_000);
    assert_eq!(post.percent, 12);
    assert_eq!(
        post.compacted_at, compacted_at,
        "compactedAt stays attached"
    );

    app.advance_minutes(1);
    say(&app, &session, "Compact without count").await;
    let zeroed = fetch_state(&app, &session).await.room_context.unwrap();
    assert_eq!(zeroed.used_tokens, 0);
    assert_eq!(zeroed.percent, 0);
    assert!(zeroed.estimated);
    assert!(zeroed.compacted_at.is_some());

    // Restart over the same SQLite database and confirm snapshot survives.
    let restarted = app.restart().await;
    let after_restart = fetch_state(&restarted, &session).await;
    assert_eq!(after_restart.room_context, Some(zeroed));
    assert_eq!(after_restart.show_context_indicator, Some(true));

    // Fresh app: unresumable session clears stale context and emits `room_context` with `null`.
    let cli_one = FakeCli::new(|_, line| {
        if !is_user(line) {
            return Vec::new();
        }
        vec![
            init("s-gone"),
            assistant_step_usage("claude-sonnet-4-6", 5_000, 0, 15_000, None, "First"),
            result_with_model_windows("Done.", "claude-sonnet-4-6", 200_000),
        ]
    });
    let app_reset = TestApp::with_agent(claude_agent(&cli_one)).await;
    let reset_session = app_reset.sign_in().await;
    say(&app_reset, &reset_session, "Establish session").await;
    assert_eq!(
        fetch_state(&app_reset, &reset_session)
            .await
            .room_context
            .unwrap()
            .used_tokens,
        20_000
    );

    let cli_two = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        if launch.flag("--resume") == Some("s-gone") {
            vec![
                init("s-gone"),
                error_result("No conversation found with session ID: s-gone"),
            ]
        } else {
            vec![init("s-fresh"), result("Fresh start.")]
        }
    });
    let app_after_restart = app_reset.restart_with_agent(claude_agent(&cli_two)).await;
    let mut sse = SseStream::open(&app_after_restart, "/api/live?v=3", &reset_session).await;
    let (ev_name, _) = sse.next_named().await;
    assert_eq!(ev_name.as_deref(), Some("snapshot"));

    say(&app_after_restart, &reset_session, "Trigger reset").await;
    let cleared_event = sse.next_room_context().await;
    assert_eq!(cleared_event.room, api_room_id(RoomId::MAIN));
    assert_eq!(cleared_event.context, None);
    assert_eq!(
        fetch_state(&app_after_restart, &reset_session)
            .await
            .room_context,
        None
    );
}

#[tokio::test]
pub(crate) async fn acp_usage_update_and_prompt_usage_fallback_track_real_context() {
    let prompt_turn = Arc::new(AtomicUsize::new(0));
    let acp_prompts = Arc::clone(&prompt_turn);
    let cli = FakeCli::new(move |_, line| {
        let Some(method) = line.get("method").and_then(Value::as_str) else {
            return Vec::new();
        };
        let id = line.get("id").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => vec![
                json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } })
                    .to_string(),
            ],
            "session/new" => vec![
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "sessionId": "acp-ctx-1",
                        "models": { "currentModelId": "gemini-pro-orchestrator-neon" }
                    }
                })
                .to_string(),
            ],
            "session/set_model" => {
                vec![json!({ "jsonrpc": "2.0", "id": id, "result": {} }).to_string()]
            }
            "session/prompt" => {
                let n = acp_prompts.fetch_add(1, Ordering::SeqCst);
                let chunk = json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "acp-ctx-1",
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": format!("ACP answer {n}") }
                        }
                    }
                })
                .to_string();
                match n {
                    0 => vec![
                        // Explicit size + cumulative session/prompt total that must NOT overwrite `used`.
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "acp-ctx-1",
                                "update": {
                                    "sessionUpdate": "usage_update",
                                    "used": 42_000,
                                    "size": 1_000_000
                                }
                            }
                        })
                        .to_string(),
                        chunk,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "stopReason": "end_turn",
                                "usage": {
                                    "inputTokens": 120_000,
                                    "cachedReadTokens": 30_000,
                                    "outputTokens": 500,
                                    "totalTokens": 150_500
                                }
                            }
                        })
                        .to_string(),
                    ],
                    1 => vec![
                        // `usage_update` without `size`: fallback Gemini window + estimated = true.
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "acp-ctx-1",
                                "update": {
                                    "sessionUpdate": "usage_update",
                                    "used": 50_000
                                }
                            }
                        })
                        .to_string(),
                        chunk,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "stopReason": "end_turn" }
                        })
                        .to_string(),
                    ],
                    _ => vec![
                        // Omit `usage_update` -> fall back to `session/prompt` result usage.
                        chunk,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "stopReason": "end_turn",
                                "usage": {
                                    "inputTokens": 8_000,
                                    "cachedReadTokens": 12_000,
                                    "cachedWriteTokens": 0,
                                    "outputTokens": 400,
                                    "totalTokens": 20_400
                                }
                            }
                        })
                        .to_string(),
                    ],
                }
            }
            _ => Vec::new(),
        }
    });

    let app = switch_app(cli).await;
    let session = app.sign_in().await;
    app.state
        .ember_models()
        .set_room_target(
            RoomId::MAIN,
            &ModelChoice {
                provider: Provider::Gemini,
                model: "gemini-pro-orchestrator-neon".to_owned(),
                account: None,
            },
        )
        .await
        .unwrap();

    say(&app, &session, "ACP turn 1").await;
    let ctx1 = fetch_state(&app, &session)
        .await
        .room_context
        .expect("ACP turn 1 context");
    assert_eq!(ctx1.used_tokens, 42_000);
    assert_eq!(ctx1.max_tokens, 1_000_000);
    assert_eq!(ctx1.percent, 4);
    assert!(!ctx1.estimated);
    assert_eq!(ctx1.model.as_deref(), Some("gemini-pro-orchestrator-neon"));

    say(&app, &session, "ACP turn 2").await;
    let ctx2 = fetch_state(&app, &session)
        .await
        .room_context
        .expect("ACP turn 2 context");
    assert_eq!(ctx2.used_tokens, 50_000);
    assert_eq!(ctx2.max_tokens, 1_000_000);
    assert_eq!(ctx2.percent, 5);
    assert!(ctx2.estimated);

    say(&app, &session, "ACP turn 3").await;
    let ctx3 = fetch_state(&app, &session)
        .await
        .room_context
        .expect("ACP turn 3 fallback context");
    assert_eq!(ctx3.used_tokens, 20_000);
    assert_eq!(ctx3.max_tokens, 1_000_000);
    assert_eq!(ctx3.percent, 2);
    assert_eq!(ctx3.input_tokens, Some(8_000));
    assert_eq!(ctx3.cache_read_tokens, Some(12_000));
    assert_eq!(ctx3.cache_write_tokens, Some(0));
    assert!(ctx3.estimated);
}

#[tokio::test]
pub(crate) async fn live_sse_streams_room_context_events_scoped_to_room_across_v1_v2_v3() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let other = db.rooms().create("Other", app.clock_now()).await.unwrap();

    let mut v1 = SseStream::open(&app, "/api/live", &session).await;
    let mut v2 = SseStream::open(&app, "/api/live?v=2", &session).await;
    let mut v3 = SseStream::open(&app, "/api/live?v=3", &session).await;

    // Drain initial stream frames so all three broadcast receivers are active.
    assert_eq!(v1.next_named().await.0, None);
    assert_eq!(v2.next_named().await.0.as_deref(), Some("snapshot"));
    assert_eq!(v3.next_named().await.0.as_deref(), Some("snapshot"));

    // Update on `other` room must NOT arrive on Main room SSE streams.
    app.state
        .room_context()
        .record_usage(
            other.id,
            ContextInput {
                used_tokens: 99_999,
                max_tokens: 200_000,
                input_tokens: Some(99_999),
                cache_read_tokens: None,
                cache_write_tokens: None,
                model: Some("claude-sonnet-4-6".to_owned()),
                estimated: false,
            },
        )
        .await
        .unwrap();

    // Update then clear on Main room must arrive on v1, v2, and v3 streams.
    app.state
        .room_context()
        .record_usage(
            RoomId::MAIN,
            ContextInput {
                used_tokens: 15_000,
                max_tokens: 200_000,
                input_tokens: Some(1_000),
                cache_read_tokens: Some(14_000),
                cache_write_tokens: Some(0),
                model: Some("claude-sonnet-4-6".to_owned()),
                estimated: false,
            },
        )
        .await
        .unwrap();
    app.state.room_context().clear(RoomId::MAIN).await.unwrap();

    for stream in [&mut v1, &mut v2, &mut v3] {
        let updated = stream.next_room_context().await;
        assert_eq!(updated.room, api_room_id(RoomId::MAIN));
        let usage = updated.context.expect("Main context payload");
        assert_eq!(usage.used_tokens, 15_000);
        assert_eq!(usage.percent, 8);

        let cleared = stream.next_room_context().await;
        assert_eq!(cleared.room, api_room_id(RoomId::MAIN));
        assert_eq!(cleared.context, None);
    }
}

#[tokio::test]
pub(crate) async fn show_context_indicator_setting_defaults_true_toggles_persists_and_validates() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let initial = fetch_state(&app, &session).await;
    assert_eq!(initial.show_context_indicator, Some(true));

    let hide = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "showContextIndicator": false })),
        )
        .await;
    assert_eq!(hide.status, 200, "{}", hide.text);
    let reply: SettingsReply = hide.read_as();
    assert!(reply.ok);
    assert_eq!(reply.state.show_context_indicator, Some(false));

    assert_eq!(
        fetch_state(&app, &session).await.show_context_indicator,
        Some(false)
    );

    // Invalid payloads are refused cleanly with 400 and leave the setting unchanged.
    for invalid in [json!("yes"), json!(1), json!(null)] {
        let refused = app
            .call(
                Call::post(paths::SETTINGS)
                    .token(&session)
                    .json(&json!({ "showContextIndicator": invalid })),
            )
            .await;
        assert_eq!(refused.status, 400, "{invalid}");
        assert_eq!(refused.json()["ok"], false);
    }
    assert_eq!(
        fetch_state(&app, &session).await.show_context_indicator,
        Some(false)
    );

    // Survives server restart over the same SQLite DB.
    let restarted = app.restart().await;
    assert_eq!(
        fetch_state(&restarted, &session)
            .await
            .show_context_indicator,
        Some(false)
    );

    let show = restarted
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "showContextIndicator": true })),
        )
        .await;
    assert_eq!(show.status, 200, "{}", show.text);
    assert_eq!(
        show.read_as::<SettingsReply>().state.show_context_indicator,
        Some(true)
    );

    // Even in report mode, changing synced device settings requires a signed-in device.
    let report_app = TestApp::with_mode(AuthMode::Report).await;
    let unauthed = report_app
        .call(Call::post(paths::SETTINGS).json(&json!({ "showContextIndicator": false })))
        .await;
    assert_eq!(unauthed.status, 401, "{}", unauthed.text);
    assert_eq!(
        unauthed.read_as::<ErrorBody>(),
        ErrorBody::sign_in_required()
    );
}
