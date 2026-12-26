//! A configured agent's room session, with a scripted CLI: its persona and the fixed core as
//! its prompt (none of the owner's rules), its own MCP servers joined to the server's and
//! allowed, its accounts' secret paths in the environment, only its allowed tools in the
//! CLI's `dontAsk` mode; a disabled agent's room takes no turns. The default agent's session
//! is as it was.
#![expect(clippy::unwrap_used, reason = "a test helper, and tests")]

use std::sync::Arc;

#[cfg(unix)]
use opensecond_api::mcp::SERVER_NAME;
use opensecond_core::agents::AgentId;
use opensecond_core::compute::{
    AgentBrain, ComputeTarget, CostClass, DriverKind, SpaceComputeGrant,
};
use opensecond_core::scope::{AgentMode, Visibility};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{NewChannel, NewSpace, NewTask, NewThreadRoom};
use opensecond_server::services::acp::engine::EngineSwitch;
#[cfg(unix)]
use opensecond_server::services::claude::FIXED_CORE;
use opensecond_server::services::claude::{AgentRooms, ClaudeAssistant};
use opensecond_server::services::ember_model::{Catalog, EmberModels, Provider};
#[cfg(unix)]
use serde_json::Value;
use serde_json::json;

use crate::common::{Call, TestApp};
#[cfg(unix)]
use crate::fake_cli::is_request;
use crate::fake_cli::{FakeCli, config, init, is_user, result};

fn answering() -> Arc<FakeCli> {
    FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let session = launch.flag("--resume").unwrap_or("s-1").to_owned();
        vec![init(&session), result("NO_REPLY")]
    })
}

async fn app_with(cli: &Arc<FakeCli>) -> TestApp {
    let cli = Arc::clone(cli);
    TestApp::with_agent(move |db, clock| {
        let data = db.path().parent().unwrap().to_path_buf();
        Arc::new(
            ClaudeAssistant::new(
                config(&[("acct-a", "/accounts/a")]),
                cli,
                db.settings(),
                db.rooms(),
                clock,
            )
            .with_agents(AgentRooms::new(db.agents(), data.join("secrets"), data)),
        ) as _
    })
    .await
}

// Unix only: a configured agent's MCP configuration file is taken only when the server's user
// owns it and no one else may write it, which the server checks on Unix; elsewhere such a file
// is refused, and the agent runs without it.
#[cfg(unix)]
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "a test that walks one agent's session from start to end"
)]
async fn an_agents_room_runs_as_that_agent() {
    let cli = answering();
    let app = app_with(&cli).await;
    let session = app.sign_in().await;
    let made = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "client-a", "name": "Example helper", "principal": "Example Ltd",
            "persona": "You help the example team ship.",
        })))
        .await;
    assert_eq!(made.status, 200, "{}", made.text);
    let room = RoomId::new(made.json()["agent"]["room"].as_i64().unwrap());
    let config_file = app.dir().join("example-admin.json");
    // A configuration file anyone may write: whoever writes it would choose what runs.
    let open_file = app.dir().join("open.json");
    std::fs::write(&open_file, json!({ "command": "anything" }).to_string()).unwrap();
    std::fs::set_permissions(
        &open_file,
        std::os::unix::fs::PermissionsExt::from_mode(0o666),
    )
    .unwrap();
    std::fs::write(
        &config_file,
        json!({ "command": "example-admin", "args": ["--stdio"] }).to_string(),
    )
    .unwrap();
    // Only its owner may write it, whatever the umask the tests run under.
    std::fs::set_permissions(
        &config_file,
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )
    .unwrap();
    let tools = app
        .call(
            Call::put("/api/agents/client-a/tools")
                .token(&session)
                .json(&json!({ "tools": [
                    { "kind": "mcp", "name": "example-admin", "config": config_file.display().to_string() },
                    { "kind": "mcp", "name": "missing", "config": "/nowhere/missing.json" },
                    { "kind": "mcp", "name": "open", "config": open_file.display().to_string() },
                ]})),
        )
        .await;
    assert_eq!(tools.status, 200, "{}", tools.text);
    let accounts = app
        .call(
            Call::put("/api/agents/client-a/accounts")
                .token(&session)
                .json(
                    &json!({ "accounts": [{ "label": "admin", "secret": "example-admin-key" }] }),
                ),
        )
        .await;
    assert_eq!(accounts.status, 200, "{}", accounts.text);

    app.state
        .talk()
        .post(
            room,
            "[Slack] Example person · channel C0EXAMPLE · ts 1\nhello".to_owned(),
        )
        .await
        .unwrap();
    app.settle().await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 1);
    let launch = &launches[0];
    assert_eq!(launch.flag("--permission-mode"), Some("dontAsk"));
    assert_eq!(
        launch.flag("--allowedTools"),
        Some(format!("mcp__{SERVER_NAME}__*,mcp__example-admin__*").as_str())
    );
    // Apart from the owner's setup: no settings, memory or hooks, no built-in tools, only the
    // MCP servers named here, none of the installation's extra arguments, a folder of its own.
    assert_eq!(launch.flag("--setting-sources"), Some(""));
    assert_eq!(launch.flag("--tools"), Some(""));
    assert!(
        launch.args.contains(&"--strict-mcp-config".to_owned()),
        "{:?}",
        launch.args
    );
    assert!(
        !launch.args.iter().any(|arg| arg.starts_with("--add-dir")),
        "the installation's arguments are the owner's sessions' only: {:?}",
        launch.args
    );
    let folder = app.dir().join("agents").join("client-a");
    assert_eq!(launch.cwd.as_deref(), Some(folder.as_path()));
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&folder).unwrap().permissions())
            & 0o777,
        0o700
    );
    assert_eq!(
        launch.var("CLAUDE_CONFIG_DIR"),
        Some("/accounts/a"),
        "its sign-in"
    );
    let mcp: Value = serde_json::from_str(launch.flag("--mcp-config").unwrap()).unwrap();
    assert_eq!(
        mcp["mcpServers"]["example-admin"]["command"],
        "example-admin"
    );
    assert_eq!(mcp["mcpServers"][SERVER_NAME]["type"], "http");
    assert!(
        mcp["mcpServers"].get("missing").is_none(),
        "an unreadable server is left out"
    );
    assert!(
        mcp["mcpServers"].get("open").is_none(),
        "a file others may write is left out"
    );
    let secret_path = app.dir().join("secrets").join("example-admin-key");
    assert_eq!(
        launch.var("OPENSECOND_AGENT_ACCOUNT_ADMIN"),
        Some(secret_path.display().to_string().as_str())
    );
    let lines = cli.lines();
    assert!(is_request(&lines[0].1, "initialize"));
    let prompt = lines[0].1["request"]["appendSystemPrompt"]
        .as_str()
        .unwrap();
    assert!(
        prompt.starts_with(
            "You are Example helper, an agent working for Example Ltd.\n\nYou help the example team ship."
        ),
        "{prompt}"
    );
    assert!(prompt.ends_with(FIXED_CORE), "{prompt}");
    assert!(
        !prompt.contains("Answer in one line."),
        "not the owner's configured prompt"
    );
    assert!(
        !prompt.contains("personal assistant"),
        "not the owner's assistant's rules"
    );

    // Disabled: its room takes no turns.
    let off = app
        .call(
            Call::patch("/api/agents/client-a")
                .token(&session)
                .json(&json!({ "enabled": false })),
        )
        .await;
    assert_eq!(off.status, 200);
    let before = cli.said().len();
    app.state
        .talk()
        .post(room, "a check-in".to_owned())
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(
        cli.said().len(),
        before,
        "a disabled agent's room took a turn"
    );

    // The default agent's room is as it was.
    app.state
        .talk()
        .talk(RoomId::MAIN, "Hello".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let main = cli.launches().pop().unwrap();
    assert_eq!(
        main.flag("--allowedTools"),
        Some(format!("mcp__{SERVER_NAME}__*").as_str())
    );
    assert!(main.var("OPENSECOND_AGENT_ACCOUNT_ADMIN").is_none());
}

#[tokio::test]
async fn a_rooms_session_starts_afresh_when_its_agent_comes_or_changes() {
    let cli = answering();
    let app = app_with(&cli).await;
    let session = app.sign_in().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let room = db
        .rooms()
        .create("Example", app.clock_now())
        .await
        .unwrap()
        .id;
    // The owner's conversation in the room.
    app.state
        .talk()
        .talk(room, "Hello".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(cli.launches().len(), 1);
    // An agent takes the room over: its first turn is a new conversation, as the agent.
    let made = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "client-a", "name": "Example helper", "principal": "Example Ltd",
            "room": room.get(),
        })))
        .await;
    assert_eq!(made.status, 200, "{}", made.text);
    app.state
        .talk()
        .post(room, "a check-in".to_owned())
        .await
        .unwrap();
    app.settle().await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 2, "the owner's open session is not reused");
    assert_eq!(
        launches[1].flag("--resume"),
        None,
        "nor its conversation resumed"
    );
    assert_eq!(launches[1].flag("--tools"), Some(""));
    // Its next turn goes on in its own session; a change to the agent starts it afresh.
    app.state
        .talk()
        .post(room, "another".to_owned())
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(cli.launches().len(), 2);
    let changed = app
        .call(
            Call::patch("/api/agents/client-a")
                .token(&session)
                .json(&json!({ "persona": "Be brief." })),
        )
        .await;
    assert_eq!(changed.status, 200, "{}", changed.text);
    app.state
        .talk()
        .post(room, "and again".to_owned())
        .await
        .unwrap();
    app.settle().await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 3, "a changed agent's session isn't reused");
    assert_eq!(launches[2].flag("--resume"), None);
}

async fn app_with_switch(
    cli: &Arc<FakeCli>,
    global_model: &str,
    catalog_models: &[String],
) -> TestApp {
    let cli = Arc::clone(cli);
    let global_model = global_model.to_owned();
    let catalog_models = catalog_models.to_vec();
    let made: Arc<std::sync::Mutex<Option<EmberModels>>> = Arc::default();
    let kept = Arc::clone(&made);
    TestApp::with_agent_and(
        move |db, clock, _| {
            let data = db.path().parent().unwrap().to_path_buf();
            let mut settings = config(&[("acct-a", "/accounts/a")]);
            settings.model = Some(global_model);
            let claude = Arc::new(
                ClaudeAssistant::new(
                    settings,
                    cli,
                    db.settings(),
                    db.rooms(),
                    Arc::clone(&clock) as _,
                )
                .with_agents(AgentRooms::new(
                    db.agents(),
                    data.join("secrets"),
                    data,
                )),
            );
            let catalog = Catalog::default().with(
                Provider::Claude,
                &catalog_models,
                vec!["acct-a".to_owned()],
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
            Arc::new(EngineSwitch::new(claude, None, models)) as _
        },
        move |dependencies, _| opensecond_server::app::Dependencies {
            ember_models: kept.lock().unwrap().clone(),
            ..dependencies
        },
    )
    .await
}

fn claude_brain(
    agent_id: &str,
    model: &str,
    reasoning: Option<&str>,
    low_effort_events: bool,
) -> AgentBrain {
    let mut options = std::collections::BTreeMap::new();
    if let Some(level) = reasoning {
        options.insert(
            opensecond_core::providers::models::REASONING.to_owned(),
            level.to_owned(),
        );
    }
    AgentBrain {
        agent_id: agent_id.to_owned(),
        primary: Some(ComputeTarget {
            device: "server".to_owned(),
            instance_id: "acct-a".to_owned(),
            driver: DriverKind::Claude,
            continuation_family: "claude".to_owned(),
            model: model.to_owned(),
            options: options.clone(),
            cost_class: CostClass::IncludedQuota,
            supports_native_swarm: true,
            supports_guarded_gate: true,
        }),
        policy_id: None,
        options,
        work: None,
        work_options: std::collections::BTreeMap::new(),
        low_effort_events,
        strict_provider: false,
        preferred_accounts: Vec::new(),
        mode: None,
        updated_at: None,
    }
}

async fn wait_for_launch(
    cli: &Arc<FakeCli>,
    predicate: impl Fn(&opensecond_server::services::claude::Launch) -> bool,
    what: &str,
) -> opensecond_server::services::claude::Launch {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(found) = cli.launches().into_iter().find(|launch| predicate(launch)) {
            return found;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for launch: {what}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

async fn wait_for_said_count(cli: &Arc<FakeCli>, expected: usize) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if cli.said().len() >= expected {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {expected} user messages, got {}",
            cli.said().len()
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

async fn create_specialist(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    id: &str,
    name: &str,
    home_space: Option<SpaceId>,
) -> (AgentId, RoomId) {
    let mut body = json!({
        "id": id,
        "name": name,
        "principal": "owner",
        "principalKind": "internal_specialist",
        "createDmRoom": true,
    });
    if let Some(space) = home_space {
        body["homeSpace"] = json!(space.get());
    }
    let res = app
        .call(Call::post("/api/agents").token(session).json(&body))
        .await;
    assert_eq!(res.status, 200, "create_specialist({id}): {}", res.text);
    let dm = RoomId::new(res.json()["agent"]["room"].as_i64().unwrap());
    (AgentId::parse(id).unwrap(), dm)
}

#[tokio::test]
async fn explicit_agent_brain_model_beats_global_env_in_channels_and_dm() {
    let cli = answering();
    let app = app_with_switch(
        &cli,
        "claude-opus-5-5[1m]",
        &["claude-opus-5-5[1m]=Claude Opus 5.5".to_owned()],
    )
    .await;
    let session = app.sign_in().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();

    let (configured_id, configured_dm) =
        create_specialist(&app, &session, "specialist-a", "Specialist A", None).await;
    let (fallback_id, _) =
        create_specialist(&app, &session, "specialist-b", "Specialist B", None).await;

    // Intentionally use a model id absent from the startup catalog to prove `agent_brains`
    // is never silently overwritten with the global OPENSECOND_AGENT_MODEL fallback.
    db.compute()
        .set_brain(
            &claude_brain("specialist-a", "claude-opus-5-6", Some("high"), false),
            app.clock_now(),
        )
        .await
        .unwrap();

    let channel = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "team".to_owned(),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                agents: vec![
                    (AgentId::MAIN, AgentMode::Active),
                    (configured_id, AgentMode::Mention),
                    (fallback_id, AgentMode::Mention),
                ],
                by: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap()
        .id;

    // Main answers first in the channel, recording a room-level DirectDm choice of the global model.
    app.state
        .talk()
        .talk(channel, "Hello team".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(
        cli.launches()[0].flag("--model"),
        Some("claude-opus-5-5[1m]")
    );

    // Mentioning specialist-a must launch with its explicit brain model and effort, not Main's choice.
    app.state
        .talk()
        .talk(channel, "@specialist-a please review".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let configured_folder = app.dir().join("agents").join("specialist-a");
    let configured_launch = wait_for_launch(
        &cli,
        |launch| launch.cwd.as_deref() == Some(configured_folder.as_path()),
        "specialist-a in channel",
    )
    .await;
    assert_eq!(configured_launch.flag("--model"), Some("claude-opus-5-6"));
    assert_eq!(configured_launch.flag("--effort"), Some("high"));

    // Mentioning specialist-b (no brain row) must fall back cleanly to OPENSECOND_AGENT_MODEL.
    app.state
        .talk()
        .talk(channel, "@specialist-b please check".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let fallback_folder = app.dir().join("agents").join("specialist-b");
    let fallback_launch = wait_for_launch(
        &cli,
        |launch| launch.cwd.as_deref() == Some(fallback_folder.as_path()),
        "specialist-b in channel",
    )
    .await;
    assert_eq!(fallback_launch.flag("--model"), Some("claude-opus-5-5[1m]"));
    assert_eq!(fallback_launch.flag("--effort"), None);

    // Direct chat with specialist-a also strictly uses its configured brain model and effort.
    let launches_before_dm = cli.launches().len();
    app.state
        .talk()
        .talk(configured_dm, "Direct ping".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let dm_launch = &cli.launches()[launches_before_dm];
    assert_eq!(dm_launch.flag("--model"), Some("claude-opus-5-6"));
    assert_eq!(dm_launch.flag("--effort"), Some("high"));
}

#[tokio::test]
async fn channel_lane_switches_model_and_resumes_session() {
    let cli = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let session = launch.flag("--resume").unwrap_or("s-lane-1").to_owned();
        vec![init(&session), result("NO_REPLY")]
    });
    let app = app_with_switch(
        &cli,
        "claude-opus-5-5[1m]",
        &["claude-opus-5-5[1m]=Claude Opus 5.5".to_owned()],
    )
    .await;
    let session = app.sign_in().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();

    let (spec_a, _) = create_specialist(&app, &session, "specialist-a", "Specialist A", None).await;
    db.compute()
        .set_brain(
            &claude_brain("specialist-a", "claude-opus-5-5[1m]", None, false),
            app.clock_now(),
        )
        .await
        .unwrap();

    let channel = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "switching".to_owned(),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                agents: vec![(spec_a, AgentMode::Mention)],
                by: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap()
        .id;

    app.state
        .talk()
        .talk(channel, "@specialist-a first".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    wait_for_said_count(&cli, 1).await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].flag("--model"), Some("claude-opus-5-5[1m]"));
    assert_eq!(launches[0].flag("--resume"), None);
    assert_eq!(launches[0].flag("--effort"), None);

    // Same model reuses the open lane session.
    app.state
        .talk()
        .talk(channel, "@specialist-a second".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    wait_for_said_count(&cli, 2).await;
    assert_eq!(cli.launches().len(), 1);

    // Switching the agent brain model restarts the lane with the new model and effort, resuming the session id.
    db.compute()
        .set_brain(
            &claude_brain("specialist-a", "claude-opus-5-6", Some("medium"), false),
            app.clock_now(),
        )
        .await
        .unwrap();
    app.state
        .talk()
        .talk(channel, "@specialist-a third".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    wait_for_said_count(&cli, 3).await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[1].flag("--model"), Some("claude-opus-5-6"));
    assert_eq!(launches[1].flag("--effort"), Some("medium"));
    assert_eq!(launches[1].flag("--resume"), Some("s-lane-1"));
}

#[tokio::test]
async fn non_personal_space_fallback_and_low_effort_events() {
    let cli = answering();
    let app = app_with_switch(
        &cli,
        "claude-opus-5-5[1m]",
        &["claude-opus-5-5[1m]=Claude Opus 5.5".to_owned()],
    )
    .await;
    let session = app.sign_in().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let other_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Restricted".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap()
        .id;
    db.compute()
        .set_space_config(
            other_space,
            None,
            &std::collections::BTreeMap::new(),
            &[],
            true,
            now,
        )
        .await
        .unwrap();

    let (_, dm_c) = create_specialist(
        &app,
        &session,
        "specialist-c",
        "Specialist C",
        Some(other_space),
    )
    .await;
    db.compute()
        .set_brain(
            &claude_brain("specialist-c", "claude-opus-5-6", Some("high"), true),
            now,
        )
        .await
        .unwrap();

    // With explicit_grants = true and zero grants, non-Personal Spaces fail closed.
    app.state
        .talk()
        .talk(dm_c, "Blocked without grant".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(cli.launches().len(), 0);

    // Grant the server account to the Space (still without a default chat policy) and verify
    // the agent_brains model + low_effort_events fallback works cleanly.
    db.compute()
        .set_space_config(
            other_space,
            None,
            &std::collections::BTreeMap::new(),
            &[SpaceComputeGrant {
                space_id: other_space.get(),
                device: "server".to_owned(),
                instance_id: "acct-a".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();

    // User turn uses agent_brains when Space compute has a grant but no default chat policy.
    app.state
        .talk()
        .talk(dm_c, "User turn".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(cli.launches().len(), 1);
    assert_eq!(cli.launches()[0].flag("--model"), Some("claude-opus-5-6"));
    assert_eq!(cli.launches()[0].flag("--effort"), Some("high"));

    // Event turn lowers effort to `low` while keeping the agent's explicit brain model.
    app.state
        .talk()
        .post(dm_c, "Scheduled check-in".to_owned())
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(cli.launches().len(), 2);
    assert_eq!(cli.launches()[1].flag("--model"), Some("claude-opus-5-6"));
    assert_eq!(cli.launches()[1].flag("--effort"), Some("low"));
}

#[tokio::test]
async fn task_thread_preserves_explicit_brain_model_outside_catalog() {
    let cli = answering();
    let app = app_with_switch(
        &cli,
        "claude-opus-5-5[1m]",
        &["claude-opus-5-5[1m]=Claude Opus 5.5".to_owned()],
    )
    .await;
    let session = app.sign_in().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (spec_d, _) = create_specialist(&app, &session, "specialist-d", "Specialist D", None).await;
    db.compute()
        .set_brain(
            &claude_brain("specialist-d", "claude-opus-5-6", Some("high"), false),
            now,
        )
        .await
        .unwrap();
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Verify brain model".to_owned(),
                ..NewTask::default()
            },
            opensecond_core::task::Who::Assistant,
            now,
        )
        .await
        .unwrap();
    let task_room = db
        .rooms()
        .create_thread(
            NewThreadRoom {
                parent: RoomId::MAIN,
                task: task.id,
                anchor: None,
                name: "Verify brain model".to_owned(),
                project: None,
            },
            now,
        )
        .await
        .unwrap()
        .id;
    let turn_model = app
        .state
        .ember_models()
        .of_turn(task_room, Some(&spec_d), false)
        .await
        .unwrap()
        .expect("task thread turn model");
    assert_eq!(turn_model.choice.model, "claude-opus-5-6");
}
