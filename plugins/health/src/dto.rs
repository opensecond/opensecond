//! Typed DTOs for `/api/plugins/health/*` `OpenAPI` routes and MCP tools (`ADR 0042` Phase 2c).

use garde::Validate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

/// Persisted configuration switches and thresholds for `HealthPlugin`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthConfigView {
    /// Whether `before_turn_context` injects today's health numbers on health-related prompts.
    pub turn_context_enabled: bool,
    /// Whether uploaded walks automatically close or log tasks in the `"Health"` project.
    pub auto_close_walk_tasks: bool,
    /// Daily step target (`500..=100_000`, defaults to `8000`).
    pub steps_target: f64,
    /// Minimum walk/exercise duration in minutes (`5..=240`, defaults to `20`).
    pub min_walk_minutes: f64,
}

/// Partial update request for `POST /api/plugins/health/config`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct HealthConfigUpdateRequest {
    /// Enable or disable health context injection on health-related turns.
    #[garde(skip)]
    pub turn_context_enabled: Option<bool>,
    /// Enable or disable automatic walk task closure/logging on upload.
    #[garde(skip)]
    pub auto_close_walk_tasks: Option<bool>,
    /// Daily steps target (`500..=100_000`).
    #[garde(range(min = 500.0, max = 100_000.0))]
    pub steps_target: Option<f64>,
    /// Minimum walk/exercise duration in minutes (`5..=240`).
    #[garde(range(min = 5.0, max = 240.0))]
    pub min_walk_minutes: Option<f64>,
}

/// Snapshot of today's personal health metrics on the phone's calendar day.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthTodaySnapshotView {
    /// Phone calendar day (`YYYY-MM-DD`).
    pub date: String,
    /// Steps recorded today, if uploaded.
    pub steps: Option<f64>,
    /// Exercise minutes recorded today, if uploaded.
    pub exercise_min: Option<f64>,
    /// Rounded walk duration in minutes, if recorded.
    pub move_min: Option<f64>,
    /// Configured daily steps target.
    pub steps_target: f64,
    /// Number of open walk tasks linked under the `"Health"` project.
    pub open_walk_tasks: usize,
}

/// Sync timestamp and phone diagnostic status.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthSyncStatusView {
    /// RFC 3339 timestamp when the phone last sent health summaries.
    pub health_at: Option<String>,
    /// RFC 3339 timestamp when the Mac helper last sent screen time.
    pub screentime_at: Option<String>,
    /// Phone IANA time zone if known.
    pub time_zone: Option<String>,
    /// Last reported reason why the phone sent zero days.
    pub not_sent_why: Option<String>,
    /// RFC 3339 timestamp when `not_sent_why` was recorded.
    pub not_sent_at: Option<String>,
    /// Count of days whose walk closed or logged a task.
    pub logged_walk_days: usize,
}

/// Aggregate plugin counters.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthCountsView {
    /// Recorded ingestion sync events in `plugin_health_sync_events`.
    pub sync_events_count: usize,
    /// Recorded walk task closures/logs in `plugin_health_walk_closures`.
    pub walk_closures_count: usize,
    /// Total `ContextFrame` items served via `before_turn_context` in this process.
    pub context_frames_served: u64,
    /// Total task lifecycle events observed via `on_task_event` in this process.
    pub task_events_observed: u64,
}

/// Persisted ingestion sync event stored in `plugin_health_sync_events`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthSyncEventView {
    /// Unique event identifier.
    pub event_id: String,
    /// Upload source (`apple_health` or `screentime`).
    pub source: String,
    /// Number of valid day/device rows stored.
    pub days_saved: u32,
    /// Optional status note (e.g., phone `why` or error summary).
    pub note: Option<String>,
    /// Timestamp in Unix seconds.
    pub created_at: i64,
}

/// Persisted walk closure/log event stored in `plugin_health_walk_closures`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthWalkClosureView {
    /// Unique closure identifier.
    pub closure_id: String,
    /// Phone calendar day (`YYYY-MM-DD`).
    pub day: String,
    /// Closed or logged task identifier.
    pub task_id: i64,
    /// Action taken (`closed` or `logged`).
    pub action: String,
    /// Evidence string attached to the task note.
    pub evidence: String,
    /// Timestamp in Unix seconds.
    pub created_at: i64,
}

/// Query parameters for `GET /api/plugins/health/days` and `/screentime`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct HealthDaysQuery {
    /// Number of days to return (`1..=90`, defaults to `7`).
    #[garde(range(min = 1, max = 90))]
    pub days: Option<u32>,
}

/// Response returned by `GET /api/plugins/health/days`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthDaysResponse {
    /// Last Apple Health upload timestamp, if any.
    pub last_sync: Option<String>,
    /// Daily Health summary JSON objects, newest first.
    pub days: Vec<Value>,
}

/// Response returned by `GET /api/plugins/health/screentime`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScreenTimeDaysResponse {
    /// Last Screen Time upload timestamp, if any.
    pub last_sync: Option<String>,
    /// Screen-time summary JSON objects per day and device, newest first.
    pub days: Vec<Value>,
}

/// Query parameters for `GET /api/plugins/health/sync-log`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct HealthSyncLogQuery {
    /// Maximum sync/closure rows per list (`1..=100`, defaults to `20`).
    #[garde(range(min = 1, max = 100))]
    pub limit: Option<usize>,
}

/// Response returned by `GET /api/plugins/health/sync-log`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthSyncLogResponse {
    /// Recent ingestion sync events, newest first.
    pub sync_events: Vec<HealthSyncEventView>,
    /// Recent walk task closures/logs, newest first.
    pub walk_closures: Vec<HealthWalkClosureView>,
}

/// Workspace-wide response returned by `GET /api/plugins/health/summary`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthPluginSummaryResponse {
    /// Canonical plugin identifier (`"health"`).
    pub plugin_id: String,
    /// Current Health plugin configuration.
    pub config: HealthConfigView,
    /// Today's health snapshot on the phone's day.
    pub today: HealthTodaySnapshotView,
    /// Sync timestamps and phone status.
    pub sync: HealthSyncStatusView,
    /// Telemetry counters.
    pub counts: HealthCountsView,
    /// Recent upload sync events, newest first.
    pub recent_sync_events: Vec<HealthSyncEventView>,
    /// Recent walk task closures, newest first.
    pub recent_walk_closures: Vec<HealthWalkClosureView>,
}
