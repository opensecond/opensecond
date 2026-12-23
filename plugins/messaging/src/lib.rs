//! Built-in Messaging Channels microkernel plugin (`opensecond-plugin-messaging`).
//!
//! Owns Slack, Gmail, IMAP, WhatsApp, voice notes, intake routing, send guardrails, the
//! `/api/whatsapp`, `/api/whatsapp/in`, `/wa/{token}`, and `/gmail/callback` routes, and all 18
//! messaging MCP tools.

pub mod context;
pub mod gmail;
pub mod guard;
pub mod hooks;
pub mod host;
mod http;
pub mod mac;
pub mod messages;
pub mod news;
pub mod router;
pub mod secrets;
pub mod service;
pub mod slack;
pub mod voice_notes;
pub mod web;
pub mod whatsapp;
pub mod whatsapp_web;

mod routes;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, MigrationMeta, OpenSecondPlugin, PluginContext, PluginError,
    PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    PluginToolRegistrar, UiSlotDecl,
};

pub use crate::host::{
    ConnectorRoutingRule, IntakeRoutingStorage, IntakeSnapshotData, MailStorage,
    MessagingConnectionHost, MessagingCoreStorage, MessagingRoomStore, MessagingSettings,
    MessagingStorageError, MessagingTelemetryStore, NewWaSentRecord, NoMessagingConnectionHost,
    NoSignalDispatcher, SettingKey, SignalDispatcher, SlackStorage, VoiceNoteOutcome,
    VoiceNoteStorage, WaChatChange, WhatsAppStorage,
};
pub use crate::service::{Messaging, MessagingDeps, MessagingParts};

/// Canonical plugin identifier for Messaging Channels.
pub const MESSAGING_PLUGIN_ID: &str = "messaging";

const MESSAGING_CAPABILITIES: &[Capability] = &[
    Capability::ReadRooms,
    Capability::RegisterRoutes,
    Capability::RegisterTools,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const MESSAGING_HOOKS: &[HookKind] = &[];

const MESSAGING_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("messaging_tables"),
}];

const MESSAGING_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("messaging-settings"),
    title: Cow::Borrowed("Messaging Channels"),
    description: Some(Cow::Borrowed(
        "Slack, Gmail, IMAP, WhatsApp, voice notes, and outbound send guardrails.",
    )),
    route: Some(Cow::Borrowed("/api/whatsapp")),
    priority: 60,
}];

/// Static microkernel manifest declared by [`MessagingPlugin`].
pub const MESSAGING_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(MESSAGING_PLUGIN_ID),
    name: Cow::Borrowed("Messaging Channels"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Slack, Gmail, IMAP, WhatsApp, and voice-note channel adapters behind the kernel event \
         and guardrail seams.",
    ),
    capabilities: Cow::Borrowed(MESSAGING_CAPABILITIES),
    hooks: Cow::Borrowed(MESSAGING_HOOKS),
    migrations: Cow::Borrowed(MESSAGING_MIGRATIONS),
    ui_slots: Cow::Borrowed(MESSAGING_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_messaging_tables.sql");

#[derive(Debug, Default)]
struct MessagingPluginInner {
    initialized: AtomicBool,
    messaging: OnceLock<Messaging>,
    connections: OnceLock<Arc<dyn MessagingConnectionHost>>,
    telemetry: OnceLock<MessagingTelemetryStore>,
}

/// Shared handle passed into messaging routes and tools; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct MessagingPluginState {
    inner: Arc<MessagingPluginInner>,
}

impl MessagingPluginState {
    pub(crate) fn messaging(&self) -> Option<Messaging> {
        self.inner.messaging.get().cloned()
    }

    pub(crate) fn messaging_ref(&self) -> Option<&Messaging> {
        self.inner.messaging.get()
    }

    pub(crate) fn connections(&self) -> Arc<dyn MessagingConnectionHost> {
        self.inner
            .connections
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(NoMessagingConnectionHost))
    }

    fn bind_services(&self, messaging: Messaging, connections: Arc<dyn MessagingConnectionHost>) {
        drop(self.inner.messaging.set(messaging));
        drop(self.inner.connections.set(connections));
    }

    fn init(&self, ctx: &PluginContext) {
        if let Ok(store) = ctx.plugin_store() {
            drop(
                self.inner
                    .telemetry
                    .set(MessagingTelemetryStore::new(store.clone())),
            );
        }
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn is_initialized(&self) -> bool {
        self.inner.initialized.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn telemetry(&self) -> Option<MessagingTelemetryStore> {
        self.inner.telemetry.get().cloned()
    }
}

/// Built-in Messaging Channels plugin registered into `PluginRegistry`.
#[derive(Clone, Debug, Default)]
pub struct MessagingPlugin {
    state: MessagingPluginState,
}

impl MessagingPlugin {
    /// Creates a new Messaging plugin instance awaiting `bind_services`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the constructed [`Messaging`] service and [`MessagingConnectionHost`].
    pub fn bind_services(
        &self,
        messaging: Messaging,
        connections: Arc<dyn MessagingConnectionHost>,
    ) {
        self.state.bind_services(messaging, connections);
    }

    /// Returns the bound [`Messaging`] service, if available.
    #[must_use]
    pub fn service(&self) -> Option<&Messaging> {
        self.state.messaging_ref()
    }
}

impl OpenSecondPlugin for MessagingPlugin {
    fn manifest(&self) -> &PluginManifest {
        &MESSAGING_MANIFEST
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration {
            version: 1,
            name: "messaging_tables".to_owned(),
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
        Some("/api/whatsapp")
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move {
            if self.state.is_initialized() {
                PluginHealth::healthy()
            } else {
                PluginHealth::degraded("messaging plugin not yet initialized")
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
        PluginHealthStatus, PluginStorageBackend, PluginStoreHandle, SqlParam, SqlRow, ToolScope,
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
            MESSAGING_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "PluginStorageBackend trait signature ties return lifetime to &self"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_messaging_"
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
    fn manifest_migrations_routes_and_18_tools_follow_rules() {
        let plugin = MessagingPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, MESSAGING_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some("/api/whatsapp"));
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_messaging_events"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));

        let doc = plugin
            .register_routes(PluginRouter::new())
            .into_inner()
            .into_openapi();
        assert_eq!(doc.paths.paths.len(), 4);

        let mut registrar = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut registrar).unwrap();
        let tools = registrar.into_tools();
        assert_eq!(tools.len(), 18);
        for name in [
            "messages_chats",
            "messages_read",
            "messages_search",
            "replied",
            "slack_file",
        ] {
            let entry = tools.iter().find(|t| t.tool.name() == name).unwrap();
            assert_eq!(entry.scopes, vec![ToolScope::Room, ToolScope::Worker]);
        }
        for name in [
            "slack_send",
            "gmail_connect",
            "imap_list_folders",
            "imap_read",
            "imap_search",
            "imap_draft",
            "imap_send",
            "wa_group_reply",
            "wa_groups",
            "wa_chat_set",
            "wa_link",
            "wa_switch",
            "whatsapp_send",
        ] {
            let entry = tools.iter().find(|t| t.tool.name() == name).unwrap();
            assert_eq!(entry.scopes, vec![ToolScope::Room]);
        }
    }

    #[tokio::test]
    async fn init_and_telemetry_transition_health_to_healthy() {
        let plugin = MessagingPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let now = "2026-10-31T10:00:00Z".parse().unwrap();
        let store = Arc::new(MockStore::default());
        let ctx = PluginContext::builder(MESSAGING_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(now)))
            .with_time_zone(TimeZone::UTC)
            .with_plugin_store(PluginStoreHandle::new(store))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let telemetry = plugin.state.telemetry().unwrap();
        telemetry
            .record("evt-1".to_owned(), "slack", "ingested", None, now)
            .await
            .unwrap();
        assert_eq!(telemetry.count().await.unwrap(), 1);
    }
}
