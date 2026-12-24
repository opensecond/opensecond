//! Built-in Memory microkernel plugin (`ADR 0042` Phase 2b) owning memory retrieval, facts,
//! profile synthesis, learning rules, pinned memory cues, `GET /api/facts`,
//! `GET /api/facts/forget`, `GET /api/memory/export`, `/api/plugins/memory/*`, hooks, and tools.

pub mod cognition;
pub mod dto;
pub mod export;
pub mod fact_service;
pub mod facts;
mod hooks;
pub mod host;
pub mod learning;
pub mod learning_service;
pub mod mnemonic;
pub mod profile;
pub mod profile_service;
pub mod recall;
pub mod recall_service;
mod routes;
mod service;
mod store;
pub mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::forget::Tombstone;
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnContextHook, Capability, GroundingSource, HookKind, HookRegistrar,
    MigrationMeta, OnSignalEventHook, OnTaskEventHook, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginManifest, PluginMigration, PluginRouter, PluginSlotKind,
    PluginToolRegistrar, UiSlotDecl,
};

use crate::cognition::{FactCognitionOutcome, FactGroundingInfo};
pub use crate::fact_service::{FOLDER, FactError, FactService, FactWriteOutcome, write_whole};
use crate::hooks::MemoryHooks;
pub use crate::host::{
    DefaultMemoryToolHost, FactEventSink, LearningStorage, MemoryExportNotesReader,
    MemoryStorageError, MemoryToolHost, MemoryTurnStart, NoFactEvents, ProjectNameLookup,
    RecallIndexBatch, RecallStorage, RecallTaskLineRecord, RecallTaskRecord,
    RecallTranscriptOffset, SaidRecord,
};
pub use crate::learning_service::LearningService;
pub use crate::profile_service::ProfileService;
pub use crate::recall_service::{
    EMBED_MARK, EmbedError, Embedder, Forgotten, HttpEmbedder, MAX_PER_PASS, NoEmbedder,
    RECALL_EVERY, RecallError, RecallParts, RecallService, SLICE_BYTES,
};
use crate::service::MemoryService;
pub use crate::tools::RecallSource;

/// Canonical plugin identifier for Memory (`plugin_memory_*` tables, `/api/plugins/memory/*` routes).
pub const MEMORY_PLUGIN_ID: &str = "memory";

const MEMORY_CAPABILITIES: &[Capability] = &[
    Capability::ReadTasks,
    Capability::ReadRooms,
    Capability::ReadTurns,
    Capability::ReadMemory,
    Capability::ReadSignals,
    Capability::InjectTurnContext,
    Capability::ObserveTurns,
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const MEMORY_HOOKS: &[HookKind] = &[
    HookKind::BeforeTurnContext,
    HookKind::AfterTurn,
    HookKind::OnTaskEvent,
    HookKind::OnSignalEvent,
];

const MEMORY_MIGRATIONS: &[MigrationMeta] = &[
    MigrationMeta {
        version: 1,
        name: Cow::Borrowed("memory_tables"),
    },
    MigrationMeta {
        version: 2,
        name: Cow::Borrowed("memory_cognition"),
    },
    MigrationMeta {
        version: 3,
        name: Cow::Borrowed("memory_mnemonic"),
    },
];

const MEMORY_UI_SLOTS: &[UiSlotDecl] = &[
    UiSlotDecl {
        slot: PluginSlotKind::SettingsPanel,
        slot_id: Cow::Borrowed("memory-settings"),
        title: Cow::Borrowed("Memory & Retrieval"),
        description: Some(Cow::Borrowed(
            "Fact trust health, recall index metrics, learning rules, and turn-context toggles.",
        )),
        route: Some(Cow::Borrowed("/api/plugins/memory/summary")),
        priority: 70,
    },
    UiSlotDecl {
        slot: PluginSlotKind::SidebarSection,
        slot_id: Cow::Borrowed("memory-sidebar"),
        title: Cow::Borrowed("Memory Cues"),
        description: Some(Cow::Borrowed("Pinned memory cues and profile status.")),
        route: Some(Cow::Borrowed("/api/plugins/memory/summary")),
        priority: 55,
    },
];

const MEMORY_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"turnContextEnabled":{"type":"boolean","default":true},"afterTurnLearningEnabled":{"type":"boolean","default":true},"signalObservationEnabled":{"type":"boolean","default":true},"autoMatchFacts":{"type":"boolean","default":true},"autoMatchEpisodes":{"type":"boolean","default":true},"contextTokenBudget":{"type":"integer","minimum":64,"maximum":1200,"default":640}}}"#;

/// Static microkernel manifest declared by [`MemoryPlugin`].
pub const MEMORY_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(MEMORY_PLUGIN_ID),
    name: Cow::Borrowed("Memory & Retrieval"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "ADR 0034 fact trust, prompt profile synthesis, hybrid recall, learning rules, \
                  and sub-10ms turn-context cues.",
    ),
    capabilities: Cow::Borrowed(MEMORY_CAPABILITIES),
    hooks: Cow::Borrowed(MEMORY_HOOKS),
    migrations: Cow::Borrowed(MEMORY_MIGRATIONS),
    ui_slots: Cow::Borrowed(MEMORY_UI_SLOTS),
    settings_schema: Some(Cow::Borrowed(MEMORY_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_memory_tables.sql");
const MIGRATION_0002: &str = include_str!("../migrations/0002_memory_cognition.sql");
const MIGRATION_0003: &str = include_str!("../migrations/0003_memory_mnemonic.sql");

/// Bound runtime memory services served by [`MemoryPlugin`] routes, MCP tools, and kernel callers.
#[derive(Clone, Debug)]
pub struct MemoryRuntime {
    /// Context-folder facts service.
    pub facts: FactService,
    /// Corrections, standing lessons, trial rules, and chat logs.
    pub learning: LearningService,
    /// Hybrid FTS5 + embedding recall index.
    pub recall: RecallService,
    /// Quick-notes serializer for `GET /api/memory/export`.
    pub export_notes: Arc<dyn MemoryExportNotesReader>,
    /// Turn-provenance and room-space port for memory MCP tools.
    pub tool_host: Arc<dyn MemoryToolHost>,
}

/// Built-in OpenSecond microkernel plugin owning memory orchestration, facts, profile synthesis,
/// retrieval cues, learning rules, and recall search.
#[derive(Clone, Debug, Default)]
pub struct MemoryPlugin {
    service: MemoryService,
    runtime: Arc<OnceLock<MemoryRuntime>>,
}

impl MemoryPlugin {
    /// Creates a new uninitialized [`MemoryPlugin`] ready for [`OpenSecondPlugin`] boot.
    #[must_use]
    pub fn new() -> Self {
        Self {
            service: MemoryService::new(),
            runtime: Arc::new(OnceLock::new()),
        }
    }

    /// Creates a new [`MemoryPlugin`] subscribed to Perceive's per-turn grounding packet feed.
    #[must_use]
    pub fn with_grounding(grounding: Arc<dyn GroundingSource>) -> Self {
        Self {
            service: MemoryService::with_grounding(grounding),
            runtime: Arc::new(OnceLock::new()),
        }
    }

    /// Attaches this plugin's `MemoryService` to `facts`.
    #[must_use]
    pub fn attach_facts(&self, facts: FactService) -> FactService {
        facts.with_memory_service(self.service.clone())
    }

    /// Attaches this plugin's `MemoryService` to `recall`.
    #[must_use]
    pub fn attach_recall(&self, recall: RecallService) -> RecallService {
        recall.with_memory_service(self.service.clone())
    }

    /// Binds the live [`MemoryRuntime`] backing `/api/facts`, `/api/facts/forget`,
    /// `/api/memory/export`, and the memory MCP tools.
    pub fn bind_runtime(&self, runtime: MemoryRuntime) {
        drop(self.runtime.set(runtime));
    }

    /// Returns the bound [`FactService`], if available.
    #[must_use]
    pub fn facts(&self) -> Option<&FactService> {
        self.runtime.get().map(|rt| &rt.facts)
    }

    /// Returns the bound [`LearningService`], if available.
    #[must_use]
    pub fn learning(&self) -> Option<&LearningService> {
        self.runtime.get().map(|rt| &rt.learning)
    }

    /// Returns the bound [`RecallService`], if available.
    #[must_use]
    pub fn recall(&self) -> Option<&RecallService> {
        self.runtime.get().map(|rt| &rt.recall)
    }

    /// Returns `true` after [`OpenSecondPlugin::init`] has succeeded.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.service.is_initialized()
    }

    /// Updates the in-memory `before_turn_context` fact cache after a fact mutation.
    pub fn notify_fact_upserted(&self, fact: Fact) {
        self.service.notify_fact_upserted(fact);
    }

    /// Removes `fact_id` from the in-memory `before_turn_context` fact cache.
    pub fn notify_fact_removed(&self, fact_id: &str) {
        self.service.notify_fact_removed(fact_id);
    }

    /// Grounds a written or updated context-folder fact, runs belief revision, and updates the
    /// hot cache and durable cognition store.
    pub async fn on_fact_written(
        &self,
        fact: &Fact,
        same_fact_update: bool,
    ) -> Option<FactCognitionOutcome> {
        self.service.on_fact_written(fact, same_fact_update).await
    }

    /// Re-grounds a confirmed fact at `OwnerConfirmed` authority and triggers supersession of any
    /// conflicting lower-authority claims on the same slot.
    pub async fn on_fact_confirmed(&self, fact: &Fact) -> Option<FactCognitionOutcome> {
        self.service.on_fact_confirmed(fact).await
    }

    /// Retracts `fact_id` in `RevisionEngine` and removes it from the turn-context hot cache.
    pub async fn on_fact_dropped(&self, fact_id: &str, reason: &str) {
        self.service.on_fact_dropped(fact_id, reason).await;
    }

    /// Returns cached cognition provenance metadata for `fact_id`, if present.
    #[must_use]
    pub fn grounding_for_fact(&self, fact_id: &str) -> Option<FactGroundingInfo> {
        self.service.grounding_for_fact(fact_id)
    }

    /// Converts a core [`Fact`] to its API wire shape enriched with cached cognition provenance.
    #[must_use]
    pub fn enrich_fact(&self, fact: Fact) -> opensecond_api::facts::Fact {
        self.service.enrich_fact(fact)
    }

    /// Purges `fact_id` and any cues/receipts matching `tombstone` (`ADR 0034` forgetting everywhere).
    pub async fn on_fact_forgotten(&self, fact_id: &str, tombstone: &Tombstone) {
        self.service.on_fact_forgotten(fact_id, tombstone).await;
    }

    /// Increments the recall search counter observed by `MemoryPlugin`.
    pub fn record_search_observed(&self) {
        self.service.record_search_observed();
    }

    /// Reads the Space-partitioned `ConceptGraph`, optionally excluding sensitive, `health`, and
    /// `money` nodes for external `/mcp/external` reads.
    ///
    /// # Errors
    ///
    /// [`PluginError::ToolRefused`] when the requested concept is missing or invalid; internal
    /// plugin errors otherwise.
    pub async fn concept_graph_filtered(
        &self,
        query: dto::MemoryGraphQuery,
        exclude_sensitive: bool,
        excluded_fact_ids: &std::collections::HashSet<String>,
    ) -> Result<dto::MemoryGraphResponse, PluginError> {
        self.service
            .concept_graph_filtered(query, exclude_sensitive, excluded_fact_ids)
            .await
            .map_err(|err| match err {
                service::MemoryOpError::NotFound(msg) | service::MemoryOpError::BadRequest(msg) => {
                    PluginError::ToolRefused(msg)
                }
                service::MemoryOpError::Internal(inner) => inner,
            })
    }
}

impl OpenSecondPlugin for MemoryPlugin {
    fn manifest(&self) -> &PluginManifest {
        &MEMORY_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![
            PluginMigration::named(1, "memory_tables", MIGRATION_0001),
            PluginMigration::named(2, "memory_cognition", MIGRATION_0002),
            PluginMigration::named(3, "memory_mnemonic", MIGRATION_0003),
        ]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx).await })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registry, &self.service, &self.runtime)
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/plugins/memory")
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router
            .nest(
                "/api/plugins/memory",
                routes::plugin_router(self.service.clone()),
            )
            .merge(routes::public_router(Arc::clone(&self.runtime)))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(MemoryHooks::new(self.service.clone()));
        hooks.on_before_turn_context(Arc::clone(&handler) as Arc<dyn BeforeTurnContextHook>)?;
        hooks.on_after_turn(Arc::clone(&handler) as Arc<dyn AfterTurnHook>)?;
        hooks.on_task_event(Arc::clone(&handler) as Arc<dyn OnTaskEventHook>)?;
        hooks.on_signal_event(handler as Arc<dyn OnSignalEventHook>)?;
        Ok(())
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move { self.service.health() })
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use opensecond_core::memory::facts::origin;
    use opensecond_core::{Clock as _, ManualClock, MessageId, RoomId};
    use opensecond_plugin_sdk::{PluginHealthStatus, TurnContextInput};

    use super::*;

    #[test]
    fn manifest_declares_expected_id_capabilities_hooks_and_slots() {
        let plugin = MemoryPlugin::new();
        let manifest = plugin.manifest();
        assert_eq!(manifest.id, "memory");
        assert!(manifest.default_enabled);
        assert!(manifest.has_capability(Capability::ReadMemory));
        assert!(manifest.has_capability(Capability::InjectTurnContext));
        assert!(manifest.has_capability(Capability::ObserveTurns));
        assert!(manifest.has_capability(Capability::PluginStorage));
        assert!(manifest.has_hook(HookKind::BeforeTurnContext));
        assert!(manifest.has_hook(HookKind::AfterTurn));
        assert!(manifest.has_hook(HookKind::OnTaskEvent));
        assert!(manifest.has_hook(HookKind::OnSignalEvent));
        assert_eq!(manifest.ui_slots.len(), 2);
        assert_eq!(plugin.migrations().len(), 3);
        assert_eq!(plugin.route_prefix(), Some("/api/plugins/memory"));
    }

    #[tokio::test]
    async fn uninitialized_health_is_degraded_and_hot_cache_sync_works() {
        let plugin = MemoryPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let clock = Arc::new(ManualClock::new(
            Timestamp::from_second(1_796_000_000).unwrap(),
        ));
        let _now = clock.now();
        plugin.notify_fact_upserted(Fact {
            id: "work/deploy".to_owned(),
            category: "work".to_owned(),
            title: "Deployment".to_owned(),
            text: "Deploys run via GitHub Actions on main".to_owned(),
            project: Some("Ops".to_owned()),
            origin: Some(origin::ASSISTANT.to_owned()),
            pending: false,
            ..Fact::default()
        });
        plugin.notify_fact_upserted(Fact {
            id: "health/secret".to_owned(),
            category: "health".to_owned(),
            title: "Medication".to_owned(),
            text: "Takes vitamin D daily".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            pending: false,
            ..Fact::default()
        });

        let input = TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(1),
            prompt_preview: "Check Deployment pipeline and Medication status".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 400,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        };
        let frames = plugin.service.before_turn_context(&input).await;
        assert_eq!(frames.len(), 1);
        assert!(frames[0].content.contains("[fact:work/deploy]"));
        assert!(!frames[0].content.contains("Medication"));

        plugin.notify_fact_removed("work/deploy");
        assert_eq!(plugin.service.before_turn_context(&input).await, Vec::new());
    }
}
