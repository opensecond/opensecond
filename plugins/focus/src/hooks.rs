//! Microkernel `HookBus` implementations (`before_turn_context`, `after_turn`,
//! `on_task_event`, and `on_signal_event`) for `FocusPlugin`.

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnContextHook, ContextFrame, OnSignalEventHook, OnTaskEventHook,
    PluginError, SignalEvent, TaskLifecycleEvent, TurnCompletedEvent, TurnContextInput,
};

use crate::service::FocusService;

#[derive(Clone, Debug)]
pub(crate) struct FocusHooks {
    service: FocusService,
}

impl FocusHooks {
    pub(crate) fn new(service: FocusService) -> Self {
        Self { service }
    }
}

impl BeforeTurnContextHook for FocusHooks {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move { self.service.before_turn_context(input).await })
    }
}

impl AfterTurnHook for FocusHooks {
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            if matches!(
                event.outcome,
                opensecond_plugin_sdk::TurnOutcome::Stopped
                    | opensecond_plugin_sdk::TurnOutcome::Failed
            ) {
                return Ok(());
            }
            self.service.after_turn(event).await
        })
    }
}

impl OnTaskEventHook for FocusHooks {
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.on_task_event(event).await })
    }
}

impl OnSignalEventHook for FocusHooks {
    fn on_signal_event<'a>(
        &'a self,
        event: &'a SignalEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.on_signal_event(event).await })
    }
}
