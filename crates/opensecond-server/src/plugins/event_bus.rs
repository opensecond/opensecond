//! Typed microkernel event bus (`KernelEventBus`) and `LiveHub` SSE bridge.

use std::fmt;
use std::sync::{Arc, OnceLock};

use opensecond_api::plugins::PluginLiveEvent;
use opensecond_core::Clock;
use opensecond_plugin_sdk::{
    EventPublisher, KernelEventPublisher, PluginError, PluginEvent, PluginHealth,
    PluginStateChangedEvent, RoomDeletedEvent, RunLifecycleEvent, SignalEvent, SpaceDeletedEvent,
    TaskLifecycleEvent, TurnCompletedEvent,
};
use tokio::sync::broadcast;

use crate::convert::timestamp_to_api;
use crate::services::live::LiveHub;

/// Broadcast capacity of the kernel event bus before slow subscribers lag.
const EVENT_BUS_CAPACITY: usize = 256;

/// Kernel-wide typed events broadcast across core services and plugins.
#[derive(Clone, Debug)]
pub enum KernelEvent {
    /// Post-commit task lifecycle change.
    Task(TaskLifecycleEvent),
    /// Completed assistant turn.
    TurnCompleted(TurnCompletedEvent),
    /// Inbound normalized signal.
    Signal(SignalEvent),
    /// Post-commit core run lifecycle transition.
    RunLifecycle(RunLifecycleEvent),
    /// Post-commit room deletion.
    RoomDeleted(RoomDeletedEvent),
    /// Post-commit Space deletion.
    SpaceDeleted(SpaceDeletedEvent),
    /// Plugin aggregated state slice changed.
    PluginStateChanged(PluginStateChangedEvent),
    /// Plugin health transitioned or tripped circuit breaker.
    PluginHealthChanged {
        /// Affected plugin identifier.
        plugin_id: String,
        /// Updated merged health snapshot.
        health: PluginHealth,
    },
    /// Namespaced event authored by a plugin.
    Plugin(PluginEvent),
}

/// Broadcast-backed `KernelEventBus` bridging plugin events onto `LiveHub` SSE.
#[derive(Clone, Debug)]
pub struct KernelEventBus {
    sender: broadcast::Sender<KernelEvent>,
    live: LiveHub,
    clock: Arc<dyn Clock>,
    versioner: Arc<OnceLock<crate::services::state_version::StateVersioner>>,
}

impl KernelEventBus {
    /// Creates a new `KernelEventBus` bridged to `live`.
    #[must_use]
    pub fn new(live: LiveHub, clock: Arc<dyn Clock>) -> Self {
        let (sender, _) = broadcast::channel(EVENT_BUS_CAPACITY);
        Self {
            sender,
            live,
            clock,
            versioner: Arc::default(),
        }
    }

    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) bumped on
    /// kernel and plugin events.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.versioner.set(versioner));
    }

    /// Publishes a typed [`KernelEvent`] to in-process subscribers.
    pub fn publish_kernel(&self, event: KernelEvent) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
        drop(self.sender.send(event));
    }

    /// Publishes a plugin event both in-process and as an SSE `plugin_event` (and dedicated
    /// `onboarding_changed` SSE frame for onboarding plugin readiness events) on `/api/live`.
    pub fn publish_plugin_event(&self, event: PluginEvent) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
        if event.plugin_id == opensecond_plugin_onboarding::ONBOARDING_PLUGIN_ID
            && event.topic == opensecond_api::onboarding::ONBOARDING_CHANGED_EVENT
            && let Ok(changed) = serde_json::from_value::<
                opensecond_api::onboarding::OnboardingChangedEvent,
            >(event.payload.clone())
        {
            self.live.publish_onboarding_changed(changed);
        }
        let live_event = PluginLiveEvent {
            plugin_id: event.plugin_id.clone(),
            topic: event.topic.clone(),
            payload: event.payload.clone(),
            emitted_at: timestamp_to_api(self.clock.now()),
        };
        drop(self.sender.send(KernelEvent::Plugin(event)));
        self.live.publish_plugin_event(live_event);
    }

    /// Subscribes to all [`KernelEvent`] messages emitted from this point forward.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<KernelEvent> {
        self.sender.subscribe()
    }

    /// Returns a plugin-scoped [`KernelEventPublisher`] bound to `plugin_id`.
    #[must_use]
    pub fn publisher_for(&self, plugin_id: &str) -> KernelEventPublisher {
        KernelEventPublisher::new(plugin_id, Arc::new(BusPublisher { bus: self.clone() }))
    }
}

struct BusPublisher {
    bus: KernelEventBus,
}

impl fmt::Debug for BusPublisher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BusPublisher").finish_non_exhaustive()
    }
}

impl EventPublisher for BusPublisher {
    fn publish(&self, event: PluginEvent) -> Result<(), PluginError> {
        self.bus.publish_plugin_event(event);
        Ok(())
    }
}
