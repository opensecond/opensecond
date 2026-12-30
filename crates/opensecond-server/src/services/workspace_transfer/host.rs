//! Persistence and identity boundary traits for sealed workspace transfer.

use std::fmt;
use std::path::Path;

use futures_util::future::BoxFuture;
use opensecond_identity::{MachineId, MachineName, SecretKey};

/// Opaque storage error surfaced by a [`WorkspaceStorage`] implementation.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct WorkspaceStorageError(pub String);

/// Request extension inserted by the server's auth middleware on `POST /api/workspace/export`
/// so the plugin knows whether the caller presented a valid signed-in device session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExportAuth {
    /// Whether the caller presented a valid acting signed-in device session.
    pub is_signed_in: bool,
}

/// Machine identity access required for workspace export envelopes, handovers, and promotion.
pub trait WorkspaceIdentity: fmt::Debug + Send + Sync {
    /// Current machine identifier.
    fn id(&self) -> MachineId;

    /// Current machine display name.
    fn name(&self) -> &MachineName;

    /// Signing key for handover statements (never formatted in `Debug`).
    fn key(&self) -> &SecretKey;
}

/// Persistence and SQLite verification operations delegated to the host kernel.
pub trait WorkspaceStorage: fmt::Debug + Send + Sync {
    /// Takes a consistent SQLite snapshot of the active database into `dest`.
    fn snapshot_into<'a>(
        &'a self,
        dest: &'a Path,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>>;

    /// Verifies SQLite integrity and schema compatibility on a staged or restored DB file.
    fn verify_sqlite_integrity<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>>;

    /// Persists post-restore machine id / workspace role settings into the swapped DB file.
    fn update_restored_settings<'a>(
        &'a self,
        db_file: &'a Path,
        machine_id: Option<&'a MachineId>,
        workspace_role: Option<&'a str>,
        primary_machine_id: Option<&'a MachineId>,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>>;

    /// Reads the current workspace role (`primary` / `runner`), if recorded.
    fn workspace_role(&self) -> BoxFuture<'_, Result<Option<String>, WorkspaceStorageError>>;

    /// Records that this server has been demoted to `runner` pointing at `new_primary`.
    fn mark_demoted<'a>(
        &'a self,
        new_primary: &'a MachineId,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>>;

    /// Loads a machine key file from `path` if present (used after restoring `machine.key`).
    fn load_machine_key<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxFuture<'a, Result<Option<SecretKey>, WorkspaceStorageError>>;
}

/// Optional notification callbacks invoked after workspace state changes.
pub trait WorkspaceHooks: fmt::Debug + Send + Sync {
    /// Called after a restore or handover completes so onboarding readiness refreshes.
    fn notify_workspace_changed(&self) -> BoxFuture<'_, ()>;
}

/// No-op [`WorkspaceHooks`] implementation for standalone plugin usage and tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoWorkspaceHooks;

impl WorkspaceHooks for NoWorkspaceHooks {
    fn notify_workspace_changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// Fail-closed [`WorkspaceStorage`] implementation for unbound/standalone plugin tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoWorkspaceStorage;

impl WorkspaceStorage for NoWorkspaceStorage {
    fn snapshot_into<'a>(
        &'a self,
        _: &'a Path,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>> {
        Box::pin(async {
            Err(WorkspaceStorageError(
                "workspace storage unavailable".to_owned(),
            ))
        })
    }

    fn verify_sqlite_integrity<'a>(
        &'a self,
        _: &'a Path,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>> {
        Box::pin(async {
            Err(WorkspaceStorageError(
                "workspace storage unavailable".to_owned(),
            ))
        })
    }

    fn update_restored_settings<'a>(
        &'a self,
        _: &'a Path,
        _: Option<&'a MachineId>,
        _: Option<&'a str>,
        _: Option<&'a MachineId>,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>> {
        Box::pin(async {
            Err(WorkspaceStorageError(
                "workspace storage unavailable".to_owned(),
            ))
        })
    }

    fn workspace_role(&self) -> BoxFuture<'_, Result<Option<String>, WorkspaceStorageError>> {
        Box::pin(async { Ok(None) })
    }

    fn mark_demoted<'a>(
        &'a self,
        _: &'a MachineId,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>> {
        Box::pin(async {
            Err(WorkspaceStorageError(
                "workspace storage unavailable".to_owned(),
            ))
        })
    }

    fn load_machine_key<'a>(
        &'a self,
        _: &'a Path,
    ) -> BoxFuture<'a, Result<Option<SecretKey>, WorkspaceStorageError>> {
        Box::pin(async { Ok(None) })
    }
}
