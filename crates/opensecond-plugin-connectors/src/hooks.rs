//! Microkernel `HookBus` implementation (`before_turn_context`) for `JisrPlugin`.

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{BeforeTurnContextHook, ContextFrame, PluginError, TurnContextInput};

use crate::service::JisrService;

#[derive(Clone, Debug)]
pub(crate) struct JisrHooks {
    service: JisrService,
}

impl JisrHooks {
    pub(crate) fn new(service: JisrService) -> Self {
        Self { service }
    }
}

impl BeforeTurnContextHook for JisrHooks {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move { Ok(self.service.before_turn_context(input)) })
    }
}
