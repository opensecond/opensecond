//! Thin kernel adapter bridging `opensecond-plugin-provisioning`'s `CloudVmService` to
//! `SettingStore`, `StateVersioner`, and `execution_gate::LeaseRevoker`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_core::agents::AgentId;
use opensecond_core::{Clock as CoreClock, RoomId};
use opensecond_db::{SettingKey, SettingStore};
pub use opensecond_plugin_provisioning::{CloudVmError, CloudVmService};
use opensecond_plugin_provisioning::{
    CloudVmStorage, ProvisioningStorageError, StateChangeNotifier,
};

use crate::services::execution_gate::LeaseRevoker;
use crate::services::state_version::StateVersioner;

const CLOUD_VMS_KEY: SettingKey<serde_json::Value> = SettingKey::new("cloudVms");

/// Builds a kernel-backed [`CloudVmService`].
#[must_use]
pub fn build_cloud_vm_service(settings: SettingStore, clock: Arc<dyn CoreClock>) -> CloudVmService {
    CloudVmService::new(Arc::new(KernelCloudVmStorage(settings)), clock)
}

/// Wraps a [`StateVersioner`] as a [`StateChangeNotifier`] for [`CloudVmService`].
#[must_use]
pub fn cloud_vm_state_notifier(versioner: StateVersioner) -> Arc<dyn StateChangeNotifier> {
    Arc::new(KernelCloudVmStateNotifier(versioner))
}

#[derive(Clone, Debug)]
struct KernelCloudVmStorage(SettingStore);

impl CloudVmStorage for KernelCloudVmStorage {
    fn load_vms_json(
        &self,
    ) -> BoxFuture<'_, Result<Option<serde_json::Value>, ProvisioningStorageError>> {
        Box::pin(async move {
            self.0
                .get(&CLOUD_VMS_KEY)
                .await
                .map_err(|err| ProvisioningStorageError(err.to_string()))
        })
    }

    fn save_vms_json<'a>(
        &'a self,
        value: &'a serde_json::Value,
    ) -> BoxFuture<'a, Result<(), ProvisioningStorageError>> {
        let cloned = value.clone();
        Box::pin(async move {
            self.0
                .set(&CLOUD_VMS_KEY, &cloned)
                .await
                .map_err(|err| ProvisioningStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelCloudVmStateNotifier(StateVersioner);

impl StateChangeNotifier for KernelCloudVmStateNotifier {
    fn notify_changed(&self) {
        self.0.bump_global();
    }
}

/// Kernel [`LeaseRevoker`] adapter hibernating cloud VMs on agent disable or thread fence bumps.
#[derive(Clone, Debug)]
pub struct KernelCloudVmRevoker(pub CloudVmService);

impl LeaseRevoker for KernelCloudVmRevoker {
    fn revoke_for_agent(&self, agent_id: &AgentId) -> BoxFuture<'_, ()> {
        let svc = self.0.clone();
        let agent = agent_id.clone();
        Box::pin(async move { svc.revoke_for_agent(&agent).await })
    }

    fn revoke_for_thread(&self, thread_id: RoomId) -> BoxFuture<'_, ()> {
        let svc = self.0.clone();
        Box::pin(async move { svc.revoke_for_thread(thread_id).await })
    }
}
