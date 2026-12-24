//! Built-in Personal Health microkernel plugin (`ADR 0042` Phase 2c) owning Apple Health and
//! Screen Time ingestion, walk-task policy/closure telemetry, bounded turn-context cues on health
//! prompts, `POST /api/health`, `POST /api/screentime`, `/api/plugins/health/*`, and MCP tools.

pub mod data_service;
pub mod dto;
mod hooks;
pub mod host;
pub mod ingest;
mod routes;
mod service;
mod store;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_api::health_today::HealthToday;
use opensecond_plugin_sdk::{
    BeforeTurnContextHook, Capability, HookKind, HookRegistrar, MigrationMeta, OnTaskEventHook,
    OpenSecondPlugin, PluginContext, PluginError, PluginHealth, PluginManifest, PluginMigration,
    PluginRouter, PluginSlotKind, PluginToolRegistrar, UiSlotDecl,
};

pub use crate::data_service::{HealthDataService, HealthError, HealthParts};
use crate::dto::HealthConfigView;
use crate::hooks::HealthHooks;
pub use crate::host::{
    HealthDataStorage, HealthStorageError, NoWalkTasks, WalkTaskError, WalkTasks,
};
pub use crate::ingest::HealthProject;
use crate::service::HealthPluginService;

/// Canonical plugin identifier for Personal Health (`plugin_health_*` tables, `/api/plugins/health/*` routes).
pub const HEALTH_PLUGIN_ID: &str = "health";

const HEALTH_CAPABILITIES: &[Capability] = &[
    Capability::ReadHealth,
    Capability::ReadTasks,
    Capability::InjectTurnContext,
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const HEALTH_HOOKS: &[HookKind] = &[HookKind::BeforeTurnContext, HookKind::OnTaskEvent];

const HEALTH_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("health_tables"),
}];

const HEALTH_UI_SLOTS: &[UiSlotDecl] = &[
    UiSlotDecl {
        slot: PluginSlotKind::SettingsPanel,
        slot_id: Cow::Borrowed("health-settings"),
        title: Cow::Borrowed("Personal Health"),
        description: Some(Cow::Borrowed(
            "Apple Health & Screen Time sync status, walk-task automation, and daily step goals.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/health/summary")),
        priority: 55,
    },
    UiSlotDecl {
        slot: PluginSlotKind::SidebarSection,
        slot_id: Cow::Borrowed("health-sidebar"),
        title: Cow::Borrowed("Health Today"),
        description: Some(Cow::Borrowed(
            "Daily steps, exercise minutes, and walk targets.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/health/summary")),
        priority: 40,
    },
];

const HEALTH_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"turnContextEnabled":{"type":"boolean","default":true},"autoCloseWalkTasks":{"type":"boolean","default":true},"stepsTarget":{"type":"number","minimum":500,"maximum":100000,"default":8000},"minWalkMinutes":{"type":"number","minimum":5,"maximum":240,"default":20}}}"#;

/// Static microkernel manifest declared by [`HealthPlugin`].
pub const HEALTH_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(HEALTH_PLUGIN_ID),
    name: Cow::Borrowed("Personal Health"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Daily Apple Health summaries, Mac Screen Time totals, automatic walk-task \
                  closure, and optional turn-context cues.",
    ),
    capabilities: Cow::Borrowed(HEALTH_CAPABILITIES),
    hooks: Cow::Borrowed(HEALTH_HOOKS),
    migrations: Cow::Borrowed(HEALTH_MIGRATIONS),
    ui_slots: Cow::Borrowed(HEALTH_UI_SLOTS),
    settings_schema: Some(Cow::Borrowed(HEALTH_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_health_tables.sql");

/// Built-in OpenSecond microkernel plugin owning personal health and screen-time vertical logic.
#[derive(Clone, Debug, Default)]
pub struct HealthPlugin {
    service: HealthPluginService,
    data: Arc<OnceLock<HealthDataService>>,
}

impl HealthPlugin {
    /// Creates a new uninitialized [`HealthPlugin`] ready for [`OpenSecondPlugin`] boot.
    #[must_use]
    pub fn new() -> Self {
        Self {
            service: HealthPluginService::new(),
            data: Arc::new(OnceLock::new()),
        }
    }

    /// Constructs and binds a [`HealthDataService`] wired directly to this plugin's policy.
    #[must_use]
    pub fn build_service(&self, parts: HealthParts) -> HealthDataService {
        let data = HealthDataService::with_policy(parts, self.service.clone());
        drop(self.data.set(data.clone()));
        data
    }

    /// Binds an externally constructed [`HealthDataService`].
    pub fn bind_service(&self, data: HealthDataService) {
        drop(self.data.set(data));
    }

    /// Returns the bound [`HealthDataService`], if available.
    #[must_use]
    pub fn data_service(&self) -> Option<&HealthDataService> {
        self.data.get()
    }

    /// Returns `true` after [`OpenSecondPlugin::init`] has succeeded.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.service.is_initialized()
    }

    /// Returns the live configuration snapshot (`turnContextEnabled`, `autoCloseWalkTasks`,
    /// `stepsTarget`, `minWalkMinutes`).
    #[must_use]
    pub fn config_snapshot(&self) -> HealthConfigView {
        self.service.config_snapshot()
    }

    /// Returns an explicitly persisted plugin-scoped `stepsTarget` override, if set.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when reading plugin storage fails.
    pub async fn steps_target_override(&self) -> Result<Option<f64>, PluginError> {
        self.service.steps_target_override().await
    }

    /// Updates the in-memory `before_turn_context` today snapshot.
    pub fn update_today_cache(&self, today: Option<HealthToday>) {
        self.service.update_today_cache(today);
    }

    /// Records an Apple Health or Screen Time sync ingestion event and updates hot state.
    pub async fn record_sync(
        &self,
        source: &str,
        days_saved: u32,
        note: Option<String>,
        today: Option<HealthToday>,
    ) {
        self.service
            .record_sync(source, days_saved, note, today)
            .await;
    }

    /// Records a walk task closed or logged after an upload.
    pub async fn record_walk_closure(&self, day: &str, task_id: i64, action: &str, evidence: &str) {
        self.service
            .record_walk_closure(day, task_id, action, evidence)
            .await;
    }
}

impl OpenSecondPlugin for HealthPlugin {
    fn manifest(&self) -> &PluginManifest {
        &HEALTH_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "health_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx).await })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registry, &self.service, &self.data)
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/plugins/health")
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router
            .nest(
                "/api/plugins/health",
                routes::plugin_router(self.service.clone()),
            )
            .merge(routes::ingest_router(Arc::clone(&self.data)))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(HealthHooks::new(self.service.clone()));
        hooks.on_before_turn_context(Arc::clone(&handler) as Arc<dyn BeforeTurnContextHook>)?;
        hooks.on_task_event(handler as Arc<dyn OnTaskEventHook>)?;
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
    use opensecond_plugin_sdk::{PluginHealthStatus, TurnContextInput, is_valid_plugin_id};

    use super::*;

    #[test]
    fn manifest_declares_expected_id_capabilities_hooks_and_slots() {
        let plugin = HealthPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, "health");
        assert!(manifest.default_enabled);
        assert!(manifest.has_capability(Capability::ReadHealth));
        assert!(manifest.has_capability(Capability::ReadTasks));
        assert!(manifest.has_capability(Capability::InjectTurnContext));
        assert!(manifest.has_capability(Capability::PluginStorage));
        assert!(manifest.has_hook(HookKind::BeforeTurnContext));
        assert!(manifest.has_hook(HookKind::OnTaskEvent));
        assert_eq!(manifest.ui_slots.len(), 2);
        assert_eq!(plugin.migrations().len(), 1);
        assert_eq!(plugin.route_prefix(), Some("/api/plugins/health"));
    }

    #[tokio::test]
    async fn before_turn_context_injects_only_on_health_prompts() {
        let plugin = HealthPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        plugin.update_today_cache(Some(HealthToday {
            date: "2026-12-06".to_owned(),
            steps: Some(6420.0),
            exercise_min: Some(32.0),
            move_min: Some(25.0),
            steps_target: 8000.0,
            at: None,
            project: None,
            tasks: Vec::new(),
        }));

        let unrelated = TurnContextInput {
            room: opensecond_core::RoomId::MAIN,
            message_id: opensecond_core::MessageId::new(1),
            prompt_preview: "Check CI workflow".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 256,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        };
        assert_eq!(
            plugin.service.before_turn_context_sync(&unrelated),
            Vec::<opensecond_plugin_sdk::ContextFrame>::new()
        );

        let health_prompt = TurnContextInput {
            prompt_preview: "How many steps do I have today?".to_owned(),
            ..unrelated
        };
        let frames = plugin.service.before_turn_context_sync(&health_prompt);
        assert_eq!(frames.len(), 1);
        assert!(frames[0].content.contains("6420/8000 steps"));
    }
}
