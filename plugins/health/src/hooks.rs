//! Microkernel `HookBus` implementations (`before_turn_context` and `on_task_event`)
//! for `HealthPlugin`.

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    BeforeTurnContextHook, ContextFrame, OnTaskEventHook, PluginError, TaskLifecycleEvent,
    TurnContextInput,
};

use crate::service::HealthPluginService;

#[derive(Clone, Debug)]
pub(crate) struct HealthHooks {
    service: HealthPluginService,
}

impl HealthHooks {
    pub(crate) fn new(service: HealthPluginService) -> Self {
        Self { service }
    }
}

impl BeforeTurnContextHook for HealthHooks {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move { Ok(self.service.before_turn_context_sync(input)) })
    }
}

impl OnTaskEventHook for HealthHooks {
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.service.on_task_event_sync(event);
            Ok(())
        })
    }
}
