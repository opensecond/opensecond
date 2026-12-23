//! Built-in Live Screen microkernel plugin (`opensecond-plugin-screen`).
//!
//! Owns live-screen sessions, single-use `HMAC-SHA256` viewer tokens, `Selkies` signaling
//! validation, human-owner takeover arbitration, and `/api/screen/sessions/*` routes.

pub mod host;
mod routes;
pub mod service;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, OpenSecondPlugin, PluginContext, PluginError, PluginHealth,
    PluginManifest, PluginRouter, PluginSlotKind, UiSlotDecl,
};

pub use crate::host::{
    NoScreenVmBridge, NoStateChangeNotifier, ScreenVmBridge, StateChangeNotifier,
};
pub use crate::service::{LiveScreenError, LiveScreenService};

/// Canonical plugin identifier for Live Screen.
pub const SCREEN_PLUGIN_ID: &str = "screen";

const CAPABILITIES: &[Capability] = &[Capability::RegisterRoutes];

const HOOKS: &[HookKind] = &[];

const UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("live-screen"),
    title: Cow::Borrowed("Live Screen"),
    description: Some(Cow::Borrowed(
        "Live-screen sessions, single-use viewer tokens, signaling, and owner takeover.",
    )),
    route: Some(Cow::Borrowed("/api/screen/sessions")),
    priority: 87,
}];

/// Static microkernel manifest declared by [`ScreenPlugin`].
pub const SCREEN_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(SCREEN_PLUGIN_ID),
    name: Cow::Borrowed("Live Screen"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Live-screen sessions, single-use viewer tokens, Selkies signaling, and owner takeover.",
    ),
    capabilities: Cow::Borrowed(CAPABILITIES),
    hooks: Cow::Borrowed(HOOKS),
    migrations: Cow::Borrowed(&[]),
    ui_slots: Cow::Borrowed(UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

#[derive(Debug, Default)]
struct PluginInner {
    initialized: AtomicBool,
    service: OnceLock<LiveScreenService>,
}

/// Shared handle passed into `/api/screen/sessions/*` routes.
#[derive(Clone, Debug, Default)]
pub(crate) struct ScreenPluginState {
    inner: Arc<PluginInner>,
}

impl ScreenPluginState {
    fn bind_service(&self, service: LiveScreenService) {
        drop(self.inner.service.set(service));
    }

    pub(crate) fn service(&self) -> Option<&LiveScreenService> {
        self.inner.service.get()
    }

    fn mark_initialized(&self) {
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn is_initialized(&self) -> bool {
        self.inner.initialized.load(Ordering::Acquire)
    }

    fn is_bound(&self) -> bool {
        self.inner.service.get().is_some()
    }
}

/// Built-in OpenSecond microkernel plugin owning `/api/screen/sessions/*`.
#[derive(Clone, Debug, Default)]
pub struct ScreenPlugin {
    state: ScreenPluginState,
}

impl ScreenPlugin {
    /// Creates an unbound [`ScreenPlugin`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the kernel-backed [`LiveScreenService`] used by `/api/screen/sessions/*`.
    pub fn bind_service(&self, service: LiveScreenService) {
        self.state.bind_service(service);
    }

    /// Returns the bound [`LiveScreenService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&LiveScreenService> {
        self.state.service()
    }
}

impl OpenSecondPlugin for ScreenPlugin {
    fn manifest(&self) -> &PluginManifest {
        &SCREEN_MANIFEST
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        self.state.mark_initialized();
        Box::pin(async { Ok(()) })
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/screen")
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.state.clone()))
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        let ready = self.state.is_initialized() && self.state.is_bound();
        Box::pin(async move {
            if ready {
                PluginHealth::healthy()
            } else {
                PluginHealth::degraded(
                    "Live Screen plugin waiting for initialization and service binding.",
                )
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use opensecond_plugin_sdk::{PluginHealthStatus, is_valid_plugin_id};

    use super::*;

    #[test]
    fn manifest_and_routes_follow_contract() {
        let plugin = ScreenPlugin::new();
        assert!(is_valid_plugin_id(&plugin.manifest().id));
        assert_eq!(plugin.manifest().id, SCREEN_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some("/api/screen"));
        assert!(plugin.manifest().default_enabled);

        let doc = plugin
            .register_routes(PluginRouter::new())
            .into_inner()
            .into_openapi();
        assert_eq!(doc.paths.paths.len(), 5);
        for path in [
            "/api/screen/sessions",
            "/api/screen/sessions/{id}",
            "/api/screen/sessions/{id}/signal",
            "/api/screen/sessions/{id}/takeover",
            "/api/screen/sessions/{id}/handback",
        ] {
            assert!(doc.paths.paths.contains_key(path), "missing route {path}");
        }
    }

    #[tokio::test]
    async fn health_is_degraded_until_initialized_and_bound() {
        let plugin = ScreenPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);
    }
}
