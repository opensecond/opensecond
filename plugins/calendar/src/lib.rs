//! Built-in Calendar & Reminders microkernel plugin (`opensecond-plugin-calendar`).
//!
//! Owns the calendar day/week/month view (`GET /api/calendar`), the `calendar`, `reminders`,
//! `add_event`, and `add_reminder` MCP tools, cached Mac helper reads, focus-block tracking,
//! cloud-calendar bridge delegation, and bounded sync telemetry in `plugin_calendar_sync_log`.

pub mod provider;
pub mod service;
pub mod storage;

mod routes;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_api::paths;
use opensecond_plugin_sdk::{
    Capability, HookKind, KernelEventPublisher, MigrationMeta, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    PluginToolRegistrar, UiSlotDecl,
};

use crate::storage::CalendarTelemetryStore;

pub use crate::provider::{CalendarError, CalendarProvider, HttpMacCalendar, NoCalendar};
pub use crate::service::{
    CalendarItems, CalendarParts, CalendarService, CalendarViewError, ItemsError, NoItems, number,
    text_of, truthy,
};
pub use crate::storage::{
    CalendarStorage, CalendarStorageError, CloudCalendarBridge, CloudNewEvent, DayEventRecord,
    MemoryCalendarStorage, NoCloudCalendar,
};

/// Canonical plugin identifier for Calendar & Reminders.
pub const CALENDAR_PLUGIN_ID: &str = "calendar";

const CALENDAR_CAPABILITIES: &[Capability] = &[
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const CALENDAR_HOOKS: &[HookKind] = &[];

const CALENDAR_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("calendar_tables"),
}];

const CALENDAR_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SidebarSection,
    slot_id: Cow::Borrowed("calendar-view"),
    title: Cow::Borrowed("Calendar"),
    description: Some(Cow::Borrowed(
        "Day, week, and month calendar events merged with task deadlines and reminders.",
    )),
    route: Some(Cow::Borrowed(paths::CALENDAR)),
    priority: 25,
}];

/// Static microkernel manifest declared by [`CalendarPlugin`].
pub const CALENDAR_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(CALENDAR_PLUGIN_ID),
    name: Cow::Borrowed("Calendar & Reminders"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Calendar day/week/month view, Mac and cloud calendar tool reads, reminders, focus \
         blocks, and bounded sync telemetry.",
    ),
    capabilities: Cow::Borrowed(CALENDAR_CAPABILITIES),
    hooks: Cow::Borrowed(CALENDAR_HOOKS),
    migrations: Cow::Borrowed(CALENDAR_MIGRATIONS),
    ui_slots: Cow::Borrowed(CALENDAR_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_calendar_tables.sql");

#[derive(Debug, Default)]
struct CalendarPluginInner {
    initialized: AtomicBool,
    service: OnceLock<CalendarService>,
    cloud: OnceLock<Arc<dyn CloudCalendarBridge>>,
    telemetry: OnceLock<(CalendarTelemetryStore, Option<KernelEventPublisher>)>,
}

/// Shared handle passed into routes and MCP tools; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct CalendarPluginState {
    inner: Arc<CalendarPluginInner>,
}

impl CalendarPluginState {
    pub(crate) fn service(&self) -> Option<CalendarService> {
        self.inner.service.get().cloned()
    }

    pub(crate) fn service_ref(&self) -> Option<&CalendarService> {
        self.inner.service.get()
    }

    pub(crate) fn cloud(&self) -> Option<Arc<dyn CloudCalendarBridge>> {
        self.inner.cloud.get().cloned()
    }

    fn bind_service(&self, service: CalendarService) {
        if let Some((store, events)) = self.inner.telemetry.get() {
            service.attach_telemetry(store.clone(), events.clone());
        }
        drop(self.inner.service.set(service));
    }

    fn bind_cloud(&self, cloud: Arc<dyn CloudCalendarBridge>) {
        drop(self.inner.cloud.set(cloud));
    }

    fn init(&self, ctx: &PluginContext) {
        if let Ok(store) = ctx.plugin_store() {
            let telemetry_store = CalendarTelemetryStore::new(store.clone());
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
            PluginHealth::degraded("calendar plugin not initialized")
        }
    }
}

/// Built-in OpenSecond microkernel plugin owning Calendar & Reminders.
#[derive(Clone, Debug, Default)]
pub struct CalendarPlugin {
    state: CalendarPluginState,
}

impl CalendarPlugin {
    /// Creates a new uninitialized [`CalendarPlugin`] ready for [`OpenSecondPlugin`] boot.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the live [`CalendarService`] instance backing HTTP routes and MCP tools.
    pub fn bind_service(&self, service: CalendarService) {
        self.state.bind_service(service);
    }

    /// Binds an optional Space-scoped [`CloudCalendarBridge`] for cloud calendar connectors.
    pub fn bind_cloud(&self, cloud: Arc<dyn CloudCalendarBridge>) {
        self.state.bind_cloud(cloud);
    }

    /// Returns the bound [`CalendarService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&CalendarService> {
        self.state.service_ref()
    }

    /// Returns `true` after [`OpenSecondPlugin::init`] has succeeded.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.state.inner.initialized.load(Ordering::Acquire)
    }
}

impl OpenSecondPlugin for CalendarPlugin {
    fn manifest(&self) -> &PluginManifest {
        &CALENDAR_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "calendar_tables", MIGRATION_0001)]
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

    fn route_prefix(&self) -> Option<&'static str> {
        Some(paths::CALENDAR)
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.state.clone()))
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
    use jiff::tz::TimeZone;
    use opensecond_core::ManualClock;
    use opensecond_plugin_sdk::{
        PluginHealthStatus, PluginStorageBackend, PluginStoreHandle, SqlParam, SqlRow, ToolScope,
        is_valid_plugin_id,
    };
    use serde_json::{Value, json};
    use std::sync::Mutex;

    use super::*;

    #[derive(Debug, Default)]
    struct MockStore {
        rows: Mutex<Vec<SqlRow>>,
    }

    impl PluginStorageBackend for MockStore {
        fn plugin_id(&self) -> &str {
            CALENDAR_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "PluginStorageBackend::table_prefix returns &str"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_calendar_"
        }

        fn execute<'a>(
            &'a self,
            sql: &'a str,
            params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<u64, PluginError>> {
            Box::pin(async move {
                let mut rows = self.rows.lock().unwrap();
                if sql.starts_with("INSERT") {
                    let event_id = match params.first() {
                        Some(SqlParam::Text(s)) => s.clone(),
                        _ => String::new(),
                    };
                    rows.push(
                        [("event_id".to_owned(), Value::String(event_id))]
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
        let plugin = CalendarPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, CALENDAR_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some(paths::CALENDAR));
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_calendar_sync_log"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));
        assert!(!plugin.register_routes(PluginRouter::new()).is_empty());
    }

    #[test]
    fn tools_register_with_expected_scopes_and_schemas() {
        let plugin = CalendarPlugin::new();
        let mut registrar = PluginToolRegistrar::new(plugin.manifest());
        plugin.register_tools(&mut registrar).unwrap();
        let tools = registrar.into_tools();
        assert_eq!(tools.len(), 4);
        let find = |name: &str| tools.iter().find(|t| t.tool.name() == name).unwrap();
        assert_eq!(
            find("calendar").scopes,
            vec![ToolScope::Room, ToolScope::Worker, ToolScope::Family]
        );
        assert_eq!(
            find("reminders").scopes,
            vec![ToolScope::Room, ToolScope::Worker]
        );
        assert_eq!(find("add_event").scopes, vec![ToolScope::Room]);
        assert_eq!(find("add_reminder").scopes, vec![ToolScope::Room]);
        for entry in &tools {
            let schema = entry.tool.input_schema();
            assert_eq!(schema["type"], "object", "{}", entry.tool.name());
            assert!(schema["properties"].is_object(), "{}", entry.tool.name());
        }
    }

    #[tokio::test]
    async fn init_and_telemetry_transition_health_to_healthy() {
        let plugin = CalendarPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let store = Arc::new(MockStore::default());
        let ctx = PluginContext::builder(CALENDAR_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(
                "2026-10-21T10:00:00Z".parse().unwrap(),
            )))
            .with_time_zone(TimeZone::UTC)
            .with_plugin_store(PluginStoreHandle::new(store))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let telemetry = CalendarTelemetryStore::new(ctx.plugin_store().unwrap().clone());
        telemetry
            .record("evt-1".to_owned(), "calendar_synced", None, 1)
            .await
            .unwrap();
        assert_eq!(telemetry.count().await.unwrap(), 1);

        let mem = Arc::new(MemoryCalendarStorage::new());
        let svc = CalendarService::new(CalendarParts {
            provider: Arc::new(NoCalendar),
            items: Arc::new(NoItems),
            storage: mem.clone(),
            clock: Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap())),
            zone: TimeZone::UTC,
        });
        plugin.bind_service(svc.clone());
        let page = svc.view("2026-10-21", "2026-10-21").await.unwrap();
        assert_eq!(page.events, []);
        assert!(page.note.is_some());
        assert_eq!(
            svc.add_reminder(json!({ "title": "Call" }).as_object().unwrap().clone())
                .await
                .unwrap(),
            "Not added: no Mac helper is set up on this server"
        );
        assert_eq!(mem.activity(), Vec::<String>::new());
    }
}
