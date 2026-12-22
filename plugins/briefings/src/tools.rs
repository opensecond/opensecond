//! Dynamic Briefings MCP tools registered in `ToolRegistry` without colliding with core tools.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::dto::{
    BriefingsConfigUpdateRequest, BriefingsDigestGenerateRequest, BriefingsPrepActionRequest,
};
use crate::service::{BriefingsOpError, BriefingsService};

const BRIEFINGS_TOOL_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    service: &BriefingsService,
) -> Result<(), PluginError> {
    registry.register(BRIEFINGS_TOOL_SCOPES, BriefingsStatusTool(service.clone()))?;
    registry.register(
        BRIEFINGS_TOOL_SCOPES,
        BriefingsGenerateDigestTool(service.clone()),
    )?;
    registry.register(
        BRIEFINGS_TOOL_SCOPES,
        BriefingsConfigureTool(service.clone()),
    )?;
    registry.register(
        BRIEFINGS_TOOL_SCOPES,
        BriefingsPrepActionTool(service.clone()),
    )?;
    Ok(())
}

fn map_tool_err(err: BriefingsOpError) -> PluginError {
    match err {
        BriefingsOpError::NotFound(msg) | BriefingsOpError::BadRequest(msg) => {
            PluginError::ToolRefused(msg)
        }
        BriefingsOpError::Internal(inner) => inner,
    }
}

#[derive(Debug)]
struct BriefingsStatusTool(BriefingsService);

impl PluginTool for BriefingsStatusTool {
    type Args = NoPluginArgs;

    fn name(&self) -> &'static str {
        "briefings_status"
    }

    fn description(&self) -> &'static str {
        "Inspect active meeting preps, nightly review state, auth report-mode digest metrics, \
         and recent briefing runs."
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

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BriefingsGenerateDigestArgs {
    /// Digest kind: `morning_brief`, `evening_wrap`, `nightly_preview`, `meeting_prep_preview`,
    /// `weekly_digest`, or `report_digest`.
    #[garde(length(min = 1, max = 64))]
    kind: String,
    /// Optional room ID override (defaults to the caller's current room).
    #[garde(range(min = 1))]
    room_id: Option<i64>,
    /// Whether to persist the generated digest run (defaults to `true`).
    #[garde(skip)]
    persist: Option<bool>,
    /// Whether to expose the digest in `before_turn_context` (defaults to `false`).
    #[garde(skip)]
    include_in_context: Option<bool>,
}

#[derive(Debug)]
struct BriefingsGenerateDigestTool(BriefingsService);

impl PluginTool for BriefingsGenerateDigestTool {
    type Args = BriefingsGenerateDigestArgs;

    fn name(&self) -> &'static str {
        "briefings_generate_digest"
    }

    fn description(&self) -> &'static str {
        "Synthesize an on-demand workspace digest (morning_brief, evening_wrap, nightly_preview, \
         meeting_prep_preview, weekly_digest, or report_digest) from live kernel readers."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let digest = self
                .0
                .generate_digest(BriefingsDigestGenerateRequest {
                    kind: args.kind,
                    room_id: Some(args.room_id.unwrap_or_else(|| ctx.room.get())),
                    persist: args.persist,
                    include_in_context: args.include_in_context,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&digest)
        })
    }
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BriefingsConfigureArgs {
    /// Enable or disable automatic meeting prep tasks.
    #[garde(skip)]
    meeting_prep_enabled: Option<bool>,
    /// Enable or disable nightly memory review orchestration.
    #[garde(skip)]
    nightly_review_enabled: Option<bool>,
    /// Enable or disable auth report-mode digest tracking.
    #[garde(skip)]
    report_digest_enabled: Option<bool>,
    /// Maximum prompt token budget (`64..=1200`) for `before_turn_context`.
    #[garde(range(min = 64, max = 1200))]
    context_token_budget: Option<u32>,
}

#[derive(Debug)]
struct BriefingsConfigureTool(BriefingsService);

impl PluginTool for BriefingsConfigureTool {
    type Args = BriefingsConfigureArgs;

    fn name(&self) -> &'static str {
        "briefings_configure"
    }

    fn description(&self) -> &'static str {
        "Update Briefings plugin switches (meetingPrepEnabled, nightlyReviewEnabled, \
         reportDigestEnabled) or its contextTokenBudget."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let config = self
                .0
                .update_config(BriefingsConfigUpdateRequest {
                    meeting_prep_enabled: args.meeting_prep_enabled,
                    nightly_review_enabled: args.nightly_review_enabled,
                    report_digest_enabled: args.report_digest_enabled,
                    context_token_budget: args.context_token_budget,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&config)
        })
    }
}

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BriefingsPrepActionArgs {
    /// Action: `create`, `complete`, or `dismiss`.
    #[garde(length(min = 1, max = 32))]
    action: String,
    /// Target prep dedup key (`<title>@<start>`) for `complete`/`dismiss`.
    #[garde(length(min = 1, max = 256))]
    dedup_key: Option<String>,
    /// Meeting title for `create`.
    #[garde(length(min = 1, max = 200))]
    meeting_title: Option<String>,
    /// Meeting start string for `create`.
    #[garde(length(min = 1, max = 128))]
    meeting_start: Option<String>,
    /// Optional location label.
    #[garde(length(max = 200))]
    location: Option<String>,
    /// Optional attendee count.
    #[garde(skip)]
    people_count: Option<u32>,
    /// Optional meeting notes.
    #[garde(length(max = 2000))]
    notes: Option<String>,
    /// Optional linked task ID.
    #[garde(range(min = 1))]
    task_id: Option<i64>,
}

#[derive(Debug)]
struct BriefingsPrepActionTool(BriefingsService);

impl PluginTool for BriefingsPrepActionTool {
    type Args = BriefingsPrepActionArgs;

    fn name(&self) -> &'static str {
        "briefings_prep_action"
    }

    fn description(&self) -> &'static str {
        "Create, complete, or dismiss a tracked meeting prep item inside the Briefings plugin."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let summary = self
                .0
                .mutate_prep(BriefingsPrepActionRequest {
                    action: args.action,
                    dedup_key: args.dedup_key,
                    meeting_title: args.meeting_title,
                    meeting_start: args.meeting_start,
                    local_time: None,
                    location: args.location,
                    people_count: args.people_count,
                    notes: args.notes,
                    task_id: args.task_id,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&summary)
        })
    }
}
