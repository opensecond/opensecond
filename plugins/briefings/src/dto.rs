//! Typed HTTP API and shared view DTOs for the Briefings plugin (`/api/plugins/briefings/*`).

use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// Effective configuration and feature switches for `BriefingsPlugin`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsConfigView {
    /// Whether automatic pre-meeting preparation tasks are enabled.
    pub meeting_prep_enabled: bool,
    /// Whether the nightly memory review orchestration is enabled.
    pub nightly_review_enabled: bool,
    /// Whether unauthenticated report-mode request summaries are exposed in digests.
    pub report_digest_enabled: bool,
    /// Maximum prompt token budget used when injecting briefing context on `before_turn_context`.
    pub context_token_budget: u32,
    /// Local calendar day (`YYYY-MM-DD`) of the most recent scheduled nightly review, if recorded.
    pub last_nightly_run_day: Option<String>,
}

/// Request body for `POST /api/plugins/briefings/config`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsConfigUpdateRequest {
    /// Toggle automatic meeting prep tasks.
    #[garde(skip)]
    pub meeting_prep_enabled: Option<bool>,
    /// Toggle nightly memory review orchestration.
    #[garde(skip)]
    pub nightly_review_enabled: Option<bool>,
    /// Toggle auth report-mode digest aggregation.
    #[garde(skip)]
    pub report_digest_enabled: Option<bool>,
    /// Context token ceiling (`64..=1200`) for `before_turn_context`.
    #[garde(range(min = 64, max = 1200))]
    pub context_token_budget: Option<u32>,
}

/// Persisted meeting prep record tracked in `plugin_briefings_preps`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsPrepView {
    /// Deduplication key (`<title>@<start>`).
    pub dedup_key: String,
    /// Meeting title.
    pub meeting_title: String,
    /// Raw meeting start timestamp string.
    pub meeting_start: String,
    /// Formatted local wall-clock time (`HH:MM`).
    pub local_time: String,
    /// Optional meeting location.
    pub location: Option<String>,
    /// Optional attendee count.
    pub people_count: Option<u32>,
    /// Linked OpenSecond task ID when dispatched to an assistant task.
    pub task_id: Option<i64>,
    /// Lifecycle status (`active`, `done`, `dismissed`).
    pub status: String,
    /// Prepared task brief text.
    pub brief_text: String,
    /// Creation Unix timestamp in seconds.
    pub created_at: i64,
    /// Last modification Unix timestamp in seconds.
    pub updated_at: i64,
}

/// Persisted briefing or digest execution record in `plugin_briefings_runs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsRunView {
    /// Unique run identifier.
    pub run_id: String,
    /// Briefing run kind (`meeting_prep`, `nightly_review`, `morning_brief`, ...).
    pub kind: String,
    /// Run status (`completed`, `dispatched`, `preview`).
    pub status: String,
    /// Concise display title.
    pub title: String,
    /// Bounded markdown/plain summary.
    pub summary: String,
    /// Optional target room identifier.
    pub room_id: Option<i64>,
    /// Optional linked task identifier.
    pub task_id: Option<i64>,
    /// Whether this run is eligible for `before_turn_context` injection.
    pub include_in_context: bool,
    /// Creation Unix timestamp in seconds.
    pub created_at: i64,
}

/// Recent inbound calendar or routine trigger observed by `on_signal_event`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsSignalView {
    /// Unique signal identifier.
    pub signal_id: String,
    /// Signal producer (`routine`, `calendar`, `wake:routine`, ...).
    pub source: String,
    /// Producer signal kind.
    pub kind: String,
    /// Optional target room identifier.
    pub room_id: Option<i64>,
    /// Normalized urgency (`low`, `normal`, `high`, `critical`).
    pub urgency: String,
    /// Concise signal summary.
    pub summary: String,
    /// Briefings classification (`routine_trigger`, `calendar_trigger`, `briefing_signal`).
    pub classified_as: String,
    /// Ingestion Unix timestamp in seconds.
    pub received_at: i64,
}

/// One unauthenticated request hit recorded by report mode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsReportHitView {
    /// Remote IP string or `"unknown"`.
    pub address: String,
    /// Requested HTTP path.
    pub path: String,
    /// Unix timestamp in seconds when noted.
    pub noted_at: i64,
}

/// Aggregated report-mode unauthenticated peer summary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsReportDigestView {
    /// Total distinct-window request hits noted and logged.
    pub total_noted: u64,
    /// Total hits suppressed by the 1-hour per-address deduplication window.
    pub total_suppressed: u64,
    /// Number of distinct tracked peer addresses.
    pub unique_peers: usize,
    /// Most recent noted hits, newest first.
    pub recent: Vec<BriefingsReportHitView>,
}

/// Workspace-wide Briefings status and telemetry returned by `GET /api/plugins/briefings/summary`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsSummaryResponse {
    /// Whether `BriefingsPlugin` has completed `init`.
    pub initialized: bool,
    /// Effective configuration and feature switches.
    pub config: BriefingsConfigView,
    /// Count of active meeting preps (`status == "active"`).
    pub active_preps_count: usize,
    /// Total tracked meeting preps across all statuses.
    pub total_preps_count: usize,
    /// Upcoming meetings seen in the immediate prep window via `CalendarReader`.
    pub upcoming_meetings_count: usize,
    /// Active rules on trial seen via `MemoryReader`.
    pub pending_trials_count: usize,
    /// Untriaged correction candidates seen via `MemoryReader`.
    pub untriaged_candidates_count: usize,
    /// Pending facts awaiting owner confirmation seen via `MemoryReader`.
    pub pending_facts_count: usize,
    /// Total persisted runs returned in `recent_runs`.
    pub recent_runs_count: usize,
    /// Total persisted briefing signals returned in `recent_signals`.
    pub signals_count: usize,
    /// Total `ContextFrame`s emitted via `before_turn_context` in this process.
    pub context_frames_served: u64,
    /// Total task events inspected via `on_task_event` in this process.
    pub task_events_observed: u64,
    /// Total signal events inspected via `on_signal_event` in this process.
    pub signal_events_observed: u64,
    /// Report-mode access digest snapshot.
    pub report_digest: BriefingsReportDigestView,
    /// Active meeting preps, newest updated first.
    pub active_preps: Vec<BriefingsPrepView>,
    /// Recent briefing and digest runs, newest first.
    pub recent_runs: Vec<BriefingsRunView>,
    /// Recent calendar/routine signals, newest first.
    pub recent_signals: Vec<BriefingsSignalView>,
}

/// Query parameters for `GET /api/plugins/briefings/runs`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsRunsQuery {
    /// Optional run kind filter (e.g., `meeting_prep`, `nightly_review`, `morning_brief`).
    #[garde(length(min = 1, max = 64))]
    pub kind: Option<String>,
    /// Maximum number of runs to return (`1..=100`, defaults to `25`).
    #[garde(range(min = 1, max = 100))]
    pub limit: Option<usize>,
}

/// Response returned by `GET /api/plugins/briefings/runs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsRunsResponse {
    /// Persisted briefing and digest runs, newest first.
    pub runs: Vec<BriefingsRunView>,
}

/// Request body for `POST /api/plugins/briefings/digests`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsDigestGenerateRequest {
    /// Digest kind: `morning_brief`, `evening_wrap`, `nightly_preview`, `meeting_prep_preview`,
    /// `weekly_digest`, or `report_digest`.
    #[garde(length(min = 1, max = 64))]
    pub kind: String,
    /// Optional room identifier to scope recent turn context.
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// Whether to persist the generated digest as a run record (defaults to `true`).
    #[garde(skip)]
    pub persist: Option<bool>,
    /// Whether to expose the persisted run in `before_turn_context` (defaults to `false`).
    #[garde(skip)]
    pub include_in_context: Option<bool>,
}

/// Response returned by `POST /api/plugins/briefings/digests`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsDigestResponse {
    /// Assigned run identifier when persisted.
    pub run_id: Option<String>,
    /// Requested digest kind.
    pub kind: String,
    /// Human-readable digest title.
    pub title: String,
    /// Generated markdown digest body.
    pub markdown: String,
    /// Whether the digest was persisted into `plugin_briefings_runs`.
    pub persisted: bool,
    /// Whether the digest is included in `before_turn_context`.
    pub include_in_context: bool,
    /// Generation Unix timestamp in seconds.
    pub generated_at: i64,
}

/// Request body for `POST /api/plugins/briefings/preps`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct BriefingsPrepActionRequest {
    /// Mutation action: `create`, `complete`, or `dismiss`.
    #[garde(length(min = 1, max = 32))]
    pub action: String,
    /// Target prep deduplication key (`<title>@<start>`); required for `complete`/`dismiss`,
    /// optional for `create`.
    #[garde(length(min = 1, max = 256))]
    pub dedup_key: Option<String>,
    /// Meeting title (required for `create`).
    #[garde(length(min = 1, max = 200))]
    pub meeting_title: Option<String>,
    /// Meeting start timestamp string (defaults to current time for `create`).
    #[garde(length(min = 1, max = 128))]
    pub meeting_start: Option<String>,
    /// Formatted local time override (e.g., `"10:30"`).
    #[garde(length(min = 1, max = 32))]
    pub local_time: Option<String>,
    /// Optional location label.
    #[garde(length(max = 200))]
    pub location: Option<String>,
    /// Optional attendee count.
    #[garde(skip)]
    pub people_count: Option<u32>,
    /// Optional meeting notes.
    #[garde(length(max = 2000))]
    pub notes: Option<String>,
    /// Optional linked task ID.
    #[garde(range(min = 1))]
    pub task_id: Option<i64>,
}
