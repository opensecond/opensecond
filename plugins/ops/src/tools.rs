//! Room-scoped MCP tool allowing the Ops teammate inside `#ops` to transition incident reports
//! forward (`open -> investigating -> resolved`), updating both blocks atomically.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_api::ops::{OpsReportStatus, UpdateOpsReportStatusRequest};
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::OpsPluginState;
use crate::service::OpsServiceError;

const OPS_SCOPES: &[ToolScope] = &[ToolScope::Room];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    state: &OpsPluginState,
) -> Result<(), PluginError> {
    registry.register(OPS_SCOPES, UpdateOpsReportStatusTool(state.clone()))?;
    Ok(())
}

#[derive(Clone, Debug)]
struct UpdateOpsReportStatusTool(OpsPluginState);

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct UpdateOpsReportStatusArgs {
    /// Numeric incident report id shown on the `#ops` card.
    #[garde(range(min = 1))]
    report_id: i64,
    /// Target status (`"investigating"` or `"resolved"`). Forward-only.
    #[garde(length(min = 1, max = 32))]
    status: String,
    /// Optional agent or owner label picking up the incident.
    #[garde(length(max = 64))]
    picked_up_by: Option<String>,
    /// Optional one-line resolution summary (required when resolving is recommended).
    #[garde(length(max = 280))]
    resolution: Option<String>,
}

impl PluginTool for UpdateOpsReportStatusTool {
    type Args = UpdateOpsReportStatusArgs;

    fn name(&self) -> &'static str {
        "ops_report_update_status"
    }

    fn description(&self) -> &'static str {
        "Transitions a Report to Ops incident forward (open -> investigating -> resolved), \
         updating both the #ops card and the original message receipt pill atomically. \
         Callable only from the configured #ops channel."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = self
                .0
                .service()
                .ok_or_else(|| PluginError::Internal("ops service not bound".to_owned()))?;
            let target_room = service
                .resolve_ops_room_id()
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            let Some(ops_room_id) = target_room else {
                return Err(PluginError::ToolRefused(
                    "No #ops channel is configured.".to_owned(),
                ));
            };
            if ctx.room.get() != ops_room_id.get() {
                return Err(PluginError::ToolRefused(
                    "ops_report_update_status may only be called from the #ops channel.".to_owned(),
                ));
            }
            let picked_up_by = match args
                .picked_up_by
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
            {
                Some(explicit) => Some(explicit),
                None => match ctx.actor_agent_id.as_ref() {
                    Some(agent) => Some(service.resolve_agent_display_name(agent.as_str()).await),
                    None => None,
                },
            };
            let updated = service
                .update_status(
                    args.report_id,
                    UpdateOpsReportStatusRequest {
                        status: OpsReportStatus::from(args.status),
                        picked_up_by,
                        resolution: args.resolution,
                    },
                )
                .await
                .map_err(|err| match err {
                    OpsServiceError::BadRequest(msg)
                    | OpsServiceError::NotFound(msg)
                    | OpsServiceError::Forbidden(msg) => PluginError::ToolRefused(msg),
                    OpsServiceError::Conflict { message, .. }
                    | OpsServiceError::ConflictWithMismatch { message, .. } => {
                        PluginError::ToolRefused(message)
                    }
                    OpsServiceError::Internal(msg) => PluginError::ToolFailed(msg),
                })?;
            Ok(PluginToolOutput::text(format!(
                "Incident #{} updated to {}.",
                updated.report_id,
                updated.status.as_str()
            )))
        })
    }
}
