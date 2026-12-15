//! The Lab (developer mode): what the gates decided and why, measured against the owner's
//! labels and an equal-budget random baseline, and replayed offline under other thresholds.
//!
//! - `GET /api/lab/trace` lists the gates' receipts (Perceive's decisions, Focus's routings,
//!   Beliefs' withdrawals) with the numbers behind each ([`LabTrace`]).
//! - `GET`/`POST /api/lab/labels` reads and keeps the owner's one-click verdicts
//!   ([`LabLabelRequest`], [`LabLabels`]).
//! - `GET /api/lab/scoreboard` measures the window ([`LabScoreboard`]).
//! - `POST /api/lab/replay` re-decides the window's receipts under candidate thresholds,
//!   changing nothing ([`LabReplayRequest`], [`LabReplay`]).
//!
//! Every receipt names its stage; each gate (perceive, focus, beliefs, wake, compact) uses the
//! same receipt shape (named numbers and facts).

use serde::{Deserialize, Serialize};

/// Days a window reads by default.
pub const LAB_DEFAULT_DAYS: u32 = 7;
/// The longest window, in days.
pub const LAB_MAX_DAYS: u32 = 90;
/// Receipts a trace lists by default.
pub const LAB_DEFAULT_LIMIT: u32 = 200;
/// The most receipts a trace lists.
pub const LAB_MAX_LIMIT: u32 = 1_000;
/// The longest label note, in characters.
pub const LAB_NOTE_MAX_CHARS: usize = 280;

/// A gate stage a receipt comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum LabStage {
    /// Perceive: the reading of a message and its 3-way cascade.
    Perceive,
    /// Ground: things linked to one entity.
    Ground,
    /// Revision: beliefs revised and asks settled.
    Revision,
    /// Focus: a turn routed to a frame, a new candidate, or held back.
    Focus,
    /// Wake: whether a room's batch of events was worth a turn (the wake gate's receipts).
    Wake,
    /// Compact: context compaction (observation masking and checkpoint resets).
    Compact,
}

/// One named number behind a decision, with the cutoff it was compared to, if any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabNumber {
    /// Its key (`calibrated_confidence`, `posterior`, `latency_ms`, ...).
    pub key: String,
    /// Its value.
    pub value: f64,
    /// The cutoff it was compared to, if one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
}

/// One named fact behind a decision (a dialogue act, a reason, a frame).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabFact {
    /// Its key.
    pub key: String,
    /// Its value.
    pub value: String,
}

/// The owner's verdict on a receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum LabVerdict {
    /// The gate decided right.
    Right,
    /// It held back but should have acted (woken, attached, settled).
    WrongShouldWake,
    /// It acted but should have stayed quiet.
    WrongStayQuiet,
    /// It linked or routed to the wrong frame or entity.
    WrongCluster,
    /// It revised a belief (or settled an ask) wrongly.
    WrongRevision,
}

impl LabVerdict {
    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::WrongShouldWake => "wrong_should_wake",
            Self::WrongStayQuiet => "wrong_stay_quiet",
            Self::WrongCluster => "wrong_cluster",
            Self::WrongRevision => "wrong_revision",
        }
    }

    /// The verdict named `name`, if one.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Right,
            Self::WrongShouldWake,
            Self::WrongStayQuiet,
            Self::WrongCluster,
            Self::WrongRevision,
        ]
        .into_iter()
        .find(|v| v.as_str() == name)
    }

    /// Whether the gate should have acted on a receipt so labeled, given whether it `acted`.
    #[must_use]
    pub const fn should_act(self, acted: bool) -> bool {
        match self {
            Self::Right => acted,
            Self::WrongShouldWake => true,
            Self::WrongStayQuiet | Self::WrongCluster | Self::WrongRevision => false,
        }
    }
}

/// A kept label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabLabel {
    /// The receipt labeled.
    pub receipt_id: String,
    /// The verdict.
    pub verdict: LabVerdict,
    /// A short note, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When it was labeled (epoch seconds).
    pub at: i64,
}

/// `POST /api/lab/labels`: keep a verdict for a receipt (replacing any it had).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LabLabelRequest {
    /// The receipt (`perceive:<id>`, `focus:<id>`, `beliefs:<id>`).
    pub receipt_id: String,
    /// The verdict.
    pub verdict: LabVerdict,
    /// A short note (at most 280 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `GET /api/lab/labels`: every label, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabLabels {
    /// The labels.
    pub labels: Vec<LabLabel>,
}

/// One gate receipt with the numbers behind it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabReceipt {
    /// Its id, stable across reads (`perceive:<id>`, `focus:<id>`, `beliefs:<id>`).
    pub id: String,
    /// The stage it comes from.
    pub stage: LabStage,
    /// When it was made (epoch seconds).
    pub at: i64,
    /// The room it is about, if one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<i64>,
    /// The message it read, if one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<i64>,
    /// What the gate decided (`accept_local`, `escalate`, `abstain`, `attach`,
    /// `create_candidate`, `withdrawn`, `may_be_stale`, ...).
    pub decision: String,
    /// Whether the gate acted (accepted, attached, opened a topic, settled an ask).
    pub acted: bool,
    /// Whether it is a gate decision (one the scoreboard counts and a label judges); a task
    /// sync or a sweep is context only.
    pub gate_decision: bool,
    /// One line on what happened.
    pub summary: String,
    /// Whether it is a decision worth a look (escalated, abstained, deferred, contested).
    pub anomaly: bool,
    /// The numbers behind it, in reading order.
    pub numbers: Vec<LabNumber>,
    /// The facts behind it.
    pub facts: Vec<LabFact>,
    /// The owner's label, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<LabLabel>,
}

/// Whether a stage's receipts could be read, and how many there are in the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabSource {
    /// The stage.
    pub stage: LabStage,
    /// Receipts in the window.
    pub receipts: u64,
    /// Whether the stage keeps receipts yet (`ground` comes later).
    pub live: bool,
}

/// The thresholds the gates decide with (or a replay's candidates).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabThresholds {
    /// Perceive: below it, abstain.
    pub tau_low: f64,
    /// Perceive: at or above it, accept.
    pub tau_high: f64,
    /// Perceive: a mutating reading below this gate margin is escalated.
    pub min_mutation_margin: f64,
    /// Focus: prior mass added to the frame on top of the stack.
    pub stickiness_kappa: f64,
    /// Focus: posterior a frame needs to take a turn.
    pub attach_threshold: f64,
    /// Focus: lead over the runner-up a frame needs.
    pub min_margin: f64,
    /// Focus: new-topic posterior needed to open a candidate.
    pub new_topic_threshold: f64,
    /// Perceive: held-out points its cutoffs were calibrated on (0: cost-derived).
    pub calibration_n: u64,
}

/// `GET /api/lab/trace`'s query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams), into_params(parameter_in = Query))]
#[serde(rename_all = "camelCase")]
pub struct LabTraceQuery {
    /// Only this stage.
    #[serde(default)]
    pub stage: Option<LabStage>,
    /// Only receipts whose summary, decision or facts contain this (any case).
    #[serde(default)]
    pub q: Option<String>,
    /// Only decisions worth a look.
    #[serde(default)]
    pub anomalies: Option<bool>,
    /// Only receipts not labeled yet.
    #[serde(default)]
    pub unlabeled: Option<bool>,
    /// Only gate decisions (no task syncs or sweeps).
    #[serde(default)]
    pub decisions: Option<bool>,
    /// Only receipts about this message (the one a turn read).
    #[serde(default)]
    pub message: Option<i64>,
    /// The window, in days (default 7, at most 90).
    #[serde(default)]
    pub days: Option<u32>,
    /// The most receipts listed (default 200, at most 1000).
    #[serde(default)]
    pub limit: Option<u32>,
}

/// `GET /api/lab/trace`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabTrace {
    /// The window, in days.
    pub days: u32,
    /// Its start (epoch seconds).
    pub since: i64,
    /// Receipts matching the filters (before the limit).
    pub total: u64,
    /// The receipts, newest first.
    pub receipts: Vec<LabReceipt>,
    /// Each stage and its receipts in the window.
    pub sources: Vec<LabSource>,
    /// The thresholds in effect.
    pub thresholds: LabThresholds,
}

/// `GET /api/lab/scoreboard`'s query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams), into_params(parameter_in = Query))]
#[serde(rename_all = "camelCase")]
pub struct LabWindowQuery {
    /// The window, in days (default 7, at most 90).
    #[serde(default)]
    pub days: Option<u32>,
}

/// Perceive's cascade over the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabPerceiveScore {
    /// Decisions made.
    pub decisions: u64,
    /// Accepted locally.
    pub accept: u64,
    /// Sent up to a stronger model.
    pub escalate: u64,
    /// Held back.
    pub abstain: u64,
    /// Whose forced syntax hid a low decision confidence.
    pub saturated: u64,
    /// Mean calibrated confidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_confidence: Option<f64>,
    /// Mean inference latency, where measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_latency_ms: Option<f64>,
}

/// Focus's routings over the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabFocusScore {
    /// Events kept (routings, task syncs, sweeps).
    pub events: u64,
    /// Turns routed.
    pub routed: u64,
    /// Turns joined to a frame.
    pub attach: u64,
    /// Of those, ones that moved the focus to another frame.
    pub switches: u64,
    /// Candidate workstreams opened or reinforced.
    pub candidates: u64,
    /// Turns the router held back on.
    pub abstain: u64,
    /// Mean posterior of the joined frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_posterior: Option<f64>,
}

/// Beliefs over the window, and its kept state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabBeliefsScore {
    /// Receipts kept.
    pub receipts: u64,
    /// Asks taken down.
    pub withdrawn: u64,
    /// Asks found already closed.
    pub already_closed: u64,
    /// Asks only marked as maybe stale (a chat claim, never enough alone).
    pub may_be_stale: u64,
    /// Things linked to one entity.
    pub linked_entities: u64,
    /// Asks still watched.
    pub open_asks: u64,
    /// Claims believed now.
    pub active_claims: u64,
    /// Claims held, never believed.
    pub held_claims: u64,
    /// Slot revisions (claims a newer one replaced).
    pub revisions: u64,
    /// Invalidations (claims withdrawn).
    pub invalidations: u64,
    /// Claims in an unresolved conflict.
    pub contested: u64,
}

/// The event turns the assistant was woken for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabWakeScore {
    /// Event turns put in the chats.
    pub event_turns: u64,
    /// Turns answered with nothing for the owner (`NO_REPLY`).
    pub quiet_turns: u64,
    /// `quiet_turns / event_turns`, when there were any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_reply_rate: Option<f64>,
    /// Batches the wake gate judged.
    #[serde(default)]
    pub gated: u64,
    /// Of those, ones it would have let wait (deferred or dropped).
    #[serde(default)]
    pub would_skip: u64,
    /// Would-skip batches whose real turn ended `NO_REPLY`: turns it would have saved.
    #[serde(default)]
    pub saved: u64,
    /// Would-skip batches whose real turn replied or worked: wakes it would have delayed.
    #[serde(default)]
    pub missed: u64,
    /// Batches it held back (active mode).
    #[serde(default)]
    pub held: u64,
}

/// Context compaction (`opensecond-compact`) in the window, including before/after metrics by mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabCompactScore {
    /// Turns recorded by `opensecond-plugin-compact`.
    #[serde(default)]
    pub turns: u64,
    /// Scored turns carrying a trigger receipt.
    #[serde(default)]
    pub scored: u64,
    /// Scored turns whose predicted net saving triggered (`fire`).
    #[serde(default)]
    pub fired: u64,
    /// Turns where active compaction reset the session from a checkpoint.
    #[serde(default)]
    pub acted: u64,
    /// Total positive predicted net savings across fired turns (USD).
    #[serde(default)]
    pub predicted_saving_usd: f64,
    /// Mean prompt tokens per turn in `shadow` mode (before active compaction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_tokens_per_turn: Option<f64>,
    /// Mean cache hit rate in `shadow` mode (before active compaction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_cache_hit_rate: Option<f64>,
    /// Mean prompt tokens per turn in `active` mode (after active compaction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tokens_per_turn: Option<f64>,
    /// Mean cache hit rate in `active` mode (after active compaction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_cache_hit_rate: Option<f64>,
}

/// How the owner's labels judge the gates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabLabelScore {
    /// Receipts in the window labeled.
    pub labeled: u64,
    /// Labeled right.
    pub right: u64,
    /// Labeled wrong (any way).
    pub wrong: u64,
    /// `right / labeled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement: Option<f64>,
    /// Of the labeled receipts the gates acted on, the share that should have been.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<f64>,
    /// Of the labeled receipts that should have been acted on, the share that were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recall: Option<f64>,
}

/// The gates against a random pick of the same size from the same candidates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabBaseline {
    /// Receipts the gates could have acted on.
    pub candidates: u64,
    /// How many they acted on: the budget the random pick gets too.
    pub budget: u64,
    /// The pick's seed (from the window), so it is the same each time.
    pub seed: u64,
    /// The gates' precision on labeled receipts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_precision: Option<f64>,
    /// The random pick's precision on labeled receipts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub random_precision: Option<f64>,
    /// What any random pick scores in expectation: the share of labeled receipts that
    /// should have been acted on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_rate: Option<f64>,
    /// Labeled receipts the gates acted on.
    pub gate_labeled: u64,
    /// Labeled receipts the random pick took.
    pub random_labeled: u64,
}

/// `GET /api/lab/scoreboard`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabScoreboard {
    /// The window, in days.
    pub days: u32,
    /// Its start (epoch seconds).
    pub since: i64,
    /// Receipts in the window, every stage.
    pub receipts: u64,
    /// Perceive.
    pub perceive: LabPerceiveScore,
    /// Focus.
    pub focus: LabFocusScore,
    /// Beliefs (Ground and Revision).
    pub beliefs: LabBeliefsScore,
    /// Wakes.
    pub wake: LabWakeScore,
    /// Context compaction (`opensecond-compact`).
    #[serde(default)]
    pub compact: LabCompactScore,
    /// The owner's labels.
    pub labels: LabLabelScore,
    /// The equal-budget random baseline.
    pub baseline: LabBaseline,
    /// The thresholds in effect.
    pub thresholds: LabThresholds,
}

/// `POST /api/lab/replay`: candidate thresholds (any left out keep the current one).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LabReplayRequest {
    /// Perceive's abstain cutoff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tau_low: Option<f64>,
    /// Perceive's accept cutoff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tau_high: Option<f64>,
    /// Perceive's mutation gate margin floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_mutation_margin: Option<f64>,
    /// Focus's stickiness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stickiness_kappa: Option<f64>,
    /// Focus's attach cutoff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach_threshold: Option<f64>,
    /// Focus's margin over the runner-up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_margin: Option<f64>,
    /// Focus's new-topic cutoff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_topic_threshold: Option<f64>,
    /// The window, in days (default 7, at most 90).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
}

/// Counts of each decision, before or after a replay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabDecisionCounts {
    /// Perceive: accepted.
    pub accept: u64,
    /// Perceive: escalated.
    pub escalate: u64,
    /// Perceive: abstained.
    pub abstain: u64,
    /// Focus: joined to a frame.
    pub attach: u64,
    /// Focus: moved the focus to another frame.
    pub switches: u64,
    /// Focus: opened or reinforced a candidate.
    pub candidates: u64,
    /// Focus: held back.
    pub focus_abstain: u64,
}

/// One receipt a replay decides differently.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabFlip {
    /// The receipt.
    pub receipt_id: String,
    /// Its stage.
    pub stage: LabStage,
    /// What was decided.
    pub before: String,
    /// What the candidates decide.
    pub after: String,
    /// The deciding number (confidence or posterior).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Its label, if the owner labeled it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<LabVerdict>,
}

/// `POST /api/lab/replay`: the window decided again, side by side. Nothing live changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LabReplay {
    /// The window, in days.
    pub days: u32,
    /// Its start (epoch seconds).
    pub since: i64,
    /// How long the replay took, in microseconds.
    pub elapsed_micros: u64,
    /// The thresholds in effect.
    pub current: LabThresholds,
    /// The candidates replayed.
    pub candidate: LabThresholds,
    /// Receipts replayed.
    pub replayed: u64,
    /// Of those, replayed exactly (the rest kept too little to; see each stage).
    pub exact: u64,
    /// Decisions as made.
    pub before: LabDecisionCounts,
    /// Decisions under the candidates.
    pub after: LabDecisionCounts,
    /// How many receipts flip under the candidates.
    pub changed: u64,
    /// The changed receipts, labeled ones first (at most 100).
    pub flips: Vec<LabFlip>,
    /// Precision on labeled receipts as decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision_before: Option<f64>,
    /// Precision on labeled receipts under the candidates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision_after: Option<f64>,
    /// Labeled receipts the precision is measured on.
    pub labeled: u64,
}
