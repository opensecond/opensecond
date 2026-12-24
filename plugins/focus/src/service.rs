//! Stateful service coordinating `opensecond_focus::FocusEngine`, scoped SQLite persistence,
//! capability-gated kernel readers, and `KernelEventPublisher`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use jiff::Timestamp as JiffTimestamp;
use opensecond_core::RoomId;
use opensecond_core::execution::task_room;
use opensecond_core::task::Status as CoreTaskStatus;
use opensecond_core::task::plan::StepState;
use opensecond_core::task::{ProjectId, TaskId};
use opensecond_core::tree::{RoomTree, TreeNode};
use opensecond_focus::{
    CandidateId, EdgeKind, FocusEdge, FocusEngine, FocusError, FocusFrame, FocusStatus, FocusStep,
    FrameId, LexicalTurnScorer, NodeRef, RouteDecision, RouteReceipt, ScopeId, StepId, StepStatus,
    Timestamp as FocusTimestamp, TurnRecord, TurnScorer as _, estimate_tokens,
};
use opensecond_plugin_sdk::{
    ContextFrame, PluginContext, PluginError, PluginHealth, RoomSummary, SignalEvent,
    TaskLifecycleEvent, TaskLifecycleKind, TaskPlanStepSummary, TaskSummary, TurnCompletedEvent,
    TurnContextInput, TurnMessageSummary, TurnOutcome,
};
use serde_json::{Value, json};

use crate::FOCUS_PLUGIN_ID;
use crate::dto::{
    FocusCandidateView, FocusEdgeCreateRequest, FocusEdgeView, FocusExtractionStatusView,
    FocusFrameActionRequest, FocusFrameView, FocusRoomStateResponse, FocusScopeSummary,
    FocusSignalView, FocusStackEntryView, FocusStepMutationRequest, FocusStepView,
    FocusSummaryResponse, FocusSweepResponse, FocusTaskFrontier,
};
use crate::hygiene::{
    CandidateMeta, FocusSweepReport, SEMANTIC_FRAME_PREFIX, prune_terminal_focus_stack,
    sweep_engine,
};
use crate::semantic::{
    ExtractionInput, ExtractionMode, ExtractionOutcome, FocusExtraction, MAX_STEPS,
    MIN_ROUTE_CONFIDENCE, PROMOTE_CONFIDENCE, SemanticCandidateExtractor, SemanticTurnScorer,
    SpeechAct, StepBrief, TaskBrief, TurnExtraction, frame_briefs,
};
use crate::store::FocusPersistence;
use crate::store::room_scope;

/// Maximum tokens reserved by Focus context frames unless overridden below by turn budget.
const DEFAULT_MAX_CONTEXT_TOKENS: usize = 600;

/// Minimum remaining token budget required before emitting a Focus `ContextFrame`.
const MIN_CONTEXT_BUDGET: usize = 24;

/// Maximum recent signals returned inside room state responses.
const RECENT_SIGNALS_LIMIT: i64 = 12;

/// Most suspended frames shown to the extractor.
const EXTRACTION_SUSPENDED_FRAMES: usize = 6;

/// Most characters of the assistant's last reply shown to the extractor.
const EXTRACTION_REPLY_CHARS: usize = 600;

/// `opensecond_focus` promotes a candidate after this many reinforcements; Focus sets it out of
/// reach and decides promotion itself, from the semantic reading.
const SEMANTIC_PROMOTION_THRESHOLD: usize = 1_000;

/// Reinforcing readings after which a semantic candidate is promoted whatever its confidence.
const REINFORCEMENTS_TO_PROMOTE: usize = 2;

fn ensure_semantic_router(engine: &mut FocusEngine) -> Result<(), FocusError> {
    if engine.config().router.promotion_threshold == SEMANTIC_PROMOTION_THRESHOLD {
        return Ok(());
    }
    let mut snap = engine.export_snapshot();
    snap.config.router.promotion_threshold = SEMANTIC_PROMOTION_THRESHOLD;
    *engine = FocusEngine::from_snapshot(snap)?;
    Ok(())
}

/// What routing one semantic reading did.
#[derive(Debug)]
pub(crate) struct SemanticRoute {
    pub(crate) receipt: RouteReceipt,
    /// Metadata for a candidate left waiting for more evidence.
    pub(crate) candidate_meta: Option<CandidateMeta>,
    /// Frame a candidate became.
    pub(crate) promoted_frame_id: Option<FrameId>,
    /// Steps the reading ticked.
    pub(crate) completed_steps: usize,
    /// Frame the reading completed.
    pub(crate) completed_frame: Option<FrameId>,
    /// Everything the 3-way gate read, kept with the receipt so the Lab can replay it.
    pub(crate) gate: Value,
}

/// Routes one validated reading through `opensecond_focus` Sticky-CRP with the semantic scorer
/// and candidate extractor; none when the reading may not change Focus.
pub(crate) fn route_semantic_turn(
    engine: &mut FocusEngine,
    turn: TurnRecord,
    extraction: &TurnExtraction,
    meta: &HashMap<String, CandidateMeta>,
    now: FocusTimestamp,
) -> Result<Option<SemanticRoute>, FocusError> {
    if extraction.speech_act.is_conversational() || extraction.confidence < MIN_ROUTE_CONFIDENCE {
        return Ok(None);
    }
    ensure_semantic_router(engine)?;
    let before = engine.export_snapshot();
    let gate_context = crate::lab::GateContext::before(engine);
    let receipt = engine.route_turn_with(
        turn,
        &SemanticTurnScorer::new(extraction),
        &SemanticCandidateExtractor::new(extraction),
    )?;
    let mut route = SemanticRoute {
        gate: gate_context.inputs(&receipt),
        receipt,
        candidate_meta: None,
        promoted_frame_id: None,
        completed_steps: 0,
        completed_frame: None,
    };
    match route.receipt.decision.clone() {
        RouteDecision::Abstain { .. } => {}
        RouteDecision::CreateCandidate {
            candidate_id,
            reinforcements,
            ..
        } => {
            if extraction.speech_act != SpeechAct::NewWorkstream {
                *engine = FocusEngine::from_snapshot(before)?;
                return Ok(None);
            }
            let prior = meta.get(candidate_id.as_str());
            let merged = CandidateMeta {
                candidate_id: candidate_id.as_str().to_owned(),
                confidence: prior.map_or(extraction.confidence, |m| {
                    m.confidence.max(extraction.confidence)
                }),
                goal_summary: if extraction.goal_summary.is_empty() {
                    prior.map_or_default(|m| m.goal_summary.clone())
                } else {
                    extraction.goal_summary.clone()
                },
                steps: if extraction.steps.is_empty() {
                    prior.map_or_default(|m| m.steps.clone())
                } else {
                    extraction.steps.clone()
                },
            };
            if merged.confidence >= PROMOTE_CONFIDENCE
                || reinforcements >= REINFORCEMENTS_TO_PROMOTE
            {
                let frame_id =
                    promote_semantic_candidate(engine, &candidate_id, &merged, None, true, now)?;
                route.promoted_frame_id = Some(frame_id);
            } else {
                route.candidate_meta = Some(merged);
            }
        }
        RouteDecision::Attach { frame_id, .. } => {
            if !is_work_frame_id(&frame_id) {
                route.completed_steps =
                    complete_steps(engine, &frame_id, &extraction.completed_step_ids, now);
                if !extraction.steps.is_empty() && !engine.steps().any(|s| s.frame_id == frame_id) {
                    add_plan_steps(engine, &frame_id, &extraction.steps, now)?;
                }
                if extraction.speech_act == SpeechAct::CompleteActive
                    && extraction.confidence >= PROMOTE_CONFIDENCE
                {
                    engine.complete_frame(&frame_id, now)?;
                    route.completed_frame = Some(frame_id);
                }
            }
        }
    }
    Ok(Some(route))
}

/// Promotes `candidate_id` into a frame with a semantic id, the synthesized goal as its
/// summary (never the raw evidence text) and the proposed steps as a precedence chain.
fn promote_semantic_candidate(
    engine: &mut FocusEngine,
    candidate_id: &CandidateId,
    meta: &CandidateMeta,
    frame_id: Option<FrameId>,
    push: bool,
    now: FocusTimestamp,
) -> Result<FrameId, FocusError> {
    let title = engine
        .candidates()
        .find(|c| &c.id == candidate_id)
        .map(|c| c.provisional_title.clone())
        .ok_or_else(|| FocusError::CandidateNotFound(candidate_id.clone()))?;
    let frame_id = frame_id
        .unwrap_or_else(|| generated_frame_id(engine, &format!("{SEMANTIC_FRAME_PREFIX}{title}")));
    engine.promote_candidate(candidate_id, Some(frame_id.clone()), push, now)?;
    set_frame_summary(engine, &frame_id, &meta.goal_summary)?;
    if !meta.steps.is_empty() {
        add_plan_steps(engine, &frame_id, &meta.steps, now)?;
    }
    Ok(frame_id)
}

fn set_frame_summary(
    engine: &mut FocusEngine,
    frame_id: &FrameId,
    summary: &str,
) -> Result<(), FocusError> {
    let mut snap = engine.export_snapshot();
    if let Some(frame) = snap.frames.iter_mut().find(|f| &f.id == frame_id) {
        summary.clone_into(&mut frame.summary);
        frame.recent_turns.clear();
    }
    *engine = FocusEngine::from_snapshot(snap)?;
    Ok(())
}

/// Adds `steps` to `frame_id` in order, each blocked by the one before it.
fn add_plan_steps(
    engine: &mut FocusEngine,
    frame_id: &FrameId,
    steps: &[String],
    now: FocusTimestamp,
) -> Result<(), FocusError> {
    let mut previous: Option<StepId> = None;
    for title in steps.iter().take(MAX_STEPS) {
        let id = next_generated_step_id(engine, frame_id);
        engine.add_step(FocusStep::new(
            id.clone(),
            frame_id.clone(),
            title.as_str(),
            now,
        ))?;
        if let Some(prev) = previous.replace(id.clone()) {
            engine.add_edge(FocusEdge::precedence_steps(prev, id), now)?;
        }
    }
    Ok(())
}

fn complete_steps(
    engine: &mut FocusEngine,
    frame_id: &FrameId,
    ids: &[String],
    now: FocusTimestamp,
) -> usize {
    let mut done = 0;
    for raw in ids {
        let id = StepId::new(raw.as_str());
        let open = engine
            .step(&id)
            .is_some_and(|s| &s.frame_id == frame_id && !s.status.is_satisfied());
        if open
            && engine
                .update_step_status(&id, StepStatus::Done, None, now)
                .is_ok()
        {
            done += 1;
        }
    }
    done
}

/// Structured domain/infrastructure error mapped to HTTP status codes or MCP refusals.
#[derive(Debug)]
pub(crate) enum FocusOpError {
    NotFound(String),
    BadRequest(String),
    Internal(PluginError),
}

impl From<PluginError> for FocusOpError {
    fn from(err: PluginError) -> Self {
        Self::Internal(err)
    }
}

impl From<FocusError> for FocusOpError {
    fn from(err: FocusError) -> Self {
        match err {
            FocusError::FrameNotFound(_)
            | FocusError::StepNotFound(_)
            | FocusError::CandidateNotFound(_) => Self::NotFound(err.to_string()),
            FocusError::DuplicateId(_)
            | FocusError::CycleDetected { .. }
            | FocusError::InvalidEdge(_)
            | FocusError::InvalidConfig(_)
            | FocusError::InvalidInput(_) => Self::BadRequest(err.to_string()),
            FocusError::Storage(msg) => Self::Internal(PluginError::Storage(msg)),
        }
    }
}

#[derive(Debug, Default)]
struct FocusStats {
    routed_turns: AtomicU64,
    signals_scored: AtomicU64,
    task_syncs: AtomicU64,
    abstained_turns: AtomicU64,
    last_route_decision: Mutex<Option<String>>,
    last_abstain_reason: Mutex<Option<String>>,
}

#[derive(Debug)]
struct FocusServiceInner {
    ctx: OnceLock<PluginContext>,
    persistence: OnceLock<FocusPersistence>,
    scope_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    stats: FocusStats,
    extraction: FocusExtraction,
}

/// Shared, cheaply cloneable Focus plugin coordinator used by hooks, MCP tools, and HTTP routes.
#[derive(Clone, Debug)]
pub(crate) struct FocusService {
    inner: Arc<FocusServiceInner>,
}

impl Default for FocusService {
    fn default() -> Self {
        Self::new(FocusExtraction::default())
    }
}

impl FocusService {
    pub(crate) fn new(extraction: FocusExtraction) -> Self {
        Self {
            inner: Arc::new(FocusServiceInner {
                ctx: OnceLock::new(),
                persistence: OnceLock::new(),
                scope_locks: Mutex::new(HashMap::new()),
                stats: FocusStats::default(),
                extraction,
            }),
        }
    }

    /// The extraction mode and its latest abstention, for status DTOs.
    pub(crate) fn extraction_status(&self) -> FocusExtractionStatusView {
        let extraction = &self.inner.extraction;
        let state = extraction.reading_state();
        let mode = extraction.mode_in(state.as_ref());
        let enabled = state.as_ref().is_none_or(|s| s.enabled);
        FocusExtractionStatusView {
            mode,
            enabled,
            configured_mode: state.as_ref().map(|s| s.configured),
            label: if enabled { mode.label() } else { "Off" }.to_owned(),
            hint: state
                .filter(|s| s.enabled && s.configured.extraction_mode() != mode)
                .and_then(|s| s.hint),
            perceive_ready: extraction.perceive.as_ref().is_some_and(|p| p.is_ready()),
            structured_configured: extraction.structured.is_some(),
            abstained_turns: self.inner.stats.abstained_turns.load(Ordering::Relaxed),
            last_abstain_reason: self
                .inner
                .stats
                .last_abstain_reason
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        }
    }

    /// Reads the owner's saved choices.
    pub(crate) async fn load_reading(&self) {
        if let Some(switch) = &self.inner.extraction.switch {
            switch.load().await;
        }
    }

    /// Whether Focus is on (always, on a host without a switch).
    pub(crate) fn enabled(&self) -> bool {
        self.inner
            .extraction
            .reading_state()
            .is_none_or(|s| s.enabled)
    }

    /// Whether Focus is on, with what is in effect now; none without a switch.
    pub(crate) fn reading_config(&self) -> Option<crate::dto::FocusConfigView> {
        self.inner.extraction.switch.as_ref()?;
        Some(crate::dto::FocusConfigView {
            enabled: self.enabled(),
            status: self.extraction_status(),
        })
    }

    /// Turns Focus on or off.
    pub(crate) async fn set_enabled(
        &self,
        update: crate::dto::FocusConfigUpdate,
    ) -> Result<crate::dto::FocusConfigView, FocusOpError> {
        let switch =
            self.inner.extraction.switch.as_ref().ok_or_else(|| {
                FocusOpError::NotFound("Focus can't be turned off here".to_owned())
            })?;
        switch
            .set_enabled(update.enabled)
            .await
            .map_err(FocusOpError::BadRequest)?;
        Ok(crate::dto::FocusConfigView {
            enabled: self.enabled(),
            status: self.extraction_status(),
        })
    }

    fn record_abstain(&self, reason: &str) {
        self.inner
            .stats
            .abstained_turns
            .fetch_add(1, Ordering::Relaxed);
        *self
            .inner
            .stats
            .last_abstain_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reason.to_owned());
        *self
            .inner
            .stats
            .last_route_decision
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some("abstain".to_owned());
    }

    /// Loads `scope` and runs the hygiene sweep on it, saving and logging when it removed
    /// anything; also drops metadata of candidates that are gone. Callers hold the scope lock.
    async fn load_clean(
        &self,
        room: RoomId,
        scope: &ScopeId,
        now: FocusTimestamp,
    ) -> Result<
        (
            FocusEngine,
            HashMap<String, CandidateMeta>,
            FocusSweepReport,
        ),
        PluginError,
    > {
        let persistence = self.persistence()?;
        let mut engine = persistence.load_engine(scope).await?;
        let stored = persistence.candidate_meta(scope).await?;
        let report = sweep_engine(&mut engine, &stored, now)
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        let mut task_statuses = HashMap::new();
        let mut room_to_task = HashMap::new();
        if let Ok(ctx) = self.context()
            && let Ok(reader) = ctx.task_reader()
        {
            if let Ok(room_reader) = ctx.room_reader()
                && let Ok(rooms) = room_reader.list_rooms().await
            {
                for r in rooms {
                    if let Some(tid) = r.task {
                        room_to_task.insert(r.id, tid);
                    }
                }
            }
            let stack_task_ids: BTreeSet<i64> = engine
                .focus_stack()
                .iter()
                .filter_map(|fid| work_task_id_from_frame(fid, &room_to_task))
                .collect();
            for id in stack_task_ids {
                if let Some(summary) = reader.get_task(TaskId::new(id)).await? {
                    task_statuses.insert(summary.id, summary.status);
                }
            }
        }
        let pruned = prune_terminal_focus_stack(&mut engine, &task_statuses, &room_to_task, now)
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        if report.changed() || !pruned.is_empty() {
            persistence
                .save_engine(Some(room), &engine, now.as_secs())
                .await?;
            let summary = if pruned.is_empty() {
                "Swept stale focus candidates and placeholder frames"
            } else {
                "Swept stale focus entries and pruned terminal tasks from focus stack"
            };
            persistence
                .append_event(
                    scope,
                    "swept",
                    summary,
                    &json!({
                        "sweep": report,
                        "prunedFrameIds": pruned.iter().map(FrameId::as_str).collect::<Vec<_>>(),
                    }),
                    now.as_secs(),
                )
                .await?;
        }
        let keep: BTreeSet<String> = engine
            .candidates()
            .map(|c| c.id.as_str().to_owned())
            .collect();
        if stored.keys().any(|id| !keep.contains(id)) {
            persistence
                .prune_candidate_meta(scope, &stored, &keep)
                .await?;
        }
        let meta = stored
            .into_iter()
            .filter(|(id, _)| keep.contains(id))
            .collect();
        Ok((engine, meta, report))
    }

    async fn state_view(
        &self,
        room: RoomId,
        engine: &FocusEngine,
        meta: &HashMap<String, CandidateMeta>,
        now: FocusTimestamp,
    ) -> Result<FocusRoomStateResponse, FocusOpError> {
        let persistence = self.persistence()?;
        let signals = persistence
            .recent_signals(&room_scope(room), RECENT_SIGNALS_LIMIT)
            .await?;
        let room_to_task = self.room_to_task_map().await;
        build_room_state_view(
            room.get(),
            engine,
            meta,
            signals,
            self.extraction_status(),
            &room_to_task,
            now,
        )
    }

    async fn room_to_task_map(&self) -> HashMap<RoomId, TaskId> {
        let mut map = HashMap::new();
        if let Ok(ctx) = self.context()
            && let Ok(reader) = ctx.room_reader()
            && let Ok(rooms) = reader.list_rooms().await
        {
            for r in rooms {
                if let Some(tid) = r.task {
                    map.insert(r.id, tid);
                }
            }
        }
        map
    }

    /// Runs the hygiene sweep on `room` now and returns what it removed with the new state.
    pub(crate) async fn sweep_room(
        &self,
        room: RoomId,
    ) -> Result<FocusSweepResponse, FocusOpError> {
        let scope = room_scope(room);
        let lock = self.scope_lock(&scope);
        let _guard = lock.lock().await;
        let now = now_focus_ts();
        let (engine, meta, report) = self.load_clean(room, &scope, now).await?;
        if report.changed() {
            self.publish_event(
                "stack_updated",
                json!({
                    "roomId": room.get(),
                    "scopeId": scope.as_str(),
                    "reason": "swept",
                    "activeFrameId": engine.active_frame().map(|f| f.id.as_str()),
                    "stackDepth": engine.focus_stack().len(),
                    "frameCount": engine.frames().count(),
                    "candidateCount": engine.candidates().count(),
                }),
            );
        }
        let state = self.state_view(room, &engine, &meta, now).await?;
        Ok(FocusSweepResponse { report, state })
    }

    async fn extraction_input(
        &self,
        room: RoomId,
        engine: &FocusEngine,
        recent: &[TurnMessageSummary],
        turn_text: String,
    ) -> ExtractionInput {
        let recent_assistant_summary = recent
            .iter()
            .rev()
            .find(|m| m.author == "assistant")
            .map(|m| truncate_chars(m.text.trim(), EXTRACTION_REPLY_CHARS))
            .filter(|s| !s.is_empty());
        let mut steps: BTreeMap<String, Vec<StepBrief>> = BTreeMap::new();
        for step in engine.steps() {
            steps
                .entry(step.frame_id.as_str().to_owned())
                .or_default()
                .push(StepBrief {
                    id: step.id.as_str().to_owned(),
                    title: step.title.clone(),
                    status: step.status.as_str().to_owned(),
                });
        }
        let frames: Vec<FocusFrame> = engine.frames().cloned().collect();
        let (active_frame, suspended_frames) = frame_briefs(
            &frames,
            engine.focus_stack(),
            &steps,
            EXTRACTION_SUSPENDED_FRAMES,
        );
        let room_open_tasks = match self.room_open_tasks(room).await {
            Ok(tasks) => tasks,
            Err(err) => {
                tracing::debug!(%err, "focus could not list the room's open tasks");
                Vec::new()
            }
        };
        ExtractionInput {
            turn_text,
            recent_assistant_summary,
            active_frame,
            suspended_frames,
            room_open_tasks,
        }
    }

    async fn room_open_tasks(&self, room: RoomId) -> Result<Vec<TaskBrief>, PluginError> {
        let ctx = self.context()?;
        let tasks = ctx.task_reader()?;
        let open =
            |t: &TaskSummary| !matches!(t.status, CoreTaskStatus::Done | CoreTaskStatus::Canceled);
        let brief = |t: TaskSummary| TaskBrief {
            key: t.id.key(),
            title: t.title,
            status: t.status.as_str().to_owned(),
        };
        let mut out = Vec::new();
        if let Some(linked) = ctx
            .room_reader()?
            .get_room(room)
            .await?
            .and_then(|r| r.task)
            && let Some(task) = tasks.get_task(linked).await?
            && open(&task)
        {
            out.push(brief(task));
        }
        if room == RoomId::MAIN {
            for task in tasks.list_open_tasks(8).await? {
                let key = task.id.key();
                if !out.iter().any(|t| t.key == key) {
                    out.push(brief(task));
                }
            }
        }
        Ok(out)
    }

    /// Binds kernel handles after verifying every declared capability is available.
    pub(crate) fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = ctx.plugin_store()?.clone();
        let _ = ctx.task_reader()?;
        let _ = ctx.room_reader()?;
        let _ = ctx.turn_reader()?;
        let _ = ctx.event_publisher()?;

        drop(self.inner.persistence.set(FocusPersistence::new(store)));
        drop(self.inner.ctx.set(ctx.clone()));
        Ok(())
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if self.inner.ctx.get().is_none() || self.inner.persistence.get().is_none() {
            return PluginHealth::degraded("focus plugin is awaiting kernel initialization");
        }
        let routed = self.inner.stats.routed_turns.load(Ordering::Relaxed);
        let signals = self.inner.stats.signals_scored.load(Ordering::Relaxed);
        let tasks = self.inner.stats.task_syncs.load(Ordering::Relaxed);
        let mut h = PluginHealth::healthy();
        h.message = Some(format!(
            "Focus engine ready (turns={routed}, signals={signals}, tasks={tasks})"
        ));
        h
    }

    fn context(&self) -> Result<&PluginContext, PluginError> {
        self.inner
            .ctx
            .get()
            .ok_or_else(|| PluginError::Internal("focus plugin is not initialized".to_owned()))
    }

    fn persistence(&self) -> Result<&FocusPersistence, PluginError> {
        self.inner
            .persistence
            .get()
            .ok_or_else(|| PluginError::Internal("focus persistence is not initialized".to_owned()))
    }

    fn scope_lock(&self, scope: &ScopeId) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .inner
            .scope_locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(
            guard
                .entry(scope.as_str().to_owned())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    fn publish_event(&self, topic: &str, payload: Value) {
        if let Ok(ctx) = self.context()
            && let Ok(publisher) = ctx.event_publisher()
            && let Err(err) = publisher.publish(topic, payload)
        {
            tracing::warn!(%err, topic, "focus plugin failed to publish event");
        }
    }

    /// Reads the complete Focus Stack + DAG state for `room` (after the hygiene sweep).
    pub(crate) async fn room_state(
        &self,
        room: RoomId,
    ) -> Result<FocusRoomStateResponse, FocusOpError> {
        let scope = room_scope(room);
        let lock = self.scope_lock(&scope);
        let _guard = lock.lock().await;
        let now = now_focus_ts();
        let (engine, meta, _) = self.load_clean(room, &scope, now).await?;
        self.state_view(room, &engine, &meta, now).await
    }

    /// Aggregates cross-room scopes, task frontiers, and runtime metrics.
    pub(crate) async fn summary(&self) -> Result<FocusSummaryResponse, FocusOpError> {
        let Some(persistence) = self.inner.persistence.get() else {
            return Ok(empty_summary_response(self.extraction_status()));
        };

        let records = persistence.list_all_snapshots().await?;
        let room_to_task = self.room_to_task_map().await;
        let mut scopes = Vec::with_capacity(records.len());
        let mut task_frontiers = Vec::new();
        let mut total_frames = 0_usize;
        let mut active_frames = 0_usize;
        let mut total_candidates = 0_usize;

        for record in records {
            let snap = record.engine.export_snapshot();
            let active = record.engine.active_frame();
            if active.is_some() {
                active_frames += 1;
            }
            total_frames += snap.frames.len();
            total_candidates += snap.candidates.len();
            scopes.push(FocusScopeSummary {
                scope_id: snap.scope.as_str().to_owned(),
                room_id: record.room_id,
                active_frame_id: active.map(|f| f.id.as_str().to_owned()),
                active_frame_title: active.map(|f| f.title.clone()),
                frame_count: snap.frames.len(),
                candidate_count: snap.candidates.len(),
                updated_at: record.updated_at_secs,
            });

            if let Some(room_id) = record.room_id {
                let progress = record.engine.progress_rollup().unwrap_or_default();
                let active_id = active.map(|f| &f.id);
                for frame in record.engine.frames() {
                    if let Some(task_id) = work_task_id_from_frame(&frame.id, &room_to_task) {
                        let p = progress.get(&frame.id);
                        task_frontiers.push(FocusTaskFrontier {
                            task_id,
                            room_id,
                            frame_id: frame.id.as_str().to_owned(),
                            title: frame.title.clone(),
                            status: frame.status.as_str().to_owned(),
                            is_active_on_stack: active_id == Some(&frame.id),
                            progress: p.map_or(0.0, |fp| fp.progress),
                            ready_step_count: p.map_or(0, |fp| fp.ready_step_count),
                            blocked_step_count: p.map_or(0, |fp| fp.blocked_step_count),
                        });
                    }
                }
            }
        }

        let last_route_decision = self
            .inner
            .stats
            .last_route_decision
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();

        Ok(FocusSummaryResponse {
            initialized: true,
            scopes,
            task_frontiers,
            total_frames,
            active_frames,
            total_candidates,
            routed_turns: self.inner.stats.routed_turns.load(Ordering::Relaxed),
            signals_scored: self.inner.stats.signals_scored.load(Ordering::Relaxed),
            task_syncs: self.inner.stats.task_syncs.load(Ordering::Relaxed),
            last_route_decision,
            extraction: self.extraction_status(),
        })
    }

    /// Executes a frame or stack action (`create`, `activate`, `suspend`, `complete`, `archive`,
    /// `pop`, `promote_candidate`, `dismiss_candidate`) and emits `stack_updated`.
    pub(crate) async fn apply_frame_action(
        &self,
        req: FocusFrameActionRequest,
    ) -> Result<FocusRoomStateResponse, FocusOpError> {
        let room = RoomId::new(req.room_id.unwrap_or(1));
        let scope = room_scope(room);
        let lock = self.scope_lock(&scope);
        let _guard = lock.lock().await;

        let now = now_focus_ts();
        let (mut engine, meta, _) = self.load_clean(room, &scope, now).await?;
        let (action, audit_summary) = apply_frame_mutation(&mut engine, &scope, req, &meta, now)?;

        self.save_and_broadcast(room, &engine, &action, &audit_summary, now)
            .await?;
        self.state_view(room, &engine, &meta, now).await
    }

    /// Adds or updates a `FocusStep` inside a room's Focus DAG and emits `stack_updated`.
    pub(crate) async fn apply_step_mutation(
        &self,
        req: FocusStepMutationRequest,
    ) -> Result<FocusRoomStateResponse, FocusOpError> {
        let room = RoomId::new(req.room_id.unwrap_or(1));
        let scope = room_scope(room);
        let lock = self.scope_lock(&scope);
        let _guard = lock.lock().await;

        let now = now_focus_ts();
        let (mut engine, meta, _) = self.load_clean(room, &scope, now).await?;
        let (action, audit_summary) = apply_step_change(&mut engine, &req, now)?;

        self.save_and_broadcast(
            room,
            &engine,
            &format!("step_{action}"),
            &audit_summary,
            now,
        )
        .await?;
        self.state_view(room, &engine, &meta, now).await
    }

    /// Validates and inserts a `Precedence` or `Dominance` edge into the Focus DAG.
    pub(crate) async fn add_edge(
        &self,
        req: FocusEdgeCreateRequest,
    ) -> Result<FocusRoomStateResponse, FocusOpError> {
        let room = RoomId::new(req.room_id.unwrap_or(1));
        let scope = room_scope(room);
        let lock = self.scope_lock(&scope);
        let _guard = lock.lock().await;

        let now = now_focus_ts();
        let (mut engine, meta, _) = self.load_clean(room, &scope, now).await?;
        let edge = build_focus_edge(&req)?;
        let summary = format!("Linked {} {} -> {}", edge.kind, edge.from, edge.to);
        engine.add_edge(edge, now)?;

        self.save_and_broadcast(room, &engine, "edge_added", &summary, now)
            .await?;
        self.state_view(room, &engine, &meta, now).await
    }

    /// `before_turn_context`: packs Focus stack & DAG context within budget using `opensecond_focus` MCKP.
    pub(crate) async fn before_turn_context(
        &self,
        input: &TurnContextInput,
    ) -> Result<Vec<ContextFrame>, PluginError> {
        // Automated wake event batches expect their prompt to start with "Event:" for clean
        // batch framing; avoid prepending conversational Focus blocks onto wake-event turns.
        if !self.enabled()
            || input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
            || input.prompt_preview.trim_start().starts_with("Event:")
        {
            return Ok(Vec::new());
        }

        let persistence = self.persistence()?;
        let scope = room_scope(input.room);
        let lock = self.scope_lock(&scope);
        let _guard = lock.lock().await;
        let engine = persistence.load_engine(&scope).await?;

        if engine.frames().next().is_none() {
            return Ok(Vec::new());
        }

        let configured_budget = persistence
            .default_token_budget()
            .await
            .unwrap_or(DEFAULT_MAX_CONTEXT_TOKENS);
        let caller_budget =
            usize::try_from(input.remaining_token_budget).unwrap_or(configured_budget);
        let budget = caller_budget.min(configured_budget);
        if budget < MIN_CONTEXT_BUDGET {
            return Ok(Vec::new());
        }

        let content = render_turn_context(&engine, budget, now_focus_ts())?;
        if content.trim().is_empty() {
            return Ok(Vec::new());
        }

        let estimated = u32::try_from(estimate_tokens(&content).max(1))
            .unwrap_or(u32::MAX)
            .min(input.remaining_token_budget);
        if estimated == 0 {
            return Ok(Vec::new());
        }

        Ok(vec![ContextFrame {
            id: format!("focus-room-{}", input.room.get()),
            source_plugin: Cow::Borrowed(FOCUS_PLUGIN_ID),
            priority: 200,
            estimated_tokens: estimated,
            content,
            ttl_turns: 1,
        }])
    }

    /// `after_turn`: reads the owner's turn through the semantic tiers (Perceive, structured
    /// extractor, abstain); a validated reading is routed by `opensecond_focus` Sticky-CRP, the
    /// snapshot persisted and a `PluginEvent` (`stack_updated` | `candidate_created` |
    /// `abstained`) emitted. Abstentions never change Focus state.
    pub(crate) async fn after_turn(&self, event: &TurnCompletedEvent) -> Result<(), PluginError> {
        if matches!(event.outcome, TurnOutcome::Stopped | TurnOutcome::Failed) {
            return Ok(());
        }
        if !self.enabled() {
            return Ok(());
        }
        if self.inner.extraction.mode() == ExtractionMode::ManualAndTasksOnly {
            self.record_abstain("no semantic extractor configured");
            return Ok(());
        }

        let ctx = self.context()?;
        let persistence = self.persistence()?;
        let recent = ctx.turn_reader()?.recent_messages(event.room, 12).await?;
        let Some(text) = extract_turn_prompt_text(&recent, event) else {
            return Ok(());
        };
        if text.starts_with("Event:") {
            return Ok(());
        }

        let scope = room_scope(event.room);
        let ts = to_focus_ts(event.completed_at);
        // What the extractor reads is taken under the lock; the lock is not held while a
        // model answers.
        let (input, frames) = {
            let lock = self.scope_lock(&scope);
            let _guard = lock.lock().await;
            let (engine, _, _) = self.load_clean(event.room, &scope, ts).await?;
            let input = self
                .extraction_input(event.room, &engine, &recent, text.clone())
                .await;
            (input, engine.frames().cloned().collect::<Vec<_>>())
        };

        let outcome = self
            .inner
            .extraction
            .read_turn(event.room, event.prompt_message_id, &input, &frames)
            .await;
        let (mode, extraction) = match outcome {
            ExtractionOutcome::Route { mode, extraction } => (mode, extraction),
            ExtractionOutcome::Abstain { mode, reason } => {
                return self.log_abstain(event, &scope, mode, &reason, ts).await;
            }
        };

        let lock = self.scope_lock(&scope);
        let _guard = lock.lock().await;
        let (mut engine, mut meta, _) = self.load_clean(event.room, &scope, ts).await?;
        let turn = TurnRecord::new(
            format!("msg-{}", event.prompt_message_id.get()),
            scope.clone(),
            text,
            ts,
        );
        let Some(route) = route_semantic_turn(&mut engine, turn, &extraction, &meta, ts)
            .map_err(|err| PluginError::HookFailed(err.to_string()))?
        else {
            self.record_abstain("the reading did not route to a frame or a new workstream");
            return Ok(());
        };

        if let Some(candidate) = &route.candidate_meta {
            persistence
                .put_candidate_meta(&scope, candidate, ts.as_secs())
                .await?;
            meta.insert(candidate.candidate_id.clone(), candidate.clone());
        }
        sweep_engine(&mut engine, &meta, ts)
            .map_err(|err| PluginError::HookFailed(err.to_string()))?;
        let keep: BTreeSet<String> = engine
            .candidates()
            .map(|c| c.id.as_str().to_owned())
            .collect();
        persistence
            .prune_candidate_meta(&scope, &meta, &keep)
            .await?;

        let (topic, decision_label, mut payload) =
            route_outcome_details(&engine, event.room, &scope, &route.receipt.decision);
        enrich_route_payload(&mut payload, mode, &extraction, &route);
        let (topic, decision_label) = if route.promoted_frame_id.is_some() {
            ("stack_updated", "candidate_promoted")
        } else {
            (topic, decision_label)
        };
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("decision".to_owned(), json!(decision_label));
        }

        persistence
            .save_engine(Some(event.room), &engine, ts.as_secs())
            .await?;
        persistence
            .append_event(
                &scope,
                topic,
                &format!("Routed turn {} -> {decision_label}", route.receipt.turn_id),
                &payload,
                ts.as_secs(),
            )
            .await?;

        self.record_route(decision_label);
        self.publish_event(topic, payload);
        Ok(())
    }

    fn record_route(&self, decision_label: &str) {
        self.inner
            .stats
            .routed_turns
            .fetch_add(1, Ordering::Relaxed);
        *self
            .inner
            .stats
            .last_route_decision
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(decision_label.to_owned());
    }

    async fn log_abstain(
        &self,
        event: &TurnCompletedEvent,
        scope: &ScopeId,
        mode: ExtractionMode,
        reason: &str,
        ts: FocusTimestamp,
    ) -> Result<(), PluginError> {
        self.record_abstain(reason);
        let payload = json!({
            "roomId": event.room.get(),
            "scopeId": scope.as_str(),
            "decision": "abstain",
            "mode": mode,
            "reason": reason,
        });
        self.persistence()?
            .append_event(
                scope,
                "abstained",
                &format!(
                    "Abstained on msg-{}: {reason}",
                    event.prompt_message_id.get()
                ),
                &payload,
                ts.as_secs(),
            )
            .await?;
        self.publish_event("abstained", payload);
        Ok(())
    }

    /// `on_task_event`: grounds Focus in task plans. The task's thread rooms and the room its
    /// work belongs to (its project's room, [`task_sync_rooms`]) get a task frame whose steps
    /// mirror the plan (created once the plan has steps, so no empty placeholders); the main
    /// room only keeps a task frame it already holds up to date.
    pub(crate) async fn on_task_event(
        &self,
        event: &TaskLifecycleEvent,
    ) -> Result<(), PluginError> {
        let ctx = self.context()?;
        let persistence = self.persistence()?;

        let task_summary = ctx.task_reader()?.get_task(event.task_id).await?;
        let parent_summary = match task_summary.as_ref().and_then(|t| t.parent) {
            Some(parent_id) => ctx.task_reader()?.get_task(parent_id).await?,
            None => None,
        };
        let plan = ctx.task_reader()?.task_plan(event.task_id).await?;
        let rooms = ctx.room_reader()?.list_rooms().await?;
        let room_to_task: HashMap<RoomId, TaskId> = rooms
            .iter()
            .filter_map(|r| r.task.map(|tid| (r.id, tid)))
            .collect();
        let thread_room = primary_thread_room(&rooms, event.task_id);
        let parent_thread_room = parent_summary
            .as_ref()
            .and_then(|parent| primary_thread_room(&rooms, parent.id));
        let frame_id = work_frame_id(thread_room, event.task_id.get());
        let legacy_frame_id = task_frame_id(event.task_id.get());
        let project = task_summary
            .as_ref()
            .and_then(|t| t.project)
            .or_else(|| parent_summary.as_ref().and_then(|t| t.project));
        let target_rooms = task_sync_rooms(&rooms, event.task_id, project);

        let ts = to_focus_ts(event.occurred_at);
        for room in target_rooms {
            let scope = room_scope(room);
            let lock = self.scope_lock(&scope);
            let _guard = lock.lock().await;
            let (mut engine, _, _) = self.load_clean(room, &scope, ts).await?;
            let linked = room != RoomId::MAIN
                || rooms
                    .iter()
                    .any(|r| r.id == RoomId::MAIN && r.task == Some(event.task_id));
            let has_frame =
                engine.frame(&frame_id).is_some() || engine.frame(&legacy_frame_id).is_some();
            if !has_frame && (!linked || plan.is_empty()) {
                continue;
            }
            let payload = sync_task_into_engine(
                &mut engine,
                room,
                &scope,
                event,
                task_summary.as_ref(),
                parent_summary.as_ref(),
                thread_room,
                parent_thread_room,
                &room_to_task,
                &plan,
            )?;
            persistence
                .save_engine(Some(room), &engine, ts.as_secs())
                .await?;
            persistence
                .append_event(
                    &scope,
                    "task_synced",
                    &format!("Synced task {}", event.task_id.key()),
                    &payload,
                    ts.as_secs(),
                )
                .await?;
            self.publish_event("stack_updated", payload);
        }

        self.inner.stats.task_syncs.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// `on_signal_event`: scores an inbound normalized signal against the active Focus stack
    /// without mutating the stack or failing when a room has no Focus frames.
    pub(crate) async fn on_signal_event(&self, event: &SignalEvent) -> Result<(), PluginError> {
        let persistence = self.persistence()?;
        let room = event.room.unwrap_or(RoomId::MAIN);
        let scope = room_scope(room);
        let lock = self.scope_lock(&scope);
        let _guard = lock.lock().await;
        let engine = persistence.load_engine(&scope).await?;

        let ts = to_focus_ts(event.timestamp);
        let (top_frame_id, top_affinity) = score_signal_against_engine(&engine, &scope, event, ts);

        persistence
            .record_signal(
                &scope,
                event,
                top_frame_id.as_deref(),
                top_affinity,
                ts.as_secs(),
            )
            .await?;
        self.inner
            .stats
            .signals_scored
            .fetch_add(1, Ordering::Relaxed);

        if top_affinity >= 0.35
            || matches!(
                event.urgency,
                opensecond_plugin_sdk::SignalUrgency::High
                    | opensecond_plugin_sdk::SignalUrgency::Critical
            )
        {
            self.publish_event(
                "signal_scored",
                json!({
                    "roomId": room.get(),
                    "scopeId": scope.as_str(),
                    "signalId": event.id,
                    "source": event.source,
                    "urgency": event.urgency,
                    "topFrameId": top_frame_id,
                    "topAffinity": top_affinity,
                }),
            );
        }
        Ok(())
    }

    async fn save_and_broadcast(
        &self,
        room: RoomId,
        engine: &FocusEngine,
        reason: &str,
        summary: &str,
        now: FocusTimestamp,
    ) -> Result<(), PluginError> {
        let persistence = self.persistence()?;
        let scope = room_scope(room);
        persistence
            .save_engine(Some(room), engine, now.as_secs())
            .await?;
        let payload = json!({
            "roomId": room.get(),
            "scopeId": scope.as_str(),
            "reason": reason,
            "activeFrameId": engine.active_frame().map(|f| f.id.as_str()),
            "stackDepth": engine.focus_stack().len(),
            "frameCount": engine.frames().count(),
            "candidateCount": engine.candidates().count(),
        });
        persistence
            .append_event(&scope, "stack_updated", summary, &payload, now.as_secs())
            .await?;
        self.publish_event("stack_updated", payload);
        Ok(())
    }
}

fn enrich_route_payload(
    payload: &mut Value,
    mode: ExtractionMode,
    extraction: &TurnExtraction,
    route: &SemanticRoute,
) {
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("mode".to_owned(), json!(mode));
        obj.insert("speechAct".to_owned(), json!(extraction.speech_act));
        obj.insert("confidence".to_owned(), json!(extraction.confidence));
        obj.insert(
            "promotedFrameId".to_owned(),
            json!(route.promoted_frame_id.as_ref().map(FrameId::as_str)),
        );
        obj.insert("completedSteps".to_owned(), json!(route.completed_steps));
        obj.insert("gate".to_owned(), route.gate.clone());
        obj.insert(
            "completedFrameId".to_owned(),
            json!(route.completed_frame.as_ref().map(FrameId::as_str)),
        );
    }
}

fn empty_summary_response(extraction: FocusExtractionStatusView) -> FocusSummaryResponse {
    FocusSummaryResponse {
        initialized: false,
        scopes: Vec::new(),
        task_frontiers: Vec::new(),
        total_frames: 0,
        active_frames: 0,
        total_candidates: 0,
        routed_turns: 0,
        signals_scored: 0,
        task_syncs: 0,
        last_route_decision: None,
        extraction,
    }
}

fn apply_frame_mutation(
    engine: &mut FocusEngine,
    scope: &ScopeId,
    req: FocusFrameActionRequest,
    meta: &HashMap<String, CandidateMeta>,
    now: FocusTimestamp,
) -> Result<(String, String), FocusOpError> {
    let action = req.action.trim().to_ascii_lowercase();
    let push_flag = req.push.unwrap_or(true);

    let audit_summary = match action.as_str() {
        "create" => create_frame_in_engine(engine, scope, req, push_flag, now)?,
        "activate" | "push" | "resume" => {
            let frame_id = required_frame_id(req.frame_id.as_deref())?;
            engine.push_focus(&frame_id, now)?;
            format!("Activated focus frame {}", frame_id.as_str())
        }
        "suspend" => {
            let frame_id = required_frame_id(req.frame_id.as_deref())?;
            engine.suspend_frame(&frame_id, now)?;
            format!("Suspended focus frame {}", frame_id.as_str())
        }
        "complete" => {
            let frame_id = required_frame_id(req.frame_id.as_deref())?;
            engine.complete_frame(&frame_id, now)?;
            format!("Completed focus frame {}", frame_id.as_str())
        }
        "archive" => {
            let frame_id = required_frame_id(req.frame_id.as_deref())?;
            engine.archive_frame(&frame_id, now)?;
            format!("Archived focus frame {}", frame_id.as_str())
        }
        "pop" => {
            let target = parse_pop_target(req.target_status.as_deref().unwrap_or("completed"))?;
            let (popped, resumed) = engine.pop_focus(target, now)?;
            format!(
                "Popped focus frame {} ({target}); resumed={}",
                popped.as_str(),
                resumed.as_ref().map_or("none", FrameId::as_str)
            )
        }
        "promote_candidate" => {
            let cand_id = required_candidate_id(req.candidate_id.as_deref())?;
            let target_frame_id = req
                .frame_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(FrameId::new);
            let candidate_meta =
                meta.get(cand_id.as_str())
                    .cloned()
                    .unwrap_or_else(|| CandidateMeta {
                        candidate_id: cand_id.as_str().to_owned(),
                        confidence: 0.0,
                        goal_summary: String::new(),
                        steps: Vec::new(),
                    });
            let frame_id = promote_semantic_candidate(
                engine,
                &cand_id,
                &candidate_meta,
                target_frame_id,
                push_flag,
                now,
            )?;
            format!(
                "Promoted candidate {} into frame {}",
                cand_id.as_str(),
                frame_id.as_str()
            )
        }
        "dismiss_candidate" => {
            let cand_id = required_candidate_id(req.candidate_id.as_deref())?;
            engine.dismiss_candidate(&cand_id)?;
            format!("Dismissed candidate {}", cand_id.as_str())
        }
        other => {
            return Err(FocusOpError::BadRequest(format!(
                "unsupported frame action '{other}'"
            )));
        }
    };
    Ok((action, audit_summary))
}

fn create_frame_in_engine(
    engine: &mut FocusEngine,
    scope: &ScopeId,
    req: FocusFrameActionRequest,
    push_flag: bool,
    now: FocusTimestamp,
) -> Result<String, FocusOpError> {
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| FocusOpError::BadRequest("create requires a non-empty title".to_owned()))?;
    let frame_id = req
        .frame_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| generated_frame_id(engine, title), FrameId::new);
    let mut frame = FocusFrame::new(frame_id.clone(), scope.clone(), title, now);
    if let Some(summary) = req.summary.as_deref().map(str::trim)
        && !summary.is_empty()
    {
        frame = frame.with_summary(summary);
    }
    if req.pinned.unwrap_or(false) {
        frame = frame.with_pinned(true);
    }
    if let Some(keywords) = req.keywords {
        frame = frame.with_keywords(keywords);
    }
    if let Some(constraints) = req.constraints {
        frame = frame.with_constraints(constraints);
    }
    engine.create_frame(frame, push_flag)?;
    Ok(format!(
        "Created focus frame {} ({title})",
        frame_id.as_str()
    ))
}

fn parse_pop_target(raw: &str) -> Result<FocusStatus, FocusOpError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "completed" => Ok(FocusStatus::Completed),
        "suspended" => Ok(FocusStatus::Suspended),
        "archived" => Ok(FocusStatus::Archived),
        other => Err(FocusOpError::BadRequest(format!(
            "invalid pop targetStatus '{other}'; expected completed, suspended, or archived"
        ))),
    }
}

fn apply_step_change(
    engine: &mut FocusEngine,
    req: &FocusStepMutationRequest,
    now: FocusTimestamp,
) -> Result<(String, String), FocusOpError> {
    let action = req.action.trim().to_ascii_lowercase();
    let audit_summary = match action.as_str() {
        "add" => {
            let frame_id = required_frame_id(req.frame_id.as_deref())?;
            let title = req
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    FocusOpError::BadRequest("add step requires a non-empty title".to_owned())
                })?;
            let step_id = req
                .step_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or_else(|| next_generated_step_id(engine, &frame_id), StepId::new);
            let mut step = FocusStep::new(step_id.clone(), frame_id.clone(), title, now);
            if let Some(status_raw) = &req.status {
                step = step.with_status(parse_step_status(status_raw)?);
            }
            if let Some(notes) = req.notes.as_deref().map(str::trim)
                && !notes.is_empty()
            {
                step = step.with_notes(notes);
            }
            if let Some(weight) = req.weight {
                if !weight.is_finite() || weight <= 0.0 {
                    return Err(FocusOpError::BadRequest(
                        "step weight must be finite and > 0.0".to_owned(),
                    ));
                }
                step = step.with_weight(weight);
            }
            engine.add_step(step)?;
            format!("Added step {} to {}", step_id.as_str(), frame_id.as_str())
        }
        "update" => {
            let step_id = req
                .step_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(StepId::new)
                .ok_or_else(|| {
                    FocusOpError::BadRequest("update step requires stepId".to_owned())
                })?;
            let existing = engine
                .step(&step_id)
                .cloned()
                .ok_or_else(|| FocusError::StepNotFound(step_id.clone()))?;
            let next_status = match &req.status {
                Some(raw) => parse_step_status(raw)?,
                None => existing.status,
            };
            let notes = req.notes.as_deref().map(str::trim).map(str::to_owned);
            engine.update_step_status(&step_id, next_status, notes, now)?;
            format!("Updated step {} -> {next_status}", step_id.as_str())
        }
        other => {
            return Err(FocusOpError::BadRequest(format!(
                "unsupported step action '{other}'; expected add or update"
            )));
        }
    };
    Ok((action, audit_summary))
}

fn build_focus_edge(req: &FocusEdgeCreateRequest) -> Result<FocusEdge, FocusOpError> {
    let kind = match req.kind.trim().to_ascii_lowercase().as_str() {
        "precedence" => EdgeKind::Precedence,
        "dominance" => EdgeKind::Dominance,
        other => {
            return Err(FocusOpError::BadRequest(format!(
                "invalid edge kind '{other}'; expected precedence or dominance"
            )));
        }
    };
    let default_node_kind = match kind {
        EdgeKind::Dominance => "frame",
        EdgeKind::Precedence => "step",
    };
    let from_ref = parse_node_ref(
        req.from_kind.as_deref().unwrap_or(default_node_kind),
        req.from_id.trim(),
    )?;
    let to_ref = parse_node_ref(
        req.to_kind.as_deref().unwrap_or(default_node_kind),
        req.to_id.trim(),
    )?;

    let mut edge = match kind {
        EdgeKind::Precedence => FocusEdge::precedence(from_ref, to_ref),
        EdgeKind::Dominance => match (from_ref, to_ref) {
            (NodeRef::Frame(parent), NodeRef::Frame(child)) => FocusEdge::dominance(parent, child),
            _ => {
                return Err(FocusOpError::BadRequest(
                    "dominance edges require both fromKind and toKind to be 'frame'".to_owned(),
                ));
            }
        },
    };
    if let Some(weight) = req.weight {
        if !weight.is_finite() || weight <= 0.0 {
            return Err(FocusOpError::BadRequest(
                "edge weight must be finite and > 0.0".to_owned(),
            ));
        }
        edge = edge.with_weight(weight);
    }
    Ok(edge)
}

fn render_turn_context(
    engine: &FocusEngine,
    budget: usize,
    now: FocusTimestamp,
) -> Result<String, PluginError> {
    let packed = engine
        .pack_context(budget, now)
        .map_err(|err| PluginError::HookFailed(err.to_string()))?;

    let mut sections = Vec::new();
    let stack = engine.focus_stack();
    if let Some(active) = engine.active_frame() {
        let return_titles: Vec<&str> = stack
            .iter()
            .rev()
            .skip(1)
            .filter_map(|id| engine.frame(id).map(|f| f.title.as_str()))
            .collect();
        let label = if active.id.as_str().starts_with("thread-") {
            "Active Thread Focus"
        } else {
            "Active Focus"
        };
        if return_titles.is_empty() {
            sections.push(format!("{label}: {} [{}]", active.title, active.id));
        } else {
            sections.push(format!(
                "{label}: {} [{}] | Return stack: {}",
                active.title,
                active.id,
                return_titles.join(" -> ")
            ));
        }
    }
    if !packed.rendered_prompt.trim().is_empty() {
        sections.push(packed.rendered_prompt);
    }

    let candidates: Vec<String> = engine
        .candidates()
        .filter(|c| c.reinforcements >= 2 && c.keywords.len() >= 3)
        .take(2)
        .map(|c| format!("{} (x{})", c.provisional_title, c.reinforcements))
        .collect();
    if !candidates.is_empty() {
        let candidate_line = format!("Drift candidates: {}", candidates.join("; "));
        let with_candidates = if sections.is_empty() {
            candidate_line.clone()
        } else {
            format!("{}\n{}", sections.join("\n"), candidate_line)
        };
        if estimate_tokens(&with_candidates) <= budget {
            sections.push(candidate_line);
        }
    }
    Ok(sections.join("\n"))
}

/// The owner's prompt of the turn; never the assistant's reply or an automated event.
fn extract_turn_prompt_text(
    recent: &[TurnMessageSummary],
    event: &TurnCompletedEvent,
) -> Option<String> {
    recent
        .iter()
        .find(|m| m.id == event.prompt_message_id)
        .filter(|m| m.author == "owner")
        .map(|m| m.text.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}…", &text[..idx]),
        None => text.to_owned(),
    }
}

fn route_outcome_details(
    engine: &FocusEngine,
    room: RoomId,
    scope: &ScopeId,
    decision: &RouteDecision,
) -> (&'static str, &'static str, Value) {
    match decision {
        RouteDecision::Attach {
            frame_id,
            posterior,
            switched_focus,
        } => (
            "stack_updated",
            "attach",
            json!({
                "roomId": room.get(),
                "scopeId": scope.as_str(),
                "decision": "attach",
                "frameId": frame_id.as_str(),
                "posterior": posterior,
                "switchedFocus": switched_focus,
                "activeFrameId": engine.active_frame().map(|f| f.id.as_str()),
                "stackDepth": engine.focus_stack().len(),
            }),
        ),
        RouteDecision::CreateCandidate {
            candidate_id,
            posterior_new,
            reinforcements,
            promoted_frame_id,
        } => {
            let topic = if promoted_frame_id.is_some() {
                "stack_updated"
            } else {
                "candidate_created"
            };
            let label = if promoted_frame_id.is_some() {
                "candidate_promoted"
            } else {
                "create_candidate"
            };
            (
                topic,
                label,
                json!({
                    "roomId": room.get(),
                    "scopeId": scope.as_str(),
                    "decision": label,
                    "candidateId": candidate_id.as_str(),
                    "posteriorNew": posterior_new,
                    "reinforcements": reinforcements,
                    "promotedFrameId": promoted_frame_id.as_ref().map(FrameId::as_str),
                    "activeFrameId": engine.active_frame().map(|f| f.id.as_str()),
                    "stackDepth": engine.focus_stack().len(),
                }),
            )
        }
        RouteDecision::Abstain {
            candidates,
            posterior_new,
            reason,
        } => (
            "abstained",
            "abstain",
            json!({
                "roomId": room.get(),
                "scopeId": scope.as_str(),
                "decision": "abstain",
                "posteriorNew": posterior_new,
                "reason": reason,
                "candidateCount": candidates.len(),
                "activeFrameId": engine.active_frame().map(|f| f.id.as_str()),
            }),
        ),
    }
}

fn thread_frame_id(room: RoomId) -> FrameId {
    FrameId::new(format!("thread-{}", room.get()))
}

fn thread_step_id(room: RoomId, step: u32) -> StepId {
    StepId::new(format!("thread-{}-step-{step}", room.get()))
}

fn task_frame_id(task: i64) -> FrameId {
    FrameId::new(format!("task-{task}"))
}

fn task_step_id(task: i64, step: u32) -> StepId {
    StepId::new(format!("task-{task}-step-{step}"))
}

fn work_frame_id(thread_room: Option<RoomId>, task: i64) -> FrameId {
    thread_room.map_or_else(|| task_frame_id(task), thread_frame_id)
}

fn work_step_id(thread_room: Option<RoomId>, task: i64, step: u32) -> StepId {
    thread_room.map_or_else(|| task_step_id(task, step), |rid| thread_step_id(rid, step))
}

fn primary_thread_room(rooms: &[RoomSummary], task: TaskId) -> Option<RoomId> {
    let matches: Vec<&RoomSummary> = rooms.iter().filter(|r| r.task == Some(task)).collect();
    matches
        .iter()
        .find(|r| !r.archived)
        .or_else(|| matches.first())
        .map(|r| r.id)
}

fn migrate_legacy_frame(
    engine: &mut FocusEngine,
    legacy_id: &FrameId,
    new_id: &FrameId,
) -> Result<(), FocusError> {
    if legacy_id == new_id || engine.frame(legacy_id).is_none() {
        return Ok(());
    }
    let mut snap = engine.export_snapshot();
    let has_new = snap.frames.iter().any(|f| &f.id == new_id);
    if has_new {
        snap.frames.retain(|f| &f.id != legacy_id);
        snap.steps.retain(|s| &s.frame_id != legacy_id);
        snap.stack.retain(|id| id != legacy_id);
        for edge in &mut snap.edges {
            if edge.from == NodeRef::Frame(legacy_id.clone()) {
                edge.from = NodeRef::Frame(new_id.clone());
            }
            if edge.to == NodeRef::Frame(legacy_id.clone()) {
                edge.to = NodeRef::Frame(new_id.clone());
            }
        }
        snap.edges.retain(|e| e.from != e.to);
    } else {
        for frame in &mut snap.frames {
            if &frame.id == legacy_id {
                frame.id = new_id.clone();
            }
        }
        for step in &mut snap.steps {
            if &step.frame_id == legacy_id {
                step.frame_id = new_id.clone();
            }
        }
        for sid in &mut snap.stack {
            if sid == legacy_id {
                *sid = new_id.clone();
            }
        }
        for edge in &mut snap.edges {
            if edge.from == NodeRef::Frame(legacy_id.clone()) {
                edge.from = NodeRef::Frame(new_id.clone());
            }
            if edge.to == NodeRef::Frame(legacy_id.clone()) {
                edge.to = NodeRef::Frame(new_id.clone());
            }
        }
    }
    *engine = FocusEngine::from_snapshot(snap)?;
    Ok(())
}

/// The rooms a task's plan syncs into, Main last: each live thread room of the task, then the
/// room its work belongs to by ADR 0044's rule ([`task_room`]): the top room its thread sits
/// in, else its project's room, else Main. A thread under a project's room syncs there too,
/// so the project room's Focus shows the work and never collapses into Main.
pub(crate) fn task_sync_rooms(
    rooms: &[RoomSummary],
    task: TaskId,
    project: Option<ProjectId>,
) -> Vec<RoomId> {
    let threads: Vec<&RoomSummary> = rooms.iter().filter(|r| r.task == Some(task)).collect();
    let thread = threads
        .iter()
        .find(|r| !r.archived)
        .or_else(|| threads.first())
        .map(|r| r.id);
    let project_room = project.and_then(|p| {
        rooms
            .iter()
            .find(|r| {
                r.task.is_none() && r.id != RoomId::MAIN && !r.archived && r.project == Some(p)
            })
            .map(|r| r.id)
    });
    let tree = RoomTree::new(rooms.iter().map(|r| TreeNode {
        id: r.id,
        parent: r.parent,
        task: r.task,
        anchor: None,
    }));
    let owner = task_room(&tree, thread, project_room);
    let live = |id: RoomId| rooms.iter().any(|r| r.id == id && !r.archived);
    let mut out: Vec<RoomId> = threads
        .iter()
        .filter(|r| !r.archived)
        .map(|r| r.id)
        .collect();
    if owner != RoomId::MAIN && live(owner) && !out.contains(&owner) {
        out.push(owner);
    }
    out.retain(|id| *id != RoomId::MAIN);
    out.push(RoomId::MAIN);
    out
}

#[expect(
    clippy::too_many_arguments,
    reason = "syncs one lifecycle event into a room engine using both thread-native and legacy identifiers"
)]
fn sync_task_into_engine(
    engine: &mut FocusEngine,
    room: RoomId,
    scope: &ScopeId,
    event: &TaskLifecycleEvent,
    task_summary: Option<&TaskSummary>,
    parent_summary: Option<&TaskSummary>,
    thread_room: Option<RoomId>,
    parent_thread_room: Option<RoomId>,
    room_to_task: &HashMap<RoomId, TaskId>,
    plan: &[TaskPlanStepSummary],
) -> Result<Value, PluginError> {
    let ts = to_focus_ts(event.occurred_at);
    let frame_id = work_frame_id(thread_room, event.task_id.get());
    let legacy_fid = task_frame_id(event.task_id.get());
    if thread_room.is_some() {
        migrate_legacy_frame(engine, &legacy_fid, &frame_id)
            .map_err(|err| PluginError::HookFailed(err.to_string()))?;
    }
    let title = task_summary
        .map(|t| t.title.clone())
        .or_else(|| event.title.clone())
        .unwrap_or_else(|| {
            thread_room.map_or_else(
                || format!("Task {}", event.task_id.key()),
                |rid| format!("Thread thread-{}", rid.get()),
            )
        });
    let effective_status = task_summary.map(|t| t.status).or(event.status);

    if let Some(parent) = parent_summary {
        let parent_fid = work_frame_id(parent_thread_room, parent.id.get());
        if parent_thread_room.is_some() {
            migrate_legacy_frame(engine, &task_frame_id(parent.id.get()), &parent_fid)
                .map_err(|err| PluginError::HookFailed(err.to_string()))?;
        }
        if engine.frame(&parent_fid).is_none() {
            let keyword = parent_thread_room.map_or_else(
                || format!("t-{}", parent.id.get()),
                |rid| format!("thread-{}", rid.get()),
            );
            let parent_frame = FocusFrame::new(parent_fid, scope.clone(), &parent.title, ts)
                .with_keywords([keyword]);
            drop(engine.create_frame(parent_frame, false));
        }
    }

    ensure_task_frame(
        engine,
        scope,
        &frame_id,
        thread_room,
        &title,
        effective_status,
        event,
        ts,
    )?;

    if let Some(parent) = parent_summary {
        let parent_fid = work_frame_id(parent_thread_room, parent.id.get());
        let has_edge = engine.edges().iter().any(|e| {
            e.kind == EdgeKind::Dominance
                && e.from == NodeRef::Frame(parent_fid.clone())
                && e.to == NodeRef::Frame(frame_id.clone())
        });
        if !has_edge && engine.frame(&parent_fid).is_some() {
            drop(engine.add_edge(FocusEdge::dominance(parent_fid, frame_id.clone()), ts));
        }
    }

    sync_plan_steps(
        engine,
        thread_room,
        event.task_id.get(),
        &frame_id,
        plan,
        ts,
    )
    .map_err(|err| PluginError::HookFailed(err.to_string()))?;
    apply_task_status(engine, &frame_id, effective_status, ts);
    let mut task_statuses = HashMap::new();
    if let Some(status) = effective_status {
        task_statuses.insert(event.task_id, status);
    }
    if let Some(parent) = parent_summary {
        task_statuses.insert(parent.id, parent.status);
    }
    prune_terminal_focus_stack(engine, &task_statuses, room_to_task, ts)
        .map_err(|err| PluginError::HookFailed(err.to_string()))?;

    let rollup = engine
        .progress_rollup()
        .map_err(|err| PluginError::HookFailed(err.to_string()))?;
    let frame_progress = rollup.get(&frame_id).map_or(0.0, |p| p.progress);

    Ok(json!({
        "roomId": room.get(),
        "scopeId": scope.as_str(),
        "reason": "task_event",
        "taskId": event.task_id.get(),
        "threadId": thread_room.map(RoomId::get),
        "taskKind": event.kind,
        "frameId": frame_id.as_str(),
        "planSteps": plan.len(),
        "progress": frame_progress,
        "activeFrameId": engine.active_frame().map(|f| f.id.as_str()),
        "stackDepth": engine.focus_stack().len(),
    }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "creates or refreshes a thread/task focus frame in place"
)]
fn ensure_task_frame(
    engine: &mut FocusEngine,
    scope: &ScopeId,
    frame_id: &FrameId,
    thread_room: Option<RoomId>,
    title: &str,
    effective_status: Option<CoreTaskStatus>,
    event: &TaskLifecycleEvent,
    ts: FocusTimestamp,
) -> Result<(), PluginError> {
    let describes_task = matches!(
        event.kind,
        TaskLifecycleKind::Created | TaskLifecycleKind::Updated
    );
    let summary = event
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| describes_task && !s.is_empty());
    if engine.frame(frame_id).is_none() {
        let push = effective_status == Some(CoreTaskStatus::Working)
            || (engine.active_frame().is_none()
                && !matches!(
                    effective_status,
                    Some(CoreTaskStatus::Done | CoreTaskStatus::Canceled)
                ));
        let keyword = thread_room.map_or_else(
            || format!("t-{}", event.task_id.get()),
            |rid| format!("thread-{}", rid.get()),
        );
        let mut frame =
            FocusFrame::new(frame_id.clone(), scope.clone(), title, ts).with_keywords([keyword]);
        if let Some(summary) = summary {
            frame = frame.with_summary(summary);
        }
        return engine
            .create_frame(frame, push)
            .map_err(|err| PluginError::HookFailed(err.to_string()));
    }

    let mut snap = engine.export_snapshot();
    let mut changed = false;
    if let Some(existing) = snap.frames.iter_mut().find(|f| &f.id == frame_id) {
        if existing.title != title {
            title.clone_into(&mut existing.title);
            changed = true;
        }
        if let Some(summary) = summary
            && existing.summary != summary
        {
            summary.clone_into(&mut existing.summary);
            changed = true;
        }
        if existing.updated_at < ts {
            existing.updated_at = ts;
            changed = true;
        }
    }
    if changed {
        *engine = FocusEngine::from_snapshot(snap)
            .map_err(|err| PluginError::HookFailed(err.to_string()))?;
    }
    Ok(())
}

const fn plan_state_to_step(state: StepState) -> StepStatus {
    match state {
        StepState::Todo => StepStatus::Todo,
        StepState::Doing => StepStatus::Doing,
        StepState::Done => StepStatus::Done,
        StepState::Blocked => StepStatus::Blocked,
        StepState::Skipped => StepStatus::Skipped,
    }
}

/// Makes `frame_id`'s steps mirror the task plan: one step per plan step (title, state and
/// note), steps no longer in the plan dropped.
fn sync_plan_steps(
    engine: &mut FocusEngine,
    thread_room: Option<RoomId>,
    task: i64,
    frame_id: &FrameId,
    plan: &[TaskPlanStepSummary],
    ts: FocusTimestamp,
) -> Result<(), FocusError> {
    let mut snap = engine.export_snapshot();
    let wanted: BTreeMap<StepId, &TaskPlanStepSummary> = plan
        .iter()
        .map(|s| (work_step_id(thread_room, task, s.id), s))
        .collect();
    let before = snap.steps.len();
    snap.steps
        .retain(|s| &s.frame_id != frame_id || wanted.contains_key(&s.id));
    let mut changed = snap.steps.len() != before;
    for step in snap.steps.iter_mut().filter(|s| &s.frame_id == frame_id) {
        let Some(source) = wanted.get(&step.id) else {
            continue;
        };
        let status = plan_state_to_step(source.state);
        let notes = source.note.clone().filter(|n| !n.trim().is_empty());
        if step.title != source.title || step.status != status || step.notes != notes {
            step.title.clone_from(&source.title);
            step.status = status;
            step.notes = notes;
            step.updated_at = ts;
            changed = true;
        }
    }
    for (id, source) in &wanted {
        if snap.steps.iter().any(|s| &s.id == id) {
            continue;
        }
        let mut step = FocusStep::new(id.clone(), frame_id.clone(), source.title.as_str(), ts)
            .with_status(plan_state_to_step(source.state));
        if let Some(note) = source.note.as_deref().filter(|n| !n.trim().is_empty()) {
            step = step.with_notes(note);
        }
        snap.steps.push(step);
        changed = true;
    }
    if !changed {
        return Ok(());
    }
    let live: BTreeSet<StepId> = snap.steps.iter().map(|s| s.id.clone()).collect();
    snap.edges.retain(|e| {
        [&e.from, &e.to].iter().all(|node| match node {
            NodeRef::Step(id) => live.contains(id),
            NodeRef::Frame(_) => true,
        })
    });
    *engine = FocusEngine::from_snapshot(snap)?;
    Ok(())
}

fn apply_task_status(
    engine: &mut FocusEngine,
    frame_id: &FrameId,
    effective_status: Option<CoreTaskStatus>,
    ts: FocusTimestamp,
) {
    match effective_status {
        Some(CoreTaskStatus::Done) => drop(engine.complete_frame(frame_id, ts)),
        Some(CoreTaskStatus::Canceled) => drop(engine.archive_frame(frame_id, ts)),
        Some(CoreTaskStatus::Working) => {
            if engine.frame(frame_id).is_some_and(|f| {
                !matches!(f.status, FocusStatus::Completed | FocusStatus::Archived)
            }) {
                drop(engine.resume_frame(frame_id, ts));
            }
        }
        Some(CoreTaskStatus::Waiting) => {
            if engine.active_frame().is_some_and(|f| &f.id == frame_id) {
                drop(engine.suspend_frame(frame_id, ts));
            }
        }
        Some(CoreTaskStatus::Todo) | None => {}
    }
}

fn score_signal_against_engine(
    engine: &FocusEngine,
    scope: &ScopeId,
    event: &SignalEvent,
    ts: FocusTimestamp,
) -> (Option<String>, f64) {
    let eligible: Vec<&FocusFrame> = engine
        .frames()
        .filter(|f| f.status != FocusStatus::Archived)
        .collect();
    if eligible.is_empty() {
        return (None, 0.0);
    }
    let turn = TurnRecord::new(
        format!("sig-{}", event.id),
        scope.clone(),
        &event.summary,
        ts,
    )
    .with_tags([event.source.as_str(), event.kind.as_str()]);
    let scores = LexicalTurnScorer::new().score_turn(&turn, &eligible, ts);
    scores
        .into_iter()
        .max_by(|a, b| a.affinity.total_cmp(&b.affinity))
        .map_or((None, 0.0), |best| {
            (Some(best.frame_id.as_str().to_owned()), best.affinity)
        })
}

pub(crate) fn to_focus_ts(ts: JiffTimestamp) -> FocusTimestamp {
    FocusTimestamp::new(ts.as_second())
}

pub(crate) fn now_focus_ts() -> FocusTimestamp {
    to_focus_ts(JiffTimestamp::now())
}

fn required_frame_id(raw: Option<&str>) -> Result<FrameId, FocusOpError> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(FrameId::new)
        .ok_or_else(|| FocusOpError::BadRequest("frameId is required".to_owned()))
}

fn required_candidate_id(raw: Option<&str>) -> Result<CandidateId, FocusOpError> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(CandidateId::new)
        .ok_or_else(|| FocusOpError::BadRequest("candidateId is required".to_owned()))
}

fn parse_step_status(raw: &str) -> Result<StepStatus, FocusOpError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "todo" => Ok(StepStatus::Todo),
        "doing" => Ok(StepStatus::Doing),
        "done" => Ok(StepStatus::Done),
        "blocked" => Ok(StepStatus::Blocked),
        "skipped" => Ok(StepStatus::Skipped),
        other => Err(FocusOpError::BadRequest(format!(
            "invalid step status '{other}'; expected todo, doing, done, blocked, or skipped"
        ))),
    }
}

fn parse_node_ref(kind: &str, id: &str) -> Result<NodeRef, FocusOpError> {
    if id.is_empty() {
        return Err(FocusOpError::BadRequest(
            "edge node id cannot be empty".to_owned(),
        ));
    }
    match kind.trim().to_ascii_lowercase().as_str() {
        "frame" => Ok(NodeRef::Frame(FrameId::new(id))),
        "step" => Ok(NodeRef::Step(StepId::new(id))),
        other => Err(FocusOpError::BadRequest(format!(
            "invalid node kind '{other}'; expected frame or step"
        ))),
    }
}

fn parse_thread_id_from_frame(frame_id: &FrameId) -> Option<RoomId> {
    crate::hygiene::parse_thread_id(frame_id.as_str()).filter(|id| id.get() >= 1)
}

fn parse_task_id_from_frame(frame_id: &FrameId) -> Option<i64> {
    frame_id
        .as_str()
        .strip_prefix("task-")
        .and_then(|rest| rest.parse::<i64>().ok())
        .filter(|&id| id >= 1)
}

fn is_work_frame_id(frame_id: &FrameId) -> bool {
    parse_thread_id_from_frame(frame_id).is_some() || parse_task_id_from_frame(frame_id).is_some()
}

fn work_task_id_from_frame(
    frame_id: &FrameId,
    room_to_task: &HashMap<RoomId, TaskId>,
) -> Option<i64> {
    parse_task_id_from_frame(frame_id).or_else(|| {
        parse_thread_id_from_frame(frame_id)
            .and_then(|rid| room_to_task.get(&rid).map(|tid| tid.get()))
    })
}

fn generated_frame_id(engine: &FocusEngine, title: &str) -> FrameId {
    let mut slug = String::new();
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
        if slug.len() >= 24 {
            break;
        }
    }
    let base = slug.trim_matches('-');
    let prefix = if base.is_empty() { "focus" } else { base };
    let mut idx = engine.frames().count() + 1;
    loop {
        let candidate = FrameId::new(format!("{prefix}-{idx}"));
        if engine.frame(&candidate).is_none() {
            return candidate;
        }
        idx += 1;
    }
}

fn next_generated_step_id(engine: &FocusEngine, frame_id: &FrameId) -> StepId {
    let mut idx = engine.steps().filter(|s| &s.frame_id == frame_id).count() + 1;
    loop {
        let candidate = StepId::new(format!("{}-s{idx}", frame_id.as_str()));
        if engine.step(&candidate).is_none() {
            return candidate;
        }
        idx += 1;
    }
}

fn build_room_state_view(
    room_id: i64,
    engine: &FocusEngine,
    meta: &HashMap<String, CandidateMeta>,
    recent_signals: Vec<FocusSignalView>,
    extraction: FocusExtractionStatusView,
    room_to_task: &HashMap<RoomId, TaskId>,
    now: FocusTimestamp,
) -> Result<FocusRoomStateResponse, FocusOpError> {
    let progress = engine.progress_rollup()?;
    let return_stack = build_return_stack(engine, &progress);
    let frames = build_frame_views(engine, &progress, room_to_task, now);
    let steps = build_step_views(engine);
    let edges = build_edge_views(engine);
    let candidates = build_candidate_views(engine, meta);
    let stack = engine
        .focus_stack()
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    let active_frame_id = engine.active_frame().map(|f| f.id.as_str().to_owned());
    let snap = engine.export_snapshot();

    Ok(FocusRoomStateResponse {
        room_id,
        scope_id: snap.scope.as_str().to_owned(),
        active_frame_id,
        stack,
        return_stack,
        frames,
        steps,
        edges,
        candidates,
        recent_signals,
        extraction,
        updated_at: snap.last_active_at.map_or(0, FocusTimestamp::as_secs),
    })
}

fn frame_origin(id: &FrameId) -> &'static str {
    let raw = id.as_str();
    if parse_thread_id_from_frame(id).is_some() {
        "thread"
    } else if parse_task_id_from_frame(id).is_some() {
        "task"
    } else if raw.starts_with(SEMANTIC_FRAME_PREFIX) {
        "semantic"
    } else if raw.starts_with("frame-cand-") {
        "legacy"
    } else {
        "manual"
    }
}

fn build_return_stack(
    engine: &FocusEngine,
    progress: &BTreeMap<FrameId, opensecond_focus::FrameProgress>,
) -> Vec<FocusStackEntryView> {
    engine
        .focus_stack()
        .iter()
        .rev()
        .skip(1)
        .filter_map(|fid| {
            let f = engine.frame(fid)?;
            let fp = progress.get(fid);
            Some(FocusStackEntryView {
                frame_id: f.id.as_str().to_owned(),
                title: f.title.clone(),
                status: f.status.as_str().to_owned(),
                progress: fp.map_or(0.0, |p| p.progress),
                ready_step_count: fp.map_or(0, |p| p.ready_step_count),
                blocked_step_count: fp.map_or(0, |p| p.blocked_step_count),
            })
        })
        .collect()
}

fn build_frame_views(
    engine: &FocusEngine,
    progress: &BTreeMap<FrameId, opensecond_focus::FrameProgress>,
    room_to_task: &HashMap<RoomId, TaskId>,
    now: FocusTimestamp,
) -> Vec<FocusFrameView> {
    let activations = engine.activations(now);
    let mut frames: Vec<FocusFrameView> = engine
        .frames()
        .map(|f| {
            let fp = progress.get(&f.id);
            let act = activations.get(&f.id).map_or(0.0, |a| a.normalized);
            FocusFrameView {
                id: f.id.as_str().to_owned(),
                title: f.title.clone(),
                summary: f.summary.clone(),
                status: f.status.as_str().to_owned(),
                priority: f.priority,
                pinned: f.pinned,
                keywords: f.keywords.iter().cloned().collect(),
                constraints: f.constraints.clone(),
                progress: fp.map_or(0.0, |p| p.progress),
                completed_weight: fp.map_or(0.0, |p| p.completed_weight),
                total_weight: fp.map_or(0.0, |p| p.total_weight),
                ready_step_count: fp.map_or(0, |p| p.ready_step_count),
                blocked_step_count: fp.map_or(0, |p| p.blocked_step_count),
                descendant_count: fp.map_or(0, |p| p.descendant_count),
                activation: act,
                recent_turn_count: f.recent_turns.len(),
                updated_at: f.updated_at.as_secs(),
                task_id: work_task_id_from_frame(&f.id, room_to_task),
                origin: frame_origin(&f.id).to_owned(),
            }
        })
        .collect();

    let stack_rank: BTreeMap<&str, usize> = engine
        .focus_stack()
        .iter()
        .rev()
        .enumerate()
        .map(|(rank, fid)| (fid.as_str(), rank))
        .collect();
    frames.sort_by(|a, b| {
        let ra = stack_rank.get(a.id.as_str()).copied().unwrap_or(usize::MAX);
        let rb = stack_rank.get(b.id.as_str()).copied().unwrap_or(usize::MAX);
        ra.cmp(&rb)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    frames
}

fn build_step_views(engine: &FocusEngine) -> Vec<FocusStepView> {
    let ready_vec = engine.ready_steps();
    let blocked_map = engine.blocked_steps();
    let ready_rank: BTreeMap<&str, usize> = ready_vec
        .iter()
        .enumerate()
        .map(|(idx, sid)| (sid.as_str(), idx))
        .collect();
    let mut steps: Vec<FocusStepView> = engine
        .steps()
        .map(|s| {
            let blocked_by = blocked_map
                .get(&s.id)
                .map_or_default(|nodes| nodes.iter().map(ToString::to_string).collect());
            FocusStepView {
                id: s.id.as_str().to_owned(),
                frame_id: s.frame_id.as_str().to_owned(),
                title: s.title.clone(),
                status: s.status.as_str().to_owned(),
                weight: s.weight,
                notes: s.notes.clone(),
                ready: ready_rank.contains_key(s.id.as_str()),
                blocked_by,
                updated_at: s.updated_at.as_secs(),
            }
        })
        .collect();
    steps.sort_by(|a, b| {
        let ra = ready_rank.get(a.id.as_str()).copied().unwrap_or(usize::MAX);
        let rb = ready_rank.get(b.id.as_str()).copied().unwrap_or(usize::MAX);
        ra.cmp(&rb).then_with(|| a.id.cmp(&b.id))
    });
    steps
}

fn build_edge_views(engine: &FocusEngine) -> Vec<FocusEdgeView> {
    engine
        .edges()
        .iter()
        .map(|e| {
            let (from_kind, from_id) = match &e.from {
                NodeRef::Frame(id) => ("frame".to_owned(), id.as_str().to_owned()),
                NodeRef::Step(id) => ("step".to_owned(), id.as_str().to_owned()),
            };
            let (to_kind, to_id) = match &e.to {
                NodeRef::Frame(id) => ("frame".to_owned(), id.as_str().to_owned()),
                NodeRef::Step(id) => ("step".to_owned(), id.as_str().to_owned()),
            };
            FocusEdgeView {
                kind: e.kind.to_string(),
                from_kind,
                from_id,
                to_kind,
                to_id,
                weight: e.weight,
            }
        })
        .collect()
}

fn build_candidate_views(
    engine: &FocusEngine,
    meta: &HashMap<String, CandidateMeta>,
) -> Vec<FocusCandidateView> {
    let mut views: Vec<FocusCandidateView> = engine
        .candidates()
        .map(|c| {
            let m = meta.get(c.id.as_str());
            FocusCandidateView {
                id: c.id.as_str().to_owned(),
                provisional_title: c.provisional_title.clone(),
                keywords: c.keywords.iter().cloned().collect(),
                reinforcements: c.reinforcements,
                created_at: c.created_at.as_secs(),
                last_seen_at: c.last_seen_at.as_secs(),
                confidence: m.map(|m| m.confidence),
                goal_summary: m.map(|m| m.goal_summary.clone()).filter(|g| !g.is_empty()),
                steps: m.map_or_default(|m| m.steps.clone()),
            }
        })
        .collect();
    views.sort_by(|a, b| {
        b.confidence
            .unwrap_or(0.0)
            .total_cmp(&a.confidence.unwrap_or(0.0))
            .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
    });
    views
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
