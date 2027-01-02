//! Microkernel plugin host (`PluginRegistry`, `HookBus`, `ToolRegistry`, `KernelEventBus`).
//!
//! Coordinates plugin validation, capability enforcement, storage migrations, lifecycle
//! initialization, HTTP sub-router mounting under `/api/plugins/<id>/*`, health reporting, and
//! graceful `SIGTERM` drain.

pub mod asks;
pub mod event_bus;
pub mod external;
pub mod fleet_batch;
pub mod health;
pub mod hook_bus;
pub mod ops_host;
pub mod readers;
pub mod runtime_loader;
pub mod runtime_mcp;
pub mod sockets;
pub mod tool_registry;
pub mod work_evidence;

use std::collections::HashSet;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use futures_util::future::BoxFuture;
use jiff::tz::TimeZone;
use opensecond_api::plugins::{
    PluginDescriptor, PluginHealthInfo, PluginHealthStatus as ApiHealthStatus, PluginMigrationInfo,
    PluginSlotKind as ApiSlotKind, PluginSource, PluginUiSlot,
};
use opensecond_api::time::Timestamp as ApiTimestamp;
use opensecond_core::Clock;
use opensecond_db::{Database, PluginMigrationInput, SettingKey};
use opensecond_plugin_sdk::{
    AskResolver, CalendarReader, Capability, CoreRunService, DarkStatusReader, FleetBatchPort,
    HealthReader, HookRegistrar, MemoryReader, OnboardingHost, OpenSecondPlugin, OpsReportHost,
    PluginContext, PluginError, PluginHealth, PluginHealthStatus, PluginManifest, PluginRouter,
    PluginSlotKind, PluginStoreHandle, PluginToolRegistrar, RoomBadgePort, RoomWriter,
    SearchIndexPort, WorkspaceReadinessReader, is_valid_plugin_id, table_prefix,
};
use utoipa_axum::router::OpenApiRouter;

use crate::services::live::LiveHub;

pub use asks::KernelAskResolver;
pub use event_bus::{KernelEvent, KernelEventBus};
pub use external::ExternalPluginManager;
pub use external::adapter::ExternalPluginAdapter;
pub use external::ssrf::ExternalPluginError;
pub use health::PluginHealthTracker;
pub use hook_bus::{
    BEFORE_TURN_PER_PLUGIN_TIMEOUT, BEFORE_TURN_TOTAL_TIMEOUT, HookBus, HookBusConfig,
    MAX_TURN_ATTRIBUTIONS, WAKE_GATE_TIMEOUT, collect_context_attributions, combine_wake_gates,
    format_context_frames, pack_context_frames,
};
pub use ops_host::{EmptyOpsReportHost, KernelOpsHost};
pub use readers::{
    DbPluginStorage, KernelCalendarReader, KernelDarkStatusReader, KernelMemoryReader,
    KernelOnboardingHost, KernelRoomReader, KernelTaskReader, KernelTurnReader,
    KernelWorkspaceReadinessReader, PluginFamilyMembership,
};
pub use runtime_loader::RuntimeExtensionLoader;
pub use runtime_mcp::{
    RUNTIME_SERVER_PREFIX, RuntimeMcpTool, call_runtime_mcp_tool, list_runtime_mcp_tools,
};
pub use sockets::{
    KernelCoreRunService, KernelRoomBadges, KernelRoomWriter, KernelSearchIndex,
    NoopCoreRunService, PluginStateRegistry, TalkCoreRunService,
};
pub use tool_registry::ToolRegistry;
pub use work_evidence::{EmptyWorkEvidenceSink, KernelWorkEvidenceSink};

/// Built-in microkernel plugins registered at server startup (`ADR 0042`), Focus reading
/// turns through Perceive alone.
#[must_use]
pub fn builtin_plugins() -> Vec<Arc<dyn OpenSecondPlugin>> {
    builtin_plugins_with(None)
}

/// Built-in microkernel plugins, Focus reading turns through Perceive's per-turn lift and
/// `structured` (a model endpoint answering strict JSON readings) when given.
#[must_use]
pub fn builtin_plugins_with(
    structured: Option<Arc<dyn opensecond_plugin_focus::semantic::StructuredTurnExtractor>>,
) -> Vec<Arc<dyn OpenSecondPlugin>> {
    let perceive = opensecond_plugin_perceive::PerceivePlugin::new();
    let extraction =
        crate::services::focus_extraction::focus_extraction(perceive.focus_feed(), structured);
    builtin_plugins_around(extraction, perceive)
}

/// Built-in microkernel plugins, Focus reading turns under the owner's built-in AI setting `ai`
/// (Ember Lite by default), with Perceive's lift as its on-device tier.
#[must_use]
pub fn builtin_plugins_reading(
    ai: &crate::services::builtin_ai::BuiltinAi,
) -> Vec<Arc<dyn OpenSecondPlugin>> {
    builtin_plugins_reading_with_perceive(
        ai,
        opensecond_plugin_perceive::PerceiveBootstrapConfig::default(),
    )
}

/// Built-in microkernel plugins with explicit Perceive startup bootstrap defaults.
#[must_use]
pub fn builtin_plugins_reading_with_perceive(
    ai: &crate::services::builtin_ai::BuiltinAi,
    perceive_bootstrap: opensecond_plugin_perceive::PerceiveBootstrapConfig,
) -> Vec<Arc<dyn OpenSecondPlugin>> {
    let perceive = if perceive_bootstrap.is_empty() {
        opensecond_plugin_perceive::PerceivePlugin::new()
    } else {
        opensecond_plugin_perceive::PerceivePlugin::with_bootstrap(perceive_bootstrap)
    };
    ai.use_local(Arc::new(
        crate::services::focus_extraction::PerceiveFocusBridge::new(perceive.focus_feed()),
    ));
    let extraction =
        crate::services::focus_extraction::switched_focus_extraction(perceive.focus_feed(), ai);
    builtin_plugins_around(extraction, perceive)
}

fn builtin_plugins_around(
    extraction: opensecond_plugin_focus::semantic::FocusExtraction,
    perceive: opensecond_plugin_perceive::PerceivePlugin,
) -> Vec<Arc<dyn OpenSecondPlugin>> {
    vec![
        Arc::new(opensecond_plugin_focus::FocusPlugin::with_extraction(
            extraction,
        )),
        Arc::new(opensecond_plugin_briefings::BriefingsPlugin::new()),
        Arc::new(opensecond_plugin_memory::MemoryPlugin::with_grounding(
            Arc::new(perceive.ground_feed_for("memory")),
        )),
        Arc::new(opensecond_plugin_health::HealthPlugin::new()),
        Arc::new(opensecond_plugin_dark::DarkPlugin::new()),
        Arc::new(opensecond_plugin_beliefs::BeliefsPlugin::with_grounding(
            Arc::new(perceive.ground_feed_for("beliefs")),
        )),
        Arc::new(perceive),
        Arc::new(opensecond_plugin_connectors::JisrPlugin::new()),
        Arc::new(opensecond_plugin_wake::WakePlugin::new()),
        Arc::new(opensecond_plugin_compact::CompactPlugin::new()),
        Arc::new(opensecond_plugin_onboarding::OnboardingPlugin::new()),
        Arc::new(opensecond_plugin_ops::OpsPlugin::new()),
        Arc::new(opensecond_plugin_calendar::CalendarPlugin::new()),
        Arc::new(opensecond_plugin_voice::VoicePlugin::new()),
        Arc::new(opensecond_plugin_routines::RoutinesPlugin::new()),
        Arc::new(opensecond_plugin_notes::NotesPlugin::new()),
        Arc::new(opensecond_plugin_family::FamilyPlugin::new()),
        Arc::new(opensecond_plugin_theme::ThemePlugin::new()),
        Arc::new(opensecond_plugin_calls::CallsPlugin::new()),
        Arc::new(opensecond_plugin_hands::HandsPlugin::new()),
        Arc::new(opensecond_plugin_messaging::MessagingPlugin::new()),
        Arc::new(opensecond_plugin_lab::LabPlugin::new()),
        Arc::new(opensecond_plugin_connections::ConnectionsPlugin::new()),
        Arc::new(opensecond_plugin_provisioning::ProvisioningPlugin::new()),
        Arc::new(opensecond_plugin_screen::ScreenPlugin::new()),
        Arc::new(opensecond_plugin_tasks::TasksPlugin::new()),
        Arc::new(opensecond_plugin_agents::AgentsPlugin::new()),
    ]
}

/// Per-plugin timeout for `OpenSecondPlugin::health()` probes.
const HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(2);

/// Built-in official extensions enabled by default on a brand-new install under
/// [`PluginDefaultPolicy::MinimalFreshInstall`]. All other official extensions start disabled on
/// fresh installs and can be toggled on live in Settings -> Extensions.
pub const DEFAULT_ESSENTIAL_PLUGIN_IDS: &[&str] = &["onboarding", "memory", "compact", "theme"];

/// Returns `true` when `plugin_id` is part of the minimal fresh-install assistant baseline.
#[must_use]
pub fn is_essential_default_plugin(plugin_id: &str) -> bool {
    DEFAULT_ESSENTIAL_PLUGIN_IDS.contains(&plugin_id)
}

/// Controls initial enabled state for built-in plugins when no explicit `plugin:<id>:enabled`
/// setting has been persisted yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginDefaultPolicy {
    /// Follow each plugin's [`PluginManifest::default_enabled`] (used by tests and custom embeds).
    #[default]
    ManifestDefault,
    /// Brand-new databases start clean with only [`DEFAULT_ESSENTIAL_PLUGIN_IDS`] enabled;
    /// existing databases upgrading from older versions preserve all currently registered plugins.
    MinimalFreshInstall,
}

/// Per-plugin timeout during `SIGTERM` shutdown.
const SHUTDOWN_TIMEOUT_PER_PLUGIN: Duration = Duration::from_secs(2);

const PLUGINS_DEFAULTS_SEEDED_KEY: &str = "plugins:defaults_seeded";

#[derive(Clone, Debug)]
struct RegisteredPlugin {
    plugin: Arc<dyn OpenSecondPlugin>,
    source: PluginSource,
    enabled: bool,
    initialized: bool,
    route_prefix: Option<String>,
    mounted_route_prefix: Option<String>,
}

/// HTTP sub-router contributed by an enabled plugin.
#[derive(Clone)]
pub struct MountedRoute {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Optional prefix to nest under (or `None` to merge full-path routes directly).
    pub nest_prefix: Option<String>,
    /// Collected `utoipa-axum` router.
    pub router: OpenApiRouter<()>,
}

impl std::fmt::Debug for MountedRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MountedRoute")
            .field("plugin_id", &self.plugin_id)
            .field("nest_prefix", &self.nest_prefix)
            .finish_non_exhaustive()
    }
}

type MountedRoutes = Vec<MountedRoute>;

/// Immutable, type-indexed container of plugin-backed kernel services sealed once at startup.
#[derive(Default)]
pub struct PluginServiceMap {
    entries: std::collections::HashMap<std::any::TypeId, Box<dyn std::any::Any + Send + Sync>>,
}

impl std::fmt::Debug for PluginServiceMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginServiceMap")
            .field("entry_count", &self.entries.len())
            .finish()
    }
}

impl PluginServiceMap {
    /// Stores `service` keyed by its concrete type `T`.
    pub fn insert<T: Send + Sync + 'static>(&mut self, service: T) {
        self.entries
            .insert(std::any::TypeId::of::<T>(), Box::new(service));
    }

    /// Returns a reference to the stored service of type `T`, if present.
    #[must_use]
    pub fn get<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.entries
            .get(&std::any::TypeId::of::<T>())?
            .downcast_ref::<T>()
    }
}

/// Narrow bridge for notifying the onboarding plugin when workspace readiness changes.
pub trait OnboardingNotifier: Send + Sync {
    /// Re-evaluates readiness and emits `onboarding_changed` when a step or stage transitioned.
    fn notify_readiness_changed(&self) -> BoxFuture<'_, Result<(), PluginError>>;
}

/// Cloneable service handle registered in [`PluginServiceMap`] for onboarding notifications.
#[derive(Clone)]
pub struct OnboardingNotifierHandle(Arc<dyn OnboardingNotifier>);

impl std::fmt::Debug for OnboardingNotifierHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("OnboardingNotifierHandle")
            .finish_non_exhaustive()
    }
}

impl OnboardingNotifierHandle {
    /// Wraps an [`OnboardingNotifier`] implementation for registration in [`PluginServiceMap`].
    #[must_use]
    pub fn new(notifier: Arc<dyn OnboardingNotifier>) -> Self {
        Self(notifier)
    }

    /// Re-evaluates readiness and emits `onboarding_changed` when a step or stage transitioned.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the plugin is not initialized or reading workspace state fails.
    pub async fn notify_readiness_changed(&self) -> Result<(), PluginError> {
        self.0.notify_readiness_changed().await
    }
}

impl OnboardingNotifier for opensecond_plugin_onboarding::OnboardingPlugin {
    fn notify_readiness_changed(&self) -> BoxFuture<'_, Result<(), PluginError>> {
        Box::pin(self.notify_readiness_changed())
    }
}

/// Narrow bridge for the connector-plugin operations consumed by kernel services.
pub trait ConnectorBridge: Send + Sync {
    /// Lists every configured connector connection with lifecycle and health state.
    fn connections(
        &self,
    ) -> BoxFuture<'_, Vec<opensecond_plugin_connectors::dto::ConnectorConnection>>;

    /// Applies `update` to `connection_id`'s lifecycle metadata and persists the change.
    fn update_connection<'a>(
        &'a self,
        connection_id: &'a str,
        update: &'a (dyn Fn(&mut crate::services::connections::ConnectionMeta) + Send + Sync),
    ) -> BoxFuture<
        'a,
        Result<Option<opensecond_plugin_connectors::dto::ConnectorConnection>, PluginError>,
    >;

    /// Removes `connection_id` and its ephemeral secrets; returns whether it existed.
    fn remove_connection<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<bool, PluginError>>;

    /// Reconciles one pull request bound to `thread_id` against a matching connector.
    fn reconcile_pr_for_thread<'a>(
        &'a self,
        repo: &'a str,
        pr_number: u64,
        thread_id: opensecond_core::RoomId,
    ) -> BoxFuture<'a, Result<bool, PluginError>>;
}

/// Cloneable service handle registered in [`PluginServiceMap`] for connector-plugin operations.
#[derive(Clone)]
pub struct ConnectorBridgeHandle(Arc<dyn ConnectorBridge>);

impl std::fmt::Debug for ConnectorBridgeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ConnectorBridgeHandle")
            .finish_non_exhaustive()
    }
}

impl ConnectorBridgeHandle {
    /// Wraps a [`ConnectorBridge`] implementation for registration in [`PluginServiceMap`].
    #[must_use]
    pub fn new(bridge: Arc<dyn ConnectorBridge>) -> Self {
        Self(bridge)
    }

    /// Lists every configured connector connection with lifecycle and health state.
    pub async fn connections(&self) -> Vec<opensecond_plugin_connectors::dto::ConnectorConnection> {
        self.0.connections().await
    }

    /// Applies `update` to `connection_id`'s lifecycle metadata and persists the change.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the connector rejects the change or persistence fails.
    pub async fn update_connection(
        &self,
        connection_id: &str,
        update: &(dyn Fn(&mut crate::services::connections::ConnectionMeta) + Send + Sync),
    ) -> Result<Option<opensecond_plugin_connectors::dto::ConnectorConnection>, PluginError> {
        self.0.update_connection(connection_id, update).await
    }

    /// Removes `connection_id` and its ephemeral secrets; returns whether it existed.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when persistence fails.
    pub async fn remove_connection(&self, connection_id: &str) -> Result<bool, PluginError> {
        self.0.remove_connection(connection_id).await
    }

    /// Reconciles one pull request bound to `thread_id` against a matching connector.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the evidence sink lookup fails.
    pub async fn reconcile_pr_for_thread(
        &self,
        repo: &str,
        pr_number: u64,
        thread_id: opensecond_core::RoomId,
    ) -> Result<bool, PluginError> {
        self.0
            .reconcile_pr_for_thread(repo, pr_number, thread_id)
            .await
    }
}

impl ConnectorBridge for opensecond_plugin_connectors::JisrPlugin {
    fn connections(
        &self,
    ) -> BoxFuture<'_, Vec<opensecond_plugin_connectors::dto::ConnectorConnection>> {
        Box::pin(self.connections())
    }

    fn update_connection<'a>(
        &'a self,
        connection_id: &'a str,
        update: &'a (dyn Fn(&mut crate::services::connections::ConnectionMeta) + Send + Sync),
    ) -> BoxFuture<
        'a,
        Result<Option<opensecond_plugin_connectors::dto::ConnectorConnection>, PluginError>,
    > {
        Box::pin(self.update_connection(connection_id, update))
    }

    fn remove_connection<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<bool, PluginError>> {
        Box::pin(self.remove_connection(connection_id))
    }

    fn reconcile_pr_for_thread<'a>(
        &'a self,
        repo: &'a str,
        pr_number: u64,
        thread_id: opensecond_core::RoomId,
    ) -> BoxFuture<'a, Result<bool, PluginError>> {
        Box::pin(self.reconcile_pr_for_thread(repo, pr_number, thread_id))
    }
}

/// Narrow bridge for reading the Space-partitioned concept graph from the memory plugin.
pub trait MemoryGraphReader: Send + Sync {
    /// Reads the concept graph, optionally excluding sensitive nodes and `excluded_fact_ids`.
    fn concept_graph_filtered<'a>(
        &'a self,
        query: opensecond_plugin_memory::dto::MemoryGraphQuery,
        exclude_sensitive: bool,
        excluded_fact_ids: &'a HashSet<String>,
    ) -> BoxFuture<'a, Result<opensecond_plugin_memory::dto::MemoryGraphResponse, PluginError>>;
}

/// Cloneable service handle registered in [`PluginServiceMap`] for filtered concept-graph reads.
#[derive(Clone)]
pub struct MemoryGraphHandle(Arc<dyn MemoryGraphReader>);

impl std::fmt::Debug for MemoryGraphHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("MemoryGraphHandle").finish_non_exhaustive()
    }
}

impl MemoryGraphHandle {
    /// Wraps a [`MemoryGraphReader`] implementation for registration in [`PluginServiceMap`].
    #[must_use]
    pub fn new(reader: Arc<dyn MemoryGraphReader>) -> Self {
        Self(reader)
    }

    /// Reads the concept graph, optionally excluding sensitive nodes and `excluded_fact_ids`.
    ///
    /// # Errors
    ///
    /// [`PluginError::ToolRefused`] when the requested concept is missing or invalid; internal
    /// plugin errors otherwise.
    pub async fn concept_graph_filtered(
        &self,
        query: opensecond_plugin_memory::dto::MemoryGraphQuery,
        exclude_sensitive: bool,
        excluded_fact_ids: &HashSet<String>,
    ) -> Result<opensecond_plugin_memory::dto::MemoryGraphResponse, PluginError> {
        self.0
            .concept_graph_filtered(query, exclude_sensitive, excluded_fact_ids)
            .await
    }
}

impl MemoryGraphReader for opensecond_plugin_memory::MemoryPlugin {
    fn concept_graph_filtered<'a>(
        &'a self,
        query: opensecond_plugin_memory::dto::MemoryGraphQuery,
        exclude_sensitive: bool,
        excluded_fact_ids: &'a HashSet<String>,
    ) -> BoxFuture<'a, Result<opensecond_plugin_memory::dto::MemoryGraphResponse, PluginError>>
    {
        Box::pin(self.concept_graph_filtered(query, exclude_sensitive, excluded_fact_ids))
    }
}

/// Central microkernel host managing built-in and adapted plugins.
#[derive(Clone)]
pub struct PluginRegistry {
    db: Database,
    clock: Arc<dyn Clock>,
    time_zone: Arc<OnceLock<TimeZone>>,
    calendar_reader: Arc<OnceLock<Arc<dyn CalendarReader>>>,
    memory_reader: Arc<OnceLock<Arc<dyn MemoryReader>>>,
    health_reader: Arc<OnceLock<Arc<dyn HealthReader>>>,
    dark_status_reader: Arc<OnceLock<Arc<dyn DarkStatusReader>>>,
    workspace_readiness_reader: Arc<OnceLock<Arc<dyn WorkspaceReadinessReader>>>,
    onboarding_host: Arc<OnceLock<Arc<dyn OnboardingHost>>>,
    ops_host: Arc<OnceLock<Arc<dyn OpsReportHost>>>,
    work_evidence_sink: Arc<OnceLock<Arc<KernelWorkEvidenceSink>>>,
    ask_resolver: Arc<OnceLock<Arc<dyn AskResolver>>>,
    core_runs: Arc<OnceLock<Arc<dyn CoreRunService>>>,
    room_writer: Arc<OnceLock<Arc<dyn RoomWriter>>>,
    search_index: Arc<OnceLock<Arc<dyn SearchIndexPort>>>,
    room_badges: Arc<OnceLock<Arc<dyn RoomBadgePort>>>,
    fleet_batch_port: Arc<OnceLock<Arc<dyn FleetBatchPort>>>,
    state_registry: PluginStateRegistry,
    services: Arc<OnceLock<PluginServiceMap>>,
    plugins: Arc<Vec<Arc<dyn OpenSecondPlugin>>>,
    registered: Arc<RwLock<Vec<RegisteredPlugin>>>,
    mounted_routes: Arc<RwLock<MountedRoutes>>,
    booted: Arc<std::sync::atomic::AtomicBool>,
    default_policy: PluginDefaultPolicy,
    toggle_lock: Arc<tokio::sync::Mutex<()>>,
    health: PluginHealthTracker,
    hooks: HookBus,
    tools: ToolRegistry,
    events: KernelEventBus,
    external: ExternalPluginManager,
}

impl std::fmt::Debug for PluginRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginRegistry")
            .field("plugin_count", &self.plugins.len())
            .field(
                "booted",
                &self.booted.load(std::sync::atomic::Ordering::Relaxed),
            )
            .field("tools", &self.tools)
            .finish_non_exhaustive()
    }
}

impl PluginRegistry {
    /// Creates a new registry over `db`, `live`, `clock`, and `plugins` using default hook
    /// timing and circuit-breaker settings.
    #[must_use]
    pub fn new(
        db: Database,
        live: LiveHub,
        clock: Arc<dyn Clock>,
        plugins: Vec<Arc<dyn OpenSecondPlugin>>,
    ) -> Self {
        Self::with_hook_config(db, live, clock, plugins, HookBusConfig::default())
    }

    /// Creates a registry with explicit [`HookBusConfig`] overrides (primarily for testing).
    #[must_use]
    pub fn with_hook_config(
        db: Database,
        live: LiveHub,
        clock: Arc<dyn Clock>,
        plugins: Vec<Arc<dyn OpenSecondPlugin>>,
        hook_config: HookBusConfig,
    ) -> Self {
        let per_plugin_timeout = hook_config.per_plugin_timeout;
        let builtin_ids: HashSet<String> = plugins
            .iter()
            .map(|plugin| plugin.manifest().id.to_string())
            .collect();
        let events = KernelEventBus::new(live, Arc::clone(&clock));
        let health = PluginHealthTracker::new(
            hook_config.circuit_threshold,
            hook_config.circuit_cooldown,
            Arc::clone(&clock),
            events.clone(),
        );
        let hooks = HookBus::new(hook_config, health.clone(), events.clone());
        let tools = ToolRegistry::new();
        let external = ExternalPluginManager::new(
            db.clone(),
            Arc::clone(&clock),
            builtin_ids,
            per_plugin_timeout,
        );
        let registered: Arc<RwLock<Vec<RegisteredPlugin>>> = Arc::default();
        let state_registry = PluginStateRegistry::new();
        let predicate_registered = Arc::clone(&registered);
        state_registry.set_enabled_predicate(Arc::new(move |plugin_id: &str| {
            let guard = predicate_registered
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .iter()
                .find(|entry| entry.plugin.manifest().id == plugin_id)
                .is_none_or(|entry| entry.enabled)
        }));
        Self {
            db,
            clock,
            time_zone: Arc::new(OnceLock::new()),
            calendar_reader: Arc::new(OnceLock::new()),
            memory_reader: Arc::new(OnceLock::new()),
            health_reader: Arc::new(OnceLock::new()),
            dark_status_reader: Arc::new(OnceLock::new()),
            workspace_readiness_reader: Arc::new(OnceLock::new()),
            onboarding_host: Arc::new(OnceLock::new()),
            ops_host: Arc::new(OnceLock::new()),
            work_evidence_sink: Arc::new(OnceLock::new()),
            ask_resolver: Arc::new(OnceLock::new()),
            core_runs: Arc::new(OnceLock::new()),
            room_writer: Arc::new(OnceLock::new()),
            search_index: Arc::new(OnceLock::new()),
            room_badges: Arc::new(OnceLock::new()),
            fleet_batch_port: Arc::new(OnceLock::new()),
            state_registry,
            services: Arc::new(OnceLock::new()),
            plugins: Arc::new(plugins),
            registered,
            mounted_routes: Arc::default(),
            booted: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            default_policy: PluginDefaultPolicy::ManifestDefault,
            toggle_lock: Arc::new(tokio::sync::Mutex::new(())),
            health,
            hooks,
            tools,
            events,
            external,
        }
    }

    /// Configures how initial enabled state is chosen on brand-new databases.
    #[must_use]
    pub fn with_default_policy(mut self, policy: PluginDefaultPolicy) -> Self {
        self.default_policy = policy;
        self
    }

    /// Configures the server local time zone injected into [`PluginContext`].
    pub fn use_time_zone(&self, zone: TimeZone) {
        drop(self.time_zone.set(zone));
    }

    /// Binds a read-only [`CalendarReader`] for plugins declaring [`Capability::ReadCalendar`].
    pub fn use_calendar_reader(&self, reader: Arc<dyn CalendarReader>) {
        drop(self.calendar_reader.set(reader));
    }

    /// Binds a read-only [`MemoryReader`] for plugins declaring [`Capability::ReadMemory`].
    pub fn use_memory_reader(&self, reader: Arc<dyn MemoryReader>) {
        drop(self.memory_reader.set(reader));
    }

    /// Binds a read-only [`HealthReader`] for plugins declaring [`Capability::ReadHealth`].
    pub fn use_health_reader(&self, reader: Arc<dyn HealthReader>) {
        drop(self.health_reader.set(reader));
    }

    /// Binds a non-sensitive [`DarkStatusReader`] for plugins declaring
    /// [`Capability::ReadDarkStatus`].
    pub fn use_dark_status_reader(&self, reader: Arc<dyn DarkStatusReader>) {
        drop(self.dark_status_reader.set(reader));
    }

    /// Binds the consolidated read-only [`WorkspaceReadinessReader`] for onboarding plugins.
    pub fn use_workspace_readiness_reader(&self, reader: Arc<dyn WorkspaceReadinessReader>) {
        drop(self.workspace_readiness_reader.set(reader));
    }

    /// Binds the narrow [`OnboardingHost`] bridge for guided turns and pairing codes.
    pub fn use_onboarding_host(&self, host: Arc<dyn OnboardingHost>) {
        drop(self.onboarding_host.set(host));
    }

    /// Binds the narrow [`OpsReportHost`] bridge for Report to Ops forensics and posting.
    pub fn use_ops_host(&self, host: Arc<dyn OpsReportHost>) {
        drop(self.ops_host.set(host));
    }

    /// Binds the kernel [`KernelWorkEvidenceSink`] for built-in inbound connectors declaring
    /// [`Capability::WriteWorkEvidence`].
    pub fn use_work_evidence_sink(&self, sink: Arc<KernelWorkEvidenceSink>) {
        drop(self.work_evidence_sink.set(sink));
    }

    /// Binds the [`AskResolver`] for plugins declaring [`Capability::ResolveAsks`].
    pub fn use_ask_resolver(&self, resolver: Arc<dyn AskResolver>) {
        drop(self.ask_resolver.set(resolver));
    }

    /// Binds the optional [`CoreRunService`] socket exposed to built-in plugins.
    pub fn use_core_runs(&self, service: Arc<dyn CoreRunService>) {
        drop(self.core_runs.set(service));
    }

    /// Binds the optional narrow [`RoomWriter`] socket exposed to built-in plugins.
    pub fn use_room_writer(&self, writer: Arc<dyn RoomWriter>) {
        drop(self.room_writer.set(writer));
    }

    /// Overrides the shared [`SearchIndexPort`] socket exposed to built-in plugins.
    pub fn use_search_index(&self, index: Arc<dyn SearchIndexPort>) {
        drop(self.search_index.set(index));
    }

    /// Overrides the shared [`RoomBadgePort`] socket exposed to built-in plugins.
    pub fn use_room_badges(&self, badges: Arc<dyn RoomBadgePort>) {
        drop(self.room_badges.set(badges));
    }

    /// Binds the [`FleetBatchPort`] for plugins declaring [`Capability::FleetDispatch`].
    pub fn use_fleet_batch_port(&self, port: Arc<dyn FleetBatchPort>) {
        drop(self.fleet_batch_port.set(port));
    }

    /// Registry aggregating plugin state slices, needs-you items, and `state_changed` events.
    #[must_use]
    pub fn state_registry(&self) -> &PluginStateRegistry {
        &self.state_registry
    }

    /// Returns whether a built-in plugin with `id` is registered in this host.
    #[must_use]
    pub fn has_plugin(&self, id: &str) -> bool {
        self.plugins.iter().any(|plugin| plugin.manifest().id == id)
    }

    /// Seals the immutable map of plugin-backed kernel services during startup.
    pub fn register_services(&self, services: PluginServiceMap) {
        drop(self.services.set(services));
    }

    /// Returns a typed reference to a sealed plugin-backed kernel service, if registered.
    #[must_use]
    pub fn service<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.services.get()?.get::<T>()
    }

    /// Returns whether plugin `plugin_id` is booted, enabled, and declares `capability`.
    #[must_use]
    pub fn has_enabled_capability(&self, plugin_id: &str, capability: Capability) -> bool {
        let Ok(registered) = self.registered.read() else {
            return false;
        };
        registered.iter().any(|entry| {
            entry.enabled
                && entry.plugin.manifest().id == plugin_id
                && entry.plugin.manifest().has_capability(capability)
        })
    }

    /// Returns a typed reference to a registered built-in plugin by `id`, if present.
    #[must_use]
    pub fn plugin_as<T: OpenSecondPlugin + 'static>(&self, id: &str) -> Option<&T> {
        self.plugins
            .iter()
            .find(|plugin| plugin.manifest().id == id)
            .and_then(|plugin| plugin.as_any()?.downcast_ref::<T>())
    }

    /// Validates manifests, runs `PluginMigration`s in order, initializes enabled plugins with
    /// capability-gated contexts, registers hooks/tools, and collects scoped HTTP sub-routers.
    ///
    /// Idempotent when called multiple times after a successful boot.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when validation, migration, initialization, or registration fails.
    pub async fn boot(&self) -> Result<(), PluginError> {
        if self.booted.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }

        let mut seen_ids = HashSet::new();
        let mut seen_prefixes = HashSet::new();
        for plugin in self.plugins.iter() {
            let manifest = plugin.manifest();
            if !is_valid_plugin_id(&manifest.id) {
                return Err(PluginError::InvalidId(manifest.id.to_string()));
            }
            if !seen_ids.insert(manifest.id.to_string()) {
                return Err(PluginError::DuplicatePlugin(manifest.id.to_string()));
            }
            let prefix = table_prefix(&manifest.id);
            if !seen_prefixes.insert(prefix) {
                return Err(PluginError::DuplicatePlugin(manifest.id.to_string()));
            }
        }

        self.seed_default_plugin_states().await?;

        let mut booted_entries = Vec::with_capacity(self.plugins.len());
        let mut mounted_routes = Vec::new();
        let mut seen_route_prefixes = HashSet::new();

        for plugin in self.plugins.iter() {
            let manifest = plugin.manifest().clone();
            let id = manifest.id.to_string();
            let router = plugin.register_routes(PluginRouter::new());
            let mounted_route_prefix = Self::mount_plugin_routes(
                &id,
                &manifest,
                plugin.route_prefix(),
                router,
                &mut mounted_routes,
                &mut seen_route_prefixes,
            )?;

            let enabled = self.is_enabled(&manifest).await?;
            if !enabled {
                self.health.mark_disabled(&manifest.id);
                booted_entries.push(RegisteredPlugin {
                    plugin: Arc::clone(plugin),
                    source: PluginSource::Builtin,
                    enabled: false,
                    initialized: false,
                    route_prefix: None,
                    mounted_route_prefix,
                });
                continue;
            }

            let entry = match self.boot_one(plugin, manifest, mounted_route_prefix).await {
                Ok(entry) => entry,
                Err(err) => {
                    self.health.mark_boot_failed(&id, err.to_string());
                    return Err(err);
                }
            };
            booted_entries.push(entry);
        }

        self.boot_external_plugins(&seen_ids, &mut booted_entries)
            .await?;

        *self
            .registered
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = booted_entries;
        *self
            .mounted_routes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = mounted_routes;
        self.booted
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    fn effective_default_enabled(&self, manifest: &PluginManifest) -> bool {
        match self.default_policy {
            PluginDefaultPolicy::ManifestDefault => manifest.default_enabled,
            PluginDefaultPolicy::MinimalFreshInstall => {
                manifest.default_enabled && is_essential_default_plugin(&manifest.id)
            }
        }
    }

    async fn seed_default_plugin_states(&self) -> Result<(), PluginError> {
        if self.default_policy != PluginDefaultPolicy::MinimalFreshInstall {
            return Ok(());
        }
        let seeded_key: SettingKey<bool> =
            SettingKey::named(PLUGINS_DEFAULTS_SEEDED_KEY.to_owned());
        if self
            .db
            .settings()
            .get_or(&seeded_key, false)
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?
        {
            // Upgrades from releases that seeded `plugins:defaults_seeded` before `agents` was
            // extracted must preserve `agents` enabled whenever legacy custom bots or delegation
            // groups already exist, while keeping minimal fresh installs cleanly disabled.
            if self
                .plugins
                .iter()
                .any(|plugin| plugin.manifest().id == opensecond_plugin_agents::AGENTS_PLUGIN_ID)
            {
                let agents_key: SettingKey<bool> = SettingKey::named(format!(
                    "plugin:{}:enabled",
                    opensecond_plugin_agents::AGENTS_PLUGIN_ID
                ));
                let already_set = self
                    .db
                    .settings()
                    .get(&agents_key)
                    .await
                    .map_err(|err| PluginError::Storage(err.to_string()))?;
                if already_set.is_none() {
                    let preserve_agents = self
                        .db
                        .has_legacy_custom_agents()
                        .await
                        .map_err(|err| PluginError::Storage(err.to_string()))?;
                    self.db
                        .settings()
                        .set(&agents_key, &preserve_agents)
                        .await
                        .map_err(|err| PluginError::Storage(err.to_string()))?;
                }
            }
            return Ok(());
        }
        let is_existing_workspace = self
            .db
            .has_existing_workspace_state()
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        for plugin in self.plugins.iter() {
            let manifest = plugin.manifest();
            let key: SettingKey<bool> =
                SettingKey::named(format!("plugin:{}:enabled", manifest.id));
            let already_set = self
                .db
                .settings()
                .get(&key)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            if already_set.is_none() {
                let initial = if is_existing_workspace {
                    manifest.default_enabled
                } else {
                    self.effective_default_enabled(manifest)
                };
                self.db
                    .settings()
                    .set(&key, &initial)
                    .await
                    .map_err(|err| PluginError::Storage(err.to_string()))?;
            }
        }
        self.db
            .settings()
            .set(&seeded_key, &true)
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        Ok(())
    }

    async fn is_enabled(&self, manifest: &PluginManifest) -> Result<bool, PluginError> {
        let key: SettingKey<bool> = SettingKey::named(format!("plugin:{}:enabled", manifest.id));
        self.db
            .settings()
            .get_or(&key, self.effective_default_enabled(manifest))
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))
    }

    /// Returns `true` when plugin `plugin_id` is currently enabled in the live registry.
    #[must_use]
    pub fn is_plugin_enabled(&self, plugin_id: &str) -> bool {
        let Ok(registered) = self.registered.read() else {
            return false;
        };
        registered
            .iter()
            .any(|entry| entry.enabled && entry.plugin.manifest().id == plugin_id)
    }

    /// Returns a cycle-free read-only predicate reporting whether a plugin identifier is currently
    /// enabled in this registry.
    #[must_use]
    pub fn enabled_checker(&self) -> Arc<dyn Fn(&str) -> bool + Send + Sync> {
        let weak = Arc::downgrade(&self.registered);
        Arc::new(move |plugin_id: &str| {
            let Some(registered) = weak.upgrade() else {
                return false;
            };
            let Ok(guard) = registered.read() else {
                return false;
            };
            guard
                .iter()
                .any(|entry| entry.enabled && entry.plugin.manifest().id == plugin_id)
        })
    }

    /// Enables or disables a registered built-in official extension live without restarting the
    /// server. Persists `plugin:<id>:enabled`, runs storage migrations and `init()` lazily on
    /// first enable, mounts/unmounts hooks and MCP tools, updates live route gating, and emits a
    /// `plugins.changed` SSE `plugin_event`.
    ///
    /// Returns `Ok(None)` when no built-in plugin with `plugin_id` is registered.
    ///
    /// # Errors
    ///
    /// [`PluginError`] if persisting settings, running migrations, or initializing the plugin fails.
    pub async fn set_plugin_enabled(
        &self,
        plugin_id: &str,
        enabled: bool,
    ) -> Result<Option<PluginDescriptor>, PluginError> {
        let _guard = self.toggle_lock.lock().await;
        let existing = {
            let guard = self
                .registered
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .iter()
                .find(|entry| {
                    entry.source == PluginSource::Builtin && entry.plugin.manifest().id == plugin_id
                })
                .cloned()
        };
        let Some(entry) = existing else {
            return Ok(None);
        };
        let manifest = entry.plugin.manifest().clone();
        let key: SettingKey<bool> = SettingKey::named(format!("plugin:{plugin_id}:enabled"));

        if enabled && !entry.enabled {
            if !entry.initialized {
                self.initialize_builtin_plugin(&entry.plugin, &manifest)
                    .await?;
            }
            self.register_builtin_runtime(&entry.plugin, &manifest)?;
            self.db
                .settings()
                .set(&key, &true)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            self.health.mark_enabled(plugin_id);
            {
                let mut guard = self
                    .registered
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(slot) = guard.iter_mut().find(|item| {
                    item.source == PluginSource::Builtin && item.plugin.manifest().id == plugin_id
                }) {
                    slot.enabled = true;
                    slot.initialized = true;
                    slot.route_prefix = slot.mounted_route_prefix.clone();
                }
            }
            self.events
                .publish_plugin_event(opensecond_plugin_sdk::PluginEvent {
                    plugin_id: opensecond_plugin_sdk::KERNEL_PLUGIN_ID.to_owned(),
                    topic: "plugins.changed".to_owned(),
                    payload: serde_json::json!({ "pluginId": plugin_id, "enabled": true }),
                });
        } else if !enabled && entry.enabled {
            self.db
                .settings()
                .set(&key, &false)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
            self.hooks.unregister_plugin(plugin_id);
            self.tools.unregister_plugin(plugin_id);
            self.health.mark_disabled(plugin_id);
            {
                let mut guard = self
                    .registered
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(slot) = guard.iter_mut().find(|item| {
                    item.source == PluginSource::Builtin && item.plugin.manifest().id == plugin_id
                }) {
                    slot.enabled = false;
                    slot.route_prefix = None;
                }
            }
            self.events
                .publish_plugin_event(opensecond_plugin_sdk::PluginEvent {
                    plugin_id: opensecond_plugin_sdk::KERNEL_PLUGIN_ID.to_owned(),
                    topic: "plugins.changed".to_owned(),
                    payload: serde_json::json!({ "pluginId": plugin_id, "enabled": false }),
                });
        } else {
            self.db
                .settings()
                .set(&key, &enabled)
                .await
                .map_err(|err| PluginError::Storage(err.to_string()))?;
        }

        let updated = self
            .list()
            .await
            .into_iter()
            .find(|desc| desc.id == plugin_id);
        Ok(updated)
    }

    async fn initialize_builtin_plugin(
        &self,
        plugin: &Arc<dyn OpenSecondPlugin>,
        manifest: &PluginManifest,
    ) -> Result<(), PluginError> {
        let id = manifest.id.to_string();
        let migrations = plugin.migrations();
        if (!migrations.is_empty() || !manifest.migrations.is_empty())
            && !manifest.has_capability(Capability::PluginStorage)
        {
            return Err(PluginError::CapabilityDenied {
                plugin_id: id,
                capability: Capability::PluginStorage,
            });
        }

        let store = self
            .db
            .plugin_store(&id)
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        if !migrations.is_empty() {
            let db_migrations: Vec<PluginMigrationInput> = migrations
                .into_iter()
                .map(|m| PluginMigrationInput {
                    version: m.version,
                    name: m.name,
                    sql: m.sql,
                })
                .collect();
            store
                .apply_migrations(&db_migrations, self.clock.now())
                .await
                .map_err(|err| PluginError::Migration(err.to_string()))?;
            self.migrate_legacy_plugin_tables(&id).await?;
        }

        if id == opensecond_plugin_provisioning::PROVISIONING_PLUGIN_ID {
            let report = self
                .db
                .migrate_legacy_provisioning_settings()
                .await
                .map_err(|err| {
                    tracing::error!(
                        plugin = %id,
                        %err,
                        "failed migrating legacy Core provisioning settings"
                    );
                    PluginError::Storage(err.to_string())
                })?;
            if report.rows_copied > 0 {
                tracing::info!(
                    plugin = %id,
                    rows_copied = report.rows_copied,
                    "migrated legacy Core provisioning settings into plugin namespace"
                );
            }
        }

        let ctx = self.build_context(manifest, store, true);
        plugin.init(&ctx).await
    }

    async fn migrate_legacy_plugin_tables(&self, id: &str) -> Result<(), PluginError> {
        if id == opensecond_plugin_tasks::TASKS_PLUGIN_ID {
            let report = self
                .db
                .migrate_legacy_tasks_to_plugin_tables()
                .await
                .map_err(|err| {
                    tracing::error!(
                        %err,
                        "failed migrating legacy Core task rows into tasks plugin tables"
                    );
                    PluginError::Storage(err.to_string())
                })?;
            if report.rows_copied > 0 {
                tracing::info!(
                    rows_copied = report.rows_copied,
                    "migrated legacy Core task rows into tasks plugin tables"
                );
            }
        } else if matches!(
            id,
            opensecond_plugin_notes::NOTES_PLUGIN_ID
                | opensecond_plugin_calendar::CALENDAR_PLUGIN_ID
                | opensecond_plugin_health::HEALTH_PLUGIN_ID
                | opensecond_plugin_family::FAMILY_PLUGIN_ID
                | opensecond_plugin_routines::ROUTINES_PLUGIN_ID
                | opensecond_plugin_hands::HANDS_PLUGIN_ID
                | opensecond_plugin_calls::CALLS_PLUGIN_ID
                | opensecond_plugin_voice::VOICE_PLUGIN_ID
                | opensecond_plugin_messaging::MESSAGING_PLUGIN_ID
                | opensecond_plugin_lab::LAB_PLUGIN_ID
                | opensecond_plugin_memory::MEMORY_PLUGIN_ID
                | opensecond_plugin_theme::THEME_PLUGIN_ID
                | opensecond_plugin_agents::AGENTS_PLUGIN_ID
        ) {
            let report = self
                .db
                .migrate_legacy_verticals_to_plugin_tables()
                .await
                .map_err(|err| {
                    tracing::error!(
                        plugin = %id,
                        %err,
                        "failed migrating legacy Core vertical rows into plugin tables"
                    );
                    PluginError::Storage(err.to_string())
                })?;
            if report.rows_copied > 0 {
                tracing::info!(
                    plugin = %id,
                    rows_copied = report.rows_copied,
                    "migrated legacy Core vertical rows into plugin tables"
                );
            }
        }
        Ok(())
    }

    fn register_builtin_runtime(
        &self,
        plugin: &Arc<dyn OpenSecondPlugin>,
        manifest: &PluginManifest,
    ) -> Result<(), PluginError> {
        let id = manifest.id.as_ref();
        self.hooks.unregister_plugin(id);
        self.tools.unregister_plugin(id);

        let mut hook_registrar = HookRegistrar::new(manifest);
        plugin.register_hooks(&mut hook_registrar)?;
        self.hooks
            .register_from(id, hook_registrar.into_registrations());

        let mut tool_registrar = PluginToolRegistrar::new(manifest);
        plugin.register_tools(&mut tool_registrar)?;
        let mut plugin_tools = tool_registrar.into_tools();
        if id == opensecond_plugin_tasks::TASKS_PLUGIN_ID {
            // Core owns the pure settings-backed watch/loop/concern tools (`watch.rs`).
            plugin_tools
                .retain(|entry| !crate::mcp::tools::CORE_WATCH_TOOLS.contains(&entry.tool.name()));
        }
        if let Err(err) = self.tools.register_plugin_tools(plugin_tools) {
            self.hooks.unregister_plugin(id);
            return Err(err);
        }
        Ok(())
    }

    async fn boot_one(
        &self,
        plugin: &Arc<dyn OpenSecondPlugin>,
        manifest: PluginManifest,
        mounted_route_prefix: Option<String>,
    ) -> Result<RegisteredPlugin, PluginError> {
        self.initialize_builtin_plugin(plugin, &manifest).await?;
        self.register_builtin_runtime(plugin, &manifest)?;

        Ok(RegisteredPlugin {
            plugin: Arc::clone(plugin),
            source: PluginSource::Builtin,
            enabled: true,
            initialized: true,
            route_prefix: mounted_route_prefix.clone(),
            mounted_route_prefix,
        })
    }

    fn mount_plugin_routes(
        id: &str,
        manifest: &PluginManifest,
        custom_prefix: Option<&str>,
        router: PluginRouter,
        mounted_routes: &mut Vec<MountedRoute>,
        seen_route_prefixes: &mut HashSet<String>,
    ) -> Result<Option<String>, PluginError> {
        if router.is_empty() {
            return Ok(None);
        }
        if !manifest.has_capability(Capability::RegisterRoutes) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: id.to_owned(),
                capability: Capability::RegisterRoutes,
            });
        }
        let inner = router.into_inner();
        let has_absolute_paths = !inner.get_openapi().paths.paths.is_empty()
            && inner.get_openapi().paths.paths.keys().all(|path| {
                path.starts_with("/api/") || path == "/family" || path.starts_with("/family/")
            });
        if let Some(custom_prefix) = custom_prefix {
            let valid_prefix = custom_prefix.starts_with("/api/") || custom_prefix == "/family";
            if !valid_prefix || custom_prefix.ends_with('/') {
                return Err(PluginError::Internal(format!(
                    "plugin '{id}' declared invalid custom route_prefix '{custom_prefix}'"
                )));
            }
            if !seen_route_prefixes.insert(custom_prefix.to_owned()) {
                return Err(PluginError::Internal(format!(
                    "plugin '{id}' declared duplicate route_prefix '{custom_prefix}'"
                )));
            }
            mounted_routes.push(MountedRoute {
                plugin_id: id.to_owned(),
                nest_prefix: None,
                router: inner,
            });
            return Ok(Some(custom_prefix.to_owned()));
        }
        let default_prefix = format!("/api/plugins/{id}");
        seen_route_prefixes.insert(default_prefix.clone());
        mounted_routes.push(MountedRoute {
            plugin_id: id.to_owned(),
            nest_prefix: (!has_absolute_paths).then(|| default_prefix.clone()),
            router: inner,
        });
        Ok(Some(default_prefix))
    }

    async fn boot_external_plugins(
        &self,
        builtin_ids: &HashSet<String>,
        booted_entries: &mut Vec<RegisteredPlugin>,
    ) -> Result<(), PluginError> {
        let rows = self
            .db
            .external_plugins()
            .list()
            .await
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        for row in rows {
            if builtin_ids.contains(&row.id) {
                tracing::warn!(
                    plugin = %row.id,
                    "ignoring persisted external plugin colliding with built-in plugin id"
                );
                continue;
            }
            let adapter = match self.external.adapter_from_stored(&row) {
                Ok(adapter) => Arc::new(adapter),
                Err(err) => {
                    tracing::warn!(plugin = %row.id, %err, "failed to load external plugin from DB");
                    self.health.mark_boot_failed(&row.id, err.to_string());
                    continue;
                }
            };
            let activate = row.capabilities_approved && row.enabled;
            if !activate {
                self.health.mark_disabled(&row.id);
                booted_entries.push(RegisteredPlugin {
                    plugin: adapter,
                    source: PluginSource::External,
                    enabled: false,
                    initialized: false,
                    route_prefix: None,
                    mounted_route_prefix: None,
                });
                continue;
            }
            match self.activate_external_entry(Arc::clone(&adapter)).await {
                Ok(entry) => booted_entries.push(entry),
                Err(err) => {
                    tracing::warn!(plugin = %row.id, %err, "external plugin activation failed");
                    self.health.mark_boot_failed(&row.id, err.to_string());
                    booted_entries.push(RegisteredPlugin {
                        plugin: adapter,
                        source: PluginSource::External,
                        enabled: false,
                        initialized: false,
                        route_prefix: None,
                        mounted_route_prefix: None,
                    });
                }
            }
        }
        Ok(())
    }

    async fn activate_external_entry(
        &self,
        adapter: Arc<ExternalPluginAdapter>,
    ) -> Result<RegisteredPlugin, PluginError> {
        let manifest = adapter.manifest().clone();
        let id = manifest.id.to_string();
        let plugin: Arc<dyn OpenSecondPlugin> = adapter;
        let store = self
            .db
            .plugin_store(&id)
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        let ctx = self.build_context(&manifest, store, false);
        plugin.init(&ctx).await?;

        let mut hook_registrar = HookRegistrar::new(&manifest);
        plugin.register_hooks(&mut hook_registrar)?;
        self.hooks
            .register_from(id.as_str(), hook_registrar.into_registrations());

        let mut tool_registrar = PluginToolRegistrar::new(&manifest);
        if let Err(err) = plugin.register_tools(&mut tool_registrar).and_then(|()| {
            self.tools
                .register_plugin_tools(tool_registrar.into_tools())
        }) {
            self.hooks.unregister_plugin(&id);
            return Err(err);
        }

        self.health.mark_enabled(&id);
        let route_prefix = manifest
            .has_capability(Capability::RegisterRoutes)
            .then(|| format!("/api/plugins/external/{id}/proxy"));
        Ok(RegisteredPlugin {
            plugin,
            source: PluginSource::External,
            enabled: true,
            initialized: true,
            route_prefix: route_prefix.clone(),
            mounted_route_prefix: route_prefix,
        })
    }

    /// Installs, updates, activates, or deactivates a runtime external plugin adapter inside the
    /// live microkernel host.
    ///
    /// # Errors
    ///
    /// [`PluginError`] if initializing hooks or registering MCP tools fails.
    pub(crate) async fn upsert_external_adapter(
        &self,
        adapter: Arc<ExternalPluginAdapter>,
        activate: bool,
    ) -> Result<(), PluginError> {
        let id = adapter.manifest().id.to_string();
        self.hooks.unregister_plugin(&id);
        self.tools.unregister_plugin(&id);

        if activate {
            match self.activate_external_entry(Arc::clone(&adapter)).await {
                Ok(entry) => {
                    self.replace_external_entry(entry);
                    Ok(())
                }
                Err(err) => {
                    self.health.mark_boot_failed(&id, err.to_string());
                    self.replace_external_entry(RegisteredPlugin {
                        plugin: adapter,
                        source: PluginSource::External,
                        enabled: false,
                        initialized: false,
                        route_prefix: None,
                        mounted_route_prefix: None,
                    });
                    Err(err)
                }
            }
        } else {
            self.health.mark_disabled(&id);
            self.replace_external_entry(RegisteredPlugin {
                plugin: adapter,
                source: PluginSource::External,
                enabled: false,
                initialized: false,
                route_prefix: None,
                mounted_route_prefix: None,
            });
            Ok(())
        }
    }

    /// Unmounts hooks, MCP tools, health state, and discovery metadata for an uninstalled external
    /// plugin, invoking best-effort shutdown if currently active.
    pub(crate) async fn remove_external_adapter(&self, id: &str) {
        let existing = {
            let mut guard = self
                .registered
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let pos = guard.iter().position(|entry| {
                entry.source == PluginSource::External && entry.plugin.manifest().id == id
            });
            pos.map(|idx| guard.remove(idx))
        };
        self.hooks.unregister_plugin(id);
        self.tools.unregister_plugin(id);
        self.health.remove(id);
        if let Some(entry) = existing
            && entry.enabled
        {
            let plugin = Arc::clone(&entry.plugin);
            let task = tokio::spawn(async move { plugin.shutdown().await });
            drop(tokio::time::timeout(SHUTDOWN_TIMEOUT_PER_PLUGIN, task).await);
        }
    }

    fn replace_external_entry(&self, entry: RegisteredPlugin) {
        let target_id = entry.plugin.manifest().id.to_string();
        let mut guard = self
            .registered
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(slot) = guard.iter_mut().find(|existing| {
            existing.source == PluginSource::External && existing.plugin.manifest().id == target_id
        }) {
            *slot = entry;
        } else {
            guard.push(entry);
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "wires capability-gated kernel ports into PluginContext builder"
    )]
    fn build_context(
        &self,
        manifest: &PluginManifest,
        store: opensecond_db::PluginStore,
        is_builtin: bool,
    ) -> PluginContext {
        let zone = self
            .time_zone
            .get()
            .cloned()
            .unwrap_or_else(TimeZone::system);
        let mut builder = PluginContext::builder(manifest.clone())
            .with_clock(Arc::clone(&self.clock))
            .with_time_zone(zone);
        if manifest.has_capability(Capability::ReadTasks) {
            builder = builder.with_task_reader(Arc::new(KernelTaskReader::new()));
        }
        if manifest.has_capability(Capability::ReadRooms) {
            builder = builder.with_room_reader(Arc::new(
                KernelRoomReader::new(self.db.rooms()).with_scopes(self.db.scopes()),
            ));
        }
        if manifest.has_capability(Capability::ReadTurns) {
            builder = builder.with_turn_reader(Arc::new(KernelTurnReader::new(self.db.messages())));
        }
        if manifest.has_capability(Capability::ReadCalendar) {
            let reader = self
                .calendar_reader
                .get()
                .cloned()
                .unwrap_or_else(|| Arc::new(readers::EmptyCalendarReader));
            builder = builder.with_calendar_reader(reader);
        }
        if manifest.has_capability(Capability::ReadMemory) {
            let reader = self
                .memory_reader
                .get()
                .cloned()
                .unwrap_or_else(|| Arc::new(readers::EmptyMemoryReader));
            builder = builder.with_memory_reader(reader);
        }
        if manifest.has_capability(Capability::ReadHealth) {
            let reader = self
                .health_reader
                .get()
                .cloned()
                .unwrap_or_else(|| Arc::new(readers::EmptyHealthReader));
            builder = builder.with_health_reader(reader);
        }
        if manifest.has_capability(Capability::ReadDarkStatus) {
            let reader = self
                .dark_status_reader
                .get()
                .cloned()
                .unwrap_or_else(|| Arc::new(readers::EmptyDarkStatusReader));
            builder = builder.with_dark_status_reader(reader);
        }
        if manifest.has_capability(Capability::ResolveAsks)
            && let Some(resolver) = self.ask_resolver.get()
        {
            builder = builder.with_ask_resolver(Arc::clone(resolver));
        }
        if manifest.has_capability(Capability::PluginStorage) {
            builder = builder.with_plugin_store(PluginStoreHandle::new(Arc::new(
                DbPluginStorage::new(store),
            )));
        }
        if manifest.has_capability(Capability::EmitEvents) {
            let publisher = self.events.publisher_for(&manifest.id);
            builder = builder.with_event_publisher(publisher);
        }
        // Every plugin hears what its routines skip while a connection is out, behind its own
        // declared capabilities only.
        builder = builder.with_outage_reader(Arc::new(readers::KernelOutageReader::new(
            self.db.dependencies(),
            manifest,
        )));
        let readiness = self
            .workspace_readiness_reader
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(readers::EmptyWorkspaceReadinessReader));
        builder = builder.with_workspace_readiness_reader(readiness);
        let onboarding_host = self
            .onboarding_host
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(readers::EmptyOnboardingHost));
        builder = builder.with_onboarding_host(onboarding_host);
        if manifest.has_capability(Capability::ReportIncidents) {
            let ops_host = self
                .ops_host
                .get()
                .cloned()
                .unwrap_or_else(|| Arc::new(EmptyOpsReportHost));
            builder = builder.with_ops_host(ops_host);
        }
        if is_builtin && manifest.has_capability(Capability::WriteWorkEvidence) {
            let sink: Arc<dyn opensecond_plugin_sdk::WorkEvidenceSink> =
                match self.work_evidence_sink.get() {
                    Some(kernel_sink) => Arc::new(kernel_sink.for_plugin(manifest.id.as_ref())),
                    None => Arc::new(EmptyWorkEvidenceSink),
                };
            builder = builder.with_work_evidence_sink(sink);
        }
        if is_builtin {
            if let Some(core_runs) = self.core_runs.get() {
                builder = builder.with_core_runs(Arc::clone(core_runs));
            }
            if let Some(room_writer) = self.room_writer.get() {
                builder = builder.with_room_writer(Arc::clone(room_writer));
            }
            let search_index = self
                .search_index
                .get()
                .cloned()
                .unwrap_or_else(|| Arc::new(KernelSearchIndex::new(self.db.search_docs())));
            builder = builder.with_search_index(search_index);
            let room_badges = self
                .room_badges
                .get()
                .cloned()
                .unwrap_or_else(|| Arc::new(KernelRoomBadges::new(self.db.room_badges())));
            builder = builder.with_room_badges(room_badges);
            if manifest.has_capability(Capability::FleetDispatch)
                && let Some(fleet_batch) = self.fleet_batch_port.get()
            {
                builder = builder.with_fleet_batch_port(Arc::clone(fleet_batch));
            }
        }
        builder.build()
    }

    /// Mounted HTTP sub-routers for composition under `/api/plugins/<id>` or custom prefixes.
    #[must_use]
    pub fn mounted_routes(&self) -> Vec<MountedRoute> {
        self.mounted_routes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Returns `true` when at least one plugin mounted HTTP routes.
    #[must_use]
    pub fn has_routes(&self) -> bool {
        !self
            .mounted_routes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// Lifecycle hook bus shared with `TalkService` and signal producers.
    #[must_use]
    pub fn hooks(&self) -> &HookBus {
        &self.hooks
    }

    /// Dynamic MCP tool registry backing `/mcp/*`.
    #[must_use]
    pub fn tools(&self) -> &ToolRegistry {
        &self.tools
    }

    /// Typed kernel event bus bridged to `LiveHub`.
    #[must_use]
    pub fn events(&self) -> &KernelEventBus {
        &self.events
    }

    /// Direct reference to the kernel health tracker.
    #[must_use]
    pub fn health_tracker(&self) -> &PluginHealthTracker {
        &self.health
    }

    /// Out-of-process external plugin host manager.
    #[must_use]
    pub fn external(&self) -> &ExternalPluginManager {
        &self.external
    }

    /// Lists all registered plugins, their manifests, mounted route prefixes, UI slot
    /// descriptors, and live merged `PluginHealth` for `GET /api/plugins`.
    pub async fn list(&self) -> Vec<PluginDescriptor> {
        let entries: Vec<RegisteredPlugin> = {
            let guard = self
                .registered
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.is_empty() && !self.plugins.is_empty() {
                self.plugins
                    .iter()
                    .map(|plugin| RegisteredPlugin {
                        plugin: Arc::clone(plugin),
                        source: PluginSource::Builtin,
                        enabled: self.effective_default_enabled(plugin.manifest()),
                        initialized: false,
                        route_prefix: None,
                        mounted_route_prefix: None,
                    })
                    .collect()
            } else {
                guard.clone()
            }
        };

        let mut descriptors = Vec::with_capacity(entries.len());
        for entry in entries {
            let manifest = entry.plugin.manifest();
            let reported = if entry.enabled {
                probe_health(Arc::clone(&entry.plugin)).await
            } else {
                PluginHealth::disabled()
            };
            let merged = self.health.merge_health(&manifest.id, reported);
            let default_enabled = match entry.source {
                PluginSource::Builtin => self.effective_default_enabled(manifest),
                _ => manifest.default_enabled,
            };
            descriptors.push(PluginDescriptor {
                id: manifest.id.to_string(),
                name: manifest.name.to_string(),
                version: manifest.version.to_string(),
                description: manifest.description.to_string(),
                source: entry.source,
                enabled: entry.enabled,
                default_enabled,
                capabilities: manifest
                    .capabilities
                    .iter()
                    .map(|c| c.as_str().to_owned())
                    .collect(),
                hooks: manifest
                    .hooks
                    .iter()
                    .map(|h| h.as_str().to_owned())
                    .collect(),
                migrations: manifest
                    .migrations
                    .iter()
                    .map(|m| PluginMigrationInfo {
                        version: m.version,
                        name: m.name.to_string(),
                    })
                    .collect(),
                ui_slots: manifest
                    .ui_slots
                    .iter()
                    .map(|s| PluginUiSlot {
                        slot: map_slot_kind(s.slot),
                        slot_id: s.slot_id.to_string(),
                        title: s.title.to_string(),
                        description: s.description.as_deref().map(str::to_owned),
                        route: s.route.as_deref().map(str::to_owned),
                        priority: s.priority,
                    })
                    .collect(),
                route_prefix: entry.route_prefix,
                settings_schema: manifest.settings_schema.as_deref().map(str::to_owned),
                health: map_health(merged),
            });
        }
        descriptors
    }

    /// Drains async hook tasks and invokes `OpenSecondPlugin::shutdown` in reverse registration
    /// order during `SIGTERM` shutdown.
    pub async fn shutdown(&self, grace: Duration) {
        self.hooks.drain(grace).await;
        let entries: Vec<RegisteredPlugin> = self
            .registered
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for entry in entries.into_iter().rev() {
            if !entry.enabled {
                continue;
            }
            let id = entry.plugin.manifest().id.to_string();
            let plugin = Arc::clone(&entry.plugin);
            let task = tokio::spawn(async move { plugin.shutdown().await });
            match tokio::time::timeout(SHUTDOWN_TIMEOUT_PER_PLUGIN, task).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(err))) => {
                    tracing::warn!(plugin = %id, %err, "plugin shutdown returned error");
                }
                Ok(Err(join_err)) => {
                    tracing::error!(plugin = %id, error = %join_err, "plugin shutdown panicked");
                }
                Err(_) => {
                    tracing::warn!(plugin = %id, "plugin shutdown timed out");
                }
            }
        }
    }
}

async fn probe_health(plugin: Arc<dyn OpenSecondPlugin>) -> PluginHealth {
    let task = tokio::spawn(async move { plugin.health().await });
    match tokio::time::timeout(HEALTH_CHECK_TIMEOUT, task).await {
        Ok(Ok(health)) => health,
        Ok(Err(join_err)) => PluginHealth::degraded(format!("health probe panicked: {join_err}")),
        Err(_) => PluginHealth::degraded("health probe timed out"),
    }
}

fn map_slot_kind(slot: PluginSlotKind) -> ApiSlotKind {
    match slot {
        PluginSlotKind::ChatRightRail => ApiSlotKind::ChatRightRail,
        PluginSlotKind::SidebarSection => ApiSlotKind::SidebarSection,
        PluginSlotKind::TaskBadge => ApiSlotKind::TaskBadge,
        PluginSlotKind::CommandPalette => ApiSlotKind::CommandPalette,
        PluginSlotKind::SettingsPanel => ApiSlotKind::SettingsPanel,
    }
}

fn map_health(health: PluginHealth) -> PluginHealthInfo {
    PluginHealthInfo {
        status: match health.status {
            PluginHealthStatus::Healthy => ApiHealthStatus::Healthy,
            PluginHealthStatus::Degraded => ApiHealthStatus::Degraded,
            PluginHealthStatus::CircuitOpen => ApiHealthStatus::CircuitOpen,
            PluginHealthStatus::Disabled => ApiHealthStatus::Disabled,
            PluginHealthStatus::Failed => ApiHealthStatus::Failed,
        },
        message: health.message,
        consecutive_failures: health.consecutive_failures,
        total_failures: health.total_failures,
        last_error: health.last_error,
        checked_at: health.checked_at.map(ApiTimestamp::from),
    }
}

#[cfg(test)]
mod service_map_tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    struct Alpha(u32);

    #[derive(Debug, PartialEq, Eq)]
    struct Beta(&'static str);

    #[test]
    fn plugin_service_map_stores_and_retrieves_by_type() {
        let mut map = PluginServiceMap::default();
        assert_eq!(map.get::<Alpha>(), None);
        map.insert(Alpha(42));
        map.insert(Beta("ok"));
        assert_eq!(map.get::<Alpha>(), Some(&Alpha(42)));
        assert_eq!(map.get::<Beta>(), Some(&Beta("ok")));
        assert_eq!(map.get::<u64>(), None);
    }
}
