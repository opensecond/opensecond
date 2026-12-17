//! `/api/pools`: unified failover pools across any driver sharing a `continuation_family`, plus
//! structured failover history (`/api/pools/failover-history`).

use serde::{Deserialize, Serialize};

use crate::ids::RoomId;
use crate::open_enum::open_enum;
use crate::providers::ProviderDriver;
use crate::serde_util::is_false;
use crate::time::Timestamp;

open_enum! {
    /// How conversation continuation was handled during a pool failover or manual reset.
    pub enum ContinuationOutcome {
        /// A Claude transcript was linked into the target config folder and resumed.
        Relinked = "relinked",
        /// A shared-store driver (`codex`, `opencode`) resumed directly from shared state.
        ResumedShared = "resumed_shared",
        /// Continuation failed or was disabled; a fresh session started with recent-context handover.
        StartedAfresh = "started_afresh",
        /// Every eligible pool member was limited; the session waits for a reset timestamp.
        Exhausted = "exhausted",
        /// The owner explicitly clicked "Start afresh".
        ManualReset = "manual_reset",
        /// A task worker crossed an incompatible engine family boundary with a lossless handoff.
        CrossEngineHandoff = "cross_engine_handoff",
    }
}

const fn yes() -> bool {
    true
}

/// One member in a `POST /api/pools` or `PUT /api/pools/{id}` write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct PoolMemberWrite {
    /// Provider instance id.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 64)))]
    pub instance_id: String,
    /// Hosting device (`"server"` or runner name).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 128)))]
    pub device: String,
    /// Failover priority order (lower tried first).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub order: i64,
    /// Work groups served by this member.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "validate", garde(length(max = 32)))]
    pub groups: Vec<String>,
    /// Whether this member exclusively serves its listed groups.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub groups_only: bool,
    /// Whether this member is opt-in only.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub opt_in: bool,
    /// Whether this member is enabled inside the pool.
    #[serde(default = "yes")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enabled: bool,
}

/// `POST /api/pools` or `PUT /api/pools/{id}` request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct PoolWrite {
    /// Pool id (`POST /api/pools` derives one from `label` when left out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub id: Option<String>,
    /// Human-readable pool label (1 to 60 characters).
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 60)))]
    pub label: String,
    /// Required continuation family key shared by all pool members.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 256)))]
    pub continuation_family: String,
    /// Primary driver for this pool (`claude`, `codex`, `opencode`, ...).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub driver: ProviderDriver,
    /// Optional device pin (`"server"` or runner name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 128))))]
    pub device: Option<String>,
    /// Pool-level work groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "validate", garde(length(max = 32)))]
    pub groups: Vec<String>,
    /// Whether this pool only takes its listed groups' work.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub groups_only: bool,
    /// Whether automatic failover is enabled for this pool.
    #[serde(default = "yes")]
    #[cfg_attr(feature = "validate", garde(skip))]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub enabled: bool,
    /// Fallback cooldown in seconds (`60..=86400`, default `3600`) when a limit omits a reset time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 60, max = 86_400)))]
    pub default_cooldown_secs: Option<u64>,
    /// Whether failover relinks transcripts or resumes shared state before starting afresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub relink_on_failover: Option<bool>,
    /// Ordered pool members.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(length(max = 64), dive))]
    pub members: Vec<PoolMemberWrite>,
}

/// Live view of one pool member with current availability and quota meters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "wire shape carries independent member policy and live availability flags"
)]
pub struct PoolMemberView {
    /// Instance id.
    pub instance_id: String,
    /// Hosting device (`"server"` or runner name).
    pub device: String,
    /// Display label.
    pub label: String,
    /// Badge letters.
    pub initials: String,
    /// Optional `#rrggbb` badge accent colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Driver kind.
    pub driver: ProviderDriver,
    /// Failover priority order (lower tried first).
    pub order: i64,
    /// Work groups served by this member.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// Whether this member exclusively serves its listed groups.
    #[serde(default, skip_serializing_if = "is_false")]
    pub groups_only: bool,
    /// Whether this member is opt-in only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub opt_in: bool,
    /// Whether enabled inside the pool.
    pub enabled: bool,
    /// Whether it is currently eligible to take work (enabled, healthy/logged in, not limited).
    pub can_work: bool,
    /// Active cooldown expiry timestamp, if currently limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limited_until: Option<Timestamp>,
    /// Reason for active cooldown, if limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limited_why: Option<String>,
    /// 5-hour usage percentage (`0..100`), when known.
    #[serde(default, rename = "used5h", skip_serializing_if = "Option::is_none")]
    pub used_5h: Option<f64>,
    /// 7-day usage percentage (`0..100`), when known.
    #[serde(default, rename = "used7d", skip_serializing_if = "Option::is_none")]
    pub used_7d: Option<f64>,
}

/// One configured failover pool returned by `GET/POST/PUT /api/pools`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PoolView {
    /// Stable pool identifier.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Continuation family shared by all members.
    pub continuation_family: String,
    /// Primary driver kind.
    pub driver: ProviderDriver,
    /// Optional device pin (`"server"` or runner name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Pool-level work groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// Whether this pool only takes its listed groups' work.
    #[serde(default, skip_serializing_if = "is_false")]
    pub groups_only: bool,
    /// Whether automatic failover is active.
    pub enabled: bool,
    /// Fallback cooldown in seconds when no reset time is provided.
    pub default_cooldown_secs: u64,
    /// Whether failover relinks transcripts or resumes shared state before starting afresh.
    pub relink_on_failover: bool,
    /// Ordered members with live availability/quota state.
    pub members: Vec<PoolMemberView>,
    /// Last policy update timestamp.
    pub updated_at: Timestamp,
}

/// `GET /api/pools`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PoolsPage {
    /// Configured failover pools.
    pub pools: Vec<PoolView>,
    /// Runners that did not respond while gathering live member states.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreachable: Vec<String>,
}

/// Query parameters for `GET /api/pools/failover-history`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct FailoverHistoryQuery {
    /// Filter by pool id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub pool: Option<String>,
    /// Filter where either `fromInstance` or `toInstance` matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub instance: Option<String>,
    /// Filter by device name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 128))))]
    pub device: Option<String>,
    /// Filter by room id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub room: Option<RoomId>,
    /// Maximum events to return (`1..=200`, default `50`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1, max = 200)))]
    pub limit: Option<u32>,
    /// Cursor pagination: return events with `id < before`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub before: Option<i64>,
}

/// One event in the failover history timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FailoverEventView {
    /// Event id.
    pub id: i64,
    /// When the failover or reset occurred.
    pub at: Timestamp,
    /// Pool identifier.
    pub pool_id: String,
    /// Continuation family shared by the pool.
    pub continuation_family: String,
    /// Driver kind.
    pub driver: ProviderDriver,
    /// Device hosting the session (`"server"` or runner name).
    pub device: String,
    /// Room id, when associated with a room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<RoomId>,
    /// Runner session id, when associated with a runner session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Instance that hit a limit or was replaced.
    pub from_instance: String,
    /// Resolved display label for `fromInstance`, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_label: Option<String>,
    /// Target instance selected (`None` when all eligible members were exhausted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_instance: Option<String>,
    /// Resolved display label for `toInstance`, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_label: Option<String>,
    /// Short reason (`"hit its five-hour limit"`, `"manual start afresh"`, ...).
    pub reason: String,
    /// How conversation continuation was handled.
    pub outcome: ContinuationOutcome,
    /// Optional detail string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Next reset time when the pool was exhausted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_at: Option<Timestamp>,
}

/// `GET /api/pools/failover-history`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FailoverHistoryPage {
    /// Failover events, newest first.
    pub events: Vec<FailoverEventView>,
    /// Whether older events exist before the last returned id.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub has_more: bool,
}
