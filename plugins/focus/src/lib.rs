//! Inaugural OpenSecond microkernel plugin (`ADR 0042` Phase 1) wrapping zero-I/O
//! [`opensecond_focus`] with scoped SQLite persistence, all 4 lifecycle hooks, 6 dynamic MCP tools,
//! typed `OpenApiRouter` routes under `/api/plugins/focus/*`, and live `KernelEventBus` SSE
//! emission.

pub mod dto;
mod hooks;
pub mod http_extractor;
mod hygiene;
pub mod lab;
mod routes;
pub mod semantic;
mod service;
mod store;
mod tools;

use std::borrow::Cow;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnContextHook, Capability, HookKind, HookRegistrar, MigrationMeta,
    OnSignalEventHook, OnTaskEventHook, OpenSecondPlugin, PluginContext, PluginError, PluginHealth,
    PluginManifest, PluginMigration, PluginRouter, PluginSlotKind, PluginToolRegistrar, UiSlotDecl,
};

use crate::hooks::FocusHooks;
use crate::semantic::FocusExtraction;
use crate::service::FocusService;

/// Canonical plugin identifier for Focus (`plugin_focus_*` tables, `/api/plugins/focus/*` routes).
pub const FOCUS_PLUGIN_ID: &str = "focus";

const FOCUS_CAPABILITIES: &[Capability] = &[
    Capability::ReadTasks,
    Capability::ReadRooms,
    Capability::ReadTurns,
    Capability::ReadSignals,
    Capability::InjectTurnContext,
    Capability::ObserveTurns,
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const FOCUS_HOOKS: &[HookKind] = &[
    HookKind::BeforeTurnContext,
    HookKind::AfterTurn,
    HookKind::OnTaskEvent,
    HookKind::OnSignalEvent,
];

const FOCUS_MIGRATIONS: &[MigrationMeta] = &[
    MigrationMeta {
        version: 1,
        name: Cow::Borrowed("focus_tables"),
    },
    MigrationMeta {
        version: 2,
        name: Cow::Borrowed("focus_candidate_meta"),
    },
];

const FOCUS_UI_SLOTS: &[UiSlotDecl] = &[
    UiSlotDecl {
        slot: PluginSlotKind::ChatRightRail,
        slot_id: Cow::Borrowed("focus-stack-rail"),
        title: Cow::Borrowed("Focus Stack & Plan DAG"),
        description: Some(Cow::Borrowed(
            "Active discourse focus frame, weighted DAG progress, ready/blocked steps, \
             semantic candidates, suspended return stack, and the active extraction mode.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/focus/state")),
        priority: 80,
    },
    UiSlotDecl {
        slot: PluginSlotKind::TaskBadge,
        slot_id: Cow::Borrowed("focus-task-badge"),
        title: Cow::Borrowed("Focus Frontier"),
        description: Some(Cow::Borrowed(
            "Compact Focus stack and DAG readiness pill on tasks.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/focus/summary")),
        priority: 60,
    },
    UiSlotDecl {
        slot: PluginSlotKind::CommandPalette,
        slot_id: Cow::Borrowed("focus-commands"),
        title: Cow::Borrowed("Focus Stack Actions"),
        description: Some(Cow::Borrowed(
            "Jump to active Focus room or inspect and toggle the Focus rail.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/focus/summary")),
        priority: 50,
    },
    UiSlotDecl {
        slot: PluginSlotKind::SettingsPanel,
        slot_id: Cow::Borrowed("focus-settings"),
        title: Cow::Borrowed("Focus Engine"),
        description: Some(Cow::Borrowed(
            "Health, tracked scopes, and Sticky-CRP routing telemetry for Focus.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/focus/summary")),
        priority: 70,
    },
];

const FOCUS_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"defaultTokenBudget":{"type":"integer","minimum":120,"maximum":4000,"default":600}}}"#;

/// Static microkernel manifest declared by [`FocusPlugin`].
pub const FOCUS_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(FOCUS_PLUGIN_ID),
    name: Cow::Borrowed("Focus Stack & Plan DAG"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Zero-I/O Grosz & Sidner discourse focus stack, Sticky-CRP 3-way turn routing, \
                  dual Precedence/Dominance task DAG, and MCKP 4-tier context packing.",
    ),
    capabilities: Cow::Borrowed(FOCUS_CAPABILITIES),
    hooks: Cow::Borrowed(FOCUS_HOOKS),
    migrations: Cow::Borrowed(FOCUS_MIGRATIONS),
    ui_slots: Cow::Borrowed(FOCUS_UI_SLOTS),
    settings_schema: Some(Cow::Borrowed(FOCUS_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_focus_tables.sql");
const MIGRATION_0002: &str = include_str!("../migrations/0002_focus_candidate_meta.sql");

/// Built-in OpenSecond microkernel plugin wrapping [`opensecond_focus`].
#[derive(Clone, Debug, Default)]
pub struct FocusPlugin {
    service: FocusService,
}

impl FocusPlugin {
    /// Creates a new uninitialized [`FocusPlugin`] with no semantic extractor: Focus changes
    /// only by hand, through agent tools and from task plans, and abstains on every turn.
    #[must_use]
    pub fn new() -> Self {
        Self::with_extraction(FocusExtraction::default())
    }

    /// Creates a [`FocusPlugin`] reading turns through `extraction` (Perceive and/or a
    /// structured model endpoint, wired by the host).
    #[must_use]
    pub fn with_extraction(extraction: FocusExtraction) -> Self {
        Self {
            service: FocusService::new(extraction),
        }
    }
}

impl OpenSecondPlugin for FocusPlugin {
    fn manifest(&self) -> &PluginManifest {
        &FOCUS_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![
            PluginMigration::named(1, "focus_tables", MIGRATION_0001),
            PluginMigration::named(2, "focus_candidate_meta", MIGRATION_0002),
        ]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.service.init(ctx)?;
            self.service.load_reading().await;
            Ok(())
        })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registry, &self.service)
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.service.clone()))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(FocusHooks::new(self.service.clone()));
        hooks.on_before_turn_context(Arc::clone(&handler) as Arc<dyn BeforeTurnContextHook>)?;
        hooks.on_after_turn(Arc::clone(&handler) as Arc<dyn AfterTurnHook>)?;
        hooks.on_task_event(Arc::clone(&handler) as Arc<dyn OnTaskEventHook>)?;
        hooks.on_signal_event(handler as Arc<dyn OnSignalEventHook>)?;
        Ok(())
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move { self.service.health() })
    }
}

#[cfg(test)]
mod tests {
    use opensecond_plugin_sdk::PluginHealthStatus;
    use opensecond_plugin_sdk::is_valid_plugin_id;

    use super::*;

    #[test]
    fn manifest_declares_all_capabilities_hooks_and_ui_slots() {
        let plugin = FocusPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert!(manifest.default_enabled);
        assert_eq!(manifest.capabilities.len(), 10);
        assert_eq!(manifest.hooks.len(), 4);
        assert_eq!(manifest.ui_slots.len(), 4);
        assert_eq!(plugin.migrations().len(), 2);
    }

    #[test]
    fn uninitialized_health_reports_degraded_until_init_runs() {
        let plugin = FocusPlugin::new();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let health = rt.block_on(plugin.health());
        assert_eq!(health.status, PluginHealthStatus::Degraded);
    }

    #[test]
    fn migrations_target_only_plugin_focus_tables() {
        let sql = MIGRATION_0001;
        assert!(sql.contains("plugin_focus_snapshots"));
        assert!(sql.contains("plugin_focus_events"));
        assert!(sql.contains("plugin_focus_signals"));
        assert!(!sql.contains("ON CONFLICT"));
        assert!(MIGRATION_0002.contains("plugin_focus_candidate_meta"));
    }
}
