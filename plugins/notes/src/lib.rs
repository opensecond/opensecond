//! Built-in Notes & Diary microkernel plugin (`opensecond-plugin-notes`).
//!
//! Owns the owner's quick notes and daily diary (`GET`/`POST /api/notes`), the `notes`,
//! `note_search`, and `diary_write` MCP tools, and bounded activity telemetry in
//! `plugin_notes_activity`.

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

use crate::storage::NotesTelemetryStore;

pub use crate::service::{NOTES_SEEN_KEY, NoteError, NoteService, note_to_api};
pub use crate::storage::{
    MemoryNoteStorage, NoNoteRecall, NoteRecallBridge, NoteStorage, NoteStorageError, OwnerNoteSave,
};

/// Canonical plugin identifier for Notes & Diary.
pub const NOTES_PLUGIN_ID: &str = "notes";

const NOTES_CAPABILITIES: &[Capability] = &[
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const NOTES_HOOKS: &[HookKind] = &[];

const NOTES_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("notes_tables"),
}];

const NOTES_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SidebarSection,
    slot_id: Cow::Borrowed("notes-diary"),
    title: Cow::Borrowed("Notes & Diary"),
    description: Some(Cow::Borrowed(
        "Owner quick notes, daily diary entries, and note search.",
    )),
    route: Some(Cow::Borrowed(paths::NOTES)),
    priority: 30,
}];

/// Static microkernel manifest declared by [`NotesPlugin`].
pub const NOTES_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(NOTES_PLUGIN_ID),
    name: Cow::Borrowed("Notes & Diary"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Owner quick notes, daily diary entries, diary search bridge, and bounded activity \
         telemetry.",
    ),
    capabilities: Cow::Borrowed(NOTES_CAPABILITIES),
    hooks: Cow::Borrowed(NOTES_HOOKS),
    migrations: Cow::Borrowed(NOTES_MIGRATIONS),
    ui_slots: Cow::Borrowed(NOTES_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_notes_tables.sql");

#[derive(Debug, Default)]
struct NotesPluginInner {
    initialized: AtomicBool,
    service: OnceLock<NoteService>,
    recall: OnceLock<Arc<dyn NoteRecallBridge>>,
    telemetry: OnceLock<(NotesTelemetryStore, Option<KernelEventPublisher>)>,
}

/// Shared handle passed into routes and MCP tools; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct NotesPluginState {
    inner: Arc<NotesPluginInner>,
}

impl NotesPluginState {
    pub(crate) fn service(&self) -> Option<NoteService> {
        self.inner.service.get().cloned()
    }

    pub(crate) fn service_ref(&self) -> Option<&NoteService> {
        self.inner.service.get()
    }

    pub(crate) fn recall(&self) -> Option<Arc<dyn NoteRecallBridge>> {
        self.inner.recall.get().cloned()
    }

    pub(crate) fn bind_service(&self, service: NoteService) {
        if let Some((store, events)) = self.inner.telemetry.get() {
            service.attach_telemetry(store.clone(), events.clone());
        }
        drop(self.inner.service.set(service));
    }

    pub(crate) fn bind_recall(&self, recall: Arc<dyn NoteRecallBridge>) {
        drop(self.inner.recall.set(recall));
    }

    fn init(&self, ctx: &PluginContext) {
        if let Ok(store) = ctx.plugin_store() {
            let telemetry_store = NotesTelemetryStore::new(store.clone());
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
            PluginHealth::degraded("notes plugin not initialized")
        }
    }
}

/// Built-in Notes & Diary microkernel plugin.
#[derive(Clone, Debug, Default)]
pub struct NotesPlugin {
    state: NotesPluginState,
}

impl NotesPlugin {
    /// Creates an uninitialized notes plugin instance.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the host-adapted [`NoteService`] used by `/api/notes` and the notes tools.
    pub fn bind_service(&self, service: NoteService) {
        self.state.bind_service(service);
    }

    /// Binds the recall bridge used by the `note_search` tool.
    pub fn bind_recall(&self, recall: Arc<dyn NoteRecallBridge>) {
        self.state.bind_recall(recall);
    }

    /// Returns the bound [`NoteService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&NoteService> {
        self.state.service_ref()
    }
}

impl OpenSecondPlugin for NotesPlugin {
    fn manifest(&self) -> &PluginManifest {
        &NOTES_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "notes_tables", MIGRATION_0001)]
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

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.state.clone()))
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some(paths::NOTES)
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
            NOTES_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "PluginStorageBackend::table_prefix returns &str"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_notes_"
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
                        [("entry_id".to_owned(), Value::String(id))]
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
        let plugin = NotesPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, NOTES_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some(paths::NOTES));
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_notes_activity"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));
        assert!(!plugin.register_routes(PluginRouter::new()).is_empty());

        let mut registrar = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut registrar).unwrap();
        assert_eq!(registrar.into_tools().len(), 3);
    }

    #[tokio::test]
    async fn init_and_note_save_record_telemetry_and_transition_health() {
        let plugin = NotesPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let store = Arc::new(MockStore::default());
        let ctx = PluginContext::builder(NOTES_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(
                "2026-10-21T10:00:00Z".parse().unwrap(),
            )))
            .with_time_zone(TimeZone::UTC)
            .with_plugin_store(PluginStoreHandle::new(store))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let mem = Arc::new(MemoryNoteStorage::new());
        let svc = NoteService::new(
            mem,
            Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap())),
            TimeZone::UTC,
        );
        plugin.bind_service(svc.clone());
        svc.save("note-0001", "Quick note", None).await.unwrap();
        let telemetry = NotesTelemetryStore::new(ctx.plugin_store().unwrap().clone());
        assert_eq!(telemetry.count().await.unwrap(), 1);
    }
}
