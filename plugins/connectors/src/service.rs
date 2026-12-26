//! Core stateful `JisrService` coordinating `PluginStoreHandle`, `JisrSqliteStore`, `opensecond-connector-github`,
//! `opensecond-connector-runtime`, `EnvOrMemorySecretStore`, `KernelEventPublisher`, and lifecycle hooks.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use opensecond_connector_core::{
    ConnectionHealth, ConnectionMeta, HealthStatus, PushHint, ScopeId, StateStore as _, TenantKey,
    Timestamp,
};
use opensecond_connector_github::{
    DEFAULT_TOKEN_SECRET_KEY, DEFAULT_WEBHOOK_SECRET_KEY, GITHUB_SOURCE, GitHubConnector,
    GitHubConnectorConfig, GitHubCursor, GitHubTargetConfig, RepoRef, WebhookError, WebhookHeaders,
    WebhookIngestError, WebhookIngestResult, github_manifest, ingest_webhook, verify_signature_256,
};
use opensecond_connector_runtime::{
    ConnectionBinding, ConnectorRuntime, RuntimeConfig, SyncOutcome,
};
use opensecond_core::work_item::canonicalize_github_repo;
use opensecond_plugin_sdk::{
    ContextFrame, KernelEventPublisher, PluginContext, PluginError, PluginHealth, PrBindingLookup,
    TurnContextInput, WorkEvidenceSink,
};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use url::{Host, Url};

use crate::JISR_PLUGIN_ID;
use crate::bridge::{JisrTelemetryCounters, KernelJisrClock, OpenSecondBridgeSink, signal_to_view};
use crate::dto::{
    ConnectorConnection, JisrCapabilitiesView, JisrConfigUpdateRequest, JisrConfigView,
    JisrConnectionHealthView, JisrConnectionSyncResult, JisrConnectionView,
    JisrConnectorManifestView, JisrConnectorSummaryView, JisrConnectorsResponse,
    JisrCursorSummaryView, JisrDeleteConnectionResponse, JisrEventsQuery, JisrEventsResponse,
    JisrHealthBand, JisrSignalEventView, JisrStatusResponse, JisrStorageMode, JisrSyncOutcomeKind,
    JisrSyncRequest, JisrSyncResponse, JisrUpsertConnectionRequest, JisrWebhookResponse,
    JisrWebhookStatus,
};
use crate::secrets::{EnvOrMemorySecretStore, is_valid_env_var_name};
use crate::sqlite_store::JisrSqliteStore;
use crate::store::{JisrPluginStore, StoredConnectionRecord, default_config};
use crate::work_evidence::{
    process_verified_webhook, reconcile_bound_pr, reconcile_connection_prs,
    repo_allowed_for_connection,
};

const DEFAULT_API_BASE_URL: &str = "https://api.github.com";
const DEFAULT_PER_PAGE: u8 = 50;
const MIN_CONTEXT_BUDGET: u32 = 24;
const CONTEXT_EVENT_LIMIT: usize = 3;
const HINT_CHANNEL_CAPACITY: usize = 64;

/// Structured domain/infrastructure error mapped cleanly to HTTP status codes or MCP errors.
#[derive(Debug, thiserror::Error)]
pub(crate) enum JisrOpError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Unauthorized(String),
    #[error("{0}")]
    ServiceUnavailable(String),
    #[error(transparent)]
    Internal(#[from] PluginError),
}

#[derive(Clone)]
struct ActiveRuntime {
    sqlite: Arc<JisrSqliteStore>,
    sink: Arc<OpenSecondBridgeSink>,
    storage_mode: JisrStorageMode,
}

impl std::fmt::Debug for ActiveRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveRuntime")
            .field("storage_mode", &self.storage_mode)
            .finish_non_exhaustive()
    }
}

struct PollerHandle {
    shutdown: watch::Sender<bool>,
    hints_tx: mpsc::Sender<PushHint>,
    task: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for PollerHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PollerHandle").finish_non_exhaustive()
    }
}

struct JisrServiceInner {
    ctx: OnceLock<PluginContext>,
    store: OnceLock<JisrPluginStore>,
    publisher: OnceLock<KernelEventPublisher>,
    work_evidence: OnceLock<Arc<dyn WorkEvidenceSink>>,
    clock: RwLock<Option<KernelJisrClock>>,
    config: RwLock<JisrConfigView>,
    connections: RwLock<BTreeMap<String, StoredConnectionRecord>>,
    active: RwLock<Option<ActiveRuntime>>,
    secrets: Arc<EnvOrMemorySecretStore>,
    counters: Arc<JisrTelemetryCounters>,
    poller: Mutex<Option<PollerHandle>>,
}

impl std::fmt::Debug for JisrServiceInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JisrServiceInner")
            .field(
                "initialized",
                &self.active.read().is_ok_and(|g| g.is_some()),
            )
            .finish_non_exhaustive()
    }
}

/// Shared, cheaply cloneable Jisr connector service used by hooks, MCP tools, and HTTP routes.
#[derive(Clone, Debug)]
pub(crate) struct JisrService {
    inner: Arc<JisrServiceInner>,
}

impl Default for JisrService {
    fn default() -> Self {
        Self::new()
    }
}

impl JisrService {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(JisrServiceInner {
                ctx: OnceLock::new(),
                store: OnceLock::new(),
                publisher: OnceLock::new(),
                work_evidence: OnceLock::new(),
                clock: RwLock::new(None),
                config: RwLock::new(default_config()),
                connections: RwLock::new(BTreeMap::new()),
                active: RwLock::new(None),
                secrets: Arc::new(EnvOrMemorySecretStore::new()),
                counters: Arc::new(JisrTelemetryCounters::default()),
                poller: Mutex::new(None),
            }),
        }
    }

    /// Binds an ephemeral secret value in memory (zero `unsafe`, never persisted to SQLite).
    pub(crate) fn set_runtime_secret(
        &self,
        connection_id: &str,
        key: &str,
        value: impl Into<String>,
    ) {
        let tenant = TenantKey::owner(connection_id);
        self.inner.secrets.set_memory_secret(&tenant, key, value);
    }

    /// Clears a previously set ephemeral in-memory secret override.
    pub(crate) fn clear_runtime_secret(&self, connection_id: &str, key: &str) {
        let tenant = TenantKey::owner(connection_id);
        self.inner.secrets.clear_memory_secret(&tenant, key);
    }

    pub(crate) async fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        #[expect(
            deprecated,
            reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
        )]
        drop(rustls::crypto::ring::default_provider().install_default());

        let store_handle = ctx.plugin_store()?.clone();
        let plugin_store = JisrPluginStore::new(store_handle);

        drop(self.inner.ctx.set(ctx.clone()));
        drop(self.inner.store.set(plugin_store.clone()));
        if let Ok(publisher) = ctx.event_publisher() {
            drop(self.inner.publisher.set(publisher.clone()));
        }
        if let Ok(sink) = ctx.work_evidence_sink_arc() {
            drop(self.inner.work_evidence.set(sink));
        }

        let clock = KernelJisrClock::new(ctx.clock_arc());
        *self
            .inner
            .clock
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(clock);

        let config = plugin_store.load_config().await?;
        let records = plugin_store.list_connections().await?;

        self.open_sqlite_runtime(config.sqlite_path.as_deref())
            .await?;

        {
            let mut cfg_guard = self
                .inner
                .config
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *cfg_guard = config.clone();
        }

        {
            let mut conns_guard = self
                .inner
                .connections
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            conns_guard.clear();
            for record in records {
                self.bind_connection_secrets(&record);
                conns_guard.insert(record.connection_id.clone(), record);
            }
        }

        self.reconcile_poller().await;
        Ok(())
    }

    pub(crate) async fn shutdown(&self) -> Result<(), PluginError> {
        self.stop_poller().await;
        Ok(())
    }

    pub(crate) async fn health(&self) -> PluginHealth {
        let Some(runtime) = self.current_runtime() else {
            return PluginHealth::degraded("Jisr plugin not initialized");
        };

        let config = self.current_config();
        let records = self.current_connections();
        let total_events = runtime
            .sqlite
            .list_events_in_scope(&ScopeId::owner())
            .await
            .map_or(0, |items| items.len());

        if !config.enabled {
            return PluginHealth {
                status: opensecond_plugin_sdk::PluginHealthStatus::Healthy,
                message: Some(format!(
                    "Jisr ready (disabled, inbound-only, connectors={}, events={total_events})",
                    records.len()
                )),
                ..PluginHealth::healthy()
            };
        }

        let summary = self
            .collect_connector_summary(&runtime.sqlite, &records)
            .await;
        if summary.down_count > 0 {
            return PluginHealth::degraded(format!(
                "Jisr degraded (connectors={}, down={}, warn={}, events={total_events})",
                summary.configured_count, summary.down_count, summary.warn_count
            ));
        }

        PluginHealth {
            status: opensecond_plugin_sdk::PluginHealthStatus::Healthy,
            message: Some(format!(
                "Jisr ready (enabled, inbound-only, connectors={}, healthy={}, events={total_events})",
                summary.configured_count, summary.healthy_count
            )),
            ..PluginHealth::healthy()
        }
    }

    pub(crate) async fn status(&self) -> Result<JisrStatusResponse, JisrOpError> {
        let runtime = self.require_runtime()?;
        let config = self.current_config();
        let records = self.current_connections();
        let connectors = self
            .collect_connector_summary(&runtime.sqlite, &records)
            .await;
        let stored_events_count = runtime
            .sqlite
            .list_events_in_scope(&ScopeId::owner())
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?
            .len();
        let poller_active = self
            .inner
            .poller
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();

        Ok(JisrStatusResponse {
            plugin_id: JISR_PLUGIN_ID.to_owned(),
            inbound_only: true,
            available_connectors: vec![GITHUB_SOURCE.to_owned()],
            storage_mode: runtime.storage_mode,
            poller_active,
            config,
            connectors,
            telemetry: self.telemetry_snapshot(),
            stored_events_count,
        })
    }

    pub(crate) async fn update_config(
        &self,
        req: JisrConfigUpdateRequest,
    ) -> Result<JisrConfigView, JisrOpError> {
        let store = self.require_store()?;
        let mut next = self.current_config();
        let prev_path = next.sqlite_path.clone();

        if let Some(enabled) = req.enabled {
            next.enabled = enabled;
        }
        if let Some(background) = req.background_polling {
            next.background_polling = background;
        }
        if let Some(inject) = req.inject_turn_context {
            next.inject_turn_context = inject;
        }
        if let Some(interval) = req.poll_interval_secs {
            next.poll_interval_secs = interval;
        }
        if let Some(idle) = req.idle_poll_interval_secs {
            next.idle_poll_interval_secs = idle;
        }
        if next.idle_poll_interval_secs < next.poll_interval_secs {
            next.idle_poll_interval_secs = next.poll_interval_secs;
        }
        if let Some(tokens) = req.max_context_tokens {
            next.max_context_tokens = tokens;
        }
        if let Some(path) = req.sqlite_path {
            let trimmed = path.trim().to_owned();
            if trimmed.is_empty() {
                next.sqlite_path = None;
            } else {
                validate_sqlite_path(&trimmed)?;
                next.sqlite_path = Some(trimmed);
            }
        }

        if next.sqlite_path != prev_path {
            self.stop_poller().await;
            self.open_sqlite_runtime(next.sqlite_path.as_deref())
                .await?;
        }

        store.save_config(&next).await?;
        {
            let mut guard = self
                .inner
                .config
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = next.clone();
        }
        self.reconcile_poller().await;
        Ok(next)
    }

    pub(crate) async fn list_connectors(&self) -> Result<JisrConnectorsResponse, JisrOpError> {
        let runtime = self.require_runtime()?;
        let config = self.current_config();
        let records = self.current_connections();

        let gh = github_manifest();
        let manifests = vec![JisrConnectorManifestView {
            id: gh.id,
            display_name: gh.display_name,
            description: gh.description,
            capabilities: JisrCapabilitiesView {
                read: gh.capabilities.read,
                watch: gh.capabilities.watch,
                act: gh.capabilities.act,
            },
        }];

        let mut connections = Vec::with_capacity(records.len());
        for record in &records {
            connections.push(
                self.build_connection_view(&runtime.sqlite, config.enabled, record)
                    .await?,
            );
        }

        Ok(JisrConnectorsResponse {
            manifests,
            connections,
        })
    }

    pub(crate) async fn upsert_connection(
        &self,
        req: JisrUpsertConnectionRequest,
    ) -> Result<JisrConnectionView, JisrOpError> {
        let runtime = self.require_runtime()?;
        let store = self.require_store()?;

        let connection_id = req.connection_id.trim().to_owned();
        validate_connection_id(&connection_id)?;

        let connector_id = req
            .connector_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(GITHUB_SOURCE)
            .to_owned();
        if connector_id != GITHUB_SOURCE {
            return Err(JisrOpError::BadRequest(format!(
                "unsupported connector_id '{connector_id}'; supported: '{GITHUB_SOURCE}'"
            )));
        }

        let api_base_url = req
            .api_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_API_BASE_URL)
            .to_owned();
        validate_api_base_url(&api_base_url)?;

        let token_env = req
            .token_env
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_TOKEN_SECRET_KEY)
            .to_owned();
        if !is_valid_env_var_name(&token_env) {
            return Err(JisrOpError::BadRequest(format!(
                "tokenEnv must be a valid environment variable name ([A-Za-z_][A-Za-z0-9_]*), got '{token_env}'"
            )));
        }

        let webhook_secret_env = req
            .webhook_secret_env
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_WEBHOOK_SECRET_KEY)
            .to_owned();
        if !is_valid_env_var_name(&webhook_secret_env) {
            return Err(JisrOpError::BadRequest(format!(
                "webhookSecretEnv must be a valid environment variable name ([A-Za-z_][A-Za-z0-9_]*), got '{webhook_secret_env}'"
            )));
        }

        let repos = req
            .repos
            .iter()
            .map(|r| r.trim().to_owned())
            .filter(|r| !r.is_empty())
            .collect::<Vec<_>>();
        for slug in &repos {
            RepoRef::parse(slug).map_err(|err| JisrOpError::BadRequest(err.to_string()))?;
        }

        let record = StoredConnectionRecord {
            connection_id: connection_id.clone(),
            connector_id,
            enabled: req.enabled.unwrap_or(true),
            api_base_url,
            repos,
            poll_issues: req.poll_issues.unwrap_or(true),
            poll_pulls: req.poll_pulls.unwrap_or(true),
            poll_issue_comments: req.poll_issue_comments.unwrap_or(true),
            poll_notifications: req.poll_notifications.unwrap_or(false),
            notifications_include_read: req.notifications_include_read.unwrap_or(false),
            per_page: req.per_page.unwrap_or(DEFAULT_PER_PAGE),
            token_env,
            webhook_secret_env,
            allow_unauthenticated: req.allow_unauthenticated.unwrap_or(false),
            rate_limit_floor: req.rate_limit_floor.unwrap_or(0),
            updated_at_secs: self.now_secs(),
            // Signing in again (or changing the settings) keeps the owner's pause, label,
            // snooze and scope.
            lifecycle: self
                .find_connection(&connection_id)
                .map_or_else(Default::default, |existing| existing.lifecycle),
        };

        // Validate full connector + target construction before persisting.
        drop(self.build_github_connector(&record)?);

        store.upsert_connection(&record).await?;
        self.bind_connection_secrets(&record);
        {
            let mut guard = self
                .inner
                .connections
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(connection_id, record.clone());
        }
        self.reconcile_poller().await;

        let config = self.current_config();
        self.build_connection_view(&runtime.sqlite, config.enabled, &record)
            .await
            .map_err(JisrOpError::from)
    }

    pub(crate) async fn delete_connection(
        &self,
        connection_id: &str,
    ) -> Result<JisrDeleteConnectionResponse, JisrOpError> {
        let store = self.require_store()?;
        let trimmed = connection_id.trim();
        let existed = {
            let mut guard = self
                .inner
                .connections
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.remove(trimmed).is_some()
        };
        if !existed {
            return Err(JisrOpError::NotFound(format!(
                "unknown jisr connection '{trimmed}'"
            )));
        }
        self.inner.secrets.unbind_tenant(&TenantKey::owner(trimmed));
        let _ = store.delete_connection(trimmed).await?;
        self.reconcile_poller().await;
        Ok(JisrDeleteConnectionResponse {
            connection_id: trimmed.to_owned(),
            deleted: true,
        })
    }

    /// Every configured connection, with its lifecycle and last health (ADR 0046).
    pub(crate) async fn connector_connections(&self) -> Vec<ConnectorConnection> {
        let runtime = self.current_runtime();
        let mut out = Vec::new();
        let mut records = self.current_connections();
        records.sort_by(|a, b| a.connection_id.cmp(&b.connection_id));
        for record in records {
            let tenant = record.tenant();
            let health = match &runtime {
                Some(active) => active.sqlite.get_health(&tenant).await.ok().flatten(),
                None => None,
            };
            out.push(ConnectorConnection {
                meta: record.meta(),
                health,
                token_configured: self
                    .inner
                    .secrets
                    .is_configured(&tenant, DEFAULT_TOKEN_SECRET_KEY),
            });
        }
        out
    }

    /// Changes the lifecycle of `connection_id` with the library's own [`ConnectionMeta`]
    /// operations (pause, resume, snooze, scope, label) and keeps it; the connection after.
    pub(crate) async fn update_connector_connection(
        &self,
        connection_id: &str,
        update: &(dyn Fn(&mut ConnectionMeta) + Send + Sync),
    ) -> Result<ConnectorConnection, JisrOpError> {
        let store = self.require_store()?;
        let Some(mut record) = self.find_connection(connection_id) else {
            return Err(JisrOpError::NotFound(format!(
                "unknown connection '{connection_id}'"
            )));
        };
        let mut meta = record.meta();
        update(&mut meta);
        meta.validate()
            .map_err(|err| JisrOpError::BadRequest(err.to_string()))?;
        record.set_meta(&meta);
        store.upsert_connection(&record).await?;
        {
            let mut guard = self
                .inner
                .connections
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(record.connection_id.clone(), record.clone());
        }
        self.connector_connections()
            .await
            .into_iter()
            .find(|c| c.meta.tenant.connection_id == record.connection_id)
            .ok_or_else(|| JisrOpError::NotFound(format!("unknown connection '{connection_id}'")))
    }

    pub(crate) async fn list_events(
        &self,
        query: &JisrEventsQuery,
    ) -> Result<JisrEventsResponse, JisrOpError> {
        let runtime = self.require_runtime()?;
        let limit = query.limit.unwrap_or(25).clamp(1, 100);

        let mut events = if let Some(ref conn_id) = query.connection_id {
            let trimmed = conn_id.trim();
            validate_connection_id(trimmed)?;
            runtime
                .sqlite
                .list_events(&TenantKey::owner(trimmed))
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?
        } else {
            runtime
                .sqlite
                .list_events_in_scope(&ScopeId::owner())
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?
        };

        if let Some(ref source) = query.source {
            let filter = source.trim();
            if !filter.is_empty() {
                events.retain(|ev| ev.source == filter);
            }
        }

        let total = events.len();
        let views = events
            .iter()
            .rev()
            .take(limit)
            .map(signal_to_view)
            .collect();

        Ok(JisrEventsResponse {
            events: views,
            total,
        })
    }

    pub(crate) async fn sync(&self, req: JisrSyncRequest) -> Result<JisrSyncResponse, JisrOpError> {
        let runtime = self.require_runtime()?;
        let config = self.current_config();
        if !config.enabled {
            return Err(JisrOpError::ServiceUnavailable(
                "Jisr plugin is disabled; enable via POST /api/plugins/jisr/config".to_owned(),
            ));
        }

        let targets = if let Some(ref id) = req.connection_id {
            let trimmed = id.trim();
            validate_connection_id(trimmed)?;
            let record = self.find_connection(trimmed).ok_or_else(|| {
                JisrOpError::NotFound(format!("unknown jisr connection '{trimmed}'"))
            })?;
            vec![record]
        } else {
            self.current_connections()
        };

        let mut results = Vec::with_capacity(targets.len());
        let mut total_emitted = 0_usize;
        let mut total_deduped = 0_usize;

        for record in targets {
            let outcome = self
                .sync_single_connection(&runtime, &config, &record)
                .await?;
            total_emitted += outcome.emitted;
            total_deduped += outcome.deduped;
            results.push(outcome);
        }

        self.publish_plugin_event(
            "sync_completed",
            json!({
                "totalEmitted": total_emitted,
                "totalDeduped": total_deduped,
                "connections": results.len(),
            }),
        );

        Ok(JisrSyncResponse {
            total_emitted,
            total_deduped,
            results,
        })
    }

    pub(crate) async fn ingest_github_webhook(
        &self,
        connection_id: &str,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> Result<JisrWebhookResponse, JisrOpError> {
        let runtime = self.require_runtime()?;
        let trimmed = connection_id.trim();

        // Constant-time authentication runs BEFORE revealing whether a connection exists or is
        // enabled, and BEFORE parsing JSON payloads.
        let Some(record) = self.find_connection(trimmed) else {
            self.inner
                .counters
                .webhooks_rejected
                .fetch_add(1, Ordering::Relaxed);
            return Err(JisrOpError::Unauthorized(
                "invalid or missing webhook signature".to_owned(),
            ));
        };

        let tenant = record.tenant();
        let Ok(secret) = self
            .inner
            .secrets
            .resolve_sync(&tenant, DEFAULT_WEBHOOK_SECRET_KEY)
        else {
            self.inner
                .counters
                .webhooks_rejected
                .fetch_add(1, Ordering::Relaxed);
            return Err(JisrOpError::Unauthorized(
                "invalid or missing webhook signature".to_owned(),
            ));
        };

        if verify_signature_256(secret.as_bytes(), body, headers.signature_256).is_err() {
            self.inner
                .counters
                .webhooks_rejected
                .fetch_add(1, Ordering::Relaxed);
            return Err(JisrOpError::Unauthorized(
                "invalid or missing webhook signature".to_owned(),
            ));
        }

        let config = self.current_config();
        if !config.enabled || !record.enabled {
            return Err(JisrOpError::ServiceUnavailable(
                "Jisr plugin or target connection is disabled".to_owned(),
            ));
        }

        let now = self.now_jisr();
        if record.meta().is_paused() {
            // A paused connection takes nothing in: the delivery is verified, then ignored.
            return Ok(JisrWebhookResponse {
                connection_id: record.connection_id,
                status: JisrWebhookStatus::Ignored,
                external_id: None,
                detail: Some("the connection is paused".to_owned()),
            });
        }
        let result = ingest_webhook(
            secret.as_bytes(),
            &tenant,
            headers,
            body,
            runtime.sqlite.as_ref(),
            runtime.sink.as_ref(),
            now,
        )
        .await
        .map_err(|err| self.map_webhook_ingest_error(err))?;

        let mut response =
            self.record_webhook_result(record.connection_id.clone(), headers.event, result);
        self.apply_webhook_work_evidence(&record, &tenant, headers.event, body, now, &mut response)
            .await;

        Ok(response)
    }

    async fn apply_webhook_work_evidence(
        &self,
        record: &StoredConnectionRecord,
        tenant: &TenantKey,
        event_name: Option<&str>,
        body: &[u8],
        now: Timestamp,
        response: &mut JisrWebhookResponse,
    ) {
        if response.status != JisrWebhookStatus::Duplicate
            && let Some(sink) = self.inner.work_evidence.get()
            && let Some(event_name) = event_name
        {
            let token = self
                .inner
                .secrets
                .resolve_sync(tenant, DEFAULT_TOKEN_SECRET_KEY)
                .ok();
            let now_ms = now.unix_secs().saturating_mul(1_000);
            let outcome =
                process_verified_webhook(sink, record, token.as_deref(), event_name, body, now_ms)
                    .await;
            if response.status == JisrWebhookStatus::Ignored && outcome.handled {
                response.status = JisrWebhookStatus::Emitted;
                response.external_id = outcome.external_id;
                response.detail = Some(event_name.to_owned());
            }
        }
        if response.status == JisrWebhookStatus::Ignored {
            self.inner
                .counters
                .webhooks_ignored
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) async fn reconcile_pr_for_thread(
        &self,
        repo: &str,
        pr_number: u64,
        thread_id: opensecond_core::RoomId,
    ) -> Result<bool, PluginError> {
        let Some(sink) = self.inner.work_evidence.get() else {
            return Ok(false);
        };
        if !self.current_config().enabled {
            return Ok(false);
        }
        let Some(canonical_repo) = canonicalize_github_repo(repo) else {
            return Ok(false);
        };
        let now_ms = self.now_jisr().unix_secs().saturating_mul(1_000);
        for record in self.current_connections() {
            if !record.enabled || record.meta().is_sync_suspended_at(self.now_jisr()) {
                continue;
            }
            if !repo_allowed_for_connection(&record, &canonical_repo) {
                continue;
            }
            let lookup = PrBindingLookup {
                connection_id: record.connection_id.clone(),
                repo: canonical_repo.clone(),
                pr_number,
                head_ref: None,
                body: None,
            };
            let allowed = sink.resolve_pr_bindings(&lookup).await?;
            if !allowed.contains(&thread_id) {
                continue;
            }
            let token = self
                .inner
                .secrets
                .resolve_sync(&record.tenant(), DEFAULT_TOKEN_SECRET_KEY)
                .ok();
            return Ok(reconcile_bound_pr(
                sink,
                &record,
                token.as_deref(),
                thread_id,
                &canonical_repo,
                pr_number,
                None,
                now_ms,
            )
            .await);
        }
        Ok(false)
    }

    fn map_webhook_ingest_error(&self, err: WebhookIngestError) -> JisrOpError {
        match err {
            WebhookIngestError::Webhook(
                WebhookError::MissingSignature
                | WebhookError::MalformedSignature
                | WebhookError::SignatureMismatch
                | WebhookError::EmptySecret,
            )
            | WebhookIngestError::Secret(_) => {
                self.inner
                    .counters
                    .webhooks_rejected
                    .fetch_add(1, Ordering::Relaxed);
                JisrOpError::Unauthorized("invalid or missing webhook signature".to_owned())
            }
            WebhookIngestError::Webhook(
                WebhookError::MissingEventHeader
                | WebhookError::InvalidPayload(_)
                | WebhookError::Validation(_),
            ) => JisrOpError::BadRequest(err.to_string()),
            WebhookIngestError::Store(e) => {
                JisrOpError::Internal(PluginError::Storage(e.to_string()))
            }
            WebhookIngestError::Sink(e) => {
                JisrOpError::Internal(PluginError::Internal(e.to_string()))
            }
        }
    }

    fn record_webhook_result(
        &self,
        connection_id: String,
        event_header: Option<&str>,
        result: WebhookIngestResult,
    ) -> JisrWebhookResponse {
        self.inner
            .counters
            .webhooks_received
            .fetch_add(1, Ordering::Relaxed);

        match result {
            WebhookIngestResult::Emitted { event, hint } => {
                self.try_send_hint(hint);
                JisrWebhookResponse {
                    connection_id,
                    status: JisrWebhookStatus::Emitted,
                    external_id: Some(event.external_id),
                    detail: event_header.map(str::to_owned),
                }
            }
            WebhookIngestResult::Duplicate { identity, .. } => {
                self.inner
                    .counters
                    .events_deduped
                    .fetch_add(1, Ordering::Relaxed);
                JisrWebhookResponse {
                    connection_id,
                    status: JisrWebhookStatus::Duplicate,
                    external_id: Some(identity.external_id),
                    detail: event_header.map(str::to_owned),
                }
            }
            WebhookIngestResult::Ignored { event, reason } => JisrWebhookResponse {
                connection_id,
                status: JisrWebhookStatus::Ignored,
                external_id: None,
                detail: Some(format!("{event}: {reason}")),
            },
        }
    }

    pub(crate) fn before_turn_context(&self, input: &TurnContextInput) -> Vec<ContextFrame> {
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
        {
            return Vec::new();
        }
        let config = self.current_config();
        if !config.enabled || !config.inject_turn_context {
            return Vec::new();
        }
        let Some(runtime) = self.current_runtime() else {
            return Vec::new();
        };

        let cap = u32::try_from(config.max_context_tokens).unwrap_or(u32::MAX);
        let budget = input.remaining_token_budget.min(cap);
        if budget < MIN_CONTEXT_BUDGET {
            return Vec::new();
        }

        let recent = runtime.sink.recent_snapshot(CONTEXT_EVENT_LIMIT);
        if recent.is_empty() {
            return Vec::new();
        }

        let max_chars = usize::try_from(budget).unwrap_or(0).saturating_mul(4);
        let mut lines = Vec::with_capacity(recent.len() + 1);
        lines.push("Recent inbound Jisr signals:".to_owned());
        for ev in &recent {
            let thread = ev.thread_key.as_deref().unwrap_or(&ev.account);
            let title = ev
                .headers
                .get("title")
                .map_or_else(|| ev.body.lines().next().unwrap_or(""), String::as_str);
            lines.push(format!(
                "- [{}] {} ({}): {}",
                ev.source, thread, ev.kind, title
            ));
        }
        let mut content = lines.join("\n");
        if content.len() > max_chars {
            truncate_utf8_at(&mut content, max_chars.saturating_sub(3));
            content.push_str("...");
        }
        let est = u32::try_from(content.len().div_ceil(4))
            .unwrap_or(u32::MAX)
            .max(1);
        if est > budget {
            return Vec::new();
        }

        vec![ContextFrame {
            id: "jisr:recent_signals".to_owned(),
            source_plugin: Cow::Borrowed(JISR_PLUGIN_ID),
            priority: 45,
            estimated_tokens: est,
            content,
            ttl_turns: 2,
        }]
    }

    async fn sync_single_connection(
        &self,
        runtime_state: &ActiveRuntime,
        config: &JisrConfigView,
        record: &StoredConnectionRecord,
    ) -> Result<JisrConnectionSyncResult, JisrOpError> {
        if record.meta().is_sync_suspended_at(self.now_jisr()) {
            return Ok(paused_result(record));
        }
        let runtime = self.build_jisr_runtime(runtime_state, config, record)?;
        let tenant = record.tenant();
        let outcome = runtime
            .sync_once(&tenant)
            .await
            .map_err(|err| PluginError::Internal(format!("jisr sync failed: {err}")))?;

        self.inner
            .counters
            .sync_runs
            .fetch_add(1, Ordering::Relaxed);

        let result = match outcome {
            SyncOutcome::Synced {
                emitted,
                deduped,
                pages,
                cursor,
            } => {
                if deduped > 0 {
                    let count = u64::try_from(deduped).unwrap_or(u64::MAX);
                    self.inner
                        .counters
                        .events_deduped
                        .fetch_add(count, Ordering::Relaxed);
                }
                if let Some(sink) = self.inner.work_evidence.get() {
                    let token = self
                        .inner
                        .secrets
                        .resolve_sync(&tenant, DEFAULT_TOKEN_SECRET_KEY)
                        .ok();
                    let recent = runtime_state.sink.recent_snapshot(100);
                    let now_ms = self.now_jisr().unix_secs().saturating_mul(1_000);
                    reconcile_connection_prs(sink, record, token.as_deref(), &recent, now_ms).await;
                }
                JisrConnectionSyncResult {
                    connection_id: record.connection_id.clone(),
                    outcome: JisrSyncOutcomeKind::Synced,
                    emitted,
                    deduped,
                    pages,
                    cursor_updated_at_utc: cursor.map(|c| c.updated_at_utc.to_string()),
                    error: None,
                }
            }
            SyncOutcome::Paused { .. } => paused_result(record),
            SyncOutcome::Disabled => JisrConnectionSyncResult {
                connection_id: record.connection_id.clone(),
                outcome: JisrSyncOutcomeKind::Disabled,
                emitted: 0,
                deduped: 0,
                pages: 0,
                cursor_updated_at_utc: None,
                error: None,
            },
            SyncOutcome::Deferred { health } => {
                self.inner
                    .counters
                    .sync_failures
                    .fetch_add(1, Ordering::Relaxed);
                JisrConnectionSyncResult {
                    connection_id: record.connection_id.clone(),
                    outcome: JisrSyncOutcomeKind::Deferred,
                    emitted: 0,
                    deduped: 0,
                    pages: 0,
                    cursor_updated_at_utc: None,
                    error: health.last_error,
                }
            }
            SyncOutcome::LeaseBusy => JisrConnectionSyncResult {
                connection_id: record.connection_id.clone(),
                outcome: JisrSyncOutcomeKind::LeaseBusy,
                emitted: 0,
                deduped: 0,
                pages: 0,
                cursor_updated_at_utc: None,
                error: None,
            },
            SyncOutcome::Failed { error, health: _ } => {
                self.inner
                    .counters
                    .sync_failures
                    .fetch_add(1, Ordering::Relaxed);
                JisrConnectionSyncResult {
                    connection_id: record.connection_id.clone(),
                    outcome: JisrSyncOutcomeKind::Failed,
                    emitted: 0,
                    deduped: 0,
                    pages: 0,
                    cursor_updated_at_utc: None,
                    error: Some(error.message),
                }
            }
        };

        Ok(result)
    }

    fn build_jisr_runtime(
        &self,
        runtime_state: &ActiveRuntime,
        config: &JisrConfigView,
        record: &StoredConnectionRecord,
    ) -> Result<
        ConnectorRuntime<JisrSqliteStore, EnvOrMemorySecretStore, OpenSecondBridgeSink>,
        JisrOpError,
    > {
        let connector = self.build_github_connector(record)?;
        let clock = self
            .inner
            .clock
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| PluginError::Internal("jisr clock not initialized".to_owned()))?;

        let runtime_cfg = RuntimeConfig {
            poll_interval_secs: config.poll_interval_secs,
            idle_poll_interval_secs: config.idle_poll_interval_secs,
            ..RuntimeConfig::with_worker_id("opensecond-jisr-worker")
        };

        let mut runtime = ConnectorRuntime::new(
            runtime_cfg,
            Arc::clone(&runtime_state.sqlite),
            Arc::clone(&self.inner.secrets),
            Arc::clone(&runtime_state.sink),
        )
        .with_clock(Arc::new(clock));

        runtime
            .register_connector(Arc::new(connector))
            .map_err(|err| JisrOpError::BadRequest(err.to_string()))?;
        runtime
            .bind_connection(
                ConnectionBinding::new(record.tenant(), GITHUB_SOURCE).with_enabled(record.enabled),
            )
            .map_err(|err| JisrOpError::BadRequest(err.to_string()))?;
        Ok(runtime)
    }

    fn build_github_connector(
        &self,
        record: &StoredConnectionRecord,
    ) -> Result<GitHubConnector, JisrOpError> {
        let mut repos = Vec::with_capacity(record.repos.len());
        for slug in &record.repos {
            repos.push(
                RepoRef::parse(slug).map_err(|err| JisrOpError::BadRequest(err.to_string()))?,
            );
        }

        let mut target = if repos.is_empty() && record.poll_notifications {
            GitHubTargetConfig::notifications_only()
        } else {
            GitHubTargetConfig::for_repos(repos)
        };
        target = target
            .with_poll_issues(record.poll_issues)
            .with_poll_pulls(record.poll_pulls)
            .with_poll_issue_comments(record.poll_issue_comments)
            .with_poll_notifications(record.poll_notifications)
            .with_notifications_include_read(record.notifications_include_read)
            .with_per_page(record.per_page)
            .with_allow_unauthenticated(record.allow_unauthenticated)
            .with_rate_limit_floor(record.rate_limit_floor);

        target
            .validate()
            .map_err(|err| JisrOpError::BadRequest(err.to_string()))?;

        let connector_cfg = GitHubConnectorConfig::new()
            .with_api_base_url(&record.api_base_url)
            .with_tenant_target(record.tenant(), target);
        connector_cfg
            .validate()
            .map_err(|err| JisrOpError::BadRequest(err.to_string()))?;

        let mut connector = GitHubConnector::new(connector_cfg)
            .map_err(|err| JisrOpError::BadRequest(err.to_string()))?;
        if let Some(clock) = self
            .inner
            .clock
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
        {
            connector = connector.with_clock(Arc::new(clock));
        }
        Ok(connector)
    }

    async fn build_connection_view(
        &self,
        sqlite: &JisrSqliteStore,
        plugin_enabled: bool,
        record: &StoredConnectionRecord,
    ) -> Result<JisrConnectionView, PluginError> {
        let tenant = record.tenant();
        let raw_health = sqlite
            .get_health(&tenant)
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?;

        let health = match raw_health {
            Some(h) => health_to_view(&h),
            None if plugin_enabled && record.enabled => health_to_view(&ConnectionHealth::ok(None)),
            None => health_to_view(&ConnectionHealth::off(None)),
        };

        let raw_cursor = sqlite
            .get_cursor(&tenant)
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        let cursor = match raw_cursor {
            Some(ref c) => {
                let decoded = GitHubCursor::decode(Some(c)).ok();
                JisrCursorSummaryView {
                    has_cursor: true,
                    updated_at_utc: Some(c.updated_at_utc.to_string()),
                    tracked_streams: decoded.as_ref().map_or(0, |d| d.streams.len()),
                    rate_limit_reset_utc: decoded
                        .and_then(|d| d.rate_limit_reset_utc)
                        .map(|ts| ts.to_string()),
                }
            }
            None => JisrCursorSummaryView::default(),
        };

        let stored_events_count = sqlite
            .count_events(&tenant)
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?;

        Ok(JisrConnectionView {
            connection_id: record.connection_id.clone(),
            connector_id: record.connector_id.clone(),
            enabled: record.enabled,
            api_base_url: record.api_base_url.clone(),
            repos: record.repos.clone(),
            poll_issues: record.poll_issues,
            poll_pulls: record.poll_pulls,
            poll_issue_comments: record.poll_issue_comments,
            poll_notifications: record.poll_notifications,
            notifications_include_read: record.notifications_include_read,
            per_page: record.per_page,
            token_env: record.token_env.clone(),
            webhook_secret_env: record.webhook_secret_env.clone(),
            allow_unauthenticated: record.allow_unauthenticated,
            rate_limit_floor: record.rate_limit_floor,
            token_configured: self
                .inner
                .secrets
                .is_configured(&tenant, DEFAULT_TOKEN_SECRET_KEY),
            webhook_secret_configured: self
                .inner
                .secrets
                .is_configured(&tenant, DEFAULT_WEBHOOK_SECRET_KEY),
            webhook_path: format!("/api/plugins/jisr/webhooks/github/{}", record.connection_id),
            health,
            cursor,
            stored_events_count,
        })
    }

    async fn collect_connector_summary(
        &self,
        sqlite: &JisrSqliteStore,
        records: &[StoredConnectionRecord],
    ) -> JisrConnectorSummaryView {
        let mut summary = JisrConnectorSummaryView {
            configured_count: records.len(),
            ..JisrConnectorSummaryView::default()
        };
        for record in records {
            if record.enabled {
                summary.enabled_count += 1;
            }
            let status = sqlite
                .get_health(&record.tenant())
                .await
                .ok()
                .flatten()
                .map_or_else(
                    || {
                        if record.enabled {
                            HealthStatus::Ok
                        } else {
                            HealthStatus::Off
                        }
                    },
                    |h| h.status,
                );
            match status {
                HealthStatus::Ok => summary.healthy_count += 1,
                HealthStatus::Warn => summary.warn_count += 1,
                HealthStatus::Down => summary.down_count += 1,
                HealthStatus::Off => {}
            }
        }
        summary
    }

    async fn open_sqlite_runtime(&self, path: Option<&str>) -> Result<(), PluginError> {
        let (sqlite, storage_mode) = if let Some(p) = path {
            let opened = JisrSqliteStore::open(p).await.map_err(|err| {
                PluginError::Storage(format!("failed opening jisr sqlite: {err}"))
            })?;
            (Arc::new(opened), JisrStorageMode::File)
        } else {
            let opened = JisrSqliteStore::open_in_memory().await.map_err(|err| {
                PluginError::Storage(format!("failed opening in-memory jisr sqlite: {err}"))
            })?;
            (Arc::new(opened), JisrStorageMode::InMemory)
        };

        let existing_events = sqlite
            .list_events_in_scope(&ScopeId::owner())
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        let initial_recent: Vec<JisrSignalEventView> =
            existing_events.iter().rev().map(signal_to_view).collect();

        let publisher = self.inner.publisher.get().cloned();
        let sink = Arc::new(OpenSecondBridgeSink::new(
            Arc::clone(&sqlite),
            publisher,
            Arc::clone(&self.inner.counters),
            initial_recent,
        ));

        let mut active_guard = self
            .inner
            .active
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *active_guard = Some(ActiveRuntime {
            sqlite,
            sink,
            storage_mode,
        });
        Ok(())
    }

    fn bind_connection_secrets(&self, record: &StoredConnectionRecord) {
        let tenant = record.tenant();
        self.inner
            .secrets
            .bind_env_var(&tenant, DEFAULT_TOKEN_SECRET_KEY, &record.token_env);
        self.inner.secrets.bind_env_var(
            &tenant,
            DEFAULT_WEBHOOK_SECRET_KEY,
            &record.webhook_secret_env,
        );
    }

    async fn reconcile_poller(&self) {
        let config = self.current_config();
        let has_enabled_conn = self.current_connections().iter().any(|c| c.enabled);

        if !config.enabled || !config.background_polling || !has_enabled_conn {
            self.stop_poller().await;
            return;
        }

        let already_running = self
            .inner
            .poller
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        if already_running {
            return;
        }

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (hints_tx, mut hints_rx) = mpsc::channel::<PushHint>(HINT_CHANNEL_CAPACITY);
        let service = self.clone();

        let task = tokio::spawn(async move {
            loop {
                let poll_secs = service.current_config().poll_interval_secs.max(5);
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    maybe_hint = hints_rx.recv() => {
                        let Some(hint) = maybe_hint else {
                            break;
                        };
                        if let Err(err) = service.sync(JisrSyncRequest {
                            connection_id: Some(hint.tenant.connection_id),
                        }).await {
                            tracing::debug!(error = %err, "background jisr hint sync skipped");
                        }
                    }
                    () = tokio::time::sleep(Duration::from_secs(poll_secs)) => {
                        if let Err(err) = service.sync(JisrSyncRequest::default()).await {
                            tracing::debug!(error = %err, "background jisr periodic sync skipped");
                        }
                    }
                }
            }
        });

        let mut guard = self
            .inner
            .poller
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(PollerHandle {
            shutdown: shutdown_tx,
            hints_tx,
            task,
        });
    }

    async fn stop_poller(&self) {
        let handle = self
            .inner
            .poller
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(h) = handle {
            if h.shutdown.send(true).is_err() {
                tracing::debug!("jisr poller task already stopped");
            }
            if tokio::time::timeout(Duration::from_millis(500), h.task)
                .await
                .is_err()
            {
                tracing::debug!("timed out waiting for jisr poller task drain");
            }
        }
    }

    fn try_send_hint(&self, hint: PushHint) {
        let guard = self
            .inner
            .poller
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(poller) = guard.as_ref() {
            drop(poller.hints_tx.try_send(hint));
        }
    }

    fn publish_plugin_event(&self, topic: &str, payload: serde_json::Value) {
        if let Some(publisher) = self.inner.publisher.get()
            && let Err(err) = publisher.publish(topic, payload)
        {
            tracing::warn!(topic, error = %err, "failed publishing jisr plugin event");
        }
    }

    fn current_runtime(&self) -> Option<ActiveRuntime> {
        self.inner
            .active
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn require_runtime(&self) -> Result<ActiveRuntime, JisrOpError> {
        self.current_runtime().ok_or_else(|| {
            JisrOpError::Internal(PluginError::Init("jisr not initialized".to_owned()))
        })
    }

    fn require_store(&self) -> Result<&JisrPluginStore, JisrOpError> {
        self.inner.store.get().ok_or_else(|| {
            JisrOpError::Internal(PluginError::Init("jisr store unavailable".to_owned()))
        })
    }

    fn current_config(&self) -> JisrConfigView {
        self.inner
            .config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn current_connections(&self) -> Vec<StoredConnectionRecord> {
        self.inner
            .connections
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    fn find_connection(&self, connection_id: &str) -> Option<StoredConnectionRecord> {
        self.inner
            .connections
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(connection_id)
            .cloned()
    }

    fn now_jisr(&self) -> Timestamp {
        self.inner
            .clock
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map_or_else(Timestamp::now, KernelJisrClock::now_jisr)
    }

    fn now_secs(&self) -> i64 {
        self.inner.ctx.get().map_or_else(
            || self.now_jisr().unix_secs(),
            |ctx| ctx.clock().now().as_second(),
        )
    }

    fn telemetry_snapshot(&self) -> crate::dto::JisrTelemetryView {
        let c = &self.inner.counters;
        crate::dto::JisrTelemetryView {
            events_ingested: c.events_ingested.load(Ordering::Relaxed),
            events_deduped: c.events_deduped.load(Ordering::Relaxed),
            sync_runs: c.sync_runs.load(Ordering::Relaxed),
            sync_failures: c.sync_failures.load(Ordering::Relaxed),
            webhooks_received: c.webhooks_received.load(Ordering::Relaxed),
            webhooks_rejected: c.webhooks_rejected.load(Ordering::Relaxed),
            webhooks_ignored: c.webhooks_ignored.load(Ordering::Relaxed),
        }
    }
}

fn health_to_view(h: &ConnectionHealth) -> JisrConnectionHealthView {
    let status = match h.status {
        HealthStatus::Ok => JisrHealthBand::Ok,
        HealthStatus::Warn => JisrHealthBand::Warn,
        HealthStatus::Down => JisrHealthBand::Down,
        HealthStatus::Off => JisrHealthBand::Off,
    };
    JisrConnectionHealthView {
        status,
        last_error: h.last_error.clone(),
        last_synced_at_utc: h.last_synced_at_utc.map(|ts| ts.to_string()),
        consecutive_failures: h.consecutive_failures,
        next_retry_at_utc: h.next_retry_at_utc.map(|ts| ts.to_string()),
    }
}

fn validate_connection_id(id: &str) -> Result<(), JisrOpError> {
    if id.is_empty() || id.len() > 64 {
        return Err(JisrOpError::BadRequest(
            "connectionId must be 1..=64 characters".to_owned(),
        ));
    }
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return Err(JisrOpError::BadRequest(
            "connectionId must not be empty".to_owned(),
        ));
    };
    let valid = first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !id.contains("..");
    if !valid {
        return Err(JisrOpError::BadRequest(format!(
            "connectionId '{id}' must start with [A-Za-z0-9] and contain only [A-Za-z0-9._-] without '..'"
        )));
    }
    Ok(())
}

fn validate_sqlite_path(path: &str) -> Result<(), JisrOpError> {
    if path.contains('\0') {
        return Err(JisrOpError::BadRequest(
            "sqlitePath must not contain NUL bytes".to_owned(),
        ));
    }
    if path == ":memory:" {
        return Err(JisrOpError::BadRequest(
            "pass empty sqlitePath to select in-memory mode".to_owned(),
        ));
    }
    if Path::new(path)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(JisrOpError::BadRequest(
            "sqlitePath must not contain '..' parent path segments".to_owned(),
        ));
    }
    Ok(())
}

fn validate_api_base_url(raw: &str) -> Result<(), JisrOpError> {
    let parsed = Url::parse(raw)
        .map_err(|err| JisrOpError::BadRequest(format!("invalid apiBaseUrl '{raw}': {err}")))?;
    match parsed.scheme() {
        "https" => Ok(()),
        "http" => {
            let is_loopback = match parsed.host() {
                Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                Some(Host::Ipv4(ip)) => ip.is_loopback(),
                Some(Host::Ipv6(ip)) => ip.is_loopback(),
                None => false,
            };
            if is_loopback {
                Ok(())
            } else {
                Err(JisrOpError::BadRequest(
                    "remote apiBaseUrl must use https:// (plain http:// is allowed only for loopback hosts)"
                        .to_owned(),
                ))
            }
        }
        other => Err(JisrOpError::BadRequest(format!(
            "unsupported apiBaseUrl scheme '{other}'; expected https:// or loopback http://"
        ))),
    }
}

fn truncate_utf8_at(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut boundary = max_bytes;
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text.truncate(boundary);
}

/// A service error as the plugin SDK's.
pub(crate) fn into_plugin_error(error: JisrOpError) -> PluginError {
    match error {
        JisrOpError::NotFound(msg)
        | JisrOpError::BadRequest(msg)
        | JisrOpError::Unauthorized(msg) => PluginError::ToolInvalid(msg),
        JisrOpError::ServiceUnavailable(msg) => PluginError::ToolRefused(msg),
        JisrOpError::Internal(inner) => inner,
    }
}

/// The sync result of a paused or snoozed connection: nothing pulled, health untouched.
fn paused_result(record: &StoredConnectionRecord) -> JisrConnectionSyncResult {
    JisrConnectionSyncResult {
        connection_id: record.connection_id.clone(),
        outcome: JisrSyncOutcomeKind::Paused,
        emitted: 0,
        deduped: 0,
        pages: 0,
        cursor_updated_at_utc: None,
        error: None,
    }
}
