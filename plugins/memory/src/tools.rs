//! Dynamic Memory MCP tools registered in `ToolRegistry` (avoiding collisions with legacy
//! `facts`, `fact_set`, `recall`, `corrections`, etc.).

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::dto::{
    MemoryConfigUpdateRequest, MemoryCueActionRequest, MemoryGraphQuery, MemoryGroundingQuery,
    MemoryProfileQuery, MemoryRecallSearchRequest, MemoryRetentionQuery,
    MemoryRetentionReviewRequest, MemoryRevisionsQuery,
};
use crate::service::{MemoryOpError, MemoryService};

const MEMORY_TOOL_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    service: &MemoryService,
) -> Result<(), PluginError> {
    registry.register(MEMORY_TOOL_SCOPES, MemorySummaryTool(service.clone()))?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryProfilePreviewTool(service.clone()),
    )?;
    registry.register(MEMORY_TOOL_SCOPES, MemoryRecallSearchTool(service.clone()))?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryGroundingReceiptsTool(service.clone()),
    )?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryRevisionHistoryTool(service.clone()),
    )?;
    registry.register(MEMORY_TOOL_SCOPES, MemoryConceptGraphTool(service.clone()))?;
    registry.register(MEMORY_TOOL_SCOPES, MemoryDecayingTool(service.clone()))?;
    registry.register(&[ToolScope::Room], MemoryCueActionTool(service.clone()))?;
    registry.register(&[ToolScope::Room], MemoryConfigureTool(service.clone()))?;
    registry.register(
        &[ToolScope::Room],
        MemoryRetentionReviewTool(service.clone()),
    )?;
    Ok(())
}

fn map_tool_err(err: MemoryOpError) -> PluginError {
    match err {
        MemoryOpError::NotFound(msg) | MemoryOpError::BadRequest(msg) => {
            PluginError::ToolRefused(msg)
        }
        MemoryOpError::Internal(inner) => inner,
    }
}

#[derive(Debug)]
struct MemorySummaryTool(MemoryService);

impl PluginTool for MemorySummaryTool {
    type Args = NoPluginArgs;

    fn name(&self) -> &'static str {
        "memory_summary"
    }

    fn description(&self) -> &'static str {
        "Inspect Memory plugin health, facts/learning/recall counts, synthesized profile metrics, \
         active turn-context cues, and recent hook observations."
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
pub(crate) struct MemoryProfilePreviewArgs {
    /// Optional project name to include its slice.
    #[garde(length(min = 1, max = 200))]
    project: Option<String>,
    /// Optional ADR 0045 Space partition filter (defaults to calling room's Space).
    #[garde(range(min = 1))]
    space_id: Option<i64>,
    /// Whether to save a snapshot row in `plugin_memory_profile_snapshots`.
    #[garde(skip)]
    persist_snapshot: Option<bool>,
}

#[derive(Debug)]
struct MemoryProfilePreviewTool(MemoryService);

impl PluginTool for MemoryProfilePreviewTool {
    type Args = MemoryProfilePreviewArgs;

    fn name(&self) -> &'static str {
        "memory_profile_preview"
    }

    fn description(&self) -> &'static str {
        "Preview the synthesized ADR 0034 owner profile (and optional project slice) without \
         mutating facts."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let space_id = match args.space_id {
                Some(id) => Some(id),
                None => Some(self.0.room_space_of(ctx.room).await),
            };
            let profile = self
                .0
                .profile_view(MemoryProfileQuery {
                    project: args.project,
                    space_id,
                    persist_snapshot: args.persist_snapshot,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&profile)
        })
    }
}

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MemoryRecallSearchArgs {
    /// Search query across recall sources.
    #[garde(length(min = 1, max = 500))]
    query: String,
    /// Maximum hits (`1..=30`, defaults to `8`).
    #[garde(range(min = 1, max = 30))]
    limit: Option<usize>,
    /// Optional source filter (`fact`, `note`, `chat`, `task`, `voice`, `session`, `summary`).
    #[garde(length(min = 1, max = 32))]
    source: Option<String>,
    /// Optional lower date/time bound (`YYYY-MM-DD` or RFC 3339).
    #[garde(length(min = 1, max = 64))]
    since: Option<String>,
    /// Optional upper date/time bound (`YYYY-MM-DD` or RFC 3339).
    #[garde(length(min = 1, max = 64))]
    until: Option<String>,
    /// Only the chat said in this room (its id).
    #[garde(range(min = 1))]
    room_id: Option<i64>,
    /// Optional ADR 0045 Space partition filter (defaults to calling room's Space).
    #[garde(range(min = 1))]
    space_id: Option<i64>,
}

#[derive(Debug)]
struct MemoryRecallSearchTool(MemoryService);

impl PluginTool for MemoryRecallSearchTool {
    type Args = MemoryRecallSearchArgs;

    fn name(&self) -> &'static str {
        "memory_recall_search"
    }

    fn description(&self) -> &'static str {
        "Execute a structured hybrid recall search returning typed hits with trust tags and latency."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let space_id = match args.space_id {
                Some(id) => Some(id),
                None => Some(self.0.room_space_of(ctx.room).await),
            };
            let res = self
                .0
                .search_recall(MemoryRecallSearchRequest {
                    query: args.query,
                    limit: args.limit,
                    source: args.source,
                    since: args.since,
                    until: args.until,
                    without_notes: Some(ctx.worker.is_some()),
                    room_id: args.room_id,
                    space_id,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&res)
        })
    }
}

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MemoryCueActionArgs {
    /// Action: `upsert` or `delete`.
    #[garde(length(min = 1, max = 32))]
    action: String,
    /// Optional cue id (required for `delete`).
    #[garde(length(min = 1, max = 128))]
    cue_id: Option<String>,
    /// Short cue title (required for `upsert`).
    #[garde(length(min = 1, max = 200))]
    title: Option<String>,
    /// Cue body content (required for `upsert`).
    #[garde(length(min = 1, max = 4000))]
    content: Option<String>,
    /// Optional linked fact id (`category/slug`).
    #[garde(length(min = 1, max = 200))]
    fact_id: Option<String>,
    /// Optional room scope (`None` for workspace-wide).
    #[garde(range(min = 1))]
    room_id: Option<i64>,
    /// Optional ADR 0045 Space partition (`None` defaults to calling room's Space unless `shared`).
    #[garde(range(min = 1))]
    space_id: Option<i64>,
    /// When `true`, share this cue across all Spaces.
    #[garde(skip)]
    shared: Option<bool>,
    /// Priority (`1..=100`, defaults to `80`).
    #[garde(range(min = 1, max = 100))]
    priority: Option<i32>,
    /// Whether this cue is injected during `before_turn_context`.
    #[garde(skip)]
    include_in_context: Option<bool>,
}

#[derive(Debug)]
struct MemoryCueActionTool(MemoryService);

impl PluginTool for MemoryCueActionTool {
    type Args = MemoryCueActionArgs;

    fn name(&self) -> &'static str {
        "memory_cue_action"
    }

    fn description(&self) -> &'static str {
        "Upsert or delete a pinned Memory plugin cue injected on matching or room turns."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let space_id = if args.shared == Some(true) {
                None
            } else {
                match args.space_id {
                    Some(id) => Some(id),
                    None => Some(self.0.room_space_of(ctx.room).await),
                }
            };
            let summary = self
                .0
                .mutate_cue(MemoryCueActionRequest {
                    action: args.action,
                    cue_id: args.cue_id,
                    title: args.title,
                    content: args.content,
                    fact_id: args.fact_id,
                    room_id: args.room_id,
                    space_id,
                    shared: args.shared,
                    priority: args.priority,
                    include_in_context: args.include_in_context,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&summary)
        })
    }
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MemoryConfigureArgs {
    /// Enable or disable `before_turn_context` memory injection.
    #[garde(skip)]
    turn_context_enabled: Option<bool>,
    /// Enable or disable `after_turn` observation logging.
    #[garde(skip)]
    after_turn_learning_enabled: Option<bool>,
    /// Enable or disable `on_signal_event` memory signal tracking.
    #[garde(skip)]
    signal_observation_enabled: Option<bool>,
    /// Enable or disable prompt-to-fact keyword matching.
    #[garde(skip)]
    auto_match_facts: Option<bool>,
    /// Enable or disable recalling matching past conversations into turns.
    #[garde(skip)]
    auto_match_episodes: Option<bool>,
    /// Maximum token budget (`64..=1200`) for memory `before_turn_context` frames.
    #[garde(range(min = 64, max = 1200))]
    context_token_budget: Option<u32>,
}

#[derive(Debug)]
struct MemoryConfigureTool(MemoryService);

impl PluginTool for MemoryConfigureTool {
    type Args = MemoryConfigureArgs;

    fn name(&self) -> &'static str {
        "memory_configure"
    }

    fn description(&self) -> &'static str {
        "Update Memory plugin switches (turnContextEnabled, afterTurnLearningEnabled, \
         signalObservationEnabled, autoMatchFacts, autoMatchEpisodes) or contextTokenBudget."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let config = self
                .0
                .update_config(MemoryConfigUpdateRequest {
                    turn_context_enabled: args.turn_context_enabled,
                    after_turn_learning_enabled: args.after_turn_learning_enabled,
                    signal_observation_enabled: args.signal_observation_enabled,
                    auto_match_facts: args.auto_match_facts,
                    auto_match_episodes: args.auto_match_episodes,
                    context_token_budget: args.context_token_budget,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&config)
        })
    }
}

/// Arguments for `memory_grounding_receipts`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct MemoryGroundingReceiptsArgs {
    /// Optional fact identifier filter (`category/slug`).
    #[garde(length(min = 1, max = 200))]
    fact_id: Option<String>,
    /// Optional grounding status filter (`grounded`, `low_trust`, `ungrounded`, `held`, `superseded`, `contested`).
    #[garde(length(min = 1, max = 64))]
    status: Option<String>,
    /// Maximum receipts to return (`1..=200`, defaults to `50`).
    #[garde(range(min = 1, max = 200))]
    limit: Option<usize>,
}

#[derive(Debug)]
struct MemoryGroundingReceiptsTool(MemoryService);

impl PluginTool for MemoryGroundingReceiptsTool {
    type Args = MemoryGroundingReceiptsArgs;

    fn name(&self) -> &'static str {
        "memory_grounding_receipts"
    }

    fn description(&self) -> &'static str {
        "Inspect grounding provenance receipts (speaker, sourceRef, authority, groundingStatus, \
         confidence, slotKey) filtered optionally by factId or status."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let response = self
                .0
                .list_grounding(MemoryGroundingQuery {
                    fact_id: args.fact_id,
                    status: args.status,
                    limit: args.limit,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&response)
        })
    }
}

/// Arguments for `memory_revision_history`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct MemoryRevisionHistoryArgs {
    /// Optional fact identifier filter (`category/slug`).
    #[garde(length(min = 1, max = 200))]
    fact_id: Option<String>,
    /// Optional outcome filter (`expanded`, `superseded`, `contested`, `rejected_by_entrenchment`, ...).
    #[garde(length(min = 1, max = 64))]
    outcome: Option<String>,
    /// Maximum receipts to return (`1..=200`, defaults to `50`).
    #[garde(range(min = 1, max = 200))]
    limit: Option<usize>,
}

#[derive(Debug)]
struct MemoryRevisionHistoryTool(MemoryService);

impl PluginTool for MemoryRevisionHistoryTool {
    type Args = MemoryRevisionHistoryArgs;

    fn name(&self) -> &'static str {
        "memory_revision_history"
    }

    fn description(&self) -> &'static str {
        "Inspect truth-maintenance revision receipts (authority entrenchment rejections, \
         superseded_by links, and currently open belief conflicts)."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let response = self
                .0
                .list_revisions(MemoryRevisionsQuery {
                    fact_id: args.fact_id,
                    outcome: args.outcome,
                    limit: args.limit,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&response)
        })
    }
}

/// Arguments for `memory_concept_graph`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct MemoryConceptGraphArgs {
    /// Optional focal concept identifier (`category/slug` or slug) for local neighborhood lookup.
    #[garde(length(min = 1, max = 200))]
    concept_id: Option<String>,
    /// Maximum undirected hops around `conceptId` (`1..=4`, defaults to `1`).
    #[garde(range(min = 1, max = 4))]
    max_hops: Option<usize>,
    /// Optional ADR 0045 Space filter (defaults to calling room's Space).
    #[garde(range(min = 1))]
    space_id: Option<i64>,
}

#[derive(Debug)]
struct MemoryConceptGraphTool(MemoryService);

impl PluginTool for MemoryConceptGraphTool {
    type Args = MemoryConceptGraphArgs;

    fn name(&self) -> &'static str {
        "memory_concept_graph"
    }

    fn description(&self) -> &'static str {
        "Inspect Space-partitioned ConceptGraph nodes, typed edges, prerequisite readiness, \
         and FSRS-5 health for facts and concepts."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let space_id = Some(match args.space_id {
                Some(id) => id,
                None => self.0.room_space_of(ctx.room).await,
            });
            let response = self
                .0
                .concept_graph(MemoryGraphQuery {
                    space_id,
                    concept_id: args.concept_id,
                    max_hops: args.max_hops,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&response)
        })
    }
}

/// Arguments for `memory_decaying`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct MemoryDecayingArgs {
    /// Filter to items below priority-drop threshold (defaults to `true`).
    #[garde(skip)]
    below_threshold: Option<bool>,
    /// Optional FSRS-5 health filter (`new`, `solid`, `fading`, `due`).
    #[garde(length(min = 1, max = 32))]
    health: Option<String>,
    /// Maximum items returned (`1..=200`, defaults to `50`).
    #[garde(range(min = 1, max = 200))]
    limit: Option<usize>,
    /// Optional ADR 0045 Space filter (defaults to calling room's Space).
    #[garde(range(min = 1))]
    space_id: Option<i64>,
}

#[derive(Debug)]
struct MemoryDecayingTool(MemoryService);

impl PluginTool for MemoryDecayingTool {
    type Args = MemoryDecayingArgs;

    fn name(&self) -> &'static str {
        "memory_decaying"
    }

    fn description(&self) -> &'static str {
        "List decaying or below-threshold memory items sorted by urgency using live FSRS-5 \
         retrievability."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let space_id = Some(match args.space_id {
                Some(id) => id,
                None => self.0.room_space_of(ctx.room).await,
            });
            let response = self
                .0
                .list_retention(MemoryRetentionQuery {
                    space_id,
                    below_threshold: Some(args.below_threshold.unwrap_or(true)),
                    health: args.health,
                    limit: args.limit,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&response)
        })
    }
}

/// Arguments for `memory_retention_review`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct MemoryRetentionReviewArgs {
    /// Target item identifier (`category/slug` or concept id).
    #[garde(length(min = 1, max = 200))]
    item_id: String,
    /// Review outcome (`boost`, `easy`, `good`, `hard`, `again`, `ignore`).
    #[garde(length(min = 1, max = 32))]
    outcome: String,
    /// Optional updated retrievability priority-drop floor (`0.05..=0.95`).
    #[garde(range(min = 0.05, max = 0.95))]
    priority_floor: Option<f64>,
    /// Optional review note.
    #[garde(length(min = 1, max = 500))]
    note: Option<String>,
}

#[derive(Debug)]
struct MemoryRetentionReviewTool(MemoryService);

impl PluginTool for MemoryRetentionReviewTool {
    type Args = MemoryRetentionReviewArgs;

    fn name(&self) -> &'static str {
        "memory_retention_review"
    }

    fn description(&self) -> &'static str {
        "Record an FSRS-5 retention review outcome (boost, easy, good, hard, again, ignore) \
         to adjust stability and retrievability."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let space_id = Some(self.0.room_space_of(ctx.room).await);
            let response = self
                .0
                .review_retention(
                    &args.item_id,
                    MemoryRetentionReviewRequest {
                        outcome: args.outcome,
                        space_id,
                        priority_floor: args.priority_floor,
                        note: args.note,
                    },
                )
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&response)
        })
    }
}
