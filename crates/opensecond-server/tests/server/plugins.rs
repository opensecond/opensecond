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
    assert_eq!(page.plugins.len(), 13);
    for (id, prefix) in [
        ("focus", "/api/plugins/focus"),
        ("briefings", "/api/plugins/briefings"),
        ("memory", "/api/plugins/memory"),
        ("health", "/api/plugins/health"),
        ("dark", "/api/plugins/dark"),
        ("perceive", "/api/plugins/perceive"),
        ("jisr", "/api/plugins/jisr"),
        ("beliefs", "/api/plugins/beliefs"),
        ("wake", "/api/plugins/wake"),
        ("compact", "/api/plugins/compact"),
        ("onboarding", "/api/onboarding"),
        ("calendar", "/api/calendar"),
        ("voice", "/api/voice"),
    ] {
        let plugin = page.plugins.iter().find(|p| p.id == id).unwrap();
        assert!(plugin.enabled, "{id} should be enabled");
        assert_eq!(plugin.route_prefix.as_deref(), Some(prefix), "{id}");
        assert_eq!(plugin.health.status, PluginHealthStatus::Healthy, "{id}");
    }
}
