//! Domain-neutral storage and cross-service host ports for `opensecond-plugin-connections`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::providers::ProviderAuth;
use opensecond_connector_core::{ConnectionHealth, ConnectionMeta};
use opensecond_core::memory::external::ExternalMemorySettings;
use opensecond_core::scope::ScopeMeta;
use opensecond_core::space::Space;
use opensecond_core::task::Status;
use opensecond_core::task::TaskId;
use opensecond_core::task::plan::{StepId, StepState};
use opensecond_core::{RoomId, SpaceId};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

/// Error returned by [`ConnectionStorage`] operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ConnectionStorageError(pub String);

// ── Storage DTOs ─────────────────────────────────────────────────────────────

/// Stored policy row for one connection action group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPolicy {
    /// Connection identifier.
    pub connection_id: String,
    /// Action group identifier.
    pub action_group: String,
    /// Policy name (`allow`, `ask`, or `never`).
    pub policy: String,
    /// Serialized scoped rule JSON.
    pub rule: String,
    /// Last update timestamp.
    pub updated_at: Timestamp,
}

/// Stored lifecycle state for connections without subsystem-owned lifecycle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredConnectionState {
    /// Connection identifier.
    pub connection_id: String,
    /// Optional custom label.
    pub label: Option<String>,
    /// Pause timestamp.
    pub paused_at: Option<Timestamp>,
    /// Actor who paused the connection.
    pub paused_by: Option<String>,
    /// Needs-you alert snooze deadline.
    pub snoozed_until: Option<Timestamp>,
    /// Optional JSON scope definition.
    pub scope: Option<String>,
}

/// Stored multi-account routing rule for one connector slug.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredConnectorRouting {
    /// Connector slug (`gmail`, `outlook`, `slack`, ...).
    pub connector: String,
    /// Ordered connection ids (index 0 is default).
    pub priority_order: Vec<String>,
    /// Whether replies reuse the originating account.
    pub reply_uses_original: bool,
    /// Mapping of project/channel/space key to connection id.
    pub project_defaults: BTreeMap<String, String>,
    /// Fallback policy (`ask` or `default`).
    pub when_unsure: String,
    /// Last update timestamp.
    pub updated_at: Option<Timestamp>,
}

impl Default for StoredConnectorRouting {
    fn default() -> Self {
        Self {
            connector: String::new(),
            priority_order: Vec::new(),
            reply_uses_original: true,
            project_defaults: BTreeMap::new(),
            when_unsure: "ask".to_owned(),
            updated_at: None,
        }
    }
}

/// Append-only action ledger row payload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LedgerEntry {
    /// Event timestamp.
    pub at: Timestamp,
    /// Connection identifier.
    pub connection_id: String,
    /// Kind (`app`, `mcp`, `ai`, or `device`).
    pub kind: String,
    /// Action group identifier.
    pub action_group: String,
    /// Tool name.
    pub tool: String,
    /// Calling Space identifier.
    pub space_id: String,
    /// Calling Scope identifier.
    pub scope_id: Option<String>,
    /// Task key, when present.
    pub task_id: Option<String>,
    /// Calling Agent identifier.
    pub agent_id: String,
    /// External inbound client identifier, when called via `/mcp/external`.
    pub inbound_client: Option<String>,
    /// Gate decision wire name.
    pub decision: String,
    /// Approval identifier used, if any.
    pub approval_id: Option<String>,
    /// Whether approved via standing OK.
    pub standing_ok: bool,
    /// Whether acting as owner.
    pub as_owner: bool,
    /// Call outcome (`ok` or `error`).
    pub outcome: Option<String>,
    /// Error summary when failed.
    pub error: Option<String>,
    /// SHA-256 digest of the canonical payload.
    pub payload_digest: Option<Vec<u8>>,
}

/// Persisted ledger row with database id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerRow {
    /// Row identifier.
    pub id: i64,
    /// Recorded entry.
    pub entry: LedgerEntry,
}

/// Aggregate ledger counts since a timestamp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LedgerCounts {
    /// Total allowed or approved actions.
    pub actions: u64,
    /// Owner-sent actions without asking and without standing OK.
    pub sent_without_ok: u64,
    /// Owner-sent actions under standing OK.
    pub sent_under_standing_ok: u64,
}

/// Stored connector instance row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredConnector {
    /// Connection identifier (`gmail:work`, `mcp:linear`).
    pub id: String,
    /// Connector slug.
    pub connector: String,
    /// Account label once known.
    pub account: Option<String>,
    /// Owner label.
    pub label: Option<String>,
    /// Non-secret JSON configuration.
    pub config: String,
    /// Auth state (`connected`, `expired`, or `needs_setup`).
    pub auth: String,
    /// Classified MCP tool list hash.
    pub tools_hash: Option<String>,
    /// Classified MCP tool groups JSON.
    pub tool_groups: Option<String>,
    /// Last successful call timestamp.
    pub last_ok_at: Option<Timestamp>,
    /// Consecutive failures since last success.
    pub failures: u32,
    /// Last failure text.
    pub last_error: Option<String>,
    /// Creation timestamp.
    pub created_at: Option<Timestamp>,
}

/// Subject kind for connection dependency links.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubjectKind {
    /// Task identifier (`42`).
    Task,
    /// Plan step identifier (`42:3`).
    PlanStep,
    /// Routine identifier (`morning_brief`).
    Routine,
}

impl SubjectKind {
    /// Stored wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::PlanStep => "plan_step",
            Self::Routine => "routine",
        }
    }
}

/// Origin of a dependency link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LinkOrigin {
    /// Declared by a routine.
    Declared,
    /// Observed by the connection gate.
    Observed,
}

impl LinkOrigin {
    /// Stored wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Declared => "declared",
            Self::Observed => "observed",
        }
    }
}

/// Stored dependency link row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyLink {
    /// Kind of dependent subject.
    pub subject_kind: SubjectKind,
    /// Dependent subject id.
    pub subject_id: String,
    /// Required connection id.
    pub connection_id: String,
    /// Required capability or action group.
    pub capability: String,
    /// Link origin.
    pub origin: LinkOrigin,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last observed usage timestamp.
    pub last_used_at: Option<Timestamp>,
}

/// Stored outage row for one connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionOutage {
    /// Connection identifier.
    pub connection_id: String,
    /// Outage reason (`auth_expired`, `paused`, or `down`).
    pub reason: String,
    /// Connection label when outage started.
    pub label: String,
    /// Outage start timestamp.
    pub since: Timestamp,
    /// Linked Needs-you alert task id.
    pub alert_task: Option<i64>,
    /// Whether the alert task is snoozed.
    pub alert_snoozed: bool,
}

/// New Space parameters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewSpace {
    /// Display name.
    pub name: String,
    /// Short slug.
    pub slug: Option<String>,
    /// Description.
    pub description: Option<String>,
    /// Accent color (`#rrggbb`).
    pub accent: Option<String>,
    /// Default model.
    pub default_model: Option<String>,
}

/// Partial update to a Space.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceChange {
    /// Updated display name.
    pub name: Option<String>,
    /// Updated slug (`Some(None)` clears).
    pub slug: Option<Option<String>>,
    /// Updated description (`Some(None)` clears).
    pub description: Option<Option<String>>,
    /// Updated accent color (`Some(None)` clears).
    pub accent: Option<Option<String>>,
    /// Updated default model (`Some(None)` clears).
    pub default_model: Option<Option<String>>,
}

/// Failure removing a Space.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SpaceRemoval {
    /// The Personal Space cannot be deleted.
    #[error("the Personal Space cannot be deleted")]
    Personal,
    /// Rooms still belong to the Space.
    #[error("{0} room(s) still belong to this Space")]
    HasRooms(u64),
    /// Configured agents still belong to the Space.
    #[error("{0} agent(s) still belong to this Space")]
    HasAgents(u64),
    /// Backing storage error.
    #[error(transparent)]
    Storage(#[from] ConnectionStorageError),
}

/// New inbound MCP client grant payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewInboundClient {
    /// Owner label for the client.
    pub name: String,
    /// Public client id (`ic_...`).
    pub client_id: String,
    /// Granted Space ids.
    pub spaces: Vec<i64>,
    /// Granted scopes.
    pub scopes: Vec<String>,
    /// SHA-256 hex digest of the bearer token.
    pub token_hash: String,
}

/// Stored inbound MCP client grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundClient {
    /// Row id.
    pub id: i64,
    /// Owner label.
    pub name: String,
    /// Public client id.
    pub client_id: String,
    /// Granted Space ids.
    pub spaces: Vec<i64>,
    /// Granted scopes.
    pub scopes: Vec<String>,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last call timestamp.
    pub last_used_at: Option<Timestamp>,
    /// Revocation timestamp.
    pub revoked_at: Option<Timestamp>,
}

impl InboundClient {
    /// Whether the grant is still active.
    #[must_use]
    pub const fn active(&self) -> bool {
        self.revoked_at.is_none()
    }
}

/// New connector catalog request payload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewConnectorRequest {
    /// Requested app/MCP name.
    pub name: String,
    /// Optional URL.
    pub url: Option<String>,
    /// Optional notes.
    pub notes: Option<String>,
    /// Optional category id.
    pub category: Option<String>,
}

/// Stored connector request row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorRequest {
    /// Row id.
    pub id: i64,
    /// Requested name.
    pub name: String,
    /// Optional URL.
    pub url: Option<String>,
    /// Optional notes.
    pub notes: Option<String>,
    /// Optional category id.
    pub category: Option<String>,
    /// Current status string.
    pub status: String,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Update timestamp.
    pub updated_at: Timestamp,
}

/// Minimal task summary read by dependency impact views.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSummaryRecord {
    /// Display key (`T-42`).
    pub key: String,
    /// Title.
    pub title: String,
    /// Current task status.
    pub status: Status,
}

/// Minimal plan step record read by dependency tracking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanStepRecord {
    /// Step identifier.
    pub id: StepId,
    /// Optional parent step identifier.
    pub parent: Option<StepId>,
    /// Title.
    pub title: String,
    /// Current state.
    pub state: StepState,
    /// Reason if blocked.
    pub blocked_reason: Option<String>,
}

/// Minimal stored task plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskPlanRecord {
    /// Plan steps in order.
    pub steps: Vec<PlanStepRecord>,
}

/// Legacy Gmail account metadata read during one-time vault migration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct LegacyMailAccount {
    /// Email address if known.
    #[serde(default)]
    pub email: Option<String>,
    /// Last Gmail history cursor.
    #[serde(default)]
    pub history: Option<String>,
    /// Last poll timestamp text.
    #[serde(default)]
    pub at: Option<String>,
    /// Last error text.
    #[serde(default)]
    pub error: Option<String>,
}

/// New Needs-you alert task specification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlertTaskSpec {
    /// Task title.
    pub title: String,
    /// Task body markdown.
    pub body: String,
    /// Task priority.
    pub priority: i32,
}

/// Update applied to a Needs-you alert task.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AlertTaskUpdate {
    /// Next owner action line (`Some(None)` clears).
    pub action: Option<Option<String>>,
    /// Snooze timestamp (`Some(None)` clears).
    pub parked_until: Option<Option<String>>,
    /// Mark task done when true.
    pub done: bool,
}

// ── Cross-service host DTOs ──────────────────────────────────────────────────

/// Bridge connection snapshot returned by [`ConnectionHost::jisr_connections`].
#[derive(Clone, Debug)]
pub struct HostJisrConnection {
    /// Connector metadata.
    pub meta: ConnectionMeta,
    /// Reported health.
    pub health: Option<ConnectionHealth>,
    /// Whether an authentication token is configured.
    pub token_configured: bool,
}

/// Provider instance summary returned by [`ConnectionHost::provider_instances`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostProviderInstance {
    /// Device name.
    pub device: String,
    /// Instance identifier.
    pub id: String,
    /// Driver slug.
    pub driver: String,
    /// Display label.
    pub label: String,
    /// Whether enabled.
    pub enabled: bool,
    /// Rate-limit expiration timestamp string, if limited.
    pub limited_until: Option<String>,
    /// Auth state.
    pub auth: ProviderAuth,
    /// Account/auth detail text.
    pub auth_detail: Option<String>,
    /// Error text if unhealthy.
    pub error: Option<String>,
    /// Timestamp of last health check.
    pub checked_at: Option<String>,
}

/// Failover pool summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPool {
    /// Pool id.
    pub id: String,
    /// Pool label.
    pub label: String,
}

/// Connected Chrome profile summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostChromeProfile {
    /// Profile id.
    pub id: i64,
    /// Display label.
    pub label: String,
    /// Signed-in email if known.
    pub email: Option<String>,
    /// Whether currently connected.
    pub connected: bool,
    /// Last-seen timestamp string.
    pub seen: Option<String>,
}

/// Mac helper availability state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostMacHealth {
    /// Helper not configured.
    NotSetUp,
    /// Helper reachable and healthy.
    Online,
    /// Helper configured but offline/unhealthy.
    Offline,
}

/// Assistant WhatsApp connection status snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostWhatsAppConnection {
    /// Whether set up.
    pub set_up: bool,
    /// Phone number if known.
    pub number: Option<String>,
    /// State string (`open`, etc.).
    pub state: String,
    /// Last error if any.
    pub error: Option<String>,
}

/// Legacy switch-reported MCP server summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostSwitchMcpServer {
    /// Server name.
    pub name: String,
    /// Reported state (`connected`, `needs-auth`, `failed`, etc.).
    pub state: String,
    /// Error string if failed.
    pub error: Option<String>,
    /// Whether enabled.
    pub on: bool,
}

// ── Storage Trait ────────────────────────────────────────────────────────────

/// Persistence port backing [`super::ConnectionService`], [`super::vault::ConnectionVault`], and
/// inbound/catalog/dependency stores.
pub trait ConnectionStorage: fmt::Debug + Send + Sync {
    // Space bindings & policies & states & routing & ledger
    /// All `(object, SpaceId)` bindings ordered by object and space.
    fn bindings(&self) -> BoxFuture<'_, Result<Vec<(String, SpaceId)>, ConnectionStorageError>>;
    /// Replaces bindings for `object` with `spaces`.
    fn set_bindings<'a>(
        &'a self,
        object: &'a str,
        spaces: &'a [SpaceId],
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// All stored action-group policies.
    fn policies(&self) -> BoxFuture<'_, Result<Vec<StoredPolicy>, ConnectionStorageError>>;
    /// Upserts a single action-group policy.
    fn set_policy<'a>(
        &'a self,
        policy: &'a StoredPolicy,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// All stored connection lifecycle states.
    fn states(&self) -> BoxFuture<'_, Result<Vec<StoredConnectionState>, ConnectionStorageError>>;
    /// Stored lifecycle state for `connection_id`.
    fn state<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredConnectionState>, ConnectionStorageError>>;
    /// Upserts lifecycle state for a connection.
    fn put_state<'a>(
        &'a self,
        state: &'a StoredConnectionState,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Deletes bindings, policies, and lifecycle state for a disconnected connection.
    fn forget<'a>(
        &'a self,
        connection_id: &'a str,
        object: &'a str,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Reads connector routing rules for `connector`.
    fn connector_routing<'a>(
        &'a self,
        connector: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredConnectorRouting>, ConnectionStorageError>>;
    /// Upserts connector routing rules.
    fn put_connector_routing<'a>(
        &'a self,
        routing: &'a StoredConnectorRouting,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Appends one row to the action ledger.
    fn append_ledger<'a>(
        &'a self,
        entry: &'a LedgerEntry,
    ) -> BoxFuture<'a, Result<i64, ConnectionStorageError>>;
    /// Reads ledger rows for `connection_id` before row `before`, newest first.
    fn ledger<'a>(
        &'a self,
        connection_id: &'a str,
        before: Option<i64>,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<LedgerRow>, ConnectionStorageError>>;
    /// Counts ledger decisions since `since`.
    fn counts_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<LedgerCounts, ConnectionStorageError>>;
    /// Lists `(connection_id, decision)` rows in `space_id` since `since`.
    fn decisions_in_space<'a>(
        &'a self,
        space_id: &'a str,
        since: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<(String, String)>, ConnectionStorageError>>;
    /// Counts taken actions per connection since `since`.
    fn actions_by_connection(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<BTreeMap<String, u64>, ConnectionStorageError>>;

    // Connector store + sealed secrets + cursors
    /// Lists all stored library connectors.
    fn connector_list(&self)
    -> BoxFuture<'_, Result<Vec<StoredConnector>, ConnectionStorageError>>;
    /// Fetches a single library connector by id.
    fn connector_get<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredConnector>, ConnectionStorageError>>;
    /// Upserts a library connector.
    fn connector_put<'a>(
        &'a self,
        connector: &'a StoredConnector,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Deletes a library connector, its secrets, and its cursor.
    fn connector_delete<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<bool, ConnectionStorageError>>;
    /// Reads a sealed secret blob.
    fn connector_secret<'a>(
        &'a self,
        connection: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, ConnectionStorageError>>;
    /// Stores a sealed secret blob.
    fn connector_put_secret<'a>(
        &'a self,
        connection: &'a str,
        name: &'a str,
        value: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Deletes a sealed secret blob.
    fn connector_delete_secret<'a>(
        &'a self,
        connection: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<bool, ConnectionStorageError>>;
    /// Lists all secret names for `connection`.
    fn connector_secret_names<'a>(
        &'a self,
        connection: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, ConnectionStorageError>>;
    /// Reads a connector cursor.
    fn connector_cursor<'a>(
        &'a self,
        connection: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, ConnectionStorageError>>;
    /// Stores a connector cursor.
    fn connector_put_cursor<'a>(
        &'a self,
        connection: &'a str,
        cursor: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Deletes a connector cursor.
    fn connector_delete_cursor<'a>(
        &'a self,
        connection: &'a str,
    ) -> BoxFuture<'a, Result<bool, ConnectionStorageError>>;

    // Spaces & Scopes
    /// Lists all Spaces.
    fn spaces_list(&self) -> BoxFuture<'_, Result<Vec<Space>, ConnectionStorageError>>;
    /// Gets a single Space by id.
    fn space_get(
        &self,
        id: SpaceId,
    ) -> BoxFuture<'_, Result<Option<Space>, ConnectionStorageError>>;
    /// Creates a shared Space.
    fn space_create<'a>(
        &'a self,
        new: &'a NewSpace,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<Space, ConnectionStorageError>>;
    /// Updates a Space.
    fn space_update<'a>(
        &'a self,
        id: SpaceId,
        change: &'a SpaceChange,
    ) -> BoxFuture<'a, Result<Option<Space>, ConnectionStorageError>>;
    /// Deletes a Space.
    fn space_delete(&self, id: SpaceId) -> BoxFuture<'_, Result<bool, SpaceRemoval>>;
    /// Lists room names belonging to `space`.
    fn room_names_in(
        &self,
        space: SpaceId,
    ) -> BoxFuture<'_, Result<Vec<String>, ConnectionStorageError>>;
    /// Lists all Scope metadata entries.
    fn scopes_all_meta(&self) -> BoxFuture<'_, Result<Vec<ScopeMeta>, ConnectionStorageError>>;
    /// Gets Scope metadata for `room`.
    fn scope_meta(
        &self,
        room: RoomId,
    ) -> BoxFuture<'_, Result<Option<ScopeMeta>, ConnectionStorageError>>;

    // Dependency links & outages
    /// Records an observed dependency link.
    fn dep_observe<'a>(
        &'a self,
        subject_kind: SubjectKind,
        subject_id: &'a str,
        connection_id: &'a str,
        capability: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Replaces declared dependency links for a subject.
    fn dep_declare<'a>(
        &'a self,
        subject_kind: SubjectKind,
        subject_id: &'a str,
        wanted: &'a BTreeSet<(String, String)>,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Lists all dependency links.
    fn dep_links(&self) -> BoxFuture<'_, Result<Vec<DependencyLink>, ConnectionStorageError>>;
    /// Lists dependency links pointing to `connection_id`.
    fn dep_links_to<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<DependencyLink>, ConnectionStorageError>>;
    /// Deletes all dependency links referencing `connection_id`.
    fn dep_forget_connection<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Lists active connection outages.
    fn dep_outages(&self) -> BoxFuture<'_, Result<Vec<ConnectionOutage>, ConnectionStorageError>>;
    /// Fetches active outage for `connection_id`.
    fn dep_outage<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<ConnectionOutage>, ConnectionStorageError>>;
    /// Upserts an outage row.
    fn dep_put_outage<'a>(
        &'a self,
        outage: &'a ConnectionOutage,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
    /// Ends an outage row.
    fn dep_end_outage<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<bool, ConnectionStorageError>>;

    // Task plan/status reads & step blocking/resuming
    /// Reads minimal task info.
    fn task_get(
        &self,
        id: TaskId,
    ) -> BoxFuture<'_, Result<Option<TaskSummaryRecord>, ConnectionStorageError>>;
    /// Reads stored plan for one task.
    fn task_plan(
        &self,
        id: TaskId,
    ) -> BoxFuture<'_, Result<Option<TaskPlanRecord>, ConnectionStorageError>>;
    /// Reads stored plans for multiple tasks.
    fn task_plans<'a>(
        &'a self,
        ids: &'a [TaskId],
    ) -> BoxFuture<'a, Result<BTreeMap<TaskId, TaskPlanRecord>, ConnectionStorageError>>;
    /// Filters `ids` to open tasks.
    fn tasks_open_among<'a>(
        &'a self,
        ids: &'a [TaskId],
    ) -> BoxFuture<'a, Result<Vec<TaskId>, ConnectionStorageError>>;
    /// Lists `(task_id, step_ids)` blocked for `reason`.
    #[expect(
        clippy::type_complexity,
        reason = "mirrors DependencyStore::blocked_for return shape"
    )]
    fn tasks_blocked_for<'a>(
        &'a self,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<Vec<(TaskId, Vec<StepId>)>, ConnectionStorageError>>;
    /// Marks `steps` blocked for `reason` with `note`.
    fn task_block_steps<'a>(
        &'a self,
        task: TaskId,
        steps: &'a BTreeSet<StepId>,
        reason: &'a str,
        note: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<StepId>, ConnectionStorageError>>;
    /// Resumes steps blocked for `reason`.
    fn task_resume_steps<'a>(
        &'a self,
        task: TaskId,
        reason: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<StepId>, ConnectionStorageError>>;

    // Inbound MCP clients
    /// Creates an inbound MCP client grant.
    fn inbound_create<'a>(
        &'a self,
        new: &'a NewInboundClient,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<InboundClient, ConnectionStorageError>>;
    /// Lists all inbound client grants.
    fn inbound_list(&self) -> BoxFuture<'_, Result<Vec<InboundClient>, ConnectionStorageError>>;
    /// Looks up an inbound grant by token hash.
    fn inbound_by_token_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<InboundClient>, ConnectionStorageError>>;
    /// Updates `last_used_at` for an inbound grant.
    fn inbound_touch(
        &self,
        id: i64,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), ConnectionStorageError>>;
    /// Revokes an inbound grant.
    fn inbound_revoke(
        &self,
        id: i64,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, ConnectionStorageError>>;

    // Connector catalog requests
    /// Creates a connector catalog request.
    fn request_create<'a>(
        &'a self,
        new: &'a NewConnectorRequest,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<ConnectorRequest, ConnectionStorageError>>;
    /// Lists all connector catalog requests.
    fn request_list(&self) -> BoxFuture<'_, Result<Vec<ConnectorRequest>, ConnectionStorageError>>;
    /// Deletes a connector catalog request.
    fn request_delete(&self, id: i64) -> BoxFuture<'_, Result<bool, ConnectionStorageError>>;

    // Settings
    /// Reads legacy Gmail accounts map used during one-time migration.
    fn legacy_gmail_accounts(
        &self,
    ) -> BoxFuture<'_, Result<BTreeMap<String, LegacyMailAccount>, ConnectionStorageError>>;
    /// Reads external memory sharing settings.
    fn external_memory_settings(
        &self,
    ) -> BoxFuture<'_, Result<ExternalMemorySettings, ConnectionStorageError>>;
    /// Persists external memory sharing settings.
    fn set_external_memory_settings<'a>(
        &'a self,
        settings: &'a ExternalMemorySettings,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>>;
}

// ── Cross-service Host Trait ─────────────────────────────────────────────────

/// Cross-service and sibling-plugin callbacks provided by the kernel (`AppState`).
pub trait ConnectionHost: fmt::Debug + Send + Sync {
    /// Lists Jisr bridge connections.
    fn jisr_connections(&self) -> BoxFuture<'_, Vec<HostJisrConnection>>;
    /// Mutates metadata of a Jisr bridge connection; returns whether it existed.
    fn jisr_update_connection<'a>(
        &'a self,
        connection: &'a str,
        update: &'a (dyn Fn(&mut ConnectionMeta) + Send + Sync),
    ) -> BoxFuture<'a, Result<bool, String>>;
    /// Removes a Jisr bridge connection; returns whether it existed.
    fn jisr_remove_connection<'a>(
        &'a self,
        connection: &'a str,
    ) -> BoxFuture<'a, Result<bool, String>>;

    /// Lists provider instances across devices.
    fn provider_instances(&self) -> BoxFuture<'_, Vec<HostProviderInstance>>;
    /// Patches a provider instance's enabled flag and/or label.
    fn provider_patch<'a>(
        &'a self,
        device: &'a str,
        instance: &'a str,
        enabled: Option<bool>,
        label: Option<String>,
    ) -> BoxFuture<'a, Result<(), String>>;
    /// Lists configured failover pools.
    fn pools_list(&self) -> BoxFuture<'_, Vec<HostPool>>;

    /// Lists connected Chrome profiles.
    fn chrome_summary(&self) -> BoxFuture<'_, Result<Vec<HostChromeProfile>, String>>;
    /// Disconnects a Chrome profile by id.
    fn chrome_disconnect(&self, profile: i64) -> BoxFuture<'_, Result<bool, String>>;
    /// Resolves a Chrome profile id for a browser tool call.
    fn chrome_connection_profile<'a>(
        &'a self,
        said: &'a str,
        task: Option<i64>,
    ) -> BoxFuture<'a, Option<i64>>;
    /// Probes Mac helper availability.
    fn mac_health(&self) -> BoxFuture<'_, HostMacHealth>;

    /// Reads the synced mailbox identity and error for this Gmail connection.
    fn gmail_status<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Option<LegacyMailAccount>>;
    /// Lists saved Slack workspaces read by the Mac.
    fn slack_saved_workspaces(&self) -> BoxFuture<'_, Vec<String>>;
    /// Reads assistant WhatsApp connection status.
    fn whatsapp_connection(&self) -> BoxFuture<'_, HostWhatsAppConnection>;

    /// Lists legacy switch-reported MCP servers.
    fn switch_mcp_servers(&self) -> BoxFuture<'_, Vec<HostSwitchMcpServer>>;

    /// Whether the owner has a morning brief routine configured.
    fn has_morning_brief_routine(&self) -> BoxFuture<'_, Result<bool, String>>;
    /// Whether the Briefings plugin is active with calendar read capability.
    fn briefings_reads_calendar(&self) -> bool;

    /// Returns status of a task if present.
    fn task_status(&self, id: TaskId) -> BoxFuture<'_, Option<Status>>;
    /// Creates a Needs-you alert task for an expired connection.
    fn create_alert_task(&self, spec: AlertTaskSpec) -> BoxFuture<'_, Result<TaskId, String>>;
    /// Updates a Needs-you alert task.
    fn update_alert_task(
        &self,
        id: TaskId,
        update: AlertTaskUpdate,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Adds a receipt note to a Needs-you alert task.
    fn note_alert_task<'a>(
        &'a self,
        id: TaskId,
        receipt: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;
    /// Emits a live snapshot update for `task`.
    fn emit_task_live_snapshot(&self, task: TaskId) -> BoxFuture<'_, ()>;

    /// Notifies the onboarding plugin that workspace readiness may have changed.
    fn notify_onboarding_changed(&self) -> BoxFuture<'_, ()>;
    /// Server shutdown cancellation token (used to close `/api/connections/events` SSE).
    fn stopping(&self) -> CancellationToken;
}

/// No-op [`ConnectionHost`] used in standalone unit tests and before binding.
#[derive(Clone, Debug, Default)]
pub struct NoConnectionHost {
    stopping: CancellationToken,
}

impl ConnectionHost for NoConnectionHost {
    fn jisr_connections(&self) -> BoxFuture<'_, Vec<HostJisrConnection>> {
        Box::pin(async { Vec::new() })
    }

    fn jisr_update_connection<'a>(
        &'a self,
        _connection: &'a str,
        _update: &'a (dyn Fn(&mut ConnectionMeta) + Send + Sync),
    ) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async { Ok(false) })
    }

    fn jisr_remove_connection<'a>(
        &'a self,
        _connection: &'a str,
    ) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async { Ok(false) })
    }

    fn provider_instances(&self) -> BoxFuture<'_, Vec<HostProviderInstance>> {
        Box::pin(async { Vec::new() })
    }

    fn provider_patch<'a>(
        &'a self,
        _device: &'a str,
        _instance: &'a str,
        _enabled: Option<bool>,
        _label: Option<String>,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn pools_list(&self) -> BoxFuture<'_, Vec<HostPool>> {
        Box::pin(async { Vec::new() })
    }

    fn chrome_summary(&self) -> BoxFuture<'_, Result<Vec<HostChromeProfile>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn chrome_disconnect(&self, _profile: i64) -> BoxFuture<'_, Result<bool, String>> {
        Box::pin(async { Ok(false) })
    }

    fn chrome_connection_profile<'a>(
        &'a self,
        _said: &'a str,
        _task: Option<i64>,
    ) -> BoxFuture<'a, Option<i64>> {
        Box::pin(async { None })
    }

    fn mac_health(&self) -> BoxFuture<'_, HostMacHealth> {
        Box::pin(async { HostMacHealth::NotSetUp })
    }

    fn gmail_status<'a>(&'a self, _account: &'a str) -> BoxFuture<'a, Option<LegacyMailAccount>> {
        Box::pin(async { None })
    }

    fn slack_saved_workspaces(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn whatsapp_connection(&self) -> BoxFuture<'_, HostWhatsAppConnection> {
        Box::pin(async { HostWhatsAppConnection::default() })
    }

    fn switch_mcp_servers(&self) -> BoxFuture<'_, Vec<HostSwitchMcpServer>> {
        Box::pin(async { Vec::new() })
    }

    fn has_morning_brief_routine(&self) -> BoxFuture<'_, Result<bool, String>> {
        Box::pin(async { Ok(false) })
    }

    fn briefings_reads_calendar(&self) -> bool {
        false
    }

    fn task_status(&self, _id: TaskId) -> BoxFuture<'_, Option<Status>> {
        Box::pin(async { None })
    }

    fn create_alert_task(&self, _spec: AlertTaskSpec) -> BoxFuture<'_, Result<TaskId, String>> {
        Box::pin(async { Err("alert tasks unavailable".to_owned()) })
    }

    fn update_alert_task(
        &self,
        _id: TaskId,
        _update: AlertTaskUpdate,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn note_alert_task<'a>(
        &'a self,
        _id: TaskId,
        _receipt: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn emit_task_live_snapshot(&self, _task: TaskId) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn notify_onboarding_changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn stopping(&self) -> CancellationToken {
        self.stopping.clone()
    }
}
