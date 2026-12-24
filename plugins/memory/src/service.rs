//! Stateful coordinator for `MemoryPlugin` over `PluginStoreHandle`, read-only
//! `MemoryReader` / `TurnReader`, in-memory hot cache for fast `before_turn_context`, and
//! `KernelEventPublisher`.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

use opensecond_core::memory::cut;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::forget::Tombstone;
use opensecond_core::memory::learning::sounds_like_correction;
use opensecond_core::memory::profile::eligible;
use opensecond_core::memory::recall::{Filter, read_bound, source as recall_source};
use opensecond_core::{RoomId, SpaceId, task::TaskId};
use opensecond_plugin_sdk::{
    ContextFrame, EpisodeQuery, GroundingSource, MemorySnapshot, PluginContext, PluginError,
    PluginHealth, RecallIndexStats, SignalEvent, SignalUrgency, TaskLifecycleEvent,
    TaskLifecycleKind, TurnCompletedEvent, TurnContextInput, TurnOutcome,
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::MEMORY_PLUGIN_ID;
use crate::cognition::{
    CognitionResolveError, FactCognitionOutcome, FactGroundingInfo, MemoryCognition,
    VALID_GROUNDING_STATUSES, VALID_REVISION_OUTCOMES,
};
use crate::dto::{
    MemoryConceptLinkView, MemoryConfigUpdateRequest, MemoryConfigView,
    MemoryConflictResolveRequest, MemoryCueActionRequest, MemoryCueView, MemoryGraphLinkRequest,
    MemoryGraphQuery, MemoryGraphResponse, MemoryGroundingQuery, MemoryGroundingResponse,
    MemoryObservationView, MemoryObservationsQuery, MemoryObservationsResponse,
    MemoryProfilePreviewView, MemoryProfileQuery, MemoryProfileResponse, MemoryRecallHitView,
    MemoryRecallSearchRequest, MemoryRecallSearchResponse, MemoryRecallStatsView,
    MemoryRetentionQuery, MemoryRetentionResponse, MemoryRetentionReviewRequest,
    MemoryRetentionReviewResponse, MemoryRevisionReceiptView, MemoryRevisionsQuery,
    MemoryRevisionsResponse, MemorySummaryResponse,
};
use crate::facts::{fact_to_api_enriched, summarize_facts};
use crate::learning::summarize_learning;
use crate::mnemonic::{
    FactRetentionSnapshot, HotGraphSnapshot, MemoryMnemonic, MnemonicOpError, PERSONAL_SPACE_ID,
    effective_space, health_str,
};
use crate::profile::{
    EPISODE_SOURCES, FactIndex, MAX_PUSHED_EPISODES, PushedEpisode, TurnMemory, build_profile,
    build_prompt_profile_in_space, build_turn_context_frame, collect_eligible_facts, episode_terms,
    select_episodes,
};
use crate::recall::format_search_response;
use crate::store::{DEFAULT_CONTEXT_TOKEN_BUDGET, MemoryPersistence};

const ACTIVE_CUES_LIMIT: usize = 50;
const RECENT_OBSERVATIONS_LIMIT: usize = 25;
/// The whole time a turn waits for past conversations; past it, the turn goes without them.
/// Kept well below `HookBus`'s 150 ms per-plugin budget so hot-cache cues and facts still land.
pub(crate) const EPISODE_BUDGET: Duration = Duration::from_millis(100);
/// The embedding model's share of it: slower, the search goes by words alone.
pub(crate) const EPISODE_EMBED_BUDGET: Duration = Duration::from_millis(65);
/// The time a turn waits for its room's project's name.
const PROJECT_NAME_BUDGET: Duration = Duration::from_millis(50);
/// The room's latest messages, already in the conversation, never recalled into it.
pub(crate) const RECENT_MESSAGES_EXCLUDED: usize = 10;
/// How many hits the search is asked for, before they are judged.
const EPISODE_CANDIDATES: usize = 8;

#[derive(Debug)]
pub(crate) enum MemoryOpError {
    NotFound(String),
    BadRequest(String),
    Internal(PluginError),
}

impl From<PluginError> for MemoryOpError {
    fn from(err: PluginError) -> Self {
        Self::Internal(err)
    }
}

#[derive(Debug)]
struct MemoryHotCache {
    config: MemoryConfigView,
    cues: Vec<MemoryCueView>,
    facts: FactIndex,
    fact_grounding: BTreeMap<String, FactGroundingInfo>,
    fact_retention: BTreeMap<String, FactRetentionSnapshot>,
    graph: HotGraphSnapshot,
    tombstones: Vec<Tombstone>,
}

impl Default for MemoryHotCache {
    fn default() -> Self {
        Self {
            config: MemoryConfigView {
                turn_context_enabled: true,
                after_turn_learning_enabled: true,
                signal_observation_enabled: true,
                auto_match_facts: true,
                auto_match_episodes: true,
                context_token_budget: DEFAULT_CONTEXT_TOKEN_BUDGET,
            },
            cues: Vec::new(),
            facts: FactIndex::default(),
            fact_grounding: BTreeMap::new(),
            fact_retention: BTreeMap::new(),
            graph: HotGraphSnapshot::default(),
            tombstones: Vec::new(),
        }
    }
}

#[derive(Debug, Default)]
struct MemoryStats {
    seq: AtomicU64,
    context_frames_served: AtomicU64,
    turns_observed: AtomicU64,
    task_events_observed: AtomicU64,
    signal_events_observed: AtomicU64,
    searches_observed: AtomicU64,
    episodes_pushed: AtomicU64,
}

#[derive(Debug)]
struct MemoryServiceInner {
    ctx: OnceLock<PluginContext>,
    persistence: OnceLock<MemoryPersistence>,
    grounding: Option<Arc<dyn GroundingSource>>,
    cognition: Mutex<MemoryCognition>,
    mnemonic: Mutex<MemoryMnemonic>,
    hot_cache: RwLock<MemoryHotCache>,
    stats: MemoryStats,
}

/// Shared coordinator backing `MemoryPlugin` hooks, HTTP routes, MCP tools, and kernel shims.
#[derive(Clone, Debug)]
pub(crate) struct MemoryService {
    inner: Arc<MemoryServiceInner>,
}

impl Default for MemoryService {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryService {
    pub(crate) fn new() -> Self {
        Self::build(None)
    }

    pub(crate) fn with_grounding(grounding: Arc<dyn GroundingSource>) -> Self {
        Self::build(Some(grounding))
    }

    fn build(grounding: Option<Arc<dyn GroundingSource>>) -> Self {
        Self {
            inner: Arc::new(MemoryServiceInner {
                ctx: OnceLock::new(),
                persistence: OnceLock::new(),
                grounding,
                cognition: Mutex::new(MemoryCognition::default()),
                mnemonic: Mutex::new(MemoryMnemonic::new()),
                hot_cache: RwLock::new(MemoryHotCache::default()),
                stats: MemoryStats::default(),
            }),
        }
    }

    pub(crate) async fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = ctx.plugin_store()?.clone();
        let _ = ctx.task_reader()?;
        let _ = ctx.room_reader()?;
        let _ = ctx.turn_reader()?;
        let memory_reader = ctx.memory_reader()?;
        let _ = ctx.event_publisher()?;

        let persistence = MemoryPersistence::new(store);
        let config = persistence.load_config().await?;
        let cues = persistence.list_cues(ACTIVE_CUES_LIMIT).await?;
        let facts = memory_reader.list_facts(None).await.unwrap_or_default();
        let tombstones = memory_reader.list_tombstones().await.unwrap_or_default();
        let today = today_for_ctx(ctx);
        let index = FactIndex::build(collect_eligible_facts(&facts, &today), &today);

        let now_secs = ctx.clock().now().as_second();
        let mut loaded_cog = match persistence.load_cognition_state().await? {
            Some(snapshot) => MemoryCognition::from_snapshot(snapshot),
            None => MemoryCognition::default(),
        };

        let mut seeded_facts: Vec<Fact> = facts
            .iter()
            .filter(|f| f.superseded_by.is_none() && !loaded_cog.has_fact(&f.id))
            .cloned()
            .collect();
        seeded_facts.sort_by(|a, b| a.updated.cmp(&b.updated).then_with(|| a.id.cmp(&b.id)));
        let mut seeded_any = false;
        for fact in &seeded_facts {
            match loaded_cog.record_fact_write(fact, false, now_secs) {
                Ok(outcome) => {
                    seeded_any = true;
                    persistence
                        .insert_grounding_receipt(&outcome.grounding_receipt)
                        .await?;
                    persistence
                        .insert_revision_receipt(&outcome.revision_receipt)
                        .await?;
                }
                Err(err) => {
                    tracing::warn!(%err, fact_id = %fact.id, "failed seeding pre-existing fact into cognition");
                }
            }
        }
        if seeded_any {
            persistence
                .save_cognition_state(&loaded_cog.snapshot(), now_secs)
                .await?;
        }

        let mut loaded_mnemonic = MemoryMnemonic::new();
        let stored_concepts = persistence.load_all_concepts().await?;
        let stored_links = persistence.load_all_concept_links().await?;
        let stored_retention = persistence.load_all_retention_states().await?;
        let reviews_recorded = persistence.count_retention_reviews().await?;
        loaded_mnemonic.load_from(
            stored_concepts,
            stored_links,
            stored_retention,
            reviews_recorded,
        );

        let mut mnemonic_seed_facts: Vec<Fact> = facts
            .iter()
            .filter(|f| f.superseded_by.is_none() && !loaded_mnemonic.has_fact(&f.id))
            .cloned()
            .collect();
        mnemonic_seed_facts.sort_by(|a, b| a.updated.cmp(&b.updated).then_with(|| a.id.cmp(&b.id)));
        for fact in &mnemonic_seed_facts {
            let delta = loaded_mnemonic.sync_fact(fact, false, now_secs);
            persistence.upsert_concept(&delta.concept).await?;
            persistence.upsert_retention_state(&delta.retention).await?;
            if let Some(review) = &delta.review {
                persistence.insert_retention_review(review).await?;
            }
        }

        let fact_grounding = loaded_cog.fact_grounding_map();
        let fact_retention = loaded_mnemonic.retention_map(now_secs);
        let graph = loaded_mnemonic.hot_graph_snapshot();
        *self.inner.cognition.lock().await = loaded_cog;
        *self.inner.mnemonic.lock().await = loaded_mnemonic;

        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.config = config;
            guard.cues = cues;
            guard.facts = index;
            guard.fact_grounding = fact_grounding;
            guard.fact_retention = fact_retention;
            guard.graph = graph;
            guard.tombstones = tombstones;
        }

        drop(self.inner.ctx.set(ctx.clone()));
        drop(self.inner.persistence.set(persistence));
        Ok(())
    }

    pub(crate) fn is_initialized(&self) -> bool {
        self.inner.persistence.get().is_some()
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if !self.is_initialized() {
            return PluginHealth::degraded("Memory plugin has not completed initialization");
        }
        let frames = self
            .inner
            .stats
            .context_frames_served
            .load(Ordering::Relaxed);
        let turns = self.inner.stats.turns_observed.load(Ordering::Relaxed);
        let searches = self.inner.stats.searches_observed.load(Ordering::Relaxed);
        let mut health = PluginHealth::healthy();
        health.message = Some(format!(
            "Memory ready (context_frames={frames}, turns={turns}, searches={searches})"
        ));
        health
    }

    fn require_ctx(&self) -> Result<&PluginContext, PluginError> {
        self.inner.ctx.get().ok_or_else(|| {
            PluginError::Internal("memory plugin has not been initialized".to_owned())
        })
    }

    fn require_persistence(&self) -> Result<&MemoryPersistence, PluginError> {
        self.inner.persistence.get().ok_or_else(|| {
            PluginError::Internal("memory persistence has not been initialized".to_owned())
        })
    }

    fn now_secs(&self) -> i64 {
        self.inner.ctx.get().map_or_else(
            || jiff::Timestamp::now().as_second(),
            |c| c.clock().now().as_second(),
        )
    }

    fn today(&self) -> String {
        self.inner
            .ctx
            .get()
            .map_or_else(|| "1970-01-01".to_owned(), today_for_ctx)
    }

    fn next_id(&self, prefix: &str) -> String {
        let seq = self.inner.stats.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let now_ms = self
            .inner
            .ctx
            .get()
            .map_or_else(jiff::Timestamp::now, |c| c.clock().now())
            .as_millisecond();
        format!("{prefix}-{now_ms}-{seq}")
    }

    fn emit_event(&self, topic: &str, payload: Value) {
        if let Some(ctx) = self.inner.ctx.get()
            && let Ok(publisher) = ctx.event_publisher()
            && let Err(err) = publisher.publish(topic, payload)
        {
            tracing::warn!(%err, topic, "failed publishing memory plugin event");
        }
    }

    async fn refresh_hot_facts(&self) {
        let Some(ctx) = self.inner.ctx.get() else {
            return;
        };
        let Ok(reader) = ctx.memory_reader() else {
            return;
        };
        if let Ok(facts) = reader.list_facts(None).await {
            let today = today_for_ctx(ctx);
            let index = FactIndex::build(collect_eligible_facts(&facts, &today), &today);
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.facts = index;
        }
    }

    // ---- Kernel shim coordination helpers ----

    pub(crate) fn notify_fact_upserted(&self, fact: Fact) {
        let today = self.today();
        let is_eligible = eligible(&fact, &today);
        let mut guard = self
            .inner
            .hot_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if guard.facts.day().is_empty() {
            guard.facts = FactIndex::build(Vec::new(), &today);
        }
        guard.facts.upsert(fact, is_eligible);
    }

    pub(crate) fn notify_fact_removed(&self, fact_id: &str) {
        let mut guard = self
            .inner
            .hot_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        guard.facts.remove(fact_id);
        guard.fact_grounding.remove(fact_id);
    }

    pub(crate) fn grounding_for_fact(&self, fact_id: &str) -> Option<FactGroundingInfo> {
        self.inner
            .hot_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .fact_grounding
            .get(fact_id)
            .cloned()
    }

    pub(crate) fn enrich_fact(&self, fact: Fact) -> opensecond_api::facts::Fact {
        let now_secs = self.now_secs();
        let (info, retention) = {
            let guard = self
                .inner
                .hot_cache
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            let info = guard.fact_grounding.get(&fact.id).cloned();
            let retention = guard.fact_retention.get(&fact.id).map(|snap| {
                let mut live = snap.clone();
                live.below_threshold = snap.is_below_threshold_at(now_secs);
                if let Some(r) = snap.live_retrievability(now_secs) {
                    live.retrievability = Some(r);
                    health_str(opensecond_mnemonic::queue::classify_health(
                        Some(r),
                        &opensecond_mnemonic::QueuePolicy::default(),
                    ))
                    .clone_into(&mut live.health);
                }
                live
            });
            (info, retention)
        };
        fact_to_api_enriched(fact, info.as_ref(), retention.as_ref())
    }

    pub(crate) async fn on_fact_written(
        &self,
        fact: &Fact,
        same_fact_update: bool,
    ) -> Option<FactCognitionOutcome> {
        self.record_fact_cognition_and_mnemonic(fact, same_fact_update, false)
            .await
    }

    pub(crate) async fn on_fact_confirmed(&self, fact: &Fact) -> Option<FactCognitionOutcome> {
        self.record_fact_cognition_and_mnemonic(fact, true, true)
            .await
    }

    #[expect(
        clippy::too_many_lines,
        reason = "synchronizes grounding, revision, mnemonic graph/retention, hot cache, and SQLite rows"
    )]
    async fn record_fact_cognition_and_mnemonic(
        &self,
        fact: &Fact,
        same_fact_update: bool,
        is_confirmation: bool,
    ) -> Option<FactCognitionOutcome> {
        self.notify_fact_upserted(fact.clone());
        let now_secs = self.now_secs();

        let (outcome, fact_grounding, snapshot) = {
            let mut cog = self.inner.cognition.lock().await;
            let outcome = match cog.record_fact_write(fact, same_fact_update, now_secs) {
                Ok(outcome) => outcome,
                Err(err) => {
                    tracing::warn!(%err, fact_id = %fact.id, "failed recording fact cognition");
                    return None;
                }
            };
            (outcome, cog.fact_grounding_map(), cog.snapshot())
        };

        let (mnemonic_delta, removed_superseded_ids, fact_retention, graph) = {
            let mut mn = self.inner.mnemonic.lock().await;
            let delta = mn.sync_fact(fact, is_confirmation, now_secs);
            let mut removed = Vec::new();
            for superseded_id in &outcome.superseded_fact_ids {
                if superseded_id != &fact.id {
                    removed.extend(mn.remove_fact(superseded_id));
                }
            }
            (
                delta,
                removed,
                mn.retention_map(now_secs),
                mn.hot_graph_snapshot(),
            )
        };

        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.fact_grounding = fact_grounding;
            guard.fact_retention = fact_retention;
            guard.graph = graph;
            for superseded_id in &outcome.superseded_fact_ids {
                guard.facts.remove(superseded_id);
            }
        }

        if let Some(store) = self.inner.persistence.get() {
            if let Err(err) = store
                .insert_grounding_receipt(&outcome.grounding_receipt)
                .await
            {
                tracing::warn!(%err, fact_id = %fact.id, "failed persisting grounding receipt");
            }
            if let Err(err) = store
                .insert_revision_receipt(&outcome.revision_receipt)
                .await
            {
                tracing::warn!(%err, fact_id = %fact.id, "failed persisting revision receipt");
            }
            if let Err(err) = store.save_cognition_state(&snapshot, now_secs).await {
                tracing::warn!(%err, fact_id = %fact.id, "failed persisting memory cognition snapshot");
            }
            if let Some(old_scope) = &mnemonic_delta.removed_old_scope
                && let Err(err) = store
                    .delete_concept_in_scope(old_scope, &mnemonic_delta.concept.concept_id)
                    .await
            {
                tracing::warn!(%err, fact_id = %fact.id, "failed removing old concept scope partition");
            }
            if let Err(err) = store.upsert_concept(&mnemonic_delta.concept).await {
                tracing::warn!(%err, fact_id = %fact.id, "failed persisting mnemonic concept");
            }
            if let Err(err) = store
                .upsert_retention_state(&mnemonic_delta.retention)
                .await
            {
                tracing::warn!(%err, fact_id = %fact.id, "failed persisting mnemonic retention state");
            }
            if let Some(review) = &mnemonic_delta.review
                && let Err(err) = store.insert_retention_review(review).await
            {
                tracing::warn!(%err, fact_id = %fact.id, "failed persisting mnemonic confirmation review");
            }
            if !removed_superseded_ids.is_empty()
                && let Err(err) = store.delete_mnemonic_for_ids(&removed_superseded_ids).await
            {
                tracing::warn!(%err, fact_id = %fact.id, "failed removing superseded mnemonic rows");
            }
        }

        if !outcome.superseded_fact_ids.is_empty()
            || outcome.rejected_by_entrenchment
            || outcome.conflict_id.is_some()
        {
            self.emit_event(
                "fact_revision",
                json!({
                    "factId": fact.id,
                    "outcome": outcome.revision_receipt.outcome,
                    "supersededFactIds": outcome.superseded_fact_ids,
                    "rejectedByEntrenchment": outcome.rejected_by_entrenchment,
                    "incumbentId": outcome.incumbent_id,
                    "conflictId": outcome.conflict_id,
                }),
            );
        }

        Some(outcome)
    }

    pub(crate) async fn on_fact_dropped(&self, fact_id: &str, reason: &str) {
        self.notify_fact_removed(fact_id);
        let now_secs = self.now_secs();
        let (receipt, fact_grounding, snapshot) = {
            let mut cog = self.inner.cognition.lock().await;
            let receipt = match cog.record_fact_retracted(fact_id, reason, now_secs) {
                Ok(receipt) => receipt,
                Err(err) => {
                    tracing::warn!(%err, fact_id, "failed retracting fact in cognition");
                    return;
                }
            };
            (receipt, cog.fact_grounding_map(), cog.snapshot())
        };
        let (removed_mnemonic_ids, fact_retention, graph) = {
            let mut mn = self.inner.mnemonic.lock().await;
            let mut ids = mn.remove_fact(fact_id);
            if !ids.iter().any(|id| id == fact_id) {
                ids.push(fact_id.to_owned());
            }
            (ids, mn.retention_map(now_secs), mn.hot_graph_snapshot())
        };

        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.fact_grounding = fact_grounding;
            guard.fact_retention = fact_retention;
            guard.graph = graph;
        }

        if let Some(store) = self.inner.persistence.get() {
            if let Some(ref rev_receipt) = receipt
                && let Err(err) = store.insert_revision_receipt(rev_receipt).await
            {
                tracing::warn!(%err, fact_id, "failed persisting retraction revision receipt");
            }
            if let Err(err) = store.save_cognition_state(&snapshot, now_secs).await {
                tracing::warn!(%err, fact_id, "failed saving cognition snapshot on fact drop");
            }
            if let Err(err) = store.delete_mnemonic_for_ids(&removed_mnemonic_ids).await {
                tracing::warn!(%err, fact_id, "failed deleting mnemonic rows on fact drop");
            }
        }
    }

    pub(crate) async fn on_fact_forgotten(&self, fact_id: &str, tombstone: &Tombstone) {
        self.notify_fact_removed(fact_id);
        let now_secs = self.now_secs();
        let (fact_grounding, snapshot) = {
            let mut cog = self.inner.cognition.lock().await;
            if let Err(err) =
                cog.record_fact_retracted(fact_id, "fact forgotten everywhere", now_secs)
            {
                tracing::warn!(%err, fact_id, "failed retracting forgotten fact in cognition");
            }
            (cog.fact_grounding_map(), cog.snapshot())
        };
        let (purged_mnemonic_ids, fact_retention, graph) = {
            let mut mn = self.inner.mnemonic.lock().await;
            let ids = mn.purge_matching_forget(fact_id, tombstone);
            (ids, mn.retention_map(now_secs), mn.hot_graph_snapshot())
        };
        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.fact_grounding = fact_grounding;
            guard.fact_retention = fact_retention;
            guard.graph = graph;
            guard.tombstones.push(tombstone.clone());
        }
        if let Some(store) = self.inner.persistence.get() {
            self.purge_forgotten_store(
                store,
                fact_id,
                tombstone,
                &snapshot,
                &purged_mnemonic_ids,
                now_secs,
            )
            .await;
        }
    }

    async fn purge_forgotten_store(
        &self,
        store: &MemoryPersistence,
        fact_id: &str,
        tombstone: &Tombstone,
        snapshot: &crate::cognition::CognitionSnapshot,
        purged_mnemonic_ids: &[String],
        now_secs: i64,
    ) {
        if let Err(err) = store.save_cognition_state(snapshot, now_secs).await {
            tracing::warn!(%err, fact_id, "failed saving cognition snapshot on forget");
        }
        let purged_grounding = match store
            .delete_grounding_receipts_matching_forget(fact_id, tombstone)
            .await
        {
            Ok(count) => count,
            Err(err) => {
                tracing::warn!(%err, fact_id, "failed purging grounding receipts on forget");
                0
            }
        };
        let purged_revisions = match store
            .delete_revision_receipts_matching_forget(fact_id, tombstone)
            .await
        {
            Ok(count) => count,
            Err(err) => {
                tracing::warn!(%err, fact_id, "failed purging revision receipts on forget");
                0
            }
        };
        let purged_mnemonic = match store.delete_mnemonic_for_ids(purged_mnemonic_ids).await {
            Ok(counts) => counts,
            Err(err) => {
                tracing::warn!(%err, fact_id, "failed purging mnemonic tables on forget");
                crate::mnemonic::MnemonicPurgeCounts::default()
            }
        };
        let mut purged_cues = Vec::new();
        match store.delete_cues_matching_forget(fact_id, tombstone).await {
            Ok(removed) => {
                if !removed.is_empty() {
                    let mut guard = self
                        .inner
                        .hot_cache
                        .write()
                        .unwrap_or_else(PoisonError::into_inner);
                    guard.cues.retain(|cue| !removed.contains(&cue.cue_id));
                    purged_cues = removed;
                }
            }
            Err(err) => {
                tracing::warn!(%err, fact_id, "failed purging memory cues on forget");
            }
        }
        let purged_observations = match store.delete_observations_matching_forget(tombstone).await {
            Ok(count) => count,
            Err(err) => {
                tracing::warn!(%err, fact_id, "failed purging memory observations on forget");
                0
            }
        };
        let purged_snapshots = match store
            .delete_profile_snapshots_matching_forget(tombstone)
            .await
        {
            Ok(count) => count,
            Err(err) => {
                tracing::warn!(
                    %err,
                    fact_id,
                    "failed purging memory profile snapshots on forget"
                );
                0
            }
        };
        if !purged_cues.is_empty()
            || purged_observations > 0
            || purged_snapshots > 0
            || purged_grounding > 0
            || purged_revisions > 0
            || purged_mnemonic.concepts > 0
            || purged_mnemonic.links > 0
            || purged_mnemonic.retention_states > 0
            || purged_mnemonic.retention_reviews > 0
        {
            self.emit_event(
                "cues_purged",
                json!({
                    "factId": fact_id,
                    "removedCueIds": purged_cues,
                    "removedObservations": purged_observations,
                    "removedSnapshots": purged_snapshots,
                    "removedGroundingReceipts": purged_grounding,
                    "removedRevisionReceipts": purged_revisions,
                    "removedMnemonicConcepts": purged_mnemonic.concepts,
                    "removedMnemonicLinks": purged_mnemonic.links,
                    "removedRetentionStates": purged_mnemonic.retention_states,
                    "removedRetentionReviews": purged_mnemonic.retention_reviews,
                }),
            );
        }
    }

    pub(crate) fn record_search_observed(&self) {
        self.inner
            .stats
            .searches_observed
            .fetch_add(1, Ordering::Relaxed);
    }

    // ---- Microkernel lifecycle hooks ----

    /// Resolves the ADR 0045 Space identifier owning `room` (`PERSONAL_SPACE_ID` fallback).
    pub(crate) async fn room_space_of(&self, room: RoomId) -> i64 {
        let Some(ctx) = self.inner.ctx.get() else {
            return PERSONAL_SPACE_ID;
        };
        let Ok(reader) = ctx.room_reader() else {
            return PERSONAL_SPACE_ID;
        };
        tokio::time::timeout(PROJECT_NAME_BUDGET, reader.room_space(room))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .map_or(PERSONAL_SPACE_ID, SpaceId::get)
    }

    /// The `before_turn_context` hook: the cues, the facts the prompt names, and the past
    /// conversations recall finds for it, partitioned strictly by ADR 0045 Space, within
    /// [`EPISODE_BUDGET`] or so.
    pub(crate) async fn before_turn_context(&self, input: &TurnContextInput) -> Vec<ContextFrame> {
        let config = self
            .inner
            .hot_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .config
            .clone();
        if !config.turn_context_enabled
            || input.remaining_token_budget == 0
            || input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
            || input.prompt_preview.trim_start().starts_with("Event:")
        {
            return Vec::new();
        }
        let (project_name, room_space) =
            futures_util::future::join(self.project_name(input), self.room_space_of(input.room))
                .await;
        let episodes = if config.auto_match_episodes {
            self.recall_episodes(input, project_name.as_deref(), room_space)
                .await
        } else {
            Vec::new()
        };

        let now_secs = self.now_secs();
        let guard = self
            .inner
            .hot_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let memory = TurnMemory {
            cues: &guard.cues,
            facts: &guard.facts,
            fact_grounding: &guard.fact_grounding,
            fact_retention: &guard.fact_retention,
            graph: &guard.graph,
            room_space,
            now_secs,
            project_name: project_name.as_deref(),
            episodes: &episodes,
        };
        let Some(frame) = build_turn_context_frame(input, &guard.config, &memory) else {
            return Vec::new();
        };
        drop(guard);
        self.inner
            .stats
            .context_frames_served
            .fetch_add(1, Ordering::Relaxed);
        let pushed = episodes
            .iter()
            .filter(|episode| frame.content.contains(&episode.snippet))
            .count();
        self.inner
            .stats
            .episodes_pushed
            .fetch_add(u64::try_from(pushed).unwrap_or(0), Ordering::Relaxed);
        vec![frame]
    }

    /// The name of the project whose room the turn is in, if any (and known in time).
    async fn project_name(&self, input: &TurnContextInput) -> Option<String> {
        let id = input.project?;
        let reader = self.inner.ctx.get()?.memory_reader().ok()?;
        tokio::time::timeout(PROJECT_NAME_BUDGET, reader.project_name(id))
            .await
            .ok()?
            .ok()
            .flatten()
            .filter(|name| !name.trim().is_empty())
    }

    /// The pieces of past conversations to give the turn: searched for within
    /// [`EPISODE_BUDGET`] (none past it), strictly filtered to `room_space`, without the room's
    /// latest messages, judged and chosen by [`select_episodes`].
    #[expect(
        clippy::too_many_lines,
        reason = "coordinates guest/scope guards, timeout-bounded episode search, and Space partition verification"
    )]
    async fn recall_episodes(
        &self,
        input: &TurnContextInput,
        project_name: Option<&str>,
        room_space: i64,
    ) -> Vec<PushedEpisode> {
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
        {
            return Vec::new();
        }
        let Some(ctx) = self.inner.ctx.get() else {
            return Vec::new();
        };
        let Some(terms) = episode_terms(&input.prompt_preview, project_name) else {
            return Vec::new();
        };
        let Ok(reader) = ctx.memory_reader() else {
            return Vec::new();
        };
        let query = EpisodeQuery {
            query: terms.query.clone(),
            limit: EPISODE_CANDIDATES.max(MAX_PUSHED_EPISODES),
            sources: EPISODE_SOURCES
                .iter()
                .map(|kind| (*kind).to_owned())
                .collect(),
            budget: EPISODE_BUDGET,
            embed_budget: EPISODE_EMBED_BUDGET,
            scope: input.readable_scope.clone(),
        };
        let recent = async {
            match ctx.turn_reader() {
                Ok(turns) => turns
                    .recent_messages(input.room, RECENT_MESSAGES_EXCLUDED)
                    .await
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            }
        };
        let started = Instant::now();
        let searched = tokio::time::timeout(
            EPISODE_BUDGET,
            futures_util::future::join(reader.search_episodes(&query), recent),
        )
        .await;
        let (mut found, recent) = match searched {
            Ok((Ok(found), recent)) => (found, recent),
            Ok((Err(err), _)) => {
                tracing::debug!(%err, "memory: past conversations could not be searched");
                return Vec::new();
            }
            Err(_) => {
                tracing::debug!(
                    elapsed_ms = started.elapsed().as_millis(),
                    "memory: the search for past conversations ran out of time"
                );
                return Vec::new();
            }
        };

        // Enforce Space partition boundaries by looking up only the handful of hit rooms/tasks
        // instead of scanning every room in the database.
        let room_reader = ctx.room_reader().ok();
        let task_reader = ctx.task_reader().ok();
        let hit_spaces = futures_util::future::join_all(found.hits.iter().map(|hit| {
            let room_reader = room_reader.as_ref();
            let task_reader = task_reader.as_ref();
            async move {
                match hit.doc.source.as_str() {
                    "chat" => match (hit.room, room_reader) {
                        (Some(r), Some(rr)) => rr
                            .room_space(r)
                            .await
                            .ok()
                            .flatten()
                            .map_or(PERSONAL_SPACE_ID, SpaceId::get),
                        _ => PERSONAL_SPACE_ID,
                    },
                    "task" => match (
                        parse_task_id_from_reference(&hit.doc.reference),
                        task_reader,
                    ) {
                        (Some(id), Some(tr)) => tr
                            .get_task(id)
                            .await
                            .ok()
                            .flatten()
                            .and_then(|t| t.space)
                            .map_or(PERSONAL_SPACE_ID, SpaceId::get),
                        _ => PERSONAL_SPACE_ID,
                    },
                    _ => PERSONAL_SPACE_ID,
                }
            }
        }))
        .await;
        found.hits = found
            .hits
            .into_iter()
            .zip(hit_spaces)
            .filter_map(|(hit, hit_space)| (hit_space == room_space).then_some(hit))
            .collect();

        let mut recent: HashSet<i64> = recent.iter().map(|message| message.id.get()).collect();
        recent.insert(input.message_id.get());
        let tombstones = self
            .inner
            .hot_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .tombstones
            .clone();
        select_episodes(&found, &terms.words, &recent, &tombstones, ctx.time_zone())
    }

    pub(crate) async fn after_turn(&self, event: &TurnCompletedEvent) -> Result<(), PluginError> {
        if event.author_is_guest {
            return Ok(());
        }
        self.inner
            .stats
            .turns_observed
            .fetch_add(1, Ordering::Relaxed);
        let Some(store) = self.inner.persistence.get() else {
            return Ok(());
        };
        let Some(ctx) = self.inner.ctx.get() else {
            return Ok(());
        };

        let enabled = self
            .inner
            .hot_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .config
            .after_turn_learning_enabled;
        if !enabled {
            return Ok(());
        }

        self.refresh_hot_facts().await;
        self.record_after_turn_observation(store, ctx, event)
            .await?;

        if !matches!(event.outcome, TurnOutcome::Stopped | TurnOutcome::Failed)
            && let Some(source) = self.inner.grounding.as_ref()
            && source.is_ready()
            && let Some(packet) = source
                .wait_for(event.prompt_message_id, source.wait_budget())
                .await
        {
            self.ingest_chat_packet(store, &packet).await?;
        }
        Ok(())
    }

    async fn record_after_turn_observation(
        &self,
        store: &MemoryPersistence,
        ctx: &PluginContext,
        event: &TurnCompletedEvent,
    ) -> Result<(), PluginError> {
        let recent_turns = ctx
            .turn_reader()?
            .recent_messages(event.room, 4)
            .await
            .unwrap_or_default();
        let prompt_msg = recent_turns
            .iter()
            .rev()
            .find(|m| m.id == event.prompt_message_id);
        let correction_like = prompt_msg
            .filter(|m| m.author == "owner")
            .is_some_and(|m| sounds_like_correction(&m.text));

        let now = event.completed_at.as_second();
        if correction_like {
            let prompt_text = prompt_msg.map_or("", |m| m.text.as_str());
            let obs = MemoryObservationView {
                observation_id: self.next_id("obs-learn"),
                kind: "turn_learning".to_owned(),
                room_id: Some(event.room.get()),
                task_id: None,
                summary: format!(
                    "Detected correction-like owner message: {}",
                    cut(prompt_text.trim(), 160)
                ),
                created_at: now,
            };
            store
                .insert_observation(
                    &obs,
                    &json!({
                        "promptMessageId": event.prompt_message_id.get(),
                        "outcome": event.outcome,
                    }),
                )
                .await?;
            self.emit_event(
                "learning_signal",
                json!({
                    "roomId": event.room.get(),
                    "observationId": obs.observation_id,
                    "summary": obs.summary,
                }),
            );
        } else if event.outcome == TurnOutcome::Replied {
            let preview = event
                .reply_preview
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or("Turn settled with reply", |s| cut(s, 140));
            let obs = MemoryObservationView {
                observation_id: self.next_id("obs-turn"),
                kind: "turn_observed".to_owned(),
                room_id: Some(event.room.get()),
                task_id: None,
                summary: format!("{preview} (tools={})", event.tool_count),
                created_at: now,
            };
            store
                .insert_observation(
                    &obs,
                    &json!({
                        "promptMessageId": event.prompt_message_id.get(),
                        "toolCount": event.tool_count,
                    }),
                )
                .await?;
        }
        Ok(())
    }

    async fn ingest_chat_packet(
        &self,
        store: &MemoryPersistence,
        packet: &opensecond_plugin_sdk::GroundingPacket,
    ) -> Result<(), PluginError> {
        let now_secs = packet.observed_at.as_second();
        let space_id = self.room_space_of(packet.room).await;
        let (chat_outcome, fact_grounding, snapshot) = {
            let mut cog = self.inner.cognition.lock().await;
            let out = cog
                .ingest_chat_packet_in_space(packet, Some(space_id))
                .map_err(PluginError::HookFailed)?;
            (out, cog.fact_grounding_map(), cog.snapshot())
        };
        if !chat_outcome.grounding_receipts.is_empty() || !chat_outcome.revision_receipts.is_empty()
        {
            self.inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .fact_grounding = fact_grounding;
            for rcpt in &chat_outcome.grounding_receipts {
                store.insert_grounding_receipt(rcpt).await?;
            }
            for rcpt in &chat_outcome.revision_receipts {
                store.insert_revision_receipt(rcpt).await?;
            }
            store.save_cognition_state(&snapshot, now_secs).await?;
            self.emit_event(
                "chat_grounded",
                json!({
                    "roomId": packet.room.get(),
                    "spaceId": space_id,
                    "messageId": packet.message_id.get(),
                    "speaker": packet.speaker.as_str(),
                    "groundingReceipts": chat_outcome.grounding_receipts.len(),
                    "revisionReceipts": chat_outcome.revision_receipts.len(),
                }),
            );
        }
        Ok(())
    }

    pub(crate) async fn on_task_event(
        &self,
        event: &TaskLifecycleEvent,
    ) -> Result<(), PluginError> {
        self.inner
            .stats
            .task_events_observed
            .fetch_add(1, Ordering::Relaxed);
        let Some(store) = self.inner.persistence.get() else {
            return Ok(());
        };
        let label = match event.kind {
            TaskLifecycleKind::Created => "Task created",
            TaskLifecycleKind::Done => "Task completed",
            _ => return Ok(()),
        };
        let title = event.title.as_deref().unwrap_or("Untitled task");
        let obs = MemoryObservationView {
            observation_id: self.next_id("obs-task"),
            kind: "task_event".to_owned(),
            room_id: None,
            task_id: Some(event.task_id.get()),
            summary: format!("{label}: {}", cut(title, 160)),
            created_at: event.occurred_at.as_second(),
        };
        store
            .insert_observation(
                &obs,
                &json!({
                    "kind": event.kind,
                    "status": event.status.map(opensecond_core::task::Status::as_str),
                }),
            )
            .await
    }

    pub(crate) async fn on_signal_event(&self, event: &SignalEvent) -> Result<(), PluginError> {
        self.inner
            .stats
            .signal_events_observed
            .fetch_add(1, Ordering::Relaxed);
        let Some(store) = self.inner.persistence.get() else {
            return Ok(());
        };
        let enabled = self
            .inner
            .hot_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .config
            .signal_observation_enabled;
        if !enabled {
            return Ok(());
        }
        if event.source == "fact" {
            self.refresh_hot_facts().await;
        }
        let noteworthy = event.urgency >= SignalUrgency::High
            || matches!(
                event.source.as_str(),
                "fact" | "wake" | "messaging:important"
            );
        if !noteworthy {
            return Ok(());
        }
        let obs = MemoryObservationView {
            observation_id: self.next_id("obs-signal"),
            kind: "signal_event".to_owned(),
            room_id: event.room.map(RoomId::get),
            task_id: None,
            summary: format!(
                "[{}:{}] {}",
                event.source,
                event.kind,
                cut(&event.summary, 160)
            ),
            created_at: event.timestamp.as_second(),
        };
        store
            .insert_observation(
                &obs,
                &json!({
                    "signalId": event.id,
                    "urgency": event.urgency,
                }),
            )
            .await
    }

    // ---- HTTP & MCP operations ----

    pub(crate) async fn summary(&self) -> Result<MemorySummaryResponse, MemoryOpError> {
        let store = self.require_persistence()?;
        let ctx = self.require_ctx()?;
        let config = store.load_config().await?;
        let memory = ctx.memory_reader()?;
        let snapshot: MemorySnapshot = memory.snapshot().await.unwrap_or_default();
        let facts = memory.list_facts(None).await.unwrap_or_default();
        let lessons = memory.list_lessons().await.unwrap_or_default();
        let tombstones = memory.list_tombstones().await.unwrap_or_default();
        let recall_stats: RecallIndexStats = memory.recall_stats().await.unwrap_or_default();

        let today = today_for_ctx(ctx);
        let profile_render = build_profile(&facts, &today);
        let active_cues = store.list_cues(ACTIVE_CUES_LIMIT).await?;
        let recent_observations = store
            .list_observations(None, RECENT_OBSERVATIONS_LIMIT)
            .await?;
        let observations_count = store.count_observations().await?;
        let grounding_count = store.count_grounding_receipts().await?;
        let revision_count = store.count_revision_receipts().await?;
        let rejected_count = store.count_rejected_by_entrenchment().await?;
        let cognition_summary = {
            let cog = self.inner.cognition.lock().await;
            cog.summary(grounding_count, revision_count, rejected_count)
        };
        let now_secs = self.now_secs();
        let mnemonic_summary = {
            let mn = self.inner.mnemonic.lock().await;
            mn.summary(now_secs)
        };

        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.config = config.clone();
            guard.cues.clone_from(&active_cues);
            guard.facts = FactIndex::build(collect_eligible_facts(&facts, &today), &today);
            guard.tombstones.clone_from(&tombstones);
        }

        Ok(MemorySummaryResponse {
            plugin_id: MEMORY_PLUGIN_ID.to_owned(),
            config,
            facts: summarize_facts(&facts, tombstones.len()),
            learning: summarize_learning(
                lessons.len(),
                snapshot.trials.len(),
                snapshot.recent_corrections.len(),
                snapshot.untriaged_candidates.len(),
            ),
            recall: MemoryRecallStatsView {
                indexed_docs: recall_stats.indexed_docs,
                embedded_docs: recall_stats.embedded_docs,
                has_embedder: recall_stats.has_embedder,
                embed_model: recall_stats.embed_model,
            },
            profile: MemoryProfilePreviewView {
                day: today,
                estimated_tokens: profile_render.estimated_tokens,
                eligible_facts: profile_render.eligible_facts,
                markdown: profile_render.body,
            },
            cues_count: active_cues.len(),
            observations_count,
            context_frames_served: self
                .inner
                .stats
                .context_frames_served
                .load(Ordering::Relaxed),
            turns_observed: self.inner.stats.turns_observed.load(Ordering::Relaxed),
            task_events_observed: self
                .inner
                .stats
                .task_events_observed
                .load(Ordering::Relaxed),
            signal_events_observed: self
                .inner
                .stats
                .signal_events_observed
                .load(Ordering::Relaxed),
            searches_observed: self.inner.stats.searches_observed.load(Ordering::Relaxed),
            episodes_pushed: self.inner.stats.episodes_pushed.load(Ordering::Relaxed),
            cognition: cognition_summary,
            mnemonic: mnemonic_summary,
            active_cues,
            recent_observations,
        })
    }

    pub(crate) async fn profile_view(
        &self,
        query: MemoryProfileQuery,
    ) -> Result<MemoryProfileResponse, MemoryOpError> {
        let store = self.require_persistence()?;
        let ctx = self.require_ctx()?;
        let facts = ctx
            .memory_reader()?
            .list_facts(None)
            .await
            .unwrap_or_default();
        let today = today_for_ctx(ctx);
        let rendered =
            build_prompt_profile_in_space(&facts, query.project.as_deref(), &today, query.space_id);
        let snapshot_id = if query.persist_snapshot.unwrap_or(false) {
            let id = self.next_id("profile");
            store
                .insert_profile_snapshot(
                    &id,
                    &today,
                    rendered.profile.eligible_facts,
                    rendered.profile.estimated_tokens,
                    &rendered.profile.file_markdown,
                    self.now_secs(),
                )
                .await?;
            self.emit_event(
                "profile_snapshot_saved",
                json!({ "snapshotId": id, "day": today }),
            );
            Some(id)
        } else {
            None
        };
        Ok(MemoryProfileResponse {
            day: today,
            estimated_tokens: rendered.profile.estimated_tokens,
            eligible_facts: rendered.profile.eligible_facts,
            profile_markdown: rendered.profile.body,
            project_slice: rendered.project_slice,
            prompt_section: rendered.prompt_section,
            snapshot_id,
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "coordinates recall query, Space-scoped ConceptGraph neighbor expansion, and FSRS-5 re-ranking"
    )]
    pub(crate) async fn search_recall(
        &self,
        req: MemoryRecallSearchRequest,
    ) -> Result<MemoryRecallSearchResponse, MemoryOpError> {
        let ctx = self.require_ctx()?;
        let query_text = req.query.trim();
        if query_text.is_empty() {
            return Err(MemoryOpError::BadRequest(
                "query cannot be blank".to_owned(),
            ));
        }
        if let Some(src) = req.source.as_deref().map(str::trim)
            && !recall_source::ALL.contains(&src)
        {
            return Err(MemoryOpError::BadRequest(format!(
                "source must be one of {}",
                recall_source::ALL.join(", ")
            )));
        }
        let since = match req.since.as_deref() {
            Some(raw) => Some(read_bound(raw).ok_or_else(|| {
                MemoryOpError::BadRequest(format!("invalid 'since' timestamp or date: {raw}"))
            })?),
            None => None,
        };
        let until = match req.until.as_deref() {
            Some(raw) => Some(read_bound(raw).ok_or_else(|| {
                MemoryOpError::BadRequest(format!("invalid 'until' timestamp or date: {raw}"))
            })?),
            None => None,
        };
        let scope = opensecond_core::memory::recall::ReadableScope::Space {
            space: SpaceId::new(req.space_id.unwrap_or(PERSONAL_SPACE_ID)),
            room_cutoff: None,
        };
        let filter = Filter {
            source: req.source.map(|s| s.trim().to_owned()),
            since,
            until,
            without_notes: req.without_notes.unwrap_or(false),
            room: req.room_id.map(RoomId::new),
            space: Some(SpaceId::new(req.space_id.unwrap_or(PERSONAL_SPACE_ID))),
            exclude_sensitive_facts: false,
            after_chat_message_id: None,
            at_or_after_chat_ts: None,
            allowed_fact_category: None,
        };
        let allow_graph_facts = filter
            .source
            .as_deref()
            .is_none_or(|s| s == recall_source::FACT);
        let limit = req.limit.unwrap_or(8).clamp(1, 30);
        let candidate_limit = (limit + 8).min(30);
        let started = Instant::now();
        let found = ctx
            .memory_reader()?
            .search_recall(query_text, candidate_limit, &filter, &scope)
            .await?;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut resp = format_search_response(query_text, found, latency_ms);

        let direct_count = resp.hits.len();
        let seed_fact_ids: Vec<String> = resp
            .hits
            .iter()
            .filter(|h| h.source == recall_source::FACT)
            .map(|h| h.reference.clone())
            .collect();
        let now_secs = self.now_secs();
        let signals = {
            let mn = self.inner.mnemonic.lock().await;
            mn.recall_ranking_signals(&seed_fact_ids, req.space_id, now_secs)
        };

        if allow_graph_facts && !signals.graph_boosts.is_empty() {
            let seed_set: HashSet<&str> = seed_fact_ids.iter().map(String::as_str).collect();
            let neighbor_ids: HashSet<&str> = signals
                .graph_boosts
                .keys()
                .map(String::as_str)
                .filter(|id| {
                    !seed_set.contains(*id)
                        && !signals.below_threshold.get(*id).copied().unwrap_or(false)
                })
                .collect();
            if !neighbor_ids.is_empty() {
                let facts = ctx
                    .memory_reader()?
                    .list_facts(None)
                    .await
                    .unwrap_or_default();
                for fact in facts {
                    if !neighbor_ids.contains(fact.id.as_str())
                        || fact.superseded_by.is_some()
                        || fact.pending
                        || req.space_id.is_some_and(|s| !fact.visible_in_space(s))
                    {
                        continue;
                    }
                    let date_ok = fact
                        .updated
                        .parse::<jiff::Timestamp>()
                        .ok()
                        .is_none_or(|ts| {
                            since.is_none_or(|s| ts >= s) && until.is_none_or(|u| ts <= u)
                        });
                    if !date_ok {
                        continue;
                    }
                    let space_id = if fact.shared {
                        None
                    } else {
                        Some(fact.effective_space_id().unwrap_or(PERSONAL_SPACE_ID))
                    };
                    let place = format!("fact {}", fact.id);
                    resp.hits.push(MemoryRecallHitView {
                        id: 0,
                        source: recall_source::FACT.to_owned(),
                        reference: fact.id,
                        title: fact.title,
                        text: cut(&fact.text, 240).to_owned(),
                        place,
                        trust: recall_source::FACT.to_owned(),
                        at: Some(fact.updated),
                        space_id,
                        retrievability: None,
                        graph_boost: None,
                    });
                }
            }
        }

        let mut scored_hits: Vec<(usize, f64, MemoryRecallHitView)> = resp
            .hits
            .into_iter()
            .enumerate()
            .map(|(idx, mut hit)| {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "small recall candidate index fits cleanly in f64"
                )]
                let base_score = if idx < direct_count {
                    1.0 / (60.0 + idx as f64)
                } else {
                    (1.0 / (60.0 + direct_count as f64)) * 0.85
                };
                let mut rank_multiplier = 1.0;
                if hit.source == recall_source::FACT {
                    if let Some(&space_opt) = signals.spaces.get(&hit.reference) {
                        hit.space_id = space_opt;
                    }
                    if let Some(&r) = signals.retrievabilities.get(&hit.reference) {
                        hit.retrievability = Some(r);
                        let below = signals
                            .below_threshold
                            .get(&hit.reference)
                            .copied()
                            .unwrap_or(false);
                        rank_multiplier = if below { 0.25 } else { 0.5 + 0.5 * r };
                    }
                    if let Some(&boost) = signals.graph_boosts.get(&hit.reference) {
                        hit.graph_boost = Some(boost);
                        rank_multiplier += boost * 0.35;
                    }
                } else if let Some(space) = req.space_id {
                    hit.space_id = Some(space);
                }
                (idx, base_score * rank_multiplier, hit)
            })
            .collect();

        scored_hits.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        resp.hits = scored_hits
            .into_iter()
            .take(limit)
            .map(|(_, _, hit)| hit)
            .collect();
        Ok(resp)
    }

    pub(crate) async fn update_config(
        &self,
        req: MemoryConfigUpdateRequest,
    ) -> Result<MemoryConfigView, MemoryOpError> {
        let store = self.require_persistence()?;
        if let Some(enabled) = req.turn_context_enabled {
            store.set_turn_context_enabled(enabled).await?;
        }
        if let Some(enabled) = req.after_turn_learning_enabled {
            store.set_after_turn_learning_enabled(enabled).await?;
        }
        if let Some(enabled) = req.signal_observation_enabled {
            store.set_signal_observation_enabled(enabled).await?;
        }
        if let Some(enabled) = req.auto_match_facts {
            store.set_auto_match_facts(enabled).await?;
        }
        if let Some(enabled) = req.auto_match_episodes {
            store.set_auto_match_episodes(enabled).await?;
        }
        if let Some(budget) = req.context_token_budget {
            store.set_context_token_budget(budget).await?;
        }
        let updated = store.load_config().await?;
        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.config = updated.clone();
        }
        self.emit_event(
            "config_updated",
            serde_json::to_value(&updated).unwrap_or(Value::Null),
        );
        Ok(updated)
    }

    pub(crate) async fn mutate_cue(
        &self,
        req: MemoryCueActionRequest,
    ) -> Result<MemorySummaryResponse, MemoryOpError> {
        let store = self.require_persistence()?;
        let now = self.now_secs();
        match req.action.trim() {
            "upsert" => {
                let title = req
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MemoryOpError::BadRequest(
                            "title is required for action 'upsert'".to_owned(),
                        )
                    })?
                    .to_owned();
                let content = req
                    .content
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MemoryOpError::BadRequest(
                            "content is required for action 'upsert'".to_owned(),
                        )
                    })?
                    .to_owned();
                let cue_id = req
                    .cue_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| self.next_id("cue"), str::to_owned);
                let existing = store.get_cue(&cue_id).await?;
                let shared = req.shared.unwrap_or(false);
                let space_id = if shared {
                    None
                } else {
                    req.space_id.map(|id| effective_space(Some(id)))
                };
                let cue = MemoryCueView {
                    cue_id: cue_id.clone(),
                    title,
                    content,
                    fact_id: req.fact_id,
                    room_id: req.room_id,
                    space_id,
                    shared,
                    priority: req.priority.unwrap_or(80),
                    include_in_context: req.include_in_context.unwrap_or(true),
                    source: existing
                        .as_ref()
                        .map_or_else(|| "manual".to_owned(), |c| c.source.clone()),
                    created_at: existing.as_ref().map_or(now, |c| c.created_at),
                    updated_at: now,
                };
                store.upsert_cue(&cue).await?;
                self.emit_event(
                    "cue_upserted",
                    json!({ "cueId": cue_id, "priority": cue.priority }),
                );
            }
            "delete" => {
                let cue_id = req
                    .cue_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        MemoryOpError::BadRequest(
                            "cueId is required for action 'delete'".to_owned(),
                        )
                    })?;
                let affected = store.delete_cue(cue_id).await?;
                if affected == 0 {
                    return Err(MemoryOpError::NotFound(format!(
                        "memory cue '{cue_id}' not found"
                    )));
                }
                self.emit_event("cue_deleted", json!({ "cueId": cue_id }));
            }
            other => {
                return Err(MemoryOpError::BadRequest(format!(
                    "unsupported cue action '{other}'; expected upsert or delete"
                )));
            }
        }
        self.summary().await
    }

    pub(crate) async fn list_observations(
        &self,
        query: MemoryObservationsQuery,
    ) -> Result<MemoryObservationsResponse, MemoryOpError> {
        let store = self.require_persistence()?;
        let limit = query.limit.unwrap_or(RECENT_OBSERVATIONS_LIMIT);
        let observations = store
            .list_observations(query.kind.as_deref(), limit)
            .await?;
        Ok(MemoryObservationsResponse { observations })
    }

    pub(crate) async fn list_grounding(
        &self,
        query: MemoryGroundingQuery,
    ) -> Result<MemoryGroundingResponse, MemoryOpError> {
        if let Some(ref status) = query.status
            && !VALID_GROUNDING_STATUSES.contains(&status.as_str())
        {
            return Err(MemoryOpError::BadRequest(format!(
                "unsupported grounding status '{status}'; expected one of: {}",
                VALID_GROUNDING_STATUSES.join(", ")
            )));
        }
        let store = self.require_persistence()?;
        let limit = query.limit.unwrap_or(50);
        let receipts = store
            .list_grounding_receipts(query.fact_id.as_deref(), query.status.as_deref(), limit)
            .await?;
        let total = store.count_grounding_receipts().await?;
        Ok(MemoryGroundingResponse { receipts, total })
    }

    pub(crate) async fn list_revisions(
        &self,
        query: MemoryRevisionsQuery,
    ) -> Result<MemoryRevisionsResponse, MemoryOpError> {
        if let Some(ref outcome) = query.outcome
            && !VALID_REVISION_OUTCOMES.contains(&outcome.as_str())
        {
            return Err(MemoryOpError::BadRequest(format!(
                "unsupported revision outcome '{outcome}'; expected one of: {}",
                VALID_REVISION_OUTCOMES.join(", ")
            )));
        }
        let store = self.require_persistence()?;
        let limit = query.limit.unwrap_or(50);
        let receipts = store
            .list_revision_receipts(query.fact_id.as_deref(), query.outcome.as_deref(), limit)
            .await?;
        let total = store.count_revision_receipts().await?;
        let open_conflicts = {
            let cog = self.inner.cognition.lock().await;
            cog.open_conflicts()
        };
        Ok(MemoryRevisionsResponse {
            receipts,
            open_conflicts,
            total,
        })
    }

    pub(crate) async fn resolve_conflict(
        &self,
        req: MemoryConflictResolveRequest,
    ) -> Result<MemoryRevisionReceiptView, MemoryOpError> {
        let store = self.require_persistence()?;
        let now_secs = self.now_secs();
        let ((receipt, _winning_fact_id, losing_fact_ids), fact_grounding, snapshot) = {
            let mut cog = self.inner.cognition.lock().await;
            let resolved = cog
                .resolve_conflict(&req.conflict_id, &req.winning_claim_id, req.note, now_secs)
                .map_err(|err| match err {
                    CognitionResolveError::NotFound(msg) => MemoryOpError::NotFound(msg),
                    CognitionResolveError::Invalid(msg) => MemoryOpError::BadRequest(msg),
                })?;
            (resolved, cog.fact_grounding_map(), cog.snapshot())
        };

        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.fact_grounding = fact_grounding;
            for loser_id in &losing_fact_ids {
                guard.facts.remove(loser_id);
            }
        }

        store.insert_revision_receipt(&receipt).await?;
        store.save_cognition_state(&snapshot, now_secs).await?;
        Ok(receipt)
    }

    pub(crate) async fn concept_graph(
        &self,
        query: MemoryGraphQuery,
    ) -> Result<MemoryGraphResponse, MemoryOpError> {
        let excluded = HashSet::new();
        self.concept_graph_filtered(query, false, &excluded).await
    }

    pub(crate) async fn concept_graph_filtered(
        &self,
        query: MemoryGraphQuery,
        exclude_sensitive: bool,
        excluded_fact_ids: &HashSet<String>,
    ) -> Result<MemoryGraphResponse, MemoryOpError> {
        let _ = self.require_persistence()?;
        let now_secs = self.now_secs();
        let max_hops = query.max_hops.unwrap_or(1).clamp(1, 4);
        let mn = self.inner.mnemonic.lock().await;
        mn.graph_view_filtered(
            query.space_id,
            query.concept_id.as_deref(),
            max_hops,
            now_secs,
            exclude_sensitive,
            excluded_fact_ids,
        )
        .map_err(map_mnemonic_err)
    }

    pub(crate) async fn upsert_concept_link(
        &self,
        req: MemoryGraphLinkRequest,
    ) -> Result<MemoryConceptLinkView, MemoryOpError> {
        let store = self.require_persistence()?;
        let now_secs = self.now_secs();
        let (delta, fact_retention, graph) = {
            let mut mn = self.inner.mnemonic.lock().await;
            let delta = mn.add_link(&req, now_secs).map_err(map_mnemonic_err)?;
            (delta, mn.retention_map(now_secs), mn.hot_graph_snapshot())
        };

        for concept in &delta.created_concepts {
            store.upsert_concept(concept).await?;
        }
        for state in &delta.created_states {
            store.upsert_retention_state(state).await?;
        }
        store.upsert_concept_link(&delta.link).await?;

        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.fact_retention = fact_retention;
            guard.graph = graph;
        }

        self.emit_event(
            "concept_link_upserted",
            json!({
                "scopeId": delta.view.scope_id,
                "fromConceptId": delta.view.from_concept_id,
                "toConceptId": delta.view.to_concept_id,
                "kind": delta.view.kind,
                "weight": delta.view.weight,
            }),
        );

        Ok(delta.view)
    }

    pub(crate) async fn list_retention(
        &self,
        query: MemoryRetentionQuery,
    ) -> Result<MemoryRetentionResponse, MemoryOpError> {
        let _ = self.require_persistence()?;
        let now_secs = self.now_secs();
        let limit = query.limit.unwrap_or(50).clamp(1, 200);
        let mn = self.inner.mnemonic.lock().await;
        mn.list_retention(
            query.space_id,
            query.below_threshold,
            query.health.as_deref(),
            limit,
            now_secs,
        )
        .map_err(map_mnemonic_err)
    }

    pub(crate) async fn review_retention(
        &self,
        item_id: &str,
        req: MemoryRetentionReviewRequest,
    ) -> Result<MemoryRetentionReviewResponse, MemoryOpError> {
        let store = self.require_persistence()?;
        let now_secs = self.now_secs();
        let review_id = self.next_id("mrev");
        let (delta, fact_retention, graph) = {
            let mut mn = self.inner.mnemonic.lock().await;
            let delta = mn
                .record_review(
                    item_id,
                    &req.outcome,
                    req.space_id,
                    req.priority_floor,
                    req.note.as_deref(),
                    now_secs,
                    review_id,
                )
                .map_err(map_mnemonic_err)?;
            (delta, mn.retention_map(now_secs), mn.hot_graph_snapshot())
        };

        store.upsert_retention_state(&delta.state).await?;
        store.insert_retention_review(&delta.review).await?;

        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.fact_retention = fact_retention;
            guard.graph = graph;
        }

        self.emit_event(
            "retention_reviewed",
            json!({
                "reviewId": delta.response.review_id,
                "itemId": delta.response.item.item_id,
                "outcome": delta.response.outcome,
                "rating": delta.response.rating,
                "stabilityDays": delta.response.item.stability_days,
                "belowThreshold": delta.response.item.below_threshold,
            }),
        );

        Ok(delta.response)
    }
}

fn map_mnemonic_err(err: MnemonicOpError) -> MemoryOpError {
    match err {
        MnemonicOpError::NotFound(msg) => MemoryOpError::NotFound(msg),
        MnemonicOpError::BadRequest(msg) => MemoryOpError::BadRequest(msg),
    }
}

fn parse_task_id_from_reference(reference: &str) -> Option<TaskId> {
    let key = reference.split('@').next()?.trim();
    let (_, raw_num) = key.split_once('-')?;
    let id: i64 = raw_num.parse().ok()?;
    (id > 0).then(|| TaskId::new(id))
}

fn today_for_ctx(ctx: &PluginContext) -> String {
    ctx.clock()
        .now()
        .to_zoned_datetime(ctx.time_zone().clone())
        .date()
        .to_string()
}
