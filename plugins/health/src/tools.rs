//! Dynamic Personal Health MCP tools registered in `ToolRegistry`.

use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::data_service::HealthDataService;
use crate::dto::{HealthConfigUpdateRequest, HealthSyncLogQuery};
use crate::service::{HealthOpError, HealthPluginService};

const HEALTH_READ_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    service: &HealthPluginService,
    data: &Arc<OnceLock<HealthDataService>>,
) -> Result<(), PluginError> {
    registry.register(HEALTH_READ_SCOPES, HealthTool(Arc::clone(data)))?;
    registry.register(HEALTH_READ_SCOPES, ScreenTimeTool(Arc::clone(data)))?;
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

fn week() -> u32 {
    7
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
pub(crate) struct HealthArgs {
    /// How many days, newest first.
    #[serde(default = "week")]
    #[garde(range(min = 1, max = 365))]
    #[schema(minimum = 1, maximum = 365, default = 7)]
    days: u32,
}

#[derive(Debug)]
struct HealthTool(Arc<OnceLock<HealthDataService>>);

impl PluginTool for HealthTool {
    type Args = HealthArgs;

    fn name(&self) -> &'static str {
        "health"
    }

    fn description(&self) -> &'static str {
        "The user's Health summaries from their phone, one row per day, newest first: steps, \
         active energy (kcal), exercise minutes, sleep (minutes asleep, bedtime, wake), resting \
         heart rate, HRV (ms), weight (kg), workouts. Only their own data; summaries, no raw \
         samples. notSent: why the phone last sent no days."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = self
                .0
                .get()
                .ok_or_else(|| PluginError::ToolFailed("health service not bound".to_owned()))?;
            match service
                .health_days(u64::from(args.days))
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?
            {
                Some(days) => PluginToolOutput::json(&days),
                None => Ok(PluginToolOutput::text(
                    "No Health data yet: the user turns on Health sharing in the phone app \
                     (settings sheet).",
                )),
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
pub(crate) struct ScreenTimeArgs {
    /// How many days back.
    #[serde(default = "week")]
    #[garde(range(min = 1, max = 90))]
    #[schema(minimum = 1, maximum = 90, default = 7)]
    days: u32,
}

#[derive(Debug)]
struct ScreenTimeTool(Arc<OnceLock<HealthDataService>>);

impl PluginTool for ScreenTimeTool {
    type Args = ScreenTimeArgs;

    fn name(&self) -> &'static str {
        "screen_time"
    }

    fn description(&self) -> &'static str {
        "The user's Screen Time, per day and device (phone, Mac), newest first: total minutes \
         and minutes per app (app ids like com.burbn.instagram = Instagram). From the Mac \
         helper, which reads the Mac's own usage and the phone's synced usage. Estimates, close \
         to the Screen Time app. Use it to help them see their patterns; never shame."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = self
                .0
                .get()
                .ok_or_else(|| PluginError::ToolFailed("health service not bound".to_owned()))?;
            match service
                .screentime_days(i64::from(args.days))
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?
            {
                Some(days) => PluginToolOutput::json(&days),
                None => Ok(PluginToolOutput::text(
                    "No Screen Time yet: the helper on the user's Mac sends it.",
                )),
            }
        })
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
