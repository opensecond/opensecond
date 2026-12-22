//! Stateful coordinator for `DarkPlugin` over `PluginStoreHandle` (routing policy revisions
//! only), non-sensitive `DarkStatusReader`, and in-memory atomic reply telemetry.
//!
//! Never reads, logs, stores, or broadcasts off-the-record chat content.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use opensecond_plugin_sdk::{PluginContext, PluginError, PluginHealth};
use serde_json::Value;

use crate::DARK_PLUGIN_ID;
use crate::dto::{
    DarkConfigUpdateRequest, DarkConfigView, DarkIsolationGuaranteesView, DarkPolicyRevisionView,
    DarkRevisionsQuery, DarkRevisionsResponse, DarkRoutingStatusView, DarkSummaryResponse,
    DarkTelemetryView,
};
use crate::orchestration::default_dark_config;
use crate::store::DarkPersistence;

#[derive(Debug)]
pub(crate) enum DarkOpError {
    BadRequest(String),
    Internal(PluginError),
}

impl From<PluginError> for DarkOpError {
    fn from(err: PluginError) -> Self {
        Self::Internal(err)
    }
}

#[derive(Debug, Default)]
struct DarkStats {
    seq: AtomicU64,
    local_replies: AtomicU64,
    cloud_fallbacks: AtomicU64,
    clears: AtomicU64,
    config_updates: AtomicU64,
}

#[derive(Debug)]
struct DarkServiceInner {
    ctx: OnceLock<PluginContext>,
    persistence: OnceLock<DarkPersistence>,
    config_cache: RwLock<DarkConfigView>,
    stats: DarkStats,
}

/// Shared coordinator backing `DarkPlugin` routes and `DarkService` kernel shim.
#[derive(Clone, Debug)]
pub(crate) struct DarkPluginService {
    inner: Arc<DarkServiceInner>,
}

impl Default for DarkPluginService {
    fn default() -> Self {
        Self::new()
    }
}

impl DarkPluginService {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(DarkServiceInner {
                ctx: OnceLock::new(),
                persistence: OnceLock::new(),
                config_cache: RwLock::new(default_dark_config()),
                stats: DarkStats::default(),
            }),
        }
    }

    pub(crate) async fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = ctx.plugin_store()?.clone();
        let _ = ctx.dark_status_reader()?;
        let _ = ctx.event_publisher()?;

        let persistence = DarkPersistence::new(store);
        let config = persistence.load_config().await?;
        let revisions_count = persistence.count_revisions().await?;

        {
            let mut guard = self
                .inner
                .config_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            *guard = config;
        }
        self.inner.stats.config_updates.store(
            u64::try_from(revisions_count).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );

        drop(self.inner.ctx.set(ctx.clone()));
        drop(self.inner.persistence.set(persistence));
        Ok(())
    }

    pub(crate) fn is_initialized(&self) -> bool {
        self.inner.persistence.get().is_some()
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if !self.is_initialized() {
            return PluginHealth::degraded("Dark plugin has not completed initialization");
        }
        let local = self.inner.stats.local_replies.load(Ordering::Relaxed);
        let cloud = self.inner.stats.cloud_fallbacks.load(Ordering::Relaxed);
        let mut health = PluginHealth::healthy();
        health.message = Some(format!(
            "Dark ready (isolated=true, zero_tools=true, local_replies={local}, cloud_fallbacks={cloud})"
        ));
        health
    }

    fn require_ctx(&self) -> Result<&PluginContext, PluginError> {
        self.inner
            .ctx
            .get()
            .ok_or_else(|| PluginError::Internal("dark plugin has not been initialized".to_owned()))
    }

    fn require_persistence(&self) -> Result<&DarkPersistence, PluginError> {
        self.inner.persistence.get().ok_or_else(|| {
            PluginError::Internal("dark persistence has not been initialized".to_owned())
        })
    }

    fn now_secs(&self) -> i64 {
        self.inner.ctx.get().map_or_else(
            || jiff::Timestamp::now().as_second(),
            |c| c.clock().now().as_second(),
        )
    }

    fn next_id(&self) -> String {
        let seq = self.inner.stats.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let now_ms = self
            .inner
            .ctx
            .get()
            .map_or_else(jiff::Timestamp::now, |c| c.clock().now())
            .as_millisecond();
        format!("darkcfg-{now_ms}-{seq}")
    }

    fn emit_config_event(&self, topic: &str, payload: Value) {
        if let Some(ctx) = self.inner.ctx.get()
            && let Ok(publisher) = ctx.event_publisher()
            && let Err(err) = publisher.publish(topic, payload)
        {
            tracing::warn!(%err, topic, "failed publishing dark plugin config event");
        }
    }

    // ---- Kernel shim coordination helpers (in-memory only for chat turns) ----

    pub(crate) fn config_snapshot(&self) -> DarkConfigView {
        self.inner
            .config_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn record_local_reply(&self) {
        self.inner
            .stats
            .local_replies
            .fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_cloud_fallback(&self) {
        self.inner
            .stats
            .cloud_fallbacks
            .fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_clear(&self) {
        self.inner.stats.clears.fetch_add(1, Ordering::Relaxed);
    }

    // ---- API operations (strictly non-sensitive) ----

    pub(crate) async fn summary(&self) -> Result<DarkSummaryResponse, DarkOpError> {
        let ctx = self.require_ctx()?;
        let store = self.require_persistence()?;
        let status = ctx.dark_status_reader()?.status().await?;
        let config = store.load_config().await?;
        {
            let mut guard = self
                .inner
                .config_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            *guard = config.clone();
        }
        let revisions_count = store.count_revisions().await?;

        Ok(DarkSummaryResponse {
            plugin_id: DARK_PLUGIN_ID.to_owned(),
            config,
            isolation: DarkIsolationGuaranteesView {
                isolated_file_name: if status.isolated_file_name.is_empty() {
                    "dark.db".to_owned()
                } else {
                    status.isolated_file_name
                },
                excluded_from_backups: true,
                zero_assistant_tools: true,
                zero_turn_hooks: true,
                store_initialized: status.store_initialized,
            },
            routing: DarkRoutingStatusView {
                cloud_label: status.cloud_label,
                local_label: status.local_label,
                local_configured: status.local_configured,
                busy: status.busy,
            },
            telemetry: DarkTelemetryView {
                local_replies: self.inner.stats.local_replies.load(Ordering::Relaxed),
                cloud_fallbacks: self.inner.stats.cloud_fallbacks.load(Ordering::Relaxed),
                clears: self.inner.stats.clears.load(Ordering::Relaxed),
                config_updates: self.inner.stats.config_updates.load(Ordering::Relaxed),
            },
            revisions_count,
        })
    }

    pub(crate) async fn update_config(
        &self,
        req: DarkConfigUpdateRequest,
    ) -> Result<DarkConfigView, DarkOpError> {
        let store = self.require_persistence()?;
        if let Some(prefer) = req.prefer_local {
            store.set_prefer_local(prefer).await?;
        }
        if let Some(allow) = req.allow_cloud_fallback {
            store.set_allow_cloud_fallback(allow).await?;
        }
        if let Some(temp) = req.local_temperature {
            if !temp.is_finite() {
                return Err(DarkOpError::BadRequest(
                    "localTemperature must be finite".to_owned(),
                ));
            }
            store.set_local_temperature(temp).await?;
        }
        if let Some(top_k) = req.local_top_k {
            store.set_local_top_k(top_k).await?;
        }
        if let Some(penalty) = req.local_repeat_penalty {
            if !penalty.is_finite() {
                return Err(DarkOpError::BadRequest(
                    "localRepeatPenalty must be finite".to_owned(),
                ));
            }
            store.set_local_repeat_penalty(penalty).await?;
        }
        if let Some(max_tokens) = req.local_max_tokens {
            store.set_local_max_tokens(max_tokens).await?;
        }

        let updated = store.load_config().await?;
        {
            let mut guard = self
                .inner
                .config_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            *guard = updated.clone();
        }
        let rev = DarkPolicyRevisionView {
            revision_id: self.next_id(),
            prefer_local: updated.prefer_local,
            allow_cloud_fallback: updated.allow_cloud_fallback,
            local_temperature: updated.local_temperature,
            local_top_k: updated.local_top_k,
            local_repeat_penalty: updated.local_repeat_penalty,
            local_max_tokens: updated.local_max_tokens,
            updated_at: self.now_secs(),
        };
        store.insert_revision(&rev).await?;
        self.inner
            .stats
            .config_updates
            .fetch_add(1, Ordering::Relaxed);
        self.emit_config_event(
            "config_updated",
            serde_json::to_value(&updated).unwrap_or(Value::Null),
        );
        Ok(updated)
    }

    pub(crate) async fn list_revisions(
        &self,
        query: DarkRevisionsQuery,
    ) -> Result<DarkRevisionsResponse, DarkOpError> {
        let store = self.require_persistence()?;
        let limit = query.limit.unwrap_or(20).clamp(1, 50);
        let revisions = store.list_revisions(limit).await?;
        Ok(DarkRevisionsResponse { revisions })
    }
}
