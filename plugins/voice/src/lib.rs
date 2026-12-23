//! Built-in Voice Calls & Dictation microkernel plugin (`opensecond-plugin-voice`).
//!
//! Owns realtime voice call sessions (`POST /api/voice/session`), chat-bridged voice asks
//! (`POST /api/voice/ask`), call completion reports and follow-up events (`POST /api/voice/done`),
//! streaming dictation transcription (`POST /api/transcribe`), and bounded session telemetry in
//! `plugin_voice_sessions`.

pub mod host;
pub mod provider;
pub mod service;

mod routes;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_core::RoomId;
use opensecond_plugin_sdk::{
    Capability, HookKind, KernelEventPublisher, MigrationMeta, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    UiSlotDecl,
};

use crate::host::VoiceTelemetryStore;

pub use crate::host::{
    MemoryVoiceStorage, NoVoiceTalkBridge, VoiceAskOutcome, VoiceStorage, VoiceStorageError,
    VoiceTalkBridge, VoiceTalkError,
};
pub use crate::provider::{
    KEY_FILE, NoVoice, OpenAiConfig, OpenAiVoice, RealtimeVoice, SpeechToText, VoiceError, VoiceKey,
};
pub use crate::service::{VoiceConfig, VoiceFailure, VoiceParts, VoiceService};

/// Canonical plugin identifier for Voice Calls & Dictation.
pub const VOICE_PLUGIN_ID: &str = "voice";

const VOICE_CAPABILITIES: &[Capability] = &[
    Capability::ReadRooms,
    Capability::ReadTurns,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const VOICE_HOOKS: &[HookKind] = &[];

const VOICE_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("voice_tables"),
}];

const VOICE_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("voice-settings"),
    title: Cow::Borrowed("Voice & Dictation"),
    description: Some(Cow::Borrowed(
        "Realtime voice call sessions, dictation transcription, and session telemetry.",
    )),
    route: Some(Cow::Borrowed("/api/voice")),
    priority: 45,
}];

/// Static microkernel manifest declared by [`VoicePlugin`].
pub const VOICE_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(VOICE_PLUGIN_ID),
    name: Cow::Borrowed("Voice & Dictation"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Realtime voice calls, chat-bridged voice questions, follow-up call events, and \
         streaming dictation transcription.",
    ),
    capabilities: Cow::Borrowed(VOICE_CAPABILITIES),
    hooks: Cow::Borrowed(VOICE_HOOKS),
    migrations: Cow::Borrowed(VOICE_MIGRATIONS),
    ui_slots: Cow::Borrowed(VOICE_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_voice_tables.sql");

#[derive(Debug, Default)]
struct VoicePluginInner {
    initialized: AtomicBool,
    service: OnceLock<VoiceService>,
    talk: OnceLock<Arc<dyn VoiceTalkBridge>>,
    ctx: OnceLock<PluginContext>,
    telemetry: OnceLock<(VoiceTelemetryStore, Option<KernelEventPublisher>)>,
}

/// Shared handle passed into voice routes; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct VoicePluginState {
    inner: Arc<VoicePluginInner>,
}

impl VoicePluginState {
    pub(crate) fn service(&self) -> Option<VoiceService> {
        self.inner.service.get().cloned()
    }

    pub(crate) fn service_ref(&self) -> Option<&VoiceService> {
        self.inner.service.get()
    }

    pub(crate) fn talk(&self) -> Option<Arc<dyn VoiceTalkBridge>> {
        self.inner.talk.get().cloned()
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

    fn bind_service(&self, service: VoiceService) {
        if let Some(ctx) = self.inner.ctx.get() {
            service.attach_context(ctx.clone());
        }
        if let Some((store, events)) = self.inner.telemetry.get() {
            service.attach_telemetry(store.clone(), events.clone());
        }
        drop(self.inner.service.set(service));
    }

    fn bind_talk(&self, talk: Arc<dyn VoiceTalkBridge>) {
        drop(self.inner.talk.set(talk));
    }

    fn init(&self, ctx: &PluginContext) {
        if let Some(service) = self.inner.service.get() {
            service.attach_context(ctx.clone());
        }
        drop(self.inner.ctx.set(ctx.clone()));
        if let Ok(store) = ctx.plugin_store() {
            let telemetry_store = VoiceTelemetryStore::new(store.clone());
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
            PluginHealth::degraded("voice plugin not initialized")
        }
    }
}

/// Built-in OpenSecond microkernel plugin owning Voice Calls & Dictation.
#[derive(Clone, Debug, Default)]
pub struct VoicePlugin {
    state: VoicePluginState,
}

impl VoicePlugin {
    /// Creates a new uninitialized [`VoicePlugin`] ready for [`OpenSecondPlugin`] boot.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the live [`VoiceService`] backing HTTP routes.
    pub fn bind_service(&self, service: VoiceService) {
        self.state.bind_service(service);
    }

    /// Binds the [`VoiceTalkBridge`] forwarding voice asks into the conversation loop.
    pub fn bind_talk(&self, talk: Arc<dyn VoiceTalkBridge>) {
        self.state.bind_talk(talk);
    }

    /// Returns the bound [`VoiceService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&VoiceService> {
        self.state.service_ref()
    }

    /// Returns `true` after [`OpenSecondPlugin::init`] has succeeded.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.state.inner.initialized.load(Ordering::Acquire)
    }
}

impl OpenSecondPlugin for VoicePlugin {
    fn manifest(&self) -> &PluginManifest {
        &VOICE_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "voice_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.state.init(ctx);
            Ok(())
        })
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/voice")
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
            VOICE_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "PluginStorageBackend::table_prefix returns &str"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_voice_"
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
                        [("session_id".to_owned(), Value::String(id))]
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
        let plugin = VoicePlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, VOICE_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some("/api/voice"));
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_voice_sessions"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));
        assert!(!plugin.register_routes(PluginRouter::new()).is_empty());
    }

    #[tokio::test]
    async fn init_and_telemetry_transition_health_to_healthy() {
        let plugin = VoicePlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let store = Arc::new(MockStore::default());
        let ctx = PluginContext::builder(VOICE_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(
                "2026-10-21T10:00:00Z".parse().unwrap(),
            )))
            .with_time_zone(TimeZone::UTC)
            .with_plugin_store(PluginStoreHandle::new(store))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let telemetry = VoiceTelemetryStore::new(ctx.plugin_store().unwrap().clone());
        telemetry
            .record(
                "s-1".to_owned(),
                "voice_session_started",
                None,
                None,
                None,
                1,
            )
            .await
            .unwrap();
        assert_eq!(telemetry.count().await.unwrap(), 1);

        let mem = Arc::new(MemoryVoiceStorage::new());
        let svc = VoiceService::new(VoiceParts {
            speech: Arc::new(NoVoice),
            realtime: Arc::new(NoVoice),
            storage: mem.clone(),
            clock: Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap())),
            zone: TimeZone::UTC,
            config: VoiceConfig::default(),
        });
        plugin.bind_service(svc.clone());
        assert!(!svc.ready().await);
        svc.done(65.0, Some("clean"), "Me: hello there", RoomId::MAIN)
            .await
            .unwrap();
        assert!(svc.last_call().await.unwrap().is_some());
        assert_eq!(mem.events().len(), 1);
    }
}
