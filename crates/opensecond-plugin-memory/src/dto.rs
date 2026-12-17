//! Typed DTOs for `/api/plugins/memory/*` `OpenAPI` routes and MCP tools (`ADR 0042` Phase 2b).

use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// Persisted configuration switches and context budget for `MemoryPlugin`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent memory plugin feature switches exposed via OpenAPI config DTO"
)]
pub struct MemoryConfigView {
    /// Whether `before_turn_context` injects matched memory cues and confirmed facts.
    pub turn_context_enabled: bool,
    /// Whether `after_turn` records turn learning and correction-like observations.
    pub after_turn_learning_enabled: bool,
    /// Whether `on_signal_event` tracks high-urgency and memory-related inbound signals.
    pub signal_observation_enabled: bool,
    /// Whether `before_turn_context` auto-matches eligible confirmed facts against turn prompts.
    pub auto_match_facts: bool,
    /// Whether `before_turn_context` recalls past conversations from other rooms, sessions,
    /// tasks and notes that match the turn (absent in older settings: on).
    #[serde(default = "default_on")]
    pub auto_match_episodes: bool,
    /// Maximum token ceiling (`64..=1200`) reserved for memory turn-context frames.
    pub context_token_budget: u32,
}

const fn default_on() -> bool {
    true
}

/// Partial update request for `POST /api/plugins/memory/config`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConfigUpdateRequest {
    /// Enable or disable memory `before_turn_context` injection.
    #[garde(skip)]
    pub turn_context_enabled: Option<bool>,
    /// Enable or disable `after_turn` observation and hot-cache refresh.
    #[garde(skip)]
    pub after_turn_learning_enabled: Option<bool>,
    /// Enable or disable `on_signal_event` memory signal tracking.
    #[garde(skip)]
    pub signal_observation_enabled: Option<bool>,
    /// Enable or disable automatic prompt-to-fact matching in `before_turn_context`.
    #[garde(skip)]
    pub auto_match_facts: Option<bool>,
    /// Enable or disable recalling matching past conversations in `before_turn_context`.
    #[garde(skip)]
    pub auto_match_episodes: Option<bool>,
    /// Prompt token ceiling (`64..=1200`) for memory `before_turn_context` frames.
    #[garde(range(min = 64, max = 1200))]
    pub context_token_budget: Option<u32>,
}

/// Summary counters for context-folder facts and ADR 0034 trust flags.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryFactsStatsView {
    /// Total facts stored in the context folder.
    pub total: usize,
    /// Facts confirmed (not pending).
    pub confirmed: usize,
    /// Facts awaiting owner confirmation.
    pub pending: usize,
    /// Facts pinned into the prompt profile.
    pub pinned: usize,
    /// Facts explicitly hidden from the prompt profile.
    pub hidden: usize,
    /// Sensitive (`health` or `money`) facts.
    pub sensitive: usize,
    /// Recorded ADR 0034 forget tombstones.
    pub tombstones: usize,
    /// Facts superseded by a newer or higher-authority fact.
    #[serde(default)]
    pub superseded: usize,
}

/// Summary counters for `opensecond-ground` and `opensecond-revision` inside `MemoryPlugin`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCognitionSummaryView {
    /// Active claims currently believed in `RevisionEngine`.
    pub active_claims: usize,
    /// Claims superseded by newer or higher-authority claims.
    pub superseded_claims: usize,
    /// Claims held (untrusted or assistant claims not promoted into belief state).
    pub held_claims: usize,
    /// Claims currently in an unresolved conflict.
    pub contested_claims: usize,
    /// Unresolved contradictions awaiting adjudication.
    pub open_conflicts: usize,
    /// Facts with low-trust or ungrounded provenance.
    pub low_trust_facts: usize,
    /// Durable grounding receipts recorded.
    pub grounding_receipts: usize,
    /// Durable revision receipts recorded.
    pub revision_receipts: usize,
    /// Total rejections enforced by authority entrenchment.
    pub rejected_by_entrenchment: usize,
}

/// Summary counters for `opensecond-mnemonic` `ConceptGraph` and FSRS-5 retention state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryMnemonicSummaryView {
    /// Total tracked `ConceptGraph` nodes across Spaces.
    pub concepts: usize,
    /// Total typed `ConceptGraph` links across Spaces.
    pub links: usize,
    /// Total items tracked under FSRS-5 retention scheduling.
    pub retention_items: usize,
    /// Items whose live FSRS-5 health is currently `due`.
    pub due_items: usize,
    /// Items currently below the forgetting/priority-drop threshold (`below_threshold`).
    pub below_threshold_items: usize,
    /// Total persisted FSRS-5 review outcomes recorded.
    pub reviews_recorded: usize,
    /// Whether any `requires` prerequisite subgraph currently contains a cycle.
    pub has_prerequisite_cycle: bool,
}

/// Durable grounding provenance receipt returned by `GET /api/plugins/memory/grounding`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGroundingReceiptView {
    /// Unique grounding receipt identifier.
    pub receipt_id: String,
    /// Linked context-folder fact id (`category/slug`), when grounded from a fact write.
    pub fact_id: Option<String>,
    /// Grounded claim identifier.
    pub claim_id: String,
    /// Canonical entity identifier assigned by `opensecond-ground`.
    pub entity_id: String,
    /// Canonical `(scope, entity, attribute)` slot address.
    pub slot_key: String,
    /// Speaker or origin label (`owner`, `owner_confirmed`, `assistant`, `external`, `person`, `other`).
    pub speaker: String,
    /// Exact provenance citation (message, turn, chat line, or fact ref).
    pub source_ref: String,
    /// Authority tier (`owner`, `owner_confirmed`, `assistant`, `external`).
    pub authority: String,
    /// Claim polarity (`assert`, `retract`, `speculate`).
    pub polarity: String,
    /// Grounding outcome (`grounded`, `low_trust`, `ungrounded`, `held`, `superseded`, `contested`, `filtered_speculation`, `deferred`).
    pub grounding_status: String,
    /// Calibrated confidence score in `[0.0, 1.0]`.
    pub confidence: f64,
    /// Grounded claim value.
    pub value: String,
    /// Entity-resolution decision identifier from `opensecond-ground`, if present.
    pub decision_id: Option<String>,
    /// Timestamp in Unix seconds.
    pub at: i64,
}

/// Query parameters for `GET /api/plugins/memory/grounding`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGroundingQuery {
    /// Optional fact id (`category/slug`) filter.
    #[garde(length(min = 1, max = 200))]
    pub fact_id: Option<String>,
    /// Optional grounding status filter (`grounded`, `low_trust`, `ungrounded`, `held`, `superseded`, `contested`, `filtered_speculation`, `deferred`).
    #[garde(length(min = 1, max = 64))]
    pub status: Option<String>,
    /// Maximum number of receipts to return (`1..=200`, defaults to `50`).
    #[garde(range(min = 1, max = 200))]
    pub limit: Option<usize>,
}

/// Response returned by `GET /api/plugins/memory/grounding`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGroundingResponse {
    /// Grounding provenance receipts, newest first.
    pub receipts: Vec<MemoryGroundingReceiptView>,
    /// Total matching or stored grounding receipts count.
    pub total: usize,
}

/// Durable truth-maintenance revision receipt returned by `GET /api/plugins/memory/revisions`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRevisionReceiptView {
    /// Unique revision receipt identifier.
    pub receipt_id: String,
    /// Linked context-folder fact id (`category/slug`), when applicable.
    pub fact_id: Option<String>,
    /// Revised or incoming claim identifier.
    pub claim_id: String,
    /// Canonical `(scope, entity, attribute)` slot address.
    pub slot_key: String,
    /// Revision outcome (`expanded`, `reinforced`, `superseded`, `contested`, `rejected_by_entrenchment`, `held`, `retracted`, `expired`, `conflict_resolved`).
    pub outcome: String,
    /// Epistemic authority rank (`owner`, `owner_confirmed`, `assistant`, `external`).
    pub authority: String,
    /// Speaker or origin label.
    pub speaker: String,
    /// Exact provenance citation supporting the revision.
    pub source_ref: String,
    /// Winning or superseding claim/fact id when superseded or rejected.
    pub superseded_by: Option<String>,
    /// Prior claim or fact ids superseded by this operation.
    pub superseded_ids: Vec<String>,
    /// Preserved higher-authority incumbent id when rejected by entrenchment.
    pub incumbent_id: Option<String>,
    /// Open or resolved conflict identifier, when applicable.
    pub conflict_id: Option<String>,
    /// Human-readable audit rationale.
    pub reason: String,
    /// Timestamp in Unix seconds.
    pub at: i64,
}

/// Query parameters for `GET /api/plugins/memory/revisions`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRevisionsQuery {
    /// Optional fact id (`category/slug`) filter.
    #[garde(length(min = 1, max = 200))]
    pub fact_id: Option<String>,
    /// Optional revision outcome filter (`expanded`, `reinforced`, `superseded`, `contested`, `rejected_by_entrenchment`, `held`, `retracted`, `expired`, `conflict_resolved`).
    #[garde(length(min = 1, max = 64))]
    pub outcome: Option<String>,
    /// Maximum number of receipts to return (`1..=200`, defaults to `50`).
    #[garde(range(min = 1, max = 200))]
    pub limit: Option<usize>,
}

/// Contending claim participating in an open belief conflict.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConflictContenderView {
    /// Claim identifier in `RevisionEngine`.
    pub claim_id: String,
    /// Linked context-folder fact id, if applicable.
    pub fact_id: Option<String>,
    /// Contending value asserted for the slot.
    pub value: String,
    /// Epistemic authority rank (`inferred`, `reported`, `observed`, `authoritative`, `axiomatic`).
    pub authority: String,
    /// Claim confidence in `[0.0, 1.0]`.
    pub confidence: f64,
    /// Supporting source citations.
    pub sources: Vec<String>,
}

/// Unresolved contradiction tracked by `RevisionEngine`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConflictView {
    /// Conflict identifier.
    pub conflict_id: String,
    /// Canonical contested slot address.
    pub slot_key: String,
    /// Timestamp in Unix seconds when the conflict opened.
    pub opened_at: i64,
    /// Contending claims participating in the conflict.
    pub contenders: Vec<MemoryConflictContenderView>,
}

/// Response returned by `GET /api/plugins/memory/revisions`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRevisionsResponse {
    /// Durable revision audit receipts, newest first.
    pub receipts: Vec<MemoryRevisionReceiptView>,
    /// Currently open conflicts requiring adjudication.
    pub open_conflicts: Vec<MemoryConflictView>,
    /// Total stored revision receipts count.
    pub total: usize,
}

/// Request body for `POST /api/plugins/memory/conflicts/resolve`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConflictResolveRequest {
    /// Open conflict identifier to adjudicate.
    #[garde(length(min = 1, max = 200))]
    pub conflict_id: String,
    /// Contending claim identifier selected as the winner.
    #[garde(length(min = 1, max = 200))]
    pub winning_claim_id: String,
    /// Optional human/operator adjudication note.
    #[garde(length(min = 1, max = 500))]
    pub note: Option<String>,
}

/// Summary counters for standing rules, trial rules, and correction candidates.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryLearningStatsView {
    /// Owner-approved standing rules (`lessons`).
    pub lessons: usize,
    /// Active trial rules within the review window.
    pub active_trials: usize,
    /// Corrections logged in the recent review window.
    pub recent_corrections: usize,
    /// Auto-detected correction candidates awaiting triage.
    pub untriaged_candidates: usize,
}

/// Summary counters for the hybrid recall index.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRecallStatsView {
    /// Total indexed document pieces in `docs`.
    pub indexed_docs: u64,
    /// Number of indexed pieces with embedding vectors.
    pub embedded_docs: usize,
    /// Whether an embedding model is configured.
    pub has_embedder: bool,
    /// Recorded embedding model identifier and dimension, if known.
    pub embed_model: Option<String>,
}

/// Compact profile synthesis telemetry included in `/summary`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryProfilePreviewView {
    /// ISO local calendar date (`YYYY-MM-DD`) used for fact validity checks.
    pub day: String,
    /// Estimated token size (`chars / 4`) of the rendered profile body.
    pub estimated_tokens: usize,
    /// Number of facts eligible for profile inclusion today.
    pub eligible_facts: usize,
    /// Rendered markdown body (without front matter) ready for prompt inclusion.
    pub markdown: String,
}

/// Pinned or curated memory cue stored in `plugin_memory_cues`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCueView {
    /// Unique cue identifier.
    pub cue_id: String,
    /// Short human-readable cue title.
    pub title: String,
    /// Concise cue content injected when `include_in_context` is true.
    pub content: String,
    /// Optional linked fact id (purged automatically when that fact is forgotten).
    pub fact_id: Option<String>,
    /// Optional room scope (`None` applies to all rooms).
    pub room_id: Option<i64>,
    /// ADR 0045 Space owning this cue (`None` defaults to Personal Space unless `shared`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
    /// Whether this cue is globally shared across all Spaces.
    #[serde(default)]
    pub shared: bool,
    /// Relative packing priority (`1..=100`).
    pub priority: i32,
    /// Whether this cue is active in `before_turn_context`.
    pub include_in_context: bool,
    /// Provenance source (`manual`, `tool`, `hook`, etc.).
    pub source: String,
    /// Creation timestamp in Unix seconds.
    pub created_at: i64,
    /// Last update timestamp in Unix seconds.
    pub updated_at: i64,
}

/// Mutation request for `POST /api/plugins/memory/cues`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCueActionRequest {
    /// Mutation action: `upsert` or `delete`.
    #[garde(length(min = 1, max = 32))]
    pub action: String,
    /// Optional cue id (required for `delete`; generated when omitted for `upsert`).
    #[garde(length(min = 1, max = 128))]
    pub cue_id: Option<String>,
    /// Cue title (required for `upsert`).
    #[garde(length(min = 1, max = 200))]
    pub title: Option<String>,
    /// Cue body text (required for `upsert`).
    #[garde(length(min = 1, max = 4000))]
    pub content: Option<String>,
    /// Optional linked fact id (`category/slug`).
    #[garde(length(min = 1, max = 200))]
    pub fact_id: Option<String>,
    /// Optional room restriction (`None` means workspace-wide).
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// Optional ADR 0045 Space identifier (`None` defaults to Personal Space `1` unless `shared`).
    #[garde(range(min = 1))]
    pub space_id: Option<i64>,
    /// Whether this cue is globally shared across all Spaces (defaults to `false`).
    #[garde(skip)]
    pub shared: Option<bool>,
    /// Optional priority (`1..=100`, defaults to `80`).
    #[garde(range(min = 1, max = 100))]
    pub priority: Option<i32>,
    /// Whether the cue participates in `before_turn_context` (defaults to `true`).
    #[garde(skip)]
    pub include_in_context: Option<bool>,
}

/// Recorded hook observation persisted in `plugin_memory_observations`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryObservationView {
    /// Unique observation identifier.
    pub observation_id: String,
    /// Observation category (`turn_observed`, `turn_learning`, `task_event`, `signal_event`).
    pub kind: String,
    /// Related room id, when applicable.
    pub room_id: Option<i64>,
    /// Related task id, when applicable.
    pub task_id: Option<i64>,
    /// Concise observation summary.
    pub summary: String,
    /// Timestamp in Unix seconds.
    pub created_at: i64,
}

/// Query parameters for `GET /api/plugins/memory/observations`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct MemoryObservationsQuery {
    /// Optional observation kind filter (`turn_observed`, `turn_learning`, `task_event`, `signal_event`).
    #[garde(length(min = 1, max = 64))]
    pub kind: Option<String>,
    /// Maximum number of observations to return (`1..=100`, defaults to `25`).
    #[garde(range(min = 1, max = 100))]
    pub limit: Option<usize>,
}

/// Response returned by `GET /api/plugins/memory/observations`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryObservationsResponse {
    /// Persisted observations, newest first.
    pub observations: Vec<MemoryObservationView>,
}

/// Workspace-wide response returned by `GET /api/plugins/memory/summary`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemorySummaryResponse {
    /// Canonical plugin identifier (`"memory"`).
    pub plugin_id: String,
    /// Current Memory plugin configuration.
    pub config: MemoryConfigView,
    /// Context-folder facts breakdown.
    pub facts: MemoryFactsStatsView,
    /// Learning rules and correction counts.
    pub learning: MemoryLearningStatsView,
    /// Recall index statistics.
    pub recall: MemoryRecallStatsView,
    /// Synthesized prompt profile preview.
    pub profile: MemoryProfilePreviewView,
    /// Total curated memory cues stored.
    pub cues_count: usize,
    /// Total recorded observations stored.
    pub observations_count: usize,
    /// Total `ContextFrame` items served via `before_turn_context` in this process.
    pub context_frames_served: u64,
    /// Total completed turns observed via `after_turn` in this process.
    pub turns_observed: u64,
    /// Total task lifecycle events observed via `on_task_event` in this process.
    pub task_events_observed: u64,
    /// Total inbound signals observed via `on_signal_event` in this process.
    pub signal_events_observed: u64,
    /// Total recall searches observed in this process.
    pub searches_observed: u64,
    /// Total past-conversation snippets recalled into turns in this process.
    #[serde(default)]
    pub episodes_pushed: u64,
    /// Grounding and truth-maintenance revision telemetry.
    #[serde(default)]
    pub cognition: MemoryCognitionSummaryView,
    /// `ConceptGraph` and FSRS-5 retention telemetry (`opensecond-mnemonic`).
    #[serde(default)]
    pub mnemonic: MemoryMnemonicSummaryView,
    /// Curated cues, highest priority first.
    pub active_cues: Vec<MemoryCueView>,
    /// Recent observations, newest first.
    pub recent_observations: Vec<MemoryObservationView>,
}

/// Query parameters for `GET /api/plugins/memory/profile`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct MemoryProfileQuery {
    /// Optional project name to compute the project-specific profile slice.
    #[garde(length(min = 1, max = 200))]
    pub project: Option<String>,
    /// Optional ADR 0045 Space partition filter.
    #[garde(range(min = 1))]
    pub space_id: Option<i64>,
    /// Whether to persist a profile snapshot in `plugin_memory_profile_snapshots`.
    #[garde(skip)]
    pub persist_snapshot: Option<bool>,
}

/// Response returned by `GET /api/plugins/memory/profile`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryProfileResponse {
    /// ISO local date (`YYYY-MM-DD`).
    pub day: String,
    /// Estimated token cost (`chars / 4`) of `profile_markdown`.
    pub estimated_tokens: usize,
    /// Number of eligible facts included or considered today.
    pub eligible_facts: usize,
    /// Rendered owner profile markdown body.
    pub profile_markdown: String,
    /// Rendered project-scoped slice, if `project` was supplied and matched facts.
    pub project_slice: String,
    /// Full prompt section string formatted as `ProfileService::for_prompt`.
    pub prompt_section: String,
    /// Snapshot identifier when `persistSnapshot=true` saved a row.
    pub snapshot_id: Option<String>,
}

/// Request body for `POST /api/plugins/memory/search`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRecallSearchRequest {
    /// Natural-language or keyword search query.
    #[garde(length(min = 1, max = 500))]
    pub query: String,
    /// Maximum hits (`1..=30`, defaults to `8`).
    #[garde(range(min = 1, max = 30))]
    pub limit: Option<usize>,
    /// Optional source filter (`fact`, `note`, `chat`, `task`, `voice`, `session`, `summary`).
    #[garde(length(min = 1, max = 32))]
    pub source: Option<String>,
    /// Optional inclusive lower date/timestamp bound (`YYYY-MM-DD` or RFC 3339).
    #[garde(length(min = 1, max = 64))]
    pub since: Option<String>,
    /// Optional inclusive upper date/timestamp bound (`YYYY-MM-DD` or RFC 3339).
    #[garde(length(min = 1, max = 64))]
    pub until: Option<String>,
    /// Whether to exclude owner quick notes from results.
    #[garde(skip)]
    pub without_notes: Option<bool>,
    /// Only the chat said in this room (its id).
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// Optional ADR 0045 Space partition filter (plus globally shared items).
    #[garde(range(min = 1))]
    pub space_id: Option<i64>,
}

/// Single ranked hit returned by `POST /api/plugins/memory/search`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRecallHitView {
    /// Indexed document piece id.
    pub id: i64,
    /// Source kind (`fact`, `note`, `chat`, `task`, `voice`, `session`, `summary`).
    pub source: String,
    /// Source-local reference string.
    pub reference: String,
    /// Hit title.
    pub title: String,
    /// Hit text snippet.
    pub text: String,
    /// Source location pointer (`chat #12`, `fact people/ada`, etc.).
    pub place: String,
    /// ADR 0034 trust classification (`owner`, `assistant`, `fact`, `unconfirmed`, `third-party`, `record`).
    pub trust: String,
    /// ISO 8601 timestamp, if present.
    pub at: Option<String>,
    /// ADR 0045 Space partition owning this hit, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
    /// Live FSRS-5 retrievability in `[0.0, 1.0]` when the hit is tracked by retention scheduling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrievability: Option<f64>,
    /// `ConceptGraph` neighbor boost applied during recall re-ranking, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_boost: Option<f64>,
}

/// Response returned by `POST /api/plugins/memory/search`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRecallSearchResponse {
    /// Executed search query.
    pub query: String,
    /// Whether semantic vector search ran alongside keyword BM25.
    pub meaning: bool,
    /// Total indexed pieces searched.
    pub indexed: u64,
    /// Indexed pieces carrying vectors.
    pub embedded: usize,
    /// End-to-end search latency in milliseconds.
    pub latency_ms: u64,
    /// Ranked, deduplicated recall hits.
    pub hits: Vec<MemoryRecallHitView>,
}

/// Query parameters for `GET /api/plugins/memory/graph`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphQuery {
    /// Optional ADR 0045 Space partition filter (includes globally shared concepts).
    #[garde(range(min = 1))]
    pub space_id: Option<i64>,
    /// Optional focal concept identifier (`category/slug` or `concept-id`) for neighborhood extraction.
    #[garde(length(min = 1, max = 200))]
    pub concept_id: Option<String>,
    /// Maximum undirected hops around `conceptId` (`1..=4`, defaults to `1`).
    #[garde(range(min = 1, max = 4))]
    pub max_hops: Option<usize>,
}

/// Concept node rendered by `GET /api/plugins/memory/graph`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConceptNodeView {
    /// Concept identifier (`category/slug` for synced facts, or custom slug).
    pub concept_id: String,
    /// Canonical partition scope (`"space:<id>"` or `"global"`).
    pub scope_id: String,
    /// ADR 0045 Space identifier owning this concept (`None` when globally shared).
    pub space_id: Option<i64>,
    /// Whether this concept is shared across Spaces.
    pub shared: bool,
    /// Linked context-folder fact id when backed by a fact.
    pub fact_id: Option<String>,
    /// Human-readable title.
    pub title: String,
    /// Core explanation or mental model.
    pub intuition: String,
    /// Optional formal anchor or invariant.
    pub formal_anchor: Option<String>,
    /// Optional boundary condition or failure mode.
    pub where_it_breaks: Option<String>,
    /// Topic tags.
    pub topics: Vec<String>,
    /// Instantaneous FSRS-5 retrievability in `[0.0, 1.0]`, if reviewed.
    pub retrievability: Option<f64>,
    /// FSRS-5 health band (`new`, `solid`, `fading`, `due`).
    pub health: String,
    /// Whether live retrievability or ignore outcomes crossed the priority-drop threshold.
    pub below_threshold: bool,
    /// Whether all transitive `requires` prerequisites meet the readiness floor.
    pub prerequisites_ready: bool,
    /// Transitive prerequisite concept ids currently below the readiness floor.
    pub unready_prerequisites: Vec<String>,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: i64,
}

/// Directed typed edge rendered by `GET /api/plugins/memory/graph` and `POST /api/plugins/memory/graph/links`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConceptLinkView {
    /// Canonical partition scope (`"space:<id>"` or `"global"`).
    pub scope_id: String,
    /// ADR 0045 Space identifier owning this edge (`None` when globally shared).
    pub space_id: Option<i64>,
    /// Whether this edge belongs to the shared global partition.
    pub shared: bool,
    /// Source concept identifier.
    pub from_concept_id: String,
    /// Target concept identifier.
    pub to_concept_id: String,
    /// Typed relationship (`requires`, `solves`, `contrasts_with`, `part_of`, `extends`).
    pub kind: String,
    /// Edge association weight (`0.1..=2.0`) used for `ConceptGraph` recall boost.
    pub weight: f64,
    /// Optional rationale explaining the link.
    pub rationale: Option<String>,
    /// Creation timestamp in Unix seconds.
    pub created_at: i64,
    /// Last update timestamp in Unix seconds.
    pub updated_at: i64,
}

/// Response returned by `GET /api/plugins/memory/graph`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphResponse {
    /// Active partition filter scope (`"space:<id>"`), if filtered by `spaceId`.
    pub scope_id: Option<String>,
    /// Active Space filter, if supplied.
    pub space_id: Option<i64>,
    /// Focal concept id when `conceptId` was supplied.
    pub center_concept_id: Option<String>,
    /// Whether the visible `requires` subgraph contains a directed cycle.
    pub has_prerequisite_cycle: bool,
    /// Concept nodes visible in the queried partition/neighborhood.
    pub nodes: Vec<MemoryConceptNodeView>,
    /// Directed typed links visible in the queried partition/neighborhood.
    pub links: Vec<MemoryConceptLinkView>,
}

/// Request body for `POST /api/plugins/memory/graph/links`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphLinkRequest {
    /// Origin concept identifier (`category/slug` or concept slug).
    #[garde(length(min = 1, max = 200))]
    pub from_concept_id: String,
    /// Target concept identifier (`category/slug` or concept slug).
    #[garde(length(min = 1, max = 200))]
    pub to_concept_id: String,
    /// Semantic link kind (`requires`, `solves`, `contrasts_with`, `part_of`, `extends`).
    #[garde(length(min = 1, max = 32))]
    pub kind: String,
    /// Optional association weight (`0.1..=2.0`, defaults to `1.0`).
    #[garde(range(min = 0.1, max = 2.0))]
    pub weight: Option<f64>,
    /// Optional rationale explaining why the concepts are linked.
    #[garde(length(min = 1, max = 500))]
    pub rationale: Option<String>,
    /// ADR 0045 Space identifier owning this link (`None` defaults to Personal Space `1` unless `shared`).
    #[garde(range(min = 1))]
    pub space_id: Option<i64>,
    /// Whether this link belongs to the global shared partition.
    #[garde(skip)]
    pub shared: Option<bool>,
    /// Optional title to auto-create `fromConceptId` if absent in this Space.
    #[garde(length(min = 1, max = 200))]
    pub from_title: Option<String>,
    /// Optional title to auto-create `toConceptId` if absent in this Space.
    #[garde(length(min = 1, max = 200))]
    pub to_title: Option<String>,
}

/// Query parameters for `GET /api/plugins/memory/retention`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRetentionQuery {
    /// Optional ADR 0045 Space partition filter (includes globally shared items).
    #[garde(range(min = 1))]
    pub space_id: Option<i64>,
    /// When set, filter to items above (`false`) or below (`true`) the priority-drop threshold.
    #[garde(skip)]
    pub below_threshold: Option<bool>,
    /// Optional FSRS-5 health filter (`new`, `solid`, `fading`, `due`).
    #[garde(length(min = 1, max = 32))]
    pub health: Option<String>,
    /// Maximum number of items returned (`1..=200`, defaults to `50`).
    #[garde(range(min = 1, max = 200))]
    pub limit: Option<usize>,
}

/// Live FSRS-5 retention state view returned by `GET /api/plugins/memory/retention`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRetentionItemView {
    /// Tracked item identifier (fact id or concept id).
    pub item_id: String,
    /// Canonical partition scope (`"space:<id>"` or `"global"`).
    pub scope_id: String,
    /// ADR 0045 Space identifier (`None` when globally shared).
    pub space_id: Option<i64>,
    /// Whether this item is globally shared across Spaces.
    pub shared: bool,
    /// Linked context-folder fact id, if backed by a fact.
    pub fact_id: Option<String>,
    /// Human-readable title.
    pub title: String,
    /// FSRS-5 Difficulty in `[1.0, 10.0]`, if reviewed.
    pub difficulty: Option<f64>,
    /// FSRS-5 Stability in days (interval at `R = 0.90`), if reviewed.
    pub stability_days: Option<f64>,
    /// Live FSRS-5 Retrievability in `[0.0, 1.0]` evaluated at query time.
    pub retrievability: Option<f64>,
    /// FSRS-5 health classification (`new`, `solid`, `fading`, `due`).
    pub health: String,
    /// Configured retrievability threshold below which the item drops priority.
    pub priority_floor: f64,
    /// Whether live retrievability or ignore outcomes crossed the drop threshold.
    pub below_threshold: bool,
    /// Total FSRS-5 reviews recorded for this item.
    pub review_count: u32,
    /// Total FSRS-5 lapses (`again` / `ignore` after initial review).
    pub lapses: u32,
    /// Consecutive explicit `ignore` outcomes since last positive confirmation/boost.
    pub ignore_count: u32,
    /// Total manual `boost` actions recorded.
    pub manual_boost_count: u32,
    /// Most recent outcome (`boost`, `easy`, `good`, `hard`, `again`, `ignore`).
    pub last_outcome: Option<String>,
    /// Unix timestamp of the most recent review.
    pub last_review_at: Option<i64>,
    /// Projected Unix timestamp when retrievability hits desired retention (`0.90`).
    pub next_due_at: Option<i64>,
    /// Days overdue past `nextDueAt` (`0.0` if not overdue).
    pub overdue_days: f64,
}

/// Response returned by `GET /api/plugins/memory/retention`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRetentionResponse {
    /// Retention items ordered by urgency (below-threshold & lowest retrievability first).
    pub items: Vec<MemoryRetentionItemView>,
    /// Total matching items across the queried filter.
    pub total: usize,
    /// Count of matching items currently below the priority-drop threshold.
    pub below_threshold_count: usize,
    /// Count of matching items currently in `due` health.
    pub due_count: usize,
}

/// Request body for `POST /api/plugins/memory/retention/{item_id}/review`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRetentionReviewRequest {
    /// Review outcome (`boost`, `easy`, `good`, `hard`, `again`, `ignore`).
    #[garde(length(min = 1, max = 32))]
    pub outcome: String,
    /// Optional Space scope guard; when supplied, items outside this Space return 404.
    #[garde(range(min = 1))]
    pub space_id: Option<i64>,
    /// Optional updated retrievability priority-drop threshold (`0.05..=0.95`).
    #[garde(range(min = 0.05, max = 0.95))]
    pub priority_floor: Option<f64>,
    /// Optional concise learner/operator review note.
    #[garde(length(min = 1, max = 500))]
    pub note: Option<String>,
}

/// Response returned by `POST /api/plugins/memory/retention/{item_id}/review`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRetentionReviewResponse {
    /// Recorded review audit identifier.
    pub review_id: String,
    /// Updated retention item state after applying the FSRS-5 review.
    pub item: MemoryRetentionItemView,
    /// Normalized outcome applied (`boost`, `easy`, `good`, `hard`, `again`, `ignore`).
    pub outcome: String,
    /// FSRS-5 grade applied (`Easy`, `Good`, `Hard`, `Again`).
    pub rating: String,
    /// Elapsed days since previous review (`0.0` on initial encounter).
    pub elapsed_days: f64,
    /// Predicted retrievability right before this review.
    pub retrievability_before: f64,
    /// Scheduled interval in days until retrievability reaches `0.90`.
    pub next_interval_days: f64,
    /// Ratio `new_stability / previous_stability`, if previously reviewed.
    pub stability_ratio: Option<f64>,
    /// Review timestamp in Unix seconds.
    pub reviewed_at: i64,
}
