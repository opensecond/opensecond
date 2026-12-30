//! Built-in External `SaaS` Connectors & App Browse microkernel plugin
//! (`opensecond-plugin-connections`).
//!
//! Owns the App Browse catalog (`/api/connections/catalog`, `/api/connections/suggestions`,
//! `/api/connections/requests`, `/api/connections/requests/{id}`), Google Drive connector and
//! its 7 MCP tools, IMAP/SMTP connector, and cloud calendar connector (Google Calendar / Outlook),
//! talking to Core through the narrow [`port::ConnectionsCorePort`] trait.

pub mod browse;
pub mod calendar;
pub mod gdrive;
pub mod imap;
pub mod port;
pub mod routes;
pub mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_api::connection_catalog::{CatalogPage, CatalogQuery};
use opensecond_api::connections::{ConnectionDiscovery, ConnectionView, ImapConnectRequest};
use opensecond_api::paths;
use opensecond_core::SpaceId;
use opensecond_plugin_sdk::{
    Capability, HookKind, MigrationMeta, OpenSecondPlugin, PluginContext, PluginError,
    PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    PluginToolRegistrar, UiSlotDecl,
};
use serde_json::Value;

pub use crate::calendar::NewEvent;
pub use crate::port::{
    ConnectionsCorePort, PortConnectorRequest, PortEndpoints, PortError, PortNewConnectorRequest,
    PortStorageError, PortStoredConnectionState, PortStoredConnector,
};

/// Canonical plugin identifier for Connections (`SaaS` connectors + App Browse catalog).
pub const CONNECTIONS_PLUGIN_ID: &str = "connections";

const CONNECTIONS_CAPABILITIES: &[Capability] = &[
    Capability::RegisterRoutes,
    Capability::RegisterTools,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const CONNECTIONS_HOOKS: &[HookKind] = &[];

const CONNECTIONS_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("connections_tables"),
}];

const CONNECTIONS_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("connections-plane"),
    title: Cow::Borrowed("Connections"),
    description: Some(Cow::Borrowed(
        "Apps, MCP servers, AI accounts, devices, Space isolation, and action policies.",
    )),
    route: Some(Cow::Borrowed(paths::CONNECTIONS)),
    priority: 20,
}];

/// Static microkernel manifest declared by [`ConnectionsPlugin`].
pub const CONNECTIONS_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(CONNECTIONS_PLUGIN_ID),
    name: Cow::Borrowed("Connections"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "External SaaS connectors (Google Drive, IMAP/SMTP, cloud calendar) and the App Browse \
         catalog routes.",
    ),
    capabilities: Cow::Borrowed(CONNECTIONS_CAPABILITIES),
    hooks: Cow::Borrowed(CONNECTIONS_HOOKS),
    migrations: Cow::Borrowed(CONNECTIONS_MIGRATIONS),
    ui_slots: Cow::Borrowed(CONNECTIONS_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_connections_tables.sql");

#[derive(Debug, Default)]
struct ConnectionsPluginInner {
    initialized: AtomicBool,
    port: OnceLock<Arc<dyn ConnectionsCorePort>>,
}

/// Shared handle passed into routes and MCP tools; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct ConnectionsPluginState {
    inner: Arc<ConnectionsPluginInner>,
}

impl ConnectionsPluginState {
    fn bind_port(&self, port: Arc<dyn ConnectionsCorePort>) {
        drop(self.inner.port.set(port));
    }

    pub(crate) fn port(&self) -> Option<&dyn ConnectionsCorePort> {
        self.inner.port.get().map(Arc::as_ref)
    }

    pub(crate) fn port_arc(&self) -> Option<Arc<dyn ConnectionsCorePort>> {
        self.inner.port.get().cloned()
    }

    fn mark_initialized(&self) {
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn is_initialized(&self) -> bool {
        self.inner.initialized.load(Ordering::Acquire)
    }

    fn is_bound(&self) -> bool {
        self.inner.port.get().is_some()
    }
}

/// Handle registered in the host's service map allowing Core routes and services to invoke
/// the plugin's `SaaS` connectors and App Browse catalog when enabled.
#[derive(Clone, Debug)]
pub struct ConnectionsPluginHandle {
    port: Arc<dyn ConnectionsCorePort>,
}

impl ConnectionsPluginHandle {
    /// Creates a handle wrapping `port`.
    #[must_use]
    pub fn new(port: Arc<dyn ConnectionsCorePort>) -> Self {
        Self { port }
    }

    /// Queries the App Browse catalog.
    ///
    /// # Errors
    ///
    /// [`PortError`] for invalid filters or storage errors.
    pub async fn catalog(&self, query: &CatalogQuery) -> Result<CatalogPage, PortError> {
        browse::catalog(self.port.as_ref(), query).await
    }

    /// Validates and connects an `IMAP`/`SMTP` mailbox.
    ///
    /// # Errors
    ///
    /// [`PortError`] for invalid configuration, rejected credentials, or upstream failures.
    pub async fn connect_imap(
        &self,
        request: &ImapConnectRequest,
    ) -> Result<ConnectionView, PortError> {
        imap::connect_imap(self.port.as_ref(), request).await
    }

    /// Runs read-only `IMAP` folder discovery for `stored`.
    pub async fn discover_imap(
        &self,
        stored: &PortStoredConnector,
        paused: bool,
    ) -> (Option<ConnectionDiscovery>, bool) {
        imap::discover_imap(self.port.as_ref(), stored, paused).await
    }

    /// Validates an `IMAP` folder `scope` JSON value.
    ///
    /// # Errors
    ///
    /// Error description if invalid.
    pub fn validate_imap_scope(&self, scope: &Value) -> Result<(), String> {
        imap::validate_imap_scope(scope).map_err(|e| e.to_string())
    }

    /// Resolves which `IMAP` connection id a tool call targets.
    pub async fn resolve_imap(&self, explicit: Option<&str>, space: SpaceId) -> Option<String> {
        imap::resolve_imap(self.port.as_ref(), explicit, space).await
    }

    /// Lists `IMAP` folders with message and unread counts.
    ///
    /// # Errors
    ///
    /// Connector error string.
    pub async fn imap_list_folders(&self, id: &str) -> Result<String, String> {
        imap::imap_list_folders(self.port.as_ref(), id).await
    }

    /// Reads recent `IMAP` messages from `folder`.
    ///
    /// # Errors
    ///
    /// Connector or scope error string.
    pub async fn imap_read(
        &self,
        id: &str,
        folder: Option<&str>,
        limit: Option<u32>,
    ) -> Result<String, String> {
        imap::imap_read(self.port.as_ref(), id, folder, limit).await
    }

    /// Searches messages in a scoped `IMAP` folder.
    ///
    /// # Errors
    ///
    /// Connector or scope error string.
    pub async fn imap_search(&self, id: &str, payload: Value) -> Result<String, String> {
        imap::imap_search(self.port.as_ref(), id, payload).await
    }

    /// Saves a draft message to the connection's drafts folder.
    ///
    /// # Errors
    ///
    /// Connector error string.
    pub async fn imap_draft(&self, id: &str, payload: Value) -> Result<String, String> {
        imap::imap_draft(self.port.as_ref(), id, payload).await
    }

    /// Sends an email over `SMTP`.
    ///
    /// # Errors
    ///
    /// Connector error string.
    pub async fn imap_send(&self, id: &str, payload: Value) -> Result<String, String> {
        imap::imap_send(self.port.as_ref(), id, payload).await
    }

    /// Runs read-only Google Drive folder discovery for `stored`.
    pub async fn discover_gdrive(
        &self,
        stored: &PortStoredConnector,
        paused: bool,
    ) -> (Option<ConnectionDiscovery>, bool) {
        gdrive::discover_gdrive(self.port.as_ref(), stored, paused).await
    }

    /// Validates a Google Drive folder `scope` JSON value.
    ///
    /// # Errors
    ///
    /// Error description if invalid.
    pub fn validate_gdrive_scope(&self, scope: &Value) -> Result<(), String> {
        gdrive::validate_gdrive_scope(scope).map_err(|e| e.to_string())
    }

    /// Resolves which Google Drive connection id a tool call targets.
    pub async fn resolve_gdrive(&self, explicit: Option<&str>, space: SpaceId) -> Option<String> {
        gdrive::resolve_gdrive(self.port.as_ref(), explicit, space).await
    }

    /// Returns the first usable cloud calendar connection for `space`.
    pub async fn cloud_calendar(&self, space: SpaceId) -> Option<PortStoredConnector> {
        calendar::cloud_calendar(self.port.as_ref(), space).await
    }

    /// Lists upcoming events from `stored` for the next `days`.
    ///
    /// # Errors
    ///
    /// Connector error string.
    pub async fn calendar_upcoming(
        &self,
        stored: &PortStoredConnector,
        days: u32,
    ) -> Result<String, String> {
        calendar::calendar_upcoming(self.port.as_ref(), stored, days).await
    }

    /// Adds an event to `stored`.
    ///
    /// # Errors
    ///
    /// Connector error string.
    pub async fn calendar_add(
        &self,
        stored: &PortStoredConnector,
        event: &NewEvent,
    ) -> Result<String, String> {
        calendar::calendar_add(self.port.as_ref(), stored, event).await
    }
}

/// Built-in OpenSecond microkernel plugin owning external `SaaS` connectors and App Browse.
#[derive(Clone, Debug, Default)]
pub struct ConnectionsPlugin {
    state: ConnectionsPluginState,
}

impl ConnectionsPlugin {
    /// Creates an unbound [`ConnectionsPlugin`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the Core port used by browse routes, `SaaS` connectors, and Google Drive tools.
    pub fn bind_port(&self, port: Arc<dyn ConnectionsCorePort>) {
        self.state.bind_port(port);
    }

    /// Returns a [`ConnectionsPluginHandle`] once bound.
    #[must_use]
    pub fn handle(&self) -> Option<ConnectionsPluginHandle> {
        self.state.port_arc().map(ConnectionsPluginHandle::new)
    }
}

impl OpenSecondPlugin for ConnectionsPlugin {
    fn manifest(&self) -> &PluginManifest {
        &CONNECTIONS_MANIFEST
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration {
            version: 1,
            name: "connections_tables".to_owned(),
            sql: MIGRATION_0001.to_owned(),
        }]
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        self.state.mark_initialized();
        Box::pin(async { Ok(()) })
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some(paths::CONNECTIONS)
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.state.clone()))
    }

    fn register_tools(&self, registrar: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registrar, &self.state)
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        let ready = self.state.is_initialized() && self.state.is_bound();
        Box::pin(async move {
            if ready {
                PluginHealth::healthy()
            } else {
                PluginHealth::degraded(
                    "Connections plugin waiting for initialization and port binding.",
                )
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use opensecond_plugin_sdk::{PluginHealthStatus, is_valid_plugin_id};

    use super::*;

    #[test]
    fn manifest_migrations_routes_and_tools_follow_contract() {
        let plugin = ConnectionsPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert_eq!(manifest.id, CONNECTIONS_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some(paths::CONNECTIONS));
        assert!(manifest.default_enabled);
        assert_eq!(plugin.migrations().len(), 1);
        assert!(MIGRATION_0001.contains("plugin_connections_events"));

        let router = plugin.register_routes(PluginRouter::new());
        let doc = router.into_inner().into_openapi();
        for path in [
            "/api/connections/catalog",
            "/api/connections/suggestions",
            "/api/connections/requests",
            "/api/connections/requests/{id}",
        ] {
            assert!(
                doc.paths.paths.contains_key(path),
                "missing connections browse route {path}"
            );
        }
        assert_eq!(doc.paths.paths.len(), 4);

        let mut registrar = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut registrar).unwrap();
        let tools = registrar.into_tools();
        assert_eq!(tools.len(), 7);
        for name in [
            "gdrive_list",
            "gdrive_search",
            "gdrive_read",
            "gdrive_create_doc",
            "gdrive_update_doc",
            "gdrive_share",
            "gdrive_trash",
        ] {
            assert!(
                tools.iter().any(|t| t.tool.name() == name),
                "missing tool {name}"
            );
        }
    }

    #[tokio::test]
    async fn health_is_degraded_until_initialized_and_bound() {
        let plugin = ConnectionsPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);
    }
}
