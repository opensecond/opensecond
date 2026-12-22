//! Turn-routing tests: junk turns never touch Focus, real goals route through the semantic
//! scorer into `opensecond_focus`, and the hygiene sweep clears legacy word-sliced noise.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_core::{MessageId, RoomId};
use opensecond_focus::{FocusEngine, FocusFrame, FrameId, ScopeId, Timestamp, TurnRecord};

use super::*;
use crate::hygiene::is_ack_title;
use crate::semantic::{
    ExtractionError, LiftVerdict, LiftedTurnSignal, PerceiveSignalSource, StructuredTurnExtractor,
};

/// The chat fragments that used to pollute Active Focus.
const JUNK_TURNS: [&str; 5] = [
    "yes please",
    "yes",
    "okay I like the third but",
    "okay also you designed a nice",
    "is it finished the wave 3?",
];

fn scope() -> ScopeId {
    ScopeId::new("room:1")
}

/// Answers a fixed JSON string per turn text; unknown turns fail like an unreachable endpoint.
#[derive(Debug, Default)]
struct ScriptedExtractor {
    answers: HashMap<String, String>,
}

impl ScriptedExtractor {
    fn answer(mut self, turn: &str, json: &str) -> Self {
        self.answers.insert(turn.to_owned(), json.to_owned());
        self
    }
}

impl StructuredTurnExtractor for ScriptedExtractor {
    fn extract<'a>(
        &'a self,
        input: &'a ExtractionInput,
    ) -> BoxFuture<'a, Result<String, ExtractionError>> {
        let answer = self
            .answers
            .get(&input.turn_text)
            .cloned()
            .ok_or_else(|| ExtractionError::Unavailable("no scripted answer".to_owned()));
        Box::pin(async move { answer })
    }
}

/// Perceive stand-in lifting fixed dialogue acts per message id.
#[derive(Debug, Default)]
struct ScriptedPerceive {
    lifts: HashMap<i64, LiftedTurnSignal>,
}

impl PerceiveSignalSource for ScriptedPerceive {
    fn is_ready(&self) -> bool {
        true
    }

    fn lifted_turn(
        &self,
        _room: RoomId,
        message: MessageId,
    ) -> BoxFuture<'_, Option<LiftedTurnSignal>> {
        let lift = self.lifts.get(&message.get()).cloned();
        Box::pin(async move { lift })
    }
}

fn lift(act: &str, cues: &[&str]) -> LiftedTurnSignal {
    LiftedTurnSignal {
        verdict: LiftVerdict::Accept,
        dialogue_act: Some(act.to_owned()),
        topic_cues: cues.iter().map(|c| (*c).to_owned()).collect(),
        step_completion_cue: false,
        interruption_cue: false,
        confidence: 0.93,
    }
}

fn input_for(engine: &FocusEngine, text: &str) -> (ExtractionInput, Vec<FocusFrame>) {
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
    let (active_frame, suspended_frames) = frame_briefs(&frames, engine.focus_stack(), &steps, 6);
    (
        ExtractionInput {
            turn_text: text.to_owned(),
            recent_assistant_summary: Some("Here are three hero designs.".to_owned()),
            active_frame,
            suspended_frames,
            room_open_tasks: Vec::new(),
        },
        frames,
    )
}

/// Reads one turn through `extraction`'s tiers and routes it as `after_turn` does; persists
/// candidate metadata into `meta`.
async fn turn(
    extraction: &FocusExtraction,
    engine: &mut FocusEngine,
    meta: &mut HashMap<String, CandidateMeta>,
    message: i64,
    text: &str,
) -> Option<SemanticRoute> {
    let (input, frames) = input_for(engine, text);
    let outcome = extraction
        .read_turn(RoomId::new(1), MessageId::new(message), &input, &frames)
        .await;
    let ExtractionOutcome::Route { extraction, .. } = outcome else {
        return None;
    };
    let ts = Timestamp::new(1_700_000_000 + message * 10);
    let record = TurnRecord::new(format!("msg-{message}"), scope(), text, ts);
    let route = route_semantic_turn(engine, record, &extraction, meta, ts).expect("routes");
    if let Some(candidate) = route.as_ref().and_then(|r| r.candidate_meta.clone()) {
        meta.insert(candidate.candidate_id.clone(), candidate);
    }
    sweep_engine(engine, meta, ts).expect("sweeps");
    route
}

fn junk_answers(extractor: ScriptedExtractor) -> ScriptedExtractor {
    extractor
        .answer(
            "yes please",
            r#"{"speech_act":"chitchat_ack","confidence":0.97}"#,
        )
        .answer("yes", r#"{"speech_act":"chitchat_ack","confidence":0.98}"#)
        .answer(
            "okay I like the third but",
            r#"{"speech_act":"chitchat_ack","confidence":0.81}"#,
        )
        // A model that wrongly calls a fragment a workstream and echoes it as the title is
        // refused by validation, so the turn still abstains.
        .answer(
            "okay also you designed a nice",
            r#"{"speech_act":"new_workstream","confidence":0.9,
                "synthesized_title":"okay also you designed a nice",
                "goal_summary":"okay also you designed a nice"}"#,
        )
        .answer(
            "is it finished the wave 3?",
            r#"{"speech_act":"meta_question","confidence":0.9}"#,
        )
}

#[tokio::test]
async fn junk_turns_create_no_frames_or_candidates_with_a_semantic_model() {
    let extraction = FocusExtraction {
        perceive: None,
        structured: Some(Arc::new(junk_answers(ScriptedExtractor::default()))),
        switch: None,
    };
    let mut engine = FocusEngine::new(scope());
    let mut meta = HashMap::new();
    for round in 0..3_i64 {
        for (i, text) in JUNK_TURNS.iter().enumerate() {
            let id = round * 10 + i64::try_from(i).unwrap();
            let route = turn(&extraction, &mut engine, &mut meta, id, text).await;
            assert!(route.is_none(), "{text:?} must abstain");
        }
    }
    assert_eq!(engine.frames().count(), 0);
    assert_eq!(engine.candidates().count(), 0);
    assert!(meta.is_empty());
}

#[tokio::test]
async fn junk_turns_never_touch_an_existing_stack() {
    let extraction = FocusExtraction {
        perceive: None,
        structured: Some(Arc::new(junk_answers(ScriptedExtractor::default()))),
        switch: None,
    };
    let mut engine = FocusEngine::new(scope());
    engine
        .create_frame(
            FocusFrame::new(
                FrameId::new("focus-landing-page-1"),
                scope(),
                "Landing page redesign",
                Timestamp::new(1),
            ),
            true,
        )
        .unwrap();
    let before = engine.export_snapshot();
    let mut meta = HashMap::new();
    for (i, text) in JUNK_TURNS.iter().enumerate() {
        let id = i64::try_from(i).unwrap();
        assert!(
            turn(&extraction, &mut engine, &mut meta, id, text)
                .await
                .is_none()
        );
    }
    assert_eq!(engine.export_snapshot(), before);
}

#[tokio::test]
async fn junk_turns_create_nothing_in_abstain_mode() {
    let extraction = FocusExtraction::default();
    assert_eq!(extraction.mode(), ExtractionMode::ManualAndTasksOnly);
    let mut engine = FocusEngine::new(scope());
    let mut meta = HashMap::new();
    for (i, text) in JUNK_TURNS.iter().enumerate() {
        let id = i64::try_from(i).unwrap();
        assert!(
            turn(&extraction, &mut engine, &mut meta, id, text)
                .await
                .is_none()
        );
    }
    // Not even a substantive goal changes Focus without an extractor.
    assert!(
        turn(
            &extraction,
            &mut engine,
            &mut meta,
            99,
            "Plan the Q3 invoice export: write the exporter, add tests, ship it"
        )
        .await
        .is_none()
    );
    assert_eq!(engine.frames().count(), 0);
    assert_eq!(engine.candidates().count(), 0);
}

#[tokio::test]
async fn junk_turns_create_nothing_with_perceive_alone() {
    let mut perceive = ScriptedPerceive::default();
    perceive.lifts.insert(0, lift("confirm", &[]));
    perceive.lifts.insert(1, lift("backchannel", &[]));
    perceive.lifts.insert(2, lift("inform", &["third"]));
    perceive.lifts.insert(3, lift("joke", &[]));
    perceive.lifts.insert(4, lift("question", &["wave"]));
    let extraction = FocusExtraction {
        perceive: Some(Arc::new(perceive)),
        structured: None,
        switch: None,
    };
    assert_eq!(extraction.mode(), ExtractionMode::PerceiveLocal);
    let mut engine = FocusEngine::new(scope());
    let mut meta = HashMap::new();
    for (i, text) in JUNK_TURNS.iter().enumerate() {
        let id = i64::try_from(i).unwrap();
        assert!(
            turn(&extraction, &mut engine, &mut meta, id, text)
                .await
                .is_none(),
            "{text:?} must abstain"
        );
    }
    assert_eq!(engine.frames().count(), 0);
    assert_eq!(engine.candidates().count(), 0);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one goal followed through three turns and a promotion"
)]
async fn a_multi_step_goal_routes_into_a_titled_frame_with_dag_steps() {
    let goal = "ok so next I need the quarterly invoice export, write the csv exporter, \
                add tests for it and then ship it to the accountants";
    let progress = "the csv exporter is written";
    let side = "also at some point we should look at onboarding emails";
    let extractor = ScriptedExtractor::default()
        .answer(
            goal,
            r#"{"speech_act":"new_workstream","confidence":0.91,
                "synthesized_title":"Quarterly invoice CSV export",
                "goal_summary":"Export quarterly invoices as CSV for the accountants.",
                "steps":["Write the CSV exporter","Add exporter tests","Send export to accountants"]}"#,
        );
    let extraction = FocusExtraction {
        perceive: None,
        structured: Some(Arc::new(extractor)),
        switch: None,
    };
    assert_eq!(extraction.mode(), ExtractionMode::LlmStructured);
    let mut engine = FocusEngine::new(scope());
    let mut meta = HashMap::new();

    let route = turn(&extraction, &mut engine, &mut meta, 1, goal)
        .await
        .expect("a real goal routes");
    assert!(
        route.receipt.scores.iter().all(|s| s.semantic.is_some()),
        "scores come from SemanticTurnScorer"
    );
    let frame_id = route
        .promoted_frame_id
        .expect("confident goal becomes a frame");
    assert!(frame_id.as_str().starts_with(SEMANTIC_FRAME_PREFIX));
    let frame = engine.frame(&frame_id).unwrap();
    assert_eq!(frame.title, "Quarterly invoice CSV export");
    assert_eq!(
        frame.summary,
        "Export quarterly invoices as CSV for the accountants."
    );
    assert_eq!(engine.active_frame().map(|f| &f.id), Some(&frame_id));
    let steps: Vec<_> = engine.steps().filter(|s| s.frame_id == frame_id).collect();
    assert_eq!(steps.len(), 3);
    assert_eq!(engine.edges().len(), 2, "steps form a precedence chain");
    assert_eq!(engine.ready_steps().len(), 1);
    assert_eq!(engine.candidates().count(), 0);

    // Progress on the active frame ticks its first step.
    let first = engine.ready_steps()[0].clone();
    let progress_answer = format!(
        r#"{{"speech_act":"step_update","confidence":0.88,
            "frame_scores":{{"{frame}":0.95}},"completed_step_ids":["{step}"]}}"#,
        frame = frame_id.as_str(),
        step = first.as_str()
    );
    let extraction = FocusExtraction {
        perceive: None,
        structured: Some(Arc::new(
            ScriptedExtractor::default()
                .answer(progress, &progress_answer)
                .answer(
                    side,
                    &format!(
                        r#"{{"speech_act":"new_workstream","confidence":0.7,
                        "frame_scores":{{"{frame}":0.05}},
                        "synthesized_title":"Onboarding email review",
                        "goal_summary":"Review the onboarding email sequence.",
                        "steps":["Audit current emails"]}}"#,
                        frame = frame_id.as_str()
                    ),
                ),
        )),
        switch: None,
    };
    let route = turn(&extraction, &mut engine, &mut meta, 2, progress)
        .await
        .expect("progress routes");
    assert!(matches!(
        route.receipt.decision,
        RouteDecision::Attach { .. }
    ));
    assert_eq!(route.completed_steps, 1);
    let rollup = engine.progress_rollup().unwrap();
    assert!(rollup[&frame_id].progress > 0.3);

    // A less certain side goal waits as one titled candidate; focus stays put.
    let route = turn(&extraction, &mut engine, &mut meta, 3, side)
        .await
        .expect("side goal routes");
    assert!(route.promoted_frame_id.is_none());
    assert_eq!(engine.active_frame().map(|f| &f.id), Some(&frame_id));
    let candidates: Vec<_> = engine.candidates().collect();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].provisional_title, "Onboarding email review");
    assert_eq!(
        meta[candidates[0].id.as_str()].steps,
        vec!["Audit current emails".to_owned()]
    );

    // Promoting it by hand keeps the synthesized goal and steps.
    let cand = candidates[0].id.clone();
    let promoted = promote_semantic_candidate(
        &mut engine,
        &cand,
        &meta[cand.as_str()].clone(),
        None,
        false,
        Timestamp::new(1_800_000_000),
    )
    .unwrap();
    let frame = engine.frame(&promoted).unwrap();
    assert_eq!(frame.summary, "Review the onboarding email sequence.");
    assert_eq!(engine.steps().filter(|s| s.frame_id == promoted).count(), 1);
}

#[tokio::test]
async fn perceive_escalation_falls_through_to_the_structured_model() {
    let mut perceive = ScriptedPerceive::default();
    let mut escalated = lift("request", &["deploy"]);
    escalated.verdict = LiftVerdict::Escalate;
    perceive.lifts.insert(1, escalated);
    let text = "can you set up the staging deploy pipeline with smoke tests";
    let extraction = FocusExtraction {
        perceive: Some(Arc::new(perceive)),
        structured: Some(Arc::new(ScriptedExtractor::default().answer(
            text,
            r#"{"speech_act":"new_workstream","confidence":0.86,
                "synthesized_title":"Staging deploy pipeline",
                "goal_summary":"Set up a staging deploy pipeline with smoke tests.",
                "steps":["Write pipeline config","Add smoke tests"]}"#,
        ))),
        switch: None,
    };
    let mut engine = FocusEngine::new(scope());
    let mut meta = HashMap::new();
    let route = turn(&extraction, &mut engine, &mut meta, 1, text)
        .await
        .expect("escalated turn is read by the model");
    assert!(route.promoted_frame_id.is_some());

    // Perceive abstaining keeps the model from even being asked.
    let mut perceive = ScriptedPerceive::default();
    let mut abstained = lift("request", &[]);
    abstained.verdict = LiftVerdict::Abstain;
    perceive.lifts.insert(2, abstained);
    let extraction = FocusExtraction {
        perceive: Some(Arc::new(perceive)),
        structured: Some(Arc::new(ScriptedExtractor::default())),
        switch: None,
    };
    assert!(
        turn(&extraction, &mut engine, &mut meta, 2, text)
            .await
            .is_none()
    );
}

#[test]
fn sweep_purges_legacy_word_sliced_noise() {
    // Rebuild what the old extractor left behind: bunyan's default heuristic routing over
    // chat fragments, plus frames it auto-promoted.
    let mut engine = FocusEngine::new(scope());
    let fragments = [
        "yes please",
        "okay I like the third but",
        "okay also you designed a nice",
        "is it finished the wave 3?",
        "hmm what about the blue one maybe",
        "can we try a different shade of orange there",
    ];
    for i in 0..68_i64 {
        let text = format!(
            "{} {i}",
            fragments[usize::try_from(i).unwrap() % fragments.len()]
        );
        let record = TurnRecord::new(format!("legacy-{i}"), scope(), text, Timestamp::new(i));
        engine.route_turn(record).unwrap();
    }
    let t = Timestamp::new(100);
    engine
        .create_frame(
            FocusFrame::new(
                FrameId::new("frame-cand-room:1-3"),
                scope(),
                "Yes please",
                t,
            ),
            true,
        )
        .unwrap();
    engine
        .create_frame(
            FocusFrame::new(
                FrameId::new("frame-cand-room:1-9"),
                scope(),
                "okay also you designed a nice",
                t,
            ),
            true,
        )
        .unwrap();
    engine
        .create_frame(
            FocusFrame::new(FrameId::new("task-41"), scope(), "Wave 3 rollout", t),
            false,
        )
        .unwrap();
    engine
        .add_step(FocusStep::new(
            "task-41-plan",
            "task-41",
            "rolling out wave 3",
            t,
        ))
        .unwrap();
    engine
        .create_frame(
            FocusFrame::new(
                FrameId::new("focus-pricing-page-1"),
                scope(),
                "Pricing page",
                t,
            )
            .with_summary("Ship the new pricing page."),
            false,
        )
        .unwrap();
    engine
        .add_step(FocusStep::new(
            "focus-pricing-page-1-s1",
            "focus-pricing-page-1",
            "Draft copy",
            t,
        ))
        .unwrap();
    assert!(engine.candidates().count() > 0 || engine.frames().count() > 3);

    let report = sweep_engine(&mut engine, &HashMap::new(), Timestamp::new(200)).unwrap();
    assert!(report.changed());
    assert_eq!(engine.candidates().count(), 0);
    let left: Vec<&str> = engine.frames().map(|f| f.id.as_str()).collect();
    assert_eq!(left, vec!["focus-pricing-page-1"]);
    assert!(engine.steps().all(|s| s.id.as_str() != "task-41-plan"));
    assert!(engine.frames().all(|f| !is_ack_title(&f.title)));

    // Idempotent.
    let again = sweep_engine(&mut engine, &HashMap::new(), Timestamp::new(300)).unwrap();
    assert!(!again.changed());
}

#[test]
fn task_plans_become_frame_steps_and_follow_the_plan() {
    let mut engine = FocusEngine::new(scope());
    let t = Timestamp::new(10);
    let frame = task_frame_id(12);
    engine
        .create_frame(FocusFrame::new(frame.clone(), scope(), "Ship v2", t), true)
        .unwrap();
    let step = |id: u32, title: &str, state: StepState| TaskPlanStepSummary {
        id,
        parent: None,
        title: title.to_owned(),
        state,
        note: None,
    };
    let plan = vec![
        step(1, "Write migration", StepState::Done),
        step(2, "Run backfill", StepState::Doing),
        step(3, "Flip flag", StepState::Todo),
    ];
    sync_plan_steps(&mut engine, None, 12, &frame, &plan, t).unwrap();
    assert_eq!(engine.steps().count(), 3);
    let rollup = engine.progress_rollup().unwrap();
    assert!((rollup[&frame].progress - 1.0 / 3.0).abs() < 1e-6);
    assert_eq!(rollup[&frame].ready_step_count, 2);

    let plan = vec![
        step(1, "Write migration", StepState::Done),
        step(2, "Run backfill", StepState::Done),
    ];
    sync_plan_steps(&mut engine, None, 12, &frame, &plan, Timestamp::new(20)).unwrap();
    assert_eq!(engine.steps().count(), 2);
    let rollup = engine.progress_rollup().unwrap();
    assert!((rollup[&frame].progress - 1.0).abs() < 1e-6);
}

#[test]
fn task_plans_sync_into_the_room_their_work_belongs_to() {
    let room =
        |id: i64, parent: Option<i64>, task: Option<i64>, project: Option<i64>| RoomSummary {
            id: RoomId::new(id),
            name: format!("room {id}"),
            task: task.map(TaskId::new),
            parent: parent.map(RoomId::new),
            project: project.map(ProjectId::new),
            archived: false,
        };
    let id = |n: i64| RoomId::new(n);
    let task = |n: i64| TaskId::new(n);
    let project = |n: i64| Some(ProjectId::new(n));
    // Main, a project room (4, project 3), a task thread under it (7) and a subtask's
    // thread under that (8).
    let rooms = vec![
        room(1, None, None, None),
        room(4, Some(1), None, Some(3)),
        room(7, Some(4), Some(21), Some(3)),
        room(8, Some(7), Some(22), Some(3)),
    ];
    assert_eq!(
        task_sync_rooms(&rooms, task(21), project(3)),
        [id(7), id(4), RoomId::MAIN]
    );
    // A subtask's thread resolves up past its parent's thread to the project room.
    assert_eq!(
        task_sync_rooms(&rooms, task(22), None),
        [id(8), id(4), RoomId::MAIN]
    );
    // No thread (a worker's task): its project's room.
    assert_eq!(
        task_sync_rooms(&rooms, task(30), project(3)),
        [id(4), RoomId::MAIN]
    );
    // Neither thread nor project: only Main, which never gains a placeholder.
    assert_eq!(task_sync_rooms(&rooms, task(30), None), [RoomId::MAIN]);
    // A thread straight under Main has no project room to add.
    let rooms = vec![room(1, None, None, None), room(9, Some(1), Some(8), None)];
    assert_eq!(
        task_sync_rooms(&rooms, task(8), None),
        [id(9), RoomId::MAIN]
    );
}

#[test]
fn thread_frames_render_thread_focus_and_migrate_legacy_task_frames() {
    let t = Timestamp::new(100);
    let mut engine = FocusEngine::new(scope());
    let legacy_id = task_frame_id(12);
    let thread_id = thread_frame_id(RoomId::new(84));
    let frame =
        FocusFrame::new(legacy_id.clone(), scope(), "Audit", t).with_keywords(["t-12".to_owned()]);
    engine.create_frame(frame, true).unwrap();
    engine
        .add_step(FocusStep::new("task-12-step-1", "task-12", "Scan", t))
        .unwrap();

    let rendered_legacy = render_turn_context(&engine, 0, t).unwrap();
    assert!(
        rendered_legacy.contains("Active Focus: Audit [task-12]"),
        "{rendered_legacy}"
    );

    migrate_legacy_frame(&mut engine, &legacy_id, &thread_id).unwrap();
    assert!(engine.frame(&legacy_id).is_none());
    assert!(engine.frame(&thread_id).is_some());
    assert_eq!(
        engine.active_frame().map(|f| f.id.as_str()),
        Some("thread-84")
    );
    assert!(engine.steps().any(|s| s.frame_id == thread_id));

    let rendered_thread = render_turn_context(&engine, 0, t).unwrap();
    assert!(
        rendered_thread.contains("Active Thread Focus: Audit [thread-84]"),
        "{rendered_thread}"
    );
}
