//! Built-in Calls & Live Transcription microkernel plugin (`opensecond-plugin-calls`).
//!
//! Owns recorded-call pipelines (`POST /api/calls/record`, `POST /api/calls/in`,
//! `GET /api/calls`, `GET /api/calls/{id}/transcript`), live rolling transcripts and copilot hints
//! (`POST /api/calls/live`, `GET /api/calls/{id}/live`), agent transcript parsing, and the
//! `mac_record` and `call_transcribe` MCP tools.

pub mod calls;
pub mod host;
pub mod live_call;
pub mod transcripts;

mod routes;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_core::RoomId;
use opensecond_plugin_sdk::{
    Capability, HookKind, MigrationMeta, OpenSecondPlugin, PluginContext, PluginError,
    PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    PluginToolRegistrar, UiSlotDecl,
};

pub use crate::calls::{
    CallError, CallParts, CallService, CallTranscriber, CallsConfig, CommandTranscriber, FOLDER,
    NoTranscriber, TranscribeFailure, TranscriptionJob, transcriber_args,
};
pub use crate::host::{
    CallRecorderPort, CallStorageError, CallsStorage, CallsTelemetryStore, LiveCall,
    MemoryCallsStorage, NoCallRecorder,
};
pub use crate::live_call::{
    Chunk, Copilot, CopilotError, Heard, LiveCallParts, LiveCallService, LiveError,
    LiveTranscriber, NoCopilot, NoLiveTranscriber, RULES, ResidentTranscriber,
};

/// Canonical plugin identifier for Calls & Live Transcription.
pub const CALLS_PLUGIN_ID: &str = "calls";

const CALLS_CAPABILITIES: &[Capability] = &[
    Capability::ReadRooms,
    Capability::RegisterRoutes,
    Capability::RegisterTools,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const CALLS_HOOKS: &[HookKind] = &[];

const CALLS_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("calls_tables"),
}];

const CALLS_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("calls-settings"),
    title: Cow::Borrowed("Calls & Transcription"),
    description: Some(Cow::Borrowed(
        "Recorded call pipelines, live rolling transcripts, and copilot hints.",
    )),
    route: Some(Cow::Borrowed("/api/calls")),
    priority: 50,
}];

/// Static microkernel manifest declared by [`CallsPlugin`].
pub const CALLS_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(CALLS_PLUGIN_ID),
    name: Cow::Borrowed("Calls & Live Transcription"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Recorded-call pipelines, live rolling transcripts, copilot hints, transcript parsing, \
         and mac_record/call_transcribe tools.",
    ),
    capabilities: Cow::Borrowed(CALLS_CAPABILITIES),
    hooks: Cow::Borrowed(CALLS_HOOKS),
    migrations: Cow::Borrowed(CALLS_MIGRATIONS),
    ui_slots: Cow::Borrowed(CALLS_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_calls_tables.sql");

#[derive(Debug, Default)]
struct CallsPluginInner {
    initialized: AtomicBool,
    calls: OnceLock<CallService>,
    live_calls: OnceLock<LiveCallService>,
    ctx: OnceLock<PluginContext>,
    telemetry: OnceLock<CallsTelemetryStore>,
}

/// Shared handle passed into calls routes and tools; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct CallsPluginState {
    inner: Arc<CallsPluginInner>,
}

impl CallsPluginState {
    pub(crate) fn calls(&self) -> Option<CallService> {
        self.inner.calls.get().cloned()
    }

    pub(crate) fn calls_ref(&self) -> Option<&CallService> {
        self.inner.calls.get()
    }

    pub(crate) fn live_calls(&self) -> Option<LiveCallService> {
        self.inner.live_calls.get().cloned()
    }

    pub(crate) fn live_calls_ref(&self) -> Option<&LiveCallService> {
        self.inner.live_calls.get()
    }

    pub(crate) async fn resolve_room(&self, asked: RoomId) -> Result<RoomId, PluginError> {
        let Some(ctx) = self.inner.ctx.get() else {
            return Ok(asked);
        };
        let Ok(reader) = ctx.room_reader() else {
            return Ok(asked);
        };
        Ok(if reader.get_room(asked).await?.is_some() {
            asked
        } else {
            RoomId::MAIN
        })
    }

    fn bind_calls(&self, calls: CallService) {
        drop(self.inner.calls.set(calls));
    }

    fn bind_live_calls(&self, live_calls: LiveCallService) {
        drop(self.inner.live_calls.set(live_calls));
    }

    fn init(&self, ctx: &PluginContext) {
        drop(self.inner.ctx.set(ctx.clone()));
        if let Ok(store) = ctx.plugin_store() {
            drop(
                self.inner
                    .telemetry
                    .set(CallsTelemetryStore::new(store.clone())),
            );
        }
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn is_initialized(&self) -> bool {
        self.inner.initialized.load(Ordering::Acquire)
    }

    /// Returns the plugin telemetry store once initialized.
    #[cfg(test)]
    pub(crate) fn telemetry(&self) -> Option<CallsTelemetryStore> {
        self.inner.telemetry.get().cloned()
    }
}

/// Built-in Calls & Live Transcription plugin registered into `PluginRegistry`.
#[derive(Clone, Debug, Default)]
pub struct CallsPlugin {
    state: CallsPluginState,
}

impl CallsPlugin {
    /// Creates a new Calls plugin instance awaiting `bind_services`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the constructed [`CallService`] and [`LiveCallService`].
    pub fn bind_services(&self, calls: CallService, live_calls: LiveCallService) {
        self.state.bind_calls(calls);
        self.state.bind_live_calls(live_calls);
    }

    /// Returns the bound [`CallService`], if available.
    #[must_use]
    pub fn calls(&self) -> Option<&CallService> {
        self.state.calls_ref()
    }

    /// Returns the bound [`LiveCallService`], if available.
    #[must_use]
    pub fn live_calls(&self) -> Option<&LiveCallService> {
        self.state.live_calls_ref()
    }
}

impl OpenSecondPlugin for CallsPlugin {
    fn manifest(&self) -> &PluginManifest {
        &CALLS_MANIFEST
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration {
            version: 1,
            name: "calls_tables".to_owned(),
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
        Some(opensecond_api::paths::CALLS)
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move {
            if self.state.is_initialized() {
                PluginHealth::healthy()
            } else {
                PluginHealth::degraded("calls plugin not yet initialized")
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
        PluginHealthStatus, PluginStorageBackend, PluginStoreHandle, SqlParam, SqlRow,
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
            CALLS_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "PluginStorageBackend trait signature ties return lifetime to &self"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_calls_"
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
    fn manifest_migrations_routes_and_tools_follow_rules() {
        let plugin = CallsPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, CALLS_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some(opensecond_api::paths::CALLS));
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_calls_events"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));

        let router = plugin.register_routes(PluginRouter::new());
        let doc = router.into_inner().into_openapi();
        assert_eq!(doc.paths.paths.len(), 6);
        for path in [
            "/api/calls",
            "/api/calls/record",
            "/api/calls/in",
            "/api/calls/live",
            "/api/calls/{id}/transcript",
            "/api/calls/{id}/live",
        ] {
            assert!(
                doc.paths.paths.contains_key(path),
                "missing calls route {path}"
            );
        }

        let mut registrar = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut registrar).unwrap();
        let tools = registrar.into_tools();
        let mac_record = tools
            .iter()
            .find(|t| t.tool.name() == "mac_record")
            .expect("mac_record registered");
        let schema = mac_record.tool.input_schema();
        assert!(
            schema["properties"]["action"]
                .to_string()
                .contains(r##""$ref":"#/$defs/RecordWhat""##),
            "{schema}"
        );
        assert!(schema["$defs"]["RecordWhat"]["enum"].is_array());
    }

    #[tokio::test]
    async fn init_and_telemetry_transition_health_to_healthy() {
        let plugin = CallsPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let now = "2026-10-31T10:00:00Z".parse().unwrap();
        let store = Arc::new(MockStore::default());
        let ctx = PluginContext::builder(CALLS_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(now)))
            .with_time_zone(TimeZone::UTC)
            .with_plugin_store(PluginStoreHandle::new(store))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let telemetry = plugin.state.telemetry().unwrap();
        telemetry
            .record(
                "evt-1".to_owned(),
                "2026-10-31-abcdef",
                "recorded",
                None,
                now,
            )
            .await
            .unwrap();
        assert_eq!(telemetry.count().await.unwrap(), 1);
    }
}
