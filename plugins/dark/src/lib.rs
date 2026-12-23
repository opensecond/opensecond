//! Built-in Dark Room microkernel plugin (`ADR 0042` Phase 2c) owning off-the-record
//! orchestration, local-first routing policy, streaming chat models, `GET/POST/DELETE /api/dark`,
//! and non-sensitive isolation diagnostics with strictly zero MCP tools and zero turn/memory hooks.

pub mod chat_model;
pub mod dto;
pub mod host;
pub mod orchestration;
pub mod room;
mod routes;
mod service;
mod store;

use std::any::Any;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_core::Clock;
use opensecond_plugin_sdk::{
    Capability, HookKind, MigrationMeta, OpenSecondPlugin, PluginContext, PluginError,
    PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind, UiSlotDecl,
};
use tokio_util::sync::CancellationToken;

use crate::dto::DarkConfigView;
pub use crate::host::{DarkLineRecord, DarkLineStore, DarkStoreError, DarkStoreOpener};
pub use crate::room::{DarkError, DarkModels, DarkService};
use crate::service::DarkPluginService;

/// Canonical plugin identifier for Dark Room (`plugin_dark_*` tables, `/api/plugins/dark/*` routes).
pub const DARK_PLUGIN_ID: &str = "dark";

const DARK_CAPABILITIES: &[Capability] = &[
    Capability::ReadDarkStatus,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const DARK_HOOKS: &[HookKind] = &[];

const DARK_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("dark_tables"),
}];

const DARK_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("dark-settings"),
    title: Cow::Borrowed("Dark Room"),
    description: Some(Cow::Borrowed(
        "Off-the-record isolation guarantees and local-first model routing policy.",
    )),
    route: Some(Cow::Borrowed("/api/plugins/dark/summary")),
    priority: 50,
}];

const DARK_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"preferLocal":{"type":"boolean","default":true},"allowCloudFallback":{"type":"boolean","default":true},"localTemperature":{"type":"number","minimum":0.0,"maximum":2.0,"default":0.1},"localTopK":{"type":"integer","minimum":1,"maximum":200,"default":50},"localRepeatPenalty":{"type":"number","minimum":0.5,"maximum":2.0,"default":1.05},"localMaxTokens":{"type":"integer","minimum":256,"maximum":32768,"default":8192}}}"#;

/// Static microkernel manifest declared by [`DarkPlugin`].
pub const DARK_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(DARK_PLUGIN_ID),
    name: Cow::Borrowed("Dark Room"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Off-the-record private model chat kept in an isolated database with zero \
                  assistant tools and zero turn hooks.",
    ),
    capabilities: Cow::Borrowed(DARK_CAPABILITIES),
    hooks: Cow::Borrowed(DARK_HOOKS),
    migrations: Cow::Borrowed(DARK_MIGRATIONS),
    ui_slots: Cow::Borrowed(DARK_UI_SLOTS),
    settings_schema: Some(Cow::Borrowed(DARK_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_dark_tables.sql");

/// Built-in OpenSecond microkernel plugin owning Dark Room orchestration, routing policy, and
/// off-the-record chat execution.
#[derive(Clone, Debug, Default)]
pub struct DarkPlugin {
    service: DarkPluginService,
    room: Arc<OnceLock<DarkService>>,
}

impl DarkPlugin {
    /// Creates a new uninitialized [`DarkPlugin`] ready for [`OpenSecondPlugin`] boot.
    #[must_use]
    pub fn new() -> Self {
        Self {
            service: DarkPluginService::new(),
            room: Arc::new(OnceLock::new()),
        }
    }

    /// Constructs and binds a [`DarkService`] wired directly to this plugin's policy service.
    #[must_use]
    pub fn build_service(
        &self,
        opener: Arc<dyn DarkStoreOpener>,
        clock: Arc<dyn Clock>,
        models: DarkModels,
        stopping: CancellationToken,
    ) -> DarkService {
        let room = DarkService::with_policy(opener, clock, models, stopping, self.service.clone());
        drop(self.room.set(room.clone()));
        room
    }

    /// Binds an externally constructed [`DarkService`].
    pub fn bind_service(&self, room: DarkService) {
        drop(self.room.set(room));
    }

    /// Returns the bound [`DarkService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&DarkService> {
        self.room.get()
    }

    /// Returns `true` after [`OpenSecondPlugin::init`] has succeeded.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.service.is_initialized()
    }

    /// Returns the live local-first routing and sampling policy snapshot.
    #[must_use]
    pub fn config_snapshot(&self) -> DarkConfigView {
        self.service.config_snapshot()
    }

    /// Increments the in-memory local reply counter (zero DB writes, zero logs, zero SSE).
    pub fn record_local_reply(&self) {
        self.service.record_local_reply();
    }

    /// Increments the in-memory cloud fallback counter (zero DB writes, zero logs, zero SSE).
    pub fn record_cloud_fallback(&self) {
        self.service.record_cloud_fallback();
    }

    /// Increments the in-memory clear counter (zero DB writes, zero logs, zero SSE).
    pub fn record_clear(&self) {
        self.service.record_clear();
    }
}

impl OpenSecondPlugin for DarkPlugin {
    fn manifest(&self) -> &PluginManifest {
        &DARK_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "dark_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx).await })
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/plugins/dark")
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router
            .nest(
                "/api/plugins/dark",
                routes::plugin_router(self.service.clone()),
            )
            .merge(routes::public_router(Arc::clone(&self.room)))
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
    use opensecond_plugin_sdk::{
        HookRegistrar, PluginHealthStatus, PluginToolRegistrar, is_valid_plugin_id,
    };

    use super::*;

    #[test]
    fn manifest_enforces_zero_tools_and_zero_hooks_invariants() {
        let plugin = DarkPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, "dark");
        assert!(manifest.default_enabled);
        assert!(manifest.hooks.is_empty());
        assert!(!manifest.has_capability(Capability::RegisterTools));
        assert!(!manifest.has_capability(Capability::InjectTurnContext));
        assert!(!manifest.has_capability(Capability::ObserveTurns));
        assert!(!manifest.has_capability(Capability::ReadTurns));
        assert!(!manifest.has_capability(Capability::ReadMemory));
        assert!(manifest.has_capability(Capability::ReadDarkStatus));
        assert_eq!(manifest.ui_slots.len(), 1);
        assert_eq!(plugin.migrations().len(), 1);
        assert_eq!(plugin.route_prefix(), Some("/api/plugins/dark"));

        let mut tools = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut tools).unwrap();
        assert!(tools.into_tools().is_empty());

        let mut hooks = HookRegistrar::new(manifest);
        plugin.register_hooks(&mut hooks).unwrap();
        let regs = hooks.into_registrations();
        assert!(regs.before_turn_context.is_empty());
        assert!(regs.after_turn.is_empty());
        assert!(regs.on_task_event.is_empty());
        assert!(regs.on_signal_event.is_empty());
    }

    #[tokio::test]
    async fn uninitialized_health_is_degraded_and_in_memory_counters_work() {
        let plugin = DarkPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);
        plugin.record_local_reply();
        plugin.record_cloud_fallback();
        plugin.record_clear();
        let cfg = plugin.config_snapshot();
        assert!(cfg.prefer_local);
        assert!(cfg.allow_cloud_fallback);
    }
}
