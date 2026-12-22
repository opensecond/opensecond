//! Microkernel `HookBus` implementations (`before_turn_context`, `on_task_event`, and
//! `on_signal_event`) for `BriefingsPlugin`.

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    BeforeTurnContextHook, ContextFrame, OnSignalEventHook, OnTaskEventHook, PluginError,
    SignalEvent, TaskLifecycleEvent, TurnContextInput,
};

use crate::service::BriefingsService;

#[derive(Clone, Debug)]
pub(crate) struct BriefingsHooks {
    service: BriefingsService,
}

impl BriefingsHooks {
    pub(crate) fn new(service: BriefingsService) -> Self {
        Self { service }
    }
}

impl BeforeTurnContextHook for BriefingsHooks {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move { self.service.before_turn_context(input).await })
    }
}

impl OnTaskEventHook for BriefingsHooks {
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.on_task_event(event).await })
    }
}

impl OnSignalEventHook for BriefingsHooks {
    fn on_signal_event<'a>(
        &'a self,
        event: &'a SignalEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.on_signal_event(event).await })
    }
}
