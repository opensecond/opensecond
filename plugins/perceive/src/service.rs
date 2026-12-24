//! Stateful Perceive service coordinating zero-I/O `opensecond_perceive::PerceptionEngine`,
//! decoupled `calibration.json` / `SHA-256` manifest loading, `PerceiveBackend` (`LocalLlamaCpp`
//! / `HostedHttp`), scoped SQLite persistence, and `KernelEventPublisher`.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use jiff::Timestamp as JiffTimestamp;
use opensecond_core::RoomId;
use opensecond_perceive::{
    CascadeAction, CascadeConfig, ConfidenceFeature, ConformalThresholds, DecisionId,
    DeterministicKeyExtractor, OpenProposal, PerceiveError, PerceptionEngine, PerceptionEnvelope,
    PlattCalibrator, RecentTurn, ScopeId, SenderIdentity, Timestamp as PerceiveTimestamp,
    export_gbnf_grammar, export_json_schema,
};
use opensecond_plugin_sdk::{
    ContextFrame, PluginContext, PluginError, PluginHealth, Speaker, TurnCompletedEvent,
    TurnContextInput, TurnMessageSummary, TurnOutcome,
};
use serde_json::{Value, json};

use crate::PERCEIVE_PLUGIN_ID;
use crate::backend::{
    BackendError, BackendKind, DisabledBackend, HostedHttpBackend, LocalLlamaCppBackend,
    PerceiveBackend, PerceiveBootstrapConfig, is_valid_env_var_name, validate_hosted_endpoint_url,
    validate_local_endpoint_url,
};
use crate::dto::{
    PerceiveAnalyzeRequest, PerceiveAnalyzeResponse, PerceiveArtifactStatusView,
    PerceiveBackendStatusView, PerceiveCalibrationReloadRequest, PerceiveCalibrationReloadResponse,
    PerceiveCalibrationView, PerceiveClaimView, PerceiveConfigUpdateRequest, PerceiveConfigView,
    PerceiveDecisionsQuery, PerceiveDecisionsResponse, PerceiveFeedbackRequest,
    PerceiveFeedbackResponse, PerceiveGrammarResponse, PerceiveGroundingStatusView,
    PerceiveProbeResponse, PerceiveSummaryResponse, PerceiveTelemetryView,
};
use crate::focus_feed::{FocusFeedState, GroundFeedEntry, MessageFeed, PerceiveFocusSignal};
use crate::ground_feed::packet_from_decision;
use crate::manifest::{
    ArtifactVerification, CalibrationArtifact, ModelManifest, RECOMMENDED_MODEL_ID,
    RECOMMENDED_MODEL_VERSION, RECOMMENDED_QUANTIZATIONS, load_and_verify_artifacts,
    normalize_sha256_hex,
};
use crate::store::{
    PerceivePersistence, apply_calibration_to_snapshot, default_config, room_scope,
};

const MIN_CONTEXT_BUDGET: u32 = 24;
const CONTEXT_RECENT_DECISIONS: usize = 3;
const MAX_RECENT_TURNS_IN_ENVELOPE: usize = 4;
const MAX_RECENT_TURN_CHARS: usize = 280;
const MAX_OBSERVED_MESSAGES: usize = 256;

/// Structured domain/infrastructure error mapped to HTTP status codes or MCP refusals.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PerceiveOpError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    ServiceUnavailable(String),
    #[error(transparent)]
    Internal(#[from] PluginError),
}

#[derive(Debug, Default)]
struct PerceiveTelemetry {
    total_decisions: AtomicU64,
    accepted_local: AtomicU64,
    escalated: AtomicU64,
    abstained: AtomicU64,
    mutated_claims: AtomicU64,
    quarantined_claims: AtomicU64,
    saturation_warnings: AtomicU64,
    backend_failures: AtomicU64,
    feedback_updates: AtomicU64,
    grounding_packets_emitted: AtomicU64,
    grounding_packets_delivered: AtomicU64,
}

impl PerceiveTelemetry {
    fn snapshot(&self) -> PerceiveTelemetryView {
        PerceiveTelemetryView {
            total_decisions: self.total_decisions.load(Ordering::Relaxed),
            accepted_local: self.accepted_local.load(Ordering::Relaxed),
            escalated: self.escalated.load(Ordering::Relaxed),
            abstained: self.abstained.load(Ordering::Relaxed),
            mutated_claims: self.mutated_claims.load(Ordering::Relaxed),
            quarantined_claims: self.quarantined_claims.load(Ordering::Relaxed),
            saturation_warnings: self.saturation_warnings.load(Ordering::Relaxed),
            backend_failures: self.backend_failures.load(Ordering::Relaxed),
            feedback_updates: self.feedback_updates.load(Ordering::Relaxed),
        }
    }

    fn record_decision(&self, decision: &opensecond_perceive::PerceptionDecision) {
        self.total_decisions.fetch_add(1, Ordering::Relaxed);
        match decision.cascade_action {
            CascadeAction::AcceptLocal => {
                self.accepted_local.fetch_add(1, Ordering::Relaxed);
            }
            CascadeAction::Escalate { .. } => {
                self.escalated.fetch_add(1, Ordering::Relaxed);
            }
            CascadeAction::Abstain { .. } => {
                self.abstained.fetch_add(1, Ordering::Relaxed);
            }
        }
        let mutated = u64::try_from(decision.mutated_belief_count()).unwrap_or(u64::MAX);
        let quarantined =
            u64::try_from(decision.fan_out.provenance.quarantined_count).unwrap_or(u64::MAX);
        self.mutated_claims.fetch_add(mutated, Ordering::Relaxed);
        self.quarantined_claims
            .fetch_add(quarantined, Ordering::Relaxed);
        if decision.saturation_report.is_saturated {
            self.saturation_warnings.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[derive(Clone, Debug)]
struct PerceiveRuntimeState {
    config: PerceiveConfigView,
    backend: Arc<dyn PerceiveBackend>,
    custom_backend: Option<Arc<dyn PerceiveBackend>>,
    manifest: Option<ModelManifest>,
    manifest_path: Option<String>,
    manifest_sha256: Option<String>,
    calibration: Option<CalibrationArtifact>,
    calibration_path: Option<String>,
    calibration_sha256: Option<String>,
    manifest_loaded: bool,
    verification: ArtifactVerification,
    artifact_error: Option<String>,
    last_backend_error: Option<String>,
}

impl PerceiveRuntimeState {
    fn new(custom_backend: Option<Arc<dyn PerceiveBackend>>) -> Self {
        let backend: Arc<dyn PerceiveBackend> = custom_backend
            .clone()
            .unwrap_or_else(|| Arc::new(DisabledBackend));
        Self {
            config: default_config(),
            backend,
            custom_backend,
            manifest: None,
            manifest_path: None,
            manifest_sha256: None,
            calibration: None,
            calibration_path: None,
            calibration_sha256: None,
            manifest_loaded: false,
            verification: ArtifactVerification::default(),
            artifact_error: None,
            last_backend_error: None,
        }
    }

    fn active_backend(&self) -> Arc<dyn PerceiveBackend> {
        self.custom_backend
            .clone()
            .unwrap_or_else(|| Arc::clone(&self.backend))
    }
}

#[derive(Debug, Default)]
struct ObservationTracker {
    in_flight: HashSet<opensecond_core::MessageId>,
    completed_order: std::collections::VecDeque<opensecond_core::MessageId>,
    completed_set: HashSet<opensecond_core::MessageId>,
}

struct ObservationGuard {
    tracker: Arc<Mutex<ObservationTracker>>,
    message_id: opensecond_core::MessageId,
    completed: bool,
}

impl ObservationGuard {
    fn mark_completed(&mut self) {
        self.completed = true;
    }
}

impl Drop for ObservationGuard {
    fn drop(&mut self) {
        let mut tracker = self
            .tracker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tracker.in_flight.remove(&self.message_id);
        if self.completed && tracker.completed_set.insert(self.message_id) {
            tracker.completed_order.push_back(self.message_id);
            while tracker.completed_order.len() > MAX_OBSERVED_MESSAGES {
                if let Some(evicted) = tracker.completed_order.pop_front() {
                    tracker.completed_set.remove(&evicted);
                }
            }
        }
    }
}

#[derive(Debug)]
struct PerceiveServiceInner {
    ctx: OnceLock<PluginContext>,
    persistence: OnceLock<PerceivePersistence>,
    bootstrap: Option<PerceiveBootstrapConfig>,
    runtime: RwLock<PerceiveRuntimeState>,
    scope_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    ground_consumers: RwLock<BTreeSet<String>>,
    telemetry: PerceiveTelemetry,
    focus_feed: FocusFeedState,
    ground_feed: MessageFeed<GroundFeedEntry>,
    observations: Arc<Mutex<ObservationTracker>>,
}

/// Shared, cheaply cloneable Perceive service used by hooks, MCP tools, and HTTP routes.
#[derive(Clone, Debug)]
pub(crate) struct PerceiveService {
    inner: Arc<PerceiveServiceInner>,
}

impl Default for PerceiveService {
    fn default() -> Self {
        Self::new()
    }
}

impl PerceiveService {
    pub(crate) fn new() -> Self {
        Self::with_custom_backend(None)
    }

    pub(crate) fn with_custom_backend(custom_backend: Option<Arc<dyn PerceiveBackend>>) -> Self {
        Self::with_options(custom_backend, None)
    }

    pub(crate) fn with_bootstrap(bootstrap: PerceiveBootstrapConfig) -> Self {
        Self::with_options(None, Some(bootstrap))
    }

    fn with_options(
        custom_backend: Option<Arc<dyn PerceiveBackend>>,
        bootstrap: Option<PerceiveBootstrapConfig>,
    ) -> Self {
        Self {
            inner: Arc::new(PerceiveServiceInner {
                ctx: OnceLock::new(),
                persistence: OnceLock::new(),
                bootstrap,
                runtime: RwLock::new(PerceiveRuntimeState::new(custom_backend)),
                scope_locks: Mutex::new(HashMap::new()),
                ground_consumers: RwLock::new(BTreeSet::new()),
                telemetry: PerceiveTelemetry::default(),
                focus_feed: FocusFeedState::default(),
                ground_feed: MessageFeed::default(),
                observations: Arc::default(),
            }),
        }
    }

    fn begin_observation(
        &self,
        message_id: opensecond_core::MessageId,
    ) -> Option<ObservationGuard> {
        let mut tracker = self
            .inner
            .observations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if tracker.completed_set.contains(&message_id) || !tracker.in_flight.insert(message_id) {
            return None;
        }
        Some(ObservationGuard {
            tracker: Arc::clone(&self.inner.observations),
            message_id,
            completed: false,
        })
    }

    /// `(observe_turns, backend kind)` for checking whether live observation is active.
    pub(crate) fn can_observe(&self) -> bool {
        let rt = self
            .inner
            .runtime
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.config.observe_turns && rt.active_backend().kind() != BackendKind::Disabled
    }

    /// `(observe_turns, backend kind, calibration loaded)` for [`crate::PerceiveFocusFeed`].
    pub(crate) fn focus_readiness(&self) -> (bool, BackendKind, bool) {
        let rt = self
            .inner
            .runtime
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            rt.config.observe_turns,
            rt.active_backend().kind(),
            rt.calibration.is_some(),
        )
    }

    pub(crate) fn inference_timeout(&self) -> Duration {
        let rt = self
            .inner
            .runtime
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Duration::from_millis(rt.config.inference_timeout_ms)
    }

    pub(crate) fn focus_feed_state(&self) -> &FocusFeedState {
        &self.inner.focus_feed
    }

    pub(crate) fn ground_feed_state(&self) -> &MessageFeed<GroundFeedEntry> {
        &self.inner.ground_feed
    }

    pub(crate) fn register_ground_consumer(&self, consumer: &str) {
        let trimmed = consumer.trim();
        if trimmed.is_empty() {
            return;
        }
        self.inner
            .ground_consumers
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(trimmed.to_owned());
    }

    pub(crate) fn record_grounding_packet_delivered(&self) {
        self.inner
            .telemetry
            .grounding_packets_delivered
            .fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn set_backend_override(&self, backend: Option<Arc<dyn PerceiveBackend>>) {
        let mut rt = self
            .inner
            .runtime
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.custom_backend = backend;
    }

    /// Binds kernel handles, restores persisted configuration, and verifies any configured
    /// external `manifest.json` / `calibration.json` / GGUF artifacts without failing startup.
    pub(crate) async fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = ctx.plugin_store()?.clone();
        let _ = ctx.turn_reader()?;
        let _ = ctx.event_publisher()?;

        let persistence = PerceivePersistence::new(store);
        let defaults = self
            .inner
            .bootstrap
            .clone()
            .unwrap_or_else(PerceiveBootstrapConfig::from_env);
        let loaded_cfg = persistence.load_config_with_defaults(&defaults).await?;

        drop(self.inner.persistence.set(persistence));
        drop(self.inner.ctx.set(ctx.clone()));

        self.apply_loaded_config_fail_open(loaded_cfg).await;
        Ok(())
    }

    async fn apply_loaded_config_fail_open(&self, cfg: PerceiveConfigView) {
        let backend_res = build_backend(&cfg);
        let artifacts_res = load_and_verify_artifacts(
            cfg.model_path.as_deref().map(Path::new),
            cfg.expected_sha256.as_deref(),
            cfg.manifest_path.as_deref().map(Path::new),
            cfg.calibration_path.as_deref().map(Path::new),
        )
        .await;

        let mut rt = self
            .inner
            .runtime
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        rt.config = cfg;
        let backend_err = match backend_res {
            Ok(backend) => {
                rt.backend = backend;
                None
            }
            Err(err) => {
                tracing::warn!(error = %err, "invalid persisted perceive backend config; failing open to disabled");
                rt.backend = Arc::new(DisabledBackend);
                Some(err.to_string())
            }
        };

        let _ = apply_artifact_load_result(&mut rt, artifacts_res);
        if let Some(err_msg) = backend_err
            && rt.artifact_error.is_none()
        {
            rt.artifact_error = Some(err_msg);
        }
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if self.inner.ctx.get().is_none() || self.inner.persistence.get().is_none() {
            return PluginHealth::degraded("perceive plugin is awaiting kernel initialization");
        }
        let rt = self
            .inner
            .runtime
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(err) = rt.artifact_error {
            return PluginHealth::degraded(format!("Perceive artifact check failed: {err}"));
        }

        let active = rt.active_backend();
        let tel = self.inner.telemetry.snapshot();
        let mut h = PluginHealth::healthy();
        h.message = Some(format!(
            "Perceive ready (backend={}, cal={}, verified={}, decisions={}, failures={})",
            active.kind(),
            if rt.calibration.is_some() {
                "loaded"
            } else {
                "default"
            },
            rt.verification.verified,
            tel.total_decisions,
            tel.backend_failures,
        ));
        h.last_error = rt.last_backend_error;
        h
    }

    fn context(&self) -> Result<&PluginContext, PluginError> {
        self.inner
            .ctx
            .get()
            .ok_or_else(|| PluginError::Internal("perceive plugin is not initialized".to_owned()))
    }

    fn persistence(&self) -> Result<&PerceivePersistence, PluginError> {
        self.inner.persistence.get().ok_or_else(|| {
            PluginError::Internal("perceive persistence is not initialized".to_owned())
        })
    }

    fn scope_lock(&self, scope: &ScopeId) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .inner
            .scope_locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(
            guard
                .entry(scope.as_str().to_owned())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    fn publish_event(&self, topic: &'static str, payload: Value) {
        if let Some(ctx) = self.inner.ctx.get()
            && let Ok(publisher) = ctx.event_publisher()
        {
            drop(publisher.publish(topic, payload));
        }
    }

    /// `before_turn_context`: zero-network, bounded-latency injection of recent dual-track
    /// perception annotations and deterministic anchors within `remaining_token_budget`.
    pub(crate) async fn before_turn_context(
        &self,
        input: &TurnContextInput,
    ) -> Result<Vec<ContextFrame>, PluginError> {
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
            || input.prompt_preview.trim_start().starts_with("Event:")
        {
            return Ok(Vec::new());
        }

        let (inject_enabled, max_tokens, backend_kind) = {
            let rt = self
                .inner
                .runtime
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                rt.config.inject_turn_context,
                rt.config.max_context_tokens,
                rt.active_backend().kind(),
            )
        };

        if !inject_enabled || backend_kind == BackendKind::Disabled {
            return Ok(Vec::new());
        }

        let budget = input
            .remaining_token_budget
            .min(u32::try_from(max_tokens).unwrap_or(u32::MAX));
        if budget < MIN_CONTEXT_BUDGET {
            return Ok(Vec::new());
        }

        let persistence = self.persistence()?;
        let recent = persistence
            .list_decisions(Some(input.room.get()), CONTEXT_RECENT_DECISIONS)
            .await?;
        let anchors = DeterministicKeyExtractor::extract(&input.prompt_preview);

        if recent.is_empty() && anchors.is_empty() {
            return Ok(Vec::new());
        }

        let mut lines = vec!["[Perceive] Dual-track perception context:".to_owned()];
        for item in &recent {
            let act = item.dialogue_act.as_deref().unwrap_or("unparsed");
            let note = truncate_chars(&item.summary_notes, 96);
            lines.push(format!(
                "- tone={} act={} cascade={} conf={:.2} claims=+{}/q={}: {}",
                item.social_tone,
                act,
                item.cascade_action,
                item.calibrated_confidence,
                item.mutated_claims,
                item.quarantined_claims,
                note
            ));
        }
        if !anchors.is_empty() {
            let anchor_list: Vec<&str> = anchors.iter().take(5).map(|a| a.text.as_str()).collect();
            lines.push(format!("- anchors: {}", anchor_list.join(", ")));
        }

        let content = fit_lines_to_budget(&lines, budget);
        if content.trim().is_empty() {
            return Ok(Vec::new());
        }
        let estimated = estimate_tokens(&content).min(budget).max(1);

        Ok(vec![ContextFrame {
            id: format!("perceive-room-{}", input.room.get()),
            source_plugin: Cow::Borrowed(PERCEIVE_PLUGIN_ID),
            priority: 160,
            estimated_tokens: estimated,
            content,
            ttl_turns: 1,
        }])
    }

    fn notify_turn_unavailable(&self, room: RoomId, message_id: opensecond_core::MessageId) {
        self.inner
            .focus_feed
            .push(PerceiveFocusSignal::unavailable(room, message_id));
        self.inner.ground_feed.push(GroundFeedEntry {
            message_id,
            packet: None,
        });
    }

    async fn lift_with_timeout(
        &self,
        room: RoomId,
        backend: &Arc<dyn PerceiveBackend>,
        lift_req: &opensecond_perceive::LiftRequest,
        timeout_ms: u64,
    ) -> Result<Option<opensecond_perceive::RawModelOutput>, String> {
        match tokio::time::timeout(Duration::from_millis(timeout_ms), backend.lift(lift_req)).await
        {
            Ok(Ok(output)) => Ok(Some(output)),
            Ok(Err(BackendError::Disabled)) => Ok(None),
            Ok(Err(err)) => {
                let msg = err.to_string();
                self.record_backend_failure_fail_open(room, &msg);
                Err(msg)
            }
            Err(_) => {
                let msg = format!("perception backend timed out after {timeout_ms} ms");
                self.record_backend_failure_fail_open(room, &msg);
                Err(msg)
            }
        }
    }

    /// `after_turn`: evaluates completed user turns off the critical reply path using the
    /// configured [`PerceiveBackend`] and fails open on disabled/unreachable backends.
    pub(crate) async fn after_turn(&self, event: &TurnCompletedEvent) -> Result<(), PluginError> {
        if event.author_is_guest
            || matches!(event.outcome, TurnOutcome::Stopped | TurnOutcome::Failed)
        {
            return Ok(());
        }
        self.observe_turn_message(event.room, event.prompt_message_id, event.completed_at)
            .await
    }

    /// Evaluates one user message immediately (from Smart routing) or in `after_turn`,
    /// deduplicated by `message_id` so the same message is never sent to the backend twice.
    pub(crate) async fn observe_turn_message(
        &self,
        room: RoomId,
        prompt_message_id: opensecond_core::MessageId,
        completed_at: jiff::Timestamp,
    ) -> Result<(), PluginError> {
        let (observe_enabled, timeout_ms, backend, calibration) = {
            let rt = self
                .inner
                .runtime
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                rt.config.observe_turns,
                rt.config.inference_timeout_ms,
                rt.active_backend(),
                rt.calibration.clone(),
            )
        };

        if !observe_enabled || backend.kind() == BackendKind::Disabled {
            return Ok(());
        }

        let Some(mut guard) = self.begin_observation(prompt_message_id) else {
            return Ok(());
        };
        let event = TurnCompletedEvent {
            room,
            prompt_message_id,
            reply_message_id: None,
            outcome: TurnOutcome::Replied,
            reply_preview: None,
            tool_count: 0,
            completed_at,
            usage: None,
            author_is_guest: false,
        };

        let Ok(ctx) = self.context() else {
            self.notify_turn_unavailable(room, prompt_message_id);
            guard.mark_completed();
            return self.context().map(|_| ());
        };
        let Ok(persistence) = self.persistence() else {
            self.notify_turn_unavailable(room, prompt_message_id);
            guard.mark_completed();
            return self.persistence().map(|_| ());
        };
        let recent = ctx
            .turn_reader()?
            .recent_messages(room, 8)
            .await
            .inspect_err(|_| {
                self.notify_turn_unavailable(room, prompt_message_id);
                guard.mark_completed();
            })?;
        let Some(envelope) = build_turn_envelope(&recent, &event) else {
            self.notify_turn_unavailable(room, prompt_message_id);
            guard.mark_completed();
            return Ok(());
        };
        let scope = envelope.scope.clone();
        let ts_secs = completed_at.as_second();

        let lift_req = self
            .prepare_envelope(persistence, &scope, &envelope, calibration.as_ref())
            .await
            .inspect_err(|_| {
                self.notify_turn_unavailable(room, prompt_message_id);
                guard.mark_completed();
            })
            .map_err(PluginError::HookFailed)?;

        let Ok(Some(raw_output)) = self
            .lift_with_timeout(room, &backend, &lift_req, timeout_ms)
            .await
        else {
            self.notify_turn_unavailable(room, prompt_message_id);
            guard.mark_completed();
            return Ok(());
        };

        let decision = self
            .finalize_envelope(
                persistence,
                Some(room),
                Some(prompt_message_id),
                &scope,
                &envelope,
                &raw_output,
                calibration.as_ref(),
                ts_secs,
                true,
            )
            .await
            .inspect_err(|_| {
                self.notify_turn_unavailable(room, prompt_message_id);
                guard.mark_completed();
            })
            .map_err(PluginError::HookFailed)?;

        self.hand_on(&event, &recent, &decision);
        self.inner.telemetry.record_decision(&decision);
        self.clear_last_backend_error();
        self.publish_decision_event(Some(room), &decision);
        guard.mark_completed();
        Ok(())
    }

    /// Hands one turn's decision to Perceive's consumers: its Focus cues, and its grounding
    /// packet when it has one.
    fn hand_on(
        &self,
        event: &TurnCompletedEvent,
        recent: &[TurnMessageSummary],
        decision: &opensecond_perceive::PerceptionDecision,
    ) {
        self.inner
            .focus_feed
            .push(PerceiveFocusSignal::from_decision(
                event.room,
                event.prompt_message_id,
                decision,
            ));
        let speaker = recent
            .iter()
            .find(|m| m.id == event.prompt_message_id)
            .map_or(Speaker::Other, |m| Speaker::from_author(&m.author));
        let packet = packet_from_decision(
            event.room,
            event.prompt_message_id,
            speaker,
            event.completed_at,
            decision,
        );
        if packet.is_some() {
            self.inner
                .telemetry
                .grounding_packets_emitted
                .fetch_add(1, Ordering::Relaxed);
        }
        self.inner.ground_feed.push(GroundFeedEntry {
            message_id: event.prompt_message_id,
            packet,
        });
    }

    async fn prepare_envelope(
        &self,
        persistence: &PerceivePersistence,
        scope: &ScopeId,
        envelope: &PerceptionEnvelope,
        calibration: Option<&CalibrationArtifact>,
    ) -> Result<opensecond_perceive::LiftRequest, String> {
        let lock = self.scope_lock(scope);
        let _guard = lock.lock().await;
        let mut engine = persistence
            .load_engine(scope)
            .await
            .map_err(|err| err.to_string())?;
        apply_calibration_to_engine(&mut engine, calibration)?;
        engine.prepare(envelope, &[]).map_err(|err| err.to_string())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "shared scope verification and persistence step for after_turn and POST /analyze"
    )]
    async fn finalize_envelope(
        &self,
        persistence: &PerceivePersistence,
        room: Option<RoomId>,
        message_id: Option<opensecond_core::MessageId>,
        scope: &ScopeId,
        envelope: &PerceptionEnvelope,
        raw_output: &opensecond_perceive::RawModelOutput,
        calibration: Option<&CalibrationArtifact>,
        updated_at_secs: i64,
        persist: bool,
    ) -> Result<opensecond_perceive::PerceptionDecision, String> {
        let lock = self.scope_lock(scope);
        let _guard = lock.lock().await;
        let mut engine = persistence
            .load_engine(scope)
            .await
            .map_err(|err| err.to_string())?;
        apply_calibration_to_engine(&mut engine, calibration)?;
        let decision = engine
            .verify_and_finalize_with_output(envelope, raw_output, None)
            .map_err(|err| err.to_string())?;
        if persist {
            persistence
                .save_engine(room, &engine, updated_at_secs)
                .await
                .map_err(|err| err.to_string())?;
            persistence
                .record_decision(room, message_id, &decision)
                .await
                .map_err(|err| err.to_string())?;
        }
        Ok(decision)
    }

    fn record_backend_failure_fail_open(&self, room: RoomId, message: &str) {
        self.inner
            .telemetry
            .backend_failures
            .fetch_add(1, Ordering::Relaxed);
        {
            let mut rt = self
                .inner
                .runtime
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.last_backend_error = Some(message.to_owned());
        }
        tracing::warn!(room = room.get(), error = %message, "perceive backend failed; failing open");
        self.publish_event(
            "perception_backend_error",
            json!({
                "roomId": room.get(),
                "error": message,
            }),
        );
    }

    fn clear_last_backend_error(&self) {
        let mut rt = self
            .inner
            .runtime
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.last_backend_error = None;
    }

    fn publish_decision_event(
        &self,
        room: Option<RoomId>,
        decision: &opensecond_perceive::PerceptionDecision,
    ) {
        let view = crate::store::decision_to_view(decision);
        let topic = if view.requires_escalation {
            "perception_escalated"
        } else {
            "perception_recorded"
        };
        self.publish_event(
            topic,
            json!({
                "roomId": room.map(RoomId::get),
                "decisionId": view.decision_id,
                "scope": view.scope,
                "socialTone": view.social_tone,
                "dialogueAct": view.dialogue_act,
                "cascadeAction": view.cascade_action,
                "calibratedConfidence": view.calibrated_confidence,
                "mutatedClaims": view.mutated_claims,
                "quarantinedClaims": view.quarantined_claims,
                "requiresEscalation": view.requires_escalation,
                "saturated": view.saturated,
            }),
        );
    }

    pub(crate) async fn summary(&self) -> Result<PerceiveSummaryResponse, PerceiveOpError> {
        let persistence = self.persistence()?;
        let rt = self
            .inner
            .runtime
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let active = rt.active_backend();
        let probe = active.probe().await;

        let main_scope = room_scope(RoomId::MAIN);
        let main_engine = persistence.load_engine(&main_scope).await.ok();
        let stored_decisions_count = persistence.count_decisions().await?;

        let calibration_view = build_calibration_view(&rt, main_engine.as_ref());
        let artifact = build_artifact_view(&rt);
        let grounding = self.grounding_status(&rt);

        Ok(PerceiveSummaryResponse {
            plugin_id: PERCEIVE_PLUGIN_ID.to_owned(),
            config: rt.config.clone(),
            backend: PerceiveBackendStatusView {
                kind: active.kind(),
                label: active.label().to_owned(),
                configured: active.kind() != BackendKind::Disabled,
                reachable: probe.reachable,
                latency_ms: probe.latency_ms,
                detail: probe.detail,
            },
            calibration: calibration_view,
            artifact,
            grounding,
            telemetry: self.inner.telemetry.snapshot(),
            stored_decisions_count,
        })
    }

    pub(crate) async fn probe(&self) -> Result<PerceiveProbeResponse, PerceiveOpError> {
        let _ = self.persistence()?;
        let rt = self
            .inner
            .runtime
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let active = rt.active_backend();
        let probe = active.probe().await;
        let grounding = self.grounding_status(&rt);

        Ok(PerceiveProbeResponse {
            backend: PerceiveBackendStatusView {
                kind: active.kind(),
                label: active.label().to_owned(),
                configured: active.kind() != BackendKind::Disabled,
                reachable: probe.reachable,
                latency_ms: probe.latency_ms,
                detail: probe.detail,
            },
            calibration_loaded: rt.calibration.is_some(),
            artifact_verified: rt.verification.verified,
            grounding_active: grounding.active,
            artifact_error: rt.artifact_error,
            checked_at: JiffTimestamp::now().as_second(),
        })
    }

    pub(crate) async fn reload_calibration(
        &self,
        req: PerceiveCalibrationReloadRequest,
    ) -> Result<PerceiveCalibrationReloadResponse, PerceiveOpError> {
        let persistence = self.persistence()?;
        let current = {
            self.inner
                .runtime
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .config
                .clone()
        };

        let config_changed = req.model_path.is_some()
            || req.expected_sha256.is_some()
            || req.manifest_path.is_some()
            || req.calibration_path.is_some();

        let mut candidate = current;
        apply_opt_patch(&mut candidate.model_path, req.model_path);
        apply_opt_patch(&mut candidate.manifest_path, req.manifest_path);
        apply_opt_patch(&mut candidate.calibration_path, req.calibration_path);
        if let Some(sha) = req.expected_sha256 {
            let trimmed = sha.trim();
            candidate.expected_sha256 = if trimmed.is_empty() {
                None
            } else {
                Some(
                    normalize_sha256_hex(trimmed)
                        .map_err(|err| PerceiveOpError::BadRequest(err.to_string()))?,
                )
            };
        }

        let loaded = load_and_verify_artifacts(
            candidate.model_path.as_deref().map(Path::new),
            candidate.expected_sha256.as_deref(),
            candidate.manifest_path.as_deref().map(Path::new),
            candidate.calibration_path.as_deref().map(Path::new),
        )
        .await
        .map_err(|err| PerceiveOpError::BadRequest(err.to_string()))?;

        let want_reset = req.reset_online_platt.unwrap_or(false);
        if want_reset && loaded.calibration.is_none() {
            return Err(PerceiveOpError::BadRequest(
                "resetOnlinePlatt requires a configured calibration.json artifact".to_owned(),
            ));
        }

        if config_changed {
            persistence.save_config(&candidate).await?;
        }
        let now_secs = JiffTimestamp::now().as_second();
        let online_platt_reset =
            if let Some(cal) = loaded.calibration.as_ref().filter(|_| want_reset) {
                let _ = persistence.reset_online_platt_all(cal, now_secs).await?;
                true
            } else {
                false
            };

        let snapshot_rt = {
            let mut rt = self
                .inner
                .runtime
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.config = candidate;
            let _ = apply_artifact_load_result(&mut rt, Ok(loaded));
            rt.clone()
        };

        let main_scope = room_scope(RoomId::MAIN);
        let main_engine = persistence.load_engine(&main_scope).await.ok();
        let calibration = build_calibration_view(&snapshot_rt, main_engine.as_ref());
        let artifact = build_artifact_view(&snapshot_rt);
        let grounding = self.grounding_status(&snapshot_rt);

        self.publish_event(
            "calibration_reloaded",
            json!({
                "calibrationLoaded": calibration.loaded,
                "calibrationSha256": calibration.calibration_sha256,
                "verified": artifact.verified,
                "onlinePlattReset": online_platt_reset,
            }),
        );

        Ok(PerceiveCalibrationReloadResponse {
            reloaded: true,
            online_platt_reset,
            calibration,
            artifact,
            grounding,
        })
    }

    fn grounding_status(&self, rt: &PerceiveRuntimeState) -> PerceiveGroundingStatusView {
        let backend_kind = rt.active_backend().kind();
        let active = rt.config.observe_turns
            && backend_kind != BackendKind::Disabled
            && rt.calibration.is_some();
        let inactive_reason = if active {
            None
        } else if !rt.config.observe_turns {
            Some("observeTurns is disabled".to_owned())
        } else if backend_kind == BackendKind::Disabled {
            Some("backend is disabled".to_owned())
        } else {
            Some("calibration.json is not loaded".to_owned())
        };
        let consumers = self
            .inner
            .ground_consumers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .cloned()
            .collect();
        PerceiveGroundingStatusView {
            active,
            consumers,
            packets_emitted: self
                .inner
                .telemetry
                .grounding_packets_emitted
                .load(Ordering::Relaxed),
            packets_delivered: self
                .inner
                .telemetry
                .grounding_packets_delivered
                .load(Ordering::Relaxed),
            inactive_reason,
        }
    }

    pub(crate) async fn update_config(
        &self,
        req: PerceiveConfigUpdateRequest,
    ) -> Result<PerceiveConfigView, PerceiveOpError> {
        let persistence = self.persistence()?;
        let current = {
            self.inner
                .runtime
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .config
                .clone()
        };

        let explicit_backend_change = req.backend.is_some();
        let next = merge_config_update(current, req)?;
        let new_backend = build_backend(&next)?;

        let artifacts_res = load_and_verify_artifacts(
            next.model_path.as_deref().map(Path::new),
            next.expected_sha256.as_deref(),
            next.manifest_path.as_deref().map(Path::new),
            next.calibration_path.as_deref().map(Path::new),
        )
        .await;

        persistence.save_config(&next).await?;

        let (artifact_err, verified) = {
            let mut rt = self
                .inner
                .runtime
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.config = next.clone();
            rt.backend = new_backend;
            if explicit_backend_change {
                rt.custom_backend = None;
            }
            apply_artifact_load_result(&mut rt, artifacts_res)
        };

        self.publish_event(
            "config_updated",
            json!({
                "backend": next.backend,
                "verified": verified,
                "artifactError": artifact_err,
            }),
        );

        Ok(next)
    }

    pub(crate) async fn list_decisions(
        &self,
        query: PerceiveDecisionsQuery,
    ) -> Result<PerceiveDecisionsResponse, PerceiveOpError> {
        let persistence = self.persistence()?;
        let limit = query.limit.unwrap_or(20).clamp(1, 100);
        let decisions = persistence.list_decisions(query.room_id, limit).await?;
        Ok(PerceiveDecisionsResponse { decisions })
    }

    pub(crate) async fn analyze(
        &self,
        req: PerceiveAnalyzeRequest,
    ) -> Result<PerceiveAnalyzeResponse, PerceiveOpError> {
        let persistence = self.persistence()?;
        let room_num = req.room_id.unwrap_or(1);
        let room = RoomId::new(room_num);
        let scope = room_scope(room);

        let (backend, timeout_ms, calibration) = {
            let rt = self
                .inner
                .runtime
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                rt.active_backend(),
                rt.config.inference_timeout_ms,
                rt.calibration.clone(),
            )
        };
        if backend.kind() == BackendKind::Disabled {
            return Err(PerceiveOpError::ServiceUnavailable(
                "perception backend is disabled; configure local_llama_cpp or hosted_http first"
                    .to_owned(),
            ));
        }

        let now_secs = JiffTimestamp::now().as_second();
        let envelope = build_api_envelope(room_num, &scope, now_secs, &req);
        let lift_req = self
            .prepare_envelope(persistence, &scope, &envelope, calibration.as_ref())
            .await
            .map_err(PerceiveOpError::BadRequest)?;

        let raw_output = self
            .lift_with_timeout(room, &backend, &lift_req, timeout_ms)
            .await
            .map_err(PerceiveOpError::ServiceUnavailable)?
            .ok_or_else(|| {
                PerceiveOpError::ServiceUnavailable("perception backend is disabled".to_owned())
            })?;

        let persist = req.persist.unwrap_or(true);
        let decision = self
            .finalize_envelope(
                persistence,
                Some(room),
                None,
                &scope,
                &envelope,
                &raw_output,
                calibration.as_ref(),
                now_secs,
                persist,
            )
            .await
            .map_err(PerceiveOpError::BadRequest)?;

        self.inner.telemetry.record_decision(&decision);
        self.clear_last_backend_error();
        if persist {
            self.publish_decision_event(Some(room), &decision);
        }

        Ok(build_analyze_response(&decision))
    }

    pub(crate) async fn record_feedback(
        &self,
        req: PerceiveFeedbackRequest,
    ) -> Result<PerceiveFeedbackResponse, PerceiveOpError> {
        let persistence = self.persistence()?;
        let room_num = req.room_id.unwrap_or(1);
        let room = RoomId::new(room_num);
        let scope = room_scope(room);
        let calibration = {
            self.inner
                .runtime
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .calibration
                .clone()
        };

        let decision_id = DecisionId::new(req.decision_id.trim());
        let (feedback_count, platt_slope, platt_intercept) = {
            let lock = self.scope_lock(&scope);
            let _guard = lock.lock().await;
            let mut engine = persistence.load_engine(&scope).await?;
            apply_calibration_to_engine(&mut engine, calibration.as_ref())
                .map_err(PerceiveOpError::BadRequest)?;
            engine
                .record_outcome(&decision_id, req.was_correct)
                .map_err(|err| match err {
                    PerceiveError::InvalidInput(msg) => PerceiveOpError::NotFound(msg),
                    other => PerceiveOpError::BadRequest(other.to_string()),
                })?;
            let now_secs = JiffTimestamp::now().as_second();
            persistence
                .save_engine(Some(room), &engine, now_secs)
                .await?;
            (
                engine.feedback_count(),
                engine.calibrator().slope,
                engine.calibrator().intercept,
            )
        };

        self.inner
            .telemetry
            .feedback_updates
            .fetch_add(1, Ordering::Relaxed);
        self.publish_event(
            "calibration_updated",
            json!({
                "roomId": room_num,
                "scope": scope.as_str(),
                "decisionId": decision_id.as_str(),
                "wasCorrect": req.was_correct,
                "feedbackCount": feedback_count,
                "plattSlope": platt_slope,
                "plattIntercept": platt_intercept,
            }),
        );

        Ok(PerceiveFeedbackResponse {
            decision_id: decision_id.as_str().to_owned(),
            scope: scope.as_str().to_owned(),
            was_correct: req.was_correct,
            feedback_count,
            platt_slope,
            platt_intercept,
        })
    }

    pub(crate) fn grammar_payload() -> PerceiveGrammarResponse {
        PerceiveGrammarResponse {
            schema_version: opensecond_perceive::WIRE_SCHEMA_VERSION,
            recommended_model_id: RECOMMENDED_MODEL_ID.to_owned(),
            recommended_model_version: RECOMMENDED_MODEL_VERSION.to_owned(),
            recommended_quantizations: RECOMMENDED_QUANTIZATIONS
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            weights_bundled: false,
            gbnf_grammar: export_gbnf_grammar(),
            json_schema: export_json_schema(),
        }
    }
}

fn merge_config_update(
    mut next: PerceiveConfigView,
    req: PerceiveConfigUpdateRequest,
) -> Result<PerceiveConfigView, PerceiveOpError> {
    if let Some(backend) = req.backend {
        next.backend = backend;
    }
    if let Some(inject) = req.inject_turn_context {
        next.inject_turn_context = inject;
    }
    if let Some(observe) = req.observe_turns {
        next.observe_turns = observe;
    }
    if let Some(model_id) = req.model_id {
        model_id.trim().clone_into(&mut next.model_id);
    }
    if let Some(model_version) = req.model_version {
        model_version.trim().clone_into(&mut next.model_version);
    }
    apply_opt_patch(&mut next.quantization, req.quantization);
    apply_opt_patch(&mut next.local_endpoint_url, req.local_endpoint_url);
    apply_opt_patch(&mut next.hosted_endpoint_url, req.hosted_endpoint_url);
    apply_opt_patch(&mut next.api_key_env, req.api_key_env);
    apply_opt_patch(&mut next.model_path, req.model_path);
    if let Some(sha) = req.expected_sha256 {
        let trimmed = sha.trim();
        next.expected_sha256 = if trimmed.is_empty() {
            None
        } else {
            Some(
                normalize_sha256_hex(trimmed)
                    .map_err(|err| PerceiveOpError::BadRequest(err.to_string()))?,
            )
        };
    }
    apply_opt_patch(&mut next.manifest_path, req.manifest_path);
    apply_opt_patch(&mut next.calibration_path, req.calibration_path);
    if let Some(timeout_ms) = req.inference_timeout_ms {
        next.inference_timeout_ms = timeout_ms.clamp(250, 30_000);
    }
    if let Some(max_tokens) = req.max_context_tokens {
        next.max_context_tokens = max_tokens.clamp(64, 1_000);
    }

    if let Some(url) = next.local_endpoint_url.as_deref() {
        validate_local_endpoint_url(url)
            .map_err(|err| PerceiveOpError::BadRequest(err.to_string()))?;
    }
    if let Some(url) = next.hosted_endpoint_url.as_deref() {
        validate_hosted_endpoint_url(url)
            .map_err(|err| PerceiveOpError::BadRequest(err.to_string()))?;
    }
    if let Some(env_name) = next.api_key_env.as_deref()
        && !is_valid_env_var_name(env_name)
    {
        return Err(PerceiveOpError::BadRequest(format!(
            "apiKeyEnv must be an environment variable identifier ([A-Z0-9_]+), got '{env_name}'"
        )));
    }
    Ok(next)
}

fn apply_artifact_load_result(
    rt: &mut PerceiveRuntimeState,
    artifacts_res: Result<crate::manifest::LoadedPerceiveArtifacts, crate::manifest::ManifestError>,
) -> (Option<String>, bool) {
    match artifacts_res {
        Ok(loaded) => {
            rt.manifest_loaded = loaded.manifest.is_some();
            rt.manifest = loaded.manifest;
            rt.manifest_path = loaded.manifest_path.map(|p| p.display().to_string());
            rt.manifest_sha256 = loaded.manifest_sha256;
            rt.calibration = loaded.calibration;
            rt.calibration_path = loaded.calibration_path.map(|p| p.display().to_string());
            rt.calibration_sha256 = loaded.calibration_sha256;
            rt.verification = loaded.verification;
            rt.artifact_error = None;
            (None, rt.verification.verified)
        }
        Err(err) => {
            let msg = err.to_string();
            rt.manifest_loaded = false;
            rt.manifest = None;
            rt.manifest_path = None;
            rt.manifest_sha256 = None;
            rt.calibration = None;
            rt.calibration_path = None;
            rt.calibration_sha256 = None;
            rt.verification = ArtifactVerification {
                path: rt.config.model_path.clone(),
                expected_sha256: rt.config.expected_sha256.clone(),
                actual_sha256: None,
                size_bytes: None,
                verified: false,
            };
            rt.artifact_error = Some(msg.clone());
            (Some(msg), false)
        }
    }
}

fn build_turn_envelope(
    recent: &[TurnMessageSummary],
    event: &TurnCompletedEvent,
) -> Option<PerceptionEnvelope> {
    let (prompt_msg, history) = extract_turn_envelope_messages(recent, event)?;
    if prompt_msg.text.trim_start().starts_with("Event:") {
        return None;
    }
    let scope = room_scope(event.room);
    let ts = PerceiveTimestamp::from_secs(event.completed_at.as_second());
    let recent_turns: Vec<RecentTurn> = history
        .iter()
        .rev()
        .take(MAX_RECENT_TURNS_IN_ENVELOPE)
        .rev()
        .map(|m| {
            RecentTurn::new(
                format!("turn-{}", m.id.get()),
                SenderIdentity::new(format!("author:{}", m.author), author_display(&m.author)),
                PerceiveTimestamp::from_secs(m.created_at.as_second()),
                truncate_chars(&m.text, MAX_RECENT_TURN_CHARS),
            )
        })
        .collect();

    Some(
        PerceptionEnvelope::new(
            format!("turn-{}", event.prompt_message_id.get()),
            scope,
            "room_chat",
            SenderIdentity::new(
                format!("author:{}", prompt_msg.author),
                author_display(&prompt_msg.author),
            ),
            ts,
            prompt_msg.text.clone(),
        )
        .with_recent_turns(recent_turns),
    )
}

fn build_api_envelope(
    room_num: i64,
    scope: &ScopeId,
    now_secs: i64,
    req: &PerceiveAnalyzeRequest,
) -> PerceptionEnvelope {
    let envelope_id = format!("api-{room_num}-{now_secs}-{}", req.text.len());
    let sender_name = req
        .sender_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Owner");
    let mut envelope = PerceptionEnvelope::new(
        envelope_id,
        scope.clone(),
        "api_analyze",
        SenderIdentity::new(format!("user:{sender_name}"), sender_name),
        PerceiveTimestamp::from_secs(now_secs),
        req.text.clone(),
    );
    for prop in &req.open_proposals {
        envelope = envelope.with_open_proposal(OpenProposal::new(
            prop.proposal_id.trim(),
            prop.proposer.trim(),
            prop.text.trim(),
        ));
    }
    envelope
}

fn build_analyze_response(
    decision: &opensecond_perceive::PerceptionDecision,
) -> PerceiveAnalyzeResponse {
    let accepted_claims = decision
        .fan_out
        .ground
        .raw_claims
        .iter()
        .map(|c| PerceiveClaimView {
            entity: c.entity.clone(),
            attribute: c.raw_predicate.clone(),
            value: c.value.clone(),
            polarity: c.polarity.clone(),
            evidence_quote: c.evidence_quote.clone(),
            evidence_span_start: c.evidence_span.0,
            evidence_span_end: c.evidence_span.1,
        })
        .collect();

    PerceiveAnalyzeResponse {
        decision: crate::store::decision_to_view(decision),
        accepted_claims,
        wake_category: format!("{:?}", decision.fan_out.wake.suggested_category)
            .to_ascii_lowercase(),
        model_id: decision.fan_out.provenance.model_id.clone(),
        gbnf_constrained: decision.fan_out.provenance.gbnf_constrained,
    }
}

fn apply_opt_patch(slot: &mut Option<String>, patch: Option<String>) {
    if let Some(value) = patch {
        let trimmed = value.trim();
        *slot = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
}

fn build_backend(cfg: &PerceiveConfigView) -> Result<Arc<dyn PerceiveBackend>, PerceiveOpError> {
    let timeout = Duration::from_millis(cfg.inference_timeout_ms);
    match cfg.backend {
        BackendKind::Disabled => Ok(Arc::new(DisabledBackend)),
        BackendKind::LocalLlamaCpp => {
            let endpoint = cfg.local_endpoint_url.as_deref().ok_or_else(|| {
                PerceiveOpError::BadRequest(
                    "localEndpointUrl is required when backend is local_llama_cpp".to_owned(),
                )
            })?;
            let backend = LocalLlamaCppBackend::new(
                endpoint,
                cfg.model_id.clone(),
                cfg.model_version.clone(),
                cfg.quantization.clone(),
                timeout,
            )
            .map_err(|err| PerceiveOpError::BadRequest(err.to_string()))?;
            Ok(Arc::new(backend))
        }
        BackendKind::HostedHttp => {
            let endpoint = cfg.hosted_endpoint_url.as_deref().ok_or_else(|| {
                PerceiveOpError::BadRequest(
                    "hostedEndpointUrl is required when backend is hosted_http".to_owned(),
                )
            })?;
            let backend = HostedHttpBackend::new(
                endpoint,
                cfg.api_key_env.clone(),
                cfg.model_id.clone(),
                cfg.model_version.clone(),
                timeout,
            )
            .map_err(|err| PerceiveOpError::BadRequest(err.to_string()))?;
            Ok(Arc::new(backend))
        }
    }
}

fn apply_calibration_to_engine(
    engine: &mut PerceptionEngine,
    calibration: Option<&CalibrationArtifact>,
) -> Result<(), String> {
    let Some(cal) = calibration else {
        return Ok(());
    };
    let mut snapshot = engine.export_snapshot();
    apply_calibration_to_snapshot(&mut snapshot, cal, false)?;
    *engine = PerceptionEngine::from_snapshot(snapshot).map_err(|err| err.to_string())?;
    Ok(())
}

fn build_artifact_view(rt: &PerceiveRuntimeState) -> PerceiveArtifactStatusView {
    PerceiveArtifactStatusView {
        weights_bundled: false,
        recommended_model_id: RECOMMENDED_MODEL_ID.to_owned(),
        recommended_model_version: RECOMMENDED_MODEL_VERSION.to_owned(),
        recommended_quantizations: RECOMMENDED_QUANTIZATIONS
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
        model_path: rt.config.model_path.clone(),
        expected_sha256: rt.verification.expected_sha256.clone(),
        actual_sha256: rt.verification.actual_sha256.clone(),
        size_bytes: rt.verification.size_bytes,
        verified: rt.verification.verified,
        manifest_loaded: rt.manifest_loaded,
        manifest_path: rt.manifest_path.clone(),
        manifest_sha256: rt.manifest_sha256.clone(),
        manifest_model_id: rt.manifest.as_ref().map(|m| m.model_id.clone()),
        manifest_version: rt.manifest.as_ref().map(|m| m.model_version.clone()),
        manifest_schema_version: rt.manifest.as_ref().and_then(|m| m.schema_version),
        error: rt.artifact_error.clone(),
    }
}

fn build_calibration_view(
    rt: &PerceiveRuntimeState,
    main_engine: Option<&PerceptionEngine>,
) -> PerceiveCalibrationView {
    let online_updates = main_engine.map_or(0, PerceptionEngine::feedback_count);
    let live_platt = main_engine
        .filter(|e| e.feedback_count() > 0)
        .map(PerceptionEngine::calibrator);

    if let Some(artifact) = rt.calibration.as_ref() {
        let artifact_platt = artifact.resolved_platt().unwrap_or_default();
        let (platt_slope, platt_intercept, platt_l2_reg) = match live_platt {
            Some(p) => (p.slope, p.intercept, p.l2_reg),
            None => (
                artifact_platt.slope,
                artifact_platt.intercept,
                artifact_platt.l2_reg,
            ),
        };
        let feature = artifact
            .confidence_feature
            .unwrap_or(ConfidenceFeature::DecisionComposite);
        let thresholds = artifact.to_conformal_thresholds().ok();
        return PerceiveCalibrationView {
            loaded: true,
            source: "calibration.json".to_owned(),
            calibration_path: rt.calibration_path.clone(),
            calibration_sha256: rt.calibration_sha256.clone(),
            schema_version: artifact.schema_version,
            model_id: artifact.model_id.clone(),
            model_version: artifact.model_version.clone(),
            gguf_sha256: artifact
                .gguf_sha256
                .as_deref()
                .and_then(|s| normalize_sha256_hex(s).ok()),
            tau_low: artifact.tau_low,
            tau_high: artifact.tau_high,
            target_risk_alpha: thresholds.as_ref().map_or(0.10, |t| t.target_risk_alpha),
            calibration_n: thresholds.as_ref().map_or(1, |t| t.calibration_n),
            platt_slope,
            platt_intercept,
            platt_l2_reg,
            min_mutation_margin: artifact
                .min_mutation_margin
                .unwrap_or(CascadeConfig::default().min_mutation_margin),
            confidence_feature: feature_name(feature),
            online_updates,
        };
    }

    let thresholds = ConformalThresholds::default();
    let default_platt = PlattCalibrator::default();
    let (platt_slope, platt_intercept, platt_l2_reg) = match live_platt {
        Some(p) => (p.slope, p.intercept, p.l2_reg),
        None => (
            default_platt.slope,
            default_platt.intercept,
            default_platt.l2_reg,
        ),
    };
    PerceiveCalibrationView {
        loaded: false,
        source: "bunyan-perceive-default".to_owned(),
        calibration_path: None,
        calibration_sha256: None,
        schema_version: None,
        model_id: None,
        model_version: None,
        gguf_sha256: None,
        tau_low: thresholds.tau_low,
        tau_high: thresholds.tau_high,
        target_risk_alpha: thresholds.target_risk_alpha,
        calibration_n: thresholds.calibration_n,
        platt_slope,
        platt_intercept,
        platt_l2_reg,
        min_mutation_margin: CascadeConfig::default().min_mutation_margin,
        confidence_feature: feature_name(ConfidenceFeature::DecisionComposite),
        online_updates,
    }
}

fn feature_name(feature: ConfidenceFeature) -> String {
    serde_json::to_value(feature)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "decision_composite".to_owned())
}

fn extract_turn_envelope_messages<'a>(
    recent: &'a [TurnMessageSummary],
    event: &TurnCompletedEvent,
) -> Option<(&'a TurnMessageSummary, &'a [TurnMessageSummary])> {
    if let Some(idx) = recent.iter().position(|m| m.id == event.prompt_message_id) {
        let msg = &recent[idx];
        if msg.author == "event" || msg.author == "assistant" || msg.text.trim().is_empty() {
            return None;
        }
        return Some((msg, &recent[..idx]));
    }
    let idx = recent
        .iter()
        .rposition(|m| m.author == "owner" && !m.text.trim().is_empty())?;
    Some((&recent[idx], &recent[..idx]))
}

fn author_display(author: &str) -> String {
    match author {
        "owner" => "Owner".to_owned(),
        "assistant" => "Assistant".to_owned(),
        other if other.trim().is_empty() => "Speaker".to_owned(),
        other => other.to_owned(),
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let prefix: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{prefix}…")
}

fn estimate_tokens(text: &str) -> u32 {
    let words = text.split_whitespace().count();
    let by_words = (words * 4).div_ceil(3);
    let by_chars = text.len().div_ceil(4);
    u32::try_from(by_words.max(by_chars).max(1)).unwrap_or(u32::MAX)
}

fn fit_lines_to_budget(lines: &[String], budget: u32) -> String {
    let mut kept = Vec::new();
    for line in lines {
        kept.push(line.clone());
        let candidate = kept.join("\n");
        if estimate_tokens(&candidate) > budget {
            let _ = kept.pop();
            break;
        }
    }
    if kept.len() <= 1 {
        return String::new();
    }
    kept.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: i64, author: &str, text: &str) -> TurnMessageSummary {
        TurnMessageSummary {
            id: opensecond_core::MessageId::new(id),
            room: RoomId::MAIN,
            author: author.to_owned(),
            text: text.to_owned(),
            created_at: jiff::Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn turn_envelope_skips_assistant_replies_and_truncates_recent_turns() {
        let long = "x".repeat(MAX_RECENT_TURN_CHARS + 120);
        let recent = vec![
            msg(1, "owner", &long),
            msg(2, "assistant", "agent reply mentioning `@Architect`"),
            msg(3, "owner", "follow up question"),
        ];
        let assistant_ev = TurnCompletedEvent {
            room: RoomId::MAIN,
            prompt_message_id: opensecond_core::MessageId::new(2),
            reply_message_id: None,
            outcome: TurnOutcome::Replied,
            reply_preview: None,
            tool_count: 0,
            completed_at: jiff::Timestamp::UNIX_EPOCH,
            usage: None,
            author_is_guest: false,
        };
        assert!(build_turn_envelope(&recent, &assistant_ev).is_none());

        let owner_ev = TurnCompletedEvent {
            prompt_message_id: opensecond_core::MessageId::new(3),
            ..assistant_ev
        };
        let env = build_turn_envelope(&recent, &owner_ev);
        assert!(env.is_some());
        if let Some(env) = env {
            assert_eq!(env.recent_turns.len(), 2);
            assert!(env.recent_turns[0].text.chars().count() <= MAX_RECENT_TURN_CHARS);
            assert!(env.recent_turns[0].text.ends_with('…'));
        }
    }

    #[test]
    fn observation_dedup_prevents_double_run_and_releases_on_abort() {
        let service = PerceiveService::new();
        let id = opensecond_core::MessageId::new(42);
        {
            let in_flight = service.begin_observation(id);
            assert!(in_flight.is_some());
            assert!(service.begin_observation(id).is_none());
            // Dropping without mark_completed releases in_flight.
            drop(in_flight);
        }
        let again = service.begin_observation(id);
        assert!(again.is_some());
        if let Some(mut guard) = again {
            guard.mark_completed();
        }
        assert!(service.begin_observation(id).is_none());
    }
}
