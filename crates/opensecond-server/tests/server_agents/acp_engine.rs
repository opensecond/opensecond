//! The ember's model resolution, with scripted agents in place of the real ones: a room's
//! model picks the agent (Claude's CLI, or the ACP agent for Gemini), a switch is noted in the
//! room, the ACP session gets the agent CLI's system prompt and the server's MCP endpoint with the
//! room's token over the protocol, the reply is the last text it wrote, and a turn it can't take
//! goes to another model, the room told why.
#![expect(clippy::unwrap_used, reason = "a test: a failure here fails it")]

use std::sync::Arc;

use opensecond_api::mcp::SERVER_NAME;
use opensecond_api::paths;
use opensecond_core::RoomId;
use opensecond_db::Database;
use opensecond_server::services::acp::engine::EngineSwitch;
use opensecond_server::services::acp::{AcpAssistant, AcpConfig};
use opensecond_server::services::claude::ClaudeAssistant;
use opensecond_server::services::ember_model::{Catalog, EmberModels, ModelChoice, Provider};
use opensecond_server::services::talk::Assistant;
use serde_json::{Value, json};

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, config, init, is_user, result};
use opensecond_core::session::Session;

/// A CLI that answers every message with `CLI: <text>`.
fn cli() -> Arc<FakeCli> {
    FakeCli::new(|_, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let said = line["message"]["content"].as_str().unwrap_or_default();
        vec![init("s-1"), result(&format!("CLI: {said}"))]
    })
}

/// An ACP agent that answers a prompt with a note, a tool call and `ACP: <text>`; its new
/// session is `a-1`. `refuse`: the method it refuses.
fn acp(refuse: Option<&'static str>) -> Arc<FakeCli> {
    FakeCli::new(move |_, line| {
        let id = line["id"].clone();
        let method = line["method"].as_str().unwrap_or_default();
        if Some(method) == refuse {
            return vec![
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000,
                "message": "not today" } })
                .to_string(),
            ];
        }
        let done =
            |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        let update = |update: Value| {
            json!({ "jsonrpc": "2.0", "method": "session/update",
                "params": { "sessionId": "a-1", "update": update } })
            .to_string()
        };
        match method {
            "initialize" => vec![done(json!({ "protocolVersion": 1 }))],
            "session/new" => vec![done(json!({ "sessionId": "a-1" }))],
            "session/resume" | "session/set_model" => vec![done(json!({}))],
            "session/prompt" => {
                let said = line["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default();
                vec![
                    update(json!({ "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "Let me look." } })),
                    update(json!({ "sessionUpdate": "tool_call", "toolCallId": "c-1",
                        "name": "mcp_opensecond_tasks", "rawInput": {}, "status": "in_progress" })),
                    update(json!({ "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "ACP: " } })),
                    update(json!({ "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": said } })),
                    done(json!({ "stopReason": "end_turn" })),
                ]
            }
            _ => Vec::new(),
        }
    })
}

/// The engine switch over `cli` and `acp`: Claude's `a-model` (the default) and `b-model`,
/// and Gemini Neon (`a-neon`) on the ACP agent.
async fn app_on(cli: &Arc<FakeCli>, acp: &Arc<FakeCli>) -> TestApp {
    let made: Arc<std::sync::Mutex<Option<EmberModels>>> = Arc::default();
    let kept = Arc::clone(&made);
    let agent = switch(cli, acp, made);
    TestApp::with_agent_and(
        move |db, clock, _| agent(db, clock),
        move |dependencies, _| opensecond_server::app::Dependencies {
            ember_models: kept.lock().unwrap().clone(),
            ..dependencies
        },
    )
    .await
}

fn switch(
    cli: &Arc<FakeCli>,
    acp: &Arc<FakeCli>,
    made: Arc<std::sync::Mutex<Option<EmberModels>>>,
) -> impl FnOnce(&Database, Arc<opensecond_core::ManualClock>) -> Arc<dyn Assistant> {
    let (cli, acp) = (Arc::clone(cli), Arc::clone(acp));
    move |db, clock| {
        let claude = Arc::new(ClaudeAssistant::new(
            config(&[]),
            cli,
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
            acp,
            db.settings(),
            Arc::clone(&clock) as _,
        ));
        let catalog = Catalog::default()
            .with(
                Provider::Claude,
                &["a-model=Claude A".to_owned(), "b-model=Claude B".to_owned()],
                vec![],
            )
            .with(
                Provider::Gemini,
                &["a-neon=Gemini Neon".to_owned()],
                vec!["A plan".to_owned()],
            );
        let models = EmberModels::new(
            db.settings(),
            db.rooms(),
            db.messages(),
            clock as _,
            catalog,
            Some(Arc::clone(&claude)),
        );
        *made.lock().unwrap() = Some(models.clone());
        Arc::new(EngineSwitch::new(claude, Some(acp), models))
    }
}

async fn chat(app: &TestApp, room: RoomId) -> Vec<(bool, String)> {
    let chat = app.state.state().state(room).await.unwrap().chat;
    chat.into_iter()
        .map(|line| (line.event, line.text))
        .collect()
}

async fn last_reply(app: &TestApp, room: RoomId) -> String {
    let chat = app.state.state().state(room).await.unwrap().chat;
    chat.iter()
        .rev()
        .find(|line| !line.event && !line.mine)
        .map_or_else(String::new, |line| line.text.clone())
}

async fn say(app: &TestApp, session: &Session, text: &str) {
    let said = app
        .call(
            Call::post(paths::TALK)
                .token(session)
                .json(&json!({ "text": text })),
        )
        .await;
    assert_eq!(said.status, 200);
    app.settle().await;
}

async fn choose(app: &TestApp, room: RoomId, choice: Option<ModelChoice>) {
    let resolved = choice.unwrap_or_else(|| ModelChoice {
        provider: Provider::Claude,
        model: "a-model".to_owned(),
        account: None,
    });
    app.state
        .ember_models()
        .set_room_target(room, &resolved)
        .await
        .unwrap();
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "one story, start to end")]
pub(crate) async fn a_room_on_gemini_is_answered_by_the_acp_agent_and_the_switch_is_noted() {
    let (cli, agent) = (cli(), acp(None));
    let app = app_on(&cli, &agent).await;
    let session = app.sign_in().await;

    // On the default, Claude's first model.
    say(&app, &session, "One").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "CLI: One");
    assert_eq!(agent.launches(), []);
    let default = app.state.ember_models().default().await.unwrap().unwrap();
    assert_eq!(app.state.ember_models().label(&default), "Claude A");
    let options = app.state.ember_models().options();
    assert_eq!(options.len(), 3);
    assert_eq!(options[2].accounts, ["A plan"]);

    // Main on Gemini Neon: noted in the room, in the model status, answered by the ACP agent.
    choose(
        &app,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;
    let statuses = app.state.ember_models().room_statuses().await.unwrap();
    let room = statuses.iter().find(|r| r.room == RoomId::MAIN).unwrap();
    assert_eq!(room.label, "Gemini Neon");
    assert_eq!(room.own.as_ref().unwrap().model, "a-neon");
    let lines = chat(&app, RoomId::MAIN).await;
    assert_eq!(
        lines.last().unwrap(),
        &(true, "Now answering with Gemini Neon.".to_owned())
    );
    let (choice, own) = app
        .state
        .ember_models()
        .of(RoomId::MAIN)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            app.state.ember_models().label(&choice).as_str(),
            own,
            app.state.ember_models().why_down(choice.provider).is_none(),
        ),
        ("Gemini Neon", true, true)
    );

    say(&app, &session, "Two").await;
    assert_eq!(
        last_reply(&app, RoomId::MAIN).await,
        "ACP: Two",
        "the last text it wrote"
    );
    say(&app, &session, "Three").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP: Three");
    assert_eq!(
        agent.launches().len(),
        1,
        "the session is kept between turns"
    );
    let launch = &agent.launches()[0];
    assert_eq!(launch.program.to_str(), Some("acp-agent"));
    assert_eq!(launch.args, ["acp"]);

    let lines: Vec<Value> = agent.lines().into_iter().map(|(_, line)| line).collect();
    let methods: Vec<&str> = lines.iter().filter_map(|l| l["method"].as_str()).collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "session/new",
            "session/set_model",
            "session/prompt",
            "session/prompt"
        ]
    );
    let new = &lines[1]["params"];
    let token = app.issue_room_token(RoomId::MAIN).await;
    assert_eq!(
        new["mcpServers"],
        json!([{ "type": "http", "name": SERVER_NAME,
            "url": format!("http://127.0.0.1:18990{}", paths::MCP_ROOM),
            "headers": [{ "name": "x-opensecond-schemas", "value": "flat" },
                { "name": "Authorization", "value": format!("Bearer {}", token.as_str()) }] }])
    );
    let prompt = new["_meta"]["antigravity"]["systemPrompt"]["append"]
        .as_str()
        .unwrap();
    assert!(
        prompt.contains("Answer in one line."),
        "the configured prompt: {prompt}"
    );
    assert!(
        prompt.contains("Memory. What you know about the owner"),
        "the agent CLI's own rules"
    );
    // The room is not in the static prompt (ADR 0045): the first turn's [Session] block says it.
    assert!(!prompt.contains("Rooms: you are in"), "{prompt}");
    let first = lines[3]["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(first.contains("Two"), "{first}");
    let raw: Vec<Value> = agent
        .raw_lines()
        .into_iter()
        .map(|(_, line)| line)
        .collect();
    let first = raw[3]["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(
        first.starts_with("[Session]\nRooms: you are in Main"),
        "{first}"
    );
    assert_eq!(new["cwd"], "/work");
    assert_eq!(lines[2]["params"]["modelId"], "a-neon");
    assert!(
        launch.args.iter().all(|arg| !arg.contains(token.as_str())),
        "the token is not on its command line"
    );

    // Back on the default: Claude again, the history kept, the switch noted.
    choose(&app, RoomId::MAIN, None).await;
    assert_eq!(
        chat(&app, RoomId::MAIN).await.last().unwrap(),
        &(true, "Now answering with Claude A.".to_owned())
    );
    say(&app, &session, "Four").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "CLI: Four");
}

#[tokio::test]
async fn a_room_s_claude_model_starts_its_session_on_it() {
    let (cli, agent) = (cli(), acp(None));
    let app = app_on(&cli, &agent).await;
    let session = app.sign_in().await;
    say(&app, &session, "One").await;
    choose(
        &app,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Claude,
            model: "b-model".to_owned(),
            account: None,
        }),
    )
    .await;
    say(&app, &session, "Two").await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 2, "started again on the new model");
    assert_eq!(launches[1].flag("--model"), Some("b-model"));
    assert_eq!(
        launches[1].flag("--resume"),
        Some("s-1"),
        "the conversation goes on"
    );
}

#[tokio::test]
pub(crate) async fn a_model_that_can_t_be_chosen_is_refused() {
    let (cli, agent) = (cli(), acp(None));
    let app = app_on(&cli, &agent).await;
    for choice in [
        ModelChoice {
            provider: Provider::Gemini,
            model: "no-such".to_owned(),
            account: None,
        },
        ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: Some("no-such".to_owned()),
        },
    ] {
        assert!(
            app.state
                .ember_models()
                .set_room_target(RoomId::MAIN, &choice)
                .await
                .is_err(),
            "{choice:?}"
        );
    }
    let default = app.state.ember_models().default().await.unwrap().unwrap();
    assert_eq!(app.state.ember_models().label(&default), "Claude A");
}

#[tokio::test]
async fn a_turn_gemini_cannot_take_goes_to_claude_and_the_room_is_told() {
    let (cli, agent) = (cli(), acp(Some("session/new")));
    let app = app_on(&cli, &agent).await;
    let session = app.sign_in().await;
    choose(
        &app,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;
    say(&app, &session, "Hello").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "CLI: Hello");
    let told: Vec<String> = chat(&app, RoomId::MAIN)
        .await
        .into_iter()
        .filter(|(event, text)| *event && text.contains("isn't available"))
        .map(|(_, text)| text)
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with("Gemini Neon isn't available now: it refused the turn"),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("Claude A answers here meanwhile"),
        "{}",
        told[0]
    );
    assert!(
        app.state
            .ember_models()
            .why_down(Provider::Gemini)
            .is_some()
    );
    // Told once an outage.
    say(&app, &session, "Again").await;
    let told = chat(&app, RoomId::MAIN)
        .await
        .into_iter()
        .filter(|(_, t)| t.contains("isn't available"))
        .count();
    assert_eq!(told, 1);
}

#[tokio::test]
async fn a_kept_acp_session_is_resumed() {
    let (cli, agent) = (cli(), acp(None));
    let app = app_on(&cli, &agent).await;
    let session = app.sign_in().await;
    choose(
        &app,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;
    let db = Database::connect(&app.url).await.unwrap();
    db.settings()
        .set(
            &opensecond_db::SettingKey::<String>::named(format!("acpSession:{}", RoomId::MAIN)),
            &"a-0".to_owned(),
        )
        .await
        .unwrap();
    say(&app, &session, "Again").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP: Again");
    let lines: Vec<Value> = agent.lines().into_iter().map(|(_, line)| line).collect();
    assert_eq!(lines[1]["method"], "session/resume");
    assert_eq!(lines[1]["params"]["sessionId"], "a-0");
}

fn scripted_acp_with_sessions(
    on_prompt: impl Fn(&str, &str) -> Vec<Value> + Send + Sync + 'static,
) -> Arc<FakeCli> {
    let next_id = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let on_prompt = Arc::new(on_prompt);
    FakeCli::new(move |_, line| {
        let id = line["id"].clone();
        let method = line["method"].as_str().unwrap_or_default();
        let done =
            |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        match method {
            "initialize" => vec![done(json!({ "protocolVersion": 1 }))],
            "session/new" => {
                let n = next_id.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                vec![done(json!({ "sessionId": format!("a-{n}") }))]
            }
            "session/resume" | "session/set_model" => vec![done(json!({}))],
            "session/prompt" => {
                let session_id = line["params"]["sessionId"].as_str().unwrap_or_default();
                let prompt_text = line["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default();
                on_prompt(session_id, prompt_text)
                    .into_iter()
                    .map(|mut msg| {
                        if msg.get("id").is_some()
                            || msg.get("result").is_some()
                            || msg.get("error").is_some()
                        {
                            msg["id"] = id.clone();
                        }
                        msg.to_string()
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    })
}

fn acp_text_update(sid: &str, text: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": sid,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": text }
            }
        }
    })
}

fn acp_end_turn() -> Value {
    json!({ "jsonrpc": "2.0", "id": 0, "result": { "stopReason": "end_turn" } })
}

#[tokio::test]
async fn a_room_recovers_from_inline_acp_not_found_with_fresh_session_and_context_handoff() {
    let (cli, agent) = (
        cli(),
        scripted_acp_with_sessions(|session_id, prompt_text| {
            if session_id == "a-1" && prompt_text.contains("Two") {
                return vec![
                    acp_text_update(
                        session_id,
                        "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n",
                    ),
                    acp_end_turn(),
                ];
            }
            let reply = if prompt_text.contains("Two") {
                "ACP: Two"
            } else if prompt_text.contains("Three") {
                "ACP: Three"
            } else {
                "ACP: One"
            };
            vec![acp_text_update(session_id, reply), acp_end_turn()]
        }),
    );
    let app = app_on(&cli, &agent).await;
    let session = app.sign_in().await;
    choose(
        &app,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;

    say(&app, &session, "One").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP: One");

    say(&app, &session, "Two").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP: Two");

    let messages = chat(&app, RoomId::MAIN).await;
    assert!(
        messages
            .iter()
            .all(|(_, text)| !text.contains("NOT_FOUND") && !text.contains('⚠')),
        "raw 404 error leaked into room chat: {messages:?}"
    );
    assert_eq!(agent.stopped(), [0], "stale agent process was closed");
    assert_eq!(agent.launches().len(), 2, "fresh process opened once");
    let launch_1_methods: Vec<String> = agent
        .lines()
        .into_iter()
        .filter(|(launch, _)| *launch == 1)
        .filter_map(|(_, line)| line["method"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        launch_1_methods,
        [
            "initialize",
            "session/new",
            "session/set_model",
            "session/prompt"
        ]
    );
    // As written: the handover is the fresh session's boot envelope (ADR 0045).
    let retry_prompt = agent
        .raw_lines()
        .into_iter()
        .filter(|(launch, line)| *launch == 1 && line["method"] == "session/prompt")
        .map(|(_, line)| {
            line["params"]["prompt"][0]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .next()
        .unwrap();
    assert!(retry_prompt.starts_with("[Session]\n"), "{retry_prompt}");
    assert!(retry_prompt.contains("NOT_FOUND (404)"), "{retry_prompt}");
    assert!(retry_prompt.contains("One"), "{retry_prompt}");
    assert!(retry_prompt.contains("ACP: One"), "{retry_prompt}");
    assert!(retry_prompt.ends_with("Two"), "{retry_prompt}");

    let db = Database::connect(&app.url).await.unwrap();
    let kept = db
        .settings()
        .get(&opensecond_db::SettingKey::<String>::named(format!(
            "acpSession:{}",
            RoomId::MAIN
        )))
        .await
        .unwrap();
    assert_eq!(kept.as_deref(), Some("a-2"));

    // Next turn reuses the recovered session a-2 cleanly without launching a third process.
    say(&app, &session, "Three").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP: Three");
    assert_eq!(agent.launches().len(), 2);
    assert_eq!(cli.launches().len(), 0);
}

#[tokio::test]
async fn a_room_recovers_from_mid_turn_acp_not_found_after_tool_call() {
    let (cli, agent) = (
        cli(),
        scripted_acp_with_sessions(|session_id, prompt_text| {
            if session_id == "a-1" && prompt_text.contains("Check") {
                return vec![
                    json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": session_id,
                            "update": {
                                "sessionUpdate": "tool_call",
                                "toolCallId": "tc-1",
                                "name": "read_file",
                                "rawInput": { "Path": "Cargo.toml" },
                                "status": "completed"
                            }
                        }
                    }),
                    acp_text_update(
                        session_id,
                        "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n",
                    ),
                    acp_end_turn(),
                ];
            }
            let reply = if prompt_text.contains("Check") {
                "Recovered after tool call"
            } else {
                "ACP: Ready"
            };
            vec![acp_text_update(session_id, reply), acp_end_turn()]
        }),
    );
    let app = app_on(&cli, &agent).await;
    let session = app.sign_in().await;
    choose(
        &app,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;

    say(&app, &session, "Warmup").await;
    say(&app, &session, "Check").await;
    assert_eq!(
        last_reply(&app, RoomId::MAIN).await,
        "Recovered after tool call"
    );
    let messages = chat(&app, RoomId::MAIN).await;
    assert!(
        messages
            .iter()
            .all(|(_, text)| !text.contains("NOT_FOUND") && !text.contains('⚠')),
        "{messages:?}"
    );
    let retry_prompt = agent
        .lines()
        .into_iter()
        .filter(|(launch, line)| *launch == 1 && line["method"] == "session/prompt")
        .map(|(_, line)| {
            line["params"]["prompt"][0]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .next()
        .unwrap();
    assert!(
        retry_prompt.contains("Reading Cargo.toml"),
        "{retry_prompt}"
    );
    assert!(
        retry_prompt.contains("Do not repeat side-effecting actions"),
        "{retry_prompt}"
    );
    assert_eq!(cli.launches().len(), 0);
}

#[tokio::test]
async fn a_room_recovers_from_rpc_not_found_and_falls_back_when_persistent() {
    // Part A: RPC NOT_FOUND recovers cleanly in a fresh session.
    let (cli_a, agent_a) = (
        cli(),
        scripted_acp_with_sessions(|sid, _| {
            if sid == "a-1" {
                vec![json!({
                    "jsonrpc": "2.0",
                    "id": 0,
                    "error": {
                        "code": -32002,
                        "message": "NOT_FOUND (code 404): Requested entity was not found."
                    }
                })]
            } else {
                vec![acp_text_update(sid, "Recovered RPC"), acp_end_turn()]
            }
        }),
    );
    let app_a = app_on(&cli_a, &agent_a).await;
    let session_a = app_a.sign_in().await;
    choose(
        &app_a,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;
    say(&app_a, &session_a, "One").await;
    assert_eq!(last_reply(&app_a, RoomId::MAIN).await, "Recovered RPC");
    assert_eq!(agent_a.launches().len(), 2);
    assert_eq!(cli_a.launches().len(), 0);

    // Part B: Persistent NOT_FOUND on both initial and fresh retry caps at 1 retry, clears
    // kept session id, and falls back cleanly to Claude.
    let (cli_b, agent_b) = (
        cli(),
        scripted_acp_with_sessions(|sid, _| {
            vec![
                acp_text_update(
                    sid,
                    "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n",
                ),
                acp_end_turn(),
            ]
        }),
    );
    let app_b = app_on(&cli_b, &agent_b).await;
    let session_b = app_b.sign_in().await;
    choose(
        &app_b,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;
    say(&app_b, &session_b, "Fallback").await;
    assert_eq!(last_reply(&app_b, RoomId::MAIN).await, "CLI: Fallback");
    assert_eq!(
        agent_b.launches().len(),
        2,
        "capped at 1 fresh-session retry"
    );
    let told: Vec<String> = chat(&app_b, RoomId::MAIN)
        .await
        .into_iter()
        .filter(|(event, text)| *event && text.contains("isn't available"))
        .map(|(_, text)| text)
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("Gemini lost its session entity"),
        "{}",
        told[0]
    );
    let messages = chat(&app_b, RoomId::MAIN).await;
    assert!(
        messages.iter().all(|(_, text)| !text.contains('⚠')),
        "raw ⚠ leaked: {messages:?}"
    );
    let db = Database::connect(&app_b.url).await.unwrap();
    let kept = db
        .settings()
        .get(&opensecond_db::SettingKey::<String>::named(format!(
            "acpSession:{}",
            RoomId::MAIN
        )))
        .await
        .unwrap();
    assert_eq!(kept, None, "stale session id cleared on persistent 404");
}

#[tokio::test]
async fn an_invalid_argument_refusal_restarts_the_agent_without_leaking_raw_warning() {
    let (cli, agent) = (
        cli(),
        scripted_acp_with_sessions(|session_id, prompt_text| {
            if prompt_text.contains("One") {
                return vec![
                    json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": session_id,
                            "update": {
                                "sessionUpdate": "tool_call",
                                "toolCallId": "c-1",
                                "name": "read_file",
                                "rawInput": {},
                                "status": "completed"
                            }
                        }
                    }),
                    acp_text_update(
                        session_id,
                        "\n⚠ INVALID_ARGUMENT (code 400): Request contains an invalid argument.\n",
                    ),
                    acp_end_turn(),
                ];
            }
            vec![acp_text_update(session_id, "ACP: Two"), acp_end_turn()]
        }),
    );
    let app = app_on(&cli, &agent).await;
    let session = app.sign_in().await;
    choose(
        &app,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;

    say(&app, &session, "One").await;
    let reply = last_reply(&app, RoomId::MAIN).await;
    assert!(
        reply.starts_with(
            "Gemini refused this request: Request contains an invalid argument \
             (INVALID_ARGUMENT, HTTP 400)."
        ),
        "{reply}"
    );
    assert!(!reply.contains('⚠'), "{reply}");
    assert_eq!(agent.stopped(), [0]);

    say(&app, &session, "Two").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP: Two");
    let launch_1_methods: Vec<String> = agent
        .lines()
        .into_iter()
        .filter(|(launch, _)| *launch == 1)
        .filter_map(|(_, line)| line["method"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(launch_1_methods[1], "session/resume");
}

fn invalid_argument_turn(session_id: &str) -> Vec<Value> {
    vec![
        json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session_id,
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "c-1",
                    "name": "read_file",
                    "rawInput": {},
                    "status": "completed"
                }
            }
        }),
        acp_text_update(
            session_id,
            "\n⚠ INVALID_ARGUMENT (code 400): Request contains an invalid argument.\n",
        ),
        acp_end_turn(),
    ]
}

#[tokio::test]
async fn a_room_recovers_from_repeated_inline_acp_invalid_argument_with_fresh_session() {
    let (cli_a, agent_a) = (
        cli(),
        scripted_acp_with_sessions(|session_id, prompt_text| {
            if session_id == "a-1" {
                return invalid_argument_turn(session_id);
            }
            let reply = if prompt_text.contains("Two") {
                "ACP: Two"
            } else {
                "ACP: ok"
            };
            vec![acp_text_update(session_id, reply), acp_end_turn()]
        }),
    );
    let app_a = app_on(&cli_a, &agent_a).await;
    let session_a = app_a.sign_in().await;
    choose(
        &app_a,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;

    say(&app_a, &session_a, "One").await;
    let reply1 = last_reply(&app_a, RoomId::MAIN).await;
    assert!(reply1.contains("INVALID_ARGUMENT, HTTP 400"), "{reply1}");
    assert!(!reply1.contains('⚠'), "{reply1}");
    assert_eq!(agent_a.launches().len(), 1);

    say(&app_a, &session_a, "Two").await;
    assert_eq!(last_reply(&app_a, RoomId::MAIN).await, "ACP: Two");
    assert_eq!(
        agent_a.launches().len(),
        3,
        "initial a-1 + resumed a-1 + fresh a-2"
    );
    let launch_1_methods: Vec<String> = agent_a
        .lines()
        .into_iter()
        .filter(|(launch, _)| *launch == 1)
        .filter_map(|(_, line)| line["method"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(launch_1_methods[1], "session/resume");
    let launch_2_raw_lines: Vec<Value> = agent_a
        .raw_lines()
        .into_iter()
        .filter(|(launch, _)| *launch == 2)
        .map(|(_, line)| line)
        .collect();
    assert!(
        launch_2_raw_lines
            .iter()
            .any(|l| l["method"] == "session/new")
    );
    let retry_prompt = launch_2_raw_lines
        .iter()
        .find(|l| l["method"] == "session/prompt")
        .and_then(|l| l["params"]["prompt"][0]["text"].as_str())
        .unwrap();
    assert!(
        retry_prompt.contains("INVALID_ARGUMENT (400)"),
        "{retry_prompt}"
    );
    assert!(retry_prompt.contains("Reading a file"), "{retry_prompt}");
    let db_a = Database::connect(&app_a.url).await.unwrap();
    let kept_a = db_a
        .settings()
        .get(&opensecond_db::SettingKey::<String>::named(format!(
            "acpSession:{}",
            RoomId::MAIN
        )))
        .await
        .unwrap();
    assert_eq!(kept_a.as_deref(), Some("a-2"));
}

#[tokio::test]
async fn a_room_clears_kept_session_on_persistent_inline_acp_invalid_argument() {
    let (cli_b, agent_b) = (
        cli(),
        scripted_acp_with_sessions(|sid, _| invalid_argument_turn(sid)),
    );
    let app_b = app_on(&cli_b, &agent_b).await;
    let session_b = app_b.sign_in().await;
    choose(
        &app_b,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;
    say(&app_b, &session_b, "First").await;
    assert_eq!(agent_b.launches().len(), 1);
    say(&app_b, &session_b, "Second").await;
    let reply2 = last_reply(&app_b, RoomId::MAIN).await;
    assert!(reply2.contains("INVALID_ARGUMENT, HTTP 400"), "{reply2}");
    assert!(!reply2.contains('⚠'), "{reply2}");
    assert_eq!(
        agent_b.launches().len(),
        3,
        "initial a-1 + resumed a-1 + at most 1 fresh a-2 retry"
    );
    let db_b = Database::connect(&app_b.url).await.unwrap();
    let kept_b = db_b
        .settings()
        .get(&opensecond_db::SettingKey::<String>::named(format!(
            "acpSession:{}",
            RoomId::MAIN
        )))
        .await
        .unwrap();
    assert_eq!(kept_b, None, "stale session id cleared on persistent 400");
}

#[tokio::test]
async fn background_event_and_interactive_turns_use_separate_acp_sessions() {
    let (cli, agent) = (
        cli(),
        scripted_acp_with_sessions(|session_id, prompt_text| {
            let reply = if prompt_text.contains("Event:") {
                format!("ACP-EVENT({session_id})")
            } else {
                format!("ACP-DM({session_id})")
            };
            vec![acp_text_update(session_id, &reply), acp_end_turn()]
        }),
    );
    let app = app_on(&cli, &agent).await;
    let session = app.sign_in().await;
    choose(
        &app,
        RoomId::MAIN,
        Some(ModelChoice {
            provider: Provider::Gemini,
            model: "a-neon".to_owned(),
            account: None,
        }),
    )
    .await;

    // 1. First interactive user turn opens DirectDm session a-1.
    say(&app, &session, "First user message").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP-DM(a-1)");

    // 2. Background Event turn opens a separate BackgroundEvents session a-2 (not a-1).
    app.state
        .talk()
        .post(RoomId::MAIN, "check-in: status check".to_owned())
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP-EVENT(a-2)");

    // 3. Second interactive user turn still reuses DirectDm session a-1 without touching a-2.
    say(&app, &session, "Second user message").await;
    assert_eq!(last_reply(&app, RoomId::MAIN).await, "ACP-DM(a-1)");

    assert_eq!(
        agent.launches().len(),
        2,
        "one ACP process for DirectDm and one for BackgroundEvents"
    );

    let db = Database::connect(&app.url).await.unwrap();
    let dm_key = db
        .settings()
        .get(&opensecond_db::SettingKey::<String>::named(format!(
            "acpSession:{}",
            RoomId::MAIN
        )))
        .await
        .unwrap();
    let event_key = db
        .settings()
        .get(&opensecond_db::SettingKey::<String>::named(format!(
            "acpSession:event:{}",
            RoomId::MAIN
        )))
        .await
        .unwrap();
    assert_eq!(dm_key.as_deref(), Some("a-1"));
    assert_eq!(event_key.as_deref(), Some("a-2"));

    let dm_set_models: Vec<_> = agent
        .lines()
        .into_iter()
        .filter(|(launch, line)| *launch == 0 && line["method"] == "session/set_model")
        .collect();
    assert_eq!(
        dm_set_models.len(),
        1,
        "DirectDm session sets model only once and is never flipped by Event turns"
    );
}
