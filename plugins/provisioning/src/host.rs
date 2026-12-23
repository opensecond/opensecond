//! Kernel boundary traits for `opensecond-plugin-provisioning`.

use std::fmt;
use std::sync::Mutex;

use futures_util::future::BoxFuture;
use opensecond_api::provisioning::{ProvisionProgressEvent, ProvisionRunSnapshot};
use opensecond_api::workspace::{TransferCodeRequest, TransferCodeResponse};

/// Opaque storage error surfaced by provisioning or cloud VM storage adapters.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ProvisioningStorageError(pub String);

/// Persists non-secret provisioning run summaries on behalf of the plugin.
pub trait ProvisioningStorage: fmt::Debug + Send + Sync {
    /// Loads persisted provisioning run snapshots (empty if none exist yet).
    fn load_runs(
        &self,
    ) -> BoxFuture<'_, Result<Vec<ProvisionRunSnapshot>, ProvisioningStorageError>>;

    /// Replaces the persisted provisioning run snapshots.
    fn save_runs<'a>(
        &'a self,
        runs: &'a [ProvisionRunSnapshot],
    ) -> BoxFuture<'a, Result<(), ProvisioningStorageError>>;
}

/// In-memory [`ProvisioningStorage`] for standalone plugin unit tests.
#[derive(Debug, Default)]
pub struct MemoryProvisioningStorage(Mutex<Vec<ProvisionRunSnapshot>>);

impl ProvisioningStorage for MemoryProvisioningStorage {
    fn load_runs(
        &self,
    ) -> BoxFuture<'_, Result<Vec<ProvisionRunSnapshot>, ProvisioningStorageError>> {
        let runs = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        Box::pin(async move { Ok(runs) })
    }

    fn save_runs<'a>(
        &'a self,
        runs: &'a [ProvisionRunSnapshot],
    ) -> BoxFuture<'a, Result<(), ProvisioningStorageError>> {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = runs.to_vec();
        Box::pin(async { Ok(()) })
    }
}

/// Mints single-use `--join-primary` workspace transfer codes without depending on a sibling
/// plugin crate directly.
pub trait TransferCodeMinter: fmt::Debug + Send + Sync {
    /// Mints a short-lived transfer code via the host's workspace transfer service.
    fn create_transfer_code(
        &self,
        req: TransferCodeRequest,
    ) -> BoxFuture<'_, Result<TransferCodeResponse, String>>;
}

/// Fail-closed [`TransferCodeMinter`] for standalone tests without workspace transfer wired.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoTransferCodeMinter;

impl TransferCodeMinter for NoTransferCodeMinter {
    fn create_transfer_code(
        &self,
        _: TransferCodeRequest,
    ) -> BoxFuture<'_, Result<TransferCodeResponse, String>> {
        Box::pin(async { Err("workspace transfer service is unavailable".to_owned()) })
    }
}

/// Publishes provisioning progress events onto the global live stream (`/api/live`).
pub trait ProvisioningLivePublisher: fmt::Debug + Send + Sync {
    /// Publishes one provisioning progress event.
    fn publish_progress(&self, event: ProvisionProgressEvent);
}

/// No-op [`ProvisioningLivePublisher`] for standalone plugin tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoProvisioningLivePublisher;

impl ProvisioningLivePublisher for NoProvisioningLivePublisher {
    fn publish_progress(&self, _: ProvisionProgressEvent) {}
}

/// Persists tracked cloud VM records as JSON (preserving the `"cloudVms"` wire format verbatim).
pub trait CloudVmStorage: fmt::Debug + Send + Sync {
    /// Loads the persisted JSON array of cloud VM records, if present.
    fn load_vms_json(
        &self,
    ) -> BoxFuture<'_, Result<Option<serde_json::Value>, ProvisioningStorageError>>;

    /// Stores the serialized JSON array of cloud VM records.
    fn save_vms_json<'a>(
        &'a self,
        value: &'a serde_json::Value,
    ) -> BoxFuture<'a, Result<(), ProvisioningStorageError>>;
}

/// In-memory [`CloudVmStorage`] for standalone plugin unit tests.
#[derive(Debug, Default)]
pub struct MemoryCloudVmStorage(Mutex<Option<serde_json::Value>>);

impl CloudVmStorage for MemoryCloudVmStorage {
    fn load_vms_json(
        &self,
    ) -> BoxFuture<'_, Result<Option<serde_json::Value>, ProvisioningStorageError>> {
        let value = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        Box::pin(async move { Ok(value) })
    }

    fn save_vms_json<'a>(
        &'a self,
        value: &'a serde_json::Value,
    ) -> BoxFuture<'a, Result<(), ProvisioningStorageError>> {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(value.clone());
        Box::pin(async { Ok(()) })
    }
}

/// Signals the kernel's `/api/state` versioner whenever cloud VM state mutates.
pub trait StateChangeNotifier: fmt::Debug + Send + Sync {
    /// Marks global state as modified.
    fn notify_changed(&self);
}

/// No-op [`StateChangeNotifier`] for standalone plugin tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoStateChangeNotifier;

impl StateChangeNotifier for NoStateChangeNotifier {
    fn notify_changed(&self) {}
}
