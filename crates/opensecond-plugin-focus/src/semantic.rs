//! Semantic turn extraction feeding `opensecond_focus` routing.
//!
//! Focus never slices raw user prose into frames or candidates. Each turn goes through three
//! tiers, and only a calibrated, validated reading of it reaches the Sticky-CRP router:
//!
//! 1. **Perceive** ([`PerceiveSignalSource`]): when the Perceive plugin observes turns with a
//!    live, calibrated backend, its lifted cascade decides first. `Accept` feeds routing,
//!    `Abstain` leaves Focus untouched, `Escalate` falls through to tier 2.
//! 2. **Structured extractor** ([`StructuredTurnExtractor`]): a configured model endpoint
//!    answers one strict JSON object ([`TurnExtraction`]) that is validated field by field.
//! 3. **Abstain**: with neither tier available, on any parse or validation failure, on
//!    acknowledgements and meta questions, and below the confidence floor, Focus abstains and
//!    stays manual, agent-tool and task driven.
//!
//! [`SemanticTurnScorer`] and [`SemanticCandidateExtractor`] then hand the reading to
//! `opensecond_focus` through its `TurnScorer` / `CandidateSignalExtractor` ports.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_core::{MessageId, RoomId};
use opensecond_focus::{
    CandidateSignal, CandidateSignalExtractor, FocusFrame, FocusStatus, FrameTurnScore, Timestamp,
    TurnRecord, TurnScorer, tokenize,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Lowest confidence at which a structured reading may change Focus state.
pub const MIN_ROUTE_CONFIDENCE: f32 = 0.6;

/// Lowest confidence at which a new workstream becomes a frame at once instead of waiting as
/// a candidate for a second turn.
pub const PROMOTE_CONFIDENCE: f32 = 0.8;

/// Most steps one reading may propose.
pub const MAX_STEPS: usize = 12;

const MAX_TITLE_CHARS: usize = 64;
const MIN_TITLE_WORDS: usize = 2;
const MAX_TITLE_WORDS: usize = 8;
const MAX_GOAL_CHARS: usize = 280;
const MAX_STEP_CHARS: usize = 140;

/// Words a clean synthesized title never starts with: they mark a raw slice of chat filler.
const FILLER_LEADS: &[&str] = &[
    "ok", "okay", "yes", "yeah", "yep", "also", "so", "um", "uh", "hmm", "please", "is", "it",
    "and", "but", "i", "lol", "well", "hey", "hi",
];

/// What a turn does to the room's line of work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpeechAct {
    /// Acknowledgement, thanks, approval or small talk ("yes please").
    ChitchatAck,
    /// A question about the conversation or the assistant's own work ("is it finished?").
    MetaQuestion,
    /// More work on the active frame.
    ContinueActive,
    /// Back to a suspended frame (`target_frame_id`).
    ResumeFrame,
    /// A genuinely new goal with its own steps.
    NewWorkstream,
    /// The active frame's goal is reached.
    CompleteActive,
    /// Progress on steps of the active frame (`completed_step_ids`).
    StepUpdate,
}

impl SpeechAct {
    /// Wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChitchatAck => "chitchat_ack",
            Self::MetaQuestion => "meta_question",
            Self::ContinueActive => "continue_active",
            Self::ResumeFrame => "resume_frame",
            Self::NewWorkstream => "new_workstream",
            Self::CompleteActive => "complete_active",
            Self::StepUpdate => "step_update",
        }
    }

    /// Whether the act never changes Focus state.
    #[must_use]
    pub const fn is_conversational(self) -> bool {
        matches!(self, Self::ChitchatAck | Self::MetaQuestion)
    }
}

/// How Focus currently reads turns, as the status API reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtractionMode {
    /// Ember Lite, the hosted model the owner's sign-in reaches, reads every turn.
    AutoLite,
    /// Perceive's calibrated local lift gates every turn (a structured model may assist).
    PerceiveLocal,
    /// The owner's own model endpoint reads every turn.
    CustomEndpoint,
    /// A structured model endpoint reads every turn (a host without a reading switch).
    LlmStructured,
    /// No semantic extractor: Focus changes only by hand, agent tools and task plans.
    ManualAndTasksOnly,
}

impl ExtractionMode {
    /// Wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AutoLite => "auto_lite",
            Self::PerceiveLocal => "perceive_local",
            Self::CustomEndpoint => "custom_endpoint",
            Self::LlmStructured => "llm_structured",
            Self::ManualAndTasksOnly => "manual_and_tasks_only",
        }
    }

    /// The mode in a few plain words, as the apps show it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::AutoLite => "Ember Lite",
            Self::PerceiveLocal => "Local on this device",
            Self::CustomEndpoint | Self::LlmStructured => "Your own model",
            Self::ManualAndTasksOnly => "Manual only",
        }
    }
}

/// How the owner chose for the built-in services, Focus among them, to read their messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FocusReadingMode {
    /// Ember Lite reads each message, with the owner's sign-in (the default).
    #[default]
    AutoLite,
    /// Only Perceive's local model reads messages.
    PerceiveLocal,
    /// The owner's own chat completions endpoint reads each message.
    CustomEndpoint,
    /// Reading is off: Focus follows task plans, agent tools and pinned frames.
    ManualAndTasksOnly,
}

impl FocusReadingMode {
    /// The extraction mode this choice runs as when everything it needs is there.
    #[must_use]
    pub const fn extraction_mode(self) -> ExtractionMode {
        match self {
            Self::AutoLite => ExtractionMode::AutoLite,
            Self::PerceiveLocal => ExtractionMode::PerceiveLocal,
            Self::CustomEndpoint => ExtractionMode::CustomEndpoint,
            Self::ManualAndTasksOnly => ExtractionMode::ManualAndTasksOnly,
        }
    }
}

/// What the host's reading switch says right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingState {
    /// Whether Focus is on at all.
    pub enabled: bool,
    /// The owner's choice.
    pub configured: FocusReadingMode,
    /// Whether the chosen model can read a turn now (Ember Lite: a fresh sign-in is held;
    /// custom: an endpoint is saved).
    pub structured_ready: bool,
    /// Why the choice can't run now, in plain words for the owner.
    pub hint: Option<String>,
}

impl Default for ReadingState {
    fn default() -> Self {
        Self {
            enabled: true,
            configured: FocusReadingMode::default(),
            structured_ready: false,
            hint: None,
        }
    }
}

/// The host's switch: whether Focus is on, and how the host's built-in AI setting (shared by
/// its built-in services) reads messages. Focus asks it at every turn, so a change applies at
/// once.
pub trait ReadingSwitch: Send + Sync + fmt::Debug {
    /// Reads the saved choices, once, when Focus starts.
    fn load(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    /// Whether Focus is on, the choice, and whether it can run now.
    fn state(&self) -> ReadingState;

    /// Turns Focus on or off; a refusal is a plain sentence.
    fn set_enabled(&self, enabled: bool) -> BoxFuture<'_, Result<(), String>>;
}

/// One frame as the extractor sees it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameBrief {
    /// Frame id; the only ids `target_frame_id` and `frame_scores` may name.
    pub id: String,
    /// Clean title.
    pub title: String,
    /// One-sentence goal.
    pub goal_summary: String,
    /// Its steps.
    pub steps: Vec<StepBrief>,
}

/// One step as the extractor sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepBrief {
    /// Step id; the only ids `completed_step_ids` may name.
    pub id: String,
    /// Step title.
    pub title: String,
    /// `todo`, `doing`, `done`, `blocked` or `skipped`.
    pub status: String,
}

/// One open task of the room as the extractor sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskBrief {
    /// `T-<n>`.
    pub key: String,
    /// Task title.
    pub title: String,
    /// Workflow status.
    pub status: String,
}

/// Everything a structured extractor is given about one turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExtractionInput {
    /// The owner's message.
    pub turn_text: String,
    /// The assistant's latest reply, shortened.
    pub recent_assistant_summary: Option<String>,
    /// The frame on top of the stack.
    pub active_frame: Option<FrameBrief>,
    /// Frames waiting under it.
    pub suspended_frames: Vec<FrameBrief>,
    /// Open tasks linked to the room.
    pub room_open_tasks: Vec<TaskBrief>,
}

impl ExtractionInput {
    fn known_frame(&self, id: &str) -> bool {
        self.active_frame.as_ref().is_some_and(|f| f.id == id)
            || self.suspended_frames.iter().any(|f| f.id == id)
    }

    fn known_active_step(&self, id: &str) -> bool {
        self.active_frame
            .as_ref()
            .is_some_and(|f| f.steps.iter().any(|s| s.id == id))
    }
}

/// A validated structured reading of one turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TurnExtraction {
    /// What the turn does.
    pub speech_act: SpeechAct,
    /// Confidence in `[0, 1]`.
    pub confidence: f32,
    /// The frame the turn is about, when it names one.
    #[serde(default)]
    pub target_frame_id: Option<String>,
    /// Affinity in `[0, 1]` of the turn to each known frame (Sticky-CRP likelihoods).
    #[serde(default)]
    pub frame_scores: HashMap<String, f32>,
    /// Clean 3–7 word title (new workstreams).
    #[serde(default)]
    pub synthesized_title: String,
    /// One-sentence goal (new workstreams).
    #[serde(default)]
    pub goal_summary: String,
    /// Concrete ordered steps.
    #[serde(default)]
    pub steps: Vec<String>,
    /// Ids of active-frame steps this turn reports done.
    #[serde(default)]
    pub completed_step_ids: Vec<String>,
}

/// Why a structured reading was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtractionError {
    /// No extractor is configured.
    NotConfigured,
    /// The endpoint failed or timed out.
    Unavailable(String),
    /// The answer was not the strict JSON object.
    Malformed(String),
    /// The JSON parsed but broke a rule.
    Invalid(String),
}

impl fmt::Display for ExtractionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured => f.write_str("no structured extractor configured"),
            Self::Unavailable(msg) => write!(f, "extractor unavailable: {msg}"),
            Self::Malformed(msg) => write!(f, "malformed extraction: {msg}"),
            Self::Invalid(msg) => write!(f, "invalid extraction: {msg}"),
        }
    }
}

impl std::error::Error for ExtractionError {}

impl TurnExtraction {
    /// Parses and validates one extractor answer against what the extractor was shown.
    ///
    /// Accepts the bare JSON object, optionally inside a single fenced code block.
    ///
    /// # Errors
    ///
    /// [`ExtractionError::Malformed`] or [`ExtractionError::Invalid`].
    pub fn parse_strict(raw: &str, input: &ExtractionInput) -> Result<Self, ExtractionError> {
        let body = strip_code_fence(raw.trim());
        let mut parsed: Self = serde_json::from_str(body)
            .map_err(|err| ExtractionError::Malformed(err.to_string()))?;
        parsed.validate(input)?;
        Ok(parsed)
    }

    fn validate(&mut self, input: &ExtractionInput) -> Result<(), ExtractionError> {
        let invalid = |msg: &str| Err(ExtractionError::Invalid(msg.to_owned()));
        if !self.confidence.is_finite() || !(0.0..=1.0).contains(&self.confidence) {
            return invalid("confidence must lie in [0, 1]");
        }
        for (id, score) in &self.frame_scores {
            if !score.is_finite() || !(0.0..=1.0).contains(score) {
                return invalid("frame_scores must lie in [0, 1]");
            }
            if !input.known_frame(id) {
                return Err(ExtractionError::Invalid(format!(
                    "frame_scores names unknown frame {id}"
                )));
            }
        }
        if let Some(target) = self.target_frame_id.as_deref().map(str::trim) {
            if target.is_empty() {
                self.target_frame_id = None;
            } else if !input.known_frame(target) {
                return Err(ExtractionError::Invalid(format!(
                    "target_frame_id names unknown frame {target}"
                )));
            }
        }
        for id in &self.completed_step_ids {
            if !input.known_active_step(id) {
                return Err(ExtractionError::Invalid(format!(
                    "completed_step_ids names unknown step {id}"
                )));
            }
        }

        self.synthesized_title = collapse_ws(&self.synthesized_title);
        self.goal_summary = collapse_ws(&self.goal_summary);
        let mut seen = BTreeSet::new();
        let mut steps = Vec::with_capacity(self.steps.len());
        for step in self.steps.drain(..) {
            let step = collapse_ws(&step);
            if step.is_empty() {
                continue;
            }
            if step.chars().count() > MAX_STEP_CHARS {
                return invalid("a step is longer than 140 characters");
            }
            if seen.insert(step.to_lowercase()) {
                steps.push(step);
            }
        }
        if steps.len() > MAX_STEPS {
            return invalid("more than 12 steps");
        }
        self.steps = steps;

        match self.speech_act {
            SpeechAct::NewWorkstream => {
                validate_title(&self.synthesized_title, &input.turn_text)?;
                if self.goal_summary.is_empty() {
                    return invalid("a new workstream needs a goal_summary");
                }
                if self.goal_summary.chars().count() > MAX_GOAL_CHARS {
                    return invalid("goal_summary is longer than 280 characters");
                }
            }
            SpeechAct::ResumeFrame => {
                if self.target_frame_id.is_none() {
                    return invalid("resume_frame needs a target_frame_id");
                }
            }
            SpeechAct::ContinueActive | SpeechAct::CompleteActive | SpeechAct::StepUpdate => {
                if input.active_frame.is_none() {
                    return invalid("no active frame to continue, complete or update");
                }
            }
            SpeechAct::ChitchatAck | SpeechAct::MetaQuestion => {}
        }
        Ok(())
    }

    /// Affinity of the turn to `frame`, as the router reads it.
    #[must_use]
    pub fn affinity(&self, frame: &FocusFrame) -> f64 {
        let id = frame.id.as_str();
        let mut aff = self.frame_scores.get(id).copied().unwrap_or(0.0);
        if self.target_frame_id.as_deref() == Some(id) {
            aff = aff.max(self.confidence);
        }
        if frame.status == FocusStatus::Active
            && matches!(
                self.speech_act,
                SpeechAct::ContinueActive | SpeechAct::StepUpdate | SpeechAct::CompleteActive
            )
            && self.target_frame_id.is_none()
        {
            aff = aff.max(self.confidence);
        }
        f64::from(aff.clamp(0.0, 1.0))
    }
}

fn validate_title(title: &str, turn_text: &str) -> Result<(), ExtractionError> {
    let invalid = |msg: &str| Err(ExtractionError::Invalid(msg.to_owned()));
    if title.is_empty() {
        return invalid("a new workstream needs a synthesized_title");
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return invalid("synthesized_title is longer than 64 characters");
    }
    let words: Vec<String> = title
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();
    if !(MIN_TITLE_WORDS..=MAX_TITLE_WORDS).contains(&words.len()) {
        return invalid("synthesized_title must be a short phrase of 3 to 7 words");
    }
    if words
        .first()
        .is_some_and(|w| FILLER_LEADS.contains(&w.as_str()))
    {
        return invalid("synthesized_title starts with chat filler");
    }
    if normalize_words(title) == normalize_words(turn_text) {
        return invalid("synthesized_title is the raw turn text");
    }
    Ok(())
}

fn normalize_words(text: &str) -> String {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_code_fence(raw: &str) -> &str {
    let Some(rest) = raw.strip_prefix("```") else {
        return raw;
    };
    let rest = rest.strip_prefix("json").unwrap_or(rest);
    rest.strip_suffix("```").unwrap_or(rest).trim()
}

/// Perceive's cascade outcome for one turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiftVerdict {
    /// Passed every calibrated check.
    Accept,
    /// Too unsure to change anything.
    Abstain,
    /// Borderline: a stronger extractor should decide.
    Escalate,
    /// Not lifted (backend down, timed out).
    Unavailable,
}

/// The Focus-facing part of Perceive's lift of one turn.
#[derive(Clone, Debug, PartialEq)]
pub struct LiftedTurnSignal {
    /// Cascade outcome.
    pub verdict: LiftVerdict,
    /// Perceived dialogue act (`inform`, `request`, `backchannel`, `question`, ...).
    pub dialogue_act: Option<String>,
    /// Topic cues the model lifted.
    pub topic_cues: Vec<String>,
    /// Reads as a confirmation, commitment, cancellation or rejection.
    pub step_completion_cue: bool,
    /// Urgent tone or cancellation.
    pub interruption_cue: bool,
    /// Calibrated confidence in `[0, 1]`.
    pub confidence: f64,
}

/// Source of Perceive lifts, wired by the host (tier 1).
pub trait PerceiveSignalSource: Send + Sync + fmt::Debug {
    /// Whether Perceive observes turns with a live, calibrated backend now.
    fn is_ready(&self) -> bool;

    /// Perceive's lift of the prompt `message` in `room`; none when it never comes.
    fn lifted_turn(
        &self,
        room: RoomId,
        message: MessageId,
    ) -> BoxFuture<'_, Option<LiftedTurnSignal>>;
}

/// A structured model endpoint answering one strict JSON [`TurnExtraction`] (tier 2).
pub trait StructuredTurnExtractor: Send + Sync + fmt::Debug {
    /// The raw answer for `input`, validated by Focus with [`TurnExtraction::parse_strict`].
    fn extract<'a>(
        &'a self,
        input: &'a ExtractionInput,
    ) -> BoxFuture<'a, Result<String, ExtractionError>>;
}

/// The extractors the host wires into Focus. Empty: Focus is manual, tools and tasks only.
#[derive(Clone, Debug, Default)]
pub struct FocusExtraction {
    /// Tier 1.
    pub perceive: Option<Arc<dyn PerceiveSignalSource>>,
    /// Tier 2.
    pub structured: Option<Arc<dyn StructuredTurnExtractor>>,
    /// The owner's choice between the tiers; none: every wired tier reads.
    pub switch: Option<Arc<dyn ReadingSwitch>>,
}

impl FocusExtraction {
    fn perceive_ready(&self) -> bool {
        self.perceive.as_ref().is_some_and(|p| p.is_ready())
    }

    /// Whether Perceive reads this turn: ready, and not switched off.
    fn perceive_on(&self, state: Option<&ReadingState>) -> bool {
        self.perceive_ready()
            && state
                .is_none_or(|s| s.enabled && s.configured != FocusReadingMode::ManualAndTasksOnly)
    }

    /// The structured extractor, when it reads this turn.
    fn structured_on(
        &self,
        state: Option<&ReadingState>,
    ) -> Option<&Arc<dyn StructuredTurnExtractor>> {
        self.structured.as_ref().filter(|_| {
            state.is_none_or(|s| {
                s.enabled
                    && s.structured_ready
                    && matches!(
                        s.configured,
                        FocusReadingMode::AutoLite | FocusReadingMode::CustomEndpoint
                    )
            })
        })
    }

    /// The switch's state now, if there is a switch.
    #[must_use]
    pub fn reading_state(&self) -> Option<ReadingState> {
        self.switch.as_ref().map(|s| s.state())
    }

    /// Which mode Focus reads turns in right now.
    #[must_use]
    pub fn mode(&self) -> ExtractionMode {
        self.mode_in(self.reading_state().as_ref())
    }

    /// The mode under `state`.
    #[must_use]
    pub fn mode_in(&self, state: Option<&ReadingState>) -> ExtractionMode {
        let Some(state) = state else {
            return if self.perceive_ready() {
                ExtractionMode::PerceiveLocal
            } else if self.structured.is_some() {
                ExtractionMode::LlmStructured
            } else {
                ExtractionMode::ManualAndTasksOnly
            };
        };
        if self.structured_on(Some(state)).is_some() {
            state.configured.extraction_mode()
        } else if self.perceive_on(Some(state)) {
            ExtractionMode::PerceiveLocal
        } else {
            ExtractionMode::ManualAndTasksOnly
        }
    }

    /// Reads one turn through the tiers.
    pub(crate) async fn read_turn(
        &self,
        room: RoomId,
        message: MessageId,
        input: &ExtractionInput,
        frames: &[FocusFrame],
    ) -> ExtractionOutcome {
        let state = self.reading_state();
        let state = state.as_ref();
        let mode = self.mode_in(state);
        let mut escalated = false;
        let mut lifted_route = None;
        if self.perceive_on(state)
            && let Some(perceive) = &self.perceive
        {
            match perceive.lifted_turn(room, message).await {
                Some(signal) => match read_lift(&signal, frames) {
                    LiftReading::Abstain(reason) => {
                        return ExtractionOutcome::abstain(mode, reason);
                    }
                    LiftReading::Route(extraction) => lifted_route = Some(extraction),
                    LiftReading::NeedsStructure => {}
                    LiftReading::Escalate => escalated = true,
                },
                None => escalated = true,
            }
        }

        let Some(structured) = self.structured_on(state) else {
            if let Some(extraction) = lifted_route {
                return gate(mode, extraction);
            }
            let reason = if escalated {
                "perceive escalated and no structured extractor is configured"
            } else if mode == ExtractionMode::PerceiveLocal {
                "a new workstream needs a structured extractor for a clean title"
            } else {
                "no semantic extractor configured"
            };
            return ExtractionOutcome::abstain(mode, reason);
        };
        let structured_reading = match structured.extract(input).await {
            Ok(raw) => TurnExtraction::parse_strict(&raw, input),
            Err(err) => Err(err),
        };
        match (structured_reading, lifted_route) {
            (Ok(extraction), _) | (Err(_), Some(extraction)) => gate(mode, extraction),
            (Err(err), None) => ExtractionOutcome::abstain(mode, err.to_string()),
        }
    }
}

/// What the tiers made of one turn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ExtractionOutcome {
    /// A validated, confident reading to route.
    Route {
        mode: ExtractionMode,
        extraction: TurnExtraction,
    },
    /// Leave Focus as it is.
    Abstain {
        mode: ExtractionMode,
        reason: String,
    },
}

impl ExtractionOutcome {
    fn abstain(mode: ExtractionMode, reason: impl Into<String>) -> Self {
        Self::Abstain {
            mode,
            reason: reason.into(),
        }
    }
}

fn gate(mode: ExtractionMode, extraction: TurnExtraction) -> ExtractionOutcome {
    if extraction.speech_act.is_conversational() {
        return ExtractionOutcome::abstain(
            mode,
            format!("{} does not change focus", extraction.speech_act.as_str()),
        );
    }
    if extraction.confidence < MIN_ROUTE_CONFIDENCE {
        return ExtractionOutcome::abstain(
            mode,
            format!(
                "confidence {:.2} is below {MIN_ROUTE_CONFIDENCE:.2}",
                extraction.confidence
            ),
        );
    }
    ExtractionOutcome::Route { mode, extraction }
}

enum LiftReading {
    Abstain(String),
    Escalate,
    /// Substantive, but only a structured extractor can name a new workstream.
    NeedsStructure,
    Route(TurnExtraction),
}

const CONVERSATIONAL_ACTS: &[&str] = &["backchannel", "joke", "confirm", "reject"];

/// Lowest lifted-cue overlap at which a Perceive-only reading attaches to a frame.
const MIN_CUE_AFFINITY: f32 = 0.34;

fn read_lift(signal: &LiftedTurnSignal, frames: &[FocusFrame]) -> LiftReading {
    match signal.verdict {
        LiftVerdict::Abstain => return LiftReading::Abstain("perceive abstained".to_owned()),
        LiftVerdict::Escalate | LiftVerdict::Unavailable => return LiftReading::Escalate,
        LiftVerdict::Accept => {}
    }
    let act = signal.dialogue_act.as_deref().unwrap_or_default();
    if act.is_empty() {
        return LiftReading::Escalate;
    }
    if CONVERSATIONAL_ACTS.contains(&act) {
        return LiftReading::Abstain(format!("perceive read a {act}: chitchat_ack"));
    }
    if act == "question" {
        return LiftReading::Abstain("perceive read a question: meta_question".to_owned());
    }

    let cues: BTreeSet<String> = signal
        .topic_cues
        .iter()
        .flat_map(|cue| tokenize(cue))
        .collect();
    if cues.is_empty() {
        return LiftReading::NeedsStructure;
    }
    let mut frame_scores = HashMap::new();
    let mut best: Option<(&FocusFrame, f32)> = None;
    for frame in frames
        .iter()
        .filter(|f| matches!(f.status, FocusStatus::Active | FocusStatus::Suspended))
    {
        let mut terms: BTreeSet<String> = tokenize(&frame.title).into_iter().collect();
        for kw in &frame.keywords {
            terms.extend(tokenize(kw));
        }
        let shared = cues.intersection(&terms).count();
        if shared == 0 {
            continue;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "cue counts are tiny; the ratio is a score"
        )]
        let score = (shared as f32 / cues.len().min(terms.len()).max(1) as f32).min(1.0);
        frame_scores.insert(frame.id.as_str().to_owned(), score);
        if best.is_none_or(|(_, s)| score > s) {
            best = Some((frame, score));
        }
    }
    let Some((frame, _)) = best.filter(|(_, s)| *s >= MIN_CUE_AFFINITY) else {
        return LiftReading::NeedsStructure;
    };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a calibrated probability in [0, 1]"
    )]
    let confidence = (signal.confidence as f32).clamp(0.0, 1.0);
    let speech_act = if frame.status == FocusStatus::Active {
        SpeechAct::ContinueActive
    } else {
        SpeechAct::ResumeFrame
    };
    LiftReading::Route(TurnExtraction {
        speech_act,
        confidence,
        target_frame_id: Some(frame.id.as_str().to_owned()),
        frame_scores,
        synthesized_title: String::new(),
        goal_summary: String::new(),
        steps: Vec::new(),
        completed_step_ids: Vec::new(),
    })
}

/// `opensecond_focus` [`TurnScorer`] reading affinities off a validated [`TurnExtraction`].
#[derive(Clone, Copy, Debug)]
pub struct SemanticTurnScorer<'a> {
    extraction: &'a TurnExtraction,
}

impl<'a> SemanticTurnScorer<'a> {
    /// Scores turns by `extraction`.
    #[must_use]
    pub const fn new(extraction: &'a TurnExtraction) -> Self {
        Self { extraction }
    }
}

impl TurnScorer for SemanticTurnScorer<'_> {
    fn score_turn(
        &self,
        _turn: &TurnRecord,
        frames: &[&FocusFrame],
        _now: Timestamp,
    ) -> Vec<FrameTurnScore> {
        frames
            .iter()
            .map(|frame| {
                let affinity = self.extraction.affinity(frame);
                FrameTurnScore {
                    frame_id: frame.id.clone(),
                    affinity,
                    lexical: 0.0,
                    recency: 0.0,
                    semantic: Some(affinity),
                }
            })
            .collect()
    }

    fn new_topic_hint(&self, _turn: &TurnRecord, _frames: &[&FocusFrame]) -> Option<f64> {
        let confidence = f64::from(self.extraction.confidence.clamp(0.0, 1.0));
        Some(match self.extraction.speech_act {
            SpeechAct::NewWorkstream => confidence,
            _ => (1.0 - confidence) * 0.1,
        })
    }
}

/// `opensecond_focus` [`CandidateSignalExtractor`] taking its title and keywords from the
/// synthesized reading, never from the raw turn.
#[derive(Clone, Copy, Debug)]
pub struct SemanticCandidateExtractor<'a> {
    extraction: &'a TurnExtraction,
}

impl<'a> SemanticCandidateExtractor<'a> {
    /// Extracts candidate signals from `extraction`.
    #[must_use]
    pub const fn new(extraction: &'a TurnExtraction) -> Self {
        Self { extraction }
    }
}

impl CandidateSignalExtractor for SemanticCandidateExtractor<'_> {
    fn extract(&self, _turn: &TurnRecord) -> CandidateSignal {
        let new_workstream = self.extraction.speech_act == SpeechAct::NewWorkstream;
        if !new_workstream {
            return CandidateSignal {
                suggested_title: String::new(),
                keywords: BTreeSet::new(),
                explicit_switch_cue: false,
                explicit_return_cue: self.extraction.speech_act == SpeechAct::ResumeFrame,
                content_token_count: 0,
            };
        }
        let mut keywords: BTreeSet<String> = tokenize(&self.extraction.synthesized_title)
            .into_iter()
            .collect();
        keywords.extend(tokenize(&self.extraction.goal_summary));
        CandidateSignal {
            suggested_title: self.extraction.synthesized_title.clone(),
            content_token_count: keywords.len().max(2),
            keywords,
            explicit_switch_cue: true,
            explicit_return_cue: false,
        }
    }
}

/// Frames listed for the extractor: the active one and up to `limit` suspended ones.
pub(crate) fn frame_briefs(
    frames: &[FocusFrame],
    stack: &[opensecond_focus::FrameId],
    steps: &BTreeMap<String, Vec<StepBrief>>,
    limit: usize,
) -> (Option<FrameBrief>, Vec<FrameBrief>) {
    let brief = |f: &FocusFrame| FrameBrief {
        id: f.id.as_str().to_owned(),
        title: f.title.clone(),
        goal_summary: f.summary.clone(),
        steps: steps.get(f.id.as_str()).cloned().unwrap_or_default(),
    };
    let active = stack
        .last()
        .and_then(|id| frames.iter().find(|f| &f.id == id))
        .filter(|f| f.status == FocusStatus::Active)
        .map(brief);
    let mut suspended: Vec<&FocusFrame> = frames
        .iter()
        .filter(|f| f.status == FocusStatus::Suspended)
        .collect();
    suspended.sort_by_key(|f| std::cmp::Reverse(f.updated_at));
    let suspended = suspended.into_iter().take(limit).map(brief).collect();
    (active, suspended)
}

#[cfg(test)]
mod tests {
    use opensecond_focus::{FrameId, ScopeId};

    use super::*;

    fn input_with_active() -> ExtractionInput {
        ExtractionInput {
            turn_text: "okay also you designed a nice".to_owned(),
            active_frame: Some(FrameBrief {
                id: "frame-a".to_owned(),
                title: "Invoice export".to_owned(),
                goal_summary: "Export invoices as CSV".to_owned(),
                steps: vec![StepBrief {
                    id: "frame-a-s1".to_owned(),
                    title: "Write exporter".to_owned(),
                    status: "doing".to_owned(),
                }],
            }),
            ..ExtractionInput::default()
        }
    }

    #[test]
    fn strict_parse_rejects_unknown_fields_frames_and_steps() {
        let input = input_with_active();
        let extra = r#"{"speech_act":"continue_active","confidence":0.9,"bogus":1}"#;
        assert!(matches!(
            TurnExtraction::parse_strict(extra, &input),
            Err(ExtractionError::Malformed(_))
        ));
        let ghost = r#"{"speech_act":"resume_frame","confidence":0.9,"target_frame_id":"nope"}"#;
        assert!(matches!(
            TurnExtraction::parse_strict(ghost, &input),
            Err(ExtractionError::Invalid(_))
        ));
        let ghost_step =
            r#"{"speech_act":"step_update","confidence":0.9,"completed_step_ids":["x"]}"#;
        assert!(TurnExtraction::parse_strict(ghost_step, &input).is_err());
        let range = r#"{"speech_act":"continue_active","confidence":1.4}"#;
        assert!(TurnExtraction::parse_strict(range, &input).is_err());
    }

    #[test]
    fn new_workstream_titles_must_be_synthesized_not_sliced() {
        let input = ExtractionInput {
            turn_text: "okay also you designed a nice".to_owned(),
            ..ExtractionInput::default()
        };
        let sliced = r#"{"speech_act":"new_workstream","confidence":0.9,
            "synthesized_title":"okay also you designed a nice","goal_summary":"x"}"#;
        assert!(TurnExtraction::parse_strict(sliced, &input).is_err());
        let filler = r#"{"speech_act":"new_workstream","confidence":0.9,
            "synthesized_title":"Okay the third design","goal_summary":"x"}"#;
        assert!(TurnExtraction::parse_strict(filler, &input).is_err());
        let fenced = "```json\n{\"speech_act\":\"new_workstream\",\"confidence\":0.9,\
            \"synthesized_title\":\"Landing page redesign\",\"goal_summary\":\"Ship it.\",\
            \"steps\":[\"Draft\",\" Draft \",\"Review\"]}\n```";
        let ok = TurnExtraction::parse_strict(fenced, &input).unwrap();
        assert_eq!(ok.steps, vec!["Draft".to_owned(), "Review".to_owned()]);
    }

    #[test]
    fn scorer_reads_frame_scores_and_new_topic_hint() {
        let scope = ScopeId::new("room:1");
        let frame = FocusFrame::new(
            FrameId::new("frame-a"),
            scope.clone(),
            "Invoice export",
            Timestamp::new(1),
        );
        let mut extraction = TurnExtraction::parse_strict(
            r#"{"speech_act":"new_workstream","confidence":0.92,
               "frame_scores":{"frame-a":0.1},
               "synthesized_title":"Quarterly tax filing","goal_summary":"File Q3 taxes."}"#,
            &input_with_active(),
        )
        .unwrap();
        let turn = TurnRecord::new("t1", scope, "x", Timestamp::new(2));
        let scorer = SemanticTurnScorer::new(&extraction);
        let affinities = scorer.score_turn(&turn, &[&frame], Timestamp::new(2));
        assert!((affinities[0].affinity - 0.1).abs() < 1e-6);
        assert!(scorer.new_topic_hint(&turn, &[&frame]).unwrap() > 0.9);
        extraction.speech_act = SpeechAct::ContinueActive;
        let scorer = SemanticTurnScorer::new(&extraction);
        assert!(scorer.new_topic_hint(&turn, &[&frame]).unwrap() < 0.05);
    }
}
