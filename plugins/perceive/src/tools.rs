//! Dynamic Perceive MCP tools registered in `ToolRegistry`.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::dto::{PerceiveDecisionsQuery, PerceiveFeedbackRequest};
use crate::service::{PerceiveOpError, PerceiveService};

const PERCEIVE_READ_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    service: &PerceiveService,
) -> Result<(), PluginError> {
    registry.register(PERCEIVE_READ_SCOPES, PerceiveStatusTool(service.clone()))?;
    registry.register(PERCEIVE_READ_SCOPES, PerceiveRecentTool(service.clone()))?;
    registry.register(&[ToolScope::Room], PerceiveFeedbackTool(service.clone()))?;
    Ok(())
}

fn map_tool_err(err: PerceiveOpError) -> PluginError {
    match err {
        PerceiveOpError::NotFound(msg)
        | PerceiveOpError::BadRequest(msg)
        | PerceiveOpError::ServiceUnavailable(msg) => PluginError::ToolRefused(msg),
        PerceiveOpError::Internal(inner) => inner,
    }
}

#[derive(Debug)]
struct PerceiveStatusTool(PerceiveService);

impl PluginTool for PerceiveStatusTool {
    type Args = NoPluginArgs;

    fn name(&self) -> &'static str {
        "perceive_status"
    }

    fn description(&self) -> &'static str {
        "Inspect Perceive plugin backend readiness (disabled, local llama-server, or hosted), \
         calibration.json thresholds, GGUF SHA-256 verification status, and telemetry counters."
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
pub(crate) struct PerceiveRecentArgs {
    /// Optional room identifier filter (defaults to caller room when omitted).
    #[garde(range(min = 1))]
    room_id: Option<i64>,
    /// Maximum decisions to return (`1..=100`, defaults to `10`).
    #[garde(range(min = 1, max = 100))]
    limit: Option<usize>,
}

#[derive(Debug)]
struct PerceiveRecentTool(PerceiveService);

impl PluginTool for PerceiveRecentTool {
    type Args = PerceiveRecentArgs;

    fn name(&self) -> &'static str {
        "perceive_recent"
    }

    fn description(&self) -> &'static str {
        "List recent calibrated dual-track perception decisions (Track B social tone, Track A \
         dialogue act, cascade verdict, and claim gate counts)."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let resp = self
                .0
                .list_decisions(PerceiveDecisionsQuery {
                    room_id: args.room_id.or(Some(ctx.room.get())),
                    limit: Some(args.limit.unwrap_or(10)),
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&resp)
        })
    }
}

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PerceiveFeedbackArgs {
    /// Optional room identifier owning the decision (defaults to caller room).
    #[garde(range(min = 1))]
    room_id: Option<i64>,
    /// Target decision identifier (`dec:...`).
    #[garde(length(min = 1, max = 128))]
    decision_id: String,
    /// Ground-truth label (`true` if the local perception decision was accurate).
    #[garde(skip)]
    was_correct: bool,
}

#[derive(Debug)]
struct PerceiveFeedbackTool(PerceiveService);

impl PluginTool for PerceiveFeedbackTool {
    type Args = PerceiveFeedbackArgs;

    fn name(&self) -> &'static str {
        "perceive_feedback"
    }

    fn description(&self) -> &'static str {
        "Record ground-truth feedback for a Perceive decision to update online Platt calibration."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let resp = self
                .0
                .record_feedback(PerceiveFeedbackRequest {
                    room_id: args.room_id.or(Some(ctx.room.get())),
                    decision_id: args.decision_id,
                    was_correct: args.was_correct,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&resp)
        })
    }
}
