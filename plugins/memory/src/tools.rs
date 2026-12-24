//! Dynamic Memory MCP tools registered in `ToolRegistry`.

use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_core::RoomId;
use opensecond_core::memory::facts::{CATEGORIES, origin};
use opensecond_core::memory::learning::{TRIAL_DAYS, TrialJudge};
use opensecond_core::memory::recall::{Filter, LIMITS, ReadableScope, read_bound, render};
use opensecond_core::memory::{iso, wire};
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use serde_json::json;
use utoipa::ToSchema;

use crate::MemoryRuntime;
use crate::dto::{
    MemoryConfigUpdateRequest, MemoryCueActionRequest, MemoryGraphQuery, MemoryGroundingQuery,
    MemoryProfileQuery, MemoryRecallSearchRequest, MemoryRetentionQuery,
    MemoryRetentionReviewRequest, MemoryRevisionsQuery,
};
use crate::fact_service::FactError;
use crate::facts::{FactWriteDisposition, ProjectChange, SetFact, SetPerson, SpaceChange};
use crate::learning::LogCorrection;
use crate::service::{MemoryOpError, MemoryService};

const MEMORY_TOOL_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker];
const MEMORY_READ_FAMILY_SCOPES: &[ToolScope] =
    &[ToolScope::Room, ToolScope::Worker, ToolScope::Family];
const MEMORY_WRITE_FAMILY_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Family];

/// The kinds of piece a `recall` search can keep to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecallSource {
    /// Agent sessions' turns (and their summaries).
    Session,
    /// Agent sessions' compaction summaries.
    Summary,
    /// The chat with the assistant.
    Chat,
    /// Tasks and their history.
    Task,
    /// Facts.
    Fact,
    /// Voice notes people sent.
    Voice,
    /// The quick notes and the diary.
    Note,
}

impl RecallSource {
    /// Wire name for this recall source.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Summary => "summary",
            Self::Chat => "chat",
            Self::Task => "task",
            Self::Fact => "fact",
            Self::Voice => "voice",
            Self::Note => "note",
        }
    }
}

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    service: &MemoryService,
    runtime: &Arc<OnceLock<MemoryRuntime>>,
) -> Result<(), PluginError> {
    registry.register(MEMORY_READ_FAMILY_SCOPES, FactsTool(Arc::clone(runtime)))?;
    registry.register(MEMORY_WRITE_FAMILY_SCOPES, FactSetTool(Arc::clone(runtime)))?;
    registry.register(
        MEMORY_WRITE_FAMILY_SCOPES,
        FactDropTool(Arc::clone(runtime)),
    )?;
    registry.register(&[ToolScope::Room], FactConfirmTool(Arc::clone(runtime)))?;
    registry.register(&[ToolScope::Room], PersonSetTool(Arc::clone(runtime)))?;
    registry.register(MEMORY_READ_FAMILY_SCOPES, RecallTool(Arc::clone(runtime)))?;
    registry.register(&[ToolScope::Room], CorrectionLogTool(Arc::clone(runtime)))?;
    registry.register(MEMORY_TOOL_SCOPES, CorrectionsTool(Arc::clone(runtime)))?;
    registry.register(MEMORY_TOOL_SCOPES, ChatLogTool(Arc::clone(runtime)))?;
    registry.register(&[ToolScope::Room], LessonSetTool(Arc::clone(runtime)))?;
    registry.register(
        &[ToolScope::Room],
        CorrectionTriageTool(Arc::clone(runtime)),
    )?;
    registry.register(&[ToolScope::Room], LessonDropTool(Arc::clone(runtime)))?;
    registry.register(&[ToolScope::Room], TrialDropTool(Arc::clone(runtime)))?;

    registry.register(
        MEMORY_TOOL_SCOPES,
        MemorySummaryTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryProfilePreviewTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryRecallSearchTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryGroundingReceiptsTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryRevisionHistoryTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryConceptGraphTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        MEMORY_TOOL_SCOPES,
        MemoryDecayingTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        &[ToolScope::Room],
        MemoryCueActionTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        &[ToolScope::Room],
        MemoryConfigureTool(service.clone(), Arc::clone(runtime)),
    )?;
    registry.register(
        &[ToolScope::Room],
        MemoryRetentionReviewTool(service.clone(), Arc::clone(runtime)),
    )?;
    Ok(())
}

fn require_runtime(runtime: &OnceLock<MemoryRuntime>) -> Result<&MemoryRuntime, PluginError> {
    runtime
        .get()
        .ok_or_else(|| PluginError::ToolFailed("memory runtime not bound".to_owned()))
}

async fn readable_scope_for(
    runtime: &OnceLock<MemoryRuntime>,
    ctx: &PluginToolContext,
) -> Result<ReadableScope, PluginError> {
    let rt = require_runtime(runtime)?;
    let scope = rt
        .tool_host
        .readable_scope(ctx.room, ctx.actor_agent_id.as_ref())
        .await;
    if scope.is_denied() {
        return Err(PluginError::ToolRefused(
            "membership revoked or access denied for this room".to_owned(),
        ));
    }
    Ok(scope)
}

async fn require_non_guest_space(
    runtime: &OnceLock<MemoryRuntime>,
    ctx: &PluginToolContext,
) -> Result<opensecond_core::SpaceId, PluginError> {
    match readable_scope_for(runtime, ctx).await? {
        ReadableScope::Space { space, .. } => Ok(space),
        ReadableScope::GuestRoom { .. } => Err(PluginError::ToolRefused(
            "cross-space guests cannot access or modify host-Space memory".to_owned(),
        )),
        ReadableScope::Denied => Err(PluginError::ToolRefused(
            "membership revoked or access denied for this room".to_owned(),
        )),
    }
}

fn fact_error(error: FactError) -> PluginError {
    match error {
        FactError::Refused(text) => PluginError::ToolRefused(text),
        other => PluginError::ToolFailed(other.to_string()),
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

fn given_project<'de, D>(deserializer: D) -> Result<ProjectChange, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer)
        .map(|project| ProjectChange::given(project.as_deref()))
}

#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
struct FactsArgs {
    /// Only this category: people, work, money, preferences, health, home or projects.
    #[garde(inner(custom(known_category)))]
    category: Option<String>,
}

#[derive(Debug)]
struct FactsTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for FactsTool {
    type Args = FactsArgs;

    fn name(&self) -> &'static str {
        "facts"
    }

    fn description(&self) -> &'static str {
        "Everything you keep about the user in your context folder: short facts by category \
         (people, work, money, preferences, health, home, projects), each with its id, source, \
         origin and date; pending ones wait for the user to confirm them. The user reads and \
         edits them in the app. What matters most is already in your prompt (About the user)."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            match readable_scope_for(&self.0, ctx).await? {
                ReadableScope::GuestRoom { agent_id, .. } => {
                    let facts = rt
                        .facts
                        .facts(Some(&agent_id.facts_category()))
                        .await
                        .map_err(fact_error)?;
                    let facts: Vec<_> = facts
                        .into_iter()
                        .map(|fact| rt.facts.enrich_fact(fact))
                        .collect();
                    PluginToolOutput::json(&facts)
                }
                ReadableScope::Space { space, .. } => {
                    let facts = rt
                        .facts
                        .facts_in_space(args.category.as_deref(), Some(space))
                        .await
                        .map_err(fact_error)?;
                    let facts: Vec<_> = facts
                        .into_iter()
                        .map(|fact| rt.facts.enrich_fact(fact))
                        .collect();
                    PluginToolOutput::json(&facts)
                }
                ReadableScope::Denied => Err(PluginError::ToolRefused(
                    "membership revoked or access denied for this room".to_owned(),
                )),
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct FactSetArgs {
    /// The fact's id, to change it; left out: a new fact (or the one with this title).
    #[garde(length(max = 200))]
    id: Option<String>,
    /// people, work, money, preferences, health, home or projects.
    #[garde(custom(known_category))]
    category: String,
    /// A few words.
    #[garde(length(min = 1, max = 200))]
    title: String,
    /// One or two plain sentences.
    #[garde(length(max = 20_000))]
    text: String,
    /// Where it came from ("they said, 14 Oct").
    #[garde(length(max = 500))]
    source: Option<String>,
    /// The project it belongs to (its name), so that project's room starts with it; leave it
    /// out for what every room needs; empty or null: shared again.
    #[serde(default, deserialize_with = "given_project")]
    #[schema(value_type = Option<String>)]
    #[garde(skip)]
    project: ProjectChange,
    /// When true, share this fact globally across all Spaces; default keeps it partitioned in
    /// the calling room's Space.
    #[garde(skip)]
    shared: Option<bool>,
}

#[derive(Debug)]
struct FactSetTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for FactSetTool {
    type Args = FactSetArgs;

    fn name(&self) -> &'static str {
        "fact_set"
    }

    fn description(&self) -> &'static str {
        "Keep one fact about the user (new: no id; change: its id). title: a few words. text: \
         one or two plain sentences they'd recognise, with dates as dates (\"3 Dec\", not \"next \
         week\"). source: where it came from (\"they said, 14 Oct\", \"a message from a \
         friend\"). One fact per thing: update the one there is, don't add a near copy. \
         project: the project it belongs to (its name), so that project's room starts with it; \
         leave it out for what every room needs. Kept while you handle an Event (someone else's \
         message, mail, a scheduled wake), it waits for the user to confirm it."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let room_space = require_non_guest_space(&self.0, ctx).await?;
            if let Some(existing_id) = args.id.as_deref().filter(|id| !id.is_empty()) {
                let visible = rt
                    .facts
                    .facts_in_space(None, Some(room_space))
                    .await
                    .map_err(fact_error)?;
                if !visible.iter().any(|f| f.id == existing_id) {
                    return Err(PluginError::ToolRefused(format!("no fact {existing_id}")));
                }
            }
            let space = match args.shared {
                Some(true) => SpaceChange::Shared,
                None if args.id.as_deref().is_some_and(|id| !id.is_empty()) => SpaceChange::Keep,
                Some(false) | None => SpaceChange::In(room_space.get()),
            };
            let started = rt.tool_host.turn_start(ctx.room);
            let by_event = ctx.worker.is_none() && started.is_some_and(|start| !start.by_owner);
            let outcome = rt
                .facts
                .set_fact_with_outcome(SetFact {
                    id: args.id,
                    category: args.category,
                    title: args.title,
                    text: args.text,
                    source: args.source,
                    project: args.project,
                    space,
                    origin: Some(
                        if by_event {
                            origin::MESSAGE
                        } else {
                            origin::ASSISTANT
                        }
                        .to_owned(),
                    ),
                    from: started.map(|start| format!("chat #{}", start.message.get())),
                    pending: by_event,
                })
                .await
                .map_err(fact_error)?;
            let id = outcome.id;
            Ok(PluginToolOutput::text(if by_event {
                match outcome.incumbent_id {
                    Some(incumbent) => format!(
                        "Kept as {id}, waiting for the user to confirm it: it came from a turn they \
                         didn't start, so it isn't in what you know of them until they do. \
                         Higher-authority fact {incumbent} was preserved untouched."
                    ),
                    None => format!(
                        "Kept as {id}, waiting for the user to confirm it: it came from a turn they \
                         didn't start, so it isn't in what you know of them until they do."
                    ),
                }
            } else if !matches!(outcome.disposition, FactWriteDisposition::Apply)
                || outcome.rejected_by_entrenchment
            {
                match outcome.incumbent_id {
                    Some(incumbent) => format!(
                        "Kept as {id}, waiting for the user to confirm it: higher-authority fact \
                         {incumbent} was preserved untouched."
                    ),
                    None => format!(
                        "Kept as {id}, waiting for the user to confirm it because a higher-authority \
                         fact holds this subject."
                    ),
                }
            } else if !outcome.superseded_fact_ids.is_empty() {
                format!(
                    "Kept as {id}. Superseded: {}.",
                    outcome.superseded_fact_ids.join(", ")
                )
            } else {
                format!("Kept as {id}.")
            }))
        })
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct FactIdArgs {
    /// The fact's id.
    #[garde(length(min = 1, max = 200))]
    id: String,
}

#[derive(Debug)]
struct FactConfirmTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for FactConfirmTool {
    type Args = FactIdArgs;

    fn name(&self) -> &'static str {
        "fact_confirm"
    }

    fn description(&self) -> &'static str {
        "The user confirmed a fact that was waiting for them (pending: kept from someone else's \
         message or another event): it becomes part of what you always know. Only when the user \
         says so in their own message."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let space = require_non_guest_space(&self.0, ctx).await?;
            let by_owner = ctx.worker.is_none()
                && rt
                    .tool_host
                    .turn_start(ctx.room)
                    .is_none_or(|start| start.by_owner);
            if !by_owner {
                return Err(PluginError::ToolRefused(
                    "Only the user confirms a fact, in a message of their own; this turn started \
                     from an event."
                        .to_owned(),
                ));
            }
            let visible = rt
                .facts
                .facts_in_space(None, Some(space))
                .await
                .map_err(fact_error)?;
            if !visible.iter().any(|f| f.id == args.id) {
                return Err(PluginError::ToolRefused(format!("no fact {}", args.id)));
            }
            rt.facts.confirm(&args.id).await.map_err(fact_error)?;
            Ok(PluginToolOutput::text(format!("{} is confirmed.", args.id)))
        })
    }
}

#[derive(Debug)]
struct FactDropTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for FactDropTool {
    type Args = FactIdArgs;

    fn name(&self) -> &'static str {
        "fact_drop"
    }

    fn description(&self) -> &'static str {
        "Forget a fact that is wrong or no longer true."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let space = require_non_guest_space(&self.0, ctx).await?;
            let visible = rt
                .facts
                .facts_in_space(None, Some(space))
                .await
                .map_err(fact_error)?;
            if !visible.iter().any(|f| f.id == args.id) {
                return Err(PluginError::ToolRefused(format!("no fact {}", args.id)));
            }
            rt.facts.drop_fact(&args.id).await.map_err(fact_error)?;
            Ok(PluginToolOutput::text("Forgotten."))
        })
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct PersonSetArgs {
    /// The card's id.
    #[garde(length(max = 200))]
    id: Option<String>,
    /// The person's name only, never a description.
    #[garde(length(max = 200))]
    who: Option<String>,
    /// What's going on with them right now, rewritten whole.
    #[garde(length(max = 5000))]
    now: Option<String>,
    /// A chat id from the messages, linked to the card.
    #[garde(length(max = 500))]
    chat: Option<String>,
    /// true: their messages wake you at once; false stops that.
    #[garde(skip)]
    important: Option<bool>,
    /// The project this person belongs to (its name): their messages go to that project's
    /// room. Empty: back to Main.
    #[serde(default, deserialize_with = "given_project")]
    #[schema(value_type = Option<String>)]
    #[garde(skip)]
    project: ProjectChange,
}

#[derive(Debug)]
struct PersonSetTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for PersonSetTool {
    type Args = PersonSetArgs;

    fn name(&self) -> &'static str {
        "person_set"
    }

    fn description(&self) -> &'static str {
        "Your card on one person (or group) the user talks with, for what's going on with them \
         now. who: the person's name only (never a description: what they are goes in now or \
         fact_set); it finds or makes the card, named for them. Or id: the card's id. now: \
         what's going on with them right now (what they want from the user, what the user \
         promised, where it stands, the mood), one to three sentences, rewritten whole, not \
         appended. chat: the chat id from the messages (wa:662, slack:Team:Ada), which links \
         it so their next messages come with this card. important: true wakes you as soon as \
         they write, false stops that. Who they are stays in fact_set."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let _space = require_non_guest_space(&self.0, ctx).await?;
            let id = rt
                .facts
                .set_person(SetPerson {
                    id: args.id,
                    who: args.who,
                    now: args.now,
                    chat: args.chat,
                    important: args.important,
                    project: args.project,
                })
                .await
                .map_err(fact_error)?;
            Ok(PluginToolOutput::text(format!("Card {id}.")))
        })
    }
}

const fn default_recall_limit() -> usize {
    LIMITS.0
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct RecallArgs {
    /// What to look for.
    #[garde(length(chars, min = 2, max = 2000))]
    q: String,
    /// How many hits, 1 to 30 (default 8).
    #[serde(default = "default_recall_limit")]
    #[garde(range(min = 1, max = 30))]
    limit: usize,
    /// Only this kind of piece.
    #[garde(skip)]
    source: Option<RecallSource>,
    /// Only pieces at or after this (an ISO date or instant).
    #[garde(length(max = 64))]
    since: Option<String>,
    /// Only pieces at or before this (an ISO date or instant).
    #[garde(length(max = 64))]
    until: Option<String>,
    /// Only the chat said in this room (its id).
    #[garde(range(min = 1))]
    room: Option<i64>,
}

#[derive(Debug)]
struct RecallTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for RecallTool {
    type Args = RecallArgs;

    fn name(&self) -> &'static str {
        "recall"
    }

    fn description(&self) -> &'static str {
        "Search everything said before, by meaning and by words: the user's and your agent \
         sessions (and their compaction summaries), their chat with you, tasks and their \
         history, your facts, voice notes people sent them, and their quick notes (their \
         diary). For what isn't in your facts (\"what did we decide about X\", \"when did they \
         mention Y\"). Each hit has its date, source and where to read more (a transcript \
         path:line: sed -n '<line>p' <path>). source: session, summary, chat, task, fact, voice \
         or note. since/until: ISO dates. room: a room's id, for only the chat said there. Ask in the language the pieces were written in \
         (translate a question; search words as they were written)."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let scope = readable_scope_for(&self.0, ctx).await?;
            let base = Filter {
                source: args.source.map(|kind| kind.as_str().to_owned()),
                since: args.since.as_deref().and_then(read_bound),
                until: args.until.as_deref().and_then(read_bound),
                without_notes: false,
                room: args.room.map(RoomId::new),
                space: None,
                exclude_sensitive_facts: false,
                after_chat_message_id: None,
                at_or_after_chat_ts: None,
                allowed_fact_category: None,
            };
            let found = rt
                .recall
                .search(&args.q, args.limit, &base, &scope)
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            Ok(PluginToolOutput::text(render(&found)))
        })
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct CorrectionLogArgs {
    /// What the user said.
    #[garde(length(max = 20_000))]
    said: String,
    /// What you did wrong, honestly, in one or two sentences.
    #[garde(length(max = 20_000))]
    wrong: String,
    /// The rule that would have avoided it.
    #[garde(length(max = 5000))]
    lesson: Option<String>,
    /// The same lesson as one short line to the user, in the second person.
    #[garde(length(max = 1000))]
    lesson_to_user: Option<String>,
    /// When it happened (ISO); default now.
    #[garde(length(max = 64))]
    at: Option<String>,
}

#[derive(Debug)]
struct CorrectionLogTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for CorrectionLogTool {
    type Args = CorrectionLogArgs;

    fn name(&self) -> &'static str {
        "correction_log"
    }

    fn description(&self) -> &'static str {
        "Log it whenever the user corrects you or doesn't understand you (\"you didn't \
         check\", \"I already told them\", \"what does that mean\"): said: what they said; \
         wrong: what you did wrong, honestly, in one or two sentences; lesson: the rule that \
         would have avoided it; lesson_to_user: the same lesson as one short line to the \
         owner, in the second person, e.g. 'Story reels run at least 60 seconds; I check each \
         cut's length before showing you.' (the app shows it to them under their own words). \
         The lesson is a trial rule in front of you at once, in every room, for 14 days; the \
         weekly learning review (or the user, in the app) keeps or drops it."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let _space = require_non_guest_space(&self.0, ctx).await?;
            let with_lesson = args
                .lesson
                .as_deref()
                .is_some_and(|lesson| !lesson.trim().is_empty());
            let id = rt
                .learning
                .log(LogCorrection {
                    said: args.said,
                    wrong: args.wrong,
                    lesson: args.lesson,
                    lesson_to_owner: args.lesson_to_user,
                    at: args.at,
                })
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            let trial = if with_lesson {
                format!(" Its lesson is trial rule T{id} for {TRIAL_DAYS} days.")
            } else {
                String::new()
            };
            Ok(PluginToolOutput::text(format!(
                "Logged correction #{id}.{trial}"
            )))
        })
    }
}

const fn thirty() -> i64 {
    30
}

static CORRECTIONS_DESCRIPTION: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "The corrections log: the user's corrections with what went wrong (source {assistant}: \
         you, the assistant, logged it; auto: the server flagged a message that sounds like \
         one, a candidate), the standing rules (lessons) they already OKed, and the trial rules \
         (trials: each logged lesson of the last {TRIAL_DAYS} days, in your prompt until kept or \
         dropped).",
        assistant = wire::ASSISTANT
    )
});

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct CorrectionsArgs {
    /// How many days back, 1 to 365 (default 30).
    #[serde(default = "thirty")]
    #[garde(range(min = 1, max = 365))]
    days: i64,
}

#[derive(Debug)]
struct CorrectionsTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for CorrectionsTool {
    type Args = CorrectionsArgs;

    fn name(&self) -> &'static str {
        "corrections"
    }

    fn description(&self) -> &'static str {
        CORRECTIONS_DESCRIPTION.as_str()
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let _space = require_non_guest_space(&self.0, ctx).await?;
            let corrections = rt
                .learning
                .corrections(args.days)
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            let lessons = rt
                .learning
                .lessons()
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            let trials = rt
                .learning
                .trials()
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            PluginToolOutput::json(&json!({
                "corrections": corrections.iter().map(|c| json!({
                    "id": c.id,
                    "at": iso(c.at),
                    "said": c.said,
                    "wrong": c.wrong,
                    "lesson": c.lesson,
                    "source": c.source,
                })).collect::<Vec<_>>(),
                "lessons": lessons.iter().map(|l| json!({
                    "id": l.id,
                    "text": l.text,
                    "at": iso(l.at),
                })).collect::<Vec<_>>(),
                "trials": trials.iter().map(|t| json!({
                    "id": t.id,
                    "text": t.text,
                    "at": iso(t.at),
                    "ends": iso(t.ends),
                    "said": t.said,
                    "lesson_to_user": t.lesson_to_owner,
                })).collect::<Vec<_>>(),
            }))
        })
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct LessonSetArgs {
    /// The rule's number, to reword it; left out: a new rule.
    #[garde(range(min = 1))]
    id: Option<i64>,
    /// The rule.
    #[garde(length(chars, min = 10, max = 5000))]
    text: String,
    /// The trial rule it keeps (T252: 252).
    #[garde(range(min = 1))]
    trial: Option<i64>,
}

#[derive(Debug)]
struct LessonSetTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for LessonSetTool {
    type Args = LessonSetArgs;

    fn name(&self) -> &'static str {
        "lesson_set"
    }

    fn description(&self) -> &'static str {
        "Keep a standing rule you will always follow, only one the user OKed (from the weekly \
         card or when they say so, in their own message). New: no id. trial: the trial rule it keeps \
         (T252: 252), as worded or reworded. It is put in front of you at every start and \
         after every compaction."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let _space = require_non_guest_space(&self.0, ctx).await?;
            if rt
                .tool_host
                .turn_start(ctx.room)
                .is_some_and(|start| !start.by_owner)
            {
                return Err(PluginError::ToolRefused(
                    "Only the user OKs a standing rule, in a message of their own; this turn \
                     started from an event."
                        .to_owned(),
                ));
            }
            let id = rt
                .learning
                .set_lesson(args.id, &args.text, args.trial)
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            Ok(PluginToolOutput::text(format!("Lesson #{id} kept.")))
        })
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct CorrectionTriageArgs {
    /// The candidate's id.
    #[garde(range(min = 1))]
    id: i64,
    /// A real correction: the rule that would have avoided it (it goes on trial).
    #[garde(length(max = 2000))]
    lesson: Option<String>,
    /// With a lesson: the same lesson as one short line to the user, in the second person.
    #[garde(length(max = 500))]
    lesson_to_owner: Option<String>,
}

#[derive(Debug)]
struct CorrectionTriageTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for CorrectionTriageTool {
    type Args = CorrectionTriageArgs;

    fn name(&self) -> &'static str {
        "correction_triage"
    }

    fn description(&self) -> &'static str {
        "Review a message of the user's that the server noticed might be a correction (the \
         nightly memory review lists them). A real correction of something you did: give the \
         lesson that would have avoided it and lessonToOwner, and it goes on trial. A bug \
         report, a question or anything else: the id alone, and it is set aside."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let _space = require_non_guest_space(&self.0, ctx).await?;
            let reviewed = rt
                .learning
                .triage(
                    args.id,
                    args.lesson.as_deref(),
                    args.lesson_to_owner.as_deref(),
                )
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            Ok(PluginToolOutput::text(
                match (reviewed, args.lesson.is_some()) {
                    (false, _) => format!("No candidate {} is waiting for review.", args.id),
                    (true, true) => format!("Its lesson is on trial as T{}.", args.id),
                    (true, false) => "Set aside: not a correction.".to_owned(),
                },
            ))
        })
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct RuleIdArgs {
    /// The rule's number.
    #[garde(skip)]
    id: i64,
}

#[derive(Debug)]
struct LessonDropTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for LessonDropTool {
    type Args = RuleIdArgs;

    fn name(&self) -> &'static str {
        "lesson_drop"
    }

    fn description(&self) -> &'static str {
        "Drop a standing rule the user no longer wants."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let _space = require_non_guest_space(&self.0, ctx).await?;
            rt.learning
                .drop_lesson(args.id)
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            Ok(PluginToolOutput::text("Dropped."))
        })
    }
}

#[derive(Debug)]
struct TrialDropTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for TrialDropTool {
    type Args = RuleIdArgs;

    fn name(&self) -> &'static str {
        "trial_drop"
    }

    fn description(&self) -> &'static str {
        "Drop a trial rule (T252: id 252) the user drops, or that the weekly card advised \
         dropping and the user agreed."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let _space = require_non_guest_space(&self.0, ctx).await?;
            let dropped = rt
                .learning
                .drop_trial(args.id, TrialJudge::Review)
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            Ok(PluginToolOutput::text(if dropped {
                "Dropped.".to_owned()
            } else {
                format!(
                    "No trial rule T{} is running (kept, dropped or past its {TRIAL_DAYS} days).",
                    args.id
                )
            }))
        })
    }
}

const fn seven() -> i64 {
    7
}

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct ChatLogArgs {
    /// How many days back, 1 to 31 (default 7).
    #[serde(default = "seven")]
    #[garde(range(min = 1, max = 31))]
    days: i64,
    /// The last page's last time, for the next page.
    #[garde(length(max = 64))]
    after: Option<String>,
}

#[derive(Debug)]
struct ChatLogTool(Arc<OnceLock<MemoryRuntime>>);

impl PluginTool for ChatLogTool {
    type Args = ChatLogArgs;

    fn name(&self) -> &'static str {
        "chat_log"
    }

    fn description(&self) -> &'static str {
        "The user's chat with you over the last days, in every room (their messages and your \
         answers, not events), oldest first, for reviews. A page at a time: when more follow, \
         its last line says so; call again with after (that line's time) for the next page, \
         until the end."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let rt = require_runtime(&self.0)?;
            let _space = require_non_guest_space(&self.0, ctx).await?;
            let days = args.days;
            let page = rt
                .learning
                .chat_log(days, args.after.as_deref())
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            if page.total == 0 {
                return Ok(PluginToolOutput::text("No messages in those days."));
            }
            if page.from > page.to {
                return Ok(PluginToolOutput::text(format!(
                    "No messages after {} ({} in those days). End of the log.",
                    args.after.unwrap_or_default(),
                    page.total
                )));
            }
            let head = format!(
                "Messages {}-{} of {} in the last {days} days.",
                page.from, page.to, page.total
            );
            let tail = match &page.next {
                None => "End of the log.".to_owned(),
                Some(next) => format!(
                    "More follow: {} messages. Next page: chat_log with days {days} and after \"{next}\".",
                    page.total - page.to
                ),
            };
            Ok(PluginToolOutput::text(format!(
                "{head}\n{}\n{tail}",
                page.text
            )))
        })
    }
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
struct MemorySummaryTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
        ctx: &'a PluginToolContext,
        _args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
struct MemoryProfilePreviewTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
struct MemoryRecallSearchTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
            let scope = readable_scope_for(&self.1, ctx).await?;
            match &scope {
                ReadableScope::GuestRoom { .. }
                | ReadableScope::Space {
                    room_cutoff: Some(_),
                    ..
                } => {
                    let rt = require_runtime(&self.1)?;
                    let base = Filter {
                        source: args.source.map(|s| s.trim().to_owned()),
                        since: args.since.as_deref().and_then(read_bound),
                        until: args.until.as_deref().and_then(read_bound),
                        without_notes: scope.is_guest() || ctx.worker.is_some(),
                        room: args.room_id.map(RoomId::new),
                        space: None,
                        exclude_sensitive_facts: false,
                        after_chat_message_id: None,
                        at_or_after_chat_ts: None,
                        allowed_fact_category: None,
                    };
                    let limit = args.limit.unwrap_or(8).clamp(1, 30);
                    let started = std::time::Instant::now();
                    let found = rt
                        .recall
                        .search(&args.query, limit, &base, &scope)
                        .await
                        .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
                    let latency_ms =
                        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    let resp =
                        crate::recall::format_search_response(&args.query, found, latency_ms);
                    PluginToolOutput::json(&resp)
                }
                ReadableScope::Space { space, .. } => {
                    if let Some(requested) = args.space_id
                        && requested != space.get()
                    {
                        return Err(PluginError::ToolRefused(
                            "cannot query recall outside the calling room's Space".to_owned(),
                        ));
                    }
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
                            space_id: Some(space.get()),
                        })
                        .await
                        .map_err(map_tool_err)?;
                    PluginToolOutput::json(&res)
                }
                ReadableScope::Denied => Err(PluginError::ToolRefused(
                    "membership revoked or access denied for this room".to_owned(),
                )),
            }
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
struct MemoryCueActionTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
struct MemoryConfigureTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
struct MemoryGroundingReceiptsTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
struct MemoryRevisionHistoryTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
struct MemoryConceptGraphTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
struct MemoryDecayingTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
struct MemoryRetentionReviewTool(MemoryService, Arc<OnceLock<MemoryRuntime>>);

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
            let _space = require_non_guest_space(&self.1, ctx).await?;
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
