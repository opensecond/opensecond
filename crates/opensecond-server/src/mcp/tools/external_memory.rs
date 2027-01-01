//! Space-scoped external memory MCP tools exposed over `/mcp/external`:
//!
//! - Read (`memory:read`): `memory_profile`, `memory_recall`, `memory_facts`, `memory_graph`
//! - Write (`memory:write`): `memory_remember`, `memory_forget`
//!
//! Gates 1–3 (master kill-switch, token Space allow-list + server per-Space opt-in, and scope)
//! are enforced in `ConnectionService::admit_external_memory` before any tool executes. Every
//! tool here also enforces Gate 4 (excluding sensitive, `health`, and `money` facts) and strict
//! Space isolation.

use std::collections::HashSet;

use opensecond_core::SpaceId;
use opensecond_core::memory::external::{EXTERNAL_WRITABLE_CATEGORIES, is_external_readable_fact};
use opensecond_core::memory::facts::{CATEGORIES, origin};
use opensecond_core::memory::recall::{Filter, LIMITS, base_reference, read_bound, render};
use opensecond_plugin_memory::dto::MemoryGraphQuery;
use opensecond_plugin_memory::facts::{ProjectChange, SetFact, SpaceChange};
use opensecond_plugin_memory::profile::build_prompt_profile_in_space;
use opensecond_plugin_memory::{FactError, RecallSource};
use opensecond_plugin_sdk::PluginError;
use serde::Deserialize;
use serde_json::json;

use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::connections::inbound::InboundCaller;

/// Registers the 6 Space-scoped memory tools served on `/mcp/external` (subject to Gates 1–4).
pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    use crate::plugins::tool_registry::CoreToolScope::ExternalMemory;
    reg.register_scoped(&[ExternalMemory], ExternalMemoryProfile);
    reg.register_scoped(&[ExternalMemory], ExternalMemoryRecall);
    reg.register_scoped(&[ExternalMemory], ExternalMemoryFacts);
    reg.register_scoped(&[ExternalMemory], ExternalMemoryGraph);
    reg.register_scoped(&[ExternalMemory], ExternalMemoryRemember);
    reg.register_scoped(&[ExternalMemory], ExternalMemoryForget);
}

fn require_inbound(ctx: &ToolContext) -> Result<(&InboundCaller, SpaceId), ToolError> {
    let caller = ctx
        .inbound
        .as_ref()
        .ok_or_else(|| ToolError::refused("external memory tools require an inbound caller"))?;
    let space = ctx
        .inbound_space
        .ok_or_else(|| ToolError::refused("external memory tools require an inbound space"))?;
    Ok((caller, space))
}

fn fact_error(error: FactError) -> ToolError {
    match error {
        FactError::Refused(text) => ToolError::refused(text),
        other => ToolError::failed(other),
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde's custom rules take their context by reference"
)]
fn known_category(category: &str, (): &()) -> garde::Result {
    if CATEGORIES.contains(&category) {
        Ok(())
    } else {
        Err(garde::Error::new(format!(
            "must be one of {}",
            CATEGORIES.join(", ")
        )))
    }
}

const fn default_recall_limit() -> usize {
    LIMITS.0
}

async fn resolve_read_spaces(
    ctx: &ToolContext,
    caller: &InboundCaller,
    default_space: SpaceId,
    all_spaces: bool,
    requested: &[i64],
) -> Result<Vec<SpaceId>, ToolError> {
    if !all_spaces && requested.is_empty() {
        return Ok(vec![default_space]);
    }
    let connections = ctx
        .app
        .connections()
        .ok_or_else(|| ToolError::refused("Connections service unavailable."))?;
    let settings = connections
        .external_memory_settings()
        .await
        .map_err(ToolError::failed)?;
    if !settings.external_memory_enabled {
        return Err(ToolError::refused(
            "external_memory_disabled: external memory sharing is off.",
        ));
    }
    let allowed: Vec<SpaceId> = caller
        .spaces
        .iter()
        .copied()
        .filter(|s| settings.allowed_spaces.contains(s))
        .collect();
    if requested.is_empty() {
        if allowed.is_empty() {
            return Err(ToolError::refused(
                "external_memory_space_denied: no opted-in Spaces available for this caller.",
            ));
        }
        return Ok(allowed);
    }
    let mut out = Vec::with_capacity(requested.len());
    for &raw in requested {
        let sp = SpaceId::new(raw);
        if !allowed.contains(&sp) {
            return Err(ToolError::refused(format!(
                "external_memory_space_denied: Space {raw} is not authorized and opted in for external memory."
            )));
        }
        if !out.contains(&sp) {
            out.push(sp);
        }
    }
    Ok(out)
}

/// Synthesizes the non-sensitive Space-scoped owner profile for `/mcp/external`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExternalMemoryProfile;

/// Arguments for `memory_profile`.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ExternalMemoryProfileArgs {
    /// Optional project name to include its non-sensitive slice.
    #[garde(length(min = 1, max = 200))]
    project: Option<String>,
    /// When `true`, synthesize across all caller-authorized opted-in Spaces (still excluding
    /// sensitive, `health`, and `money` facts).
    #[serde(default, rename = "allSpaces", alias = "all_spaces")]
    #[garde(skip)]
    all_spaces: bool,
    /// Optional explicit list of Space IDs to synthesize across (every ID must be authorized and
    /// opted in for external memory).
    #[serde(default)]
    #[garde(length(max = 64))]
    spaces: Vec<i64>,
}

impl Tool for ExternalMemoryProfile {
    type Args = ExternalMemoryProfileArgs;

    fn name(&self) -> &'static str {
        "memory_profile"
    }

    fn description(&self) -> &'static str {
        "Read the synthesized non-sensitive owner profile (and optional project slice) for the \
         selected opted-in Space, or across all opted-in Spaces when `allSpaces: true`. Sensitive, \
         health, and money facts are always excluded."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: ExternalMemoryProfileArgs,
    ) -> Result<ToolOutput, ToolError> {
        let (caller, space) = require_inbound(ctx)?;
        let target_spaces =
            resolve_read_spaces(ctx, caller, space, args.all_spaces, &args.spaces).await?;
        let facts = ctx
            .app
            .facts()
            .ok_or_else(|| ToolError::refused("Memory plugin is not available."))?;
        let mut safe_facts = Vec::new();
        let mut seen_ids = HashSet::new();
        for &sp in &target_spaces {
            for fact in facts
                .facts_in_space(None, Some(sp))
                .await
                .map_err(fact_error)?
                .into_iter()
                .filter(is_external_readable_fact)
            {
                if seen_ids.insert(fact.id.clone()) {
                    safe_facts.push(fact);
                }
            }
        }
        let today = ctx
            .app
            .clock()
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date()
            .to_string();
        let space_filter = (target_spaces.len() == 1).then(|| target_spaces[0].get());
        let rendered = build_prompt_profile_in_space(
            &safe_facts,
            args.project.as_deref(),
            &today,
            space_filter,
        );
        let space_ids: Vec<i64> = target_spaces.iter().map(|s| s.get()).collect();
        ToolOutput::json(&json!({
            "space": space.get(),
            "spaces": space_ids,
            "project": args.project,
            "profile": rendered.profile.body,
            "projectSlice": rendered.project_slice,
            "eligibleFacts": rendered.profile.eligible_facts,
            "estimatedTokens": rendered.profile.estimated_tokens,
        }))
    }
}

/// Lists non-sensitive Space-scoped facts for `/mcp/external`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExternalMemoryFacts;

/// Arguments for `memory_facts`.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ExternalMemoryFactsArgs {
    /// Optional category filter (`people`, `work`, `money`, `preferences`, `health`, `home`, `projects`).
    /// `health`, `money`, and sensitive facts are always excluded and return empty results.
    #[garde(inner(custom(known_category)))]
    category: Option<String>,
}

impl Tool for ExternalMemoryFacts {
    type Args = ExternalMemoryFactsArgs;

    fn name(&self) -> &'static str {
        "memory_facts"
    }

    fn description(&self) -> &'static str {
        "List non-sensitive facts visible in the selected opted-in Space. Sensitive, health, \
         and money facts are always excluded."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: ExternalMemoryFactsArgs,
    ) -> Result<ToolOutput, ToolError> {
        let (_caller, space) = require_inbound(ctx)?;
        let facts_service = ctx
            .app
            .facts()
            .ok_or_else(|| ToolError::refused("Memory plugin is not available."))?;
        let facts: Vec<_> = facts_service
            .facts_in_space(args.category.as_deref(), Some(space))
            .await
            .map_err(fact_error)?
            .into_iter()
            .filter(is_external_readable_fact)
            .map(|fact| facts_service.enrich_fact(fact))
            .collect();
        ToolOutput::json(&json!({
            "space": space.get(),
            "facts": facts,
        }))
    }
}

/// Hybrid recall search scoped to one opted-in Space, excluding sensitive facts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExternalMemoryRecall;

/// Arguments for `memory_recall`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ExternalMemoryRecallArgs {
    /// Search query.
    #[garde(length(chars, min = 2, max = 2000))]
    q: String,
    /// Maximum hits, 1 to 30 (default 8).
    #[serde(default = "default_recall_limit")]
    #[garde(range(min = 1, max = 30))]
    limit: usize,
    /// Optional recall source filter.
    #[garde(skip)]
    source: Option<RecallSource>,
    /// Only pieces at or after this ISO date or instant.
    #[garde(length(max = 64))]
    since: Option<String>,
    /// Only pieces at or before this ISO date or instant.
    #[garde(length(max = 64))]
    until: Option<String>,
    /// When `true`, search across all caller-authorized opted-in Spaces (still enforcing Gates
    /// 1–4 in every Space).
    #[serde(default, rename = "allSpaces", alias = "all_spaces")]
    #[garde(skip)]
    all_spaces: bool,
    /// Optional explicit list of Space IDs to search across (every ID must be authorized and
    /// opted in for external memory).
    #[serde(default)]
    #[garde(length(max = 64))]
    spaces: Vec<i64>,
}

impl Tool for ExternalMemoryRecall {
    type Args = ExternalMemoryRecallArgs;

    fn name(&self) -> &'static str {
        "memory_recall"
    }

    fn description(&self) -> &'static str {
        "Search memory in the selected opted-in Space (or across all opted-in Spaces when \
         `allSpaces: true`) by words and meaning. Sensitive, health, and money facts are always \
         excluded."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: ExternalMemoryRecallArgs,
    ) -> Result<ToolOutput, ToolError> {
        let (caller, space) = require_inbound(ctx)?;
        let target_spaces =
            resolve_read_spaces(ctx, caller, space, args.all_spaces, &args.spaces).await?;
        let recall = ctx
            .app
            .recall()
            .ok_or_else(|| ToolError::refused("Memory plugin is not available."))?;
        let facts_service = ctx
            .app
            .facts()
            .ok_or_else(|| ToolError::refused("Memory plugin is not available."))?;

        let mut merged_hits = Vec::new();
        let mut seen_refs = HashSet::new();
        let mut rendered_sections = Vec::new();

        for &sp in &target_spaces {
            let filter = Filter {
                source: args.source.map(|kind| kind.as_str().to_owned()),
                since: args.since.as_deref().and_then(read_bound),
                until: args.until.as_deref().and_then(read_bound),
                without_notes: false,
                room: None,
                space: Some(sp),
                exclude_sensitive_facts: true,
                after_chat_message_id: None,
                at_or_after_chat_ts: None,
                allowed_fact_category: None,
            };
            let scope = opensecond_core::memory::recall::ReadableScope::Space {
                space: sp,
                room_cutoff: None,
            };
            let mut found = recall
                .search(&args.q, args.limit, &filter, &scope)
                .await
                .map_err(ToolError::failed)?;

            // Defense-in-depth Gate 4 post-filter for fact hits in every Space.
            let safe_fact_ids: HashSet<String> = facts_service
                .facts_in_space(None, Some(sp))
                .await
                .map_err(fact_error)?
                .into_iter()
                .filter(is_external_readable_fact)
                .map(|f| f.id)
                .collect();
            found.hits.retain(|hit| {
                if hit.source != opensecond_core::memory::recall::source::FACT {
                    return true;
                }
                let base = base_reference(&hit.reference);
                !opensecond_core::memory::facts::SENSITIVE.iter().any(|cat| {
                    base.starts_with(cat) && base.as_bytes().get(cat.len()) == Some(&b'/')
                }) && safe_fact_ids.contains(base)
            });

            if !found.hits.is_empty() {
                rendered_sections.push(render(&found));
            }
            for hit in found.hits {
                if seen_refs.insert((sp.get(), hit.source.clone(), hit.reference.clone())) {
                    merged_hits.push((sp, hit));
                }
            }
        }

        merged_hits.truncate(args.limit);
        let hits: Vec<_> = merged_hits
            .iter()
            .map(|(sp, hit)| {
                json!({
                    "id": hit.id,
                    "space": sp.get(),
                    "source": hit.source,
                    "reference": hit.reference,
                    "at": hit.at.map(opensecond_core::memory::iso),
                    "title": hit.title,
                    "text": hit.text,
                    "place": hit.place,
                })
            })
            .collect();
        let space_ids: Vec<i64> = target_spaces.iter().map(|s| s.get()).collect();
        ToolOutput::json(&json!({
            "space": space.get(),
            "spaces": space_ids,
            "query": args.q,
            "hits": hits,
            "rendered": rendered_sections.join("\n\n"),
        }))
    }
}

/// Reads the Space-scoped concept graph, excluding sensitive, `health`, and `money` nodes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExternalMemoryGraph;

/// Arguments for `memory_graph`.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalMemoryGraphArgs {
    /// Optional center concept id to expand a local neighborhood around.
    #[garde(length(min = 1, max = 200))]
    concept_id: Option<String>,
    /// Maximum hop radius when `conceptId` is set (1 to 4).
    #[garde(range(min = 1, max = 4))]
    max_hops: Option<usize>,
}

impl Tool for ExternalMemoryGraph {
    type Args = ExternalMemoryGraphArgs;

    fn name(&self) -> &'static str {
        "memory_graph"
    }

    fn description(&self) -> &'static str {
        "Inspect the Space-scoped concept graph and prerequisite links for the selected opted-in \
         Space. Sensitive, health, and money nodes and edges touching them are always excluded."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: ExternalMemoryGraphArgs,
    ) -> Result<ToolOutput, ToolError> {
        let (_caller, space) = require_inbound(ctx)?;
        let facts_service = ctx
            .app
            .facts()
            .ok_or_else(|| ToolError::refused("Memory plugin is not available."))?;
        let excluded_fact_ids: HashSet<String> = facts_service
            .facts(None)
            .await
            .map_err(fact_error)?
            .into_iter()
            .filter(|fact| !is_external_readable_fact(fact))
            .map(|fact| fact.id)
            .collect();
        let graph = ctx
            .app
            .plugins()
            .service::<crate::plugins::MemoryGraphHandle>()
            .ok_or_else(|| ToolError::refused("Memory plugin is not available."))?;
        let response = graph
            .concept_graph_filtered(
                MemoryGraphQuery {
                    space_id: Some(space.get()),
                    concept_id: args.concept_id,
                    max_hops: args.max_hops,
                },
                true,
                &excluded_fact_ids,
            )
            .await
            .map_err(|err| match err {
                PluginError::ToolRefused(msg) => ToolError::refused(msg),
                other => ToolError::failed(other),
            })?;
        ToolOutput::json(&response)
    }
}

/// Saves or updates a non-sensitive fact inside the selected opted-in Space.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExternalMemoryRemember;

/// Arguments for `memory_remember`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ExternalMemoryRememberArgs {
    /// Existing fact id to update (must live in the selected Space and not be sensitive).
    #[garde(length(max = 200))]
    id: Option<String>,
    /// Non-sensitive category: `people`, `work`, `preferences`, `home`, or `projects`.
    #[garde(length(min = 1, max = 32))]
    category: String,
    /// Short fact title.
    #[garde(length(min = 1, max = 200))]
    title: String,
    /// Fact content (one or two plain sentences).
    #[garde(length(min = 1, max = 20_000))]
    text: String,
    /// Optional source note; defaults to `external:<client_id>`.
    #[garde(length(max = 500))]
    source: Option<String>,
    /// Optional project name.
    #[garde(length(max = 200))]
    project: Option<String>,
}

impl Tool for ExternalMemoryRemember {
    type Args = ExternalMemoryRememberArgs;

    fn name(&self) -> &'static str {
        "memory_remember"
    }

    fn description(&self) -> &'static str {
        "Store or update a non-sensitive fact inside the selected opted-in Space. Categories \
         `health` and `money` are not writable over /mcp/external."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: ExternalMemoryRememberArgs,
    ) -> Result<ToolOutput, ToolError> {
        let (caller, space) = require_inbound(ctx)?;
        if !EXTERNAL_WRITABLE_CATEGORIES.contains(&args.category.as_str()) {
            return Err(ToolError::refused(format!(
                "category must be one of {}",
                EXTERNAL_WRITABLE_CATEGORIES.join(", ")
            )));
        }
        let id = args.id.filter(|value| !value.is_empty());
        let facts_service = ctx
            .app
            .facts()
            .ok_or_else(|| ToolError::refused("Memory plugin is not available."))?;
        let all_facts = facts_service.facts(None).await.map_err(fact_error)?;
        if let Some(existing_id) = id.as_deref() {
            let Some(existing) = all_facts.iter().find(|f| f.id == existing_id) else {
                return Err(ToolError::refused(format!("no fact {existing_id}")));
            };
            if existing.effective_space_id() != Some(space.get())
                || !is_external_readable_fact(existing)
            {
                return Err(ToolError::refused(format!("no fact {existing_id}")));
            }
        } else {
            let needle = opensecond_core::memory::facts::plain(&args.title);
            if all_facts.iter().any(|existing| {
                existing.category == args.category
                    && existing.effective_space_id() == Some(space.get())
                    && !is_external_readable_fact(existing)
                    && opensecond_core::memory::facts::plain(&existing.title) == needle
            }) {
                return Err(ToolError::refused(
                    "a protected fact already uses that title",
                ));
            }
        }
        let project = match args.project {
            Some(name) if !name.trim().is_empty() => ProjectChange::In(name),
            _ => ProjectChange::Keep,
        };
        let source = args
            .source
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("external:{}", caller.client_id));
        let outcome = facts_service
            .set_fact_with_outcome(SetFact {
                id,
                category: args.category.clone(),
                title: args.title.clone(),
                text: args.text,
                source: Some(source),
                project,
                space: SpaceChange::In(space.get()),
                origin: Some(origin::ASSISTANT.to_owned()),
                from: Some(format!("inbound:{}", caller.client_id)),
                pending: false,
            })
            .await
            .map_err(fact_error)?;
        ToolOutput::json(&json!({
            "id": outcome.id,
            "space": space.get(),
            "category": args.category,
            "title": args.title,
            "rejectedByEntrenchment": outcome.rejected_by_entrenchment,
        }))
    }
}

/// Forgets a non-sensitive fact inside the selected opted-in Space.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExternalMemoryForget;

/// Arguments for `memory_forget`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ExternalMemoryForgetArgs {
    /// Fact id to forget (must live exclusively in the selected Space and not be sensitive).
    #[garde(length(min = 1, max = 200))]
    id: String,
}

impl Tool for ExternalMemoryForget {
    type Args = ExternalMemoryForgetArgs;

    fn name(&self) -> &'static str {
        "memory_forget"
    }

    fn description(&self) -> &'static str {
        "Forget a non-sensitive fact belonging exclusively to the selected opted-in Space."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: ExternalMemoryForgetArgs,
    ) -> Result<ToolOutput, ToolError> {
        let (_caller, space) = require_inbound(ctx)?;
        let facts_service = ctx
            .app
            .facts()
            .ok_or_else(|| ToolError::refused("Memory plugin is not available."))?;
        let all_facts = facts_service.facts(None).await.map_err(fact_error)?;
        let allowed = all_facts.iter().any(|fact| {
            fact.id == args.id
                && fact.effective_space_id() == Some(space.get())
                && is_external_readable_fact(fact)
        });
        if !allowed {
            return Err(ToolError::refused(format!("no fact {}", args.id)));
        }
        facts_service
            .drop_fact(&args.id)
            .await
            .map_err(fact_error)?;
        ToolOutput::json(&json!({
            "forgotten": args.id,
            "space": space.get(),
        }))
    }
}
