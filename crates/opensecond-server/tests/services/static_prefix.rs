//! The static-prefix caching law (ADR 0045 Section 5), with scripted agents: a session's system
//! prompt stays byte for byte the same while the profile, the rules, the rooms and the cards
//! change; each change reaches it once, as one labeled block before the turn's text; the ACP
//! session is never closed for one; a resume sends the bytes the prefix ledger kept; and a
//! session made under an older prefix epoch is retired with a handover.
#![expect(clippy::unwrap_used, reason = "tests: a failure fails them")]

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use opensecond_api::node::LinkKind;
use opensecond_api::paths;
use opensecond_core::RoomId;
use opensecond_core::session::Session;
use opensecond_db::Database;
use opensecond_plugin_sdk::{
    BeforeTurnCompactHook, Capability, HookKind, HookRegistrar, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginManifest, SessionCompactAction, TurnContextInput,
};
use opensecond_server::services::acp::engine::EngineSwitch;
use opensecond_server::services::acp::{AcpAssistant, AcpConfig};
use opensecond_server::services::claude::ClaudeAssistant;
use opensecond_server::services::ember_model::{Catalog, EmberModels, ModelChoice, Provider};
use opensecond_server::services::session_envelope::{PREFIX_EPOCH, RETIRED_PREFACE};
use opensecond_server::services::talk::Assistant;
use serde_json::{Value, json};

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, agent_kept, config, init, is_request, is_user, result};

/// A CLI that answers every message with `Echo: <text>`; its session is `s-1`, or the one it
/// resumes.
fn echoing() -> Arc<FakeCli> {
    FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let session = launch.flag("--resume").unwrap_or("s-1").to_owned();
        let said = line["message"]["content"].as_str().unwrap_or_default();
        vec![init(&session), result(&format!("Echo: {said}"))]
    })
}

/// A CLI whose every new conversation gets the next id (`s-1`, `s-2`, …): one turn a launch.
fn numbered() -> Arc<FakeCli> {
    let made = Arc::new(AtomicUsize::new(0));
    FakeCli::new(move |launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let session = launch.flag("--resume").map_or_else(
            || format!("s-{}", made.fetch_add(1, Ordering::SeqCst) + 1),
            str::to_owned,
        );
        vec![init(&session), result("Done.")]
    })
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

/// The system prompts the CLI was started with, in order.
fn initialized(cli: &FakeCli) -> Vec<String> {
    cli.raw_lines()
        .into_iter()
        .filter(|(_, line)| is_request(line, "initialize"))
        .map(|(_, line)| {
            line["request"]["appendSystemPrompt"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

/// The labels of the delta blocks `text` starts with.
fn updates(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("[Session update: "))
        .map(|rest| rest.trim_end_matches(']').to_owned())
        .collect()
}

async fn db(app: &TestApp) -> Database {
    Database::connect(&app.url).await.unwrap()
}

/// Owner-made state changes, each with the one delta it is to produce.
#[derive(Clone, Copy, Debug)]
enum Change {
    Profile,
    Rules,
    RoomMade,
    RoomRenamed,
    OwnCard,
    LinkedCard,
}

impl Change {
    const ALL: [Self; 6] = [
        Self::Profile,
        Self::Rules,
        Self::RoomMade,
        Self::RoomRenamed,
        Self::OwnCard,
        Self::LinkedCard,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Profile => "PROFILE_CHANGED",
            Self::Rules => "RULES_CHANGED",
            Self::RoomMade | Self::RoomRenamed => "CHANNELS_CHANGED",
            Self::OwnCard | Self::LinkedCard => "CARD_CHANGED",
        }
    }

    /// Makes the change in `app`, where `linked` is a room linked to Main (with a card).
    async fn make(self, app: &TestApp, session: &Session, linked: RoomId) {
        let db = db(app).await;
        let now = app.clock_now();
        match self {
            Self::Profile => {
                let set = app
                    .call(Call::post(paths::SETTINGS).token(session).json(&json!({
                        "factSet": { "category": "preferences", "title": "Mornings",
                            "text": "No calls before 10" }
                    })))
                    .await;
                assert_eq!(set.status, 200, "{}", set.text);
            }
            Self::Rules => {
                app.state
                    .learning()
                    .unwrap()
                    .set_lesson(None, "Say which file you changed.", None)
                    .await
                    .unwrap();
            }
            Self::RoomMade => {
                db.rooms().create("Garden", now).await.unwrap();
            }
            Self::RoomRenamed => {
                db.rooms()
                    .update_owner(linked, Some("Atlas renamed"), None, None)
                    .await
                    .unwrap();
            }
            Self::OwnCard => {
                app.state
                    .nodes()
                    .set_card(RoomId::MAIN, "Decided: ship on Friday.", "assistant")
                    .await
                    .unwrap();
            }
            Self::LinkedCard => {
                app.state
                    .nodes()
                    .set_card(linked, "Atlas: the API is frozen.", "assistant")
                    .await
                    .unwrap();
            }
        }
    }
}

/// A room linked to Main, with a card.
async fn linked_room(app: &TestApp) -> RoomId {
    let room = db(app)
        .await
        .rooms()
        .create("Atlas", app.clock_now())
        .await
        .unwrap()
        .id;
    app.state
        .nodes()
        .set_link(RoomId::MAIN, room, LinkKind::RelatesTo, None, "person")
        .await
        .unwrap();
    app.state
        .nodes()
        .set_card(room, "Atlas: planning.", "assistant")
        .await
        .unwrap();
    room
}

#[tokio::test]
async fn context_changes_keep_the_cli_prompt_and_send_exactly_one_delta_each() {
    let cli = echoing();
    let app = TestApp::with_agent(agent_kept(&cli, config(&[]), Arc::default())).await;
    let session = app.sign_in().await;
    let linked = linked_room(&app).await;

    say(&app, &session, "Hello").await;
    // The first turn: the boot envelope, then the person's words, never inside it.
    let first = cli.raw_said()[0].clone();
    assert!(
        first.starts_with("[Session]\nRooms: you are in Main"),
        "{first}"
    );
    assert!(first.contains("Conversation context:\n"), "{first}");
    assert!(
        first.contains("Atlas [relates_to]: Atlas: planning."),
        "{first}"
    );
    assert!(first.ends_with("[/Session]\n\nHello"), "{first}");
    // The system prompt is static: no rooms, no cards, no profile.
    let prompt = initialized(&cli)[0].clone();
    assert!(prompt.contains("Answer in one line."), "{prompt}");
    assert!(
        prompt.contains("[Session]"),
        "the rules say what the blocks are"
    );
    for dynamic in [
        "Rooms: you are in",
        "Conversation context:",
        "Atlas",
        "About the user:",
    ] {
        assert!(!prompt.contains(dynamic), "{dynamic} in {prompt}");
    }

    // Nothing changed: the next turn is the person's words alone.
    say(&app, &session, "Again").await;
    assert_eq!(cli.raw_said()[1], "Again");

    for (index, change) in Change::ALL.into_iter().enumerate() {
        change.make(&app, &session, linked).await;
        let words = format!("After {change:?}");
        say(&app, &session, &words).await;
        let sent = cli.raw_said()[index + 2].clone();
        assert_eq!(updates(&sent), [change.label()], "{change:?}: {sent}");
        assert!(sent.contains(&format!("\n\n{words}")), "{change:?}: {sent}");
        assert!(
            !sent.contains("[Session]\n"),
            "{change:?}: no second boot block"
        );
        // The same session, started once, with the same bytes.
        assert_eq!(cli.launches().len(), 1, "{change:?}");
        assert_eq!(
            initialized(&cli),
            std::slice::from_ref(&prompt),
            "{change:?}"
        );
    }
    // Shown once: the turn after is the words alone again.
    say(&app, &session, "Quiet").await;
    assert_eq!(cli.raw_said().last().unwrap(), "Quiet");
}

#[tokio::test]
async fn a_resume_replays_the_frozen_prefix_even_when_the_static_rules_changed() {
    let cli = echoing();
    let kept: Arc<Mutex<Option<Arc<ClaudeAssistant>>>> = Arc::default();
    let app = TestApp::with_agent(agent_kept(&cli, config(&[]), Arc::clone(&kept))).await;
    let session = app.sign_in().await;
    say(&app, &session, "Hello").await;
    let ledger = db(&app).await.prefix_ledger();
    let mut row = ledger.get("s-1").await.unwrap().unwrap();
    assert_eq!(row.prefix_text, initialized(&cli)[0]);
    assert_eq!(row.engine, "claude");
    assert_eq!(row.lane, "room:1");
    assert_eq!(row.prefix_epoch, PREFIX_EPOCH);

    // As if an older build had started it with other static rules.
    row.prefix_text = "An older build's rules.".to_owned();
    ledger.put(&row).await.unwrap();
    // Its session closes (idle, made room, a restart): the next turn resumes it.
    kept.lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .reset_room_session(RoomId::MAIN);
    say(&app, &session, "Again").await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[1].flag("--resume"), Some("s-1"));
    assert_eq!(
        initialized(&cli)[1],
        "An older build's rules.",
        "the ledger's bytes, not newly built ones"
    );
    assert_eq!(
        cli.raw_said()[1],
        "Again",
        "a known session gets no second boot block"
    );
}

#[tokio::test]
async fn a_session_made_under_an_older_prefix_epoch_is_retired_with_a_handover() {
    let cli = numbered();
    let app = TestApp::with_agent(agent_kept(&cli, config(&[]), Arc::default())).await;
    let session = app.sign_in().await;
    app.state
        .nodes()
        .set_card(RoomId::MAIN, "Decided: ship on Friday.", "assistant")
        .await
        .unwrap();
    say(&app, &session, "Hello").await;
    let ledger = db(&app).await.prefix_ledger();
    let mut row = ledger.get("s-1").await.unwrap().unwrap();
    row.prefix_epoch = PREFIX_EPOCH - 1;
    ledger.put(&row).await.unwrap();

    // Retired at its next turn, open or not: a new conversation with a handover.
    say(&app, &session, "Next").await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[1].flag("--resume"), None, "not resumed");
    let sent = cli.raw_said()[1].clone();
    assert!(sent.starts_with("[Session]\n"), "{sent}");
    assert!(sent.contains(RETIRED_PREFACE), "{sent}");
    assert!(
        sent.contains("Decided: ship on Friday."),
        "the card: {sent}"
    );
    assert!(sent.contains("Hello"), "its latest messages: {sent}");
    assert!(sent.ends_with("[/Session]\n\nNext"), "{sent}");
    // The new session starts on the same static bytes; the old row is gone.
    let prompts = initialized(&cli);
    assert_eq!(prompts[0], prompts[1]);
    assert_eq!(ledger.get("s-1").await.unwrap(), None);
    let new = ledger.get("s-2").await.unwrap().unwrap();
    assert_eq!(new.prefix_epoch, PREFIX_EPOCH);
    assert_eq!(new.prefix_text, prompts[1]);
}

/// An ACP agent that answers every prompt with `ACP: done`; its new sessions are `a-1`, `a-2`.
fn acp() -> Arc<FakeCli> {
    let made = Arc::new(AtomicUsize::new(0));
    FakeCli::new(move |_, line| {
        let id = line["id"].clone();
        let done =
            |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        match line["method"].as_str().unwrap_or_default() {
            "initialize" => vec![done(json!({ "protocolVersion": 1 }))],
            "session/new" => {
                let n = made.fetch_add(1, Ordering::SeqCst) + 1;
                vec![done(json!({ "sessionId": format!("a-{n}") }))]
            }
            "session/resume" | "session/set_model" => vec![done(json!({}))],
            "session/prompt" => {
                let session = line["params"]["sessionId"].clone();
                vec![
                    json!({ "jsonrpc": "2.0", "method": "session/update",
                        "params": { "sessionId": session, "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "ACP: done" } } } })
                    .to_string(),
                    done(json!({ "stopReason": "end_turn" })),
                ]
            }
            _ => Vec::new(),
        }
    })
}

/// The engine switch over `cli` and the ACP agent `acp`, the ledger and the owner's rules and
/// profile bound, Main on Gemini; `kept` gets the ACP assistant.
fn on_gemini(
    cli: &Arc<FakeCli>,
    acp: &Arc<FakeCli>,
    kept: Arc<Mutex<Option<Arc<AcpAssistant>>>>,
    made: Arc<Mutex<Option<EmberModels>>>,
) -> impl FnOnce(&Database, Arc<opensecond_core::ManualClock>) -> Arc<dyn Assistant> {
    let (cli, acp) = (Arc::clone(cli), Arc::clone(acp));
    move |db, clock| {
        let rules = opensecond_server::services::learning::build_learning_service(
            db.corrections(),
            db.settings(),
            db.conversation(),
            Arc::clone(&clock) as _,
        );
        let profile = opensecond_server::services::profile::build_profile_service(
            opensecond_server::services::facts::build_fact_service(
                opensecond_server::services::facts::FactService::folder_beside(db.path()),
                Arc::clone(&clock) as _,
                db.events(),
                None,
            ),
            db.projects(),
            Arc::clone(&clock) as _,
            jiff::tz::TimeZone::UTC,
        );
        let claude = Arc::new(
            ClaudeAssistant::new(
                config(&[]),
                cli,
                db.settings(),
                db.rooms(),
                Arc::clone(&clock) as _,
            )
            .with_rules(rules)
            .with_profile(profile)
            .with_ledger(db.prefix_ledger()),
        );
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
        *kept.lock().unwrap() = Some(Arc::clone(&acp));
        let catalog = Catalog::default()
            .with(Provider::Claude, &["a-model=Claude A".to_owned()], vec![])
            .with(Provider::Gemini, &["a-neon=Gemini Neon".to_owned()], vec![]);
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

/// The ACP prompts' text, in order, as written.
fn prompts(acp: &FakeCli) -> Vec<String> {
    acp.raw_lines()
        .into_iter()
        .filter(|(_, line)| line["method"] == "session/prompt")
        .map(|(_, line)| {
            line["params"]["prompt"][0]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

/// The methods the ACP agent was called with, in order.
fn methods(acp: &FakeCli) -> Vec<String> {
    acp.raw_lines()
        .into_iter()
        .filter_map(|(_, line)| line["method"].as_str().map(str::to_owned))
        .collect()
}

/// The system prompt sent with each `session/new` or `session/resume`, in order.
fn acp_prefixes(acp: &FakeCli) -> Vec<(String, String)> {
    acp.raw_lines()
        .into_iter()
        .filter(|(_, line)| line["method"] == "session/new" || line["method"] == "session/resume")
        .map(|(_, line)| {
            (
                line["method"].as_str().unwrap().to_owned(),
                line["params"]["_meta"]["antigravity"]["systemPrompt"]["append"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            )
        })
        .collect()
}

async fn gemini(app: &TestApp) {
    app.state
        .ember_models()
        .set_room_target(
            RoomId::MAIN,
            &ModelChoice {
                provider: Provider::Gemini,
                model: "a-neon".to_owned(),
                account: None,
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn context_changes_never_close_the_acp_session_and_send_one_delta_each() {
    let (cli, agent) = (echoing(), acp());
    let kept: Arc<Mutex<Option<Arc<AcpAssistant>>>> = Arc::default();
    let models: Arc<Mutex<Option<EmberModels>>> = Arc::default();
    let maker = on_gemini(&cli, &agent, Arc::clone(&kept), Arc::clone(&models));
    let app = TestApp::with_agent_and(
        move |db, clock, _| maker(db, clock),
        move |dependencies, _| opensecond_server::app::Dependencies {
            ember_models: models.lock().unwrap().clone(),
            ..dependencies
        },
    )
    .await;
    let session = app.sign_in().await;
    let linked = linked_room(&app).await;
    gemini(&app).await;

    say(&app, &session, "Hello").await;
    let first = prompts(&agent)[0].clone();
    assert!(
        first.starts_with("[Session]\nRooms: you are in Main"),
        "{first}"
    );
    assert!(first.ends_with("[/Session]\n\nHello"), "{first}");
    let started = acp_prefixes(&agent);
    assert_eq!(started.len(), 1);
    let prefix = started[0].1.clone();
    assert!(!prefix.contains("Rooms: you are in"), "{prefix}");

    for (index, change) in Change::ALL.into_iter().enumerate() {
        change.make(&app, &session, linked).await;
        let words = format!("After {change:?}");
        say(&app, &session, &words).await;
        let sent = prompts(&agent)[index + 1].clone();
        assert_eq!(updates(&sent), [change.label()], "{change:?}: {sent}");
        assert!(sent.contains(&format!("\n\n{words}")), "{change:?}: {sent}");
        // Never closed or restarted: one agent, one session, the same prompt.
        assert_eq!(agent.launches().len(), 1, "{change:?}");
        assert_eq!(agent.stopped(), Vec::<usize>::new(), "{change:?}");
        assert_eq!(acp_prefixes(&agent), started, "{change:?}");
    }
    assert_eq!(
        methods(&agent)
            .iter()
            .filter(|m| *m == "initialize")
            .count(),
        1
    );

    // Closed (idle, a restart): resumed with the ledger's bytes, not newly built ones.
    let ledger = db(&app).await.prefix_ledger();
    let mut row = ledger.get("a-1").await.unwrap().unwrap();
    assert_eq!(row.engine, "acp");
    assert_eq!(row.prefix_text, prefix);
    row.prefix_text = "An older build's rules.".to_owned();
    ledger.put(&row).await.unwrap();
    kept.lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .reset_room_session(RoomId::MAIN);
    say(&app, &session, "Resumed").await;
    let last = acp_prefixes(&agent).last().unwrap().clone();
    assert_eq!(
        last,
        (
            "session/resume".to_owned(),
            "An older build's rules.".to_owned()
        )
    );
    assert_eq!(prompts(&agent).last().unwrap(), "Resumed");

    // Made under an older epoch: retired, a new session with a handover.
    row.prefix_epoch = PREFIX_EPOCH - 1;
    ledger.put(&row).await.unwrap();
    kept.lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .reset_room_session(RoomId::MAIN);
    say(&app, &session, "Retired").await;
    let last = acp_prefixes(&agent).last().unwrap().clone();
    assert_eq!(last, ("session/new".to_owned(), prefix));
    let sent = prompts(&agent).last().unwrap().clone();
    assert!(sent.contains(RETIRED_PREFACE), "{sent}");
    assert!(sent.ends_with("\n\nRetired"), "{sent}");
    assert_eq!(ledger.get("a-1").await.unwrap(), None);
    assert!(ledger.get("a-2").await.unwrap().is_some());
}

/// A compact plugin that cold-resets every turn but the first from a checkpoint.
#[derive(Debug)]
struct ResetEveryTurn {
    manifest: PluginManifest,
    turns: Arc<AtomicUsize>,
}

const CAPS: &[Capability] = &[Capability::CompactSessions];
const HOOKS: &[HookKind] = &[HookKind::BeforeTurnCompact];

impl BeforeTurnCompactHook for ResetEveryTurn {
    fn before_turn_compact<'a>(
        &'a self,
        _input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<SessionCompactAction, PluginError>> {
        Box::pin(async move {
            if self.turns.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(SessionCompactAction::Keep)
            } else {
                Ok(SessionCompactAction::FreshSession {
                    checkpoint: "## Checkpoint\n- the plan so far".to_owned(),
                })
            }
        })
    }
}

impl OpenSecondPlugin for ResetEveryTurn {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        hooks.on_before_turn_compact(Arc::new(Self {
            manifest: self.manifest.clone(),
            turns: Arc::clone(&self.turns),
        }) as Arc<dyn BeforeTurnCompactHook>)
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async { PluginHealth::healthy() })
    }
}

#[tokio::test]
async fn a_compact_cold_reset_starts_on_the_same_static_prefix_with_the_card_and_checkpoint() {
    let cli = numbered();
    let maker = agent_kept(&cli, config(&[]), Arc::default());
    let app = TestApp::with_agent_and(
        move |db, clock, _| maker(db, clock),
        |dependencies, _| opensecond_server::app::Dependencies {
            plugins: vec![Arc::new(ResetEveryTurn {
                manifest: PluginManifest {
                    id: Cow::Borrowed("compact-reset"),
                    name: Cow::Borrowed("Reset every turn"),
                    version: Cow::Borrowed("0.1.0"),
                    description: Cow::Borrowed("Cold-resets every turn after the first."),
                    capabilities: Cow::Borrowed(CAPS),
                    hooks: Cow::Borrowed(HOOKS),
                    migrations: Cow::Borrowed(&[]),
                    ui_slots: Cow::Borrowed(&[]),
                    settings_schema: None,
                    default_enabled: true,
                },
                turns: Arc::default(),
            }) as Arc<dyn OpenSecondPlugin>],
            ..dependencies
        },
    )
    .await;
    let session = app.sign_in().await;
    app.state
        .nodes()
        .set_card(RoomId::MAIN, "Decided: ship on Friday.", "assistant")
        .await
        .unwrap();
    say(&app, &session, "Hello").await;
    say(&app, &session, "Next").await;

    let launches = cli.launches();
    assert_eq!(launches.len(), 2, "a fresh session for the cold reset");
    assert_eq!(launches[1].flag("--resume"), None);
    // The same static bytes: an instant prefix cache hit.
    let prompts = initialized(&cli);
    assert_eq!(prompts[0], prompts[1]);
    // Seeded with the Scope Card in the boot envelope, then the checkpoint, then the words.
    let sent = cli.raw_said()[1].clone();
    let card = sent.find("Decided: ship on Friday.").unwrap();
    let checkpoint = sent.find("## Checkpoint").unwrap();
    let close = sent.find("[/Session]").unwrap();
    assert!(sent.starts_with("[Session]\n"), "{sent}");
    assert!(card < close && close < checkpoint, "{sent}");
    assert!(sent.ends_with("Next"), "{sent}");
    let ledger = db(&app).await.prefix_ledger();
    assert_eq!(
        ledger.get("s-1").await.unwrap(),
        None,
        "the old row is gone"
    );
    assert!(ledger.get("s-2").await.unwrap().is_some());
}
