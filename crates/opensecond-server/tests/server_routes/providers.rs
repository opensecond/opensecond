//! `/api/providers`: the server's own accounts and every runner's instances, a runner that
//! doesn't answer, a new instance, a change and a removal forwarded to the runner that holds the
//! instance, their refusals, and the engines `GET /api/runners` lists; and a room's model picker
//! (`/api/rooms/{id}/picker`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::BoxFuture;
use opensecond_api::agent_provider::{ClaudeCliState, ClaudeCliStatus};
use opensecond_api::approvals::{Approval, ApprovalReply};
use opensecond_api::ids::ApprovalId;
use opensecond_api::paths;
use opensecond_api::providers::picker::PickerPage;
use opensecond_api::providers::registry::{
    AcpRegistryPage, RegistryInstallReply, RegistryInstallStatus,
};
use opensecond_api::providers::{
    AccessMode, ProviderAuth, ProviderDriver, ProviderInstance, ProviderSource, ProvidersPage,
};
use opensecond_api::runner::pairing::RunnersPage;
use opensecond_core::session::Session;
use opensecond_db::{Database, MODE_POLICY};
use opensecond_server::app::{Dependencies, WorkerSetup};
use opensecond_server::config::AuthMode;
use opensecond_server::services::agent_provider::{ClaudeCliProbe, ClaudeProbeRequest};
use opensecond_server::services::claude::AgentAccount;
use opensecond_server::services::ember_model::{Catalog, EmberModels, Provider};
use opensecond_server::services::workers::WorkerRuntime;
use serde_json::{Value, json};

use crate::common::{Call, Scripted, TestApp};
use crate::fake_cli::FakeCli;
use crate::worker_common::worker_config;

/// A Claude probe that finds Claude Code signed in, and notes the folders it was asked about.
#[derive(Debug, Default)]
struct SignedInProbe {
    asked: Mutex<Vec<Option<PathBuf>>>,
}

impl ClaudeCliProbe for SignedInProbe {
    fn probe<'a>(
        &'a self,
        request: &'a ClaudeProbeRequest,
    ) -> BoxFuture<'a, Option<ClaudeCliStatus>> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.config_dir.clone());
        Box::pin(async {
            Some(ClaudeCliStatus {
                state: ClaudeCliState::Ready,
                binary_path: Some("/usr/local/bin/claude".to_owned()),
                version: Some("2.1.341".to_owned()),
                logged_in: true,
                auth_method: Some("claude.ai".to_owned()),
                subscription: Some("Claude Max".to_owned()),
                email: Some("owner@example.com".to_owned()),
                org_name: None,
                config_dir: None,
                detail: None,
            })
        })
    }
}

/// An app whose agent runs on the accounts `personal` and `team` (in its own folder), whose
/// Claude probe is `probe`, and whose configuration names the runners `laptop` and `build`
/// (in that order: the list goes by name).
async fn app(probe: Arc<SignedInProbe>) -> TestApp {
    let mut config = worker_config();
    config.accounts = vec![
        AgentAccount {
            id: "personal".to_owned(),
            config_dir: None,
        },
        AgentAccount {
            id: "team".to_owned(),
            config_dir: Some(PathBuf::from("/srv/claude-team")),
        },
    ];
    let cli = FakeCli::new(|_, _| Vec::new());
    let app = TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        worker_setup: WorkerSetup {
            runtime: Some(WorkerRuntime {
                spawner: cli,
                config,
            }),
            ..WorkerSetup::default()
        },
        claude_probe: probe,
        ..deps
    })
    .await;
    app.runners.on(&[
        ("laptop", "Laptop", "token-of-laptop"),
        ("build", "Build box", "token-of-build"),
    ]);
    app
}

/// An instance as a runner lists it.
fn instance(id: &str, label: &str, enabled: bool) -> Value {
    json!({
        "id": id, "driver": "claude", "device": "build", "label": label,
        "initials": "TM", "enabled": enabled, "order": 1,
        "health": { "installed": true, "version": "2.1.341", "auth": "authenticated" },
        "source": "runner"
    })
}

/// The build runner's instances: a Claude login and the ACP agent.
fn build_providers() -> Value {
    json!({ "instances": [
        instance("dev4", "Team Max 4", true),
        {
            "id": "acp", "driver": "acp", "device": "a name of its own", "label": "Gemini",
            "initials": "GE", "enabled": true,
            "health": { "installed": true, "auth": "unknown" }, "source": "runner"
        }
    ] })
}

#[tokio::test]
pub(crate) async fn the_list_has_the_server_s_accounts_then_each_runner_s_by_name() {
    let probe = Arc::new(SignedInProbe::default());
    let app = app(Arc::clone(&probe)).await;
    app.runners.answer("build", "/providers", build_providers());
    app.runners
        .refuse("laptop", "/providers", "the runner said 404");
    let session = app.sign_in().await;
    let answer = app.call(Call::get(paths::PROVIDERS).token(&session)).await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let page: ProvidersPage = answer.read_as();

    let drivers: Vec<&str> = page.descriptors.iter().map(|d| d.driver.as_str()).collect();
    assert_eq!(drivers, ["claude", "codex", "opencode", "acp", "http"]);
    let rows: Vec<(&str, &str, &ProviderSource)> = page
        .instances
        .iter()
        .map(|i| (i.device.as_str(), i.id.as_str(), &i.source))
        .collect();
    assert_eq!(
        rows,
        [
            ("server", "personal", &ProviderSource::Server),
            ("server", "team", &ProviderSource::Server),
            ("build", "dev4", &ProviderSource::Runner),
            ("build", "acp", &ProviderSource::Runner),
        ],
        "the server's first, then each runner's in its own order, named by the server's name for it"
    );
    assert_eq!(page.unreachable, ["laptop"]);
    assert_eq!(
        page.devices,
        ["build", "laptop"],
        "every runner a provider can be added on, by name, answering or not"
    );

    let personal = &page.instances[0];
    assert_eq!(personal.driver, ProviderDriver::Claude);
    assert_eq!((personal.order, personal.enabled), (Some(0), true));
    assert_eq!(personal.health.auth, ProviderAuth::Authenticated);
    assert_eq!(personal.health.auth_detail.as_deref(), Some("Claude Max"));
    assert!(personal.health.checked_at.is_some());
    assert!(
        !answer.text.contains("owner@example.com") && !answer.text.contains("claude-team"),
        "no login's email or folder is listed: {}",
        answer.text
    );
    let mut asked = probe
        .asked
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    asked.sort();
    assert_eq!(asked, [None, Some(PathBuf::from("/srv/claude-team"))]);

    // What the probe found stands for a while: the next list doesn't look again.
    app.call(Call::get(paths::PROVIDERS).token(&session)).await;
    assert_eq!(
        probe
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len(),
        2
    );
}

#[tokio::test]
pub(crate) async fn the_list_and_a_change_need_a_signed_in_device() {
    let app = app(Arc::default()).await;
    let listed = app.call(Call::get(paths::PROVIDERS)).await;
    assert_eq!(listed.status, 401, "{}", listed.text);
    let changed = app
        .call(Call::patch(&paths::provider("build", "dev4")).json(&json!({ "enabled": false })))
        .await;
    assert_eq!(changed.status, 401, "{}", changed.text);
    assert!(
        app.runners.requests_to("/providers").is_empty(),
        "no runner was asked"
    );
}

#[tokio::test]
pub(crate) async fn a_change_goes_to_the_runner_that_holds_the_instance() {
    let app = app(Arc::default()).await;
    app.runners.answer("build", "/providers", build_providers());
    app.runners.answer(
        "build",
        "/providers/dev4",
        instance("dev4", "Team Max 4", false),
    );
    let session = app.sign_in().await;
    let answer = app
        .call(
            Call::patch(&paths::provider("build", "dev4"))
                .token(&session)
                .json(&json!({ "enabled": false, "accent": "#C2410C" })),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let changed: ProviderInstance = answer.read_as();
    assert_eq!((changed.id.as_str(), changed.enabled), ("dev4", false));
    assert_eq!(changed.device, "build");

    let put = app.runners.requests_to("/providers/dev4");
    assert_eq!(put.len(), 1);
    assert_eq!((put[0].machine.as_str(), put[0].verb), ("build", "PUT"));
    assert_eq!(
        put[0].body,
        Some(json!({ "enabled": false, "accent": "#C2410C" }))
    );
    assert_eq!(
        app.runners.requests_to("/accounts").len(),
        1,
        "the runner's accounts are read again at once"
    );
}

#[tokio::test]
pub(crate) async fn a_change_that_breaks_a_rule_is_refused() {
    let app = app(Arc::default()).await;
    app.runners.answer("build", "/providers", build_providers());
    let session = app.sign_in().await;
    for body in [
        json!({ "label": "" }),
        json!({ "label": "x".repeat(61) }),
        json!({ "label": "   " }),
        json!({ "accent": "orange" }),
        json!({ "enabled": "yes" }),
    ] {
        let answer = app
            .call(
                Call::patch(&paths::provider("build", "dev4"))
                    .token(&session)
                    .json(&body),
            )
            .await;
        assert_eq!(answer.status, 400, "{body}: {}", answer.text);
    }
    assert!(
        app.runners.requests_to("/providers/").is_empty(),
        "none reached the runner"
    );

    // The runner's own refusal of an instance it has is the change's.
    app.runners
        .refuse("build", "/providers/dev4", "the ACP agent has one instance");
    let refused = app
        .call(
            Call::patch(&paths::provider("build", "dev4"))
                .token(&session)
                .json(&json!({ "enabled": true })),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text);
    assert!(refused.text.contains("the ACP agent has one instance"));
}

#[tokio::test]
pub(crate) async fn an_unknown_device_or_instance_is_not_found() {
    let app = app(Arc::default()).await;
    app.runners.answer("build", "/providers", build_providers());
    app.runners
        .refuse("build", "/providers/gone", "no such provider");
    let session = app.sign_in().await;
    let enable = json!({ "enabled": true });
    for (device, id) in [("nowhere", "dev4"), ("build", "gone")] {
        let answer = app
            .call(
                Call::patch(&paths::provider(device, id))
                    .token(&session)
                    .json(&enable),
            )
            .await;
        assert_eq!(answer.status, 404, "{device}/{id}: {}", answer.text);
    }
}

#[tokio::test]
pub(crate) async fn the_server_s_own_instances_are_not_changed_here() {
    let app = app(Arc::default()).await;
    let session = app.sign_in().await;
    let answer = app
        .call(
            Call::patch(&paths::provider("server", "personal"))
                .token(&session)
                .json(&json!({ "enabled": false })),
        )
        .await;
    assert_eq!(answer.status, 409, "{}", answer.text);
    assert!(answer.text.contains("configuration"), "{}", answer.text);
    assert!(app.runners.requests().is_empty(), "no runner was asked");
}

#[tokio::test]
pub(crate) async fn a_runner_that_cant_change_its_providers_is_the_gateway_s_fault() {
    let app = app(Arc::default()).await;
    // An older runner: neither route.
    app.runners
        .refuse("build", "/providers", "the runner said 404");
    let session = app.sign_in().await;
    let answer = app
        .call(
            Call::patch(&paths::provider("build", "dev4"))
                .token(&session)
                .json(&json!({ "enabled": false })),
        )
        .await;
    assert_eq!(answer.status, 502, "{}", answer.text);

    // A runner whose answer isn't an instance.
    app.runners
        .answer("build", "/providers/dev4", json!({ "ok": true }));
    let odd = app
        .call(
            Call::patch(&paths::provider("build", "dev4"))
                .token(&session)
                .json(&json!({ "enabled": false })),
        )
        .await;
    assert_eq!(odd.status, 502, "{}", odd.text);
}

#[tokio::test]
pub(crate) async fn the_runners_list_the_engines_each_last_said_it_has() {
    let app = app(Arc::default()).await;
    // Today's runner.
    app.runners.answer(
        "build",
        "/accounts",
        json!({ "accounts": [], "engines": [
            { "kind": "claude", "available": true, "installed": true, "version": "2.1.341" },
            { "kind": "acp", "available": true, "command": "agy", "version": "1.2.0",
              "models": ["gemini-pro-orchestrator-neon"] },
            { "kind": "custom_engine", "available": false }
        ] }),
    );
    // An older one: Claude's row says only whether it is installed, and the ACP agent's
    // configured models are apart.
    app.runners.answer(
        "laptop",
        "/accounts",
        json!({ "accounts": [], "engines": [
            { "kind": "claude", "available": true, "installed": false },
            { "kind": "acp", "available": false, "command": null,
              "models": ["gemini-4-neon"], "extra": ["qwen-coder", "gemini-4-neon"] },
            { "available": true }
        ] }),
    );
    let session = app.sign_in().await;
    let before: RunnersPage = app
        .call(Call::get(paths::RUNNERS).token(&session))
        .await
        .read_as();
    assert!(
        before.runners.iter().all(|row| row.engines.is_empty()),
        "none before a runner has said"
    );

    app.state.runners().tick().await;
    let page: RunnersPage = app
        .call(Call::get(paths::RUNNERS).token(&session))
        .await
        .read_as();
    let build = page.runner("build").unwrap();
    let kinds: Vec<&str> = build.engines.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["claude", "acp", "custom_engine"]);
    assert_eq!(build.engines[0].version.as_deref(), Some("2.1.341"));
    assert_eq!(build.engines[1].command.as_deref(), Some("agy"));
    assert!(!build.engines[2].kind.is_known() && !build.engines[2].available);

    let laptop = page.runner("laptop").unwrap();
    assert_eq!(laptop.engines.len(), 2, "a row with no kind is left out");
    assert_eq!(laptop.engines[0].installed, Some(false));
    assert!(!laptop.engines[1].available && laptop.engines[1].command.is_none());
    assert_eq!(laptop.engines[1].models, ["gemini-4-neon", "qwen-coder"]);
    assert_eq!(
        app.state.runners().engines("laptop").acp_models,
        ["gemini-4-neon", "qwen-coder"],
        "the runner's own ACP models still count as its"
    );
}

/// A runner's answer for a new or changed instance: what the runner says of it, its secrets as
/// set or not.
fn configured(id: &str, label: &str) -> Value {
    json!({
        "id": id, "driver": "acp", "device": "build", "label": label, "initials": "DS",
        "enabled": true, "health": { "installed": true, "auth": "unknown" }, "source": "runner",
        "config": { "command": "dsh", "args": ["acp"] },
        "env": [{ "name": "DSH_KEY", "sensitive": true, "secret": { "set": true, "hint": "dsh-••••" } }]
    })
}

/// A new instance with a secret variable, as the wizard sends it.
fn new_local_command() -> Value {
    json!({
        "device": "build", "driver": "acp", "label": "Dev shell",
        "config": { "command": "dsh", "args": ["acp"] },
        "env": [{ "name": "DSH_KEY", "value": "dsh-0123456789abcdef", "sensitive": true }]
    })
}

#[tokio::test]
pub(crate) async fn a_new_provider_goes_to_its_runner_with_an_id_made_from_its_label() {
    let app = app(Arc::default()).await;
    app.runners.answer(
        "build",
        "/providers",
        json!({ "instances": [instance("dev-shell", "Dev shell", true)] }),
    );
    app.runners.answer_to(
        "build",
        "POST",
        "/providers",
        configured("dev-shell_2", "Dev shell"),
    );
    let session = app.sign_in().await;
    let answer = app
        .call(
            Call::post(paths::PROVIDERS)
                .token(&session)
                .json(&new_local_command()),
        )
        .await;
    assert_eq!(answer.status, 201, "{}", answer.text);
    let made: ProviderInstance = answer.read_as();
    assert_eq!(
        (made.id.as_str(), made.device.as_str()),
        ("dev-shell_2", "build")
    );
    assert!(
        !answer.text.contains("0123456789abcdef"),
        "the secret is never answered with: {}",
        answer.text
    );
    let posted: Vec<_> = app
        .runners
        .requests_to("/providers")
        .into_iter()
        .filter(|request| request.verb == "POST")
        .collect();
    assert_eq!(posted.len(), 1);
    let body = posted[0].body.clone().unwrap();
    assert_eq!(
        body["id"], "dev-shell_2",
        "taken on that device: the next one"
    );
    assert_eq!(body["driver"], "acp");
    assert_eq!(body["label"], "Dev shell");
    assert_eq!(
        body["env"][0]["value"], "dsh-0123456789abcdef",
        "the secret goes to the runner, which stores it"
    );
    assert_eq!(app.runners.requests_to("/accounts").len(), 1);
}

#[tokio::test]
pub(crate) async fn a_new_provider_that_breaks_a_rule_is_refused_here() {
    let app = app(Arc::default()).await;
    app.runners.answer("build", "/providers", build_providers());
    let session = app.sign_in().await;
    let mut denied = new_local_command();
    denied["env"] = json!([{ "name": "LD_PRELOAD", "value": "/tmp/x.so" }]);
    let mut unlabelled = new_local_command();
    unlabelled["label"] = json!("  ");
    let mut bad_id = new_local_command();
    bad_id["id"] = json!("-x");
    let mut mode = new_local_command();
    mode["modes"] = json!(["root"]);
    for body in [denied, unlabelled, bad_id, mode] {
        let answer = app
            .call(Call::post(paths::PROVIDERS).token(&session).json(&body))
            .await;
        assert_eq!(answer.status, 400, "{body}: {}", answer.text);
    }
    assert!(
        app.runners
            .requests_to("/providers")
            .iter()
            .all(|request| request.verb == "GET"),
        "none reached the runner"
    );

    // The runner's own refusal (a required field, say) is the write's.
    app.runners
        .refuse_to("build", "POST", "/providers", "Executable is required");
    let refused = app
        .call(
            Call::post(paths::PROVIDERS)
                .token(&session)
                .json(&new_local_command()),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text);
    assert!(refused.text.contains("Executable is required"));
}

#[tokio::test]
pub(crate) async fn a_taken_id_or_the_server_itself_is_a_conflict() {
    let app = app(Arc::default()).await;
    app.runners.answer("build", "/providers", build_providers());
    let session = app.sign_in().await;
    let mut taken = new_local_command();
    taken["id"] = json!("dev4");
    let mut on_server = new_local_command();
    on_server["device"] = json!("server");
    for body in [taken, on_server] {
        let answer = app
            .call(Call::post(paths::PROVIDERS).token(&session).json(&body))
            .await;
        assert_eq!(answer.status, 409, "{body}: {}", answer.text);
    }
    for call in [
        Call::put(&paths::provider("server", "personal")).json(&json!({ "label": "Mine" })),
        Call::delete(&paths::provider("server", "personal")),
    ] {
        let answer = app.call(call.token(&session)).await;
        assert_eq!(answer.status, 409, "{}", answer.text);
    }
    assert!(
        app.runners
            .requests()
            .iter()
            .all(|request| request.verb == "GET"),
        "nothing was sent to change"
    );
}

#[tokio::test]
pub(crate) async fn an_unknown_device_or_instance_is_not_found_for_a_write_or_removal() {
    let app = app(Arc::default()).await;
    app.runners.answer("build", "/providers", build_providers());
    app.runners.refuse(
        "build",
        "/providers/gone",
        "no provider gone on this runner",
    );
    let session = app.sign_in().await;
    let mut elsewhere = new_local_command();
    elsewhere["device"] = json!("nowhere");
    let created = app
        .call(
            Call::post(paths::PROVIDERS)
                .token(&session)
                .json(&elsewhere),
        )
        .await;
    assert_eq!(created.status, 404, "{}", created.text);
    for call in [
        Call::put(&paths::provider("nowhere", "dev4")).json(&json!({ "label": "X" })),
        Call::put(&paths::provider("build", "gone")).json(&json!({ "label": "X" })),
        Call::delete(&paths::provider("nowhere", "dev4")),
        Call::delete(&paths::provider("build", "gone")),
    ] {
        let answer = app.call(call.token(&session)).await;
        assert_eq!(answer.status, 404, "{}", answer.text);
    }
}

#[tokio::test]
pub(crate) async fn a_write_goes_whole_to_the_runner_and_a_removal_too() {
    let app = app(Arc::default()).await;
    app.runners.answer("build", "/providers", build_providers());
    app.runners
        .answer("build", "/providers/dsh", configured("dsh", "Shell"));
    app.runners.answer_to(
        "build",
        "DELETE",
        "/providers/dsh",
        json!({ "ok": true, "removed": "dsh" }),
    );
    let session = app.sign_in().await;
    let write = json!({
        "label": "Shell", "config": { "args": ["acp", "--fast"] },
        "env": [{ "name": "DSH_KEY", "sensitive": true }], "modes": ["supervised"]
    });
    let answer = app
        .call(
            Call::put(&paths::provider("build", "dsh"))
                .token(&session)
                .json(&write),
        )
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let changed: ProviderInstance = answer.read_as();
    assert_eq!(changed.label, "Shell");
    assert_eq!(
        changed.env[0].secret.as_ref().map(|s| s.set),
        Some(true),
        "a sensitive variable is set or not, never its value"
    );
    let put = app.runners.requests_to("/providers/dsh");
    assert_eq!((put[0].verb, put[0].body.clone()), ("PUT", Some(write)));

    let mut denied = json!({ "env": [{ "name": "path", "value": "/tmp" }] });
    let refused = app
        .call(
            Call::put(&paths::provider("build", "dsh"))
                .token(&session)
                .json(&denied),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text);
    denied["env"] = json!([{ "name": "OPENSECOND_MCP_TOKEN", "value": "x" }]);
    let refused = app
        .call(
            Call::put(&paths::provider("build", "dsh"))
                .token(&session)
                .json(&denied),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text);
    assert_eq!(app.runners.requests_to("/providers/dsh").len(), 1);

    let removed = app
        .call(Call::delete(&paths::provider("build", "dsh")).token(&session))
        .await;
    assert_eq!(removed.status, 204, "{}", removed.text);
    let sent = app.runners.requests_to("/providers/dsh");
    assert_eq!(sent.last().map(|request| request.verb), Some("DELETE"));
}

#[tokio::test]
pub(crate) async fn a_runner_that_cant_add_write_or_remove_is_the_gateway_s_fault() {
    let app = app(Arc::default()).await;
    // An older runner: no providers routes at all.
    app.runners
        .refuse("build", "/providers", "the runner said 404");
    let session = app.sign_in().await;
    for call in [
        Call::post(paths::PROVIDERS).json(&new_local_command()),
        Call::put(&paths::provider("build", "dev4")).json(&json!({ "label": "X" })),
        Call::delete(&paths::provider("build", "dev4")),
    ] {
        let answer = app.call(call.token(&session)).await;
        assert_eq!(answer.status, 502, "{}", answer.text);
    }
}

#[tokio::test]
pub(crate) async fn adding_writing_and_removing_need_a_signed_in_device() {
    let app = app(Arc::default()).await;
    for call in [
        Call::post(paths::PROVIDERS).json(&new_local_command()),
        Call::put(&paths::provider("build", "dev4")).json(&json!({ "label": "X" })),
        Call::delete(&paths::provider("build", "dev4")),
    ] {
        let answer = app.call(call).await;
        assert_eq!(answer.status, 401, "{}", answer.text);
    }
    assert!(app.runners.requests().is_empty(), "no runner was asked");
}

/// An app whose ember chooses among two Claude models on the accounts `personal` and `team`,
/// with the runner `build`, whose instances are a Claude login narrowed to two modes and the
/// ACP agent listing three levels of one model (its agent said it has a fourth).
async fn picker_app() -> TestApp {
    let mut config = worker_config();
    config.accounts = vec![
        AgentAccount {
            id: "personal".to_owned(),
            config_dir: None,
        },
        AgentAccount {
            id: "team".to_owned(),
            config_dir: Some(PathBuf::from("/srv/claude-team")),
        },
    ];
    let cli = FakeCli::new(|_, _| Vec::new());
    let made: Arc<Mutex<Option<EmberModels>>> = Arc::default();
    let slot = Arc::clone(&made);
    let app = TestApp::with_agent_and(
        move |db, clock, _| {
            let catalog = Catalog::default().with(
                Provider::Claude,
                &["claude-opus-5-5".to_owned(), "claude-sonnet-5-5".to_owned()],
                vec!["personal".to_owned(), "team".to_owned()],
            );
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(EmberModels::new(
                db.settings(),
                db.rooms(),
                db.messages(),
                clock,
                catalog,
                None,
            ));
            Arc::new(Scripted::default())
        },
        move |deps, _| Dependencies {
            ember_models: made.lock().unwrap_or_else(PoisonError::into_inner).take(),
            worker_setup: WorkerSetup {
                runtime: Some(WorkerRuntime {
                    spawner: cli,
                    config,
                }),
                ..WorkerSetup::default()
            },
            claude_probe: Arc::new(SignedInProbe::default()),
            ..deps
        },
    )
    .await;
    app.runners.on(&[("build", "Build box", "token-of-build")]);
    let mut dev4 = instance("dev4", "Team Max 4", true);
    dev4["modes"] = json!(["supervised", "auto-edits"]);
    app.runners.answer(
        "build",
        "/providers",
        json!({ "instances": [
            dev4,
            {
                "id": "acp", "driver": "acp", "device": "build", "label": "Gemini",
                "initials": "GE", "enabled": true, "accent": "#1a73e8",
                "health": { "installed": true, "auth": "unknown" }, "source": "runner",
                "config": { "models": ["gemini-4-neon", "gemini-4-neon-low", "gemini-4-neon-high"] }
            },
            instance("off", "Turned off", false)
        ] }),
    );
    app.runners.answer(
        "build",
        "/accounts",
        json!({ "accounts": [], "engines": [
            { "kind": "acp", "available": true, "models": ["gemini-4-neon-medium"] }
        ] }),
    );
    app.state.runners().tick().await;
    app
}

fn picker_path() -> String {
    paths::room_picker(opensecond_api::ids::RoomId::new(1))
}

#[tokio::test]
pub(crate) async fn the_picker_lists_every_enabled_instance_with_its_models_and_modes() {
    let app = picker_app().await;
    let session = app.sign_in().await;
    let answer = app.call(Call::get(&picker_path()).token(&session)).await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let page: PickerPage = answer.read_as();
    let ids: Vec<&str> = page.instances.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        ["personal", "team", "dev4", "acp"],
        "enabled ones only"
    );
    assert_eq!(page.ceiling, AccessMode::Full);
    assert_eq!(page.favorites, []);

    let personal = &page.instances[0];
    let models: Vec<(&str, &str, bool)> = personal
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.short_name.as_str(), m.is_default))
        .collect();
    assert_eq!(
        models,
        [
            ("claude-opus-5-5", "Opus 5.5", true),
            ("claude-sonnet-5-5", "Sonnet 5.5", false)
        ]
    );
    let effort = &personal.models[0].options[0];
    assert_eq!(
        (effort.id.as_str(), effort.label.as_str()),
        ("effort", "Effort")
    );
    assert_eq!(effort.default.as_deref(), Some("high"));
    assert!(personal.available, "{:?}", personal.why);

    let acp = &page.instances[3];
    assert_eq!(acp.accent.as_deref(), Some("#1a73e8"));
    let [neon] = acp.models.as_slice() else {
        panic!("{:?}", acp.models)
    };
    assert_eq!(neon.id, "gemini-4-neon");
    let levels: Vec<&str> = neon.options[0]
        .choices
        .iter()
        .map(|c| c.value.as_str())
        .collect();
    assert_eq!(levels, ["low", "medium", "high"], "its own and its agent's");
    assert_eq!(neon.options[0].label, "Thinking level");

    let dev4 = &page.instances[2];
    let choices: Vec<(&str, bool, Option<&str>)> = dev4
        .modes
        .iter()
        .map(|m| (m.mode.as_str(), m.allowed, m.reason.as_deref()))
        .collect();
    assert_eq!(
        choices,
        [
            ("supervised", true, None),
            ("auto-edits", true, None),
            ("auto", false, Some("This provider doesn't offer it.")),
            ("full", false, Some("This provider doesn't offer it.")),
        ]
    );
    assert_eq!(dev4.modes[1].label, "Auto-accept edits");

    let selection = page.selection.unwrap();
    assert_eq!(
        (selection.instance_id.as_str(), selection.model.as_str()),
        ("personal", "claude-opus-5-5"),
        "the room's model, on the account instance that runs it"
    );
    assert_eq!(selection.options[0].value, "high");
    assert_eq!(selection.mode, Some(AccessMode::Full));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "a Claude pick, the ceiling, then an ACP pick, each read back"
)]
pub(crate) async fn a_pick_is_clamped_kept_and_becomes_the_room_s_model() {
    let app = picker_app().await;
    let session = app.sign_in().await;
    let pick = |instance: &str, model: &str, effort: &str, mode: &str| {
        json!({ "selection": {
            "instanceId": instance, "model": model,
            "options": [{ "id": "effort", "value": effort }], "mode": mode
        } })
    };
    let answer = app
        .call(Call::put(&picker_path()).token(&session).json(&pick(
            "dev4",
            "claude-sonnet-5-5",
            "ludicrous",
            "full",
        )))
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let page: PickerPage = answer.read_as();
    let selection = page.selection.unwrap();
    assert_eq!(selection.instance_id, "dev4");
    assert_eq!(
        selection.options[0].value, "high",
        "an unknown value is the default"
    );
    assert_eq!(
        selection.mode,
        Some(AccessMode::AutoEdits),
        "never above what the instance offers"
    );
    let (choice, own) = app
        .state
        .ember_models()
        .of(opensecond_core::RoomId::MAIN)
        .await
        .unwrap()
        .unwrap();
    assert!(own);
    assert_eq!(
        (
            choice.provider,
            choice.model.as_str(),
            choice.account.as_deref()
        ),
        (Provider::Claude, "claude-sonnet-5-5", Some("dev4"))
    );

    // The owner's ceiling holds whatever is asked.
    let db = Database::connect(&app.url).await.unwrap();
    db.settings()
        .set(
            &MODE_POLICY,
            &opensecond_core::providers::ModePolicy {
                rooms: opensecond_core::providers::RuntimeMode::AutoEdits,
                agents: opensecond_core::providers::RuntimeMode::Supervised,
            },
        )
        .await
        .unwrap();
    let answer = app
        .call(Call::put(&picker_path()).token(&session).json(&pick(
            "personal",
            "claude-opus-5-5",
            "max",
            "full",
        )))
        .await;
    let page: PickerPage = answer.read_as();
    assert_eq!(page.ceiling, AccessMode::AutoEdits);
    let selection = page.selection.unwrap();
    assert_eq!(selection.mode, Some(AccessMode::AutoEdits));
    assert_eq!(selection.options[0].value, "max");
    let personal = &page.instances[0];
    assert!(
        personal.modes[3]
            .reason
            .as_deref()
            .unwrap()
            .contains("ceiling")
    );

    // An ACP pick runs its model at its level when the agent has that one.
    let answer = app
        .call(Call::put(&picker_path()).token(&session).json(&pick(
            "acp",
            "gemini-4-neon",
            "low",
            "supervised",
        )))
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let page: PickerPage = answer.read_as();
    let selection = page.selection.unwrap();
    assert_eq!(
        (
            selection.model.as_str(),
            selection.options[0].value.as_str()
        ),
        ("gemini-4-neon", "low")
    );
    assert_eq!(selection.mode, Some(AccessMode::Supervised));
    let (choice, _) = app
        .state
        .ember_models()
        .of(opensecond_core::RoomId::MAIN)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (choice.provider, choice.model.as_str()),
        (Provider::Gemini, "gemini-4-neon-low")
    );
}

#[tokio::test]
pub(crate) async fn favorites_are_kept_and_a_wrong_pick_is_refused() {
    let app = picker_app().await;
    let session = app.sign_in().await;
    let favorites = json!({ "favorites": [
        { "instanceId": "acp", "model": "gemini-4-neon" },
        { "instanceId": "gone", "model": "x" },
        { "instanceId": "personal", "model": "claude-opus-5-5" },
        { "instanceId": "acp", "model": "gemini-4-neon" }
    ] });
    let answer = app
        .call(Call::put(&picker_path()).token(&session).json(&favorites))
        .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let page: PickerPage = answer.read_as();
    let kept: Vec<(&str, &str)> = page
        .favorites
        .iter()
        .map(|f| (f.instance_id.as_str(), f.model.as_str()))
        .collect();
    assert_eq!(
        kept,
        [("acp", "gemini-4-neon"), ("personal", "claude-opus-5-5")],
        "in order, once each, unknown ones left out"
    );

    let too_many: Vec<Value> = (0..33)
        .map(|n| json!({ "instanceId": "personal", "model": format!("m{n}") }))
        .collect();
    for body in [
        json!({ "favorites": too_many }),
        json!({ "selection": { "instanceId": "nobody", "model": "claude-opus-5-5" } }),
        json!({ "selection": { "instanceId": "off", "model": "claude-opus-5-5" } }),
        json!({ "selection": { "instanceId": "personal", "model": "gpt-9" } }),
        json!({ "selection": { "instanceId": "personal", "model": "claude-opus-5-5", "mode": "root" } }),
    ] {
        let answer = app
            .call(Call::put(&picker_path()).token(&session).json(&body))
            .await;
        assert_eq!(answer.status, 400, "{body}: {}", answer.text);
    }

    for call in [
        Call::get("/api/rooms/0/picker"),
        Call::put("/api/rooms/0/picker").json(&json!({ "favorites": [] })),
    ] {
        let answer = app.call(call.token(&session)).await;
        assert_eq!(answer.status, 400, "{}", answer.text);
    }

    let missing = paths::room_picker(opensecond_api::ids::RoomId::new(999));
    for call in [
        Call::get(&missing),
        Call::put(&missing).json(&json!({ "favorites": [] })),
    ] {
        let answer = app.call(call.token(&session)).await;
        assert_eq!(answer.status, 404, "{}", answer.text);
    }
}

#[tokio::test]
pub(crate) async fn the_picker_needs_a_signed_in_device() {
    let app = picker_app().await;
    for call in [
        Call::get(&picker_path()),
        Call::put(&picker_path()).json(&json!({ "favorites": [] })),
    ] {
        let answer = app.call(call).await;
        assert_eq!(answer.status, 401, "{}", answer.text);
    }
}

fn sample_registry_catalog() -> Value {
    json!({
        "agents": [
            {
                "id": "amp-acp",
                "name": "Amp",
                "version": "0.13.0",
                "description": "Amp coding agent",
                "distribution": "binary",
                "integrity": "sha256",
                "sha256": "aa".repeat(32),
                "artifact": "https://example.test/amp-0.13.0.tar.gz",
                "envNames": ["AMP_API_KEY"]
            },
            {
                "id": "unverified-acp",
                "name": "Unverified",
                "version": "1.0.0",
                "description": "Binary without digest",
                "distribution": "binary",
                "integrity": "unverified",
                "artifact": "https://example.test/unverified.tar.gz"
            },
            {
                "id": "npx-acp",
                "name": "Npx Agent",
                "version": "2.0.0",
                "description": "Node agent",
                "distribution": "npx",
                "integrity": "package",
                "artifact": "npx-acp@2.0.0"
            }
        ],
        "total": 3,
        "sandboxAvailable": "auto"
    })
}

fn installed_amp_instance(version: &str, sandbox: &str) -> Value {
    json!({
        "id": "amp",
        "driver": "acp",
        "device": "build",
        "label": "Amp",
        "initials": "AM",
        "enabled": true,
        "health": { "installed": true, "auth": "unknown" },
        "source": "runner",
        "registry": {
            "agentId": "amp-acp",
            "installedVersion": version,
            "distribution": "binary",
            "sha256": "aa".repeat(32),
            "sandbox": sandbox
        }
    })
}

#[tokio::test]
pub(crate) async fn acp_registry_searches_and_refuses_bad_requests() {
    let probe = Arc::new(SignedInProbe::default());
    let app = app(Arc::clone(&probe)).await;

    let unauth = app.call(Call::get(paths::ACP_REGISTRY)).await;
    assert_eq!(unauth.status, 401, "{}", unauth.text);

    let session = app.sign_in().await;
    app.runners.acp_registry("build", sample_registry_catalog());

    let searched = app
        .call(
            Call::get(paths::ACP_REGISTRY)
                .query("q=amp&limit=10")
                .token(&session),
        )
        .await;
    assert_eq!(searched.status, 200, "{}", searched.text);
    let page: AcpRegistryPage = searched.read_as();
    assert_eq!(page.total, 3);
    assert_eq!(page.agents[0].id, "amp-acp");
    assert_eq!(
        app.runners
            .requests_to("/acp-registry")
            .last()
            .unwrap()
            .path,
        "/acp-registry?q=amp&limit=10"
    );

    let refreshed = app
        .call(
            Call::get(paths::ACP_REGISTRY)
                .query("device=build&refresh=true")
                .token(&session),
        )
        .await;
    assert_eq!(refreshed.status, 200, "{}", refreshed.text);
    assert_eq!(
        app.runners
            .requests_to("/acp-registry")
            .last()
            .unwrap()
            .path,
        "/acp-registry?refresh=true"
    );

    for bad_query in ["limit=0", "limit=not-a-number"] {
        let bad = app
            .call(
                Call::get(paths::ACP_REGISTRY)
                    .query(bad_query)
                    .token(&session),
            )
            .await;
        assert_eq!(bad.status, 400, "{bad_query}: {}", bad.text);
    }

    let missing = app
        .call(
            Call::get(paths::ACP_REGISTRY)
                .query("device=nobody")
                .token(&session),
        )
        .await;
    assert_eq!(missing.status, 404, "{}", missing.text);

    let server_dev = app
        .call(
            Call::get(paths::ACP_REGISTRY)
                .query("device=server")
                .token(&session),
        )
        .await;
    assert_eq!(server_dev.status, 409, "{}", server_dev.text);

    app.runners
        .refuse("build", "/acp-registry", "registry unavailable");
    app.runners
        .refuse("laptop", "/acp-registry", "registry unavailable");
    let down = app
        .call(
            Call::get(paths::ACP_REGISTRY)
                .query("device=build")
                .token(&session),
        )
        .await;
    assert_eq!(down.status, 502, "{}", down.text);
    let none = app
        .call(Call::get(paths::ACP_REGISTRY).token(&session))
        .await;
    assert_eq!(none.status, 502, "{}", none.text);
}

async fn approve_owner_request(app: &TestApp, session: &Session, approval: &Approval) {
    let decided = app
        .call(
            Call::post(&paths::approval_decision(approval.id))
                .token(session)
                .json(&json!({
                    "decision": "approve",
                    "payloadHash": approval.payload_hash,
                })),
        )
        .await;
    assert_eq!(decided.status, 200, "{}", decided.text);
    let _reply: ApprovalReply = decided.read_as();
}

async fn assert_registry_install_pre_proof_refusals(app: &TestApp, session: &Session) {
    let install_path = paths::provider_registry_install("build");

    let server_refused = app
        .call(
            Call::post(&paths::provider_registry_install("server"))
                .token(session)
                .json(&json!({ "agentId": "amp-acp", "version": "0.13.0" })),
        )
        .await;
    assert_eq!(server_refused.status, 409, "{}", server_refused.text);

    let unknown_device = app
        .call(
            Call::post(&paths::provider_registry_install("nobody"))
                .token(session)
                .json(&json!({ "agentId": "amp-acp", "version": "0.13.0" })),
        )
        .await;
    assert_eq!(unknown_device.status, 404, "{}", unknown_device.text);

    for bad_body in [
        json!({ "agentId": "unverified-acp", "version": "1.0.0" }),
        json!({ "agentId": "npx-acp", "version": "2.0.0" }),
        json!({ "agentId": "amp-acp", "version": "0.12.0" }),
    ] {
        let bad = app
            .call(Call::post(&install_path).token(session).json(&bad_body))
            .await;
        assert_eq!(bad.status, 400, "{bad_body}: {}", bad.text);
    }

    let secrets = app.dir().join("secrets");
    let created = std::fs::create_dir_all(&secrets);
    assert!(created.is_ok(), "{created:?}");
    let written = std::fs::write(secrets.join("team-lead-webhook"), "lead-secret-bytes");
    assert!(written.is_ok(), "{written:?}");
    let approver = app
        .call(Call::post("/api/approvers").token(session).json(&json!({
            "id": "team-lead",
            "name": "Team lead",
            "webhookUrl": "https://approver.example.test/webhook",
            "webhookSecret": "team-lead-webhook",
            "link": true,
        })))
        .await;
    assert_eq!(approver.status, 200, "{}", approver.text);
    let agent = app
        .call(Call::post("/api/agents").token(session).json(&json!({
            "id": "helper-a",
            "name": "Helper A",
            "principal": "Helper Ltd",
        })))
        .await;
    assert_eq!(agent.status, 200, "{}", agent.text);
    let non_owner = app
        .call(
            Call::put("/api/agents/helper-a/policies")
                .token(session)
                .json(&json!({
                    "policies": [{ "kind": "install_agent", "approver": "team-lead" }]
                })),
        )
        .await;
    assert_eq!(non_owner.status, 400, "{}", non_owner.text);
}

#[tokio::test]
pub(crate) async fn registry_install_enforces_opt_ins_and_proof_approval() {
    let probe = Arc::new(SignedInProbe::default());
    let app = app(Arc::clone(&probe)).await;
    app.runners.acp_registry("build", sample_registry_catalog());
    app.runners
        .answer("build", "/providers", json!({ "instances": [] }));

    let install_path = paths::provider_registry_install("build");
    let unauth = app
        .call(Call::post(&install_path).json(&json!({
            "agentId": "amp-acp",
            "version": "0.13.0",
        })))
        .await;
    assert_eq!(unauth.status, 401, "{}", unauth.text);

    let session = app.sign_in().await;
    assert_registry_install_pre_proof_refusals(&app, &session).await;

    let ask_body = json!({
        "agentId": "amp-acp",
        "version": "0.13.0",
        "sandbox": "bwrap",
    });
    let asked = app
        .call(Call::post(&install_path).token(&session).json(&ask_body))
        .await;
    assert_eq!(asked.status, 202, "{}", asked.text);
    let approval = asked.read_as::<RegistryInstallReply>().approval.unwrap();
    assert_eq!(approval.kind.as_str(), "install_agent");
    assert_eq!(approval.target, "build:amp-acp@0.13.0");

    for bad_aid in [approval.id.get(), 999_999] {
        let forbidden = app
            .call(Call::post(&install_path).token(&session).json(&json!({
                "agentId": "amp-acp",
                "version": "0.13.0",
                "sandbox": "bwrap",
                "approvalId": bad_aid,
            })))
            .await;
        assert_eq!(forbidden.status, 403, "aid={bad_aid}: {}", forbidden.text);
    }

    approve_owner_request(&app, &session, &approval).await;

    let tampered = app
        .call(Call::post(&install_path).token(&session).json(&json!({
            "agentId": "amp-acp",
            "version": "0.13.0",
            "sandbox": "off",
            "approvalId": approval.id,
        })))
        .await;
    assert_eq!(tampered.status, 403, "{}", tampered.text);

    app.runners
        .registry_install("build", installed_amp_instance("0.13.0", "bwrap"));
    let installed = app
        .call(Call::post(&install_path).token(&session).json(&json!({
            "agentId": "amp-acp",
            "version": "0.13.0",
            "sandbox": "bwrap",
            "approvalId": approval.id,
        })))
        .await;
    assert_eq!(installed.status, 201, "{}", installed.text);
    let reply: RegistryInstallReply = installed.read_as();
    assert_eq!(reply.status, RegistryInstallStatus::Installed);
    assert_eq!(reply.instance.expect("instance").id, "amp");

    let reused = app
        .call(Call::post(&install_path).token(&session).json(&json!({
            "agentId": "amp-acp",
            "version": "0.13.0",
            "sandbox": "bwrap",
            "approvalId": approval.id,
        })))
        .await;
    assert_eq!(reused.status, 403, "{}", reused.text);

    let asked2 = app
        .call(Call::post(&install_path).token(&session).json(&json!({
            "agentId": "amp-acp",
            "version": "0.13.0",
            "id": "amp_two",
            "sandbox": "bwrap",
        })))
        .await;
    assert_eq!(asked2.status, 202, "{}", asked2.text);
    let approval2 = asked2.read_as::<RegistryInstallReply>().approval.unwrap();
    assert_install_collision_and_runner_failure(&app, &session, &install_path, &approval2).await;
}

async fn assert_install_collision_and_runner_failure(
    app: &TestApp,
    session: &Session,
    install_path: &str,
    approval2: &Approval,
) {
    app.runners.answer(
        "build",
        "/providers",
        json!({ "instances": [installed_amp_instance("0.13.0", "bwrap")] }),
    );
    let taken = app
        .call(Call::post(install_path).token(session).json(&json!({
            "agentId": "amp-acp",
            "version": "0.13.0",
            "id": "amp",
            "sandbox": "bwrap",
        })))
        .await;
    assert_eq!(taken.status, 409, "{}", taken.text);

    approve_owner_request(app, session, approval2).await;
    app.runners.refuse_to(
        "build",
        "POST",
        "/providers/registry/install",
        "SHA-256 verification failed",
    );
    let failed_install = app
        .call(Call::post(install_path).token(session).json(&json!({
            "agentId": "amp-acp",
            "version": "0.13.0",
            "id": "amp_two",
            "sandbox": "bwrap",
            "approvalId": approval2.id,
        })))
        .await;
    assert_eq!(failed_install.status, 502, "{}", failed_install.text);
}

fn setup_update_runner(app: &TestApp) {
    app.runners.acp_registry(
        "build",
        json!({
            "agents": [
                {
                    "id": "amp-acp",
                    "name": "Amp",
                    "version": "0.14.0",
                    "description": "Amp coding agent",
                    "distribution": "binary",
                    "integrity": "sha256",
                    "sha256": "bb".repeat(32),
                    "artifact": "https://example.test/amp-0.14.0.tar.gz",
                    "envNames": ["AMP_API_KEY"]
                },
                {
                    "id": "npx-acp",
                    "name": "Npx Agent",
                    "version": "2.1.0",
                    "description": "Node agent",
                    "distribution": "npx",
                    "integrity": "package",
                    "artifact": "npx-acp@2.1.0"
                }
            ],
            "total": 2,
            "sandboxAvailable": "auto"
        }),
    );
    app.runners.answer(
        "build",
        "/providers",
        json!({
            "instances": [
                installed_amp_instance("0.13.0", "auto"),
                instance("dev4", "Team Max 4", true),
                {
                    "id": "npx-inst",
                    "driver": "acp",
                    "device": "build",
                    "label": "Npx Agent",
                    "initials": "NA",
                    "enabled": true,
                    "health": { "installed": true, "auth": "unknown" },
                    "source": "runner",
                    "registry": {
                        "agentId": "npx-acp",
                        "installedVersion": "2.0.0",
                        "distribution": "npx",
                        "sandbox": "auto"
                    }
                }
            ]
        }),
    );
}

async fn assert_registry_update_refusals(app: &TestApp, session: &Session) {
    let server_refused = app
        .call(
            Call::post(&paths::provider_registry_update("server", "personal"))
                .token(session)
                .json(&json!({})),
        )
        .await;
    assert_eq!(server_refused.status, 409, "{}", server_refused.text);

    for missing_path in [
        paths::provider_registry_update("nobody", "amp"),
        paths::provider_registry_update("build", "missing"),
    ] {
        let missing = app
            .call(Call::post(&missing_path).token(session).json(&json!({})))
            .await;
        assert_eq!(missing.status, 404, "{missing_path}: {}", missing.text);
    }

    for invalid_path in [
        paths::provider_registry_update("build", "dev4"),
        paths::provider_registry_update("build", "npx-inst"),
    ] {
        let invalid = app
            .call(Call::post(&invalid_path).token(session).json(&json!({})))
            .await;
        assert_eq!(invalid.status, 400, "{invalid_path}: {}", invalid.text);
    }
}

#[tokio::test]
pub(crate) async fn registry_update_requires_proof_and_updates_version() {
    let probe = Arc::new(SignedInProbe::default());
    let app = app(Arc::clone(&probe)).await;
    setup_update_runner(&app);

    let update_path = paths::provider_registry_update("build", "amp");
    let unauth = app.call(Call::post(&update_path).json(&json!({}))).await;
    assert_eq!(unauth.status, 401, "{}", unauth.text);

    let session = app.sign_in().await;
    assert_registry_update_refusals(&app, &session).await;

    let asked = app
        .call(Call::post(&update_path).token(&session).json(&json!({})))
        .await;
    assert_eq!(asked.status, 202, "{}", asked.text);
    let approval = asked.read_as::<RegistryInstallReply>().approval.unwrap();
    assert_eq!(approval.kind.as_str(), "install_agent");
    assert_eq!(approval.target, "build:amp-acp@0.14.0");

    let unapproved = app
        .call(
            Call::post(&update_path)
                .token(&session)
                .json(&json!({ "approvalId": approval.id })),
        )
        .await;
    assert_eq!(unapproved.status, 403, "{}", unapproved.text);

    approve_owner_request(&app, &session, &approval).await;

    let tampered = app
        .call(
            Call::post(&update_path)
                .token(&session)
                .json(&json!({ "sandbox": "off", "approvalId": approval.id })),
        )
        .await;
    assert_eq!(tampered.status, 403, "{}", tampered.text);

    app.runners
        .registry_update("build", "amp", installed_amp_instance("0.14.0", "auto"));
    let updated = app
        .call(
            Call::post(&update_path)
                .token(&session)
                .json(&json!({ "approvalId": approval.id })),
        )
        .await;
    assert_eq!(updated.status, 200, "{}", updated.text);
    let reply: RegistryInstallReply = updated.read_as();
    assert_eq!(reply.status, RegistryInstallStatus::Installed);
    assert_eq!(
        reply
            .instance
            .as_ref()
            .and_then(|i| i.registry.as_ref())
            .map(|r| r.installed_version.as_str()),
        Some("0.14.0")
    );

    let replayed = app
        .call(
            Call::post(&update_path)
                .token(&session)
                .json(&json!({ "approvalId": ApprovalId::new(approval.id.get()) })),
        )
        .await;
    assert_eq!(replayed.status, 403, "{}", replayed.text);

    let asked_again = app
        .call(Call::post(&update_path).token(&session).json(&json!({})))
        .await;
    assert_eq!(asked_again.status, 202, "{}", asked_again.text);
    let approval2 = asked_again
        .read_as::<RegistryInstallReply>()
        .approval
        .unwrap();
    approve_owner_request(&app, &session, &approval2).await;
    app.runners
        .refuse_to("build", "POST", "/providers/amp/update", "download failed");
    let failed = app
        .call(
            Call::post(&update_path)
                .token(&session)
                .json(&json!({ "approvalId": approval2.id })),
        )
        .await;
    assert_eq!(failed.status, 502, "{}", failed.text);
}

#[tokio::test]
pub(crate) async fn picker_offers_and_selects_codex_and_opencode_instances() {
    let app = picker_app().await;
    app.runners.answer(
        "build",
        "/providers",
        json!({ "instances": [
            instance("dev4", "Team Max 4", true),
            {
                "id": "codex-main",
                "driver": "codex",
                "device": "build",
                "label": "Codex",
                "initials": "CX",
                "enabled": true,
                "health": { "installed": true, "auth": "authenticated" },
                "source": "runner"
            },
            {
                "id": "opencode-main",
                "driver": "opencode",
                "device": "build",
                "label": "OpenCode",
                "initials": "OC",
                "enabled": true,
                "health": { "installed": true, "auth": "unknown" },
                "source": "runner"
            }
        ] }),
    );
    let session = app.sign_in().await;

    let answer = app.call(Call::get(&picker_path()).token(&session)).await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let page: PickerPage = answer.read_as();

    let codex = page
        .instances
        .iter()
        .find(|i| i.id == "codex-main")
        .expect("codex offered in picker");
    let codex_models: Vec<&str> = codex.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(codex_models, ["gpt-5.4", "gpt-5.4-mini", "o3"]);
    let effort_choices: Vec<&str> = codex.models[0].options[0]
        .choices
        .iter()
        .map(|c| c.value.as_str())
        .collect();
    assert_eq!(effort_choices, ["low", "medium", "high", "xhigh"]);

    let opencode = page
        .instances
        .iter()
        .find(|i| i.id == "opencode-main")
        .expect("opencode offered in picker");
    let opencode_models: Vec<&str> = opencode.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(opencode_models, ["opencode/default"]);

    let set_codex = app
        .call(Call::put(&picker_path()).token(&session).json(&json!({
            "selection": {
                "instanceId": "codex-main",
                "model": "gpt-5.4",
                "options": [{ "id": "effort", "value": "xhigh" }]
            }
        })))
        .await;
    assert_eq!(set_codex.status, 200, "{}", set_codex.text);
    let selected_codex: PickerPage = set_codex.read_as();
    let codex_selection = selected_codex.selection.expect("codex selection");
    assert_eq!(codex_selection.instance_id, "codex-main");
    assert_eq!(codex_selection.model, "gpt-5.4");
    assert_eq!(codex_selection.options[0].value, "xhigh");

    let set_opencode = app
        .call(Call::put(&picker_path()).token(&session).json(&json!({
            "selection": {
                "instanceId": "opencode-main",
                "model": "opencode/default"
            }
        })))
        .await;
    assert_eq!(set_opencode.status, 200, "{}", set_opencode.text);
    let selected_oc: PickerPage = set_opencode.read_as();
    let oc_selection = selected_oc.selection.expect("opencode selection");
    assert_eq!(oc_selection.instance_id, "opencode-main");
    assert_eq!(oc_selection.model, "opencode/default");
}

#[tokio::test]
pub(crate) async fn legacy_mode_policy_and_picker_settings_fallback_and_clear() {
    use opensecond_api::paths;
    use opensecond_api::providers::picker::{ModelKey, ProviderPreferences};
    use opensecond_core::providers::{ModePolicy, RuntimeMode};
    use opensecond_db::{LEGACY_MODE_POLICY, SettingKey};
    use std::collections::BTreeMap;

    let app = picker_app().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let settings = db.settings();

    // Legacy hyphenated mode-policy key is honored by picker ceiling.
    settings
        .set(
            &LEGACY_MODE_POLICY,
            &ModePolicy {
                rooms: RuntimeMode::AutoEdits,
                agents: RuntimeMode::Supervised,
            },
        )
        .await
        .unwrap();
    let page: PickerPage = app
        .call(Call::get(&picker_path()).token(&session))
        .await
        .read_as();
    assert_eq!(page.ceiling, AccessMode::AutoEdits);

    // Seed legacy picker UI keys in settings.
    let legacy_favs: SettingKey<Vec<ModelKey>> = SettingKey::new("picker-favorites");
    let legacy_order: SettingKey<BTreeMap<String, Vec<String>>> =
        SettingKey::new("picker-model-order");
    let legacy_hidden: SettingKey<Vec<ModelKey>> = SettingKey::new("picker-hidden-models");
    let fav = ModelKey {
        instance_id: "personal".to_owned(),
        model: "claude-sonnet-5-5".to_owned(),
    };
    let hidden = ModelKey {
        instance_id: "personal".to_owned(),
        model: "claude-haiku-4-5".to_owned(),
    };
    let order = BTreeMap::from([(
        "personal".to_owned(),
        vec!["claude-sonnet-5-5".to_owned(), "claude-opus-5-5".to_owned()],
    )]);
    settings
        .set(&legacy_favs, &vec![fav.clone()])
        .await
        .unwrap();
    settings.set(&legacy_order, &order).await.unwrap();
    settings
        .set(&legacy_hidden, &vec![hidden.clone()])
        .await
        .unwrap();

    // GET reads the legacy keys cleanly.
    let loaded: ProviderPreferences = app
        .call(Call::get(paths::PROVIDER_PREFERENCES).token(&session))
        .await
        .read_as();
    assert_eq!(loaded.favorites, vec![fav.clone()]);
    assert_eq!(loaded.model_order, order);
    assert_eq!(loaded.hidden_models, vec![hidden.clone()]);

    // PUT writes canonical camelCase keys and removes legacy hyphenated keys.
    let saved = app
        .call(
            Call::put(paths::PROVIDER_PREFERENCES)
                .token(&session)
                .json(&json!({
                    "favorites": [fav],
                    "modelOrder": order,
                    "hiddenModels": [hidden],
                })),
        )
        .await;
    assert_eq!(saved.status, 200, "{}", saved.text);
    assert_eq!(settings.get(&legacy_favs).await.unwrap(), None);
    assert_eq!(settings.get(&legacy_order).await.unwrap(), None);
    assert_eq!(settings.get(&legacy_hidden).await.unwrap(), None);
    let canon_favs: SettingKey<Vec<ModelKey>> = SettingKey::new("pickerFavorites");
    let canon_order: SettingKey<BTreeMap<String, Vec<String>>> =
        SettingKey::new("pickerModelOrder");
    let canon_hidden: SettingKey<Vec<ModelKey>> = SettingKey::new("pickerHiddenModels");
    assert_eq!(settings.get(&canon_favs).await.unwrap(), Some(vec![fav]));
    assert_eq!(settings.get(&canon_order).await.unwrap(), Some(order));
    assert_eq!(
        settings.get(&canon_hidden).await.unwrap(),
        Some(vec![hidden])
    );

    // Clearing removes both canonical and legacy keys.
    let cleared = app
        .call(
            Call::put(paths::PROVIDER_PREFERENCES)
                .token(&session)
                .json(&json!({
                    "favorites": [],
                    "modelOrder": {},
                    "hiddenModels": [],
                })),
        )
        .await;
    assert_eq!(cleared.status, 200, "{}", cleared.text);
    assert_eq!(settings.get(&canon_order).await.unwrap(), None);
    assert_eq!(settings.get(&canon_hidden).await.unwrap(), None);
}
