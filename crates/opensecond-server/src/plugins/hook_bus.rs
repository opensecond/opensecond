//! Typed `HookBus` implementing the 4 microkernel lifecycle hooks with timeouts, budget
//! packing, panic containment, circuit breaking, and shutdown draining.

use std::any::Any;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnCompactHook, BeforeTurnContextHook, ContextFrame, HookRegistrations,
    OnSignalEventHook, OnTaskEventHook, RoomDeletedEvent, RoomDeletedHook, RunEventHook,
    RunLifecycleEvent, SessionCompactAction, SignalEvent, SpaceDeletedEvent, SpaceDeletedHook,
    TaskLifecycleEvent, TurnCompletedEvent, TurnContextInput, WakeGateAction, WakeGateHook,
    WakeGateInput, WakePostedEvent,
};
use tokio::task::JoinSet;
use tokio_util::task::TaskTracker;

use crate::plugins::event_bus::{KernelEvent, KernelEventBus};
use crate::plugins::health::{
    DEFAULT_CIRCUIT_COOLDOWN, DEFAULT_CIRCUIT_THRESHOLD, PluginHealthTracker,
};

/// Default per-plugin timeout for `before_turn_context` (`150 ms` per `ADR 0042`).
pub const BEFORE_TURN_PER_PLUGIN_TIMEOUT: Duration = Duration::from_millis(150);

/// Default total wall-clock cap for `before_turn_context` fan-out (`250 ms` per `ADR 0042`).
pub const BEFORE_TURN_TOTAL_TIMEOUT: Duration = Duration::from_millis(250);

/// Per-plugin timeout for `wake_gate`: a gate that answers later wakes the room (fail open).
pub const WAKE_GATE_TIMEOUT: Duration = Duration::from_millis(100);

/// Configuration tuning hook timeouts and circuit-breaker thresholds.
#[derive(Clone, Debug)]
pub struct HookBusConfig {
    /// Maximum time allowed for one plugin inside `before_turn_context`.
    pub per_plugin_timeout: Duration,
    /// Total wall-clock cap across all concurrent `before_turn_context` plugins.
    pub total_context_timeout: Duration,
    /// Consecutive failures before tripping a plugin's circuit breaker.
    pub circuit_threshold: u32,
    /// Duration the circuit breaker remains open before allowing a probe.
    pub circuit_cooldown: Duration,
}

impl Default for HookBusConfig {
    fn default() -> Self {
        Self {
            per_plugin_timeout: BEFORE_TURN_PER_PLUGIN_TIMEOUT,
            total_context_timeout: BEFORE_TURN_TOTAL_TIMEOUT,
            circuit_threshold: DEFAULT_CIRCUIT_THRESHOLD,
            circuit_cooldown: DEFAULT_CIRCUIT_COOLDOWN,
        }
    }
}

struct HookEntry<T: ?Sized> {
    plugin_id: Arc<str>,
    hook: Arc<T>,
}

impl<T: ?Sized> Clone for HookEntry<T> {
    fn clone(&self) -> Self {
        Self {
            plugin_id: Arc::clone(&self.plugin_id),
            hook: Arc::clone(&self.hook),
        }
    }
}

struct SerialTail {
    prev: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

impl SerialTail {
    fn new() -> Self {
        Self {
            prev: std::sync::Mutex::new(None),
        }
    }

    fn advance(
        &self,
    ) -> (
        Option<tokio::sync::oneshot::Receiver<()>>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let prev = self
            .prev
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(rx);
        (prev, tx)
    }
}

struct OrderedHookEntry<T: ?Sized> {
    plugin_id: Arc<str>,
    hook: Arc<T>,
    tail: Arc<SerialTail>,
}

impl<T: ?Sized> Clone for OrderedHookEntry<T> {
    fn clone(&self) -> Self {
        Self {
            plugin_id: Arc::clone(&self.plugin_id),
            hook: Arc::clone(&self.hook),
            tail: Arc::clone(&self.tail),
        }
    }
}

#[derive(Default)]
struct HookSlots {
    before_turn_context: Vec<HookEntry<dyn BeforeTurnContextHook>>,
    after_turn: Vec<HookEntry<dyn AfterTurnHook>>,
    on_task_event: Vec<OrderedHookEntry<dyn OnTaskEventHook>>,
    on_signal_event: Vec<HookEntry<dyn OnSignalEventHook>>,
    wake_gate: Vec<HookEntry<dyn WakeGateHook>>,
    before_turn_compact: Vec<HookEntry<dyn BeforeTurnCompactHook>>,
    on_run_event: Vec<OrderedHookEntry<dyn RunEventHook>>,
    on_room_deleted: Vec<HookEntry<dyn RoomDeletedHook>>,
    on_space_deleted: Vec<HookEntry<dyn SpaceDeletedHook>>,
}

/// Concurrent, timeout-bounded, panic-contained lifecycle hook bus.
#[derive(Clone)]
pub struct HookBus {
    slots: Arc<RwLock<HookSlots>>,
    health: PluginHealthTracker,
    events: KernelEventBus,
    tracker: TaskTracker,
    config: HookBusConfig,
}

impl std::fmt::Debug for HookBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookBus")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl HookBus {
    /// Creates a new `HookBus` backed by `config`, `health`, and `events`.
    #[must_use]
    pub fn new(config: HookBusConfig, health: PluginHealthTracker, events: KernelEventBus) -> Self {
        Self {
            slots: Arc::default(),
            health,
            events,
            tracker: TaskTracker::new(),
            config,
        }
    }

    /// Registers validated hook implementations belonging to `plugin_id`.
    pub fn register_from(&self, plugin_id: impl Into<Arc<str>>, registrations: HookRegistrations) {
        let plugin_id: Arc<str> = plugin_id.into();
        let mut slots = self
            .slots
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for hook in registrations.before_turn_context {
            slots.before_turn_context.push(HookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
            });
        }
        for hook in registrations.after_turn {
            slots.after_turn.push(HookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
            });
        }
        for hook in registrations.on_task_event {
            slots.on_task_event.push(OrderedHookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
                tail: Arc::new(SerialTail::new()),
            });
        }
        for hook in registrations.on_signal_event {
            slots.on_signal_event.push(HookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
            });
        }
        for hook in registrations.wake_gate {
            slots.wake_gate.push(HookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
            });
        }
        for hook in registrations.before_turn_compact {
            slots.before_turn_compact.push(HookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
            });
        }
        for hook in registrations.on_run_event {
            slots.on_run_event.push(OrderedHookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
                tail: Arc::new(SerialTail::new()),
            });
        }
        for hook in registrations.on_room_deleted {
            slots.on_room_deleted.push(HookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
            });
        }
        for hook in registrations.on_space_deleted {
            slots.on_space_deleted.push(HookEntry {
                plugin_id: Arc::clone(&plugin_id),
                hook,
            });
        }
    }

    /// Removes all hook registrations belonging to `plugin_id` (used when disabling or
    /// uninstalling a dynamic plugin).
    pub fn unregister_plugin(&self, plugin_id: &str) {
        let mut slots = self
            .slots
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slots
            .before_turn_context
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
        slots
            .after_turn
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
        slots
            .on_task_event
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
        slots
            .on_signal_event
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
        slots
            .wake_gate
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
        slots
            .before_turn_compact
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
        slots
            .on_run_event
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
        slots
            .on_room_deleted
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
        slots
            .on_space_deleted
            .retain(|entry| entry.plugin_id.as_ref() != plugin_id);
    }

    /// Returns `true` when at least one `before_turn_context` hook is registered.
    #[must_use]
    pub fn has_before_turn_context_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .before_turn_context
            .is_empty()
    }

    /// Returns `true` when at least one `after_turn` hook is registered.
    #[must_use]
    pub fn has_after_turn_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .after_turn
            .is_empty()
    }

    /// Returns `true` when at least one `on_task_event` hook is registered.
    #[must_use]
    pub fn has_task_event_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .on_task_event
            .is_empty()
    }

    /// Returns `true` when at least one `wake_gate` hook is registered.
    #[must_use]
    pub fn has_wake_gate_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .wake_gate
            .is_empty()
    }

    /// Returns `true` when at least one `before_turn_compact` hook is registered.
    #[must_use]
    pub fn has_before_turn_compact_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .before_turn_compact
            .is_empty()
    }

    /// Returns `true` when at least one `on_signal_event` hook is registered.
    #[must_use]
    pub fn has_signal_event_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .on_signal_event
            .is_empty()
    }

    /// Returns `true` when at least one `on_run_event` hook is registered.
    #[must_use]
    pub fn has_run_event_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .on_run_event
            .is_empty()
    }

    /// Returns `true` when at least one `on_room_deleted` hook is registered.
    #[must_use]
    pub fn has_room_deleted_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .on_room_deleted
            .is_empty()
    }

    /// Returns `true` when at least one `on_space_deleted` hook is registered.
    #[must_use]
    pub fn has_space_deleted_hooks(&self) -> bool {
        !self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .on_space_deleted
            .is_empty()
    }

    /// Fans out `before_turn_context` across all enabled plugins concurrently, enforcing
    /// per-plugin (`150 ms`) and total (`250 ms`) caps, panic containment, deterministic
    /// `(priority DESC, source_plugin ASC, id ASC)` ordering, and `remaining_token_budget`.
    pub async fn before_turn_context(&self, input: &TurnContextInput) -> Vec<ContextFrame> {
        self.before_turn_context_with_stats(input).await.0
    }

    /// Like [`Self::before_turn_context`], also returning the number of plugins that timed out
    /// (per-plugin or total-phase cap) for passive turn timing tracepoints.
    pub async fn before_turn_context_with_stats(
        &self,
        input: &TurnContextInput,
    ) -> (Vec<ContextFrame>, u32) {
        let (frames, _, timed_out) = self
            .before_turn_context_with_attributions_and_stats(input, true)
            .await;
        (frames, timed_out)
    }

    /// Fans out `before_turn_context_with_attributions`, returning packed frames, deduplicated
    /// memory attributions (omitting `memory` plugin contributions when `!space_memory_allowed`),
    /// and timeout count.
    #[expect(
        clippy::too_many_lines,
        reason = "fans out hooks across plugins with Space/guest gating, packing, and attribution deduplication"
    )]
    pub async fn before_turn_context_with_attributions_and_stats(
        &self,
        input: &TurnContextInput,
        space_memory_allowed: bool,
    ) -> (
        Vec<ContextFrame>,
        Vec<opensecond_api::chat::MemoryAttribution>,
        u32,
    ) {
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
        {
            return (Vec::new(), Vec::new(), 0);
        }
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.before_turn_context.clone()
        };
        if entries.is_empty() {
            return (Vec::new(), Vec::new(), 0);
        }

        let per_plugin_timeout = self.config.per_plugin_timeout;
        let total_timeout = self.config.total_context_timeout;
        let mut set = JoinSet::new();
        let mut pending_plugins = std::collections::HashSet::new();
        let mut timed_out_plugins: u32 = 0;

        for entry in entries {
            if !space_memory_allowed
                && entry.plugin_id.as_ref() == opensecond_plugin_memory::MEMORY_PLUGIN_ID
            {
                continue;
            }
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            pending_plugins.insert(Arc::clone(&entry.plugin_id));
            let input_clone = input.clone();
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            set.spawn(async move {
                let inner = tokio::spawn(async move {
                    hook.before_turn_context_with_attributions(&input_clone)
                        .await
                });
                match tokio::time::timeout(per_plugin_timeout, inner).await {
                    Ok(Ok(Ok((frames, attrs)))) => (plugin_id, Ok((frames, attrs)), false),
                    Ok(Ok(Err(err))) => (plugin_id, Err(format!("hook error: {err}")), false),
                    Ok(Err(join_err)) => (
                        plugin_id,
                        Err(format!("hook panicked: {}", join_error_text(join_err))),
                        false,
                    ),
                    Err(_) => (
                        plugin_id,
                        Err("before_turn_context timed out".to_owned()),
                        true,
                    ),
                }
            });
        }

        let mut collected = Vec::new();
        let mut collected_attrs = Vec::new();
        drop(
            tokio::time::timeout(total_timeout, async {
                while let Some(res) = set.join_next().await {
                    match res {
                        Ok((plugin_id, Ok((frames, attrs)), _)) => {
                            pending_plugins.remove(plugin_id.as_ref());
                            self.health.record_success(plugin_id.as_ref());
                            collected.extend(frames);
                            collected_attrs.extend(attrs);
                        }
                        Ok((plugin_id, Err(reason), timed_out)) => {
                            pending_plugins.remove(plugin_id.as_ref());
                            if timed_out {
                                timed_out_plugins = timed_out_plugins.saturating_add(1);
                            }
                            tracing::warn!(plugin = %plugin_id, %reason, "before_turn_context hook failed");
                            self.health.record_failure(plugin_id.as_ref(), reason);
                        }
                        Err(join_err) => {
                            tracing::error!(error = %join_error_text(join_err), "before_turn_context wrapper task failed");
                        }
                    }
                }
            })
            .await,
        );

        if !pending_plugins.is_empty() {
            set.abort_all();
            timed_out_plugins = timed_out_plugins
                .saturating_add(u32::try_from(pending_plugins.len()).unwrap_or(u32::MAX));
            for plugin_id in pending_plugins {
                tracing::warn!(
                    plugin = %plugin_id,
                    "before_turn_context exceeded total phase cap"
                );
                self.health.record_failure(
                    plugin_id.as_ref(),
                    "before_turn_context exceeded total phase cap",
                );
            }
        }

        (
            pack_context_frames(collected, input.remaining_token_budget),
            collect_context_attributions(&collected_attrs),
            timed_out_plugins,
        )
    }

    /// Dispatches `after_turn` asynchronously off the critical reply path inside tracked,
    /// panic-contained Tokio tasks.
    pub fn after_turn(&self, event: TurnCompletedEvent) {
        if event.author_is_guest {
            return;
        }
        self.events
            .publish_kernel(KernelEvent::TurnCompleted(event.clone()));
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.after_turn.clone()
        };
        if entries.is_empty() {
            return;
        }
        let shared = Arc::new(event);
        for entry in entries {
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            let event = Arc::clone(&shared);
            let health = self.health.clone();
            self.tracker.spawn(async move {
                let res = tokio::spawn(async move { hook.after_turn(&event).await }).await;
                match res {
                    Ok(Ok(())) => health.record_success(plugin_id.as_ref()),
                    Ok(Err(err)) => {
                        tracing::warn!(plugin = %plugin_id, %err, "after_turn hook failed");
                        health.record_failure(plugin_id.as_ref(), err.to_string());
                    }
                    Err(join_err) => {
                        let msg = format!("after_turn panicked: {}", join_error_text(join_err));
                        tracing::error!(plugin = %plugin_id, %msg);
                        health.record_failure(plugin_id.as_ref(), msg);
                    }
                }
            });
        }
    }

    /// Dispatches a post-commit [`TaskLifecycleEvent`] asynchronously inside tracked,
    /// panic-contained Tokio tasks (never inside an open database transaction).
    pub fn on_task_event(&self, event: TaskLifecycleEvent) {
        self.events.publish_kernel(KernelEvent::Task(event.clone()));
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.on_task_event.clone()
        };
        if entries.is_empty() {
            return;
        }
        let shared = Arc::new(event);
        for entry in entries {
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            let event = Arc::clone(&shared);
            let health = self.health.clone();
            let (prev, done_tx) = entry.tail.advance();
            self.tracker.spawn(async move {
                if let Some(prev) = prev {
                    drop(prev.await);
                }
                let res = tokio::spawn(async move { hook.on_task_event(&event).await }).await;
                match res {
                    Ok(Ok(())) => health.record_success(plugin_id.as_ref()),
                    Ok(Err(err)) => {
                        tracing::warn!(plugin = %plugin_id, %err, "on_task_event hook failed");
                        health.record_failure(plugin_id.as_ref(), err.to_string());
                    }
                    Err(join_err) => {
                        let msg = format!("on_task_event panicked: {}", join_error_text(join_err));
                        tracing::error!(plugin = %plugin_id, %msg);
                        health.record_failure(plugin_id.as_ref(), msg);
                    }
                }
                drop(done_tx);
            });
        }
    }

    /// Dispatches a post-commit [`RunLifecycleEvent`] asynchronously inside tracked,
    /// FIFO-ordered, panic-contained Tokio tasks.
    pub fn on_run_event(&self, event: RunLifecycleEvent) {
        self.events
            .publish_kernel(KernelEvent::RunLifecycle(event.clone()));
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.on_run_event.clone()
        };
        if entries.is_empty() {
            return;
        }
        let shared = Arc::new(event);
        for entry in entries {
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            let event = Arc::clone(&shared);
            let health = self.health.clone();
            let (prev, done_tx) = entry.tail.advance();
            self.tracker.spawn(async move {
                if let Some(prev) = prev {
                    drop(prev.await);
                }
                let res = tokio::spawn(async move { hook.on_run_event(&event).await }).await;
                match res {
                    Ok(Ok(())) => health.record_success(plugin_id.as_ref()),
                    Ok(Err(err)) => {
                        tracing::warn!(plugin = %plugin_id, %err, "on_run_event hook failed");
                        health.record_failure(plugin_id.as_ref(), err.to_string());
                    }
                    Err(join_err) => {
                        let msg = format!("on_run_event panicked: {}", join_error_text(join_err));
                        tracing::error!(plugin = %plugin_id, %msg);
                        health.record_failure(plugin_id.as_ref(), msg);
                    }
                }
                drop(done_tx);
            });
        }
    }

    /// Dispatches a post-commit [`RoomDeletedEvent`] asynchronously inside tracked,
    /// panic-contained Tokio tasks.
    pub fn on_room_deleted(&self, event: RoomDeletedEvent) {
        self.events
            .publish_kernel(KernelEvent::RoomDeleted(event.clone()));
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.on_room_deleted.clone()
        };
        if entries.is_empty() {
            return;
        }
        let shared = Arc::new(event);
        for entry in entries {
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            let event = Arc::clone(&shared);
            let health = self.health.clone();
            self.tracker.spawn(async move {
                let res = tokio::spawn(async move { hook.on_room_deleted(&event).await }).await;
                match res {
                    Ok(Ok(())) => health.record_success(plugin_id.as_ref()),
                    Ok(Err(err)) => {
                        tracing::warn!(plugin = %plugin_id, %err, "on_room_deleted hook failed");
                        health.record_failure(plugin_id.as_ref(), err.to_string());
                    }
                    Err(join_err) => {
                        let msg =
                            format!("on_room_deleted panicked: {}", join_error_text(join_err));
                        tracing::error!(plugin = %plugin_id, %msg);
                        health.record_failure(plugin_id.as_ref(), msg);
                    }
                }
            });
        }
    }

    /// Dispatches a post-commit [`SpaceDeletedEvent`] asynchronously inside tracked,
    /// panic-contained Tokio tasks.
    pub fn on_space_deleted(&self, event: SpaceDeletedEvent) {
        self.events
            .publish_kernel(KernelEvent::SpaceDeleted(event.clone()));
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.on_space_deleted.clone()
        };
        if entries.is_empty() {
            return;
        }
        let shared = Arc::new(event);
        for entry in entries {
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            let event = Arc::clone(&shared);
            let health = self.health.clone();
            self.tracker.spawn(async move {
                let res = tokio::spawn(async move { hook.on_space_deleted(&event).await }).await;
                match res {
                    Ok(Ok(())) => health.record_success(plugin_id.as_ref()),
                    Ok(Err(err)) => {
                        tracing::warn!(plugin = %plugin_id, %err, "on_space_deleted hook failed");
                        health.record_failure(plugin_id.as_ref(), err.to_string());
                    }
                    Err(join_err) => {
                        let msg =
                            format!("on_space_deleted panicked: {}", join_error_text(join_err));
                        tracing::error!(plugin = %plugin_id, %msg);
                        health.record_failure(plugin_id.as_ref(), msg);
                    }
                }
            });
        }
    }

    /// Dispatches an inbound [`SignalEvent`] inside tracked, panic-contained Tokio tasks.
    pub fn on_signal_event(&self, event: SignalEvent) {
        self.events
            .publish_kernel(KernelEvent::Signal(event.clone()));
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.on_signal_event.clone()
        };
        if entries.is_empty() {
            return;
        }
        let shared = Arc::new(event);
        for entry in entries {
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            let event = Arc::clone(&shared);
            let health = self.health.clone();
            self.tracker.spawn(async move {
                let res = tokio::spawn(async move { hook.on_signal_event(&event).await }).await;
                match res {
                    Ok(Ok(())) => health.record_success(plugin_id.as_ref()),
                    Ok(Err(err)) => {
                        tracing::warn!(plugin = %plugin_id, %err, "on_signal_event hook failed");
                        health.record_failure(plugin_id.as_ref(), err.to_string());
                    }
                    Err(join_err) => {
                        let msg =
                            format!("on_signal_event panicked: {}", join_error_text(join_err));
                        tracing::error!(plugin = %plugin_id, %msg);
                        health.record_failure(plugin_id.as_ref(), msg);
                    }
                }
            });
        }
    }

    /// Asks every `wake_gate` hook what to do with a room's due batch, each within
    /// [`WAKE_GATE_TIMEOUT`], and fails open: no gate, an error, a panic or a late answer means
    /// [`WakeGateAction::Wake`]. Several gates: any wake wakes, else any ask asks, else the
    /// events wait until the earliest hold ends.
    pub async fn wake_gate(&self, input: &WakeGateInput) -> WakeGateAction {
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.wake_gate.clone()
        };
        let mut set = JoinSet::new();
        for entry in entries {
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            let input = input.clone();
            set.spawn(async move {
                let hook = Arc::clone(&entry.hook);
                let inner = tokio::spawn(async move { hook.wake_gate(&input).await });
                let answer = match tokio::time::timeout(WAKE_GATE_TIMEOUT, inner).await {
                    Ok(Ok(Ok(action))) => Ok(action),
                    Ok(Ok(Err(err))) => Err(format!("wake_gate failed: {err}")),
                    Ok(Err(join_err)) => {
                        Err(format!("wake_gate panicked: {}", join_error_text(join_err)))
                    }
                    Err(_) => Err("wake_gate timed out".to_owned()),
                };
                (entry.plugin_id, answer)
            });
        }
        let mut answers = Vec::new();
        while let Some(joined) = set.join_next().await {
            let action = match joined {
                Ok((plugin_id, Ok(action))) => {
                    self.health.record_success(plugin_id.as_ref());
                    action
                }
                Ok((plugin_id, Err(reason))) => {
                    tracing::warn!(plugin = %plugin_id, %reason, "wake gate failed open");
                    self.health.record_failure(plugin_id.as_ref(), reason);
                    WakeGateAction::Wake
                }
                Err(join_err) => {
                    tracing::error!(error = %join_error_text(join_err), "wake_gate wrapper task failed");
                    WakeGateAction::Wake
                }
            };
            answers.push(action);
        }
        combine_wake_gates(&answers)
    }

    /// Asks every `before_turn_compact` hook whether this turn should keep resuming or start a
    /// fresh session from a compiled checkpoint, bounded by `per_plugin_timeout` (`150 ms`).
    ///
    /// Fails open to [`SessionCompactAction::Keep`] on any error, panic, or timeout.
    pub async fn before_turn_compact(&self, input: &TurnContextInput) -> SessionCompactAction {
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
        {
            return SessionCompactAction::Keep;
        }
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.before_turn_compact.clone()
        };
        if entries.is_empty() {
            return SessionCompactAction::Keep;
        }
        let timeout = self.config.per_plugin_timeout;
        for entry in entries {
            if self.health.is_circuit_open(entry.plugin_id.as_ref()) {
                continue;
            }
            let input_clone = input.clone();
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            let inner = tokio::spawn(async move { hook.before_turn_compact(&input_clone).await });
            match tokio::time::timeout(timeout, inner).await {
                Ok(Ok(Ok(action))) => {
                    self.health.record_success(plugin_id.as_ref());
                    if matches!(
                        &action,
                        SessionCompactAction::FreshSession { checkpoint } if !checkpoint.trim().is_empty()
                    ) {
                        return action;
                    }
                }
                Ok(Ok(Err(err))) => {
                    let reason = format!("before_turn_compact failed: {err}");
                    tracing::warn!(plugin = %plugin_id, %reason, "before_turn_compact hook failed open");
                    self.health.record_failure(plugin_id.as_ref(), reason);
                }
                Ok(Err(join_err)) => {
                    let reason = format!(
                        "before_turn_compact panicked: {}",
                        join_error_text(join_err)
                    );
                    tracing::error!(plugin = %plugin_id, %reason, "before_turn_compact hook panicked");
                    self.health.record_failure(plugin_id.as_ref(), reason);
                }
                Err(_) => {
                    let reason = "before_turn_compact timed out".to_owned();
                    tracing::warn!(plugin = %plugin_id, %reason, "before_turn_compact hook failed open");
                    self.health.record_failure(plugin_id.as_ref(), reason);
                }
            }
        }
        SessionCompactAction::Keep
    }

    /// Tells every `wake_gate` hook that a room woke, inside tracked, panic-contained tasks.
    pub fn wake_posted(&self, event: WakePostedEvent) {
        let entries = {
            let slots = self
                .slots
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.wake_gate.clone()
        };
        if entries.is_empty() {
            return;
        }
        let shared = Arc::new(event);
        for entry in entries {
            let plugin_id = Arc::clone(&entry.plugin_id);
            let hook = Arc::clone(&entry.hook);
            let event = Arc::clone(&shared);
            let health = self.health.clone();
            self.tracker.spawn(async move {
                let res = tokio::spawn(async move { hook.wake_posted(&event).await }).await;
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        tracing::warn!(plugin = %plugin_id, %err, "wake_posted hook failed");
                        health.record_failure(plugin_id.as_ref(), err.to_string());
                    }
                    Err(join_err) => {
                        let msg = format!("wake_posted panicked: {}", join_error_text(join_err));
                        tracing::error!(plugin = %plugin_id, %msg);
                        health.record_failure(plugin_id.as_ref(), msg);
                    }
                }
            });
        }
    }

    /// Closes the hook task tracker and waits up to `grace` for active background hooks to finish.
    pub async fn drain(&self, grace: Duration) {
        self.tracker.close();
        if tokio::time::timeout(grace, self.tracker.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                ?grace,
                "plugin hook tasks did not finish before drain grace"
            );
        }
    }
}

/// Several gates' answers as one: none or any wake wakes, else any ask asks, else the events
/// wait until the earliest hold ends.
#[must_use]
pub fn combine_wake_gates(answers: &[WakeGateAction]) -> WakeGateAction {
    if answers.is_empty() || answers.contains(&WakeGateAction::Wake) {
        return WakeGateAction::Wake;
    }
    if answers.contains(&WakeGateAction::Ask) {
        return WakeGateAction::Ask;
    }
    answers
        .iter()
        .filter_map(|answer| match answer {
            WakeGateAction::Hold { until } => Some(*until),
            WakeGateAction::Wake | WakeGateAction::Ask => None,
        })
        .min()
        .map_or(WakeGateAction::Wake, |until| WakeGateAction::Hold { until })
}

/// Deterministically orders frames by `(priority DESC, source_plugin ASC, id ASC)` and packs
/// those fitting within `budget` tokens.
#[must_use]
pub fn pack_context_frames(mut frames: Vec<ContextFrame>, budget: u32) -> Vec<ContextFrame> {
    frames.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.source_plugin.cmp(&b.source_plugin))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut used = 0_u32;
    let mut packed = Vec::new();
    for frame in frames {
        if frame.content.trim().is_empty() {
            continue;
        }
        let Some(next_used) = used.checked_add(frame.estimated_tokens) else {
            continue;
        };
        if next_used > budget {
            continue;
        }
        used = next_used;
        packed.push(frame);
    }
    packed
}

/// Maximum number of deduplicated [`opensecond_api::chat::MemoryAttribution`] entries surfaced
/// per turn.
pub const MAX_TURN_ATTRIBUTIONS: usize = 5;

/// Deduplicates [`opensecond_api::chat::MemoryAttribution`] entries keyed by
/// `(room_id, label, memory_id)`, skips blank labels, and caps at [`MAX_TURN_ATTRIBUTIONS`].
#[must_use]
pub fn collect_context_attributions(
    attributions: &[opensecond_api::chat::MemoryAttribution],
) -> Vec<opensecond_api::chat::MemoryAttribution> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for attr in attributions {
        let label = attr.label.trim();
        if label.is_empty() {
            continue;
        }
        let key = (
            attr.room_id.map(opensecond_api::ids::RoomId::get),
            label.to_owned(),
            attr.memory_id.clone(),
        );
        if seen.insert(key) {
            out.push(attr.clone());
            if out.len() >= MAX_TURN_ATTRIBUTIONS {
                return out;
            }
        }
    }
    out
}

/// Formats packed [`ContextFrame`] items into bounded prompt context text.
#[must_use]
pub fn format_context_frames(frames: &[ContextFrame]) -> String {
    if frames.is_empty() {
        return String::new();
    }
    let mut out = String::from("[Plugin Context]");
    for frame in frames {
        out.push_str("\n- (");
        out.push_str(frame.source_plugin.as_ref());
        out.push(':');
        out.push_str(&frame.id);
        out.push_str(") ");
        out.push_str(frame.content.trim());
    }
    out
}

fn join_error_text(err: tokio::task::JoinError) -> String {
    if let Ok(panic_payload) = err.try_into_panic() {
        panic_text(&*panic_payload)
    } else {
        "task cancelled".to_owned()
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

impl opensecond_server_tasks::tasks::TaskHooksPort for HookBus {
    fn on_task_event(&self, event: TaskLifecycleEvent) {
        Self::on_task_event(self, event);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use futures_util::future::BoxFuture;
    use jiff::Timestamp;
    use opensecond_core::SystemClock;
    use opensecond_core::task::TaskId;
    use opensecond_plugin_sdk::{
        HookRegistrations, OnTaskEventHook, PluginError, TaskLifecycleKind,
    };

    use super::*;
    use crate::services::live::LiveHub;

    #[derive(Debug)]
    struct SlowFirstTaskHook {
        seen: Arc<Mutex<Vec<i64>>>,
    }

    impl OnTaskEventHook for SlowFirstTaskHook {
        fn on_task_event<'a>(
            &'a self,
            event: &'a TaskLifecycleEvent,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async move {
                if event.task_id.get() == 1 {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
                self.seen
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(event.task_id.get());
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn task_events_for_one_plugin_run_in_fifo_order() {
        let clock: Arc<dyn opensecond_core::Clock> = Arc::new(SystemClock);
        let events = KernelEventBus::new(LiveHub::default(), Arc::clone(&clock));
        let config = HookBusConfig::default();
        let health = PluginHealthTracker::new(
            config.circuit_threshold,
            config.circuit_cooldown,
            clock,
            events.clone(),
        );
        let bus = HookBus::new(config, health, events);

        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut regs = HookRegistrations::default();
        regs.on_task_event.push(Arc::new(SlowFirstTaskHook {
            seen: Arc::clone(&seen),
        }));
        bus.register_from("focus", regs);

        for id in [1, 2, 3] {
            bus.on_task_event(TaskLifecycleEvent {
                task_id: TaskId::new(id),
                kind: TaskLifecycleKind::Created,
                status: None,
                previous_status: None,
                title: None,
                summary: None,
                occurred_at: Timestamp::now(),
            });
        }
        bus.drain(Duration::from_secs(2)).await;

        assert_eq!(
            *seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn collect_context_attributions_deduplicates_and_caps() {
        let make = |room_id: Option<i64>, label: &str, memory_id: Option<&str>| {
            opensecond_api::chat::MemoryAttribution {
                room_id: room_id.map(opensecond_api::ids::RoomId::new),
                label: label.to_owned(),
                memory_id: memory_id.map(str::to_owned),
                snippet: None,
            }
        };
        let raw = vec![
            make(Some(1), "Main", Some("m1")),
            make(Some(1), "Main", Some("m1")),
            make(Some(2), "  ", Some("blank")),
            make(Some(2), "Design", Some("m2")),
            make(Some(3), "API", Some("m3")),
            make(Some(4), "Infra", Some("m4")),
            make(Some(5), "Mobile", Some("m5")),
            make(Some(6), "Desktop", Some("m6")),
        ];
        let attrs = collect_context_attributions(&raw);
        assert_eq!(attrs.len(), MAX_TURN_ATTRIBUTIONS);
        let labels: Vec<&str> = attrs.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, vec!["Main", "Design", "API", "Infra", "Mobile"]);
    }
}
