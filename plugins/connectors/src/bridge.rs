//! Commit-after-persist `EventSink` and `Clock` adapters bridging `opensecond-connector-core` / `opensecond-connector-runtime`
//! / `opensecond-connector-github` into OpenSecond's `KernelEventBus` and `before_turn_context` ring buffer.

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use opensecond_connector_core::{
    BoxFuture, EventSink, SignalEvent, SignalKind, SinkError, Timestamp,
};
use opensecond_connector_github::GitHubClock;
use opensecond_connector_runtime::Clock as JisrClock;
use opensecond_core::Clock as CoreClock;
use opensecond_plugin_sdk::KernelEventPublisher;
use serde_json::json;

use crate::dto::JisrSignalEventView;
use crate::sqlite_store::JisrSqliteStore;

const RECENT_RING_CAPACITY: usize = 128;

/// Adapts OpenSecond's [`CoreClock`] to both `opensecond-connector-runtime` and `opensecond-connector-github` clock traits.
#[derive(Clone)]
pub(crate) struct KernelJisrClock {
    inner: Arc<dyn CoreClock>,
}

impl fmt::Debug for KernelJisrClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KernelJisrClock").finish_non_exhaustive()
    }
}

impl KernelJisrClock {
    pub(crate) fn new(inner: Arc<dyn CoreClock>) -> Self {
        Self { inner }
    }

    pub(crate) fn now_jisr(&self) -> Timestamp {
        Timestamp::from_unix_secs(self.inner.now().as_second())
    }
}

impl JisrClock for KernelJisrClock {
    fn now(&self) -> Timestamp {
        self.now_jisr()
    }
}

impl GitHubClock for KernelJisrClock {
    fn now(&self) -> Timestamp {
        self.now_jisr()
    }
}

/// Shared runtime counters incremented by [`OpenSecondBridgeSink`] and `JisrService`.
#[derive(Debug, Default)]
pub(crate) struct JisrTelemetryCounters {
    pub(crate) events_ingested: AtomicU64,
    pub(crate) events_deduped: AtomicU64,
    pub(crate) sync_runs: AtomicU64,
    pub(crate) sync_failures: AtomicU64,
    pub(crate) webhooks_received: AtomicU64,
    pub(crate) webhooks_rejected: AtomicU64,
    pub(crate) webhooks_ignored: AtomicU64,
}

/// [`EventSink`] enforcing commit-after-persist order: persists to `JisrSqliteStore` first,
/// then updates the bounded recent-events ring and emits `PluginEvent("signal_ingested", ...)`.
#[derive(Debug)]
pub(crate) struct OpenSecondBridgeSink {
    sqlite: Arc<JisrSqliteStore>,
    publisher: Option<KernelEventPublisher>,
    counters: Arc<JisrTelemetryCounters>,
    recent_ring: RwLock<VecDeque<JisrSignalEventView>>,
}

impl OpenSecondBridgeSink {
    pub(crate) fn new(
        sqlite: Arc<JisrSqliteStore>,
        publisher: Option<KernelEventPublisher>,
        counters: Arc<JisrTelemetryCounters>,
        initial_recent: Vec<JisrSignalEventView>,
    ) -> Self {
        let mut ring = VecDeque::with_capacity(RECENT_RING_CAPACITY);
        for item in initial_recent.into_iter().take(RECENT_RING_CAPACITY) {
            ring.push_back(item);
        }
        Self {
            sqlite,
            publisher,
            counters,
            recent_ring: RwLock::new(ring),
        }
    }

    /// Returns newest-first cached recent events for lock-free/zero-I/O `before_turn_context`.
    pub(crate) fn recent_snapshot(&self, limit: usize) -> Vec<JisrSignalEventView> {
        let guard = self
            .recent_ring
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        guard.iter().take(limit).cloned().collect()
    }

    pub(crate) fn record_views(&self, events: &[SignalEvent]) {
        if events.is_empty() {
            return;
        }
        let mut guard = self
            .recent_ring
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        for ev in events {
            let view = signal_to_view(ev);
            guard.push_front(view);
            while guard.len() > RECENT_RING_CAPACITY {
                guard.pop_back();
            }
        }
    }

    fn publish_events(&self, events: &[SignalEvent]) {
        let Some(publisher) = &self.publisher else {
            return;
        };
        for ev in events {
            let payload = json!({
                "connectionId": ev.tenant.connection_id,
                "source": ev.source,
                "account": ev.account,
                "externalId": ev.external_id,
                "kind": signal_kind_label(&ev.kind),
                "threadKey": ev.thread_key,
                "senderKey": ev.sender_key,
                "occurredAtUtc": ev.occurred_at_utc.to_string(),
            });
            if let Err(err) = publisher.publish("signal_ingested", payload) {
                tracing::warn!(error = %err, "failed publishing jisr signal_ingested plugin event");
            }
        }
    }
}

impl EventSink for OpenSecondBridgeSink {
    fn emit_batch<'a>(&'a self, events: &'a [SignalEvent]) -> BoxFuture<'a, Result<(), SinkError>> {
        Box::pin(async move {
            if events.is_empty() {
                return Ok(());
            }
            // 1. Persist durably in SQLite before notifying kernel subscribers or advancing cursors.
            self.sqlite.emit_batch(events).await?;
            // 2. Update bounded in-memory ring and telemetry counters.
            self.record_views(events);
            let added = u64::try_from(events.len()).unwrap_or(u64::MAX);
            self.counters
                .events_ingested
                .fetch_add(added, Ordering::Relaxed);
            // 3. Broadcast compact non-secret notification onto KernelEventBus -> LiveHub SSE.
            self.publish_events(events);
            Ok(())
        })
    }
}

/// Converts a canonical [`SignalKind`] into its stable lowercase string representation.
pub(crate) fn signal_kind_label(kind: &SignalKind) -> String {
    match kind {
        SignalKind::Message => "message".to_owned(),
        SignalKind::CalendarEvent => "calendar_event".to_owned(),
        SignalKind::Document => "document".to_owned(),
        SignalKind::Task => "task".to_owned(),
        SignalKind::Status => "status".to_owned(),
        SignalKind::Custom(custom) => custom.clone(),
    }
}

/// Maps a [`SignalEvent`] into the API-safe [`JisrSignalEventView`].
pub(crate) fn signal_to_view(ev: &SignalEvent) -> JisrSignalEventView {
    JisrSignalEventView {
        connection_id: ev.tenant.connection_id.clone(),
        source: ev.source.clone(),
        account: ev.account.clone(),
        external_id: ev.external_id.clone(),
        thread_key: ev.thread_key.clone(),
        sender_key: ev.sender_key.clone(),
        occurred_at_utc: ev.occurred_at_utc.to_string(),
        received_at_utc: ev.received_at_utc.to_string(),
        kind: signal_kind_label(&ev.kind),
        headers: ev.headers.clone(),
        body: ev.body.clone(),
        metadata: ev.metadata.clone(),
    }
}
