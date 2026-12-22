//! Microkernel `HookBus` implementations (`before_turn_context`, `after_turn`,
//! `on_task_event`, and `on_signal_event`) for `MemoryPlugin`.

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnContextHook, ContextFrame, OnSignalEventHook, OnTaskEventHook,
    PluginError, SignalEvent, TaskLifecycleEvent, TurnCompletedEvent, TurnContextInput,
};

use crate::service::MemoryService;

#[derive(Clone, Debug)]
pub(crate) struct MemoryHooks {
    service: MemoryService,
}

impl MemoryHooks {
    pub(crate) fn new(service: MemoryService) -> Self {
        Self { service }
    }
}

impl BeforeTurnContextHook for MemoryHooks {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move { Ok(self.service.before_turn_context(input).await) })
    }
}

impl AfterTurnHook for MemoryHooks {
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.after_turn(event).await })
    }
}

impl OnTaskEventHook for MemoryHooks {
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.on_task_event(event).await })
    }
}

impl OnSignalEventHook for MemoryHooks {
    fn on_signal_event<'a>(
        &'a self,
        event: &'a SignalEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.on_signal_event(event).await })
    }
}
