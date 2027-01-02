//! Capability-checked `PluginContext` injected into `OpenSecondPlugin::init`.

use std::sync::Arc;

use jiff::tz::TimeZone;
use opensecond_core::{Clock, SystemClock};

use crate::asks::AskResolver;
use crate::error::PluginError;
use crate::events::KernelEventPublisher;
use crate::fleet_batch::FleetBatchPort;
use crate::manifest::{Capability, PluginManifest};
use crate::ops::OpsReportHost;
use crate::readers::{
    CalendarReader, DarkStatusReader, HealthReader, MemoryReader, OnboardingHost, OutageReader,
    RoomReader, TaskReader, TurnReader, WorkspaceReadinessReader,
};
use crate::sockets::{CoreRunService, RoomBadgePort, RoomWriter, SearchIndexPort};
use crate::storage::PluginStoreHandle;
use crate::work_evidence::WorkEvidenceSink;

/// Kernel capabilities and handles injected during [`crate::plugin::OpenSecondPlugin::init`].
///
/// Every accessor checks [`PluginManifest::capabilities`] and returns
/// [`PluginError::CapabilityDenied`] when accessed without declaration.
#[derive(Clone, Debug)]
pub struct PluginContext {
    manifest: PluginManifest,
    clock: Arc<dyn Clock>,
    time_zone: TimeZone,
    task_reader: Option<Arc<dyn TaskReader>>,
    room_reader: Option<Arc<dyn RoomReader>>,
    turn_reader: Option<Arc<dyn TurnReader>>,
    calendar_reader: Option<Arc<dyn CalendarReader>>,
    memory_reader: Option<Arc<dyn MemoryReader>>,
    health_reader: Option<Arc<dyn HealthReader>>,
    dark_status_reader: Option<Arc<dyn DarkStatusReader>>,
    outage_reader: Option<Arc<dyn OutageReader>>,
    workspace_readiness_reader: Option<Arc<dyn WorkspaceReadinessReader>>,
    onboarding_host: Option<Arc<dyn OnboardingHost>>,
    ops_host: Option<Arc<dyn OpsReportHost>>,
    work_evidence_sink: Option<Arc<dyn WorkEvidenceSink>>,
    ask_resolver: Option<Arc<dyn AskResolver>>,
    core_runs: Option<Arc<dyn CoreRunService>>,
    room_writer: Option<Arc<dyn RoomWriter>>,
    search_index: Option<Arc<dyn SearchIndexPort>>,
    room_badges: Option<Arc<dyn RoomBadgePort>>,
    fleet_batch_port: Option<Arc<dyn FleetBatchPort>>,
    plugin_store: Option<PluginStoreHandle>,
    event_publisher: Option<KernelEventPublisher>,
}

impl PluginContext {
    /// Starts building a capability-filtered context for `manifest`.
    #[must_use]
    pub fn builder(manifest: PluginManifest) -> PluginContextBuilder {
        PluginContextBuilder::new(manifest)
    }

    /// Owning plugin identifier.
    #[must_use]
    pub fn plugin_id(&self) -> &str {
        self.manifest.id.as_ref()
    }

    /// Plugin manifest.
    #[must_use]
    pub const fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// Kernel clock (supports deterministic manual time in tests).
    #[must_use]
    pub fn clock(&self) -> &dyn Clock {
        self.clock.as_ref()
    }

    /// Shared kernel clock handle.
    #[must_use]
    pub fn clock_arc(&self) -> Arc<dyn Clock> {
        Arc::clone(&self.clock)
    }

    /// Server local time zone used for wall-clock schedules and formatting.
    #[must_use]
    pub const fn time_zone(&self) -> &TimeZone {
        &self.time_zone
    }

    /// Returns the read-only task reader when [`Capability::ReadTasks`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn task_reader(&self) -> Result<&dyn TaskReader, PluginError> {
        if !self.manifest.has_capability(Capability::ReadTasks) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReadTasks,
            });
        }
        self.task_reader
            .as_deref()
            .ok_or_else(|| PluginError::Internal("task reader not configured by kernel".to_owned()))
    }

    /// Returns the read-only room reader when [`Capability::ReadRooms`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn room_reader(&self) -> Result<&dyn RoomReader, PluginError> {
        if !self.manifest.has_capability(Capability::ReadRooms) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReadRooms,
            });
        }
        self.room_reader
            .as_deref()
            .ok_or_else(|| PluginError::Internal("room reader not configured by kernel".to_owned()))
    }

    /// Returns the read-only turn reader when [`Capability::ReadTurns`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn turn_reader(&self) -> Result<&dyn TurnReader, PluginError> {
        if !self.manifest.has_capability(Capability::ReadTurns) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReadTurns,
            });
        }
        self.turn_reader
            .as_deref()
            .ok_or_else(|| PluginError::Internal("turn reader not configured by kernel".to_owned()))
    }

    /// Returns the read-only calendar reader when [`Capability::ReadCalendar`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn calendar_reader(&self) -> Result<&dyn CalendarReader, PluginError> {
        if !self.manifest.has_capability(Capability::ReadCalendar) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReadCalendar,
            });
        }
        self.calendar_reader.as_deref().ok_or_else(|| {
            PluginError::Internal("calendar reader not configured by kernel".to_owned())
        })
    }

    /// Returns what the plugin's routines have to skip while a connection is out; it needs no
    /// capability of its own and only ever says what lies behind the ones declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::Internal`] when the kernel didn't supply one.
    pub fn outage_reader(&self) -> Result<&dyn OutageReader, PluginError> {
        self.outage_reader.as_deref().ok_or_else(|| {
            PluginError::Internal("outage reader not configured by kernel".to_owned())
        })
    }

    /// Returns the workspace readiness snapshot reader.
    ///
    /// # Errors
    ///
    /// [`PluginError::Internal`] when the kernel did not configure one.
    pub fn workspace_readiness_reader(&self) -> Result<&dyn WorkspaceReadinessReader, PluginError> {
        self.workspace_readiness_reader.as_deref().ok_or_else(|| {
            PluginError::Internal("workspace readiness reader not configured by kernel".to_owned())
        })
    }

    /// Shared handle to the workspace readiness reader.
    ///
    /// # Errors
    ///
    /// [`PluginError::Internal`] when the kernel did not configure one.
    pub fn workspace_readiness_reader_arc(
        &self,
    ) -> Result<Arc<dyn WorkspaceReadinessReader>, PluginError> {
        self.workspace_readiness_reader.clone().ok_or_else(|| {
            PluginError::Internal("workspace readiness reader not configured by kernel".to_owned())
        })
    }

    /// Returns the onboarding host bridge.
    ///
    /// # Errors
    ///
    /// [`PluginError::Internal`] when the kernel did not configure one.
    pub fn onboarding_host(&self) -> Result<&dyn OnboardingHost, PluginError> {
        self.onboarding_host.as_deref().ok_or_else(|| {
            PluginError::Internal("onboarding host not configured by kernel".to_owned())
        })
    }

    /// Shared handle to the onboarding host bridge.
    ///
    /// # Errors
    ///
    /// [`PluginError::Internal`] when the kernel did not configure one.
    pub fn onboarding_host_arc(&self) -> Result<Arc<dyn OnboardingHost>, PluginError> {
        self.onboarding_host.clone().ok_or_else(|| {
            PluginError::Internal("onboarding host not configured by kernel".to_owned())
        })
    }

    /// Returns the Ops incident reporting host bridge when [`Capability::ReportIncidents`] is
    /// declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn ops_host(&self) -> Result<&dyn OpsReportHost, PluginError> {
        if !self.manifest.has_capability(Capability::ReportIncidents) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReportIncidents,
            });
        }
        self.ops_host
            .as_deref()
            .ok_or_else(|| PluginError::Internal("ops host not configured by kernel".to_owned()))
    }

    /// Shared handle to the Ops incident reporting host bridge when
    /// [`Capability::ReportIncidents`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn ops_host_arc(&self) -> Result<Arc<dyn OpsReportHost>, PluginError> {
        if !self.manifest.has_capability(Capability::ReportIncidents) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReportIncidents,
            });
        }
        self.ops_host
            .clone()
            .ok_or_else(|| PluginError::Internal("ops host not configured by kernel".to_owned()))
    }

    /// Returns the verified work-item evidence sink when [`Capability::WriteWorkEvidence`] is
    /// declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn work_evidence_sink(&self) -> Result<&dyn WorkEvidenceSink, PluginError> {
        if !self.manifest.has_capability(Capability::WriteWorkEvidence) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::WriteWorkEvidence,
            });
        }
        self.work_evidence_sink.as_deref().ok_or_else(|| {
            PluginError::Internal("work evidence sink not configured by kernel".to_owned())
        })
    }

    /// Shared handle to the verified work-item evidence sink when
    /// [`Capability::WriteWorkEvidence`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn work_evidence_sink_arc(&self) -> Result<Arc<dyn WorkEvidenceSink>, PluginError> {
        if !self.manifest.has_capability(Capability::WriteWorkEvidence) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::WriteWorkEvidence,
            });
        }
        self.work_evidence_sink.clone().ok_or_else(|| {
            PluginError::Internal("work evidence sink not configured by kernel".to_owned())
        })
    }

    /// Returns the read-only memory reader when [`Capability::ReadMemory`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn memory_reader(&self) -> Result<&dyn MemoryReader, PluginError> {
        if !self.manifest.has_capability(Capability::ReadMemory) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReadMemory,
            });
        }
        self.memory_reader.as_deref().ok_or_else(|| {
            PluginError::Internal("memory reader not configured by kernel".to_owned())
        })
    }

    /// Returns the read-only health reader when [`Capability::ReadHealth`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn health_reader(&self) -> Result<&dyn HealthReader, PluginError> {
        if !self.manifest.has_capability(Capability::ReadHealth) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReadHealth,
            });
        }
        self.health_reader.as_deref().ok_or_else(|| {
            PluginError::Internal("health reader not configured by kernel".to_owned())
        })
    }

    /// Returns the non-sensitive Dark room status reader when [`Capability::ReadDarkStatus`] is
    /// declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn dark_status_reader(&self) -> Result<&dyn DarkStatusReader, PluginError> {
        if !self.manifest.has_capability(Capability::ReadDarkStatus) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ReadDarkStatus,
            });
        }
        self.dark_status_reader.as_deref().ok_or_else(|| {
            PluginError::Internal("dark status reader not configured by kernel".to_owned())
        })
    }

    /// Returns the ask resolver (read waiting asks, withdraw a settled one) when
    /// [`Capability::ResolveAsks`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn ask_resolver(&self) -> Result<&dyn AskResolver, PluginError> {
        if !self.manifest.has_capability(Capability::ResolveAsks) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::ResolveAsks,
            });
        }
        self.ask_resolver.as_deref().ok_or_else(|| {
            PluginError::Internal("ask resolver not configured by kernel".to_owned())
        })
    }

    /// Returns the namespaced plugin storage handle when [`Capability::PluginStorage`] is
    /// declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn plugin_store(&self) -> Result<&PluginStoreHandle, PluginError> {
        if !self.manifest.has_capability(Capability::PluginStorage) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::PluginStorage,
            });
        }
        self.plugin_store.as_ref().ok_or_else(|| {
            PluginError::Internal("plugin store not configured by kernel".to_owned())
        })
    }

    /// Returns the namespaced event publisher when [`Capability::EmitEvents`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn event_publisher(&self) -> Result<&KernelEventPublisher, PluginError> {
        if !self.manifest.has_capability(Capability::EmitEvents) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::EmitEvents,
            });
        }
        self.event_publisher.as_ref().ok_or_else(|| {
            PluginError::Internal("event publisher not configured by kernel".to_owned())
        })
    }

    /// Returns the optional core background run service socket, if provided by the host.
    #[must_use]
    pub fn core_runs(&self) -> Option<&dyn CoreRunService> {
        self.core_runs.as_deref()
    }

    /// Returns a shared handle to the core background run service socket, if provided.
    #[must_use]
    pub fn core_runs_arc(&self) -> Option<Arc<dyn CoreRunService>> {
        self.core_runs.clone()
    }

    /// Returns the optional narrow [`RoomWriter`] socket, if provided by the host.
    #[must_use]
    pub fn room_writer(&self) -> Option<&dyn RoomWriter> {
        self.room_writer.as_deref()
    }

    /// Returns a shared handle to the narrow [`RoomWriter`] socket, if provided.
    #[must_use]
    pub fn room_writer_arc(&self) -> Option<Arc<dyn RoomWriter>> {
        self.room_writer.clone()
    }

    /// Returns the optional shared FTS5 search index socket, if provided by the host.
    #[must_use]
    pub fn search_index(&self) -> Option<&dyn SearchIndexPort> {
        self.search_index.as_deref()
    }

    /// Returns a shared handle to the FTS5 search index socket, if provided.
    #[must_use]
    pub fn search_index_arc(&self) -> Option<Arc<dyn SearchIndexPort>> {
        self.search_index.clone()
    }

    /// Returns the optional room badge storage socket, if provided by the host.
    #[must_use]
    pub fn room_badges(&self) -> Option<&dyn RoomBadgePort> {
        self.room_badges.as_deref()
    }

    /// Returns a shared handle to the room badge storage socket, if provided.
    #[must_use]
    pub fn room_badges_arc(&self) -> Option<Arc<dyn RoomBadgePort>> {
        self.room_badges.clone()
    }

    /// Returns the fleet batch execution port when [`Capability::FleetDispatch`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn fleet_batch_port(&self) -> Result<&dyn FleetBatchPort, PluginError> {
        if !self.manifest.has_capability(Capability::FleetDispatch) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::FleetDispatch,
            });
        }
        self.fleet_batch_port.as_deref().ok_or_else(|| {
            PluginError::Internal("fleet batch port not configured by kernel".to_owned())
        })
    }

    /// Returns a shared handle to the fleet batch execution port when
    /// [`Capability::FleetDispatch`] is declared.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`] or [`PluginError::Internal`].
    pub fn fleet_batch_port_arc(&self) -> Result<Arc<dyn FleetBatchPort>, PluginError> {
        if !self.manifest.has_capability(Capability::FleetDispatch) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::FleetDispatch,
            });
        }
        self.fleet_batch_port.clone().ok_or_else(|| {
            PluginError::Internal("fleet batch port not configured by kernel".to_owned())
        })
    }
}

/// Kernel builder for [`PluginContext`] that automatically drops capabilities omitted from the
/// plugin's manifest.
#[derive(Debug)]
pub struct PluginContextBuilder {
    manifest: PluginManifest,
    clock: Arc<dyn Clock>,
    time_zone: TimeZone,
    task_reader: Option<Arc<dyn TaskReader>>,
    room_reader: Option<Arc<dyn RoomReader>>,
    turn_reader: Option<Arc<dyn TurnReader>>,
    calendar_reader: Option<Arc<dyn CalendarReader>>,
    memory_reader: Option<Arc<dyn MemoryReader>>,
    health_reader: Option<Arc<dyn HealthReader>>,
    dark_status_reader: Option<Arc<dyn DarkStatusReader>>,
    outage_reader: Option<Arc<dyn OutageReader>>,
    workspace_readiness_reader: Option<Arc<dyn WorkspaceReadinessReader>>,
    onboarding_host: Option<Arc<dyn OnboardingHost>>,
    ops_host: Option<Arc<dyn OpsReportHost>>,
    work_evidence_sink: Option<Arc<dyn WorkEvidenceSink>>,
    ask_resolver: Option<Arc<dyn AskResolver>>,
    core_runs: Option<Arc<dyn CoreRunService>>,
    room_writer: Option<Arc<dyn RoomWriter>>,
    search_index: Option<Arc<dyn SearchIndexPort>>,
    room_badges: Option<Arc<dyn RoomBadgePort>>,
    fleet_batch_port: Option<Arc<dyn FleetBatchPort>>,
    plugin_store: Option<PluginStoreHandle>,
    event_publisher: Option<KernelEventPublisher>,
}

impl PluginContextBuilder {
    /// Creates a new builder for `manifest`.
    #[must_use]
    pub fn new(manifest: PluginManifest) -> Self {
        Self {
            manifest,
            clock: Arc::new(SystemClock),
            time_zone: TimeZone::system(),
            task_reader: None,
            room_reader: None,
            turn_reader: None,
            calendar_reader: None,
            memory_reader: None,
            health_reader: None,
            dark_status_reader: None,
            outage_reader: None,
            workspace_readiness_reader: None,
            onboarding_host: None,
            ops_host: None,
            work_evidence_sink: None,
            ask_resolver: None,
            core_runs: None,
            room_writer: None,
            search_index: None,
            room_badges: None,
            fleet_batch_port: None,
            plugin_store: None,
            event_publisher: None,
        }
    }

    /// Supplies the kernel clock.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Supplies the server local time zone.
    #[must_use]
    pub fn with_time_zone(mut self, time_zone: TimeZone) -> Self {
        self.time_zone = time_zone;
        self
    }

    /// Supplies the task reader only if [`Capability::ReadTasks`] is declared.
    #[must_use]
    pub fn with_task_reader(mut self, reader: Arc<dyn TaskReader>) -> Self {
        if self.manifest.has_capability(Capability::ReadTasks) {
            self.task_reader = Some(reader);
        }
        self
    }

    /// Supplies the room reader only if [`Capability::ReadRooms`] is declared.
    #[must_use]
    pub fn with_room_reader(mut self, reader: Arc<dyn RoomReader>) -> Self {
        if self.manifest.has_capability(Capability::ReadRooms) {
            self.room_reader = Some(reader);
        }
        self
    }

    /// Supplies the turn reader only if [`Capability::ReadTurns`] is declared.
    #[must_use]
    pub fn with_turn_reader(mut self, reader: Arc<dyn TurnReader>) -> Self {
        if self.manifest.has_capability(Capability::ReadTurns) {
            self.turn_reader = Some(reader);
        }
        self
    }

    /// Supplies the calendar reader only if [`Capability::ReadCalendar`] is declared.
    #[must_use]
    pub fn with_calendar_reader(mut self, reader: Arc<dyn CalendarReader>) -> Self {
        if self.manifest.has_capability(Capability::ReadCalendar) {
            self.calendar_reader = Some(reader);
        }
        self
    }

    /// Supplies the outage reader (every plugin may hold one).
    #[must_use]
    pub fn with_outage_reader(mut self, reader: Arc<dyn OutageReader>) -> Self {
        self.outage_reader = Some(reader);
        self
    }

    /// Supplies the read-only workspace readiness snapshot reader.
    #[must_use]
    pub fn with_workspace_readiness_reader(
        mut self,
        reader: Arc<dyn WorkspaceReadinessReader>,
    ) -> Self {
        self.workspace_readiness_reader = Some(reader);
        self
    }

    /// Supplies the onboarding host helper for minting pairing links and guided turns.
    #[must_use]
    pub fn with_onboarding_host(mut self, host: Arc<dyn OnboardingHost>) -> Self {
        self.onboarding_host = Some(host);
        self
    }

    /// Supplies the Ops report host bridge only if [`Capability::ReportIncidents`] is declared.
    #[must_use]
    pub fn with_ops_host(mut self, host: Arc<dyn OpsReportHost>) -> Self {
        if self.manifest.has_capability(Capability::ReportIncidents) {
            self.ops_host = Some(host);
        }
        self
    }

    /// Supplies the work-item evidence sink only if [`Capability::WriteWorkEvidence`] is declared.
    #[must_use]
    pub fn with_work_evidence_sink(mut self, sink: Arc<dyn WorkEvidenceSink>) -> Self {
        if self.manifest.has_capability(Capability::WriteWorkEvidence) {
            self.work_evidence_sink = Some(sink);
        }
        self
    }

    /// Supplies the memory reader only if [`Capability::ReadMemory`] is declared.
    #[must_use]
    pub fn with_memory_reader(mut self, reader: Arc<dyn MemoryReader>) -> Self {
        if self.manifest.has_capability(Capability::ReadMemory) {
            self.memory_reader = Some(reader);
        }
        self
    }

    /// Supplies the health reader only if [`Capability::ReadHealth`] is declared.
    #[must_use]
    pub fn with_health_reader(mut self, reader: Arc<dyn HealthReader>) -> Self {
        if self.manifest.has_capability(Capability::ReadHealth) {
            self.health_reader = Some(reader);
        }
        self
    }

    /// Supplies the Dark room status reader only if [`Capability::ReadDarkStatus`] is declared.
    #[must_use]
    pub fn with_dark_status_reader(mut self, reader: Arc<dyn DarkStatusReader>) -> Self {
        if self.manifest.has_capability(Capability::ReadDarkStatus) {
            self.dark_status_reader = Some(reader);
        }
        self
    }

    /// Supplies the ask resolver only if [`Capability::ResolveAsks`] is declared.
    #[must_use]
    pub fn with_ask_resolver(mut self, resolver: Arc<dyn AskResolver>) -> Self {
        if self.manifest.has_capability(Capability::ResolveAsks) {
            self.ask_resolver = Some(resolver);
        }
        self
    }

    /// Supplies the plugin store handle only if [`Capability::PluginStorage`] is declared.
    #[must_use]
    pub fn with_plugin_store(mut self, store: PluginStoreHandle) -> Self {
        if self.manifest.has_capability(Capability::PluginStorage) {
            self.plugin_store = Some(store);
        }
        self
    }

    /// Supplies the event publisher only if [`Capability::EmitEvents`] is declared.
    #[must_use]
    pub fn with_event_publisher(mut self, publisher: KernelEventPublisher) -> Self {
        if self.manifest.has_capability(Capability::EmitEvents) {
            self.event_publisher = Some(publisher);
        }
        self
    }

    /// Supplies the optional core background run service socket.
    #[must_use]
    pub fn with_core_runs(mut self, service: Arc<dyn CoreRunService>) -> Self {
        self.core_runs = Some(service);
        self
    }

    /// Supplies the optional narrow [`RoomWriter`] socket.
    #[must_use]
    pub fn with_room_writer(mut self, writer: Arc<dyn RoomWriter>) -> Self {
        self.room_writer = Some(writer);
        self
    }

    /// Supplies the optional shared FTS5 search index socket.
    #[must_use]
    pub fn with_search_index(mut self, index: Arc<dyn SearchIndexPort>) -> Self {
        self.search_index = Some(index);
        self
    }

    /// Supplies the optional room badge storage socket.
    #[must_use]
    pub fn with_room_badges(mut self, badges: Arc<dyn RoomBadgePort>) -> Self {
        self.room_badges = Some(badges);
        self
    }

    /// Supplies the fleet batch execution port only if [`Capability::FleetDispatch`] is declared.
    #[must_use]
    pub fn with_fleet_batch_port(mut self, port: Arc<dyn FleetBatchPort>) -> Self {
        if self.manifest.has_capability(Capability::FleetDispatch) {
            self.fleet_batch_port = Some(port);
        }
        self
    }

    /// Builds the capability-filtered [`PluginContext`].
    #[must_use]
    pub fn build(self) -> PluginContext {
        PluginContext {
            manifest: self.manifest,
            clock: self.clock,
            time_zone: self.time_zone,
            task_reader: self.task_reader,
            room_reader: self.room_reader,
            turn_reader: self.turn_reader,
            calendar_reader: self.calendar_reader,
            memory_reader: self.memory_reader,
            health_reader: self.health_reader,
            dark_status_reader: self.dark_status_reader,
            outage_reader: self.outage_reader,
            workspace_readiness_reader: self.workspace_readiness_reader,
            onboarding_host: self.onboarding_host,
            ops_host: self.ops_host,
            work_evidence_sink: self.work_evidence_sink,
            ask_resolver: self.ask_resolver,
            core_runs: self.core_runs,
            room_writer: self.room_writer,
            search_index: self.search_index,
            room_badges: self.room_badges,
            fleet_batch_port: self.fleet_batch_port,
            plugin_store: self.plugin_store,
            event_publisher: self.event_publisher,
        }
    }
}
