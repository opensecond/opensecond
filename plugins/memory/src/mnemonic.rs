//! Space-partitioned `ConceptGraph` and FSRS-5 DSR retention engine (`opensecond-mnemonic`)
//! for `MemoryPlugin`.
//!
//! Coordinates:
//! - ADR 0045 Space / `ScopeId` memory partitions (`"space:<id>"` or `"global"`);
//! - Zettelkasten typed concept links (`requires`, `solves`, `contrasts_with`, `part_of`, `extends`),
//!   cycle-safe prerequisite readiness checks, and 1-hop neighborhood expansion;
//! - FSRS-5 Difficulty/Stability/Retrievability scheduling, live forgetting-curve evaluation,
//!   priority-drop threshold detection (`below_threshold`), and manual boost vs. ignore outcomes.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::SpaceId;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::forget::Tombstone;
use opensecond_mnemonic::{
    Concept, ConceptGraph, ConceptHealth, ConceptId, ConceptLink, ConceptState, LinkKind,
    MemoryState, Parameters, QueuePolicy, Rating, SECONDS_PER_DAY, ScopeId, SourceRef, Timestamp,
    fsrs, queue,
};
use serde::{Deserialize, Serialize};

use crate::dto::{
    MemoryConceptLinkView, MemoryConceptNodeView, MemoryGraphLinkRequest, MemoryGraphResponse,
    MemoryMnemonicSummaryView, MemoryRetentionItemView, MemoryRetentionResponse,
    MemoryRetentionReviewResponse,
};

/// Canonical Personal Space identifier (`SpaceId::PERSONAL = 1`).
pub const PERSONAL_SPACE_ID: i64 = SpaceId::PERSONAL.get();
/// Canonical shared global partition scope identifier.
pub const GLOBAL_SCOPE_ID: &str = "global";
/// Default retrievability priority-drop threshold (`0.50`).
pub const DEFAULT_PRIORITY_FLOOR: f64 = 0.50;
/// Maximum consecutive explicit ignores before an item drops below priority threshold even while
/// retrievability remains high.
const IGNORE_DROP_COUNT: u32 = 3;

/// Valid typed `ConceptLink` relationships accepted by `ConceptGraph` routes and MCP tools.
pub const VALID_LINK_KINDS: &[&str] =
    &["requires", "solves", "contrasts_with", "part_of", "extends"];

/// Valid retention review outcomes accepted by retention routes and MCP tools.
pub const VALID_REVIEW_OUTCOMES: &[&str] = &["boost", "easy", "good", "hard", "again", "ignore"];

/// Valid FSRS-5 health bands accepted on `GET /api/plugins/memory/retention`.
pub const VALID_RETENTION_HEALTHS: &[&str] = &["new", "solid", "fading", "due"];

/// Domain error surfaced by [`MemoryMnemonic`] operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MnemonicOpError {
    NotFound(String),
    BadRequest(String),
}

/// Persisted `ConceptGraph` node record (`plugin_memory_concepts`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredConcept {
    /// Partition scope identifier (`"space:<id>"` or `"global"`).
    pub scope_id: String,
    /// Concept identifier (`category/slug` for synced facts, or custom slug).
    pub concept_id: String,
    /// Owning Space id (`None` when `shared` is true).
    pub space_id: Option<i64>,
    /// Whether this concept is shared across all Spaces.
    pub shared: bool,
    /// Linked context-folder fact id, if backed by a fact.
    pub fact_id: Option<String>,
    /// Human-readable title.
    pub title: String,
    /// Core explanation / mental model.
    pub intuition: String,
    /// Optional formal anchor or invariant.
    pub formal_anchor: Option<String>,
    /// Optional failure boundary or edge condition.
    pub where_it_breaks: Option<String>,
    /// Topic tags.
    pub topics: Vec<String>,
    /// Source locator strings.
    pub sources: Vec<String>,
    /// Creation time in Unix seconds.
    pub created_at: i64,
    /// Last update time in Unix seconds.
    pub updated_at: i64,
}

impl StoredConcept {
    /// Converts into `opensecond_mnemonic::Concept`.
    #[must_use]
    pub fn to_mnemonic(&self) -> Concept {
        let mut concept = Concept::new(
            self.concept_id.as_str(),
            self.scope_id.as_str(),
            self.title.as_str(),
            self.intuition.as_str(),
            Timestamp::from_unix_secs(self.created_at),
        )
        .with_topics(self.topics.iter().cloned());
        concept.updated_at = Timestamp::from_unix_secs(self.updated_at);
        if let Some(anchor) = &self.formal_anchor {
            concept = concept.with_formal_anchor(anchor.as_str());
        }
        if let Some(breaks) = &self.where_it_breaks {
            concept = concept.with_where_it_breaks(breaks.as_str());
        }
        for src in &self.sources {
            concept = concept.with_source(SourceRef::new(src.as_str()));
        }
        concept
    }
}

/// Persisted typed `ConceptGraph` link record (`plugin_memory_concept_links`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredConceptLink {
    /// Partition scope identifier (`"space:<id>"` or `"global"`).
    pub scope_id: String,
    /// Origin concept identifier.
    pub from_concept_id: String,
    /// Target concept identifier.
    pub to_concept_id: String,
    /// Relationship kind label (`requires`, `solves`, `contrasts_with`, `part_of`, `extends`).
    pub kind: String,
    /// Association weight in `0.1..=2.0`.
    pub weight: f64,
    /// Optional human rationale.
    pub rationale: Option<String>,
    /// Owning Space id (`None` when `shared` is true).
    pub space_id: Option<i64>,
    /// Whether this link belongs to the global shared partition.
    pub shared: bool,
    /// Creation time in Unix seconds.
    pub created_at: i64,
    /// Last update time in Unix seconds.
    pub updated_at: i64,
}

impl StoredConceptLink {
    /// Converts into `opensecond_mnemonic::ConceptLink`.
    #[must_use]
    pub fn to_mnemonic(&self) -> Option<ConceptLink> {
        let kind = parse_link_kind(&self.kind)?;
        let mut link = ConceptLink::new(
            self.scope_id.as_str(),
            self.from_concept_id.as_str(),
            self.to_concept_id.as_str(),
            kind,
            Timestamp::from_unix_secs(self.created_at),
        );
        if let Some(rationale) = &self.rationale {
            link = link.with_rationale(rationale.as_str());
        }
        Some(link)
    }

    fn to_view(&self) -> MemoryConceptLinkView {
        MemoryConceptLinkView {
            scope_id: self.scope_id.clone(),
            space_id: effective_stored_space(self.space_id, self.shared),
            shared: self.shared,
            from_concept_id: self.from_concept_id.clone(),
            to_concept_id: self.to_concept_id.clone(),
            kind: self.kind.clone(),
            weight: self.weight,
            rationale: self.rationale.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

/// Persisted FSRS-5 scheduling state record (`plugin_memory_retention_states`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredRetentionState {
    /// Tracked item identifier (fact id or concept id).
    pub item_id: String,
    /// Partition scope identifier (`"space:<id>"` or `"global"`).
    pub scope_id: String,
    /// Owning Space id (`None` when `shared` is true).
    pub space_id: Option<i64>,
    /// Whether this item is globally shared across Spaces.
    pub shared: bool,
    /// Linked context-folder fact id, if applicable.
    pub fact_id: Option<String>,
    /// Display title.
    pub title: String,
    /// FSRS-5 Difficulty in `[1.0, 10.0]`.
    pub difficulty: Option<f64>,
    /// FSRS-5 Stability in days.
    pub stability: Option<f64>,
    /// Retrievability immediately before the latest review.
    pub last_retrievability: Option<f64>,
    /// Unix timestamp of the latest review.
    pub last_review_at: Option<i64>,
    /// Projected Unix timestamp when retrievability hits desired retention.
    pub next_due_at: Option<i64>,
    /// Total reviews completed.
    pub review_count: u32,
    /// Total FSRS-5 lapses (`again` / `ignore` after initial review).
    pub lapses: u32,
    /// Consecutive explicit `ignore` outcomes since last positive recall/boost.
    pub ignore_count: u32,
    /// Total manual `boost` actions recorded.
    pub manual_boost_count: u32,
    /// Retrievability threshold below which priority drops.
    pub priority_floor: f64,
    /// Persisted threshold flag (`below_threshold`).
    pub below_threshold: bool,
    /// Most recent outcome label.
    pub last_outcome: Option<String>,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: i64,
}

impl StoredRetentionState {
    /// Converts into `opensecond_mnemonic::ConceptState`.
    #[must_use]
    pub fn to_concept_state(&self) -> ConceptState {
        let memory = match (self.difficulty, self.stability) {
            (Some(difficulty), Some(stability))
                if difficulty.is_finite() && stability.is_finite() && stability > 0.0 =>
            {
                Some(MemoryState {
                    difficulty,
                    stability,
                })
            }
            _ => None,
        };
        ConceptState {
            concept_id: ConceptId::new(self.item_id.as_str()),
            scope: ScopeId::new(self.scope_id.as_str()),
            memory,
            last_reviewed_at: self.last_review_at.map(Timestamp::from_unix_secs),
            next_due_at: self.next_due_at.map(Timestamp::from_unix_secs),
            review_count: self.review_count,
            lapse_count: self.lapses,
        }
    }
}

/// Persisted FSRS-5 review audit row (`plugin_memory_retention_reviews`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredRetentionReview {
    /// Unique review audit id.
    pub review_id: String,
    /// Reviewed item id.
    pub item_id: String,
    /// Partition scope identifier.
    pub scope_id: String,
    /// Owning Space id (`None` when globally shared).
    pub space_id: Option<i64>,
    /// Normalized outcome (`boost`, `easy`, `good`, `hard`, `again`, `ignore`).
    pub outcome: String,
    /// Applied FSRS-5 rating (`Easy`, `Good`, `Hard`, `Again`).
    pub rating: String,
    /// Days elapsed since prior review (`0.0` on initial encounter).
    pub elapsed_days: f64,
    /// Retrievability immediately before this review.
    pub retrievability_before: f64,
    /// Updated FSRS-5 Difficulty after review.
    pub difficulty_after: f64,
    /// Updated FSRS-5 Stability (in days) after review.
    pub stability_after: f64,
    /// Next interval in days to desired retention.
    pub scheduled_interval_days: f64,
    /// Optional learner/operator note.
    pub note: Option<String>,
    /// Timestamp in Unix seconds.
    pub reviewed_at: i64,
}

/// Row counts removed from SQLite when forgetting or dropping a fact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MnemonicPurgeCounts {
    /// Concepts deleted from `plugin_memory_concepts`.
    pub concepts: u64,
    /// Links deleted from `plugin_memory_concept_links`.
    pub links: u64,
    /// Retention states deleted from `plugin_memory_retention_states`.
    pub retention_states: u64,
    /// Review audit entries deleted from `plugin_memory_retention_reviews`.
    pub retention_reviews: u64,
}

/// Lightweight per-fact FSRS-5 snapshot cached in memory for O(1) enrichment and turn-context
/// priority evaluation without touching SQLite.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FactRetentionSnapshot {
    /// Tracked item identifier (`fact.id`).
    pub item_id: String,
    /// Partition scope identifier (`"space:<id>"` or `"global"`).
    pub scope_id: String,
    /// Owning Space id (`None` when `shared`).
    pub space_id: Option<i64>,
    /// Whether this item is globally shared across Spaces.
    pub shared: bool,
    /// Stored FSRS-5 difficulty.
    pub difficulty: Option<f64>,
    /// Stored FSRS-5 stability in days.
    pub stability_days: Option<f64>,
    /// Latest review timestamp in Unix seconds.
    pub last_review_at: Option<i64>,
    /// Retrievability evaluated when the snapshot was built.
    pub retrievability: Option<f64>,
    /// Health classification (`new`, `solid`, `fading`, `due`).
    pub health: String,
    /// Configured priority-drop floor.
    pub priority_floor: f64,
    /// Whether the item is currently below threshold.
    pub below_threshold: bool,
    /// Consecutive ignore count.
    pub ignore_count: u32,
}

impl FactRetentionSnapshot {
    /// Computes live FSRS-5 retrievability at `now_secs`.
    #[must_use]
    pub fn live_retrievability(&self, now_secs: i64) -> Option<f64> {
        live_retrievability(self.stability_days, self.last_review_at, now_secs)
            .or(self.retrievability)
    }

    /// Evaluates whether the item sits below its forgetting/ignore threshold at `now_secs`.
    #[must_use]
    pub fn is_below_threshold_at(&self, now_secs: i64) -> bool {
        let live_r = self.live_retrievability(now_secs);
        is_below_threshold(live_r, self.priority_floor, self.ignore_count)
    }
}

/// Precomputed Space-scoped 1-hop `ConceptGraph` adjacency cached in `MemoryHotCache` for
/// sub-10ms `before_turn_context` neighbor expansion.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HotGraphSnapshot {
    /// Space-indexed adjacency (`space_id -> (concept_id -> [(neighbor_id, weight)])`).
    pub per_space: BTreeMap<i64, BTreeMap<String, Vec<(String, f64)>>>,
    /// Adjacency among globally shared concepts (`shared == true`), used when a Space has no
    /// private concepts or links of its own yet.
    pub global_only: BTreeMap<String, Vec<(String, f64)>>,
}

impl HotGraphSnapshot {
    /// Returns the Space-isolated 1-hop neighbor adjacency map for `target_space`.
    #[must_use]
    pub fn neighbors_for_space(&self, target_space: i64) -> &BTreeMap<String, Vec<(String, f64)>> {
        self.per_space
            .get(&target_space)
            .unwrap_or(&self.global_only)
    }
}

/// Delta returned by [`MemoryMnemonic::sync_fact`] for SQLite persistence.
#[derive(Clone, Debug)]
pub(crate) struct SyncFactMnemonicDelta {
    pub(crate) concept: StoredConcept,
    pub(crate) removed_old_scope: Option<String>,
    pub(crate) retention: StoredRetentionState,
    pub(crate) review: Option<StoredRetentionReview>,
}

/// Delta returned by [`MemoryMnemonic::add_link`] for SQLite persistence.
#[derive(Clone, Debug)]
pub(crate) struct LinkUpsertResult {
    pub(crate) link: StoredConceptLink,
    pub(crate) created_concepts: Vec<StoredConcept>,
    pub(crate) created_states: Vec<StoredRetentionState>,
    pub(crate) view: MemoryConceptLinkView,
}

/// Delta returned by [`MemoryMnemonic::record_review`] for SQLite persistence.
#[derive(Clone, Debug)]
pub(crate) struct RetentionReviewResult {
    pub(crate) state: StoredRetentionState,
    pub(crate) review: StoredRetentionReview,
    pub(crate) response: MemoryRetentionReviewResponse,
}

/// Per-hit recall scoring boost/retention diagnostics computed by [`MemoryMnemonic`].
#[derive(Clone, Debug, Default)]
pub(crate) struct RecallSignals {
    /// Owning Space id (`None` when globally shared) per fact/concept id.
    pub(crate) spaces: BTreeMap<String, Option<i64>>,
    /// Live FSRS-5 retrievability per fact id.
    pub(crate) retrievabilities: BTreeMap<String, f64>,
    /// Whether each fact id is currently below threshold.
    pub(crate) below_threshold: BTreeMap<String, bool>,
    /// `ConceptGraph` neighbor boost per fact id.
    pub(crate) graph_boosts: BTreeMap<String, f64>,
}

/// Canonical `ScopeId` string (`"global"` when `shared`, otherwise `"space:<id>"`).
#[must_use]
pub fn canonical_scope_id(space_id: Option<i64>, shared: bool) -> ScopeId {
    if shared {
        ScopeId::new(GLOBAL_SCOPE_ID)
    } else {
        ScopeId::new(format!("space:{}", effective_space(space_id)))
    }
}

/// Resolves an optional Space id to a concrete positive Space (`PERSONAL_SPACE_ID` when absent).
#[must_use]
pub fn effective_space(space_id: Option<i64>) -> i64 {
    space_id.filter(|&id| id > 0).unwrap_or(PERSONAL_SPACE_ID)
}

fn is_sensitive_concept(
    concept: &StoredConcept,
    excluded_fact_ids: &std::collections::HashSet<String>,
) -> bool {
    let is_sensitive_id = |id: &str| {
        excluded_fact_ids.contains(id)
            || opensecond_core::memory::facts::SENSITIVE
                .iter()
                .any(|cat| id.starts_with(cat) && id.as_bytes().get(cat.len()) == Some(&b'/'))
    };
    is_sensitive_id(&concept.concept_id)
        || concept.fact_id.as_deref().is_some_and(is_sensitive_id)
        || concept
            .topics
            .iter()
            .any(|t| opensecond_core::memory::facts::SENSITIVE.contains(&t.as_str()))
}

fn effective_stored_space(space_id: Option<i64>, shared: bool) -> Option<i64> {
    if shared {
        None
    } else {
        Some(effective_space(space_id))
    }
}

/// Returns `true` when an item in `(space_id, shared)` is visible inside `target_space`.
#[must_use]
pub fn visible_in_space(space_id: Option<i64>, shared: bool, target_space: i64) -> bool {
    shared || effective_space(space_id) == target_space
}

/// Parses a typed `ConceptLink` relationship string (`requires`, `solves`, `contrasts_with`,
/// `part_of`, `extends`).
#[must_use]
pub fn parse_link_kind(raw: &str) -> Option<LinkKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "requires" => Some(LinkKind::Requires),
        "solves" => Some(LinkKind::Solves),
        "contrasts_with" | "contrasts-with" | "contrastswith" => Some(LinkKind::ContrastsWith),
        "part_of" | "part-of" | "partof" => Some(LinkKind::PartOf),
        "extends" => Some(LinkKind::Extends),
        _ => None,
    }
}

/// Canonical wire string for [`LinkKind`].
#[must_use]
pub const fn link_kind_str(kind: LinkKind) -> &'static str {
    match kind {
        LinkKind::Requires => "requires",
        LinkKind::Solves => "solves",
        LinkKind::ContrastsWith => "contrasts_with",
        LinkKind::PartOf => "part_of",
        LinkKind::Extends => "extends",
    }
}

/// Parses a review outcome (`boost`, `easy`, `good`, `hard`, `again`, `ignore`) into its
/// normalized outcome name and FSRS-5 [`Rating`].
#[must_use]
pub fn parse_review_outcome(raw: &str) -> Option<(&'static str, Rating)> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "boost" => Some(("boost", Rating::Easy)),
        "easy" => Some(("easy", Rating::Easy)),
        "good" => Some(("good", Rating::Good)),
        "hard" => Some(("hard", Rating::Hard)),
        "again" => Some(("again", Rating::Again)),
        "ignore" => Some(("ignore", Rating::Again)),
        _ => None,
    }
}

/// Canonical wire string for [`ConceptHealth`].
#[must_use]
pub const fn health_str(health: ConceptHealth) -> &'static str {
    match health {
        ConceptHealth::New => "new",
        ConceptHealth::Solid => "solid",
        ConceptHealth::Fading => "fading",
        ConceptHealth::Due => "due",
    }
}

/// Computes live FSRS-5 retrievability $R(t, S)$ at `now_secs`.
#[must_use]
pub fn live_retrievability(
    stability_days: Option<f64>,
    last_review_at: Option<i64>,
    now_secs: i64,
) -> Option<f64> {
    let stability = stability_days.filter(|s| s.is_finite() && *s > 0.0)?;
    let last = last_review_at?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "Unix epoch second deltas fit well within 53-bit f64 precision for day intervals"
    )]
    let elapsed_days = ((now_secs - last).max(0) as f64) / SECONDS_PER_DAY;
    Some(fsrs::retrievability(elapsed_days, stability))
}

/// Evaluates whether an item has crossed the forgetting or ignore priority-drop threshold.
#[must_use]
pub fn is_below_threshold(live_r: Option<f64>, priority_floor: f64, ignore_count: u32) -> bool {
    let decayed = live_r.is_some_and(|r| r < priority_floor);
    let ignored_out = ignore_count >= IGNORE_DROP_COUNT;
    decayed || ignored_out
}

/// Stateful coordinator managing Space-partitioned `ConceptGraph` nodes/edges and FSRS-5
/// retention scheduling inside `MemoryPlugin`.
#[derive(Clone, Debug)]
pub struct MemoryMnemonic {
    concepts: BTreeMap<(String, String), StoredConcept>,
    links: BTreeMap<(String, String, String, String), StoredConceptLink>,
    retention: BTreeMap<String, StoredRetentionState>,
    reviews_recorded: usize,
    params: Parameters,
    policy: QueuePolicy,
}

impl Default for MemoryMnemonic {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryMnemonic {
    /// Creates an empty [`MemoryMnemonic`] configured with canonical FSRS-5 defaults.
    #[must_use]
    pub fn new() -> Self {
        Self {
            concepts: BTreeMap::new(),
            links: BTreeMap::new(),
            retention: BTreeMap::new(),
            reviews_recorded: 0,
            params: Parameters::default(),
            policy: QueuePolicy::default(),
        }
    }

    /// Hydrates in-memory state from durable SQLite rows during plugin initialization.
    pub fn load_from(
        &mut self,
        concepts: Vec<StoredConcept>,
        links: Vec<StoredConceptLink>,
        states: Vec<StoredRetentionState>,
        reviews_recorded: usize,
    ) {
        self.concepts.clear();
        for concept in concepts {
            self.concepts.insert(
                (concept.scope_id.clone(), concept.concept_id.clone()),
                concept,
            );
        }
        self.links.clear();
        for link in links {
            self.links.insert(
                (
                    link.scope_id.clone(),
                    link.from_concept_id.clone(),
                    link.to_concept_id.clone(),
                    link.kind.clone(),
                ),
                link,
            );
        }
        self.retention.clear();
        for state in states {
            self.retention.insert(state.item_id.clone(), state);
        }
        self.reviews_recorded = reviews_recorded;
    }

    /// Returns `true` when `fact_id` already has a tracked concept or retention entry.
    #[must_use]
    pub fn has_fact(&self, fact_id: &str) -> bool {
        self.retention.contains_key(fact_id)
            || self
                .concepts
                .keys()
                .any(|(_, concept_id)| concept_id == fact_id)
    }

    /// Synchronizes a context-folder [`Fact`] into its Space-scoped `ConceptGraph` node and FSRS-5
    /// retention record.
    #[expect(
        clippy::too_many_lines,
        reason = "synchronizes ConceptGraph node metadata, FSRS-5 initial rating, and owner confirmation review"
    )]
    pub(crate) fn sync_fact(
        &mut self,
        fact: &Fact,
        is_confirmation: bool,
        now_secs: i64,
    ) -> SyncFactMnemonicDelta {
        let scope_id = canonical_scope_id(fact.space_id, fact.shared)
            .as_str()
            .to_owned();
        let stored_space = effective_stored_space(fact.space_id, fact.shared);

        let existing_key = self
            .concepts
            .iter()
            .find(|(_, c)| c.concept_id == fact.id || c.fact_id.as_deref() == Some(&fact.id))
            .map(|(k, _)| k.clone());
        let mut removed_old_scope = None;
        let prev_created = existing_key
            .as_ref()
            .and_then(|k| self.concepts.get(k))
            .map_or(now_secs, |c| c.created_at);
        if let Some(old_key) = existing_key
            && old_key.0 != scope_id
        {
            self.concepts.remove(&old_key);
            removed_old_scope = Some(old_key.0);
        }

        let title = if fact.title.trim().is_empty() {
            fact.id.clone()
        } else {
            fact.title.trim().to_owned()
        };
        let intuition_raw = [
            Some(fact.text.trim()).filter(|s| !s.is_empty()),
            fact.now.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
        let intuition = if intuition_raw.is_empty() {
            title.clone()
        } else {
            intuition_raw
        };
        let mut topics = vec![fact.category.clone()];
        if let Some(project) = fact.project.as_deref().filter(|p| !p.trim().is_empty()) {
            topics.push(project.trim().to_owned());
        }
        let mut sources = vec![format!("fact:{}", fact.id)];
        if !fact.source.trim().is_empty() {
            sources.push(fact.source.trim().to_owned());
        }

        let concept = StoredConcept {
            scope_id: scope_id.clone(),
            concept_id: fact.id.clone(),
            space_id: stored_space,
            shared: fact.shared,
            fact_id: Some(fact.id.clone()),
            title: title.clone(),
            intuition,
            formal_anchor: None,
            where_it_breaks: fact.valid.clone(),
            topics,
            sources,
            created_at: prev_created,
            updated_at: now_secs,
        };
        self.concepts
            .insert((scope_id.clone(), fact.id.clone()), concept.clone());

        let parsed_updated = fact
            .updated
            .parse::<jiff::Timestamp>()
            .ok()
            .map_or(now_secs, |t| t.as_second().min(now_secs));

        let mut recorded_review = None;
        let retention = match self.retention.get(&fact.id).cloned() {
            None => {
                let initial_rating = if fact.profile.as_deref() == Some("pin") {
                    Rating::Easy
                } else if fact.pending {
                    Rating::Hard
                } else {
                    Rating::Good
                };
                let outcome = fsrs::review(None, 0.0, initial_rating, &self.params).ok();
                let (diff, stab, next_due) = match outcome {
                    Some(out) => {
                        let due = Timestamp::from_unix_secs(parsed_updated)
                            .plus_days(out.next_interval_days)
                            .unix_secs();
                        (
                            Some(out.state.difficulty),
                            Some(out.state.stability),
                            Some(due),
                        )
                    }
                    None => (None, None, None),
                };
                let priority_floor = DEFAULT_PRIORITY_FLOOR;
                let live_r = live_retrievability(stab, Some(parsed_updated), now_secs);
                let below_threshold = is_below_threshold(live_r, priority_floor, 0);
                StoredRetentionState {
                    item_id: fact.id.clone(),
                    scope_id,
                    space_id: stored_space,
                    shared: fact.shared,
                    fact_id: Some(fact.id.clone()),
                    title,
                    difficulty: diff,
                    stability: stab,
                    last_retrievability: Some(1.0),
                    last_review_at: Some(parsed_updated),
                    next_due_at: next_due,
                    review_count: 1,
                    lapses: 0,
                    ignore_count: 0,
                    manual_boost_count: 0,
                    priority_floor,
                    below_threshold,
                    last_outcome: Some(if fact.profile.as_deref() == Some("pin") {
                        "easy".to_owned()
                    } else if fact.pending {
                        "hard".to_owned()
                    } else {
                        "good".to_owned()
                    }),
                    updated_at: now_secs,
                }
            }
            Some(mut existing) => {
                existing.scope_id.clone_from(&scope_id);
                existing.space_id = stored_space;
                existing.shared = fact.shared;
                existing.title.clone_from(&title);
                existing.updated_at = now_secs;

                if is_confirmation {
                    let prev_memory = match (existing.difficulty, existing.stability) {
                        (Some(d), Some(s)) if d.is_finite() && s.is_finite() && s > 0.0 => {
                            Some(MemoryState {
                                difficulty: d,
                                stability: s,
                            })
                        }
                        _ => None,
                    };
                    let elapsed = existing.last_review_at.map_or(0.0, |last| {
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "Unix epoch second deltas fit f64 precision for days"
                        )]
                        let days = ((now_secs - last).max(0) as f64) / SECONDS_PER_DAY;
                        days
                    });
                    if let Ok(out) = fsrs::review(prev_memory, elapsed, Rating::Good, &self.params)
                    {
                        existing.difficulty = Some(out.state.difficulty);
                        existing.stability = Some(out.state.stability);
                        existing.last_retrievability = Some(out.retrievability_before);
                        existing.last_review_at = Some(now_secs);
                        existing.next_due_at = Some(
                            Timestamp::from_unix_secs(now_secs)
                                .plus_days(out.next_interval_days)
                                .unix_secs(),
                        );
                        existing.review_count = existing.review_count.saturating_add(1);
                        existing.ignore_count = 0;
                        existing.below_threshold = false;
                        existing.last_outcome = Some("good".to_owned());
                        self.reviews_recorded = self.reviews_recorded.saturating_add(1);
                        recorded_review = Some(StoredRetentionReview {
                            review_id: format!("mrev-confirm-{now_secs}-{}", self.reviews_recorded),
                            item_id: existing.item_id.clone(),
                            scope_id,
                            space_id: stored_space,
                            outcome: "good".to_owned(),
                            rating: Rating::Good.to_string(),
                            elapsed_days: elapsed,
                            retrievability_before: out.retrievability_before,
                            difficulty_after: out.state.difficulty,
                            stability_after: out.state.stability,
                            scheduled_interval_days: out.next_interval_days,
                            note: Some("Confirmed by owner".to_owned()),
                            reviewed_at: now_secs,
                        });
                    }
                }
                existing
            }
        };

        self.retention.insert(fact.id.clone(), retention.clone());

        SyncFactMnemonicDelta {
            concept,
            removed_old_scope,
            retention,
            review: recorded_review,
        }
    }

    /// Adds or updates a typed `ConceptGraph` edge while enforcing strict Space partition isolation.
    ///
    /// # Errors
    ///
    /// Returns [`MnemonicOpError::BadRequest`] on self-links, unknown relationship kinds, invalid
    /// weights, or cross-Space endpoint mismatches; returns [`MnemonicOpError::NotFound`] if an
    /// endpoint is absent without a fallback title.
    pub(crate) fn add_link(
        &mut self,
        req: &MemoryGraphLinkRequest,
        now_secs: i64,
    ) -> Result<LinkUpsertResult, MnemonicOpError> {
        let from_id = normalize_concept_lookup(&req.from_concept_id);
        let to_id = normalize_concept_lookup(&req.to_concept_id);
        if from_id.is_empty() || to_id.is_empty() {
            return Err(MnemonicOpError::BadRequest(
                "concept identifiers cannot be empty".to_owned(),
            ));
        }
        if from_id == to_id {
            return Err(MnemonicOpError::BadRequest(format!(
                "cannot link concept '{from_id}' to itself"
            )));
        }

        let Some(kind) = parse_link_kind(&req.kind) else {
            return Err(MnemonicOpError::BadRequest(format!(
                "unsupported link kind '{}'; expected one of: {}",
                req.kind,
                VALID_LINK_KINDS.join(", ")
            )));
        };
        let weight = req.weight.unwrap_or(1.0);
        if !weight.is_finite() || !(0.1..=2.0).contains(&weight) {
            return Err(MnemonicOpError::BadRequest(
                "weight must be finite and within 0.1..=2.0".to_owned(),
            ));
        }

        let shared = req.shared.unwrap_or(false);
        let target_space = if shared {
            None
        } else {
            Some(effective_space(req.space_id))
        };
        let target_scope = canonical_scope_id(target_space, shared).as_str().to_owned();

        let mut created_concepts = Vec::new();
        let mut created_states = Vec::new();

        self.ensure_link_endpoint(
            &from_id,
            req.from_title.as_deref(),
            &target_scope,
            target_space,
            shared,
            now_secs,
            &mut created_concepts,
            &mut created_states,
        )?;
        self.ensure_link_endpoint(
            &to_id,
            req.to_title.as_deref(),
            &target_scope,
            target_space,
            shared,
            now_secs,
            &mut created_concepts,
            &mut created_states,
        )?;

        let kind_label = link_kind_str(kind).to_owned();
        let key = (
            target_scope.clone(),
            from_id.clone(),
            to_id.clone(),
            kind_label.clone(),
        );
        let created_at = self.links.get(&key).map_or(now_secs, |l| l.created_at);
        let link = StoredConceptLink {
            scope_id: target_scope,
            from_concept_id: from_id,
            to_concept_id: to_id,
            kind: kind_label,
            weight,
            rationale: req
                .rationale
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            space_id: target_space,
            shared,
            created_at,
            updated_at: now_secs,
        };
        self.links.insert(key, link.clone());
        let view = link.to_view();
        Ok(LinkUpsertResult {
            link,
            created_concepts,
            created_states,
            view,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "endpoint verification keeps space isolation, optional auto-creation, and persistence deltas together"
    )]
    fn ensure_link_endpoint(
        &mut self,
        concept_id: &str,
        fallback_title: Option<&str>,
        target_scope: &str,
        target_space: Option<i64>,
        shared: bool,
        now_secs: i64,
        created_concepts: &mut Vec<StoredConcept>,
        created_states: &mut Vec<StoredRetentionState>,
    ) -> Result<(), MnemonicOpError> {
        let in_target = self
            .concepts
            .contains_key(&(target_scope.to_owned(), concept_id.to_owned()));
        if in_target {
            return Ok(());
        }
        let in_global = self
            .concepts
            .contains_key(&(GLOBAL_SCOPE_ID.to_owned(), concept_id.to_owned()));
        if !shared && in_global {
            return Ok(());
        }

        // Refuse cross-Space links when the concept lives in another private Space.
        if let Some((_, foreign)) = self
            .concepts
            .iter()
            .find(|((_, cid), c)| cid == concept_id && c.scope_id != target_scope)
        {
            return Err(MnemonicOpError::BadRequest(format!(
                "cannot link concepts across spaces: '{concept_id}' belongs to '{}', not '{target_scope}'",
                foreign.scope_id
            )));
        }

        let Some(title) = fallback_title.map(str::trim).filter(|t| !t.is_empty()) else {
            return Err(MnemonicOpError::NotFound(format!(
                "concept '{concept_id}' not found in scope '{target_scope}'"
            )));
        };

        let concept = StoredConcept {
            scope_id: target_scope.to_owned(),
            concept_id: concept_id.to_owned(),
            space_id: target_space,
            shared,
            fact_id: None,
            title: title.to_owned(),
            intuition: title.to_owned(),
            formal_anchor: None,
            where_it_breaks: None,
            topics: Vec::new(),
            sources: vec![format!("concept:{concept_id}")],
            created_at: now_secs,
            updated_at: now_secs,
        };
        self.concepts.insert(
            (target_scope.to_owned(), concept_id.to_owned()),
            concept.clone(),
        );
        created_concepts.push(concept);

        if !self.retention.contains_key(concept_id) {
            let state = StoredRetentionState {
                item_id: concept_id.to_owned(),
                scope_id: target_scope.to_owned(),
                space_id: target_space,
                shared,
                fact_id: None,
                title: title.to_owned(),
                difficulty: None,
                stability: None,
                last_retrievability: None,
                last_review_at: None,
                next_due_at: None,
                review_count: 0,
                lapses: 0,
                ignore_count: 0,
                manual_boost_count: 0,
                priority_floor: DEFAULT_PRIORITY_FLOOR,
                below_threshold: false,
                last_outcome: None,
                updated_at: now_secs,
            };
            self.retention.insert(concept_id.to_owned(), state.clone());
            created_states.push(state);
        }

        Ok(())
    }

    /// Applies one FSRS-5 review/boost/ignore outcome to `item_id`.
    ///
    /// # Errors
    ///
    /// Returns [`MnemonicOpError::BadRequest`] on invalid outcomes or priority floors, and
    /// [`MnemonicOpError::NotFound`] if `item_id` does not exist or is invisible in `space_filter`.
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "FSRS-5 review update keeps validation, state transition, threshold update, and audit row atomic"
    )]
    pub(crate) fn record_review(
        &mut self,
        item_id: &str,
        outcome: &str,
        space_filter: Option<i64>,
        priority_floor: Option<f64>,
        note: Option<&str>,
        now_secs: i64,
        review_id: String,
    ) -> Result<RetentionReviewResult, MnemonicOpError> {
        let Some((normalized_outcome, rating)) = parse_review_outcome(outcome) else {
            return Err(MnemonicOpError::BadRequest(format!(
                "unsupported review outcome '{outcome}'; expected one of: {}",
                VALID_REVIEW_OUTCOMES.join(", ")
            )));
        };
        if let Some(floor) = priority_floor
            && (!floor.is_finite() || !(0.05..=0.95).contains(&floor))
        {
            return Err(MnemonicOpError::BadRequest(
                "priorityFloor must be finite and within 0.05..=0.95".to_owned(),
            ));
        }

        let resolved_id = self.resolve_item_id(item_id).ok_or_else(|| {
            MnemonicOpError::NotFound(format!("retention item '{item_id}' not found"))
        })?;
        let mut state = self.retention.get(&resolved_id).cloned().ok_or_else(|| {
            MnemonicOpError::NotFound(format!("retention item '{item_id}' not found"))
        })?;

        if let Some(space) = space_filter
            && !visible_in_space(state.space_id, state.shared, space)
        {
            return Err(MnemonicOpError::NotFound(format!(
                "retention item '{item_id}' not found in space {space}"
            )));
        }

        if let Some(floor) = priority_floor {
            state.priority_floor = floor;
        }

        let prev_memory = match (state.difficulty, state.stability) {
            (Some(d), Some(s)) if d.is_finite() && s.is_finite() && s > 0.0 => Some(MemoryState {
                difficulty: d,
                stability: s,
            }),
            _ => None,
        };
        let elapsed_days = state.last_review_at.map_or(0.0, |last| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "Unix epoch second deltas fit f64 precision for day intervals"
            )]
            let days = ((now_secs - last).max(0) as f64) / SECONDS_PER_DAY;
            days
        });

        let outcome_fsrs =
            fsrs::review(prev_memory, elapsed_days, rating, &self.params).map_err(|err| {
                MnemonicOpError::BadRequest(format!("invalid FSRS-5 review input: {err}"))
            })?;

        state.difficulty = Some(outcome_fsrs.state.difficulty);
        state.stability = Some(outcome_fsrs.state.stability);
        state.last_retrievability = Some(outcome_fsrs.retrievability_before);
        state.last_review_at = Some(now_secs);
        state.next_due_at = Some(
            Timestamp::from_unix_secs(now_secs)
                .plus_days(outcome_fsrs.next_interval_days)
                .unix_secs(),
        );
        state.review_count = state.review_count.saturating_add(1);
        if prev_memory.is_some() && rating == Rating::Again {
            state.lapses = state.lapses.saturating_add(1);
        }
        match normalized_outcome {
            "ignore" => {
                state.ignore_count = state.ignore_count.saturating_add(1);
            }
            "boost" => {
                state.ignore_count = 0;
                state.manual_boost_count = state.manual_boost_count.saturating_add(1);
            }
            "easy" | "good" => {
                state.ignore_count = 0;
            }
            _ => {}
        }

        let live_r = live_retrievability(state.stability, state.last_review_at, now_secs);
        state.below_threshold =
            is_below_threshold(live_r, state.priority_floor, state.ignore_count);
        state.last_outcome = Some(normalized_outcome.to_owned());
        state.updated_at = now_secs;

        self.retention.insert(resolved_id.clone(), state.clone());
        self.reviews_recorded = self.reviews_recorded.saturating_add(1);

        let review = StoredRetentionReview {
            review_id: review_id.clone(),
            item_id: resolved_id,
            scope_id: state.scope_id.clone(),
            space_id: effective_stored_space(state.space_id, state.shared),
            outcome: normalized_outcome.to_owned(),
            rating: rating.to_string(),
            elapsed_days,
            retrievability_before: outcome_fsrs.retrievability_before,
            difficulty_after: outcome_fsrs.state.difficulty,
            stability_after: outcome_fsrs.state.stability,
            scheduled_interval_days: outcome_fsrs.next_interval_days,
            note: note
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            reviewed_at: now_secs,
        };

        let item = self.evaluate_item(&state, now_secs);
        let response = MemoryRetentionReviewResponse {
            review_id,
            item,
            outcome: normalized_outcome.to_owned(),
            rating: rating.to_string(),
            elapsed_days,
            retrievability_before: outcome_fsrs.retrievability_before,
            next_interval_days: outcome_fsrs.next_interval_days,
            stability_ratio: outcome_fsrs.stability_ratio,
            reviewed_at: now_secs,
        };
        Ok(RetentionReviewResult {
            state,
            review,
            response,
        })
    }

    /// Evaluates one [`StoredRetentionState`] at `now_secs` using `opensecond_mnemonic::queue`.
    #[must_use]
    pub fn evaluate_item(
        &self,
        state: &StoredRetentionState,
        now_secs: i64,
    ) -> MemoryRetentionItemView {
        let now_ts = Timestamp::from_unix_secs(now_secs);
        let concept_state = state.to_concept_state();
        let retrievability = queue::evaluate_retrievability(&concept_state, now_ts);
        let health = queue::classify_health(retrievability, &self.policy);
        let below_threshold =
            is_below_threshold(retrievability, state.priority_floor, state.ignore_count);
        let overdue_days = concept_state
            .next_due_at
            .map_or(0.0, |due| now_ts.days_since(due).max(0.0));
        MemoryRetentionItemView {
            item_id: state.item_id.clone(),
            scope_id: state.scope_id.clone(),
            space_id: effective_stored_space(state.space_id, state.shared),
            shared: state.shared,
            fact_id: state.fact_id.clone(),
            title: state.title.clone(),
            difficulty: state.difficulty,
            stability_days: state.stability,
            retrievability,
            health: health_str(health).to_owned(),
            priority_floor: state.priority_floor,
            below_threshold,
            review_count: state.review_count,
            lapses: state.lapses,
            ignore_count: state.ignore_count,
            manual_boost_count: state.manual_boost_count,
            last_outcome: state.last_outcome.clone(),
            last_review_at: state.last_review_at,
            next_due_at: state.next_due_at,
            overdue_days,
        }
    }

    /// Builds a Space-scoped `ConceptGraph` response (or focal local neighborhood when
    /// `concept_id` is supplied).
    ///
    /// # Errors
    ///
    /// Returns [`MnemonicOpError::NotFound`] if `concept_id` is absent in the queried Space.
    #[cfg(test)]
    pub(crate) fn graph_view(
        &self,
        space_id: Option<i64>,
        concept_id: Option<&str>,
        max_hops: usize,
        now_secs: i64,
    ) -> Result<MemoryGraphResponse, MnemonicOpError> {
        let excluded = std::collections::HashSet::new();
        self.graph_view_filtered(space_id, concept_id, max_hops, now_secs, false, &excluded)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "builds Space-scoped ConceptGraph view, local neighborhood, and prerequisite readiness"
    )]
    pub(crate) fn graph_view_filtered(
        &self,
        space_id: Option<i64>,
        concept_id: Option<&str>,
        max_hops: usize,
        now_secs: i64,
        exclude_sensitive: bool,
        excluded_fact_ids: &std::collections::HashSet<String>,
    ) -> Result<MemoryGraphResponse, MnemonicOpError> {
        let filtered_stored: Vec<&StoredConcept> = self
            .concepts
            .values()
            .filter(|c| {
                space_id.is_none_or(|space| visible_in_space(c.space_id, c.shared, space))
                    && (!exclude_sensitive || !is_sensitive_concept(c, excluded_fact_ids))
            })
            .collect();
        let visible_ids: BTreeSet<&str> = filtered_stored
            .iter()
            .map(|c| c.concept_id.as_str())
            .collect();

        let filtered_links: Vec<&StoredConceptLink> = self
            .links
            .values()
            .filter(|l| {
                space_id.is_none_or(|space| visible_in_space(l.space_id, l.shared, space))
                    && visible_ids.contains(l.from_concept_id.as_str())
                    && visible_ids.contains(l.to_concept_id.as_str())
            })
            .collect();

        let mnemonic_concepts: Vec<Concept> =
            filtered_stored.iter().map(|c| c.to_mnemonic()).collect();
        let mnemonic_links: Vec<ConceptLink> = filtered_links
            .iter()
            .filter_map(|l| l.to_mnemonic())
            .collect();
        let graph = ConceptGraph::new(&mnemonic_concepts, &mnemonic_links);
        let has_prerequisite_cycle = graph.has_prerequisite_cycle();

        let stored_by_id: BTreeMap<&str, &StoredConcept> = filtered_stored
            .iter()
            .map(|c| (c.concept_id.as_str(), *c))
            .collect();
        let link_by_edge: BTreeMap<(&str, &str, &str), &StoredConceptLink> = filtered_links
            .iter()
            .map(|l| {
                (
                    (
                        l.from_concept_id.as_str(),
                        l.to_concept_id.as_str(),
                        l.kind.as_str(),
                    ),
                    *l,
                )
            })
            .collect();

        let now_ts = Timestamp::from_unix_secs(now_secs);
        let live_r_map: BTreeMap<String, Option<f64>> = filtered_stored
            .iter()
            .map(|c| {
                let r = self
                    .retention
                    .get(&c.concept_id)
                    .and_then(|st| queue::evaluate_retrievability(&st.to_concept_state(), now_ts));
                (c.concept_id.clone(), r)
            })
            .collect();

        let (selected_ids, selected_links, resolved_center) = if let Some(raw_center) = concept_id {
            let candidate = self
                .resolve_concept_in_set(raw_center, &visible_ids)
                .ok_or_else(|| {
                    MnemonicOpError::NotFound(format!("concept '{raw_center}' not found"))
                })?;
            let center_cid = ConceptId::new(candidate.as_str());
            let neighborhood = graph
                .local_neighborhood(&center_cid, max_hops.clamp(1, 4))
                .ok_or_else(|| {
                    MnemonicOpError::NotFound(format!("concept '{raw_center}' not found"))
                })?;
            let mut ids = Vec::with_capacity(1 + neighborhood.related.len());
            ids.push(neighborhood.center.id.as_str().to_owned());
            for rel in neighborhood.related {
                ids.push(rel.id.as_str().to_owned());
            }
            let links = neighborhood
                .links
                .into_iter()
                .filter_map(|ml| {
                    let kind = link_kind_str(ml.kind);
                    link_by_edge
                        .get(&(ml.from.as_str(), ml.to.as_str(), kind))
                        .map(|stored| stored.to_view())
                })
                .collect();
            (ids, links, Some(candidate))
        } else {
            let ids = filtered_stored
                .iter()
                .map(|c| c.concept_id.clone())
                .collect();
            let links = filtered_links.iter().map(|l| l.to_view()).collect();
            (ids, links, None)
        };

        let mut nodes = Vec::with_capacity(selected_ids.len());
        for cid in selected_ids {
            let Some(stored) = stored_by_id.get(cid.as_str()) else {
                continue;
            };
            let ret_state = self.retention.get(&stored.concept_id);
            let r = live_r_map.get(&stored.concept_id).copied().flatten();
            let health = queue::classify_health(r, &self.policy);
            let below_threshold = ret_state
                .is_some_and(|st| is_below_threshold(r, st.priority_floor, st.ignore_count));
            let readiness = graph.prerequisite_readiness(
                &ConceptId::new(stored.concept_id.as_str()),
                |prereq_id| live_r_map.get(prereq_id.as_str()).copied().flatten(),
                self.policy.prerequisite_readiness_floor,
            );
            nodes.push(MemoryConceptNodeView {
                concept_id: stored.concept_id.clone(),
                scope_id: stored.scope_id.clone(),
                space_id: effective_stored_space(stored.space_id, stored.shared),
                shared: stored.shared,
                fact_id: stored.fact_id.clone(),
                title: stored.title.clone(),
                intuition: stored.intuition.clone(),
                formal_anchor: stored.formal_anchor.clone(),
                where_it_breaks: stored.where_it_breaks.clone(),
                topics: stored.topics.clone(),
                retrievability: r,
                health: health_str(health).to_owned(),
                below_threshold,
                prerequisites_ready: readiness.is_ready,
                unready_prerequisites: readiness
                    .unready
                    .into_iter()
                    .map(|u| u.concept_id.as_str().to_owned())
                    .collect(),
                updated_at: stored.updated_at,
            });
        }

        Ok(MemoryGraphResponse {
            scope_id: space_id.map(|s| format!("space:{s}")),
            space_id,
            center_concept_id: resolved_center,
            has_prerequisite_cycle,
            nodes,
            links: selected_links,
        })
    }

    /// Evaluates and filters FSRS-5 retention items at `now_secs`.
    ///
    /// # Errors
    ///
    /// Returns [`MnemonicOpError::BadRequest`] if `health` is unrecognized.
    pub(crate) fn list_retention(
        &self,
        space_id: Option<i64>,
        below_threshold_filter: Option<bool>,
        health_filter: Option<&str>,
        limit: usize,
        now_secs: i64,
    ) -> Result<MemoryRetentionResponse, MnemonicOpError> {
        if let Some(health) = health_filter
            && !VALID_RETENTION_HEALTHS.contains(&health)
        {
            return Err(MnemonicOpError::BadRequest(format!(
                "unsupported retention health '{health}'; expected one of: {}",
                VALID_RETENTION_HEALTHS.join(", ")
            )));
        }

        let mut evaluated: Vec<MemoryRetentionItemView> = self
            .retention
            .values()
            .filter(|st| {
                space_id.is_none_or(|space| visible_in_space(st.space_id, st.shared, space))
            })
            .map(|st| self.evaluate_item(st, now_secs))
            .filter(|item| {
                below_threshold_filter.is_none_or(|want| item.below_threshold == want)
                    && health_filter.is_none_or(|want| item.health == want)
            })
            .collect();

        evaluated.sort_by(|a, b| {
            b.below_threshold
                .cmp(&a.below_threshold)
                .then_with(|| {
                    a.retrievability
                        .unwrap_or(1.0)
                        .total_cmp(&b.retrievability.unwrap_or(1.0))
                })
                .then_with(|| a.item_id.cmp(&b.item_id))
        });

        let total = evaluated.len();
        let below_threshold_count = evaluated.iter().filter(|i| i.below_threshold).count();
        let due_count = evaluated.iter().filter(|i| i.health == "due").count();
        evaluated.truncate(limit.clamp(1, 200));

        Ok(MemoryRetentionResponse {
            items: evaluated,
            total,
            below_threshold_count,
            due_count,
        })
    }

    /// Computes FSRS-5 retrievability, threshold flags, and 1-hop `ConceptGraph` neighbor boost
    /// signals for recall search re-ranking inside `target_space`.
    #[must_use]
    pub(crate) fn recall_ranking_signals(
        &self,
        seed_fact_ids: &[String],
        target_space: Option<i64>,
        now_secs: i64,
    ) -> RecallSignals {
        let mut signals = RecallSignals::default();
        for c in self.concepts.values() {
            if target_space.is_none_or(|space| visible_in_space(c.space_id, c.shared, space)) {
                signals.spaces.insert(
                    c.concept_id.clone(),
                    effective_stored_space(c.space_id, c.shared),
                );
            }
        }
        for (item_id, st) in &self.retention {
            if target_space.is_some_and(|space| !visible_in_space(st.space_id, st.shared, space)) {
                continue;
            }
            signals.spaces.insert(
                item_id.clone(),
                effective_stored_space(st.space_id, st.shared),
            );
            let r = live_retrievability(st.stability, st.last_review_at, now_secs);
            if let Some(val) = r {
                signals.retrievabilities.insert(item_id.clone(), val);
            }
            let below = is_below_threshold(r, st.priority_floor, st.ignore_count);
            signals.below_threshold.insert(item_id.clone(), below);
        }

        if seed_fact_ids.is_empty() {
            return signals;
        }

        let visible_concepts: Vec<Concept> = self
            .concepts
            .values()
            .filter(|c| {
                target_space.is_none_or(|space| visible_in_space(c.space_id, c.shared, space))
            })
            .map(StoredConcept::to_mnemonic)
            .collect();
        let visible_ids: BTreeSet<&str> = visible_concepts.iter().map(|c| c.id.as_str()).collect();
        let visible_links_stored: Vec<&StoredConceptLink> = self
            .links
            .values()
            .filter(|l| {
                target_space.is_none_or(|space| visible_in_space(l.space_id, l.shared, space))
                    && visible_ids.contains(l.from_concept_id.as_str())
                    && visible_ids.contains(l.to_concept_id.as_str())
            })
            .collect();
        let visible_links: Vec<ConceptLink> = visible_links_stored
            .iter()
            .filter_map(|l| l.to_mnemonic())
            .collect();

        if visible_links.is_empty() {
            return signals;
        }

        let graph = ConceptGraph::new(&visible_concepts, &visible_links);
        let weight_lookup: BTreeMap<(&str, &str, &str), f64> = visible_links_stored
            .iter()
            .map(|l| {
                (
                    (
                        l.from_concept_id.as_str(),
                        l.to_concept_id.as_str(),
                        l.kind.as_str(),
                    ),
                    l.weight,
                )
            })
            .collect();

        for (seed_idx, seed) in seed_fact_ids.iter().enumerate() {
            #[expect(
                clippy::cast_precision_loss,
                reason = "seed candidate index is bounded and fits cleanly in f64"
            )]
            let seed_decay = 1.0 / (1.0 + 0.25 * (seed_idx as f64));
            for neighbor in graph.neighbors(&ConceptId::new(seed.as_str())) {
                let neighbor_id = neighbor.concept.id.as_str();
                if neighbor_id == seed.as_str() {
                    continue;
                }
                let kind = link_kind_str(neighbor.link.kind);
                let weight = weight_lookup
                    .get(&(neighbor.link.from.as_str(), neighbor.link.to.as_str(), kind))
                    .copied()
                    .unwrap_or(1.0);
                let effective_boost = weight * seed_decay;
                let entry = signals
                    .graph_boosts
                    .entry(neighbor_id.to_owned())
                    .or_insert(0.0);
                if effective_boost > *entry {
                    *entry = effective_boost;
                }
            }
        }
        signals
    }

    /// Removes a dropped fact's concept, incident links, and retention state from memory.
    /// Returns the removed item ids for downstream SQLite review cleanup.
    pub(crate) fn remove_fact(&mut self, fact_id: &str) -> Vec<String> {
        let mut removed_ids = Vec::new();
        self.concepts.retain(|(_, cid), c| {
            let matches = cid == fact_id || c.fact_id.as_deref() == Some(fact_id);
            if matches {
                removed_ids.push(cid.clone());
            }
            !matches
        });
        self.links
            .retain(|_, l| l.from_concept_id != fact_id && l.to_concept_id != fact_id);
        self.retention.retain(|item_id, st| {
            let matches = item_id == fact_id || st.fact_id.as_deref() == Some(fact_id);
            if matches && !removed_ids.contains(item_id) {
                removed_ids.push(item_id.clone());
            }
            !matches
        });
        removed_ids
    }

    /// Removes a forgotten fact and any concept/link/retention state matching `tombstone`.
    pub(crate) fn purge_matching_forget(
        &mut self,
        fact_id: &str,
        tombstone: &Tombstone,
    ) -> Vec<String> {
        let mut purge_ids: BTreeSet<String> = [fact_id.to_owned()].into_iter().collect();
        for c in self.concepts.values() {
            if c.concept_id == fact_id
                || c.fact_id.as_deref() == Some(fact_id)
                || tombstone.matches(&format!("{}\n{}", c.title, c.intuition))
            {
                purge_ids.insert(c.concept_id.clone());
            }
        }
        for st in self.retention.values() {
            if st.item_id == fact_id
                || st.fact_id.as_deref() == Some(fact_id)
                || tombstone.matches(&st.title)
            {
                purge_ids.insert(st.item_id.clone());
            }
        }

        self.concepts
            .retain(|(_, cid), _| !purge_ids.contains(cid.as_str()));
        self.links.retain(|_, l| {
            !purge_ids.contains(l.from_concept_id.as_str())
                && !purge_ids.contains(l.to_concept_id.as_str())
        });
        self.retention
            .retain(|item_id, _| !purge_ids.contains(item_id.as_str()));
        purge_ids.into_iter().collect()
    }

    /// Builds lightweight [`FactRetentionSnapshot`] map keyed by `item_id` for O(1) enrichment.
    #[must_use]
    pub(crate) fn retention_map(&self, now_secs: i64) -> BTreeMap<String, FactRetentionSnapshot> {
        let now_ts = Timestamp::from_unix_secs(now_secs);
        self.retention
            .iter()
            .map(|(id, st)| {
                let concept_state = st.to_concept_state();
                let r = queue::evaluate_retrievability(&concept_state, now_ts);
                let health = queue::classify_health(r, &self.policy);
                let below = is_below_threshold(r, st.priority_floor, st.ignore_count);
                (
                    id.clone(),
                    FactRetentionSnapshot {
                        item_id: st.item_id.clone(),
                        scope_id: st.scope_id.clone(),
                        space_id: effective_stored_space(st.space_id, st.shared),
                        shared: st.shared,
                        difficulty: st.difficulty,
                        stability_days: st.stability,
                        last_review_at: st.last_review_at,
                        retrievability: r,
                        health: health_str(health).to_owned(),
                        priority_floor: st.priority_floor,
                        below_threshold: below,
                        ignore_count: st.ignore_count,
                    },
                )
            })
            .collect()
    }

    /// Precomputes Space-isolated 1-hop neighbor adjacency maps via `opensecond_mnemonic::ConceptGraph`.
    #[must_use]
    pub(crate) fn hot_graph_snapshot(&self) -> HotGraphSnapshot {
        let mut spaces: BTreeSet<i64> = [PERSONAL_SPACE_ID].into_iter().collect();
        for c in self.concepts.values() {
            if !c.shared {
                spaces.insert(effective_space(c.space_id));
            }
        }
        for l in self.links.values() {
            if !l.shared {
                spaces.insert(effective_space(l.space_id));
            }
        }

        let mut per_space = BTreeMap::new();
        for space in spaces {
            let adj = self.compute_neighbors_for_filter(Some(space));
            if !adj.is_empty() {
                per_space.insert(space, adj);
            }
        }
        let global_only = self.compute_neighbors_for_filter(None);
        HotGraphSnapshot {
            per_space,
            global_only,
        }
    }

    fn compute_neighbors_for_filter(
        &self,
        target_space: Option<i64>,
    ) -> BTreeMap<String, Vec<(String, f64)>> {
        let filtered_concepts: Vec<Concept> = self
            .concepts
            .values()
            .filter(|c| match target_space {
                Some(space) => visible_in_space(c.space_id, c.shared, space),
                None => c.shared,
            })
            .map(StoredConcept::to_mnemonic)
            .collect();
        let visible_ids: BTreeSet<&str> = filtered_concepts.iter().map(|c| c.id.as_str()).collect();
        let filtered_links_stored: Vec<&StoredConceptLink> = self
            .links
            .values()
            .filter(|l| {
                let space_ok = match target_space {
                    Some(space) => visible_in_space(l.space_id, l.shared, space),
                    None => l.shared,
                };
                space_ok
                    && visible_ids.contains(l.from_concept_id.as_str())
                    && visible_ids.contains(l.to_concept_id.as_str())
            })
            .collect();
        let filtered_links: Vec<ConceptLink> = filtered_links_stored
            .iter()
            .filter_map(|l| l.to_mnemonic())
            .collect();
        if filtered_links.is_empty() {
            return BTreeMap::new();
        }
        let weight_lookup: BTreeMap<(&str, &str, &str), f64> = filtered_links_stored
            .iter()
            .map(|l| {
                (
                    (
                        l.from_concept_id.as_str(),
                        l.to_concept_id.as_str(),
                        l.kind.as_str(),
                    ),
                    l.weight,
                )
            })
            .collect();

        let graph = ConceptGraph::new(&filtered_concepts, &filtered_links);
        let mut adj = BTreeMap::new();
        for concept in &filtered_concepts {
            let mut weights: BTreeMap<String, f64> = BTreeMap::new();
            for neighbor in graph.neighbors(&concept.id) {
                let kind = link_kind_str(neighbor.link.kind);
                let w = weight_lookup
                    .get(&(neighbor.link.from.as_str(), neighbor.link.to.as_str(), kind))
                    .copied()
                    .unwrap_or(1.0);
                let entry = weights
                    .entry(neighbor.concept.id.as_str().to_owned())
                    .or_insert(0.0);
                if w > *entry {
                    *entry = w;
                }
            }
            if !weights.is_empty() {
                adj.insert(
                    concept.id.as_str().to_owned(),
                    weights.into_iter().collect(),
                );
            }
        }
        adj
    }

    /// Aggregates summary telemetry for `GET /api/plugins/memory/summary`.
    #[must_use]
    pub(crate) fn summary(&self, now_secs: i64) -> MemoryMnemonicSummaryView {
        let now_ts = Timestamp::from_unix_secs(now_secs);
        let mut due_items = 0_usize;
        let mut below_threshold_items = 0_usize;
        for st in self.retention.values() {
            let r = queue::evaluate_retrievability(&st.to_concept_state(), now_ts);
            if queue::classify_health(r, &self.policy) == ConceptHealth::Due {
                due_items += 1;
            }
            if is_below_threshold(r, st.priority_floor, st.ignore_count) {
                below_threshold_items += 1;
            }
        }

        let concepts: Vec<Concept> = self
            .concepts
            .values()
            .map(StoredConcept::to_mnemonic)
            .collect();
        let links: Vec<ConceptLink> = self
            .links
            .values()
            .filter_map(StoredConceptLink::to_mnemonic)
            .collect();
        let has_prerequisite_cycle = ConceptGraph::new(&concepts, &links).has_prerequisite_cycle();

        MemoryMnemonicSummaryView {
            concepts: self.concepts.len(),
            links: self.links.len(),
            retention_items: self.retention.len(),
            due_items,
            below_threshold_items,
            reviews_recorded: self.reviews_recorded,
            has_prerequisite_cycle,
        }
    }

    fn resolve_item_id(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if self.retention.contains_key(trimmed) {
            return Some(trimmed.to_owned());
        }
        if let Some((prefix, rest)) = trimmed.split_once(':') {
            let slash = format!("{prefix}/{rest}");
            if self.retention.contains_key(&slash) {
                return Some(slash);
            }
        }
        None
    }

    fn resolve_concept_in_set(&self, raw: &str, visible: &BTreeSet<&str>) -> Option<String> {
        let trimmed = raw.trim();
        if visible.contains(trimmed) {
            return Some(trimmed.to_owned());
        }
        if let Some((prefix, rest)) = trimmed.split_once(':') {
            let slash = format!("{prefix}/{rest}");
            if visible.contains(slash.as_str()) {
                return Some(slash);
            }
        }
        let _ = self;
        None
    }
}

fn normalize_concept_lookup(raw: &str) -> String {
    raw.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_fact(id: &str, title: &str, text: &str, space_id: Option<i64>, shared: bool) -> Fact {
        Fact {
            id: id.to_owned(),
            category: id.split('/').next().unwrap_or("work").to_owned(),
            title: title.to_owned(),
            text: text.to_owned(),
            updated: "2026-12-01T00:00:00Z".to_owned(),
            space_id,
            shared,
            ..Fact::default()
        }
    }

    #[test]
    fn space_partitions_isolate_concepts_links_and_retention() {
        let mut engine = MemoryMnemonic::new();
        let day0 = Timestamp::from_ymd(2026, 12, 1).unix_secs();

        let personal = sample_fact("home/cat", "Cat", "Grey tabby", None, false);
        let work = sample_fact("work/deploy", "Deploy", "Tuesday releases", Some(2), false);
        let global = sample_fact("preferences/tz", "Timezone", "UTC+3", None, true);

        engine.sync_fact(&personal, false, day0);
        engine.sync_fact(&work, false, day0);
        engine.sync_fact(&global, false, day0);

        let g1 = engine.graph_view(Some(1), None, 1, day0).unwrap();
        let g1_ids: Vec<&str> = g1.nodes.iter().map(|n| n.concept_id.as_str()).collect();
        assert!(g1_ids.contains(&"home/cat"));
        assert!(g1_ids.contains(&"preferences/tz"));
        assert!(!g1_ids.contains(&"work/deploy"));

        let g2 = engine.graph_view(Some(2), None, 1, day0).unwrap();
        let g2_ids: Vec<&str> = g2.nodes.iter().map(|n| n.concept_id.as_str()).collect();
        assert!(g2_ids.contains(&"work/deploy"));
        assert!(g2_ids.contains(&"preferences/tz"));
        assert!(!g2_ids.contains(&"home/cat"));

        // Cross-space link must be refused.
        let cross = MemoryGraphLinkRequest {
            from_concept_id: "home/cat".to_owned(),
            to_concept_id: "work/deploy".to_owned(),
            kind: "requires".to_owned(),
            weight: None,
            rationale: None,
            space_id: Some(1),
            shared: None,
            from_title: None,
            to_title: None,
        };
        let err = engine.add_link(&cross, day0).unwrap_err();
        assert!(matches!(err, MnemonicOpError::BadRequest(_)), "{err:?}");

        // Cross-space retention review returns NotFound.
        let err = engine
            .record_review(
                "work/deploy",
                "boost",
                Some(1),
                None,
                None,
                day0,
                "rev-cross".to_owned(),
            )
            .unwrap_err();
        assert!(matches!(err, MnemonicOpError::NotFound(_)), "{err:?}");
    }

    #[test]
    fn fsrs_decay_crosses_threshold_and_manual_boost_recovers() {
        let mut engine = MemoryMnemonic::new();
        let day0 = Timestamp::from_ymd(2026, 12, 1).unix_secs();
        let fact = sample_fact(
            "work/runbook",
            "Runbook",
            "Restart queue workers",
            Some(2),
            false,
        );
        engine.sync_fact(&fact, false, day0);

        let initial = engine
            .list_retention(Some(2), None, None, 20, day0)
            .unwrap();
        assert_eq!(initial.items.len(), 1);
        assert!(!initial.items[0].below_threshold);
        assert!(initial.items[0].retrievability.unwrap() > 0.99);

        // Advance 45 days: FSRS-5 power-law decay drops S_0(Good) ~ 3.17d below the 0.50 floor.
        let day45 = Timestamp::from_ymd(2026, 12, 1).plus_days(45.0).unix_secs();
        let decayed = engine
            .list_retention(Some(2), Some(true), None, 20, day45)
            .unwrap();
        assert_eq!(decayed.items.len(), 1);
        assert!(decayed.items[0].below_threshold);
        assert_eq!(decayed.items[0].health, "due");
        let low_r = decayed.items[0].retrievability.unwrap();
        assert!(low_r < DEFAULT_PRIORITY_FLOOR, "r={low_r}");

        // Manual boost restores retrievability to 1.0, grows stability, and clears threshold flag.
        let boosted = engine
            .record_review(
                "work/runbook",
                "boost",
                Some(2),
                None,
                Some("Still essential"),
                day45,
                "rev-boost".to_owned(),
            )
            .unwrap();
        assert!(!boosted.response.item.below_threshold);
        assert!(boosted.response.stability_ratio.unwrap() > 5.0);
        assert!(boosted.response.item.retrievability.unwrap() > 0.99);
        assert_eq!(boosted.response.item.manual_boost_count, 1);
    }

    #[test]
    fn repeated_ignore_drops_stability_and_triggers_below_threshold() {
        let mut engine = MemoryMnemonic::new();
        let day0 = Timestamp::from_ymd(2026, 12, 1).unix_secs();
        let fact = sample_fact(
            "work/legacy",
            "Legacy Endpoint",
            "Old v1 endpoint",
            Some(2),
            false,
        );
        engine.sync_fact(&fact, false, day0);

        for idx in 1..=3 {
            let res = engine
                .record_review(
                    "work/legacy",
                    "ignore",
                    Some(2),
                    None,
                    None,
                    day0 + i64::from(idx) * 60,
                    format!("rev-ign-{idx}"),
                )
                .unwrap();
            if idx < 3 {
                assert!(!res.response.item.below_threshold, "idx={idx}");
            } else {
                assert!(
                    res.response.item.below_threshold,
                    "3 ignores must trip threshold"
                );
                assert_eq!(res.response.item.ignore_count, 3);
                assert!(res.response.item.stability_days.unwrap() < 1.0);
            }
        }
    }

    #[test]
    fn concept_graph_links_prerequisites_and_cycle_detection_work() {
        let mut engine = MemoryMnemonic::new();
        let day0 = Timestamp::from_ymd(2026, 12, 1).unix_secs();
        let a = sample_fact(
            "work/outbox",
            "Outbox",
            "Transactional outbox pattern",
            Some(2),
            false,
        );
        let b = sample_fact(
            "work/idempotency",
            "Idempotency",
            "Deduplicate message relays",
            Some(2),
            false,
        );
        engine.sync_fact(&a, false, day0);
        engine.sync_fact(&b, false, day0);

        engine
            .add_link(
                &MemoryGraphLinkRequest {
                    from_concept_id: "work/outbox".to_owned(),
                    to_concept_id: "work/idempotency".to_owned(),
                    kind: "requires".to_owned(),
                    weight: Some(1.5),
                    rationale: Some("Outbox needs downstream idempotency".to_owned()),
                    space_id: Some(2),
                    shared: None,
                    from_title: None,
                    to_title: None,
                },
                day0,
            )
            .unwrap();

        let signals = engine.recall_ranking_signals(&["work/outbox".to_owned()], Some(2), day0);
        assert_eq!(signals.graph_boosts.get("work/idempotency"), Some(&1.5));

        // Cycle check triggers if we add reverse `requires` edge.
        engine
            .add_link(
                &MemoryGraphLinkRequest {
                    from_concept_id: "work/idempotency".to_owned(),
                    to_concept_id: "work/outbox".to_owned(),
                    kind: "requires".to_owned(),
                    weight: Some(1.0),
                    rationale: None,
                    space_id: Some(2),
                    shared: None,
                    from_title: None,
                    to_title: None,
                },
                day0,
            )
            .unwrap();
        let graph = engine
            .graph_view(Some(2), Some("work/outbox"), 1, day0)
            .unwrap();
        assert!(graph.has_prerequisite_cycle);
        assert_eq!(graph.nodes.len(), 2);
        assert_eq!(graph.links.len(), 2);
    }
}
