//! Built-in Provisioning & Cloud VM microkernel plugin (`opensecond-plugin-provisioning`).
//!
//! Owns the self-hosted provider catalog (`DigitalOcean`, Hetzner, generic Linux), cloud-init and
//! command rendering, rollback-first provisioning runs with SSE progress streaming, zero-open-ports
//! managed cloud VM lifecycle, `/api/provisioning/*`, and `/api/cloud/vms/*` routes.

pub mod catalog;
pub mod cloud_vm;
pub mod host;
mod http;
pub mod probe;
mod routes;
pub mod service;
pub mod transport;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, OpenSecondPlugin, PluginContext, PluginError, PluginHealth,
    PluginManifest, PluginRouter, PluginSlotKind, UiSlotDecl,
};

pub use crate::cloud_vm::{CloudVmError, CloudVmService};
pub use crate::host::{
    CloudVmStorage, MemoryCloudVmStorage, MemoryProvisioningStorage, NoProvisioningLivePublisher,
    NoStateChangeNotifier, NoTransferCodeMinter, ProvisioningLivePublisher, ProvisioningStorage,
    ProvisioningStorageError, StateChangeNotifier, TransferCodeMinter,
};
pub use crate::service::{
    ProvisioningConfig, ProvisioningDeps, ProvisioningError, ProvisioningService,
};
pub use opensecond_provisioner::OrchestratorConfig;

/// Canonical plugin identifier for Provisioning & Cloud VM.
pub const PROVISIONING_PLUGIN_ID: &str = "provisioning";

const CAPABILITIES: &[Capability] = &[Capability::RegisterRoutes];

const HOOKS: &[HookKind] = &[];

const UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("provisioning"),
    title: Cow::Borrowed("Provisioning & Cloud VMs"),
    description: Some(Cow::Borrowed(
        "Self-hosted server provisioning and zero-open-ports managed cloud VM lifecycle.",
    )),
    route: Some(Cow::Borrowed("/api/provisioning/providers")),
    priority: 86,
}];

/// Static microkernel manifest declared by [`ProvisioningPlugin`].
pub const PROVISIONING_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(PROVISIONING_PLUGIN_ID),
    name: Cow::Borrowed("Provisioning & Cloud VMs"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Self-hosted server provisioning and zero-open-ports managed cloud VM lifecycle.",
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
    provisioning: OnceLock<ProvisioningService>,
    cloud_vm: OnceLock<CloudVmService>,
}

/// Shared handle passed into `/api/provisioning/*` and `/api/cloud/vms/*` routes.
#[derive(Clone, Debug, Default)]
pub(crate) struct ProvisioningPluginState {
    inner: Arc<PluginInner>,
}

impl ProvisioningPluginState {
    fn bind_services(&self, provisioning: ProvisioningService, cloud_vm: CloudVmService) {
        drop(self.inner.provisioning.set(provisioning));
        drop(self.inner.cloud_vm.set(cloud_vm));
    }

    pub(crate) fn provisioning(&self) -> Option<&ProvisioningService> {
        self.inner.provisioning.get()
    }

    pub(crate) fn cloud_vm(&self) -> Option<&CloudVmService> {
        self.inner.cloud_vm.get()
    }

    fn mark_initialized(&self) {
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn is_initialized(&self) -> bool {
        self.inner.initialized.load(Ordering::Acquire)
    }

    fn is_bound(&self) -> bool {
        self.inner.provisioning.get().is_some() && self.inner.cloud_vm.get().is_some()
    }
}

/// Built-in OpenSecond microkernel plugin owning `/api/provisioning/*` and `/api/cloud/vms/*`.
#[derive(Clone, Debug, Default)]
pub struct ProvisioningPlugin {
    state: ProvisioningPluginState,
}

impl ProvisioningPlugin {
    /// Creates an unbound [`ProvisioningPlugin`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the kernel-backed [`ProvisioningService`] and [`CloudVmService`].
    pub fn bind_services(&self, provisioning: ProvisioningService, cloud_vm: CloudVmService) {
        self.state.bind_services(provisioning, cloud_vm);
    }

    /// Returns the bound [`ProvisioningService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&ProvisioningService> {
        self.state.provisioning()
    }

    /// Returns the bound [`CloudVmService`], if available.
    #[must_use]
    pub fn cloud_vm(&self) -> Option<&CloudVmService> {
        self.state.cloud_vm()
    }
}

impl OpenSecondPlugin for ProvisioningPlugin {
    fn manifest(&self) -> &PluginManifest {
        &PROVISIONING_MANIFEST
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        self.state.mark_initialized();
        Box::pin(async { Ok(()) })
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/provisioning")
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
                    "Provisioning plugin waiting for initialization and service binding.",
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
        let plugin = ProvisioningPlugin::new();
        assert!(is_valid_plugin_id(&plugin.manifest().id));
        assert_eq!(plugin.manifest().id, PROVISIONING_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some("/api/provisioning"));
        assert!(plugin.manifest().default_enabled);

        let doc = plugin
            .register_routes(PluginRouter::new())
            .into_inner()
            .into_openapi();
        assert_eq!(doc.paths.paths.len(), 11);
        for path in [
            "/api/provisioning/providers",
            "/api/provisioning/render",
            "/api/provisioning/runs",
            "/api/provisioning/runs/{id}",
            "/api/provisioning/runs/{id}/events",
            "/api/provisioning/runs/{id}/destroy",
            "/api/cloud/vms",
            "/api/cloud/vms/{id}",
            "/api/cloud/vms/{id}/wake",
            "/api/cloud/vms/{id}/sleep",
            "/api/cloud/vms/{id}/activity",
        ] {
            assert!(doc.paths.paths.contains_key(path), "missing route {path}");
        }
    }

    #[tokio::test]
    async fn health_is_degraded_until_initialized_and_bound() {
        let plugin = ProvisioningPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);
    }
}
