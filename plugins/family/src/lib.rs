//! Built-in Family Rooms microkernel plugin (`opensecond-plugin-family`).
//!
//! Owns the household directory client, shared-home member room gating, room reminders port,
//! `/family/*` routes (currently answering `501` while `FAMILY_ROOMS` is off), and bounded
//! audit telemetry in `plugin_family_audit`.

pub mod directory;
pub mod host;
pub mod service;

mod routes;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, KernelEventPublisher, MigrationMeta, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    UiSlotDecl,
};

use crate::host::FamilyAuditStore;

pub use crate::directory::{FamilyDirectory, HttpFamilyDirectory, NoFamily, family_member, is_key};
pub use crate::host::{
    FamilyHostBridge, FamilyStorage, FamilyStorageError, FamilyTalkError, FamilyThemeError,
    FamilyThemePort, MemoryFamilyStorage, NoFamilyHost, NoFamilyTheme,
};
pub use crate::service::{
    FAMILY_ROOMS, FamilyError, FamilyService, NOT_AVAILABLE, NoReminders, Reminder, RoomReminders,
};

/// Canonical plugin identifier for Family Rooms.
pub const FAMILY_PLUGIN_ID: &str = "family";

const FAMILY_CAPABILITIES: &[Capability] = &[
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const FAMILY_HOOKS: &[HookKind] = &[];

const FAMILY_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("family_tables"),
}];

const FAMILY_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("family-rooms"),
    title: Cow::Borrowed("Family Rooms"),
    description: Some(Cow::Borrowed(
        "Shared-home member directory, room reminders, and family endpoints.",
    )),
    route: Some(Cow::Borrowed("/family")),
    priority: 50,
}];

/// Static microkernel manifest declared by [`FamilyPlugin`].
pub const FAMILY_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(FAMILY_PLUGIN_ID),
    name: Cow::Borrowed("Family Rooms"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Household member directory verification, shared-home room gating, reminders, and \
         family endpoints.",
    ),
    capabilities: Cow::Borrowed(FAMILY_CAPABILITIES),
    hooks: Cow::Borrowed(FAMILY_HOOKS),
    migrations: Cow::Borrowed(FAMILY_MIGRATIONS),
    ui_slots: Cow::Borrowed(FAMILY_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_family_tables.sql");

#[derive(Debug, Default)]
struct FamilyPluginInner {
    initialized: AtomicBool,
    service: OnceLock<FamilyService>,
    host: OnceLock<Arc<dyn FamilyHostBridge>>,
    telemetry: OnceLock<(FamilyAuditStore, Option<KernelEventPublisher>)>,
}

/// Shared handle passed into `/family/*` routes; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct FamilyPluginState {
    inner: Arc<FamilyPluginInner>,
}

impl FamilyPluginState {
    pub(crate) fn service(&self) -> Option<FamilyService> {
        self.inner.service.get().cloned()
    }

    pub(crate) fn service_ref(&self) -> Option<&FamilyService> {
        self.inner.service.get()
    }

    pub(crate) fn host(&self) -> Option<Arc<dyn FamilyHostBridge>> {
        self.inner.host.get().cloned()
    }

    fn bind_service(&self, service: FamilyService) {
        if let Some((store, events)) = self.inner.telemetry.get() {
            service.attach_telemetry(store.clone(), events.clone());
        }
        drop(self.inner.service.set(service));
    }

    fn bind_host(&self, host: Arc<dyn FamilyHostBridge>) {
        drop(self.inner.host.set(host));
    }

    fn init(&self, ctx: &PluginContext) {
        if let Ok(store) = ctx.plugin_store() {
            let telemetry_store = FamilyAuditStore::new(store.clone());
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
            PluginHealth::degraded("family plugin not initialized")
        }
    }
}

/// Built-in Family Rooms microkernel plugin.
#[derive(Clone, Debug, Default)]
pub struct FamilyPlugin {
    state: FamilyPluginState,
}

impl FamilyPlugin {
    /// Creates an uninitialized family plugin instance.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the host-adapted [`FamilyService`] used by `/family/*`.
    pub fn bind_service(&self, service: FamilyService) {
        self.state.bind_service(service);
    }

    /// Binds the host bridge providing presence, live SSE, talk, and read receipts.
    pub fn bind_host(&self, host: Arc<dyn FamilyHostBridge>) {
        self.state.bind_host(host);
    }

    /// Returns the bound [`FamilyService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&FamilyService> {
        self.state.service_ref()
    }
}

impl OpenSecondPlugin for FamilyPlugin {
    fn manifest(&self) -> &PluginManifest {
        &FAMILY_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "family_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.state.init(ctx);
            Ok(())
        })
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.state.clone()))
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/family")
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
            FAMILY_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "PluginStorageBackend::table_prefix returns &str"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_family_"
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
                        [("event_id".to_owned(), Value::String(id))]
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
        let plugin = FamilyPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, FAMILY_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some("/family"));
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_family_audit"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));
        assert!(!plugin.register_routes(PluginRouter::new()).is_empty());
    }

    #[tokio::test]
    async fn init_and_audit_store_transition_health_to_healthy() {
        let plugin = FamilyPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let store = Arc::new(MockStore::default());
        let ctx = PluginContext::builder(FAMILY_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(
                "2026-10-21T10:00:00Z".parse().unwrap(),
            )))
            .with_time_zone(TimeZone::UTC)
            .with_plugin_store(PluginStoreHandle::new(store))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let audit = FamilyAuditStore::new(ctx.plugin_store().unwrap().clone());
        audit
            .record("evt-1".to_owned(), "sam".to_owned(), "room_denied", None, 1)
            .await
            .unwrap();
        assert_eq!(audit.count().await.unwrap(), 1);
    }
}
