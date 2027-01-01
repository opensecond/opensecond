//! `stopTask`: legacy settings action for stopping a background task (`{ stopTask: "<id>" }`).

use serde_json::Value;

use super::{Action, ActionContext, ActionError, Body};

/// `{ stopTask: "<id>" }`: legacy background task stop action (no-op in Core).
#[derive(Clone, Copy, Debug)]
pub(super) struct StopTask;

impl Action for StopTask {
    fn key(&self) -> &'static str {
        "stopTask"
    }

    fn needs_device(&self) -> bool {
        true
    }

    fn apply(
        &self,
        _ctx: &ActionContext,
        body: &Body,
    ) -> impl Future<Output = Result<(), ActionError>> {
        if let Some(Value::String(id)) = body.get("stopTask") {
            tracing::debug!(%id, "legacy stopTask action ignored in Core");
        }
        std::future::ready(Ok(()))
    }
}
