//! Dynamic Personal Health MCP tools registered in `ToolRegistry` (avoiding collisions
//! with legacy `health` and `screen_time`).

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::dto::{HealthConfigUpdateRequest, HealthSyncLogQuery};
use crate::service::{HealthOpError, HealthPluginService};

const HEALTH_READ_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    service: &HealthPluginService,
) -> Result<(), PluginError> {
    registry.register(HEALTH_READ_SCOPES, HealthPluginSummaryTool(service.clone()))?;
    registry.register(HEALTH_READ_SCOPES, HealthSyncLogTool(service.clone()))?;
    registry.register(
        &[ToolScope::Room],
        HealthPluginConfigureTool(service.clone()),
    )?;
    Ok(())
}

fn map_tool_err(err: HealthOpError) -> PluginError {
    match err {
        HealthOpError::BadRequest(msg) => PluginError::ToolRefused(msg),
        HealthOpError::Internal(inner) => inner,
    }
}

#[derive(Debug)]
struct HealthPluginSummaryTool(HealthPluginService);

impl PluginTool for HealthPluginSummaryTool {
    type Args = NoPluginArgs;

    fn name(&self) -> &'static str {
        "health_plugin_summary"
    }

    fn description(&self) -> &'static str {
        "Inspect Personal Health plugin status, today's steps/exercise snapshot, sync \
         timestamps, walk-task closure policy, and recent sync events."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        _args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let summary = self.0.summary().await.map_err(map_tool_err)?;
            PluginToolOutput::json(&summary)
        })
    }
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HealthSyncLogArgs {
    /// Maximum number of sync and closure entries (`1..=100`, defaults to `20`).
    #[garde(range(min = 1, max = 100))]
    limit: Option<usize>,
}

#[derive(Debug)]
struct HealthSyncLogTool(HealthPluginService);

impl PluginTool for HealthSyncLogTool {
    type Args = HealthSyncLogArgs;

    fn name(&self) -> &'static str {
        "health_sync_log"
    }

    fn description(&self) -> &'static str {
        "List recent Apple Health / Screen Time sync arrivals and automatic walk-task closures."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let res = self
                .0
                .list_sync_log(HealthSyncLogQuery { limit: args.limit })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&res)
        })
    }
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HealthPluginConfigureArgs {
    /// Enable or disable health context injection on health-related turns.
    #[garde(skip)]
    turn_context_enabled: Option<bool>,
    /// Enable or disable automatic walk task closure/logging on upload.
    #[garde(skip)]
    auto_close_walk_tasks: Option<bool>,
    /// Daily steps target (`500..=100_000`).
    #[garde(range(min = 500.0, max = 100_000.0))]
    steps_target: Option<f64>,
    /// Minimum walk/exercise duration in minutes (`5..=240`).
    #[garde(range(min = 5.0, max = 240.0))]
    min_walk_minutes: Option<f64>,
}

#[derive(Debug)]
struct HealthPluginConfigureTool(HealthPluginService);

impl PluginTool for HealthPluginConfigureTool {
    type Args = HealthPluginConfigureArgs;

    fn name(&self) -> &'static str {
        "health_plugin_configure"
    }

    fn description(&self) -> &'static str {
        "Update Personal Health plugin switches (turnContextEnabled, autoCloseWalkTasks) or \
         thresholds (stepsTarget, minWalkMinutes)."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let cfg = self
                .0
                .update_config(HealthConfigUpdateRequest {
                    turn_context_enabled: args.turn_context_enabled,
                    auto_close_walk_tasks: args.auto_close_walk_tasks,
                    steps_target: args.steps_target,
                    min_walk_minutes: args.min_walk_minutes,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&cfg)
        })
    }
}
