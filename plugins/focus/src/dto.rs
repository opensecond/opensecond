//! Typed HTTP API and shared view DTOs for the Focus plugin (`/api/plugins/focus/*`).

use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::semantic::{ExtractionMode, FocusReadingMode};

/// Query parameters for `GET /api/plugins/focus/state`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct FocusStateQuery {
    /// Target room identifier (defaults to `1`, the main owner room).
    #[garde(range(min = 1))]
    pub room: Option<i64>,
}

/// Summary view of a suspended or active entry on the Grosz & Sidner return stack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusStackEntryView {
    /// Frame identifier.
    pub frame_id: String,
    /// Human-readable frame title.
    pub title: String,
    /// Lifecycle status (`active`, `suspended`, `completed`, `archived`).
    pub status: String,
    /// Weighted progress ratio in `[0.0, 1.0]`.
    pub progress: f64,
    /// Number of actionable unblocked steps directly on this frame.
    pub ready_step_count: usize,
    /// Number of blocked non-terminal steps directly on this frame.
    pub blocked_step_count: usize,
}

/// Serialized representation of one `FocusFrame` plus DAG progress and ACT-R activation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusFrameView {
    /// Unique frame identifier.
    pub id: String,
    /// Frame title.
    pub title: String,
    /// Goal summary.
    pub summary: String,
    /// Lifecycle status (`active`, `suspended`, `completed`, `archived`).
    pub status: String,
    /// Relative importance multiplier (`> 0.0`).
    pub priority: f64,
    /// Whether this frame receives a packing floor tier.
    pub pinned: bool,
    /// Canonical keywords used by routing.
    pub keywords: Vec<String>,
    /// Invariant constraints attached to the frame.
    pub constraints: Vec<String>,
    /// Weighted bottom-up DAG completion ratio in `[0.0, 1.0]`.
    pub progress: f64,
    /// Completed step + child weight.
    pub completed_weight: f64,
    /// Total non-skipped step + child weight.
    pub total_weight: f64,
    /// Count of unblocked `todo` / `doing` steps on this frame.
    pub ready_step_count: usize,
    /// Count of blocked non-terminal steps on this frame.
    pub blocked_step_count: usize,
    /// Non-archived descendant frames in the `Dominance` DAG.
    pub descendant_count: usize,
    /// Normalized ACT-R cognitive activation in `[0.0, 1.0]`.
    pub activation: f64,
    /// Recent turns attached to this frame.
    pub recent_turn_count: usize,
    /// Last modification Unix timestamp in seconds.
    pub updated_at: i64,
    /// Linked task number when the frame mirrors a task's plan (`task-<n>` frames).
    pub task_id: Option<i64>,
    /// Where the frame came from: `task`, `semantic`, `manual` or `legacy`.
    pub origin: String,
}

/// Serialized representation of one `FocusStep` including DAG readiness and blocker IDs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusStepView {
    /// Step identifier.
    pub id: String,
    /// Owning frame identifier.
    pub frame_id: String,
    /// Step title.
    pub title: String,
    /// Step lifecycle status (`todo`, `doing`, `done`, `blocked`, `skipped`).
    pub status: String,
    /// Relative progress weight.
    pub weight: f64,
    /// Optional status note or blocker explanation.
    pub notes: Option<String>,
    /// True when non-terminal (`todo`/`doing`) and unblocked in the Precedence/Dominance DAG.
    pub ready: bool,
    /// Unsatisfied blocker node references (`step:...` or `frame:...`).
    pub blocked_by: Vec<String>,
    /// Last modification Unix timestamp in seconds.
    pub updated_at: i64,
}

/// Serialized representation of one `FocusEdge` in the dual `Precedence`/`Dominance` DAG.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusEdgeView {
    /// Edge relation (`precedence` or `dominance`).
    pub kind: String,
    /// Source node kind (`frame` or `step`).
    pub from_kind: String,
    /// Source node identifier.
    pub from_id: String,
    /// Target node kind (`frame` or `step`).
    pub to_kind: String,
    /// Target node identifier.
    pub to_id: String,
    /// Positive associative/rollup weight.
    pub weight: f64,
}

/// Provisional off-topic candidate awaiting reinforcement or manual promotion.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusCandidateView {
    /// Candidate identifier.
    pub id: String,
    /// Synthesized provisional title.
    pub provisional_title: String,
    /// Extracted lowercase keywords.
    pub keywords: Vec<String>,
    /// Number of supporting turns observed.
    pub reinforcements: usize,
    /// Creation Unix timestamp in seconds.
    pub created_at: i64,
    /// Most recent reinforcement Unix timestamp in seconds.
    pub last_seen_at: i64,
    /// Semantic extractor confidence in `[0, 1]`.
    pub confidence: Option<f32>,
    /// One-sentence goal the extractor synthesized.
    pub goal_summary: Option<String>,
    /// Steps the extractor proposed.
    pub steps: Vec<String>,
}

/// Recent inbound signal scored against a room's active Focus stack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusSignalView {
    /// Signal identifier.
    pub signal_id: String,
    /// Signal producer source.
    pub source: String,
    /// Signal kind.
    pub kind: String,
    /// Urgency (`low`, `normal`, `high`, `critical`).
    pub urgency: String,
    /// Highest-scoring frame ID, if any frames exist.
    pub top_frame_id: Option<String>,
    /// Highest affinity score in `[0.0, 1.0]`.
    pub top_affinity: f64,
    /// Concise signal summary.
    pub summary: String,
    /// Unix timestamp in seconds when scored.
    pub scored_at: i64,
}

/// Complete Focus Stack + DAG state returned for a room by `/api/plugins/focus/*`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusRoomStateResponse {
    /// Room identifier.
    pub room_id: i64,
    /// Scope key (`room:<id>`).
    pub scope_id: String,
    /// Active frame at the top of the focus stack, if any.
    pub active_frame_id: Option<String>,
    /// Ordered focus stack from bottom `[0]` to top `[len - 1]`.
    pub stack: Vec<String>,
    /// Suspended frames below the active top, ordered from next-to-resume downward.
    pub return_stack: Vec<FocusStackEntryView>,
    /// All registered frames in this room.
    pub frames: Vec<FocusFrameView>,
    /// All registered steps across frames in this room.
    pub steps: Vec<FocusStepView>,
    /// All dual-DAG edges (`precedence` and `dominance`).
    pub edges: Vec<FocusEdgeView>,
    /// Provisional off-topic candidates awaiting promotion or dismissal.
    pub candidates: Vec<FocusCandidateView>,
    /// Recent scored inbound signals for this room.
    pub recent_signals: Vec<FocusSignalView>,
    /// How Focus reads turns right now.
    pub extraction: FocusExtractionStatusView,
    /// Last updated Unix timestamp in seconds.
    pub updated_at: i64,
}

/// How Focus reads turns: the active semantic extraction mode, reported honestly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusExtractionStatusView {
    /// The mode in effect now: `auto_lite`, `perceive_local`, `custom_endpoint`,
    /// `llm_structured` or `manual_and_tasks_only`.
    pub mode: ExtractionMode,
    /// Whether Focus is on (off: it reads nothing and adds nothing to turns).
    #[serde(default = "on")]
    pub enabled: bool,
    /// The mode the owner chose (none on a host without a reading switch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_mode: Option<FocusReadingMode>,
    /// Short label for the mode in effect (`Ember Lite`, `Local on this device`,
    /// `Your own model`, `Manual only`), or `Off`.
    pub label: String,
    /// Why the chosen mode isn't the one in effect, in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Perceive observes turns with a live, calibrated backend.
    pub perceive_ready: bool,
    /// A structured model endpoint is configured.
    pub structured_configured: bool,
    /// Turns read since start that left Focus unchanged.
    pub abstained_turns: u64,
    /// Why the latest turn was left alone.
    pub last_abstain_reason: Option<String>,
}

/// What one hygiene sweep removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusSweepReport {
    /// Candidates the old word-slicing extractor made.
    pub legacy_candidates: usize,
    /// Semantic candidates past their time to live.
    pub expired_candidates: usize,
    /// Semantic candidates beyond the visible cap.
    pub capped_candidates: usize,
    /// Step-less frames promoted from legacy candidates or titled as acknowledgements.
    pub legacy_frames: usize,
    /// Step-less task frames (placeholders until the task has a plan).
    pub placeholder_task_frames: usize,
    /// Old single "current plan line" pseudo-steps, replaced by real plan steps.
    pub legacy_task_steps: usize,
}

impl FocusSweepReport {
    /// Whether anything was removed.
    #[must_use]
    pub const fn changed(&self) -> bool {
        self.legacy_candidates
            + self.expired_candidates
            + self.capped_candidates
            + self.legacy_frames
            + self.placeholder_task_frames
            + self.legacy_task_steps
            > 0
    }
}

/// Result of `POST /api/plugins/focus/rooms/{id}/sweep`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusSweepResponse {
    /// What was removed.
    pub report: FocusSweepReport,
    /// The room's state after the sweep.
    pub state: FocusRoomStateResponse,
}

/// Per-scope summary entry inside [`FocusSummaryResponse`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusScopeSummary {
    /// Persisted scope key.
    pub scope_id: String,
    /// Associated room ID when room-scoped.
    pub room_id: Option<i64>,
    /// Active frame ID on top of the stack, if any.
    pub active_frame_id: Option<String>,
    /// Active frame title, if any.
    pub active_frame_title: Option<String>,
    /// Total frames in this scope.
    pub frame_count: usize,
    /// Pending provisional candidates in this scope.
    pub candidate_count: usize,
    /// Last updated Unix timestamp in seconds.
    pub updated_at: i64,
}

/// Task-linked Focus frontier telemetry surfaced to `task.badge` and `GET /summary`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusTaskFrontier {
    /// Linked OpenSecond task ID.
    pub task_id: i64,
    /// Room ID owning this focus frame.
    pub room_id: i64,
    /// Focus frame ID (`task-<id>`).
    pub frame_id: String,
    /// Frame title.
    pub title: String,
    /// Frame lifecycle status.
    pub status: String,
    /// True when this task frame currently sits on top of the room's focus stack.
    pub is_active_on_stack: bool,
    /// Weighted DAG progress ratio in `[0.0, 1.0]`.
    pub progress: f64,
    /// Ready actionable step count.
    pub ready_step_count: usize,
    /// Blocked step count.
    pub blocked_step_count: usize,
}

/// Workspace-wide Focus health and frontier summary returned by `GET /api/plugins/focus/summary`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusSummaryResponse {
    /// Whether `FocusPlugin` has completed `init`.
    pub initialized: bool,
    /// Tracked room scopes.
    pub scopes: Vec<FocusScopeSummary>,
    /// Task-linked Focus frontiers across rooms.
    pub task_frontiers: Vec<FocusTaskFrontier>,
    /// Total frames across all persisted scopes.
    pub total_frames: usize,
    /// Active frames currently at stack top across scopes.
    pub active_frames: usize,
    /// Unpromoted provisional candidates across scopes.
    pub total_candidates: usize,
    /// Total turns routed via `after_turn` in this process.
    pub routed_turns: u64,
    /// Total signals scored via `on_signal_event` in this process.
    pub signals_scored: u64,
    /// Total task lifecycle syncs via `on_task_event` in this process.
    pub task_syncs: u64,
    /// Most recent Sticky-CRP routing outcome label, if any.
    pub last_route_decision: Option<String>,
    /// How Focus reads turns right now.
    pub extraction: FocusExtractionStatusView,
}

/// Request body for `POST /api/plugins/focus/frames`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct FocusFrameActionRequest {
    /// Target room identifier (defaults to `1`).
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// Action: `create`, `activate`, `suspend`, `complete`, `archive`, `pop`, `promote_candidate`, or `dismiss_candidate`.
    #[garde(length(min = 1, max = 32))]
    pub action: String,
    /// Frame identifier (optional on `create`, required for `activate`/`suspend`/`complete`/`archive`).
    #[garde(length(min = 1, max = 128))]
    pub frame_id: Option<String>,
    /// Candidate identifier (required for `promote_candidate` and `dismiss_candidate`).
    #[garde(length(min = 1, max = 128))]
    pub candidate_id: Option<String>,
    /// Frame title (required for `create`).
    #[garde(length(min = 1, max = 200))]
    pub title: Option<String>,
    /// Concise goal summary.
    #[garde(length(max = 2000))]
    pub summary: Option<String>,
    /// Whether the frame is pinned during MCKP packing.
    #[garde(skip)]
    pub pinned: Option<bool>,
    /// Whether `create` or `promote_candidate` immediately pushes onto the stack (defaults to `true`).
    #[garde(skip)]
    pub push: Option<bool>,
    /// Target status when `action = "pop"` (`completed`, `suspended`, `archived`; defaults to `completed`).
    #[garde(length(min = 1, max = 32))]
    pub target_status: Option<String>,
    /// Explicit routing keywords.
    #[garde(skip)]
    pub keywords: Option<Vec<String>>,
    /// Explicit frame constraints.
    #[garde(skip)]
    pub constraints: Option<Vec<String>>,
}

/// Request body for `POST /api/plugins/focus/steps`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct FocusStepMutationRequest {
    /// Target room identifier (defaults to `1`).
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// Action: `add` or `update`.
    #[garde(length(min = 1, max = 16))]
    pub action: String,
    /// Owning frame identifier (required on `add`).
    #[garde(length(min = 1, max = 128))]
    pub frame_id: Option<String>,
    /// Step identifier (optional on `add`; required on `update`).
    #[garde(length(min = 1, max = 128))]
    pub step_id: Option<String>,
    /// Step title (required on `add`).
    #[garde(length(min = 1, max = 200))]
    pub title: Option<String>,
    /// Step status (`todo`, `doing`, `done`, `blocked`, `skipped`).
    #[garde(length(min = 1, max = 32))]
    pub status: Option<String>,
    /// Optional status note or blocker explanation.
    #[garde(length(max = 1000))]
    pub notes: Option<String>,
    /// Optional positive progress weight (`> 0.0`).
    #[garde(skip)]
    pub weight: Option<f64>,
}

/// Request body for `POST /api/plugins/focus/edges`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub struct FocusEdgeCreateRequest {
    /// Target room identifier (defaults to `1`).
    #[garde(range(min = 1))]
    pub room_id: Option<i64>,
    /// DAG edge kind (`precedence` or `dominance`).
    #[garde(length(min = 1, max = 32))]
    pub kind: String,
    /// Source node kind (`frame` or `step`; defaults by edge kind).
    #[garde(length(min = 1, max = 16))]
    pub from_kind: Option<String>,
    /// Source node identifier (blocking step/frame for precedence, parent frame for dominance).
    #[garde(length(min = 1, max = 128))]
    pub from_id: String,
    /// Target node kind (`frame` or `step`; defaults by edge kind).
    #[garde(length(min = 1, max = 16))]
    pub to_kind: Option<String>,
    /// Target node identifier (blocked step/frame for precedence, child frame for dominance).
    #[garde(length(min = 1, max = 128))]
    pub to_id: String,
    /// Positive associative/rollup weight (`> 0.0`, defaults to `1.0`).
    #[garde(skip)]
    pub weight: Option<f64>,
}

const fn on() -> bool {
    true
}

/// `GET /api/plugins/focus/config`: whether Focus is on, and what it reads with now. How it
/// reads is the host's built-in AI setting, shared by its built-in services.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusConfigView {
    /// Whether Focus is on.
    pub enabled: bool,
    /// What is in effect now.
    pub status: FocusExtractionStatusView,
}

/// `PUT /api/plugins/focus/config`: Focus on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FocusConfigUpdate {
    /// On or off.
    pub enabled: bool,
}

impl Default for FocusExtractionStatusView {
    fn default() -> Self {
        Self {
            mode: ExtractionMode::ManualAndTasksOnly,
            enabled: true,
            configured_mode: None,
            label: ExtractionMode::ManualAndTasksOnly.label().to_owned(),
            hint: None,
            perceive_ready: false,
            structured_configured: false,
            abstained_turns: 0,
            last_abstain_reason: None,
        }
    }
}
