//! Room-scoped MCP tool `show_onboarding_card(step_id)`.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{PluginError, PluginTool, PluginToolContext, PluginToolOutput};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::service::{OnboardingCardKind, OnboardingService};

/// Arguments accepted by `show_onboarding_card`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShowOnboardingCardArgs {
    /// Step or card identifier (`connect_ai`, `connect_apps`, `first_task`, `meet_agents`,
    /// `memory`, `hosting_devices`, `phone_app`, `spaces`, `goals`, `first_steps`, or
    /// `how_tasks_work`).
    #[serde(alias = "step_id")]
    #[garde(custom(validate_step_id))]
    pub step_id: String,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde custom validator signature passes context by reference"
)]
fn validate_step_id(value: &str, _ctx: &()) -> garde::Result {
    if OnboardingCardKind::parse(value).is_some() {
        Ok(())
    } else {
        Err(garde::Error::new(
            "unknown onboarding card/step identifier; expected one of the 9 step ids, \
             'first_steps', or 'how_tasks_work'",
        ))
    }
}

/// Renders and persists a live onboarding `MessageBlock` in the current room.
#[derive(Clone, Debug)]
pub(crate) struct ShowOnboardingCardTool {
    service: OnboardingService,
}

impl ShowOnboardingCardTool {
    pub(crate) const fn new(service: OnboardingService) -> Self {
        Self { service }
    }
}

impl PluginTool for ShowOnboardingCardTool {
    type Args = ShowOnboardingCardArgs;

    fn name(&self) -> &'static str {
        "show_onboarding_card"
    }

    fn description(&self) -> &'static str {
        "Render a live interactive onboarding card (`MessageBlock`) in chat for a specific First \
         Step (`connect_ai`, `connect_apps`, `first_task`, `meet_agents`, `memory`, \
         `hosting_devices`, `phone_app`, `spaces`, `goals`), `first_steps`, or `how_tasks_work`."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let card = OnboardingCardKind::parse(&args.step_id).ok_or_else(|| {
                PluginError::ToolInvalid(format!("unknown onboarding step_id '{}'", args.step_id))
            })?;
            let block = self.service.show_card(ctx.room, card).await?;
            PluginToolOutput::json(&serde_json::json!({
                "ok": true,
                "stepId": args.step_id,
                "blockKind": block.kind(),
            }))
        })
    }
}
