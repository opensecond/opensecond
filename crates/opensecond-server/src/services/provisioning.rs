//! Thin kernel adapter bridging `opensecond-plugin-provisioning`'s `ProvisioningService` to
//! `SettingStore`, `WorkspaceTransferService`, and `LiveHub`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_api::provisioning::{ProvisionProgressEvent, ProvisionRunSnapshot};
use opensecond_api::workspace::{TransferCodeRequest, TransferCodeResponse};
use opensecond_core::{Clock as CoreClock, RandomSource};
use opensecond_db::{SettingKey, SettingStore};
pub use opensecond_plugin_provisioning::{
    ProvisioningConfig, ProvisioningError, ProvisioningService,
};
use opensecond_plugin_provisioning::{
    ProvisioningDeps, ProvisioningLivePublisher, ProvisioningStorage, ProvisioningStorageError,
    TransferCodeMinter,
};
use tokio_util::sync::CancellationToken;

use crate::services::live::LiveHub;
use crate::services::workspace_transfer::WorkspaceTransferService;

const PROVISIONING_RUNS_KEY: SettingKey<Vec<ProvisionRunSnapshot>> =
    SettingKey::new("provisioningRuns");

/// Parts supplied by `AppState` when constructing the kernel-backed [`ProvisioningService`].
#[derive(Clone, Debug)]
pub struct KernelProvisioningParts {
    /// Settings store persisting non-secret provisioning run summaries.
    pub settings: SettingStore,
    /// Workspace transfer service for minting single-use `--join-primary` codes.
    pub workspace_transfer: WorkspaceTransferService,
    /// Global live event hub for broadcasting provisioning progress on `/api/live`.
    pub live: LiveHub,
    /// Wall clock for RFC 3339 timestamps.
    pub clock: Arc<dyn CoreClock>,
    /// Random bytes source for run identifiers.
    pub random: Arc<dyn RandomSource>,
    /// Server shutdown cancellation token.
    pub stopping: CancellationToken,
    /// Service configuration and optional test overrides.
    pub config: ProvisioningConfig,
}

/// Builds a kernel-backed [`ProvisioningService`].
#[must_use]
pub fn build_provisioning_service(parts: KernelProvisioningParts) -> ProvisioningService {
    ProvisioningService::new(ProvisioningDeps {
        storage: Arc::new(KernelProvisioningStorage(parts.settings)),
        transfer_codes: Arc::new(KernelTransferCodeMinter(parts.workspace_transfer)),
        live: Arc::new(KernelProvisioningLivePublisher(parts.live)),
        clock: parts.clock,
        random: parts.random,
        stopping: parts.stopping,
        config: parts.config,
    })
}

#[derive(Clone, Debug)]
struct KernelProvisioningStorage(SettingStore);

impl ProvisioningStorage for KernelProvisioningStorage {
    fn load_runs(
        &self,
    ) -> BoxFuture<'_, Result<Vec<ProvisionRunSnapshot>, ProvisioningStorageError>> {
        Box::pin(async move {
            self.0
                .get(&PROVISIONING_RUNS_KEY)
                .await
                .map_err(|err| ProvisioningStorageError(err.to_string()))
                .map(Option::unwrap_or_default)
        })
    }

    fn save_runs<'a>(
        &'a self,
        runs: &'a [ProvisionRunSnapshot],
    ) -> BoxFuture<'a, Result<(), ProvisioningStorageError>> {
        let list = runs.to_vec();
        Box::pin(async move {
            self.0
                .set(&PROVISIONING_RUNS_KEY, &list)
                .await
                .map_err(|err| ProvisioningStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelTransferCodeMinter(WorkspaceTransferService);

impl TransferCodeMinter for KernelTransferCodeMinter {
    fn create_transfer_code(
        &self,
        req: TransferCodeRequest,
    ) -> BoxFuture<'_, Result<TransferCodeResponse, String>> {
        Box::pin(async move {
            self.0
                .create_transfer_code(req)
                .await
                .map_err(|err| err.to_string())
        })
    }
}

#[derive(Clone, Debug)]
struct KernelProvisioningLivePublisher(LiveHub);

impl ProvisioningLivePublisher for KernelProvisioningLivePublisher {
    fn publish_progress(&self, event: ProvisionProgressEvent) {
        self.0.publish_provisioning_progress(event);
    }
}
