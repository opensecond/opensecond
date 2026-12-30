//! Core sealed workspace transfer infrastructure: `OSWT` AEAD export/restore archives,
//! single-use transfer codes, signed primary handover, streaming SSE migration jobs, and the
//! `opensecond-db` adapter (`BackupStore`, `SettingStore`, integrity verification) bridging to
//! `crate::identity::Machine`.

pub mod archive;
pub mod crypto;
pub mod host;
mod http;
pub mod service;

use std::path::Path;
use std::sync::{Arc, OnceLock, Weak};

use futures_util::future::BoxFuture;
pub use host::{
    ExportAuth, NoWorkspaceHooks, NoWorkspaceStorage, WorkspaceHooks, WorkspaceIdentity,
    WorkspaceStorage, WorkspaceStorageError,
};
use opensecond_core::{Clock, RandomSource};
use opensecond_db::{
    BackupStore, Database, DatabaseUrl, MACHINE_ID, PRIMARY_MACHINE_ID, SettingStore,
    WORKSPACE_ROLE,
};
use opensecond_identity::{MachineId, MachineName, RelayDomain, SecretKey};
pub use service::{
    JoinPrimaryParams, WorkspaceTransferDeps, WorkspaceTransferError, WorkspaceTransferService,
};
use tokio_util::sync::CancellationToken;

use crate::config::{RelayUplink, ServeConfig};
use crate::identity::{self, Machine};

const ROLE_RUNNER: &str = "runner";

/// Parts supplied by `AppState` when constructing the kernel-backed [`WorkspaceTransferService`].
#[derive(Clone, Debug)]
pub struct KernelWorkspaceTransferParts {
    /// SQLite backup store (`VACUUM INTO`).
    pub backups: BackupStore,
    /// SQLite key-value settings store (`WORKSPACE_ROLE`, `PRIMARY_MACHINE_ID`).
    pub settings: SettingStore,
    /// Live host paths for database, data entries, secrets, and `machine.key`.
    pub paths: archive::WorkspacePaths,
    /// Default base URL advertised in minted transfer codes.
    pub public_url: String,
    /// Server identity key + name, when configured.
    pub machine: Option<Arc<Machine>>,
    /// Clock source for ticket expiration and timestamps.
    pub clock: Arc<dyn Clock>,
    /// CSPRNG source for transfer codes, job ids, and AEAD stream salts.
    pub random: Arc<dyn RandomSource>,
    /// Shared HTTP client used for pull migrations and directory cutover.
    pub http: reqwest::Client,
    /// Server shutdown cancellation token.
    pub stopping: CancellationToken,
    /// Relay domain when connected to an account relay.
    pub relay_domain: Option<RelayDomain>,
    /// Relay directory base HTTP/HTTPS URL when configured.
    pub directory_url: Option<String>,
}

/// Builds a kernel-backed [`WorkspaceTransferService`] and its late-bound [`KernelWorkspaceHooks`].
#[must_use]
pub fn build_workspace_transfer_service(
    parts: KernelWorkspaceTransferParts,
) -> (WorkspaceTransferService, Arc<KernelWorkspaceHooks>) {
    let hooks = Arc::new(KernelWorkspaceHooks::default());
    let storage: Arc<dyn WorkspaceStorage> = Arc::new(KernelWorkspaceStorage {
        backups: Some(parts.backups),
        settings: Some(parts.settings),
    });
    let machine: Option<Arc<dyn WorkspaceIdentity>> = parts
        .machine
        .map(|m| Arc::new(KernelWorkspaceIdentity(m)) as Arc<dyn WorkspaceIdentity>);
    let service = WorkspaceTransferService::new(WorkspaceTransferDeps {
        storage,
        hooks: Arc::clone(&hooks) as Arc<dyn WorkspaceHooks>,
        paths: parts.paths,
        public_url: parts.public_url,
        machine,
        clock: parts.clock,
        random: parts.random,
        http: parts.http,
        stopping: parts.stopping,
        relay_domain: parts.relay_domain,
        directory_url: parts.directory_url,
    });
    (service, hooks)
}

/// Late-bound hooks notifying `AppState` when a restore or handover completes.
#[derive(Debug, Default)]
pub struct KernelWorkspaceHooks {
    app: OnceLock<Weak<crate::app::Inner>>,
}

impl KernelWorkspaceHooks {
    /// Attaches the owning [`crate::app::Inner`] once constructed.
    pub(crate) fn bind(&self, app: Weak<crate::app::Inner>) {
        drop(self.app.set(app));
    }
}

impl WorkspaceHooks for KernelWorkspaceHooks {
    fn notify_workspace_changed(&self) -> BoxFuture<'_, ()> {
        let app = self.app.get().and_then(Weak::upgrade);
        Box::pin(async move {
            if let Some(inner) = app {
                let state = crate::app::AppState::from_inner(inner);
                state.notify_onboarding_changed().await;
            }
        })
    }
}

#[derive(Debug)]
struct KernelWorkspaceIdentity(Arc<Machine>);

impl WorkspaceIdentity for KernelWorkspaceIdentity {
    fn id(&self) -> MachineId {
        self.0.id()
    }

    fn name(&self) -> &MachineName {
        self.0.name()
    }

    fn key(&self) -> &SecretKey {
        self.0.key()
    }
}

#[derive(Debug)]
struct KernelWorkspaceStorage {
    backups: Option<BackupStore>,
    settings: Option<SettingStore>,
}

impl WorkspaceStorage for KernelWorkspaceStorage {
    fn snapshot_into<'a>(
        &'a self,
        dest: &'a Path,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>> {
        let backups = self.backups.clone();
        Box::pin(async move {
            let backups = backups.ok_or_else(|| {
                WorkspaceStorageError("backup store unavailable in pre-boot mode".to_owned())
            })?;
            backups
                .snapshot_into(dest)
                .await
                .map_err(|err| WorkspaceStorageError(err.to_string()))
        })
    }

    fn verify_sqlite_integrity<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>> {
        Box::pin(async move {
            opensecond_db::verify_sqlite_integrity(path)
                .await
                .map_err(|err| WorkspaceStorageError(err.to_string()))
        })
    }

    fn update_restored_settings<'a>(
        &'a self,
        db_file: &'a Path,
        machine_id: Option<&'a MachineId>,
        workspace_role: Option<&'a str>,
        primary_machine_id: Option<&'a MachineId>,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>> {
        Box::pin(async move {
            let url = DatabaseUrl::from_path(db_file)
                .map_err(|err| WorkspaceStorageError(err.to_string()))?;
            let db = Database::connect(&url)
                .await
                .map_err(|err| WorkspaceStorageError(err.to_string()))?;
            let settings = db.settings();
            if let Some(id) = machine_id {
                settings
                    .set(&MACHINE_ID, &id.to_string())
                    .await
                    .map_err(|err| WorkspaceStorageError(err.to_string()))?;
            }
            if let Some(role) = workspace_role {
                settings
                    .set(&WORKSPACE_ROLE, &role.to_owned())
                    .await
                    .map_err(|err| WorkspaceStorageError(err.to_string()))?;
            }
            if let Some(primary_id) = primary_machine_id {
                settings
                    .set(&PRIMARY_MACHINE_ID, &primary_id.to_string())
                    .await
                    .map_err(|err| WorkspaceStorageError(err.to_string()))?;
            }
            db.close()
                .await
                .map_err(|err| WorkspaceStorageError(err.to_string()))?;
            Ok(())
        })
    }

    fn workspace_role(&self) -> BoxFuture<'_, Result<Option<String>, WorkspaceStorageError>> {
        let settings = self.settings.clone();
        Box::pin(async move {
            let Some(settings) = settings else {
                return Ok(None);
            };
            settings
                .get(&WORKSPACE_ROLE)
                .await
                .map_err(|err| WorkspaceStorageError(err.to_string()))
        })
    }

    fn mark_demoted<'a>(
        &'a self,
        new_primary: &'a MachineId,
    ) -> BoxFuture<'a, Result<(), WorkspaceStorageError>> {
        let settings = self.settings.clone();
        Box::pin(async move {
            let settings = settings.ok_or_else(|| {
                WorkspaceStorageError("settings store unavailable in pre-boot mode".to_owned())
            })?;
            settings
                .set(&WORKSPACE_ROLE, &ROLE_RUNNER.to_owned())
                .await
                .map_err(|err| WorkspaceStorageError(err.to_string()))?;
            settings
                .set(&PRIMARY_MACHINE_ID, &new_primary.to_string())
                .await
                .map_err(|err| WorkspaceStorageError(err.to_string()))?;
            Ok(())
        })
    }

    fn load_machine_key<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxFuture<'a, Result<Option<SecretKey>, WorkspaceStorageError>> {
        Box::pin(async move {
            identity::load(path).map_err(|err| WorkspaceStorageError(err.to_string()))
        })
    }
}

/// Bootstraps a fresh or replacement server via `--join-primary <CODE>` BEFORE `serve()` opens
/// SQLite connections, delegating to [`service::run_join_primary`].
///
/// # Errors
///
/// Returns an error string describing any configuration, network, crypto, or relay failure.
pub async fn run_join_primary(config: &ServeConfig) -> Result<(), String> {
    let Some(raw_spec) = config.join_primary.as_deref() else {
        return Ok(());
    };
    let db_file = config.database.url.path().to_path_buf();
    let paths = archive::WorkspacePaths::from_locations(
        db_file,
        config.secrets_dir.clone(),
        config.machine_key.file.clone(),
    );
    let machine_key = identity::load_or_create_for_join(&paths.machine_key_path)
        .map_err(|err| format!("failed preparing machine identity key: {err}"))?;
    let machine_name = identity::machine_name(config.machine_name.name.as_ref());
    let directory_url = config
        .directory_url
        .clone()
        .or_else(|| config.relay.as_ref().map(relay_directory_url));
    let relay_domain = config.relay.as_ref().map(|relay| relay.domain().clone());
    let account_token = std::env::var("OPENSECOND_JOIN_ACCOUNT_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty());

    let storage = KernelWorkspaceStorage {
        backups: None,
        settings: None,
    };
    service::run_join_primary(
        JoinPrimaryParams {
            join_spec: raw_spec.to_owned(),
            fallback_source_url: config.primary_url.clone(),
            paths,
            machine_key,
            machine_name,
            restore_machine_key: config.join_restore_machine_key,
            directory_url,
            relay_domain,
            account_token,
        },
        &storage,
    )
    .await
}

/// Derives the HTTP/HTTPS directory base URL from a server's `--relay` uplink configuration.
#[must_use]
pub fn relay_directory_url(relay: &RelayUplink) -> String {
    let scheme = if relay.is_tls() { "https" } else { "http" };
    let host = relay.host().as_str();
    format!("{scheme}://{host}")
}
