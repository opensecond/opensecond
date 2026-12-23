//! Sealed workspace export, single-use transfer ticket registry, atomic restore with rollback,
//! streaming SSE migration progress, and pre-boot `--join-primary` bootstrap.

//! Sealed workspace export, single-use transfer ticket registry, atomic restore with rollback,
//! streaming SSE migration progress, and pre-boot `--join-primary` bootstrap.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use futures_util::{Stream, StreamExt as _, stream};
use jiff::Timestamp;
use opensecond_api::directory::{self, PromoteRequest};
use opensecond_api::paths;
use opensecond_api::workspace::{
    FINGERPRINT_HEADER, HandoverAction, MigrationPhase, StartMigrationRequest, TransferCodeRequest,
    TransferCodeResponse, WorkspaceExportRequest, WorkspaceHandoverRequest,
    WorkspaceHandoverResponse, WorkspaceManifest, WorkspaceMigrationEvent, WorkspaceMigrationJob,
    WorkspaceRestoreResponse,
};
use opensecond_core::workspace_transfer::{
    DEFAULT_TTL_SECS, DerivedTransferMaterial, TicketError, TicketRegistry, TransferCodeError,
    decode_token_b64, encode_token_b64, hex_lower, key_fingerprint, parse_join_spec,
    parse_transfer_code,
};
use opensecond_core::{Clock, OsRandom, RandomSource};
use opensecond_identity::{
    KeyHandoverStatement, MachineId, MachineName, RelayDomain, Role, SecretKey, UnixMillis,
};
use reqwest::Client;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::{Mutex, Semaphore, broadcast};
use tokio_util::sync::CancellationToken;

use crate::archive::{
    ArchiveError, IdentityEnvelope, PendingSwap, SealedArchiveSpec, WorkspacePaths,
    stage_and_verify, write_sealed_archive,
};
use crate::crypto;
use crate::host::{WorkspaceHooks, WorkspaceIdentity, WorkspaceStorage};

const TRANSFER_PROGRESS_EMIT_BYTES: u64 = 256 * 1024;
const MAX_CIPHERTEXT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const EVENT_HISTORY_CAPACITY: usize = 256;
const ROLE_PRIMARY: &str = "primary";
const ROLE_RUNNER: &str = "runner";

/// Errors returned by workspace export, restore, handover, and migration operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WorkspaceTransferError {
    /// Invalid request parameter, malformed transfer code, or missing identity configuration.
    #[error("{0}")]
    BadRequest(String),
    /// Missing/invalid bearer session or unknown/invalid transfer ticket.
    #[error("valid transfer ticket or signed-in device required")]
    InvalidTicket,
    /// Ticket exceeded its TTL.
    #[error("transfer code has expired")]
    ExpiredTicket,
    /// Unsigned request used an auth mode requiring a signed-in device.
    #[error("a signed-in device is required")]
    Unauthorized,
    /// Single-use transfer, handover, or demotion ticket was already redeemed.
    #[error("transfer ticket has already been used")]
    TicketAlreadyUsed,
    /// Primary promotion conflict or server was already demoted to `runner`.
    #[error("{0}")]
    PrimaryConflict(String),
    /// Ciphertext failed AEAD authentication, archive manifest verification, or SQLite checks.
    #[error("{0}")]
    CorruptArchive(String),
    /// Migration job id was not found.
    #[error("migration job not found")]
    NotFound,
    /// Another export or restore operation is already running, or too many active tickets.
    #[error("workspace transfer is busy; try again in a moment")]
    Busy,
    /// Remote source server or relay directory returned an unexpected error.
    #[error("{0}")]
    Upstream(String),
    /// Unexpected local database or filesystem failure.
    #[error("{0}")]
    Internal(String),
}

impl From<TransferCodeError> for WorkspaceTransferError {
    fn from(err: TransferCodeError) -> Self {
        match err {
            TransferCodeError::TooManyActive => Self::Busy,
            TransferCodeError::Random(why) => Self::Internal(why),
            other => Self::BadRequest(other.to_string()),
        }
    }
}

impl From<TicketError> for WorkspaceTransferError {
    fn from(err: TicketError) -> Self {
        match err {
            TicketError::Expired => Self::ExpiredTicket,
            TicketError::AlreadyUsed => Self::TicketAlreadyUsed,
            TicketError::Invalid | _ => Self::InvalidTicket,
        }
    }
}

impl From<ArchiveError> for WorkspaceTransferError {
    fn from(err: ArchiveError) -> Self {
        match err {
            ArchiveError::Crypto(e) => Self::CorruptArchive(e.to_string()),
            ArchiveError::Corrupt(why) | ArchiveError::Database(why) => Self::CorruptArchive(why),
            ArchiveError::Io(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::InvalidData
                        | io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::InvalidInput
                ) =>
            {
                Self::CorruptArchive(e.to_string())
            }
            ArchiveError::Io(e) => Self::Internal(e.to_string()),
        }
    }
}

/// Construction parameters for [`WorkspaceTransferService`].
#[derive(Clone, Debug)]
pub struct WorkspaceTransferDeps {
    /// Host persistence and SQLite verification adapter.
    pub storage: Arc<dyn WorkspaceStorage>,
    /// Optional notifications invoked after workspace restore or handover.
    pub hooks: Arc<dyn WorkspaceHooks>,
    /// Live host paths for database, data entries, secrets, and `machine.key`.
    pub paths: WorkspacePaths,
    /// Default base URL advertised in minted transfer codes.
    pub public_url: String,
    /// Server identity key + name, when configured.
    pub machine: Option<Arc<dyn WorkspaceIdentity>>,
    /// Clock source for ticket expiration and timestamps.
    pub clock: Arc<dyn Clock>,
    /// CSPRNG source for transfer codes, job ids, and AEAD stream salts.
    pub random: Arc<dyn RandomSource>,
    /// Shared HTTP client used for pull migrations and directory cutover.
    pub http: Client,
    /// Server shutdown cancellation token.
    pub stopping: CancellationToken,
    /// Relay domain when connected to an account relay.
    pub relay_domain: Option<RelayDomain>,
    /// Relay directory base HTTP/HTTPS URL when configured.
    pub directory_url: Option<String>,
}

/// Parameters for pre-boot [`run_join_primary`] execution.
#[derive(Debug)]
pub struct JoinPrimaryParams {
    /// Raw `<url>#oswt_...` or bare `oswt_...` join specification.
    pub join_spec: String,
    /// Optional fallback source URL when `join_spec` has no `#` prefix.
    pub fallback_source_url: Option<String>,
    /// Live destination workspace paths.
    pub paths: WorkspacePaths,
    /// Target machine identity prepared before the join.
    pub machine_key: SecretKey,
    /// Target machine display name.
    pub machine_name: MachineName,
    /// Whether to restore `machine.key` from the source bundle instead of rotating identity.
    pub restore_machine_key: bool,
    /// Optional relay directory HTTP/HTTPS base URL.
    pub directory_url: Option<String>,
    /// Optional relay domain for primary promotion.
    pub relay_domain: Option<RelayDomain>,
    /// Optional bearer token for the account directory's promote endpoint.
    pub account_token: Option<String>,
}

enum TargetIdentity {
    Host(Arc<dyn WorkspaceIdentity>),
    Owned {
        id: MachineId,
        name: MachineName,
        key: Box<SecretKey>,
    },
}

impl TargetIdentity {
    fn from_machine(machine: Arc<dyn WorkspaceIdentity>) -> Self {
        Self::Host(machine)
    }

    fn id(&self) -> MachineId {
        match self {
            Self::Host(m) => m.id(),
            Self::Owned { id, .. } => *id,
        }
    }

    fn name(&self) -> &MachineName {
        match self {
            Self::Host(m) => m.name(),
            Self::Owned { name, .. } => name,
        }
    }

    fn key(&self) -> &SecretKey {
        match self {
            Self::Host(m) => m.key(),
            Self::Owned { key, .. } => key,
        }
    }
}

struct MigrationJobRecord {
    snapshot: WorkspaceMigrationJob,
    history: Vec<WorkspaceMigrationEvent>,
    tx: broadcast::Sender<WorkspaceMigrationEvent>,
}

/// Coordinates sealed workspace exports, atomic restores, signed primary handovers, and
/// streaming migration jobs.
#[derive(Clone, Debug)]
pub struct WorkspaceTransferService {
    inner: Arc<Inner>,
}

struct Inner {
    storage: Arc<dyn WorkspaceStorage>,
    hooks: Arc<dyn WorkspaceHooks>,
    paths: WorkspacePaths,
    public_url: String,
    machine: Option<Arc<dyn WorkspaceIdentity>>,
    clock: Arc<dyn Clock>,
    random: Arc<dyn RandomSource>,
    http: Client,
    stopping: CancellationToken,
    relay_domain: Option<RelayDomain>,
    directory_url: Option<String>,
    tickets: Mutex<TicketRegistry>,
    active_op: Arc<Semaphore>,
    jobs: Mutex<HashMap<String, MigrationJobRecord>>,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceTransferInner")
            .field("public_url", &self.public_url)
            .field("relay_domain", &self.relay_domain)
            .field("directory_url", &self.directory_url)
            .finish_non_exhaustive()
    }
}

struct ChannelWriter {
    tx: tokio::sync::mpsc::Sender<Result<Bytes, io::Error>>,
}

impl io::Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.tx
            .blocking_send(Ok(Bytes::copy_from_slice(buf)))
            .map(|()| buf.len())
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "export consumer dropped"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WorkspaceTransferService {
    /// Builds a [`WorkspaceTransferService`] from `deps`.
    #[must_use]
    pub fn new(deps: WorkspaceTransferDeps) -> Self {
        Self {
            inner: Arc::new(Inner {
                storage: deps.storage,
                hooks: deps.hooks,
                paths: deps.paths,
                public_url: deps.public_url,
                machine: deps.machine,
                clock: deps.clock,
                random: deps.random,
                http: deps.http,
                stopping: deps.stopping,
                relay_domain: deps.relay_domain,
                directory_url: deps.directory_url,
                tickets: Mutex::new(TicketRegistry::new()),
                active_op: Arc::new(Semaphore::new(1)),
                jobs: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Notifies host hooks (e.g. onboarding readiness) after restore or handover.
    pub async fn notify_workspace_changed(&self) {
        self.inner.hooks.notify_workspace_changed().await;
    }

    /// Mints a short-lived, single-use transfer code bound to a fresh ephemeral AEAD key.
    ///
    /// # Errors
    ///
    /// [`WorkspaceTransferError`] on invalid TTL, invalid `sourceUrl`, entropy failure, or
    /// ticket capacity exhaustion.
    pub async fn create_transfer_code(
        &self,
        req: TransferCodeRequest,
    ) -> Result<TransferCodeResponse, WorkspaceTransferError> {
        let ttl_secs = req.ttl_seconds.unwrap_or(DEFAULT_TTL_SECS);
        let include_machine_key = req.include_machine_key.unwrap_or(false);
        let source_url = match req.source_url {
            Some(url) => normalize_http_url(&url)?,
            None => self.inner.public_url.trim_end_matches('/').to_owned(),
        };
        let now = self.inner.clock.now();
        let minted = {
            let mut tickets = self.inner.tickets.lock().await;
            tickets.mint(
                self.inner.random.as_ref(),
                now,
                ttl_secs,
                include_machine_key,
            )?
        };
        let source_machine_id = self
            .inner
            .machine
            .as_ref()
            .map(|machine| machine.id().to_string());
        Ok(TransferCodeResponse {
            code: minted.code.to_string(),
            expires_at: minted.expires_at.to_string(),
            source_url,
            source_machine_id,
            fingerprint: minted.fingerprint,
            include_machine_key: minted.include_machine_key,
        })
    }

    /// Authenticates and streams an AEAD-encrypted sealed workspace archive (`OSWT` + tar.gz).
    ///
    /// # Errors
    ///
    /// [`WorkspaceTransferError`] if ticket validation fails, another transfer is busy, or the
    /// SQLite snapshot fails.
    pub async fn start_export(
        &self,
        req: WorkspaceExportRequest,
        is_signed_in_device: bool,
    ) -> Result<
        (
            String,
            impl Stream<Item = Result<Bytes, io::Error>> + Send + 'static,
        ),
        WorkspaceTransferError,
    > {
        let now = self.inner.clock.now();
        let (transfer_key, fingerprint, include_machine_key) = self
            .authorize_export(&req, is_signed_in_device, now)
            .await?;

        let permit = Arc::clone(&self.inner.active_op)
            .try_acquire_owned()
            .map_err(|_| WorkspaceTransferError::Busy)?;

        fs::create_dir_all(&self.inner.paths.data_dir)
            .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
        let stage_dir = tempfile::Builder::new()
            .prefix(".opensecond-export-")
            .tempdir_in(&self.inner.paths.data_dir)
            .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
        let snap_db = stage_dir.path().join("opensecond.db");
        self.inner
            .storage
            .snapshot_into(&snap_db)
            .await
            .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;

        let paths = self.inner.paths.clone();
        let random = Arc::clone(&self.inner.random);
        let envelope = self.inner.machine.as_ref().map(|machine| IdentityEnvelope {
            machine_id: machine.id().to_string(),
            public_key: machine.key().public_key().to_string(),
        });
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(16);

        tokio::task::spawn_blocking(move || {
            let _hold_permit = permit;
            let _hold_stage = stage_dir;
            let writer = ChannelWriter { tx: tx.clone() };
            let result = write_sealed_archive(
                writer,
                &SealedArchiveSpec {
                    paths: &paths,
                    staged_db: &snap_db,
                    master_key: &transfer_key,
                    random: random.as_ref(),
                    created_at: now,
                    identity_envelope: envelope.as_ref(),
                    include_machine_key,
                },
            );
            if let Err(err) = result
                && tx
                    .blocking_send(Err(io::Error::other(err.to_string())))
                    .is_err()
            {
                tracing::debug!("export stream receiver closed before error delivery");
            }
        });

        let byte_stream = stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        });
        Ok((fingerprint, byte_stream))
    }

    async fn authorize_export(
        &self,
        req: &WorkspaceExportRequest,
        is_signed_in_device: bool,
        now: Timestamp,
    ) -> Result<(zeroize::Zeroizing<[u8; 32]>, String, bool), WorkspaceTransferError> {
        if let Some(raw_token) = &req.redeem_token {
            let token = decode_token_b64(raw_token)?;
            let mut tickets = self.inner.tickets.lock().await;
            let redeemed = tickets.redeem_export(&token, now)?;
            return Ok((
                redeemed.transfer_key,
                redeemed.fingerprint,
                redeemed.include_machine_key,
            ));
        }
        if let Some(raw_code) = &req.code {
            let derived = parse_transfer_code(raw_code)?;
            let mut tickets = self.inner.tickets.lock().await;
            let redeemed = tickets.redeem_export(&derived.redeem_token, now)?;
            return Ok((
                redeemed.transfer_key,
                redeemed.fingerprint,
                redeemed.include_machine_key,
            ));
        }
        if let Some(raw_key) = &req.transfer_key {
            if !is_signed_in_device {
                return Err(WorkspaceTransferError::Unauthorized);
            }
            let key = decode_token_b64(raw_key)?;
            let fp = key_fingerprint(&key);
            return Ok((key, fp, req.include_machine_key.unwrap_or(false)));
        }
        Err(WorkspaceTransferError::BadRequest(
            "provide redeemToken, code, or transferKey".to_owned(),
        ))
    }

    /// Streams an encrypted upload to disk, decrypts & verifies integrity in staging, and
    /// atomically swaps the live workspace with automatic rollback on any failure.
    ///
    /// # Errors
    ///
    /// [`WorkspaceTransferError`] if busy, ciphertext/manifest/SQLite verification fails, or swap
    /// fails.
    pub async fn restore_from_stream(
        &self,
        transfer_key: [u8; 32],
        restore_machine_key: bool,
        body: Body,
    ) -> Result<WorkspaceRestoreResponse, WorkspaceTransferError> {
        let _permit = Arc::clone(&self.inner.active_op)
            .try_acquire_owned()
            .map_err(|_| WorkspaceTransferError::Busy)?;

        fs::create_dir_all(&self.inner.paths.data_dir)
            .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
        let tmp_dir = tempfile::Builder::new()
            .prefix(".opensecond-restore-upload-")
            .tempdir_in(&self.inner.paths.data_dir)
            .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
        let cipher_path = tmp_dir.path().join("bundle.oswt");
        write_body_to_file(body, &cipher_path).await?;

        let staged = stage_and_verify(
            &cipher_path,
            &self.inner.paths,
            transfer_key,
            self.inner.random.as_ref(),
            self.inner.storage.as_ref(),
        )
        .await?;

        let swap = PendingSwap::apply(
            staged,
            &self.inner.paths,
            restore_machine_key,
            self.inner.random.as_ref(),
        )?;
        let machine_key_restored = swap.machine_key_restored;
        let align_id = if machine_key_restored {
            self.inner
                .storage
                .load_machine_key(&self.inner.paths.machine_key_path)
                .await
                .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?
                .map(|key| key.machine_id())
        } else {
            self.inner.machine.as_ref().map(|machine| machine.id())
        };
        if let Err(err) = self
            .inner
            .storage
            .update_restored_settings(&self.inner.paths.db_file, align_id.as_ref(), None, None)
            .await
        {
            swap.rollback();
            return Err(WorkspaceTransferError::CorruptArchive(err.to_string()));
        }
        let manifest = swap.commit();
        Ok(WorkspaceRestoreResponse {
            restored: true,
            manifest,
            machine_key_restored,
            restart_required: true,
        })
    }

    /// Signs a primary-role handover statement (`action=sign`) or marks this server demoted to
    /// `runner` (`action=demote`) using single-use tokens bound to the active transfer ticket.
    ///
    /// # Errors
    ///
    /// [`WorkspaceTransferError`] on missing machine key, expired/replayed token, or prior
    /// demotion conflict.
    pub async fn handle_handover(
        &self,
        req: WorkspaceHandoverRequest,
    ) -> Result<WorkspaceHandoverResponse, WorkspaceTransferError> {
        let machine = self.inner.machine.as_ref().ok_or_else(|| {
            WorkspaceTransferError::BadRequest(
                "server has no machine identity key for handover".to_owned(),
            )
        })?;
        if req.action == HandoverAction::Sign {
            let current_role = self
                .inner
                .storage
                .workspace_role()
                .await
                .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
            if current_role.as_deref() == Some(ROLE_RUNNER) {
                return Err(WorkspaceTransferError::PrimaryConflict(
                    "this server was already demoted to runner".to_owned(),
                ));
            }
        }

        let token = decode_token_b64(&req.token)?;
        let now = self.inner.clock.now();
        {
            let mut tickets = self.inner.tickets.lock().await;
            match req.action {
                HandoverAction::Sign => tickets.redeem_handover(&token, now)?,
                HandoverAction::Demote => tickets.redeem_demote(&token, now)?,
            }
        }

        let new_machine_id = req.target_public_key.machine_id();
        if new_machine_id == machine.id() {
            return Err(WorkspaceTransferError::BadRequest(
                "target primary must use a distinct machine key".to_owned(),
            ));
        }

        let statement = KeyHandoverStatement::new(
            Role::Machine,
            machine.key().public_key(),
            req.target_public_key,
            req.time,
        );
        let old_signature = machine.key().sign(&statement);

        let demoted = req.action == HandoverAction::Demote;
        if demoted {
            self.inner
                .storage
                .mark_demoted(&new_machine_id)
                .await
                .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
        }

        Ok(WorkspaceHandoverResponse {
            old_machine_id: machine.id(),
            old_public_key: machine.key().public_key(),
            new_machine_id,
            new_public_key: req.target_public_key,
            time: req.time,
            old_signature,
            demoted,
        })
    }

    /// Starts an asynchronous workspace pull, restore, and optional primary promotion job,
    /// returning the initial job snapshot while emitting SSE progress events.
    ///
    /// # Errors
    ///
    /// [`WorkspaceTransferError`] on invalid code/URL or missing machine identity when primary
    /// promotion is requested.
    pub async fn start_migration(
        &self,
        req: StartMigrationRequest,
    ) -> Result<WorkspaceMigrationJob, WorkspaceTransferError> {
        let (source_url, clean_code) = parse_join_spec(&req.code, Some(&req.source_url))?;
        let material = parse_transfer_code(&clean_code)?;
        if req.promote_primary && self.inner.machine.is_none() {
            return Err(WorkspaceTransferError::BadRequest(
                "target server has no machine identity key for primary promotion".to_owned(),
            ));
        }
        let eff_directory_url = req
            .directory_url
            .as_deref()
            .map(normalize_http_url)
            .transpose()?
            .or_else(|| self.inner.directory_url.clone());
        let eff_relay_domain = req
            .relay_domain
            .clone()
            .or_else(|| self.inner.relay_domain.clone());
        if req.promote_primary && eff_directory_url.is_some() && eff_relay_domain.is_none() {
            return Err(WorkspaceTransferError::BadRequest(
                "relayDomain is required when promoting against a relay directory".to_owned(),
            ));
        }

        let job_id = format!(
            "mig_{}",
            hex_lower(
                &crypto::random_bytes::<12>(self.inner.random.as_ref())
                    .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?
            )
        );
        let now_str = self.inner.clock.now().to_string();
        let target_machine_id = self
            .inner
            .machine
            .as_ref()
            .map(|machine| machine.id().to_string());
        let snapshot = WorkspaceMigrationJob {
            id: job_id.clone(),
            phase: MigrationPhase::Preparing,
            bytes_transferred: 0,
            total_bytes: None,
            message: "Validating transfer ticket and preparing staging directory".to_owned(),
            source_url: source_url.clone(),
            source_machine_id: None,
            target_machine_id,
            promote_primary: req.promote_primary,
            started_at: now_str.clone(),
            updated_at: now_str.clone(),
            finished_at: None,
            error: None,
            manifest: None,
        };
        let initial_event = WorkspaceMigrationEvent {
            id: job_id.clone(),
            seq: 1,
            phase: MigrationPhase::Preparing,
            bytes_transferred: 0,
            total_bytes: None,
            message: snapshot.message.clone(),
            timestamp: now_str,
            error: None,
        };
        let (tx, _rx) = broadcast::channel(EVENT_HISTORY_CAPACITY);
        {
            let mut jobs = self.inner.jobs.lock().await;
            jobs.insert(
                job_id.clone(),
                MigrationJobRecord {
                    snapshot: snapshot.clone(),
                    history: vec![initial_event],
                    tx,
                },
            );
        }

        let inner = Arc::clone(&self.inner);
        let emitter = JobEmitter {
            job_id,
            inner: Arc::clone(&inner),
        };
        tokio::spawn(async move {
            run_migration_job(
                inner,
                emitter,
                source_url,
                material,
                req,
                eff_directory_url,
                eff_relay_domain,
            )
            .await;
        });

        Ok(snapshot)
    }

    /// Reads the latest snapshot of migration job `id`.
    pub async fn get_migration(&self, id: &str) -> Option<WorkspaceMigrationJob> {
        let jobs = self.inner.jobs.lock().await;
        jobs.get(id).map(|record| record.snapshot.clone())
    }

    /// Subscribes to historical + live SSE events for migration job `id`.
    pub async fn subscribe_migration(
        &self,
        id: &str,
    ) -> Option<(
        Vec<WorkspaceMigrationEvent>,
        broadcast::Receiver<WorkspaceMigrationEvent>,
    )> {
        let jobs = self.inner.jobs.lock().await;
        jobs.get(id)
            .map(|record| (record.history.clone(), record.tx.subscribe()))
    }
}

/// Bootstraps a fresh or replacement server via `--join-primary <CODE>` BEFORE `serve()` opens
/// SQLite connections, hydrating the sealed workspace and promoting this machine to `primary`.
///
/// # Errors
///
/// Returns an error string describing any configuration, network, crypto, or relay failure.
#[expect(
    clippy::too_many_lines,
    reason = "linear pre-boot join flow keeping pull, verify, swap, cutover, rollback, and demote together"
)]
pub async fn run_join_primary(
    params: JoinPrimaryParams,
    storage: &dyn WorkspaceStorage,
) -> Result<(), String> {
    let (source_url, clean_code) =
        parse_join_spec(&params.join_spec, params.fallback_source_url.as_deref())
            .map_err(|e| e.to_string())?;
    let material = parse_transfer_code(&clean_code).map_err(|e| e.to_string())?;
    let paths = params.paths;
    let target = TargetIdentity::Owned {
        id: params.machine_key.machine_id(),
        name: params.machine_name,
        key: Box::new(params.machine_key),
    };

    let http = crate::http::shared_client().map_err(|err| err.to_string())?;
    let directory_url = params
        .directory_url
        .as_deref()
        .map(normalize_http_url)
        .transpose()
        .map_err(|err| err.to_string())?;
    let relay_domain = params.relay_domain;
    let account_token = params
        .account_token
        .filter(|value| !value.trim().is_empty());

    fs::create_dir_all(&paths.data_dir).map_err(|err| err.to_string())?;
    let tmp_dir = tempfile::Builder::new()
        .prefix(".opensecond-join-")
        .tempdir_in(&paths.data_dir)
        .map_err(|err| err.to_string())?;
    let cipher_path = tmp_dir.path().join("bundle.oswt");

    pull_export_to_file(&http, &source_url, &material, &cipher_path, None, None)
        .await
        .map_err(|err| err.to_string())?;
    let staged = stage_and_verify(
        &cipher_path,
        &paths,
        *material.transfer_key,
        &OsRandom,
        storage,
    )
    .await
    .map_err(|err| err.to_string())?;
    let swap = PendingSwap::apply(staged, &paths, params.restore_machine_key, &OsRandom)
        .map_err(|err| err.to_string())?;

    let handover_time =
        UnixMillis::try_from(std::time::SystemTime::now()).unwrap_or(UnixMillis::MAX);
    if !swap.machine_key_restored
        && let Err(err) = execute_cutover(
            &http,
            &source_url,
            &material,
            &target,
            directory_url.as_deref(),
            relay_domain.as_ref(),
            account_token.as_deref(),
            handover_time,
        )
        .await
    {
        swap.rollback();
        return Err(err.to_string());
    }

    let final_target = if swap.machine_key_restored {
        let loaded = storage
            .load_machine_key(&paths.machine_key_path)
            .await
            .map_err(|err| err.to_string())?
            .ok_or_else(|| "restored machine key missing after swap".to_owned())?;
        TargetIdentity::Owned {
            id: loaded.machine_id(),
            name: target.name().clone(),
            key: Box::new(loaded),
        }
    } else {
        target
    };
    if let Err(err) = storage
        .update_restored_settings(
            &paths.db_file,
            Some(&final_target.id()),
            Some(ROLE_PRIMARY),
            Some(&final_target.id()),
        )
        .await
    {
        swap.rollback();
        return Err(err.to_string());
    }
    let _manifest = swap.commit();

    if !params.restore_machine_key
        && let Err(err) = send_demote(
            &http,
            &source_url,
            &material,
            final_target.key(),
            relay_domain.as_ref(),
            handover_time,
        )
        .await
    {
        tracing::warn!(%err, "failed notifying previous primary to record local demotion");
    }
    storage
        .verify_sqlite_integrity(&paths.db_file)
        .await
        .map_err(|err| err.to_string())?;
    tracing::info!(machine = %final_target.id(), "workspace hydrated and promoted as primary");
    Ok(())
}

#[derive(Clone)]
struct JobEmitter {
    job_id: String,
    inner: Arc<Inner>,
}

struct EmitUpdate {
    phase: MigrationPhase,
    bytes_transferred: u64,
    total_bytes: Option<u64>,
    message: String,
    error: Option<String>,
    manifest: Option<WorkspaceManifest>,
    source_machine_id: Option<String>,
}

impl JobEmitter {
    async fn emit(&self, update: EmitUpdate) {
        let ts = self.inner.clock.now().to_string();
        let mut jobs = self.inner.jobs.lock().await;
        let Some(record) = jobs.get_mut(&self.job_id) else {
            return;
        };
        let next_seq = record
            .history
            .last()
            .map_or(1, |ev| ev.seq.saturating_add(1));
        record.snapshot.phase = update.phase;
        record.snapshot.bytes_transferred = update.bytes_transferred;
        if update.total_bytes.is_some() {
            record.snapshot.total_bytes = update.total_bytes;
        }
        record.snapshot.message = update.message.clone();
        record.snapshot.updated_at = ts.clone();
        if update.source_machine_id.is_some() {
            record.snapshot.source_machine_id = update.source_machine_id;
        }
        if update.manifest.is_some() {
            record.snapshot.manifest = update.manifest;
        }
        if update.error.is_some() {
            record.snapshot.error = update.error.clone();
        }
        if update.phase.is_terminal() {
            record.snapshot.finished_at = Some(ts.clone());
        }
        let event = WorkspaceMigrationEvent {
            id: self.job_id.clone(),
            seq: next_seq,
            phase: update.phase,
            bytes_transferred: update.bytes_transferred,
            total_bytes: record.snapshot.total_bytes,
            message: update.message,
            timestamp: ts,
            error: update.error,
        };
        record.history.push(event.clone());
        if record.tx.send(event).is_err() {
            tracing::debug!(job_id = %self.job_id, "no SSE subscriber attached");
        }
    }

    async fn emit_phase(
        &self,
        phase: MigrationPhase,
        bytes_transferred: u64,
        total_bytes: Option<u64>,
        message: &str,
        source_machine_id: Option<String>,
    ) {
        self.emit(EmitUpdate {
            phase,
            bytes_transferred,
            total_bytes,
            message: message.to_owned(),
            error: None,
            manifest: None,
            source_machine_id,
        })
        .await;
    }

    async fn emit_terminal_error(
        &self,
        phase: MigrationPhase,
        bytes_transferred: u64,
        total_bytes: Option<u64>,
        message: &str,
        error: String,
        source_machine_id: Option<String>,
    ) {
        self.emit(EmitUpdate {
            phase,
            bytes_transferred,
            total_bytes,
            message: message.to_owned(),
            error: Some(error),
            manifest: None,
            source_machine_id,
        })
        .await;
    }
}

async fn run_migration_job(
    inner: Arc<Inner>,
    emitter: JobEmitter,
    source_url: String,
    material: DerivedTransferMaterial,
    req: StartMigrationRequest,
    directory_url: Option<String>,
    relay_domain: Option<RelayDomain>,
) {
    let Ok(permit) = Arc::clone(&inner.active_op).acquire_owned().await else {
        emitter
            .emit_terminal_error(
                MigrationPhase::Failed,
                0,
                None,
                "Migration lock unavailable",
                "migration semaphore closed".to_owned(),
                None,
            )
            .await;
        return;
    };
    let _hold_permit = permit;

    let Some((pulled, swap, source_machine_id)) = pull_verify_and_swap(
        &inner,
        &emitter,
        &source_url,
        &material,
        req.restore_machine_key,
    )
    .await
    else {
        return;
    };

    finish_post_swap_migration(
        &inner,
        &emitter,
        swap,
        pulled,
        &source_url,
        &material,
        &req,
        directory_url.as_deref(),
        relay_domain.as_ref(),
        source_machine_id,
    )
    .await;
}

async fn pull_verify_and_swap(
    inner: &Inner,
    emitter: &JobEmitter,
    source_url: &str,
    material: &DerivedTransferMaterial,
    restore_machine_key: bool,
) -> Option<(u64, PendingSwap, Option<String>)> {
    match pull_verify_and_swap_inner(inner, emitter, source_url, material, restore_machine_key)
        .await
    {
        Ok(ok) => Some(ok),
        Err((bytes, msg, err)) => {
            emitter
                .emit_terminal_error(
                    MigrationPhase::Failed,
                    bytes,
                    (bytes > 0).then_some(bytes),
                    msg,
                    err,
                    None,
                )
                .await;
            None
        }
    }
}

async fn pull_verify_and_swap_inner(
    inner: &Inner,
    emitter: &JobEmitter,
    source_url: &str,
    material: &DerivedTransferMaterial,
    restore_machine_key: bool,
) -> Result<(u64, PendingSwap, Option<String>), (u64, &'static str, String)> {
    fs::create_dir_all(&inner.paths.data_dir)
        .map_err(|err| (0, "Failed preparing workspace directory", err.to_string()))?;
    let tmp_dir = tempfile::Builder::new()
        .prefix(".opensecond-migration-")
        .tempdir_in(&inner.paths.data_dir)
        .map_err(|err| (0, "Failed creating staging temp folder", err.to_string()))?;
    let cipher_path = tmp_dir.path().join("bundle.oswt");

    emitter
        .emit_phase(
            MigrationPhase::Exporting,
            0,
            None,
            "Requesting sealed export stream from source primary",
            None,
        )
        .await;

    let pulled = pull_export_to_file(
        &inner.http,
        source_url,
        material,
        &cipher_path,
        Some(emitter),
        Some(&inner.stopping),
    )
    .await
    .map_err(|err| {
        (
            0,
            "Failed fetching sealed export from source",
            err.to_string(),
        )
    })?;

    emitter
        .emit_phase(
            MigrationPhase::Verifying,
            pulled,
            Some(pulled),
            "Verifying AEAD stream, manifest SHA-256 digests, and SQLite integrity",
            None,
        )
        .await;

    let staged = stage_and_verify(
        &cipher_path,
        &inner.paths,
        *material.transfer_key,
        inner.random.as_ref(),
        inner.storage.as_ref(),
    )
    .await
    .map_err(|err| {
        (
            pulled,
            "Archive or database integrity verification failed",
            err.to_string(),
        )
    })?;

    let source_machine_id = staged.manifest.source_machine_id.clone();
    emitter
        .emit_phase(
            MigrationPhase::Restoring,
            pulled,
            Some(pulled),
            "Swapping verified workspace files into live paths",
            source_machine_id.clone(),
        )
        .await;

    let swap = PendingSwap::apply(
        staged,
        &inner.paths,
        restore_machine_key,
        inner.random.as_ref(),
    )
    .map_err(|err| {
        (
            pulled,
            "Atomic workspace swap failed before completion",
            err.to_string(),
        )
    })?;
    Ok((pulled, swap, source_machine_id))
}

#[expect(
    clippy::too_many_arguments,
    reason = "sequential state-machine transition helper holding migration context"
)]
async fn finish_post_swap_migration(
    inner: &Inner,
    emitter: &JobEmitter,
    swap: PendingSwap,
    pulled: u64,
    source_url: &str,
    material: &DerivedTransferMaterial,
    req: &StartMigrationRequest,
    directory_url: Option<&str>,
    relay_domain: Option<&RelayDomain>,
    source_machine_id: Option<String>,
) {
    if !req.promote_primary {
        commit_restore_only(inner, emitter, swap, pulled, source_machine_id).await;
        return;
    }

    let Some(target_machine) = inner.machine.as_ref() else {
        swap.rollback();
        emitter
            .emit_terminal_error(
                MigrationPhase::RolledBack,
                pulled,
                Some(pulled),
                "Rolled back workspace restore: missing target machine key",
                "missing target machine key".to_owned(),
                source_machine_id,
            )
            .await;
        return;
    };

    emitter
        .emit_phase(
            MigrationPhase::Promoting,
            pulled,
            Some(pulled),
            "Signing handover and promoting this machine to primary",
            source_machine_id.clone(),
        )
        .await;

    let handover_time = clock_unix_millis(inner.clock.as_ref());
    let target_identity = TargetIdentity::from_machine(Arc::clone(target_machine));
    let (manifest, machine_key_restored) = match promote_and_commit_swap(
        inner,
        swap,
        source_url,
        material,
        &target_identity,
        directory_url,
        relay_domain,
        req.account_token.as_deref(),
        handover_time,
    )
    .await
    {
        Ok(res) => res,
        Err((msg, err)) => {
            emitter
                .emit_terminal_error(
                    MigrationPhase::RolledBack,
                    pulled,
                    Some(pulled),
                    msg,
                    err,
                    source_machine_id,
                )
                .await;
            return;
        }
    };

    if !machine_key_restored {
        emitter
            .emit_phase(
                MigrationPhase::DemotingSource,
                pulled,
                Some(pulled),
                "Recording old-primary demotion to runner",
                source_machine_id.clone(),
            )
            .await;
        if let Err(err) = send_demote(
            &inner.http,
            source_url,
            material,
            target_machine.key(),
            relay_domain,
            handover_time,
        )
        .await
        {
            tracing::warn!(%err, "failed sending local demotion notice to source primary");
        }
    }

    emitter
        .emit(EmitUpdate {
            phase: MigrationPhase::Completed,
            bytes_transferred: pulled,
            total_bytes: Some(pulled),
            message: "Workspace hydrated and promoted to primary cleanly".to_owned(),
            error: None,
            manifest: Some(manifest),
            source_machine_id,
        })
        .await;
}

#[expect(
    clippy::too_many_arguments,
    reason = "sequential cutover helper rolling back swap on any promotion or settings failure"
)]
async fn promote_and_commit_swap(
    inner: &Inner,
    swap: PendingSwap,
    source_url: &str,
    material: &DerivedTransferMaterial,
    target_machine: &TargetIdentity,
    directory_url: Option<&str>,
    relay_domain: Option<&RelayDomain>,
    account_token: Option<&str>,
    handover_time: UnixMillis,
) -> Result<(WorkspaceManifest, bool), (&'static str, String)> {
    if !swap.machine_key_restored
        && let Err(err) = execute_cutover(
            &inner.http,
            source_url,
            material,
            target_machine,
            directory_url,
            relay_domain,
            account_token,
            handover_time,
        )
        .await
    {
        swap.rollback();
        return Err((
            "Rolled back workspace restore after primary promotion failed",
            err.to_string(),
        ));
    }

    let target_id = resolved_machine_id(inner, target_machine, swap.machine_key_restored).await;
    if let Err(err) = inner
        .storage
        .update_restored_settings(
            &inner.paths.db_file,
            target_id.as_ref(),
            Some(ROLE_PRIMARY),
            target_id.as_ref(),
        )
        .await
    {
        swap.rollback();
        return Err((
            "Rolled back workspace restore after failing to update primary settings",
            err.to_string(),
        ));
    }

    let machine_key_restored = swap.machine_key_restored;
    let manifest = swap.commit();
    Ok((manifest, machine_key_restored))
}

async fn commit_restore_only(
    inner: &Inner,
    emitter: &JobEmitter,
    swap: PendingSwap,
    pulled: u64,
    source_machine_id: Option<String>,
) {
    let align_id = if swap.machine_key_restored {
        inner
            .storage
            .load_machine_key(&inner.paths.machine_key_path)
            .await
            .ok()
            .flatten()
            .map(|key| key.machine_id())
    } else {
        inner.machine.as_ref().map(|machine| machine.id())
    };
    if let Err(err) = inner
        .storage
        .update_restored_settings(&inner.paths.db_file, align_id.as_ref(), None, None)
        .await
    {
        swap.rollback();
        emitter
            .emit_terminal_error(
                MigrationPhase::RolledBack,
                pulled,
                Some(pulled),
                "Rolled back workspace restore after failing to align machine id setting",
                err.to_string(),
                source_machine_id,
            )
            .await;
        return;
    }
    let manifest = swap.commit();
    emitter
        .emit(EmitUpdate {
            phase: MigrationPhase::Completed,
            bytes_transferred: pulled,
            total_bytes: Some(pulled),
            message: "Workspace restored cleanly".to_owned(),
            error: None,
            manifest: Some(manifest),
            source_machine_id,
        })
        .await;
}

async fn resolved_machine_id(
    inner: &Inner,
    target_machine: &TargetIdentity,
    machine_key_restored: bool,
) -> Option<MachineId> {
    if machine_key_restored {
        inner
            .storage
            .load_machine_key(&inner.paths.machine_key_path)
            .await
            .ok()
            .flatten()
            .map(|key| key.machine_id())
    } else {
        Some(target_machine.id())
    }
}

async fn pull_export_to_file(
    http: &Client,
    source_url: &str,
    material: &DerivedTransferMaterial,
    dest_path: &Path,
    emitter: Option<&JobEmitter>,
    stopping: Option<&CancellationToken>,
) -> Result<u64, WorkspaceTransferError> {
    let url = format!(
        "{}{}",
        source_url.trim_end_matches('/'),
        paths::WORKSPACE_EXPORT
    );
    let body = WorkspaceExportRequest {
        redeem_token: Some(encode_token_b64(&material.redeem_token)),
        code: None,
        transfer_key: None,
        include_machine_key: None,
    };
    let mut response = http.post(&url).json(&body).send().await.map_err(|err| {
        WorkspaceTransferError::Upstream(format!("failed reaching source: {err}"))
    })?;
    if !response.status().is_success() {
        let status = response.status();
        let err_body = crate::http::read_body(response, 4096)
            .await
            .map_or_else(|_| String::new(), |b| b.text());
        return Err(WorkspaceTransferError::Upstream(format!(
            "source export refused with {status}: {err_body}"
        )));
    }
    if let Some(fp) = response
        .headers()
        .get(FINGERPRINT_HEADER)
        .and_then(|value| value.to_str().ok())
        && fp != material.fingerprint
    {
        return Err(WorkspaceTransferError::CorruptArchive(
            "source export key fingerprint mismatch".to_owned(),
        ));
    }

    let content_length = response.content_length();
    let mut file = tokio::fs::File::create(dest_path)
        .await
        .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
    let mut transferred = 0_u64;
    let mut next_emit_at = 0_u64;

    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| WorkspaceTransferError::Upstream(format!("stream read error: {err}")))?
    {
        if stopping.is_some_and(CancellationToken::is_cancelled) {
            return Err(WorkspaceTransferError::Upstream(
                "server shutting down during transfer".to_owned(),
            ));
        }
        transferred = transferred
            .checked_add(chunk.len() as u64)
            .filter(|&sum| sum <= MAX_CIPHERTEXT_BYTES)
            .ok_or_else(|| {
                WorkspaceTransferError::CorruptArchive("export exceeds 4 GiB limit".to_owned())
            })?;
        file.write_all(&chunk)
            .await
            .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
        if let Some(em) = emitter
            && transferred >= next_emit_at
        {
            next_emit_at = transferred.saturating_add(TRANSFER_PROGRESS_EMIT_BYTES);
            em.emit_phase(
                MigrationPhase::Transferring,
                transferred,
                content_length,
                "Transferring AEAD-encrypted workspace stream",
                None,
            )
            .await;
        }
    }
    file.flush()
        .await
        .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
    if let Some(em) = emitter {
        em.emit_phase(
            MigrationPhase::Transferring,
            transferred,
            Some(transferred),
            "Encrypted workspace transfer received",
            None,
        )
        .await;
    }
    Ok(transferred)
}

#[expect(
    clippy::too_many_arguments,
    reason = "handover and relay cutover helper taking explicit cutover endpoints"
)]
async fn execute_cutover(
    http: &Client,
    source_url: &str,
    material: &DerivedTransferMaterial,
    target_machine: &TargetIdentity,
    directory_url: Option<&str>,
    relay_domain: Option<&RelayDomain>,
    account_token: Option<&str>,
    handover_time: UnixMillis,
) -> Result<(), WorkspaceTransferError> {
    let handover_url = format!(
        "{}{}",
        source_url.trim_end_matches('/'),
        paths::WORKSPACE_HANDOVER
    );
    let sign_req = WorkspaceHandoverRequest {
        action: HandoverAction::Sign,
        token: encode_token_b64(&material.handover_token),
        target_public_key: target_machine.key().public_key(),
        relay_domain: relay_domain.cloned(),
        time: handover_time,
    };
    let sign_resp = http
        .post(&handover_url)
        .json(&sign_req)
        .send()
        .await
        .map_err(|err| {
            WorkspaceTransferError::Upstream(format!("handover request failed: {err}"))
        })?;
    if !sign_resp.status().is_success() {
        let status = sign_resp.status();
        let body = crate::http::read_body(sign_resp, 4096)
            .await
            .map_or_else(|_| String::new(), |b| b.text());
        return Err(WorkspaceTransferError::Upstream(format!(
            "source handover refused with {status}: {body}"
        )));
    }
    let signed: WorkspaceHandoverResponse = sign_resp
        .json()
        .await
        .map_err(|err| WorkspaceTransferError::Upstream(format!("invalid handover JSON: {err}")))?;

    let statement = KeyHandoverStatement::new(
        Role::Machine,
        signed.old_public_key,
        target_machine.key().public_key(),
        handover_time,
    );
    signed
        .old_public_key
        .verify(&statement, &signed.old_signature)
        .map_err(|_| {
            WorkspaceTransferError::Upstream(
                "source returned invalid handover signature".to_owned(),
            )
        })?;

    if let Some(dir_base) = directory_url {
        let domain = relay_domain.ok_or_else(|| {
            WorkspaceTransferError::BadRequest(
                "relay domain is required when promoting via directory".to_owned(),
            )
        })?;
        let promote_req = PromoteRequest::from_old_signature(
            signed.old_public_key,
            signed.old_signature,
            target_machine.key(),
            target_machine.name().clone(),
            domain.clone(),
            handover_time,
        );
        let promote_url = format!("{}{}", dir_base.trim_end_matches('/'), directory::PROMOTE);
        let mut req_builder = http.post(&promote_url).json(&promote_req);
        if let Some(bearer) = account_token {
            req_builder = req_builder.bearer_auth(bearer);
        }
        let promote_resp = req_builder.send().await.map_err(|err| {
            WorkspaceTransferError::Upstream(format!("relay promote request failed: {err}"))
        })?;
        if !promote_resp.status().is_success() {
            let status = promote_resp.status();
            let body = crate::http::read_body(promote_resp, 4096)
                .await
                .map_or_else(|_| String::new(), |b| b.text());
            return Err(WorkspaceTransferError::PrimaryConflict(format!(
                "relay directory rejected primary promotion ({status}): {body}"
            )));
        }
    }
    Ok(())
}

async fn send_demote(
    http: &Client,
    source_url: &str,
    material: &DerivedTransferMaterial,
    target_key: &SecretKey,
    relay_domain: Option<&RelayDomain>,
    handover_time: UnixMillis,
) -> Result<(), WorkspaceTransferError> {
    let handover_url = format!(
        "{}{}",
        source_url.trim_end_matches('/'),
        paths::WORKSPACE_HANDOVER
    );
    let demote_req = WorkspaceHandoverRequest {
        action: HandoverAction::Demote,
        token: encode_token_b64(&material.demote_token),
        target_public_key: target_key.public_key(),
        relay_domain: relay_domain.cloned(),
        time: handover_time,
    };
    let resp = http
        .post(&handover_url)
        .json(&demote_req)
        .send()
        .await
        .map_err(|err| WorkspaceTransferError::Upstream(format!("demote call failed: {err}")))?;
    if !resp.status().is_success() {
        let status = resp.status();
        return Err(WorkspaceTransferError::Upstream(format!(
            "source demote returned {status}"
        )));
    }
    Ok(())
}

async fn write_body_to_file(body: Body, path: &Path) -> Result<(), WorkspaceTransferError> {
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
    let mut stream = body.into_data_stream();
    let mut written = 0_u64;
    while let Some(next) = stream.next().await {
        let chunk = next
            .map_err(|err| WorkspaceTransferError::CorruptArchive(format!("read error: {err}")))?;
        written = written
            .checked_add(chunk.len() as u64)
            .filter(|&sum| sum <= MAX_CIPHERTEXT_BYTES)
            .ok_or_else(|| {
                WorkspaceTransferError::CorruptArchive(
                    "upload exceeds maximum workspace bundle limit".to_owned(),
                )
            })?;
        file.write_all(&chunk)
            .await
            .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
    }
    file.flush()
        .await
        .map_err(|err| WorkspaceTransferError::Internal(err.to_string()))?;
    Ok(())
}

fn normalize_http_url(raw: &str) -> Result<String, WorkspaceTransferError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if (!trimmed.starts_with("http://") && !trimmed.starts_with("https://"))
        || trimmed.contains(['?', '#'])
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(WorkspaceTransferError::BadRequest(format!(
            "expected http:// or https:// base URL without query or fragment: {raw}"
        )));
    }
    Ok(trimmed.to_owned())
}

fn clock_unix_millis(clock: &dyn Clock) -> UnixMillis {
    let ms = u64::try_from(clock.now().as_millisecond()).unwrap_or(0);
    UnixMillis::new(ms).unwrap_or(UnixMillis::MAX)
}
