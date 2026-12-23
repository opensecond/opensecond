//! Built-in Connections & Spaces microkernel plugin (`opensecond-plugin-connections`).
//!
//! Owns the composite connections view, Space isolation, action gate, vault, OAuth auth broker,
//! IMAP/MCP/Google Drive connectors, inbound MCP gateway helpers, `/api/connections/*`,
//! `/api/spaces/*`, and all 9 Google Drive / MCP server tools.

pub mod access;
pub mod apps;
pub mod auth;
pub mod browse;
pub mod calendar;
pub mod catalog;
pub mod dependencies;
pub mod gate;
pub mod gdrive;
pub mod host;
mod http;
pub mod imap;
pub mod inbound;
pub mod library;
pub mod lifecycle;
pub mod mcp;
mod migrate;
pub mod routes;
pub mod routing;
pub mod secrets;
pub mod service;
pub mod tools;
pub mod vault;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_api::paths;
use opensecond_plugin_sdk::{
    Capability, HookKind, MigrationMeta, OpenSecondPlugin, PluginContext, PluginError,
    PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    PluginToolRegistrar, UiSlotDecl,
};

pub use crate::host::{
    AlertTaskSpec, AlertTaskUpdate, ConnectionHost, ConnectionOutage, ConnectionStorage,
    ConnectionStorageError, ConnectorRequest, DependencyLink, HostChromeProfile,
    HostJisrConnection, HostMacHealth, HostPool, HostProviderInstance, HostSwitchMcpServer,
    HostWhatsAppConnection, InboundClient, LedgerCounts, LedgerEntry, LedgerRow, LegacyMailAccount,
    LinkOrigin, NewConnectorRequest, NewInboundClient, NewSpace, PlanStepRecord, SpaceChange,
    SpaceRemoval, StoredConnectionState, StoredConnector, StoredConnectorRouting, StoredPolicy,
    SubjectKind, TaskPlanRecord, TaskSummaryRecord,
};
pub use crate::library::Added;
pub use crate::service::{
    Admission, ConnectionDeps, ConnectionError, ConnectionParts, ConnectionService, Pass,
    SpaceError,
};
pub use opensecond_connector_core::ConnectionMeta;

/// Canonical plugin identifier for Connections & Spaces.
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
        "Composite connections view, Space isolation, action gate, vault, OAuth broker, \
         IMAP/MCP/Drive connectors, and /api/connections/* + /api/spaces/* routes.",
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
    service: OnceLock<ConnectionService>,
}

/// Shared handle passed into routes and MCP tools; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct ConnectionsPluginState {
    inner: Arc<ConnectionsPluginInner>,
}

impl ConnectionsPluginState {
    fn bind_service(&self, service: ConnectionService) {
        drop(self.inner.service.set(service));
    }

    pub(crate) fn service(&self) -> Option<&ConnectionService> {
        self.inner.service.get()
    }

    fn mark_initialized(&self) {
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn is_initialized(&self) -> bool {
        self.inner.initialized.load(Ordering::Acquire)
    }

    fn is_bound(&self) -> bool {
        self.inner.service.get().is_some()
    }
}

/// Built-in OpenSecond microkernel plugin owning Connections & Spaces.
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

    /// Binds the kernel-backed [`ConnectionService`] used by routes and MCP tools.
    pub fn bind_service(&self, service: ConnectionService) {
        self.state.bind_service(service);
    }

    /// Returns the bound [`ConnectionService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&ConnectionService> {
        self.state.service()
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
                    "Connections plugin waiting for initialization and service binding.",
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
            "/api/spaces",
            "/api/spaces/{id}",
            "/api/connections",
            "/api/connections/events",
            "/api/connections/{id}",
            "/api/connections/{id}/activity",
            "/api/connections/{id}/dependencies",
            "/api/connections/{id}/reauth",
            "/api/connections/oauth/start",
            "/api/connections/oauth/callback",
            "/api/connections/flows/{flowId}",
            "/api/connections/mcp/probe",
            "/api/connections/mcp",
            "/api/connections/imap",
            "/api/connections/connectors/{connector}/routing",
            "/api/connections/catalog",
            "/api/connections/suggestions",
            "/api/connections/requests",
            "/api/connections/requests/{id}",
        ] {
            assert!(
                doc.paths.paths.contains_key(path),
                "missing connections route {path}"
            );
        }
        assert_eq!(doc.paths.paths.len(), 19);

        let mut registrar = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut registrar).unwrap();
        let tools = registrar.into_tools();
        assert_eq!(tools.len(), 9);
        for name in [
            "gdrive_list",
            "gdrive_search",
            "gdrive_read",
            "gdrive_create_doc",
            "gdrive_update_doc",
            "gdrive_share",
            "gdrive_trash",
            "mcp_tools",
            "mcp_call",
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
