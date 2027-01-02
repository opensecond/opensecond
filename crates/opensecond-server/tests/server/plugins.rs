//! `GET /api/plugins` and `PATCH /api/plugins/builtin/{id}` HTTP route coverage, live toggle,
//! and minimal fresh-install vs upgrade preservation checks.

use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginsPage, UpdateBuiltinPluginResponse};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::{DEFAULT_ESSENTIAL_PLUGIN_IDS, PluginDefaultPolicy};
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn plugins_route_lists_registered_plugins_and_requires_sign_in() {
    let app = TestApp::new().await;
    assert_eq!(app.call(Call::get(paths::PLUGINS)).await.status, 401);

    let session = app.sign_in().await;
    let reply = app.call(Call::get(paths::PLUGINS).token(&session)).await;
    assert_eq!(reply.status, 200);
    let page: PluginsPage = reply.read_as();
    assert_eq!(page.plugins.len(), 27);
    for (id, prefix) in [
        ("focus", Some("/api/plugins/focus")),
        ("briefings", Some("/api/plugins/briefings")),
        ("memory", Some("/api/plugins/memory")),
        ("health", Some("/api/plugins/health")),
        ("dark", Some("/api/plugins/dark")),
        ("perceive", Some("/api/plugins/perceive")),
        ("jisr", Some("/api/plugins/jisr")),
        ("beliefs", Some("/api/plugins/beliefs")),
        ("wake", Some("/api/plugins/wake")),
        ("compact", Some("/api/plugins/compact")),
        ("ops", Some("/api/plugins/ops")),
        ("onboarding", Some("/api/onboarding")),
        ("calendar", Some("/api/calendar")),
        ("voice", Some("/api/voice")),
        ("routines", None),
        ("notes", Some("/api/notes")),
        ("family", Some("/family")),
        ("theme", Some("/api/theme")),
        ("calls", Some("/api/calls")),
        ("hands", Some("/api/browser")),
        ("messaging", Some("/api/whatsapp")),
        ("lab", Some("/api/lab")),
        ("connections", Some("/api/connections")),
        ("provisioning", Some("/api/provisioning")),
        ("screen", Some("/api/screen")),
        ("tasks", Some("/api/tasks")),
    ] {
        let plugin = page.plugins.iter().find(|p| p.id == id).unwrap();
        assert!(plugin.enabled, "{id} should be enabled");
        assert_eq!(plugin.route_prefix.as_deref(), prefix, "{id}");
        assert_eq!(plugin.health.status, PluginHealthStatus::Healthy, "{id}");
    }
    let jobq = page.plugins.iter().find(|p| p.id == "jobq").unwrap();
    assert!(!jobq.enabled, "jobq should default to disabled");
    assert_eq!(jobq.route_prefix, None);
    assert_eq!(jobq.health.status, PluginHealthStatus::Disabled);
}

#[tokio::test]
pub(crate) async fn builtin_plugin_toggle_gates_routes_and_validates_requests() {
    let app = TestApp::new().await;
    let tasks_toggle = paths::builtin_plugin("tasks");

    // 401 when unauthenticated.
    assert_eq!(
        app.call(Call::patch(&tasks_toggle).json(&json!({ "enabled": false })))
            .await
            .status,
        401
    );

    let session = app.sign_in().await;

    // 400 on malformed JSON body.
    assert_eq!(
        app.call(Call::patch(&tasks_toggle).token(&session).raw("{not-json"))
            .await
            .status,
        400
    );

    // 404 on unknown built-in extension id.
    let missing_toggle = paths::builtin_plugin("does-not-exist");
    assert_eq!(
        app.call(
            Call::patch(&missing_toggle)
                .token(&session)
                .json(&json!({ "enabled": true })),
        )
        .await
        .status,
        404
    );

    // Tasks route works while enabled.
    assert_eq!(
        app.call(Call::get("/api/tasks").token(&session))
            .await
            .status,
        200
    );

    // 200 disable live -> /api/tasks immediately returns 404 without restarting the server.
    let disabled_reply = app
        .call(
            Call::patch(&tasks_toggle)
                .token(&session)
                .json(&json!({ "enabled": false })),
        )
        .await;
    assert_eq!(disabled_reply.status, 200);
    let disabled_body: UpdateBuiltinPluginResponse = disabled_reply.read_as();
    assert_eq!(disabled_body.plugin.id, "tasks");
    assert!(!disabled_body.plugin.enabled);
    assert_eq!(disabled_body.plugin.route_prefix, None);
    assert_eq!(
        disabled_body.plugin.health.status,
        PluginHealthStatus::Disabled
    );
    assert_eq!(disabled_body.plugins.len(), 27);

    assert_eq!(
        app.send(Call::get("/api/tasks").token(&session).request())
            .await
            .status(),
        404
    );

    // 200 re-enable live -> /api/tasks immediately returns 200 again.
    let enabled_reply = app
        .call(
            Call::patch(&tasks_toggle)
                .token(&session)
                .json(&json!({ "enabled": true })),
        )
        .await;
    assert_eq!(enabled_reply.status, 200);
    let enabled_body: UpdateBuiltinPluginResponse = enabled_reply.read_as();
    assert!(enabled_body.plugin.enabled);
    assert_eq!(
        enabled_body.plugin.route_prefix.as_deref(),
        Some("/api/tasks")
    );
    assert_eq!(
        enabled_body.plugin.health.status,
        PluginHealthStatus::Healthy
    );
    assert_eq!(
        app.call(Call::get("/api/tasks").token(&session))
            .await
            .status,
        200
    );
}

#[tokio::test]
pub(crate) async fn minimal_fresh_install_starts_clean_and_hot_enables_tasks() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |mut deps, _| {
        deps.plugin_default_policy = PluginDefaultPolicy::MinimalFreshInstall;
        deps
    })
    .await;
    let session = app.sign_in().await;

    let reply = app.call(Call::get(paths::PLUGINS).token(&session)).await;
    assert_eq!(reply.status, 200);
    let page: PluginsPage = reply.read_as();
    assert_eq!(page.plugins.len(), 27);

    let enabled_ids: Vec<&str> = page
        .plugins
        .iter()
        .filter(|p| p.enabled)
        .map(|p| p.id.as_str())
        .collect();
    for essential in DEFAULT_ESSENTIAL_PLUGIN_IDS {
        assert!(
            enabled_ids.contains(essential),
            "essential plugin '{essential}' should start enabled on fresh install"
        );
    }
    assert_eq!(
        enabled_ids.len(),
        DEFAULT_ESSENTIAL_PLUGIN_IDS.len(),
        "only the 4 essential plugins should start enabled on fresh install, got: {enabled_ids:?}"
    );

    // Optional extension route starts 404 on fresh install.
    assert_eq!(
        app.send(Call::get("/api/tasks").token(&session).request())
            .await
            .status(),
        404
    );

    // Hot-enabling Tasks lazily runs its migrations/init and immediately serves 200.
    let tasks_toggle = paths::builtin_plugin("tasks");
    let enable_reply = app
        .call(
            Call::patch(&tasks_toggle)
                .token(&session)
                .json(&json!({ "enabled": true })),
        )
        .await;
    assert_eq!(enable_reply.status, 200);
    assert_eq!(
        app.call(Call::get("/api/tasks").token(&session))
            .await
            .status,
        200
    );
}

#[tokio::test]
pub(crate) async fn minimal_fresh_install_preserves_existing_workspace_on_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let db_url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("upgrade.db")).unwrap();

    // Simulate an existing database with prior rooms/plugin_migrations (pre-minimal-defaults).
    {
        let db = opensecond_db::Database::connect(&db_url).await.unwrap();
        let clock = std::sync::Arc::new(opensecond_core::SystemClock);
        let legacy_registry = opensecond_server::plugins::PluginRegistry::new(
            db,
            opensecond_server::services::live::LiveHub::default(),
            clock,
            opensecond_server::plugins::builtin_plugins(),
        );
        legacy_registry.boot().await.unwrap();
    }

    // Reopen under MinimalFreshInstall (upgrade path): every existing plugin stays enabled!
    {
        let db = opensecond_db::Database::connect(&db_url).await.unwrap();
        let clock = std::sync::Arc::new(opensecond_core::SystemClock);
        let upgraded = opensecond_server::plugins::PluginRegistry::new(
            db,
            opensecond_server::services::live::LiveHub::default(),
            clock,
            opensecond_server::plugins::builtin_plugins(),
        )
        .with_default_policy(PluginDefaultPolicy::MinimalFreshInstall);
        upgraded.boot().await.unwrap();
        let listed = upgraded.list().await;
        assert_eq!(listed.len(), 27);
        assert!(
            listed.iter().filter(|p| p.id != "jobq").all(|p| p.enabled),
            "existing workspace upgrade must keep all previously active extensions enabled"
        );
        assert!(
            !listed.iter().find(|p| p.id == "jobq").unwrap().enabled,
            "opt-in extensions (default_enabled: false) stay disabled across upgrade"
        );
    }
}
