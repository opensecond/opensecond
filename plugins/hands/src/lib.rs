//! Built-in Browser & Desktop Hands Automation microkernel plugin (`opensecond-plugin-hands`).
//!
//! Owns the server's headless/live browser (`GET /api/browser/session`,
//! `GET /api/browser/frame.jpg`, `POST /api/browser/input`, `POST /api/browser/upload`), paired
//! Chrome profiles and extension relay (`POST /api/chrome`, `GET /api/chrome/discovered`,
//! `GET /api/chrome/ws`, `GET /chrome/pair`, `GET /chrome/pair/status`, extension zips), the Mac
//! helper integration (`GET /api/mac`, `POST /api/mac/lock`), and all 25 `browser_*`,
//! `chrome_pair`, and `mac_*` MCP tools.

pub mod browser;
pub mod chrome;
pub mod hands;
pub mod host;
mod http;
pub mod mac;

mod routes;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, MigrationMeta, OpenSecondPlugin, PluginContext, PluginError,
    PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    PluginToolRegistrar, UiSlotDecl,
};

pub use crate::browser::{BrowserParts, BrowserService};
pub use crate::chrome::{
    ChromeParts, ChromeProfileDiscoverer, ChromeService, LocalChromeDiscoverer,
};
pub use crate::hands::{HandsArgs, HandsService};
pub use crate::host::{
    BrowserGateControl, ChromeProfileAbout, ChromeProfileRecord, ChromeProfileStore, HandsNotifier,
    HandsSettingsStorage, HandsStorageError, HandsTelemetryStore, MemoryChromeStore,
    MemoryHandsSettings, NoBrowserGateControl, NoHandsNotifier, NoRemoteChromeDiscovery,
    RemoteChromeDiscoveryPort,
};
pub use crate::mac::{HttpMacHelper, MacHelper, MacService, MacSetupError, NoMacHelper};

/// Canonical plugin identifier for Browser & Desktop Hands Automation.
pub const HANDS_PLUGIN_ID: &str = "hands";

const HANDS_CAPABILITIES: &[Capability] = &[
    Capability::RegisterRoutes,
    Capability::RegisterTools,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const HANDS_HOOKS: &[HookKind] = &[];

const HANDS_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("hands_tables"),
}];

const HANDS_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("hands-settings"),
    title: Cow::Borrowed("Browser & Mac Hands"),
    description: Some(Cow::Borrowed(
        "Live browser automation, paired Chrome profiles, and Mac helper integration.",
    )),
    route: Some(Cow::Borrowed("/api/browser")),
    priority: 55,
}];

/// Static microkernel manifest declared by [`HandsPlugin`].
pub const HANDS_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(HANDS_PLUGIN_ID),
    name: Cow::Borrowed("Browser & Desktop Hands"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "CDP/desk browser automation, Chrome profile discovery and extension relay, Mac helper \
         integration, and browser_*/chrome_pair/mac_* tools.",
    ),
    capabilities: Cow::Borrowed(HANDS_CAPABILITIES),
    hooks: Cow::Borrowed(HANDS_HOOKS),
    migrations: Cow::Borrowed(HANDS_MIGRATIONS),
    ui_slots: Cow::Borrowed(HANDS_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_hands_tables.sql");

#[derive(Debug, Default)]
struct HandsPluginInner {
    initialized: AtomicBool,
    browser: OnceLock<BrowserService>,
    chrome: OnceLock<ChromeService>,
    hands: OnceLock<HandsService>,
    mac: OnceLock<MacService>,
    remote_discovery: OnceLock<Arc<dyn RemoteChromeDiscoveryPort>>,
    gate_control: OnceLock<Arc<dyn BrowserGateControl>>,
    telemetry: OnceLock<HandsTelemetryStore>,
}

/// Shared handle passed into hands routes and tools; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct HandsPluginState {
    inner: Arc<HandsPluginInner>,
}

impl HandsPluginState {
    pub(crate) fn browser(&self) -> Option<BrowserService> {
        self.inner.browser.get().cloned()
    }

    pub(crate) fn browser_ref(&self) -> Option<&BrowserService> {
        self.inner.browser.get()
    }

    pub(crate) fn chrome(&self) -> Option<ChromeService> {
        self.inner.chrome.get().cloned()
    }

    pub(crate) fn chrome_ref(&self) -> Option<&ChromeService> {
        self.inner.chrome.get()
    }

    pub(crate) fn hands(&self) -> Option<HandsService> {
        self.inner.hands.get().cloned()
    }

    pub(crate) fn hands_ref(&self) -> Option<&HandsService> {
        self.inner.hands.get()
    }

    pub(crate) fn mac(&self) -> Option<MacService> {
        self.inner.mac.get().cloned()
    }

    pub(crate) fn mac_ref(&self) -> Option<&MacService> {
        self.inner.mac.get()
    }

    pub(crate) fn remote_discovery(&self) -> Arc<dyn RemoteChromeDiscoveryPort> {
        self.inner
            .remote_discovery
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(NoRemoteChromeDiscovery))
    }

    pub(crate) fn gate_control(&self) -> Arc<dyn BrowserGateControl> {
        self.inner
            .gate_control
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(NoBrowserGateControl))
    }

    fn bind_services(
        &self,
        browser: BrowserService,
        chrome: ChromeService,
        hands: HandsService,
        mac: MacService,
        remote_discovery: Arc<dyn RemoteChromeDiscoveryPort>,
        gate_control: Arc<dyn BrowserGateControl>,
    ) {
        drop(self.inner.browser.set(browser));
        drop(self.inner.chrome.set(chrome));
        drop(self.inner.hands.set(hands));
        drop(self.inner.mac.set(mac));
        drop(self.inner.remote_discovery.set(remote_discovery));
        drop(self.inner.gate_control.set(gate_control));
    }

    fn init(&self, ctx: &PluginContext) {
        if let Ok(store) = ctx.plugin_store() {
            drop(
                self.inner
                    .telemetry
                    .set(HandsTelemetryStore::new(store.clone())),
            );
        }
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn is_initialized(&self) -> bool {
        self.inner.initialized.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn telemetry(&self) -> Option<HandsTelemetryStore> {
        self.inner.telemetry.get().cloned()
    }
}

/// Built-in Browser & Desktop Hands plugin registered into `PluginRegistry`.
#[derive(Clone, Debug, Default)]
pub struct HandsPlugin {
    state: HandsPluginState,
}

impl HandsPlugin {
    /// Creates a new Hands plugin instance awaiting `bind_services`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds browser, Chrome, hands, Mac, remote discovery, and gate control services.
    pub fn bind_services(
        &self,
        browser: BrowserService,
        chrome: ChromeService,
        hands: HandsService,
        mac: MacService,
        remote_discovery: Arc<dyn RemoteChromeDiscoveryPort>,
        gate_control: Arc<dyn BrowserGateControl>,
    ) {
        self.state
            .bind_services(browser, chrome, hands, mac, remote_discovery, gate_control);
    }

    /// Returns the bound [`BrowserService`], if available.
    #[must_use]
    pub fn browser(&self) -> Option<&BrowserService> {
        self.state.browser_ref()
    }

    /// Returns the bound [`ChromeService`], if available.
    #[must_use]
    pub fn chrome(&self) -> Option<&ChromeService> {
        self.state.chrome_ref()
    }

    /// Returns the bound [`HandsService`], if available.
    #[must_use]
    pub fn hands(&self) -> Option<&HandsService> {
        self.state.hands_ref()
    }

    /// Returns the bound [`MacService`], if available.
    #[must_use]
    pub fn mac(&self) -> Option<&MacService> {
        self.state.mac_ref()
    }
}

impl OpenSecondPlugin for HandsPlugin {
    fn manifest(&self) -> &PluginManifest {
        &HANDS_MANIFEST
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration {
            version: 1,
            name: "hands_tables".to_owned(),
            sql: MIGRATION_0001.to_owned(),
        }]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.state.init(ctx);
            Ok(())
        })
    }

    fn register_tools(&self, registrar: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registrar, &self.state)
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.state.clone()))
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/browser")
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move {
            if self.state.is_initialized() {
                PluginHealth::healthy()
            } else {
                PluginHealth::degraded("hands plugin not yet initialized")
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use jiff::tz::TimeZone;
    use opensecond_core::ManualClock;
    use opensecond_plugin_sdk::{
        PluginHealthStatus, PluginStorageBackend, PluginStoreHandle, SqlParam, SqlRow, ToolScope,
        is_valid_plugin_id,
    };
    use serde_json::Value;

    use super::*;

    #[derive(Debug, Default)]
    struct MockStore {
        rows: Mutex<Vec<String>>,
    }

    impl PluginStorageBackend for MockStore {
        fn plugin_id(&self) -> &str {
            HANDS_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "PluginStorageBackend trait signature ties return lifetime to &self"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_hands_"
        }

        fn execute<'a>(
            &'a self,
            sql: &'a str,
            params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<u64, PluginError>> {
            Box::pin(async move {
                if sql.starts_with("INSERT")
                    && let Some(SqlParam::Text(id)) = params.first()
                {
                    self.rows.lock().unwrap().push(id.clone());
                }
                Ok(1)
            })
        }

        fn query<'a>(
            &'a self,
            sql: &'a str,
            _params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<Vec<SqlRow>, PluginError>> {
            Box::pin(async move {
                let rows = self.rows.lock().unwrap();
                if sql.contains("COUNT(*)") {
                    return Ok(vec![
                        [(
                            "cnt".to_owned(),
                            Value::from(i64::try_from(rows.len()).unwrap_or(0)),
                        )]
                        .into_iter()
                        .collect(),
                    ]);
                }
                Ok(Vec::new())
            })
        }

        fn get_setting<'a>(
            &'a self,
            _key: &'a str,
        ) -> BoxFuture<'a, Result<Option<Value>, PluginError>> {
            Box::pin(async { Ok(None) })
        }

        fn set_setting<'a>(
            &'a self,
            _key: &'a str,
            _value: Value,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }

        fn delete_setting<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[test]
    fn manifest_migrations_routes_and_25_tools_follow_rules() {
        let plugin = HandsPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, HANDS_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some("/api/browser"));
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_hands_events"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));

        let doc = plugin
            .register_routes(PluginRouter::new())
            .into_inner()
            .into_openapi();
        assert_eq!(doc.paths.paths.len(), 13);

        let mut registrar = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut registrar).unwrap();
        let tools = registrar.into_tools();
        assert_eq!(tools.len(), 25);
        for entry in &tools {
            assert_eq!(entry.scopes, vec![ToolScope::Room, ToolScope::Worker]);
            let schema = entry.tool.input_schema();
            assert_eq!(schema["type"], "object", "{}", entry.tool.name());
            assert!(schema["properties"].is_object(), "{}", entry.tool.name());
        }
    }

    #[tokio::test]
    async fn init_and_telemetry_transition_health_to_healthy() {
        let plugin = HandsPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let now = "2026-10-31T10:00:00Z".parse().unwrap();
        let store = Arc::new(MockStore::default());
        let ctx = PluginContext::builder(HANDS_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(now)))
            .with_time_zone(TimeZone::UTC)
            .with_plugin_store(PluginStoreHandle::new(store))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let telemetry = plugin.state.telemetry().unwrap();
        telemetry
            .record("evt-1".to_owned(), "browser", "open", None, now)
            .await
            .unwrap();
        assert_eq!(telemetry.count().await.unwrap(), 1);
    }
}
