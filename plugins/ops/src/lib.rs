//! Built-in **Report to Ops** microkernel plugin (`opensecond-plugin-ops`).
//!
//! Captures privacy-checked server-side message forensics, posts structured incident cards into
//! the resolved `#ops` channel (waking the Ops teammate cleanly), deduplicates active reports,
//! supports forward-only status transitions (`open -> investigating -> resolved`), and keeps
//! quiet `ops_report_receipt` pills synchronized on reported messages.

mod routes;
mod service;
mod storage;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, MigrationMeta, OpenSecondPlugin, PluginContext, PluginError,
    PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginToolRegistrar,
};

use crate::service::OpsReportService;
use crate::storage::OpsPluginStore;

/// Canonical plugin identifier for Report to Ops.
pub const OPS_PLUGIN_ID: &str = "ops";

const OPS_CAPABILITIES: &[Capability] = &[
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
    Capability::ReportIncidents,
];

const OPS_HOOKS: &[HookKind] = &[];

const OPS_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("ops_reports"),
}];

/// Static microkernel manifest declared by [`OpsPlugin`].
pub const OPS_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(OPS_PLUGIN_ID),
    name: Cow::Borrowed("Report to Ops"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Report any message to #ops with server-collected forensics, deduplication, and receipts.",
    ),
    capabilities: Cow::Borrowed(OPS_CAPABILITIES),
    hooks: Cow::Borrowed(OPS_HOOKS),
    migrations: Cow::Borrowed(OPS_MIGRATIONS),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: None,
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_ops_reports.sql");

#[derive(Clone, Debug, Default)]
pub(crate) struct OpsPluginState {
    service: Arc<OnceLock<OpsReportService>>,
}

impl OpsPluginState {
    pub(crate) fn service(&self) -> Option<OpsReportService> {
        self.service.get().cloned()
    }

    fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = OpsPluginStore::new(ctx.plugin_store()?.clone());
        let host = ctx.ops_host_arc()?;
        let events = ctx.event_publisher().ok().cloned();
        let service = OpsReportService::new(store, host, ctx.clock_arc(), events);
        drop(self.service.set(service));
        Ok(())
    }

    fn health(&self) -> PluginHealth {
        if self.service.get().is_some() {
            PluginHealth::healthy()
        } else {
            PluginHealth::degraded("ops plugin not initialized")
        }
    }
}

/// Built-in Report to Ops microkernel plugin.
#[derive(Clone, Debug, Default)]
pub struct OpsPlugin {
    state: OpsPluginState,
}

impl OpsPlugin {
    /// Creates an uninitialized Report to Ops plugin instance.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl OpenSecondPlugin for OpsPlugin {
    fn manifest(&self) -> &PluginManifest {
        &OPS_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "ops_reports", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.state.init(ctx) })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registry, &self.state)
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
