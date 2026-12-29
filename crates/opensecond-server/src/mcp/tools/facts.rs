//! `context`: the assistant's running awareness (fact/person tools moved to `opensecond-plugin-memory`).

use super::{NoArgs, Tool, ToolContext, ToolError, ToolOutput};

/// The assistant's running awareness.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Context;

impl Tool for Context {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "context"
    }

    fn description(&self) -> &'static str {
        "Your running awareness, kept by you: open loops (who waits on the user, their \
         promises, deadlines) with ids, recent notes, and when it last looked; maybeAnswered \
         on loops the user wrote in since, stale on quiet ones. Also your routines and quiet \
         hours."
    }

    async fn call(&self, ctx: &ToolContext, _args: NoArgs) -> Result<ToolOutput, ToolError> {
        let context = ctx
            .app
            .context()
            .context()
            .await
            .map_err(ToolError::failed)?;
        ToolOutput::json(&context)
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    reg.register_room_eager(Context, &[]);
}
