//! Self-hosted server provisioning service backed by `opensecond-provisioner`.
//!
//! Coordinates provider catalog queries, deterministic cloud-init / generic Linux command
//! rendering (with optional Wave 3A `--join-primary` single-use transfer code minting),
//! asynchronous rollback-first cloud provisioning runs, SSE progress streaming, and explicit
//! teardown. Provider API tokens and join codes are never persisted or echoed in run snapshots,
//! error messages, or SSE events.

pub mod catalog;
pub mod probe;
pub mod transport;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use opensecond_api::provisioning::{
    CreateProvisionRunRequest, DeleteProvisionRunResponse, DestroyProvisionRunRequest,
    DestroyProvisionRunResponse, MintedJoinTransfer, ProvisionProgressEvent, ProvisionProgressKind,
    ProvisionProvider, ProvisionProvidersResponse, ProvisionRollbackOutcome, ProvisionRunSnapshot,
    ProvisionRunsPage, ProvisionSpecSummary, ProvisionStage, RenderProvisionRequest,
    RenderProvisionResponse,
};
use opensecond_api::workspace::TransferCodeRequest;
use opensecond_core::{Clock as CoreClock, RandomSource};
use opensecond_db::{SettingKey, SettingStore};
use opensecond_provisioner::providers::{digitalocean, hetzner};
use opensecond_provisioner::{
    ApiToken, CloudProvider, DigitalOceanProvider, GenericLinuxSpec, HetznerProvider,
    OrchestratorConfig, ProgressEvent, ProviderKind, ProvisionError, ProvisionOrchestrator,
    ProvisionProgress, ProvisionSpec, ProvisionStage as CoreStage, RollbackOutcome as CoreRollback,
    ServerId, render_cloud_init, render_generic_linux_command,
};
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;
use url::Url;
use zeroize::Zeroizing;

use self::probe::{HttpHealthProbe, TokioClock};
use self::transport::{ReqwestTransport, scrub_secrets};
use crate::services::live::LiveHub;
use crate::services::workspace_transfer::WorkspaceTransferService;

const PROVISIONING_RUNS_KEY: SettingKey<Vec<ProvisionRunSnapshot>> =
    SettingKey::new("provisioningRuns");
const STREAM_CAPACITY: usize = 128;
const MAX_PERSISTED_RUNS: usize = 50;
const MAX_EVENTS_PER_RUN: usize = 256;
const DESTROY_CANCEL_WAIT: Duration = Duration::from_secs(15);

/// Configuration and test overrides for [`ProvisioningService`].
#[derive(Clone, Debug, Default)]
pub struct ProvisioningConfig {
    /// Override `DigitalOcean` `/v2` base URL (test-only).
    pub digitalocean_base_url: Option<String>,
    /// Override Hetzner Cloud `/v1` base URL (test-only).
    pub hetzner_base_url: Option<String>,
    /// Override health probe URL (test-only).
    pub probe_override_url: Option<String>,
    /// Allow plain `http://` targeting loopback hosts (test-only).
    pub allow_loopback: bool,
    /// Orchestrator timeouts and retry settings.
    pub orchestrator: OrchestratorConfig,
}

/// Errors raised by [`ProvisioningService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProvisioningError {
    /// Invalid specification, missing required field, or rejected token.
    #[error("{0}")]
    BadRequest(String),
    /// Provisioning run does not exist.
    #[error("provisioning run not found")]
    NotFound,
    /// Deleting a run with an active server requires explicit teardown or a provider token.
    #[error("{0}")]
    Conflict(String),
    /// Provider API call failed during teardown.
    #[error("{0}")]
    Upstream(String),
    /// Internal storage, randomness, or runtime fault.
    #[error("{0}")]
    Internal(String),
}

/// Construction dependencies for [`ProvisioningService`].
#[derive(Clone, Debug)]
pub struct ProvisioningDeps {
    /// Settings store persisting non-secret provisioning run summaries.
    pub settings: SettingStore,
    /// Wave 3A workspace transfer service for minting single-use `--join-primary` codes.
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

struct RunRecord {
    snapshot: ProvisionRunSnapshot,
    tx: broadcast::Sender<ProvisionProgressEvent>,
    cancel: Option<CancellationToken>,
    done_rx: watch::Receiver<bool>,
}

/// Coordinates self-hosted server provisioning runs, rendering, SSE streaming, and teardown.
#[derive(Clone, Debug)]
pub struct ProvisioningService {
    inner: Arc<Inner>,
}

struct Inner {
    settings: SettingStore,
    workspace_transfer: WorkspaceTransferService,
    live: LiveHub,
    clock: Arc<dyn CoreClock>,
    random: Arc<dyn RandomSource>,
    stopping: CancellationToken,
    config: ProvisioningConfig,
    loaded: AtomicBool,
    load_lock: tokio::sync::Mutex<()>,
    persist_lock: tokio::sync::Mutex<()>,
    runs: std::sync::Mutex<HashMap<String, RunRecord>>,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvisioningInner")
            .field("allow_loopback", &self.config.allow_loopback)
            .finish_non_exhaustive()
    }
}

impl ProvisioningService {
    /// Builds a [`ProvisioningService`] from `deps`.
    #[must_use]
    pub fn new(deps: ProvisioningDeps) -> Self {
        Self {
            inner: Arc::new(Inner {
                settings: deps.settings,
                workspace_transfer: deps.workspace_transfer,
                live: deps.live,
                clock: deps.clock,
                random: deps.random,
                stopping: deps.stopping,
                config: deps.config,
                loaded: AtomicBool::new(false),
                load_lock: tokio::sync::Mutex::new(()),
                persist_lock: tokio::sync::Mutex::new(()),
                runs: std::sync::Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Returns the curated open-core provider catalog and allow-listed regions/sizes.
    #[must_use]
    pub fn providers(&self) -> ProvisionProvidersResponse {
        catalog::provider_catalog()
    }

    /// Renders deterministic cloud-init YAML and/or a generic Linux install command, optionally
    /// minting a single-use Wave 3A `--join-primary` transfer code.
    ///
    /// # Errors
    ///
    /// [`ProvisioningError::BadRequest`] when validation fails, or [`ProvisioningError::Internal`]
    /// if ticket generation fails.
    pub async fn render(
        &self,
        mut req: RenderProvisionRequest,
    ) -> Result<RenderProvisionResponse, ProvisioningError> {
        let explicit_code = take_join_code(req.join_primary, req.join_primary_code.take())?;
        let want_cloud_init = match req.provider {
            ProvisionProvider::DigitalOcean | ProvisionProvider::Hetzner => true,
            ProvisionProvider::GenericLinux => {
                req.hostname.is_some() || !req.ssh_public_keys.is_empty()
            }
        };
        preflight_render(
            &req,
            explicit_code.as_deref().map(String::as_str),
            want_cloud_init,
        )?;

        let (minted_code, join_transfer) = self
            .resolve_join_ticket(
                req.join_primary,
                explicit_code,
                req.join_primary_ttl_seconds,
                req.include_machine_key,
            )
            .await?;

        let secret_list: Vec<&str> = minted_code.iter().map(|s| s.as_str()).collect();
        let install_command = if req.provider == ProvisionProvider::GenericLinux {
            let generic_spec = GenericLinuxSpec {
                opensecond_version: req.opensecond_version.clone(),
                join_primary_code: minted_code.as_deref().map(ToOwned::to_owned),
                installer_url: req.installer_url.clone(),
            };
            Some(
                render_generic_linux_command(&generic_spec)
                    .map_err(|err| map_provision_error(&err, &secret_list))?,
            )
        } else {
            None
        };

        let cloud_init = if want_cloud_init {
            let spec = build_render_spec(&mut req, minted_code.as_deref().map(ToOwned::to_owned))?;
            Some(render_cloud_init(&spec).map_err(|err| map_provision_error(&err, &secret_list))?)
        } else {
            None
        };

        let cloud_init_bytes = cloud_init.as_ref().map(String::len);
        Ok(RenderProvisionResponse {
            provider: req.provider,
            cloud_init,
            cloud_init_bytes,
            install_command,
            open_tcp_ports: opensecond_provisioner::OPEN_TCP_PORTS.to_vec(),
            join_transfer,
        })
    }

    /// Validates input, optionally mints a Wave 3A transfer ticket, persists non-secret run
    /// metadata, and spawns an asynchronous rollback-first provisioning run.
    ///
    /// # Errors
    ///
    /// [`ProvisioningError::BadRequest`] when validation fails, or [`ProvisioningError::Internal`]
    /// on storage or entropy failure.
    pub async fn start_run(
        &self,
        mut req: CreateProvisionRunRequest,
    ) -> Result<ProvisionRunSnapshot, ProvisioningError> {
        self.ensure_loaded().await?;

        if !req.provider.has_api() {
            return Err(ProvisioningError::BadRequest(format!(
                "{} has no provisioning API; use POST /api/provisioning/render instead",
                req.provider
            )));
        }

        let explicit_join = take_join_code(req.join_primary, req.join_primary_code.take())?;
        let raw_token = Zeroizing::new(std::mem::take(&mut req.api_token));
        let token = ApiToken::new(raw_token.as_str())
            .map_err(|err| ProvisioningError::BadRequest(err.to_string()))?;

        // Validate spec and cloud-init size before minting any single-use transfer code.
        let preflight_spec = build_run_spec(
            &req,
            req.ssh_public_keys.clone(),
            explicit_join.as_deref().map(ToOwned::to_owned),
        );
        let preflight_secrets: Vec<&str> = [
            Some(raw_token.as_str()),
            explicit_join.as_deref().map(String::as_str),
        ]
        .into_iter()
        .flatten()
        .collect();
        render_cloud_init(&preflight_spec)
            .map_err(|err| map_provision_error(&err, &preflight_secrets))?;

        let (effective_join, join_transfer) = self
            .resolve_join_ticket(
                req.join_primary,
                explicit_join,
                req.join_primary_ttl_seconds,
                req.include_machine_key,
            )
            .await?;

        let ssh_public_keys = std::mem::take(&mut req.ssh_public_keys);
        let spec = build_run_spec(
            &req,
            ssh_public_keys,
            effective_join.as_deref().map(ToOwned::to_owned),
        );
        let run_id = self.next_run_id()?;
        let now_str = self.inner.clock.now().to_string();
        let auto_delete = req.auto_delete_on_failure.unwrap_or(true);

        let snapshot = initial_run_snapshot(
            &run_id,
            req.provider,
            &spec,
            req.join_primary || effective_join.is_some(),
            auto_delete,
            &now_str,
            join_transfer,
        );

        let run_cancel = self.inner.stopping.child_token();
        let (done_tx, done_rx) = watch::channel(false);
        let (tx, _) = broadcast::channel(STREAM_CAPACITY);

        {
            let mut runs = self.lock_runs();
            runs.insert(
                run_id.clone(),
                RunRecord {
                    snapshot: snapshot.clone(),
                    tx,
                    cancel: Some(run_cancel.clone()),
                    done_rx,
                },
            );
        }
        self.persist().await?;

        let service = self.clone();
        let task_run_id = run_id.clone();
        let provider_kind = req.provider;
        tokio::spawn(async move {
            service
                .execute_run(
                    task_run_id,
                    provider_kind,
                    spec,
                    token,
                    raw_token,
                    effective_join,
                    auto_delete,
                    run_cancel,
                    done_tx,
                )
                .await;
        });

        Ok(snapshot)
    }

    async fn resolve_join_ticket(
        &self,
        join_primary: bool,
        explicit_code: Option<Zeroizing<String>>,
        ttl_seconds: Option<u64>,
        include_machine_key: bool,
    ) -> Result<(Option<Zeroizing<String>>, Option<MintedJoinTransfer>), ProvisioningError> {
        if !join_primary {
            return Ok((explicit_code, None));
        }
        let ticket = self
            .inner
            .workspace_transfer
            .create_transfer_code(TransferCodeRequest {
                ttl_seconds,
                include_machine_key: Some(include_machine_key),
                source_url: None,
            })
            .await
            .map_err(|err| ProvisioningError::BadRequest(err.to_string()))?;
        let meta = MintedJoinTransfer {
            expires_at: ticket.expires_at,
            source_url: ticket.source_url,
            fingerprint: ticket.fingerprint,
            include_machine_key: ticket.include_machine_key,
        };
        Ok((Some(Zeroizing::new(ticket.code)), Some(meta)))
    }

    fn next_run_id(&self) -> Result<String, ProvisioningError> {
        let mut random_bytes = [0u8; 12];
        self.inner
            .random
            .fill(&mut random_bytes)
            .map_err(|err| ProvisioningError::Internal(err.to_string()))?;
        Ok(format!("prov_{}", hex_lower(&random_bytes)))
    }

    /// Lists all non-secret provisioning runs ordered newest-first.
    ///
    /// # Errors
    ///
    /// [`ProvisioningError::Internal`] if persisted settings cannot be read.
    pub async fn list_runs(&self) -> Result<ProvisionRunsPage, ProvisioningError> {
        self.ensure_loaded().await?;
        let mut runs: Vec<ProvisionRunSnapshot> = {
            let guard = self.lock_runs();
            guard.values().map(|rec| rec.snapshot.clone()).collect()
        };
        runs.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(ProvisionRunsPage { runs })
    }

    /// Reads one provisioning run snapshot by `id`.
    ///
    /// # Errors
    ///
    /// [`ProvisioningError::NotFound`] or [`ProvisioningError::Internal`].
    pub async fn get_run(&self, id: &str) -> Result<ProvisionRunSnapshot, ProvisioningError> {
        self.ensure_loaded().await?;
        let guard = self.lock_runs();
        guard
            .get(id)
            .map(|rec| rec.snapshot.clone())
            .ok_or(ProvisioningError::NotFound)
    }

    /// Subscribes to historical and live SSE progress events for run `id`.
    ///
    /// # Errors
    ///
    /// [`ProvisioningError::NotFound`] or [`ProvisioningError::Internal`].
    pub async fn subscribe_run(
        &self,
        id: &str,
    ) -> Result<
        (
            Vec<ProvisionProgressEvent>,
            broadcast::Receiver<ProvisionProgressEvent>,
        ),
        ProvisioningError,
    > {
        self.ensure_loaded().await?;
        let guard = self.lock_runs();
        let rec = guard.get(id).ok_or(ProvisioningError::NotFound)?;
        Ok((rec.snapshot.events.clone(), rec.tx.subscribe()))
    }

    /// Cancels an active run (triggering rollback destruction) or destroys a created server for
    /// a finished/kept run.
    ///
    /// # Errors
    ///
    /// [`ProvisioningError::NotFound`], [`ProvisioningError::BadRequest`],
    /// [`ProvisioningError::Upstream`], or [`ProvisioningError::Internal`].
    pub async fn destroy_run(
        &self,
        id: &str,
        mut req: DestroyProvisionRunRequest,
    ) -> Result<DestroyProvisionRunResponse, ProvisioningError> {
        self.ensure_loaded().await?;
        let raw_token = req
            .api_token
            .take()
            .filter(|t| !t.trim().is_empty())
            .map(Zeroizing::new);

        let (active_cancel, mut done_rx) = {
            let guard = self.lock_runs();
            let rec = guard.get(id).ok_or(ProvisioningError::NotFound)?;
            (rec.cancel.clone(), rec.done_rx.clone())
        };

        let mut canceled = false;
        if let Some(cancel) = active_cancel {
            canceled = true;
            cancel.cancel();
            drop(tokio::time::timeout(DESTROY_CANCEL_WAIT, done_rx.wait_for(|&done| done)).await);
        }

        let current = self.get_run(id).await?;
        let needs_explicit_destroy = current.server_id.is_some()
            && !current.destroyed
            && !matches!(
                current.rollback,
                Some(
                    ProvisionRollbackOutcome::NotNeeded
                        | ProvisionRollbackOutcome::Destroyed { .. }
                )
            );

        if !needs_explicit_destroy {
            return Ok(DestroyProvisionRunResponse {
                id: id.to_owned(),
                destroyed: true,
                canceled,
                server_id: current.server_id.clone(),
                run: current,
            });
        }

        let server_id_str = current.server_id.clone().unwrap_or_default();
        let raw = raw_token.ok_or_else(|| {
            ProvisioningError::BadRequest(
                "apiToken is required to destroy a provisioned server".to_owned(),
            )
        })?;
        let token = ApiToken::new(raw.as_str())
            .map_err(|err| ProvisioningError::BadRequest(err.to_string()))?;

        self.destroy_server_ephemeral(current.spec.provider, &server_id_str, token, raw.as_str())
            .await?;

        let now_str = self.inner.clock.now().to_string();
        let updated = {
            let mut guard = self.lock_runs();
            let rec = guard.get_mut(id).ok_or(ProvisioningError::NotFound)?;
            let next_seq = rec
                .snapshot
                .events
                .last()
                .map_or(0, |last| last.sequence.saturating_add(1));
            let ev = ProvisionProgressEvent {
                run_id: id.to_owned(),
                sequence: next_seq,
                stage: rec.snapshot.stage,
                elapsed_ms: rec.snapshot.events.last().map_or(0, |last| last.elapsed_ms),
                server_id: Some(server_id_str.clone()),
                ipv4: rec.snapshot.ipv4.clone(),
                event: ProvisionProgressKind::Destroyed {
                    server_id: server_id_str.clone(),
                },
                timestamp: now_str.clone(),
            };
            push_bounded_event(&mut rec.snapshot.events, ev.clone());
            rec.snapshot.destroyed = true;
            rec.snapshot.destroyed_at = Some(now_str.clone());
            rec.snapshot.updated_at = now_str;
            drop(rec.tx.send(ev.clone()));
            self.inner.live.publish_provisioning_progress(ev);
            rec.snapshot.clone()
        };
        self.persist().await?;

        Ok(DestroyProvisionRunResponse {
            id: id.to_owned(),
            destroyed: true,
            canceled,
            server_id: Some(server_id_str),
            run: updated,
        })
    }

    /// Removes a run record from history, destroying an active server first if a provider token is
    /// supplied (or if the run can be cancelled during in-progress rollback).
    ///
    /// # Errors
    ///
    /// [`ProvisioningError::NotFound`], [`ProvisioningError::Conflict`],
    /// [`ProvisioningError::BadRequest`], [`ProvisioningError::Upstream`], or
    /// [`ProvisioningError::Internal`].
    pub async fn delete_run(
        &self,
        id: &str,
        api_token: Option<Zeroizing<String>>,
    ) -> Result<DeleteProvisionRunResponse, ProvisioningError> {
        self.ensure_loaded().await?;
        let (is_active, snapshot) = {
            let guard = self.lock_runs();
            let rec = guard.get(id).ok_or(ProvisioningError::NotFound)?;
            (rec.cancel.is_some(), rec.snapshot.clone())
        };

        let has_live_server = snapshot.server_id.is_some()
            && !snapshot.destroyed
            && !matches!(
                snapshot.rollback,
                Some(
                    ProvisionRollbackOutcome::NotNeeded
                        | ProvisionRollbackOutcome::Destroyed { .. }
                )
            );

        let destroyed_server_id = if is_active || has_live_server {
            if !is_active && api_token.is_none() {
                return Err(ProvisioningError::Conflict(format!(
                    "server {} is still active; pass {} or call POST /api/provisioning/runs/{id}/destroy first",
                    snapshot.server_id.as_deref().unwrap_or("unknown"),
                    opensecond_api::provisioning::PROVIDER_API_TOKEN_HEADER
                )));
            }
            let res = self
                .destroy_run(
                    id,
                    DestroyProvisionRunRequest {
                        api_token: api_token.map(|t| (*t).clone()),
                    },
                )
                .await?;
            res.server_id
        } else {
            None
        };

        {
            let mut guard = self.lock_runs();
            guard.remove(id);
        }
        self.persist().await?;

        Ok(DeleteProvisionRunResponse {
            id: id.to_owned(),
            deleted: true,
            destroyed_server_id,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "background task consumes owned secrets and drops them immediately on completion"
    )]
    async fn execute_run(
        &self,
        run_id: String,
        provider_kind: ProvisionProvider,
        spec: ProvisionSpec,
        token: ApiToken,
        raw_token: Zeroizing<String>,
        join_code: Option<Zeroizing<String>>,
        auto_delete_on_failure: bool,
        run_cancel: CancellationToken,
        done_tx: watch::Sender<bool>,
    ) {
        let rolling_back = Arc::new(AtomicBool::new(false));
        let mut config = self.inner.config.orchestrator;
        config.auto_delete_on_failure = auto_delete_on_failure;

        let transport = self.build_transport(provider_kind, Some(run_cancel.clone()));
        let probe = HttpHealthProbe::new(
            self.inner.config.probe_override_url.clone(),
            self.inner.config.allow_loopback,
            run_cancel.clone(),
        );
        let clock = TokioClock::new(run_cancel.clone(), Arc::clone(&rolling_back));

        let mut secrets_to_scrub: Vec<&str> = vec![raw_token.as_str()];
        if let Some(code) = join_code.as_deref() {
            secrets_to_scrub.push(code);
        }

        let outcome = match provider_kind {
            ProvisionProvider::DigitalOcean => {
                let mut adapter = DigitalOceanProvider::new(transport, token);
                if let Some(base) = &self.inner.config.digitalocean_base_url {
                    match adapter.with_base_url(base) {
                        Ok(updated) => adapter = updated,
                        Err(err) => {
                            self.fail_early(&run_id, &err.to_string(), &secrets_to_scrub)
                                .await;
                            done_tx.send_replace(true);
                            return;
                        }
                    }
                }
                self.run_orchestrator(
                    &run_id,
                    adapter,
                    probe,
                    clock,
                    config,
                    &spec,
                    &rolling_back,
                    &secrets_to_scrub,
                )
                .await
            }
            ProvisionProvider::Hetzner => {
                let mut adapter = HetznerProvider::new(transport, token);
                if let Some(base) = &self.inner.config.hetzner_base_url {
                    match adapter.with_base_url(base) {
                        Ok(updated) => adapter = updated,
                        Err(err) => {
                            self.fail_early(&run_id, &err.to_string(), &secrets_to_scrub)
                                .await;
                            done_tx.send_replace(true);
                            return;
                        }
                    }
                }
                self.run_orchestrator(
                    &run_id,
                    adapter,
                    probe,
                    clock,
                    config,
                    &spec,
                    &rolling_back,
                    &secrets_to_scrub,
                )
                .await
            }
            ProvisionProvider::GenericLinux => {
                self.fail_early(
                    &run_id,
                    "generic_linux has no provisioning API",
                    &secrets_to_scrub,
                )
                .await;
                done_tx.send_replace(true);
                return;
            }
        };

        self.finalize_run(&run_id, &outcome, &secrets_to_scrub);

        if let Err(err) = self.persist().await {
            tracing::error!(run_id = %run_id, error = %err, "failed persisting provisioning run");
        }
        done_tx.send_replace(true);
    }

    fn finalize_run(
        &self,
        run_id: &str,
        outcome: &Result<
            opensecond_provisioner::ProvisionedServer,
            opensecond_provisioner::ProvisionFailure,
        >,
        secrets_to_scrub: &[&str],
    ) {
        let now_str = self.inner.clock.now().to_string();
        let mut guard = self.lock_runs();
        let Some(rec) = guard.get_mut(run_id) else {
            return;
        };
        rec.cancel = None;
        rec.snapshot.updated_at.clone_from(&now_str);
        rec.snapshot.finished_at = Some(now_str.clone());
        match outcome {
            Ok(server) => {
                rec.snapshot.stage = ProvisionStage::Ready;
                rec.snapshot.server_id = Some(server.server_id.as_str().to_owned());
                rec.snapshot.ipv4 = Some(server.ipv4.to_string());
            }
            Err(failure) => {
                rec.snapshot.stage = ProvisionStage::Failed;
                rec.snapshot.error =
                    Some(scrub_secrets(&failure.error.to_string(), secrets_to_scrub));
                let rb = to_api_rollback(&failure.rollback, secrets_to_scrub);
                if matches!(rb, ProvisionRollbackOutcome::Destroyed { .. }) {
                    rec.snapshot.destroyed = true;
                    rec.snapshot.destroyed_at = Some(now_str);
                }
                rec.snapshot.rollback = Some(rb);
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "generic runner passes concrete adapter, probe, clock, and run context once"
    )]
    async fn run_orchestrator<P: CloudProvider>(
        &self,
        run_id: &str,
        adapter: P,
        probe: HttpHealthProbe,
        clock: TokioClock,
        config: OrchestratorConfig,
        spec: &ProvisionSpec,
        rolling_back: &AtomicBool,
        secrets_to_scrub: &[&str],
    ) -> Result<opensecond_provisioner::ProvisionedServer, opensecond_provisioner::ProvisionFailure>
    {
        let orchestrator = ProvisionOrchestrator::with_config(adapter, probe, clock, config);
        orchestrator
            .provision(spec, |progress| {
                if progress.stage == CoreStage::RollingBack {
                    rolling_back.store(true, Ordering::Relaxed);
                }
                self.record_progress(run_id, progress, secrets_to_scrub);
            })
            .await
    }

    async fn fail_early(&self, run_id: &str, raw_error: &str, secrets: &[&str]) {
        let now_str = self.inner.clock.now().to_string();
        let error = scrub_secrets(raw_error, secrets);
        {
            let mut guard = self.lock_runs();
            if let Some(rec) = guard.get_mut(run_id) {
                let next_seq = rec
                    .snapshot
                    .events
                    .last()
                    .map_or(0, |last| last.sequence.saturating_add(1));
                let ev = ProvisionProgressEvent {
                    run_id: run_id.to_owned(),
                    sequence: next_seq,
                    stage: ProvisionStage::Failed,
                    elapsed_ms: 0,
                    server_id: None,
                    ipv4: None,
                    event: ProvisionProgressKind::Failed {
                        failed_stage: ProvisionStage::Validating,
                        error: error.clone(),
                        rollback: ProvisionRollbackOutcome::NotNeeded,
                    },
                    timestamp: now_str.clone(),
                };
                push_bounded_event(&mut rec.snapshot.events, ev.clone());
                rec.snapshot.stage = ProvisionStage::Failed;
                rec.snapshot.error = Some(error);
                rec.snapshot.rollback = Some(ProvisionRollbackOutcome::NotNeeded);
                rec.snapshot.updated_at.clone_from(&now_str);
                rec.snapshot.finished_at = Some(now_str);
                rec.cancel = None;
                drop(rec.tx.send(ev.clone()));
                self.inner.live.publish_provisioning_progress(ev);
            }
        }
        drop(self.persist().await);
    }

    fn record_progress(&self, run_id: &str, progress: &ProvisionProgress, secrets: &[&str]) {
        let now_str = self.inner.clock.now().to_string();
        let stage = to_api_stage(progress.stage);
        let server_id = progress.server_id.as_ref().map(|id| id.as_str().to_owned());
        let ipv4 = progress.ipv4.map(|ip| ip.to_string());
        let event_kind = to_api_progress_kind(&progress.event, secrets);

        let ev = ProvisionProgressEvent {
            run_id: run_id.to_owned(),
            sequence: progress.sequence,
            stage,
            elapsed_ms: progress.elapsed_ms,
            server_id: server_id.clone(),
            ipv4: ipv4.clone(),
            event: event_kind.clone(),
            timestamp: now_str.clone(),
        };

        let mut guard = self.lock_runs();
        if let Some(rec) = guard.get_mut(run_id) {
            rec.snapshot.stage = stage;
            if server_id.is_some() {
                rec.snapshot.server_id = server_id;
            }
            if ipv4.is_some() {
                rec.snapshot.ipv4 = ipv4;
            }
            rec.snapshot.updated_at.clone_from(&now_str);
            if stage.is_terminal() {
                rec.snapshot.finished_at = Some(now_str.clone());
                rec.cancel = None;
            }
            if let ProvisionProgressKind::Failed {
                error, rollback, ..
            } = &event_kind
            {
                rec.snapshot.error = Some(error.clone());
                if matches!(rollback, ProvisionRollbackOutcome::Destroyed { .. }) {
                    rec.snapshot.destroyed = true;
                    rec.snapshot.destroyed_at = Some(now_str);
                }
                rec.snapshot.rollback = Some(rollback.clone());
            }
            push_bounded_event(&mut rec.snapshot.events, ev.clone());
            drop(rec.tx.send(ev.clone()));
            self.inner.live.publish_provisioning_progress(ev);
        }
    }

    async fn destroy_server_ephemeral(
        &self,
        provider_kind: ProvisionProvider,
        server_id_str: &str,
        token: ApiToken,
        raw_token: &str,
    ) -> Result<(), ProvisioningError> {
        let server_id = ServerId::new(server_id_str)
            .map_err(|err| ProvisioningError::BadRequest(err.to_string()))?;
        let transport = self.build_transport(provider_kind, None);
        let secrets = [raw_token];

        let result = match provider_kind {
            ProvisionProvider::DigitalOcean => {
                let mut adapter = DigitalOceanProvider::new(transport, token);
                if let Some(base) = &self.inner.config.digitalocean_base_url {
                    adapter = adapter
                        .with_base_url(base)
                        .map_err(|err| ProvisioningError::Internal(err.to_string()))?;
                }
                destroy_with_retry(&adapter, &server_id, &self.inner.config.orchestrator).await
            }
            ProvisionProvider::Hetzner => {
                let mut adapter = HetznerProvider::new(transport, token);
                if let Some(base) = &self.inner.config.hetzner_base_url {
                    adapter = adapter
                        .with_base_url(base)
                        .map_err(|err| ProvisioningError::Internal(err.to_string()))?;
                }
                destroy_with_retry(&adapter, &server_id, &self.inner.config.orchestrator).await
            }
            ProvisionProvider::GenericLinux => {
                return Err(ProvisioningError::BadRequest(
                    "generic_linux servers cannot be destroyed via provider API".to_owned(),
                ));
            }
        };

        result.map_err(|err| ProvisioningError::Upstream(scrub_secrets(&err.to_string(), &secrets)))
    }

    fn build_transport(
        &self,
        provider_kind: ProvisionProvider,
        cancel: Option<CancellationToken>,
    ) -> ReqwestTransport {
        let (default_base, override_base) = match provider_kind {
            ProvisionProvider::DigitalOcean => (
                digitalocean::DEFAULT_BASE_URL,
                self.inner.config.digitalocean_base_url.as_deref(),
            ),
            ProvisionProvider::Hetzner | ProvisionProvider::GenericLinux => (
                hetzner::DEFAULT_BASE_URL,
                self.inner.config.hetzner_base_url.as_deref(),
            ),
        };
        let target = override_base.unwrap_or(default_base);
        let mut hosts = Vec::new();
        if let Ok(url) = Url::parse(target)
            && let Some(host) = url.host_str()
        {
            hosts.push(host.to_owned());
        }
        ReqwestTransport::new(hosts, self.inner.config.allow_loopback, cancel)
    }

    async fn ensure_loaded(&self) -> Result<(), ProvisioningError> {
        if self.inner.loaded.load(Ordering::Acquire) {
            return Ok(());
        }
        let _load_guard = self.inner.load_lock.lock().await;
        if self.inner.loaded.load(Ordering::Acquire) {
            return Ok(());
        }
        let stored = self
            .inner
            .settings
            .get(&PROVISIONING_RUNS_KEY)
            .await
            .map_err(|err| ProvisioningError::Internal(err.to_string()))?
            .unwrap_or_default();

        let now_str = self.inner.clock.now().to_string();
        let mut guard = self.lock_runs();
        for mut snap in stored {
            if !snap.stage.is_terminal() {
                snap.stage = ProvisionStage::Failed;
                snap.error
                    .get_or_insert_with(|| "server restarted while provisioning".to_owned());
                snap.finished_at.get_or_insert_with(|| now_str.clone());
                snap.updated_at.clone_from(&now_str);
            }
            let id = snap.id.clone();
            let (tx, _) = broadcast::channel(STREAM_CAPACITY);
            let (_, done_rx) = watch::channel(true);
            guard.entry(id).or_insert(RunRecord {
                snapshot: snap,
                tx,
                cancel: None,
                done_rx,
            });
        }
        self.inner.loaded.store(true, Ordering::Release);
        Ok(())
    }

    async fn persist(&self) -> Result<(), ProvisioningError> {
        let _persist_guard = self.inner.persist_lock.lock().await;
        let mut list: Vec<ProvisionRunSnapshot> = {
            let guard = self.lock_runs();
            guard.values().map(|rec| rec.snapshot.clone()).collect()
        };
        list.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        list.truncate(MAX_PERSISTED_RUNS);
        self.inner
            .settings
            .set(&PROVISIONING_RUNS_KEY, &list)
            .await
            .map_err(|err| ProvisioningError::Internal(err.to_string()))
    }

    fn lock_runs(&self) -> std::sync::MutexGuard<'_, HashMap<String, RunRecord>> {
        self.inner
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

async fn destroy_with_retry<P: CloudProvider>(
    provider: &P,
    server_id: &ServerId,
    config: &OrchestratorConfig,
) -> Result<(), opensecond_provisioner::ProviderError> {
    let attempts = config.destroy_attempts.max(1);
    let mut delay = config.destroy_retry_delay;
    for attempt in 1..=attempts {
        match provider.destroy_server(server_id).await {
            Ok(()) => return Ok(()),
            Err(err) if err.is_transient() && attempt < attempts => {
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2);
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn push_bounded_event(events: &mut Vec<ProvisionProgressEvent>, ev: ProvisionProgressEvent) {
    if events.len() >= MAX_EVENTS_PER_RUN {
        let excess = events.len() + 1 - MAX_EVENTS_PER_RUN;
        events.drain(0..excess);
    }
    events.push(ev);
}

fn to_core_provider(provider: ProvisionProvider) -> ProviderKind {
    match provider {
        ProvisionProvider::DigitalOcean => ProviderKind::DigitalOcean,
        ProvisionProvider::Hetzner => ProviderKind::Hetzner,
        ProvisionProvider::GenericLinux => ProviderKind::GenericLinux,
    }
}

fn to_api_stage(stage: CoreStage) -> ProvisionStage {
    match stage {
        CoreStage::Validating => ProvisionStage::Validating,
        CoreStage::CreatingServer => ProvisionStage::CreatingServer,
        CoreStage::WaitingForIp => ProvisionStage::WaitingForIp,
        CoreStage::Bootstrapping => ProvisionStage::Bootstrapping,
        CoreStage::WaitingForHealth => ProvisionStage::WaitingForHealth,
        CoreStage::Ready => ProvisionStage::Ready,
        CoreStage::RollingBack => ProvisionStage::RollingBack,
        CoreStage::Failed => ProvisionStage::Failed,
    }
}

fn to_api_rollback(rollback: &CoreRollback, secrets: &[&str]) -> ProvisionRollbackOutcome {
    match rollback {
        CoreRollback::NotNeeded => ProvisionRollbackOutcome::NotNeeded,
        CoreRollback::Destroyed { server_id } => ProvisionRollbackOutcome::Destroyed {
            server_id: server_id.as_str().to_owned(),
        },
        CoreRollback::KeptByRequest { server_id } => ProvisionRollbackOutcome::KeptByRequest {
            server_id: server_id.as_str().to_owned(),
        },
        CoreRollback::DestroyFailed { server_id, error } => {
            ProvisionRollbackOutcome::DestroyFailed {
                server_id: server_id.as_str().to_owned(),
                error: scrub_secrets(error, secrets),
            }
        }
        CoreRollback::CreateOutcomeUnknown { name } => {
            ProvisionRollbackOutcome::CreateOutcomeUnknown { name: name.clone() }
        }
    }
}

fn to_api_progress_kind(event: &ProgressEvent, secrets: &[&str]) -> ProvisionProgressKind {
    match event {
        ProgressEvent::Entered => ProvisionProgressKind::Entered,
        ProgressEvent::Waiting { attempt, observed } => ProvisionProgressKind::Waiting {
            attempt: *attempt,
            observed: scrub_secrets(observed, secrets),
        },
        ProgressEvent::RetryingDestroy { attempt, error } => {
            ProvisionProgressKind::RetryingDestroy {
                attempt: *attempt,
                error: scrub_secrets(error, secrets),
            }
        }
        ProgressEvent::Failed {
            failed_stage,
            error,
            rollback,
        } => ProvisionProgressKind::Failed {
            failed_stage: to_api_stage(*failed_stage),
            error: scrub_secrets(error, secrets),
            rollback: to_api_rollback(rollback, secrets),
        },
    }
}

fn map_provision_error(err: &ProvisionError, secrets: &[&str]) -> ProvisioningError {
    ProvisioningError::BadRequest(scrub_secrets(&err.to_string(), secrets))
}

fn take_join_code(
    join_primary: bool,
    raw: Option<String>,
) -> Result<Option<Zeroizing<String>>, ProvisioningError> {
    let explicit = raw
        .filter(|code| !code.trim().is_empty())
        .map(Zeroizing::new);
    if join_primary && explicit.is_some() {
        return Err(ProvisioningError::BadRequest(
            "joinPrimary and joinPrimaryCode are mutually exclusive".to_owned(),
        ));
    }
    Ok(explicit)
}

fn preflight_render(
    req: &RenderProvisionRequest,
    explicit_code: Option<&str>,
    want_cloud_init: bool,
) -> Result<(), ProvisioningError> {
    if req.provider == ProvisionProvider::GenericLinux || req.installer_url.is_some() {
        let preview_generic = GenericLinuxSpec {
            opensecond_version: req.opensecond_version.clone(),
            join_primary_code: explicit_code.map(ToOwned::to_owned),
            installer_url: req.installer_url.clone(),
        };
        render_generic_linux_command(&preview_generic)
            .map_err(|err| map_provision_error(&err, &[]))?;
    }
    if want_cloud_init {
        let region = req
            .region
            .as_deref()
            .filter(|v| !v.is_empty())
            .or_else(|| (req.provider == ProvisionProvider::GenericLinux).then_some("generic"))
            .ok_or_else(|| {
                ProvisioningError::BadRequest(
                    "region is required for cloud-init rendering".to_owned(),
                )
            })?;
        let size = req
            .size
            .as_deref()
            .filter(|v| !v.is_empty())
            .or_else(|| (req.provider == ProvisionProvider::GenericLinux).then_some("generic"))
            .ok_or_else(|| {
                ProvisioningError::BadRequest(
                    "size is required for cloud-init rendering".to_owned(),
                )
            })?;
        let hostname = req.hostname.as_deref().ok_or_else(|| {
            ProvisioningError::BadRequest(
                "hostname is required for cloud-init rendering".to_owned(),
            )
        })?;
        let preview_spec = ProvisionSpec {
            provider: to_core_provider(req.provider),
            region: region.to_owned(),
            size: size.to_owned(),
            hostname: hostname.to_owned(),
            ssh_public_keys: req.ssh_public_keys.clone(),
            join_primary_code: explicit_code.map(ToOwned::to_owned),
            enable_encrypted_data_volume: req.enable_encrypted_data_volume,
            enable_backups: req.enable_backups,
            opensecond_version: req.opensecond_version.clone(),
        };
        preview_spec
            .validate()
            .map_err(|err| ProvisioningError::BadRequest(err.to_string()))?;
    }
    Ok(())
}

fn build_render_spec(
    req: &mut RenderProvisionRequest,
    join_primary_code: Option<String>,
) -> Result<ProvisionSpec, ProvisioningError> {
    let region = req
        .region
        .clone()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "generic".to_owned());
    let size = req
        .size
        .clone()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "generic".to_owned());
    let hostname = req.hostname.take().ok_or_else(|| {
        ProvisioningError::BadRequest("hostname is required for cloud-init rendering".to_owned())
    })?;
    Ok(ProvisionSpec {
        provider: to_core_provider(req.provider),
        region,
        size,
        hostname,
        ssh_public_keys: std::mem::take(&mut req.ssh_public_keys),
        join_primary_code,
        enable_encrypted_data_volume: req.enable_encrypted_data_volume,
        enable_backups: req.enable_backups,
        opensecond_version: req.opensecond_version.take(),
    })
}

fn build_run_spec(
    req: &CreateProvisionRunRequest,
    ssh_public_keys: Vec<String>,
    join_primary_code: Option<String>,
) -> ProvisionSpec {
    ProvisionSpec {
        provider: to_core_provider(req.provider),
        region: req.region.clone(),
        size: req.size.clone(),
        hostname: req.hostname.clone(),
        ssh_public_keys,
        join_primary_code,
        enable_encrypted_data_volume: req.enable_encrypted_data_volume,
        enable_backups: req.enable_backups,
        opensecond_version: req.opensecond_version.clone(),
    }
}

fn initial_run_snapshot(
    run_id: &str,
    provider: ProvisionProvider,
    spec: &ProvisionSpec,
    join_primary: bool,
    auto_delete_on_failure: bool,
    now_str: &str,
    join_transfer: Option<MintedJoinTransfer>,
) -> ProvisionRunSnapshot {
    ProvisionRunSnapshot {
        id: run_id.to_owned(),
        spec: ProvisionSpecSummary {
            provider,
            region: spec.region.clone(),
            size: spec.size.clone(),
            hostname: spec.hostname.clone(),
            ssh_key_count: spec.ssh_public_keys.len(),
            join_primary,
            enable_encrypted_data_volume: spec.enable_encrypted_data_volume,
            enable_backups: spec.enable_backups,
            opensecond_version: spec.opensecond_version.clone(),
            auto_delete_on_failure,
        },
        stage: ProvisionStage::Validating,
        server_id: None,
        ipv4: None,
        destroyed: false,
        started_at: now_str.to_owned(),
        updated_at: now_str.to_owned(),
        finished_at: None,
        destroyed_at: None,
        error: None,
        rollback: None,
        join_transfer,
        events: Vec::new(),
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}
