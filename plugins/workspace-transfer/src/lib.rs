//! Built-in Sealed Workspace Transfer microkernel plugin (`opensecond-plugin-workspace-transfer`).
//!
//! Owns `OSWT` AEAD-encrypted workspace export/restore archives, single-use transfer ticket
//! minting/redemption, signed primary-role handover, streaming SSE migration jobs, pre-boot
//! join-primary execution, and all `/api/workspace/*` HTTP routes.

pub mod archive;
pub mod crypto;
pub mod host;
mod http;
mod routes;
pub mod service;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, OpenSecondPlugin, PluginContext, PluginError, PluginHealth,
    PluginManifest, PluginRouter, PluginSlotKind, UiSlotDecl,
};

pub use crate::host::{
    ExportAuth, NoWorkspaceHooks, NoWorkspaceStorage, WorkspaceHooks, WorkspaceIdentity,
    WorkspaceStorage, WorkspaceStorageError,
};
pub use crate::service::{
    JoinPrimaryParams, WorkspaceTransferDeps, WorkspaceTransferError, WorkspaceTransferService,
    run_join_primary,
};

/// Canonical plugin identifier for Sealed Workspace Transfer.
pub const WORKSPACE_TRANSFER_PLUGIN_ID: &str = "workspace-transfer";

const CAPABILITIES: &[Capability] = &[Capability::RegisterRoutes];

const HOOKS: &[HookKind] = &[];

const UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("workspace-transfer"),
    title: Cow::Borrowed("Workspace Transfer"),
    description: Some(Cow::Borrowed(
        "Sealed workspace export, atomic restore, primary handover, and migration progress.",
    )),
    route: Some(Cow::Borrowed("/api/workspace/transfer-code")),
    priority: 85,
}];

/// Static microkernel manifest declared by [`WorkspaceTransferPlugin`].
pub const WORKSPACE_TRANSFER_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(WORKSPACE_TRANSFER_PLUGIN_ID),
    name: Cow::Borrowed("Workspace Transfer"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Sealed workspace export, atomic restore, primary handover, and streaming migrations.",
    ),
    capabilities: Cow::Borrowed(CAPABILITIES),
    hooks: Cow::Borrowed(HOOKS),
    migrations: Cow::Borrowed(&[]),
    ui_slots: Cow::Borrowed(UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

#[derive(Debug, Default)]
struct PluginInner {
    initialized: AtomicBool,
    service: OnceLock<WorkspaceTransferService>,
}

/// Shared handle passed into `/api/workspace/*` route handlers.
#[derive(Clone, Debug, Default)]
pub(crate) struct WorkspaceTransferPluginState {
    inner: Arc<PluginInner>,
}

impl WorkspaceTransferPluginState {
    fn bind_service(&self, service: WorkspaceTransferService) {
        drop(self.inner.service.set(service));
    }

    pub(crate) fn service(&self) -> Option<&WorkspaceTransferService> {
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

/// Built-in OpenSecond microkernel plugin owning `/api/workspace/*`.
#[derive(Clone, Debug, Default)]
pub struct WorkspaceTransferPlugin {
    state: WorkspaceTransferPluginState,
}

impl WorkspaceTransferPlugin {
    /// Creates an unbound [`WorkspaceTransferPlugin`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the kernel-backed [`WorkspaceTransferService`] used by `/api/workspace/*`.
    pub fn bind_service(&self, service: WorkspaceTransferService) {
        self.state.bind_service(service);
    }

    /// Returns the bound [`WorkspaceTransferService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&WorkspaceTransferService> {
        self.state.service()
    }
}

impl OpenSecondPlugin for WorkspaceTransferPlugin {
    fn manifest(&self) -> &PluginManifest {
        &WORKSPACE_TRANSFER_MANIFEST
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        self.state.mark_initialized();
        Box::pin(async { Ok(()) })
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/workspace")
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.state.clone()))
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        let ready = self.state.is_initialized() && self.state.is_bound();
        Box::pin(async move {
            if ready {
                PluginHealth::healthy()
            } else {
                PluginHealth::degraded(
                    "Workspace Transfer plugin waiting for initialization and service binding.",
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
    fn manifest_and_routes_follow_contract() {
        let plugin = WorkspaceTransferPlugin::new();
        assert!(is_valid_plugin_id(&plugin.manifest().id));
        assert_eq!(plugin.manifest().id, WORKSPACE_TRANSFER_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some("/api/workspace"));
        assert!(plugin.manifest().default_enabled);

        let doc = plugin
            .register_routes(PluginRouter::new())
            .into_inner()
            .into_openapi();
        assert_eq!(doc.paths.paths.len(), 7);
        for path in [
            "/api/workspace/transfer-code",
            "/api/workspace/export",
            "/api/workspace/restore",
            "/api/workspace/handover",
            "/api/workspace/migrations",
            "/api/workspace/migrations/{id}",
            "/api/workspace/migrations/{id}/events",
        ] {
            assert!(doc.paths.paths.contains_key(path), "missing route {path}");
        }
    }

    #[tokio::test]
    async fn health_is_degraded_until_initialized_and_bound() {
        let plugin = WorkspaceTransferPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);
    }
}
