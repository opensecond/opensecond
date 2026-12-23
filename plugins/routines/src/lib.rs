//! Built-in Routines & Quiet Hours microkernel plugin (`opensecond-plugin-routines`).
//!
//! Owns daily/weekly routines, quiet-hours policy, schedule-source item projection, the
//! `set_routines` MCP tool, and bounded run telemetry in `plugin_routines_runs`.

pub mod schedule;
pub mod service;
pub mod storage;

mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, KernelEventPublisher, MigrationMeta, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginManifest, PluginMigration, PluginSlotKind,
    PluginToolRegistrar, UiSlotDecl,
};

use crate::storage::RoutinesTelemetryStore;

pub use crate::schedule::{AssistantSchedule, OpenTaskRef, ScheduleSourcesData, ScheduledCheckin};
pub use crate::service::{QUIET_KEY, Quiet, ROUTINES_KEY, Routine, RoutineService};
pub use crate::storage::{
    MemoryRoutineStorage, NoRoutineControl, NoRoutineRooms, RoutineControlBridge,
    RoutineRoomsReader, RoutineSignalSink, RoutineStorage, RoutineStorageError,
};

/// Canonical plugin identifier for Routines & Quiet Hours.
pub const ROUTINES_PLUGIN_ID: &str = "routines";

const ROUTINES_CAPABILITIES: &[Capability] = &[
    Capability::RegisterTools,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const ROUTINES_HOOKS: &[HookKind] = &[];

const ROUTINES_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("routines_tables"),
}];

const ROUTINES_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("routines-settings"),
    title: Cow::Borrowed("Routines & Quiet Hours"),
    description: Some(Cow::Borrowed(
        "Daily and weekly routines, quiet-hours policy, and standing wake controls.",
    )),
    route: None,
    priority: 35,
}];

/// Static microkernel manifest declared by [`RoutinesPlugin`].
pub const ROUTINES_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(ROUTINES_PLUGIN_ID),
    name: Cow::Borrowed("Routines & Quiet Hours"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Daily and weekly routine schedules, quiet-hours policy, schedule projection, and \
         bounded run telemetry.",
    ),
    capabilities: Cow::Borrowed(ROUTINES_CAPABILITIES),
    hooks: Cow::Borrowed(ROUTINES_HOOKS),
    migrations: Cow::Borrowed(ROUTINES_MIGRATIONS),
    ui_slots: Cow::Borrowed(ROUTINES_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_routines_tables.sql");

#[derive(Debug, Default)]
struct RoutinesPluginInner {
    initialized: AtomicBool,
    service: OnceLock<RoutineService>,
    control: OnceLock<Arc<dyn RoutineControlBridge>>,
    telemetry: OnceLock<(RoutinesTelemetryStore, Option<KernelEventPublisher>)>,
}

/// Shared handle passed into the `set_routines` tool; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct RoutinesPluginState {
    inner: Arc<RoutinesPluginInner>,
}

impl RoutinesPluginState {
    pub(crate) fn service(&self) -> Option<RoutineService> {
        self.inner.service.get().cloned()
    }

    pub(crate) fn service_ref(&self) -> Option<&RoutineService> {
        self.inner.service.get()
    }

    pub(crate) fn control(&self) -> Option<Arc<dyn RoutineControlBridge>> {
        self.inner.control.get().cloned()
    }

    pub(crate) fn bind_service(&self, service: RoutineService) {
        if let Some((store, events)) = self.inner.telemetry.get() {
            service.attach_telemetry(store.clone(), events.clone());
        }
        drop(self.inner.service.set(service));
    }

    pub(crate) fn bind_control(&self, control: Arc<dyn RoutineControlBridge>) {
        drop(self.inner.control.set(control));
    }

    fn init(&self, ctx: &PluginContext) {
        if let Ok(store) = ctx.plugin_store() {
            let telemetry_store = RoutinesTelemetryStore::new(store.clone());
            let events = ctx.event_publisher().ok().cloned();
            if let Some(service) = self.inner.service.get() {
                service.attach_telemetry(telemetry_store.clone(), events.clone());
            }
            drop(self.inner.telemetry.set((telemetry_store, events)));
        }
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn health(&self) -> PluginHealth {
        if self.inner.initialized.load(Ordering::Acquire) {
            PluginHealth::healthy()
        } else {
            PluginHealth::degraded("routines plugin not initialized")
        }
    }
}

/// Built-in Routines & Quiet Hours microkernel plugin.
#[derive(Clone, Debug, Default)]
pub struct RoutinesPlugin {
    state: RoutinesPluginState,
}

impl RoutinesPlugin {
    /// Creates an uninitialized routines plugin instance.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the host-adapted [`RoutineService`] used by `set_routines`.
    pub fn bind_service(&self, service: RoutineService) {
        self.state.bind_service(service);
    }

    /// Binds the control bridge used by `set_routines` to toggle standing wakes and log activity.
    pub fn bind_control(&self, control: Arc<dyn RoutineControlBridge>) {
        self.state.bind_control(control);
    }

    /// Returns the bound [`RoutineService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&RoutineService> {
        self.state.service_ref()
    }
}

impl OpenSecondPlugin for RoutinesPlugin {
    fn manifest(&self) -> &PluginManifest {
        &ROUTINES_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "routines_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.state.init(ctx);
            Ok(())
        })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registry, &self.state)
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move { self.state.health() })
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use jiff::tz::TimeZone;
    use opensecond_core::ManualClock;
    use opensecond_plugin_sdk::{
        PluginHealthStatus, PluginStorageBackend, PluginStoreHandle, SqlParam, SqlRow,
        is_valid_plugin_id,
    };
    use serde_json::Value;

    use super::*;

    #[derive(Debug, Default)]
    struct MockStore {
        rows: Mutex<Vec<SqlRow>>,
    }

    impl PluginStorageBackend for MockStore {
        fn plugin_id(&self) -> &str {
            ROUTINES_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "PluginStorageBackend::table_prefix returns &str"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_routines_"
        }

        fn execute<'a>(
            &'a self,
            sql: &'a str,
            params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<u64, PluginError>> {
            Box::pin(async move {
                let mut rows = self.rows.lock().unwrap();
                if sql.starts_with("INSERT") {
                    let id = match params.first() {
                        Some(SqlParam::Text(s)) => s.clone(),
                        _ => String::new(),
                    };
                    rows.push(
                        [("run_id".to_owned(), Value::String(id))]
                            .into_iter()
                            .collect(),
                    );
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
    fn manifest_and_migrations_follow_microkernel_rules() {
        let plugin = RoutinesPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, ROUTINES_PLUGIN_ID);
        assert!(plugin.route_prefix().is_none());
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_routines_runs"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));

        let mut registrar = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut registrar).unwrap();
        assert_eq!(registrar.into_tools().len(), 1);
    }

    #[tokio::test]
    async fn init_and_routine_tick_record_telemetry_and_transition_health() {
        let plugin = RoutinesPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let store = Arc::new(MockStore::default());
        let ctx = PluginContext::builder(ROUTINES_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(
                "2026-10-21T08:15:00Z".parse().unwrap(),
            )))
            .with_time_zone(TimeZone::UTC)
            .with_plugin_store(PluginStoreHandle::new(store))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let mem = Arc::new(MemoryRoutineStorage::new());
        let svc = RoutineService::new(
            mem,
            Arc::new(ManualClock::new("2026-10-21T08:15:00Z".parse().unwrap())),
            TimeZone::UTC,
        );
        plugin.bind_service(svc.clone());
        svc.set(
            Some(&[Routine {
                at: "08:00".to_owned(),
                what: "Morning check".to_owned(),
                day: None,
            }]),
            None,
        )
        .await
        .unwrap();
        assert_eq!(svc.tick(&NoRoutineRooms).await.unwrap(), 1);
        let telemetry = RoutinesTelemetryStore::new(ctx.plugin_store().unwrap().clone());
        assert_eq!(telemetry.count().await.unwrap(), 1);
    }
}
