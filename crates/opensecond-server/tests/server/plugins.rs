//! `GET /api/plugins` HTTP route coverage and auth checks.

use opensecond_api::paths;
use opensecond_api::plugins::{PluginHealthStatus, PluginsPage};

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn plugins_route_lists_registered_plugins_and_requires_sign_in() {
    let app = TestApp::new().await;
    assert_eq!(app.call(Call::get(paths::PLUGINS)).await.status, 401);

    let session = app.sign_in().await;
    let reply = app.call(Call::get(paths::PLUGINS).token(&session)).await;
    assert_eq!(reply.status, 200);
    let page: PluginsPage = reply.read_as();
    assert_eq!(page.plugins.len(), 26);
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
        ("workspace-transfer", Some("/api/workspace")),
        ("provisioning", Some("/api/provisioning")),
        ("screen", Some("/api/screen")),
    ] {
        let plugin = page.plugins.iter().find(|p| p.id == id).unwrap();
        assert!(plugin.enabled, "{id} should be enabled");
        assert_eq!(plugin.route_prefix.as_deref(), prefix, "{id}");
        assert_eq!(plugin.health.status, PluginHealthStatus::Healthy, "{id}");
    }
}
