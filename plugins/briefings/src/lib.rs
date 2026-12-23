//! Built-in Briefings microkernel plugin (`ADR 0042` Phase 2a) owning meeting prep
//! orchestration, nightly memory review scheduling & prompt synthesis, auth report-mode digest
//! tracking, lifecycle hooks, dynamic MCP tools, and typed `/api/plugins/briefings/*` endpoints.

pub mod digest;
pub mod dto;
mod hooks;
pub mod host;
pub mod meeting_prep;
pub mod meeting_prep_service;
pub mod nightly;
pub mod nightly_service;
pub mod report;
mod routes;
mod service;
mod store;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_core::Clock;
use opensecond_plugin_sdk::{
    BeforeTurnContextHook, Capability, HookKind, HookRegistrar, MigrationMeta, OnSignalEventHook,
    OnTaskEventHook, OpenSecondPlugin, PluginContext, PluginError, PluginHealth, PluginManifest,
    PluginMigration, PluginRouter, PluginSlotKind, PluginToolRegistrar, UiSlotDecl,
};

use crate::hooks::BriefingsHooks;
pub use crate::host::{BriefingsHostError, MeetingPrepHost, NightlyHost};
use crate::meeting_prep::PlannedMeetingPrep;
pub use crate::meeting_prep_service::{MEETING_PREP_KEY, MeetingPrep, PrepError, TICK};
pub use crate::nightly_service::{AT, NIGHTLY_ON_KEY, Night, NightlyError, NightlyService, WEEKLY};
use crate::report::ReportTracker;
use crate::service::BriefingsService;
pub use crate::service::MeetingPrepDispatchGuard;

/// Canonical plugin identifier for Briefings (`plugin_briefings_*` tables, `/api/plugins/briefings/*` routes).
pub const BRIEFINGS_PLUGIN_ID: &str = "briefings";

const BRIEFINGS_CAPABILITIES: &[Capability] = &[
    Capability::ReadTasks,
    Capability::ReadRooms,
    Capability::ReadTurns,
    Capability::ReadCalendar,
    Capability::ReadMemory,
    Capability::ReadSignals,
    Capability::InjectTurnContext,
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const BRIEFINGS_HOOKS: &[HookKind] = &[
    HookKind::BeforeTurnContext,
    HookKind::OnTaskEvent,
    HookKind::OnSignalEvent,
];

const BRIEFINGS_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("briefings_tables"),
}];

const BRIEFINGS_UI_SLOTS: &[UiSlotDecl] = &[
    UiSlotDecl {
        slot: PluginSlotKind::SettingsPanel,
        slot_id: Cow::Borrowed("briefings-settings"),
        title: Cow::Borrowed("Briefings & Digests"),
        description: Some(Cow::Borrowed(
            "Meeting prep orchestration, nightly memory review, auth report digest, and \
             on-demand morning/evening briefings.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/briefings/summary")),
        priority: 65,
    },
    UiSlotDecl {
        slot: PluginSlotKind::SidebarSection,
        slot_id: Cow::Borrowed("briefings-sidebar"),
        title: Cow::Borrowed("Briefings"),
        description: Some(Cow::Borrowed(
            "Active meeting prep queue and recent workspace digests.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/briefings/summary")),
        priority: 60,
    },
];

const BRIEFINGS_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"meetingPrepEnabled":{"type":"boolean","default":true},"nightlyReviewEnabled":{"type":"boolean","default":true},"reportDigestEnabled":{"type":"boolean","default":true},"contextTokenBudget":{"type":"integer","minimum":64,"maximum":1200,"default":420}}}"#;

/// Static microkernel manifest declared by [`BriefingsPlugin`].
pub const BRIEFINGS_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(BRIEFINGS_PLUGIN_ID),
    name: Cow::Borrowed("Briefings & Digests"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Pre-meeting preparation tasks, nightly memory review orchestration, \
                  report-mode access digests, and bounded turn-context briefings.",
    ),
    capabilities: Cow::Borrowed(BRIEFINGS_CAPABILITIES),
    hooks: Cow::Borrowed(BRIEFINGS_HOOKS),
    migrations: Cow::Borrowed(BRIEFINGS_MIGRATIONS),
    ui_slots: Cow::Borrowed(BRIEFINGS_UI_SLOTS),
    settings_schema: Some(Cow::Borrowed(BRIEFINGS_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_briefings_tables.sql");

/// Built-in OpenSecond microkernel plugin owning briefings, meeting prep, nightly review, and report
/// digests.
#[derive(Clone, Debug, Default)]
pub struct BriefingsPlugin {
    service: BriefingsService,
    meeting_prep: Arc<OnceLock<MeetingPrep>>,
    nightly: Arc<OnceLock<NightlyService>>,
}

impl BriefingsPlugin {
    /// Creates a new uninitialized [`BriefingsPlugin`] ready for [`OpenSecondPlugin`] boot.
    #[must_use]
    pub fn new() -> Self {
        Self {
            service: BriefingsService::new(),
            meeting_prep: Arc::new(OnceLock::new()),
            nightly: Arc::new(OnceLock::new()),
        }
    }

    /// Constructs and binds a [`MeetingPrep`] service linked to this plugin.
    #[must_use]
    pub fn build_meeting_prep(
        &self,
        host: Arc<dyn MeetingPrepHost>,
        clock: Arc<dyn Clock>,
    ) -> MeetingPrep {
        let mp = MeetingPrep::new(host, clock).with_briefings_service(self.service.clone());
        drop(self.meeting_prep.set(mp.clone()));
        mp
    }

    /// Returns the bound [`MeetingPrep`] service, if available.
    #[must_use]
    pub fn meeting_prep(&self) -> Option<&MeetingPrep> {
        self.meeting_prep.get()
    }

    /// Constructs and binds a [`NightlyService`] linked to this plugin.
    #[must_use]
    pub fn build_nightly(
        &self,
        host: Arc<dyn NightlyHost>,
        clock: Arc<dyn Clock>,
        zone: jiff::tz::TimeZone,
    ) -> NightlyService {
        let nightly =
            NightlyService::new(host, clock, zone).with_briefings_service(self.service.clone());
        drop(self.nightly.set(nightly.clone()));
        nightly
    }

    /// Returns the bound [`NightlyService`], if available.
    #[must_use]
    pub fn nightly(&self) -> Option<&NightlyService> {
        self.nightly.get()
    }

    /// Returns `true` after [`OpenSecondPlugin::init`] has succeeded.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.service.is_initialized()
    }

    /// Returns the shared report-mode tracker exposed to the server's `ReportLog` shim.
    #[must_use]
    pub fn report_tracker(&self) -> ReportTracker {
        self.service.report_tracker()
    }

    /// Reads the plugin-scoped meeting-prep toggle override, if explicitly stored.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when storage fails or the plugin is not initialized.
    pub async fn meeting_prep_enabled_override(&self) -> Result<Option<bool>, PluginError> {
        self.service.meeting_prep_enabled_override().await
    }

    /// Synchronizes the meeting-prep toggle into `plugin:briefings:meetingPrepEnabled`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when storage fails or the plugin is not initialized.
    pub async fn sync_meeting_prep_enabled(&self, enabled: bool) -> Result<(), PluginError> {
        self.service.sync_meeting_prep_enabled(enabled).await
    }

    /// Reads the plugin-scoped nightly-review toggle override, if explicitly stored.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when storage fails or the plugin is not initialized.
    pub async fn nightly_review_enabled_override(&self) -> Result<Option<bool>, PluginError> {
        self.service.nightly_review_enabled_override().await
    }

    /// Synchronizes the nightly-review toggle into `plugin:briefings:nightlyReviewEnabled`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when storage fails or the plugin is not initialized.
    pub async fn sync_nightly_review_enabled(&self, enabled: bool) -> Result<(), PluginError> {
        self.service.sync_nightly_review_enabled(enabled).await
    }

    /// Marks `task_title` as actively dispatching so `on_task_event` does not emit a duplicate
    /// synthetic prep event before [`Self::record_meeting_prep_dispatched`] finishes.
    #[must_use]
    pub fn begin_meeting_prep_dispatch(&self, task_title: &str) -> MeetingPrepDispatchGuard {
        self.service.begin_meeting_prep_dispatch(task_title)
    }

    /// Records a meeting prep task dispatched by the `MeetingPrep` kernel shim.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when persistence fails.
    pub async fn record_meeting_prep_dispatched(
        &self,
        plan: &PlannedMeetingPrep,
        task_id: Option<i64>,
    ) -> Result<(), PluginError> {
        self.service
            .record_meeting_prep_dispatched(plan, task_id)
            .await
    }

    /// Records a completed nightly review execution from the `NightlyService` kernel shim.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when persistence fails.
    pub async fn record_nightly_review_run(
        &self,
        kept: usize,
        held: usize,
        triage: usize,
        weekly: bool,
        asked: bool,
        day: Option<&str>,
    ) -> Result<(), PluginError> {
        self.service
            .record_nightly_review_run(kept, held, triage, weekly, asked, day)
            .await
    }
}

impl OpenSecondPlugin for BriefingsPlugin {
    fn manifest(&self) -> &PluginManifest {
        &BRIEFINGS_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(
            1,
            "briefings_tables",
            MIGRATION_0001,
        )]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx) })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registry, &self.service)
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.service.clone()))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(BriefingsHooks::new(self.service.clone()));
        hooks.on_before_turn_context(Arc::clone(&handler) as Arc<dyn BeforeTurnContextHook>)?;
        hooks.on_task_event(Arc::clone(&handler) as Arc<dyn OnTaskEventHook>)?;
        hooks.on_signal_event(handler as Arc<dyn OnSignalEventHook>)?;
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
    fn manifest_declares_expected_capabilities_hooks_and_ui_slots() {
        let plugin = BriefingsPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, "briefings");
        assert!(manifest.default_enabled);
        assert_eq!(manifest.capabilities.len(), 11);
        assert_eq!(manifest.hooks.len(), 3);
        assert_eq!(manifest.ui_slots.len(), 2);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(
            plugin
                .as_any()
                .and_then(|a| a.downcast_ref::<BriefingsPlugin>())
                .is_some()
        );
    }

    #[test]
    fn uninitialized_health_reports_degraded_until_init_runs() {
        let plugin = BriefingsPlugin::new();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let health = rt.block_on(plugin.health());
        assert_eq!(health.status, PluginHealthStatus::Degraded);
    }

    #[test]
    fn migrations_target_only_plugin_briefings_tables() {
        let sql = MIGRATION_0001;
        assert!(sql.contains("plugin_briefings_runs"));
        assert!(sql.contains("plugin_briefings_preps"));
        assert!(sql.contains("plugin_briefings_signals"));
        assert!(!sql.contains("ON CONFLICT"));
    }
}
