//! Static plugin manifest, capabilities, hook kinds, UI slot declarations, and health types.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// Maximum length in bytes of a valid plugin identifier.
pub const MAX_PLUGIN_ID_LEN: usize = 64;

/// Returns `true` when `id` is non-empty, at most [`MAX_PLUGIN_ID_LEN`] bytes, starts with
/// ASCII `[a-z0-9]`, and contains only ASCII `[a-z0-9_-]`.
#[must_use]
pub fn is_valid_plugin_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_PLUGIN_ID_LEN {
        return false;
    }
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    rest.iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

/// Returns the normalized SQLite table prefix `plugin_<id>_` for a plugin identifier
/// (`-` replaced by `_`).
#[must_use]
pub fn table_prefix(plugin_id: &str) -> String {
    format!("plugin_{}_", plugin_id.replace('-', "_"))
}

/// Static declaration read by the kernel at startup and exposed via `GET /api/plugins`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginManifest {
    /// Unique lowercase identifier (`[a-z0-9_-]+`, e.g., `"focus"`).
    pub id: Cow<'static, str>,
    /// Human-readable plugin title.
    pub name: Cow<'static, str>,
    /// Semantic version string.
    pub version: Cow<'static, str>,
    /// Concise description shown in discovery and Connections UI.
    pub description: Cow<'static, str>,
    /// Kernel capabilities granted to this plugin.
    pub capabilities: Cow<'static, [Capability]>,
    /// Lifecycle hooks this plugin subscribes to.
    pub hooks: Cow<'static, [HookKind]>,
    /// Ordered storage migrations declared by this plugin.
    pub migrations: Cow<'static, [MigrationMeta]>,
    /// Declarative UI slot contributions hosted by client shells.
    pub ui_slots: Cow<'static, [UiSlotDecl]>,
    /// Optional JSON Schema string describing plugin settings.
    pub settings_schema: Option<Cow<'static, str>>,
    /// Whether this plugin is enabled when no explicit setting overrides it.
    pub default_enabled: bool,
}

impl PluginManifest {
    /// Returns `true` when `capability` is declared in [`Self::capabilities`].
    #[must_use]
    pub fn has_capability(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    /// Returns `true` when `hook` is declared in [`Self::hooks`].
    #[must_use]
    pub fn has_hook(&self, hook: HookKind) -> bool {
        self.hooks.contains(&hook)
    }
}

/// Kernel capabilities a plugin must declare before using the corresponding API.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Read tasks and plans via [`crate::readers::TaskReader`] and observe `on_task_event`.
    ReadTasks,
    /// Read room metadata via [`crate::readers::RoomReader`].
    ReadRooms,
    /// Read room message history via [`crate::readers::TurnReader`].
    ReadTurns,
    /// Read upcoming calendar events via [`crate::readers::CalendarReader`].
    ReadCalendar,
    /// Read memory trials, corrections, and pending facts via [`crate::readers::MemoryReader`].
    ReadMemory,
    /// Read personal health and screen-time summaries via [`crate::readers::HealthReader`].
    ReadHealth,
    /// Read non-sensitive off-the-record room operational status via
    /// [`crate::readers::DarkStatusReader`] (never chat content).
    ReadDarkStatus,
    /// Subscribe to inbound signals via `on_signal_event`.
    ReadSignals,
    /// Inject prompt context frames via `before_turn_context`.
    InjectTurnContext,
    /// Observe completed turns via `after_turn`.
    ObserveTurns,
    /// Contribute MCP tools into `ToolRegistry`.
    RegisterTools,
    /// Mount HTTP endpoints under `/api/plugins/<id>/*`.
    RegisterRoutes,
    /// Publish namespaced events onto `KernelEventBus`.
    EmitEvents,
    /// Use isolated `plugin_<id>_*` SQLite tables and scoped settings.
    PluginStorage,
    /// Read the asks waiting on the person and withdraw one something else settled, via
    /// [`crate::asks::AskResolver`].
    ResolveAsks,
    /// Judge each room's batch of events before it wakes the assistant, via `wake_gate`.
    GateWakes,
    /// Score context bloat before a turn and request a fresh session from a compiled checkpoint.
    CompactSessions,
    /// Collect privacy-checked message forensics and post structured incidents into `#ops`.
    ReportIncidents,
    /// Record verified external work-item evidence via [`crate::work_evidence::WorkEvidenceSink`]
    /// (built-in inbound connectors only; never exposed as an MCP tool or to external plugins).
    WriteWorkEvidence,
    /// Inspect paired fleet machines and dispatch detached batch commands via
    /// [`crate::fleet_batch::FleetBatchPort`].
    FleetDispatch,
}

impl Capability {
    /// Canonical `snake_case` wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadTasks => "read_tasks",
            Self::ReadRooms => "read_rooms",
            Self::ReadTurns => "read_turns",
            Self::ReadCalendar => "read_calendar",
            Self::ReadMemory => "read_memory",
            Self::ReadHealth => "read_health",
            Self::ReadDarkStatus => "read_dark_status",
            Self::ReadSignals => "read_signals",
            Self::InjectTurnContext => "inject_turn_context",
            Self::ObserveTurns => "observe_turns",
            Self::RegisterTools => "register_tools",
            Self::RegisterRoutes => "register_routes",
            Self::EmitEvents => "emit_events",
            Self::PluginStorage => "plugin_storage",
            Self::ResolveAsks => "resolve_asks",
            Self::GateWakes => "gate_wakes",
            Self::CompactSessions => "compact_sessions",
            Self::ReportIncidents => "report_incidents",
            Self::WriteWorkEvidence => "write_work_evidence",
            Self::FleetDispatch => "fleet_dispatch",
        }
    }

    /// Parses a canonical `snake_case` capability wire name.
    #[must_use]
    pub fn from_str_name(value: &str) -> Option<Self> {
        match value {
            "read_tasks" => Some(Self::ReadTasks),
            "read_rooms" => Some(Self::ReadRooms),
            "read_turns" => Some(Self::ReadTurns),
            "read_calendar" => Some(Self::ReadCalendar),
            "read_memory" => Some(Self::ReadMemory),
            "read_health" => Some(Self::ReadHealth),
            "read_dark_status" => Some(Self::ReadDarkStatus),
            "read_signals" => Some(Self::ReadSignals),
            "inject_turn_context" => Some(Self::InjectTurnContext),
            "observe_turns" => Some(Self::ObserveTurns),
            "register_tools" => Some(Self::RegisterTools),
            "register_routes" => Some(Self::RegisterRoutes),
            "emit_events" => Some(Self::EmitEvents),
            "plugin_storage" => Some(Self::PluginStorage),
            "resolve_asks" => Some(Self::ResolveAsks),
            "gate_wakes" => Some(Self::GateWakes),
            "compact_sessions" => Some(Self::CompactSessions),
            "report_incidents" => Some(Self::ReportIncidents),
            "write_work_evidence" => Some(Self::WriteWorkEvidence),
            "fleet_dispatch" => Some(Self::FleetDispatch),
            _ => None,
        }
    }
}

/// Typed kernel lifecycle hooks a plugin can declare.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookKind {
    /// Concurrent pre-turn context contribution hook (`150 ms` per plugin, `250 ms` total).
    BeforeTurnContext,
    /// Asynchronous non-blocking post-turn observation hook.
    AfterTurn,
    /// Post-commit task lifecycle hook.
    OnTaskEvent,
    /// Post-ingest inbound signal hook.
    OnSignalEvent,
    /// Pre-wake gate on a room's batch of events, fail-open (`100 ms` per plugin).
    WakeGate,
    /// Pre-turn compaction gate deciding whether to resume or start a fresh checkpointed session
    /// (`150 ms` per plugin, fail-open, built-in plugins only).
    BeforeTurnCompact,
    /// Post-commit core run lifecycle event hook.
    OnRunEvent,
    /// Post-commit room deletion lifecycle hook.
    OnRoomDeleted,
    /// Post-commit Space deletion lifecycle hook.
    OnSpaceDeleted,
}

impl HookKind {
    /// Canonical `snake_case` wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BeforeTurnContext => "before_turn_context",
            Self::AfterTurn => "after_turn",
            Self::OnTaskEvent => "on_task_event",
            Self::OnSignalEvent => "on_signal_event",
            Self::WakeGate => "wake_gate",
            Self::BeforeTurnCompact => "before_turn_compact",
            Self::OnRunEvent => "on_run_event",
            Self::OnRoomDeleted => "on_room_deleted",
            Self::OnSpaceDeleted => "on_space_deleted",
        }
    }

    /// Parses a canonical `snake_case` hook wire name.
    #[must_use]
    pub fn from_str_name(value: &str) -> Option<Self> {
        match value {
            "before_turn_context" => Some(Self::BeforeTurnContext),
            "after_turn" => Some(Self::AfterTurn),
            "on_task_event" => Some(Self::OnTaskEvent),
            "on_signal_event" => Some(Self::OnSignalEvent),
            "wake_gate" => Some(Self::WakeGate),
            "before_turn_compact" => Some(Self::BeforeTurnCompact),
            "on_run_event" => Some(Self::OnRunEvent),
            "on_room_deleted" => Some(Self::OnRoomDeleted),
            "on_space_deleted" => Some(Self::OnSpaceDeleted),
            _ => None,
        }
    }

    /// Kernel capability required to register this hook.
    #[must_use]
    pub const fn required_capability(self) -> Capability {
        match self {
            Self::BeforeTurnContext => Capability::InjectTurnContext,
            Self::AfterTurn => Capability::ObserveTurns,
            Self::OnTaskEvent => Capability::ReadTasks,
            Self::OnSignalEvent => Capability::ReadSignals,
            Self::WakeGate => Capability::GateWakes,
            Self::BeforeTurnCompact => Capability::CompactSessions,
            Self::OnRunEvent | Self::OnRoomDeleted | Self::OnSpaceDeleted => Capability::ReadRooms,
        }
    }
}

/// Static metadata for one declared plugin storage migration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationMeta {
    /// Strictly positive monotonically increasing version number.
    pub version: u32,
    /// Short migration name.
    pub name: Cow<'static, str>,
}

/// Versioned SQL migration supplied by a plugin before `init`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginMigration {
    /// Strictly positive version number.
    pub version: u32,
    /// Human-readable migration name.
    pub name: String,
    /// SQLite DDL/DML statements touching only `plugin_<id>_*` tables.
    pub sql: String,
}

impl PluginMigration {
    /// Creates a migration with an auto-derived name (`v<version>`).
    #[must_use]
    pub fn new(version: u32, sql: impl Into<String>) -> Self {
        Self {
            version,
            name: format!("v{version}"),
            sql: sql.into(),
        }
    }

    /// Creates a migration with an explicit name.
    #[must_use]
    pub fn named(version: u32, name: impl Into<String>, sql: impl Into<String>) -> Self {
        Self {
            version,
            name: name.into(),
            sql: sql.into(),
        }
    }
}

/// Client UI anchor slots supported by Desktop and Mobile hosts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginSlotKind {
    /// Collapsible right rail inside the chat view.
    #[serde(rename = "chat.rightRail")]
    ChatRightRail,
    /// Collapsible navigation section in the workspace sidebar.
    #[serde(rename = "sidebar.section")]
    SidebarSection,
    /// Compact badge rendered inline on task rows and task headers.
    #[serde(rename = "task.badge")]
    TaskBadge,
    /// Entries injected into the command palette (`SpotlightDialog`).
    #[serde(rename = "command.palette")]
    CommandPalette,
    /// Card or configuration pane inside Settings -> Connections.
    #[serde(rename = "settings.panel")]
    SettingsPanel,
}

impl PluginSlotKind {
    /// Canonical dot-separated slot anchor identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChatRightRail => "chat.rightRail",
            Self::SidebarSection => "sidebar.section",
            Self::TaskBadge => "task.badge",
            Self::CommandPalette => "command.palette",
            Self::SettingsPanel => "settings.panel",
        }
    }

    /// Parses a canonical dot-separated UI slot anchor identifier.
    #[must_use]
    pub fn from_str_name(value: &str) -> Option<Self> {
        match value {
            "chat.rightRail" => Some(Self::ChatRightRail),
            "sidebar.section" => Some(Self::SidebarSection),
            "task.badge" => Some(Self::TaskBadge),
            "command.palette" => Some(Self::CommandPalette),
            "settings.panel" => Some(Self::SettingsPanel),
            _ => None,
        }
    }
}

/// Static declaration of one UI slot contributed by a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiSlotDecl {
    /// Host anchor where this UI slot mounts.
    pub slot: PluginSlotKind,
    /// Plugin-unique slot identifier mapped by frontend slot registries.
    pub slot_id: Cow<'static, str>,
    /// Display title for headers, navigation items, or cards.
    pub title: Cow<'static, str>,
    /// Optional concise subtitle or help text.
    pub description: Option<Cow<'static, str>>,
    /// Optional deep-link or plugin-relative route path.
    pub route: Option<Cow<'static, str>>,
    /// Ordering hint (higher sorts earlier within the same anchor).
    pub priority: i16,
}

/// Operational state reported for a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginHealthStatus {
    /// Operating normally.
    Healthy,
    /// Recoverable errors or timeouts occurred recently.
    Degraded,
    /// Repeated failures tripped the hook circuit breaker.
    CircuitOpen,
    /// Plugin is disabled by default or configuration.
    Disabled,
    /// Boot or fatal runtime failure prevented normal operation.
    Failed,
}

/// Structured plugin health snapshot merged from plugin self-checks and kernel counters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginHealth {
    /// Coarse operational status.
    pub status: PluginHealthStatus,
    /// Optional human-readable diagnostic summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Consecutive hook or runtime failures since last success.
    #[serde(default)]
    pub consecutive_failures: u32,
    /// Cumulative failures recorded by the kernel.
    #[serde(default)]
    pub total_failures: u64,
    /// Most recent error or panic summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// RFC 3339 timestamp of the last status update, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
}

impl PluginHealth {
    /// Healthy baseline status.
    #[must_use]
    pub fn healthy() -> Self {
        Self {
            status: PluginHealthStatus::Healthy,
            message: None,
            consecutive_failures: 0,
            total_failures: 0,
            last_error: None,
            checked_at: None,
        }
    }

    /// Degraded status carrying an explanatory message.
    #[must_use]
    pub fn degraded(message: impl Into<String>) -> Self {
        Self {
            status: PluginHealthStatus::Degraded,
            message: Some(message.into()),
            consecutive_failures: 0,
            total_failures: 0,
            last_error: None,
            checked_at: None,
        }
    }

    /// Failed status carrying an error reason.
    #[must_use]
    pub fn failed(message: impl Into<String>) -> Self {
        let msg = message.into();
        Self {
            status: PluginHealthStatus::Failed,
            message: Some(msg.clone()),
            consecutive_failures: 1,
            total_failures: 1,
            last_error: Some(msg),
            checked_at: None,
        }
    }

    /// Disabled status when plugin is turned off.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            status: PluginHealthStatus::Disabled,
            message: Some("Disabled".to_owned()),
            consecutive_failures: 0,
            total_failures: 0,
            last_error: None,
            checked_at: None,
        }
    }
}
