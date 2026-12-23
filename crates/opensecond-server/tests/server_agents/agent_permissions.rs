//! `GET` and `PUT /api/agent/permissions`: defaults, persistence, validation, operator
//! overrides, live room session restarts, and task worker launch flags.

use opensecond_api::agent_permissions::{AgentPermissionMode, AgentPermissions};
use opensecond_api::error::ErrorBody;
use opensecond_api::mcp::SERVER_NAME;
use opensecond_api::paths;
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, agent, config, init, is_user, result};

fn echoing() -> std::sync::Arc<FakeCli> {
    FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let session = launch.flag("--resume").unwrap_or("s-1").to_owned();
        let said = line["message"]["content"].as_str().unwrap_or_default();
        vec![init(&session), result(&format!("Echo: {said}"))]
    })
}

#[tokio::test]
pub(crate) async fn default_agent_permissions_are_full_access() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let reply = app
        .call(Call::get(paths::AGENT_PERMISSIONS).token(&session))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    let perms: AgentPermissions = reply.read_as();
    assert_eq!(perms.mode, AgentPermissionMode::Full);
    assert_eq!(perms.cli_permission_mode, "bypassPermissions");
    assert_eq!(perms.allowed_tools, Vec::<String>::new());
    assert_eq!(perms.override_mode, None);
    assert_eq!(perms.updated_at, None);
    assert!(reply.json().get("overrideMode").is_none());
}

#[tokio::test]
pub(crate) async fn agent_permissions_require_a_signed_in_device() {
    let app = TestApp::new().await;
    let get = app.call(Call::get(paths::AGENT_PERMISSIONS)).await;
    assert_eq!(get.status, 401);
    let put = app
        .call(Call::put(paths::AGENT_PERMISSIONS).json(&json!({ "mode": "strict" })))
        .await;
    assert_eq!(put.status, 401);

    let report = TestApp::with_mode(AuthMode::Report).await;
    assert_eq!(
        report
            .call(Call::get(paths::AGENT_PERMISSIONS))
            .await
            .status,
        401
    );
    assert_eq!(
        report
            .call(Call::put(paths::AGENT_PERMISSIONS).json(&json!({ "mode": "strict" })))
            .await
            .status,
        401
    );
}

#[tokio::test]
pub(crate) async fn agent_permissions_update_and_persist_across_restarts() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let web = app
        .call(
            Call::put(paths::AGENT_PERMISSIONS)
                .token(&session)
                .json(&json!({ "mode": "web_and_tools" })),
        )
        .await;
    assert_eq!(web.status, 200, "{}", web.text);
    let web: AgentPermissions = web.read_as();
    assert_eq!(web.mode, AgentPermissionMode::WebAndTools);
    assert_eq!(web.cli_permission_mode, "dontAsk");
    assert_eq!(web.allowed_tools, ["WebSearch", "WebFetch"]);
    assert!(web.updated_at.is_some());

    let strict = app
        .call(
            Call::put(paths::AGENT_PERMISSIONS)
                .token(&session)
                .json(&json!({ "mode": "strict" })),
        )
        .await;
    assert_eq!(strict.status, 200, "{}", strict.text);
    let strict: AgentPermissions = strict.read_as();
    assert_eq!(strict.mode, AgentPermissionMode::Strict);
    assert_eq!(strict.cli_permission_mode, "dontAsk");
    assert_eq!(strict.allowed_tools, Vec::<String>::new());

    // Persisted across a server restart.
    let restarted = app.restart().await;
    let read: AgentPermissions = restarted
        .call(Call::get(paths::AGENT_PERMISSIONS).token(&session))
        .await
        .read_as();
    assert_eq!(read.mode, AgentPermissionMode::Strict);
    assert_eq!(read.cli_permission_mode, "dontAsk");

    let full: AgentPermissions = restarted
        .call(
            Call::put(paths::AGENT_PERMISSIONS)
                .token(&session)
                .json(&json!({ "mode": "full" })),
        )
        .await
        .read_as();
    assert_eq!(full.mode, AgentPermissionMode::Full);
    assert_eq!(full.cli_permission_mode, "bypassPermissions");
    assert_eq!(full.allowed_tools, Vec::<String>::new());
}

#[tokio::test]
pub(crate) async fn invalid_agent_permission_mode_is_400_and_leaves_setting_unchanged() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.call(
        Call::put(paths::AGENT_PERMISSIONS)
            .token(&session)
            .json(&json!({ "mode": "web_and_tools" })),
    )
    .await;

    for bad in [json!({ "mode": "anything" }), json!({})] {
        let answer = app
            .call(
                Call::put(paths::AGENT_PERMISSIONS)
                    .token(&session)
                    .json(&bad),
            )
            .await;
        assert_eq!(answer.status, 400, "{bad}");
        let err: ErrorBody = answer.read_as();
        assert_ne!(err.error, "");
    }

    let still: AgentPermissions = app
        .call(Call::get(paths::AGENT_PERMISSIONS).token(&session))
        .await
        .read_as();
    assert_eq!(still.mode, AgentPermissionMode::WebAndTools);
}

#[tokio::test]
async fn operator_override_takes_precedence_over_persisted_mode() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        agent_permission_override: Some("dontAsk".to_owned()),
        ..deps
    })
    .await;
    let session = app.sign_in().await;

    let read: AgentPermissions = app
        .call(Call::get(paths::AGENT_PERMISSIONS).token(&session))
        .await
        .read_as();
    assert_eq!(read.mode, AgentPermissionMode::Full);
    assert_eq!(read.cli_permission_mode, "dontAsk");
    assert_eq!(read.allowed_tools, Vec::<String>::new());
    assert_eq!(read.override_mode.as_deref(), Some("dontAsk"));

    let updated: AgentPermissions = app
        .call(
            Call::put(paths::AGENT_PERMISSIONS)
                .token(&session)
                .json(&json!({ "mode": "web_and_tools" })),
        )
        .await
        .read_as();
    assert_eq!(updated.mode, AgentPermissionMode::WebAndTools);
    assert_eq!(updated.cli_permission_mode, "dontAsk");
    assert_eq!(updated.allowed_tools, Vec::<String>::new());
    assert_eq!(updated.override_mode.as_deref(), Some("dontAsk"));
}

#[tokio::test]
async fn claude_sessions_restart_with_updated_permission_flags_when_mode_changes() {
    let cli = echoing();
    let app = TestApp::with_agent(agent(&cli, config(&[]))).await;
    let session = app.sign_in().await;

    // 1. Default (`full` -> `bypassPermissions`).
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "text": "one" })),
    )
    .await;
    app.settle().await;

    // 2. Switch to `web_and_tools` -> next turn restarts open session (`--resume=s-1`).
    assert_eq!(
        app.call(
            Call::put(paths::AGENT_PERMISSIONS)
                .token(&session)
                .json(&json!({ "mode": "web_and_tools" })),
        )
        .await
        .status,
        200
    );
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "text": "two" })),
    )
    .await;
    app.settle().await;

    // 3. Switch to `strict` -> next turn restarts again.
    assert_eq!(
        app.call(
            Call::put(paths::AGENT_PERMISSIONS)
                .token(&session)
                .json(&json!({ "mode": "strict" })),
        )
        .await
        .status,
        200
    );
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "text": "three" })),
    )
    .await;
    app.settle().await;

    let launches = cli.launches();
    assert_eq!(launches.len(), 3);
    assert_eq!(
        launches[0].flag("--permission-mode"),
        Some("bypassPermissions")
    );
    assert_eq!(
        launches[0].flag("--allowedTools"),
        Some(format!("mcp__{SERVER_NAME}__*").as_str())
    );
    assert_eq!(launches[1].flag("--resume"), Some("s-1"));
    assert_eq!(launches[1].flag("--permission-mode"), Some("dontAsk"));
    assert_eq!(
        launches[1].flag("--allowedTools"),
        Some(format!("mcp__{SERVER_NAME}__*,WebSearch,WebFetch").as_str())
    );
    assert_eq!(launches[2].flag("--resume"), Some("s-1"));
    assert_eq!(launches[2].flag("--permission-mode"), Some("dontAsk"));
    assert_eq!(
        launches[2].flag("--allowedTools"),
        Some(format!("mcp__{SERVER_NAME}__*").as_str())
    );
}
