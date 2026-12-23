//! Built-in OpenSecond microkernel plugin (`ADR 0042` Phase 2d) wrapping zero-I/O
//! [`opensecond_perceive`] with decoupled `perceive-1.7b` `v2` manifest and
//! `calibration.json` loading, streaming `SHA-256` verification, and clean [`PerceiveBackend`]
//! seams for local `llama-server` and `Hosted Perceive` endpoints.

pub mod backend;
pub mod dto;
mod focus_feed;
mod ground_feed;
mod hooks;
pub mod lab;
pub mod manifest;
pub mod protocol;
mod routes;
mod service;
mod store;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnContextHook, Capability, HookKind, HookRegistrar, MigrationMeta,
    OpenSecondPlugin, PluginContext, PluginError, PluginHealth, PluginManifest, PluginMigration,
    PluginRouter, PluginSlotKind, PluginToolRegistrar, UiSlotDecl,
};

pub use crate::backend::{PerceiveBackend, PerceiveBootstrapConfig};
pub use crate::focus_feed::{PerceiveFocusFeed, PerceiveFocusSignal, PerceiveFocusVerdict};
pub use crate::ground_feed::PerceiveGroundFeed;
use crate::hooks::PerceiveHooks;
use crate::service::PerceiveService;

/// Canonical plugin identifier for Perceive (`plugin_perceive_*` tables,
/// `/api/plugins/perceive/*` routes).
pub const PERCEIVE_PLUGIN_ID: &str = "perceive";

const PERCEIVE_CAPABILITIES: &[Capability] = &[
    Capability::ReadTurns,
    Capability::InjectTurnContext,
    Capability::ObserveTurns,
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const PERCEIVE_HOOKS: &[HookKind] = &[HookKind::BeforeTurnContext, HookKind::AfterTurn];

const PERCEIVE_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("perceive_tables"),
}];

const PERCEIVE_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("perceive-settings"),
    title: Cow::Borrowed("Perceive"),
    description: Some(Cow::Borrowed(
        "Calibrated dual-track conversational perception (perceive-1.7b v2 manifest, Local \
         llama-server or Hosted Perceive).",
    )),
    route: Some(Cow::Borrowed("/api/plugins/perceive/summary")),
    priority: 55,
}];

const PERCEIVE_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"backend":{"type":"string","enum":["disabled","local_llama_cpp","hosted_http"],"default":"disabled"},"injectTurnContext":{"type":"boolean","default":true},"observeTurns":{"type":"boolean","default":true},"modelId":{"type":"string","default":"perceive-1.7b"},"modelVersion":{"type":"string","default":"v2"},"localEndpointUrl":{"type":"string"},"hostedEndpointUrl":{"type":"string"},"apiKeyEnv":{"type":"string"},"modelPath":{"type":"string"},"expectedSha256":{"type":"string"},"manifestPath":{"type":"string"},"calibrationPath":{"type":"string"}}}"#;

/// Static microkernel manifest declared by [`PerceivePlugin`].
pub const PERCEIVE_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(PERCEIVE_PLUGIN_ID),
    name: Cow::Borrowed("Perceive"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Calibrated dual-track conversational perception wrapping opensecond-perceive with \
                  v2 manifest/calibration loading and Local/Hosted backend seams.",
    ),
    capabilities: Cow::Borrowed(PERCEIVE_CAPABILITIES),
    hooks: Cow::Borrowed(PERCEIVE_HOOKS),
    migrations: Cow::Borrowed(PERCEIVE_MIGRATIONS),
    ui_slots: Cow::Borrowed(PERCEIVE_UI_SLOTS),
    settings_schema: Some(Cow::Borrowed(PERCEIVE_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_perceive_tables.sql");

/// Built-in OpenSecond microkernel plugin wrapping [`opensecond_perceive`].
#[derive(Clone, Debug, Default)]
pub struct PerceivePlugin {
    service: PerceiveService,
}

impl PerceivePlugin {
    /// Creates a new uninitialized [`PerceivePlugin`] configured disabled-by-default (fail-open).
    #[must_use]
    pub fn new() -> Self {
        Self {
            service: PerceiveService::new(),
        }
    }

    /// Creates a [`PerceivePlugin`] pre-bound to an explicit [`PerceiveBackend`] implementation.
    #[must_use]
    pub fn with_backend(backend: Arc<dyn PerceiveBackend>) -> Self {
        Self {
            service: PerceiveService::with_custom_backend(Some(backend)),
        }
    }

    /// Creates a [`PerceivePlugin`] seeded with explicit [`PerceiveBootstrapConfig`] defaults
    /// (applied when no persisted settings exist yet in `plugin:perceive:*`).
    #[must_use]
    pub fn with_bootstrap(bootstrap: PerceiveBootstrapConfig) -> Self {
        Self {
            service: PerceiveService::with_bootstrap(bootstrap),
        }
    }

    /// Read handle on the calibrated Focus cues Perceive lifts from every observed turn, for
    /// the host to hand to the Focus plugin.
    #[must_use]
    pub fn focus_feed(&self) -> PerceiveFocusFeed {
        PerceiveFocusFeed::new(self.service.clone())
    }

    /// Read handle on the grounding packets (mentions, keys, accepted claims) Perceive lifts
    /// from every observed turn, for the host to hand to a grounding plugin.
    #[must_use]
    pub fn ground_feed(&self) -> PerceiveGroundFeed {
        PerceiveGroundFeed::new(self.service.clone())
    }

    /// Read handle on the grounding packets registered under a named downstream consumer plugin
    /// (for example `"beliefs"` or `"memory"`).
    #[must_use]
    pub fn ground_feed_for(&self, consumer: &str) -> PerceiveGroundFeed {
        self.service.register_ground_consumer(consumer);
        PerceiveGroundFeed::new(self.service.clone())
    }

    /// Replaces or clears the runtime [`PerceiveBackend`] override.
    pub fn set_backend_override(&self, backend: Option<Arc<dyn PerceiveBackend>>) {
        self.service.set_backend_override(backend);
    }
}

impl OpenSecondPlugin for PerceivePlugin {
    fn manifest(&self) -> &PluginManifest {
        &PERCEIVE_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "perceive_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx).await })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registry, &self.service)
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.service.clone()))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(PerceiveHooks::new(self.service.clone()));
        hooks.on_before_turn_context(Arc::clone(&handler) as Arc<dyn BeforeTurnContextHook>)?;
        hooks.on_after_turn(handler as Arc<dyn AfterTurnHook>)?;
        Ok(())
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move { self.service.health() })
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use opensecond_plugin_sdk::{PluginHealthStatus, is_valid_plugin_id};

    use super::*;

    #[test]
    fn manifest_declares_expected_capabilities_hooks_and_slots() {
        let plugin = PerceivePlugin::new();
        let manifest = plugin.manifest();
        assert_eq!(manifest.id, "perceive");
        assert!(is_valid_plugin_id(&manifest.id));
        assert!(manifest.default_enabled);
        assert_eq!(manifest.capabilities.len(), 7);
        assert_eq!(manifest.hooks.len(), 2);
        assert_eq!(manifest.ui_slots.len(), 1);
        assert_eq!(manifest.ui_slots[0].slot_id, "perceive-settings");
        assert_eq!(plugin.migrations().len(), 1);
    }

    #[tokio::test]
    async fn uninitialized_health_is_degraded_until_init_runs() {
        let plugin = PerceivePlugin::new();
        let health = plugin.health().await;
        assert_eq!(health.status, PluginHealthStatus::Degraded);
    }

    #[test]
    fn migrations_target_only_plugin_perceive_tables() {
        assert!(MIGRATION_0001.contains("plugin_perceive_snapshots"));
        assert!(MIGRATION_0001.contains("plugin_perceive_decisions"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));
    }
}
