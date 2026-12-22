//! Microkernel `HookBus` implementations (`before_turn_context` and `after_turn`) for
//! `PerceivePlugin`.

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnContextHook, ContextFrame, PluginError, TurnCompletedEvent,
    TurnContextInput,
};

use crate::service::PerceiveService;

#[derive(Clone, Debug)]
pub(crate) struct PerceiveHooks {
    service: PerceiveService,
}

impl PerceiveHooks {
    pub(crate) fn new(service: PerceiveService) -> Self {
        Self { service }
    }
}

impl BeforeTurnContextHook for PerceiveHooks {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move { self.service.before_turn_context(input).await })
    }
}

impl AfterTurnHook for PerceiveHooks {
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.after_turn(event).await })
    }
}
