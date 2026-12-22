//! Idempotent Focus hygiene: clears legacy heuristic noise (raw-slice candidates, frames
//! auto-promoted from them, empty task placeholders) and keeps the visible candidate list to
//! the few freshest, most confident semantic suggestions.
//!
//! Runs on every load of a room's Focus state and on demand (`POST /rooms/{id}/sweep`).
//! Frames that are pinned, carry steps, or parent other frames are never removed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use opensecond_core::durable::focus_item_to_work_item;
use opensecond_core::task::{Status as CoreTaskStatus, TaskId};
use opensecond_durable::{
    DurableSnapshot, ReconcileAction, ReconcilePolicy, apply_plan, reconcile,
};
use opensecond_focus::{
    EdgeKind, FocusEngine, FocusError, FocusStatus, FrameId, NodeRef, StepId, Timestamp,
};
use serde::{Deserialize, Serialize};

pub(crate) use crate::dto::FocusSweepReport;

/// Most unpromoted candidates a room keeps.
pub(crate) const MAX_VISIBLE_CANDIDATES: usize = 5;

/// Unreinforced candidates expire after this long.
pub(crate) const CANDIDATE_TTL_SECS: i64 = 3 * 24 * 60 * 60;

/// Prefix `opensecond_focus` gives frames promoted from a candidate without an explicit id —
/// every frame the old word-slicing extractor promoted.
const LEGACY_PROMOTED_PREFIX: &str = "frame-cand-";

/// Prefix of frames promoted from semantic readings.
pub(crate) const SEMANTIC_FRAME_PREFIX: &str = "focus-";

/// Exact acknowledgements a frame title must never be.
const ACK_TITLES: &[&str] = &[
    "yes",
    "yes please",
    "yeah",
    "yep",
    "ok",
    "okay",
    "sure",
    "thanks",
    "thank you",
    "sounds good",
    "looks good",
    "lgtm",
    "got it",
    "perfect",
    "great",
    "nice",
    "cool",
    "done",
    "go ahead",
    "do it",
    "continue",
    "no",
    "no thanks",
];

/// What the semantic extractor stored beside a candidate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct CandidateMeta {
    pub(crate) candidate_id: String,
    pub(crate) confidence: f32,
    pub(crate) goal_summary: String,
    pub(crate) steps: Vec<String>,
}

pub(crate) fn is_ack_title(title: &str) -> bool {
    let norm = title
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    norm.is_empty() || ACK_TITLES.contains(&norm.as_str())
}

fn parse_task_id(id: &str) -> Option<TaskId> {
    id.strip_prefix("task-")
        .filter(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|rest| rest.parse::<i64>().ok())
        .map(TaskId::new)
}

pub(crate) fn parse_thread_id(id: &str) -> Option<opensecond_core::RoomId> {
    id.strip_prefix("thread-")
        .filter(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|rest| rest.parse::<i64>().ok())
        .map(opensecond_core::RoomId::new)
}

fn is_work_frame(id: &str) -> bool {
    parse_thread_id(id).is_some() || parse_task_id(id).is_some()
}

fn resolve_frame_task_id(
    id: &str,
    room_to_task: &HashMap<opensecond_core::RoomId, TaskId>,
) -> Option<TaskId> {
    parse_task_id(id)
        .or_else(|| parse_thread_id(id).and_then(|rid| room_to_task.get(&rid).copied()))
}

fn is_legacy_task_step(id: &str) -> bool {
    id.strip_prefix("task-")
        .and_then(|rest| rest.strip_suffix("-plan"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Sweeps `engine` in place. `meta` holds the semantic candidates' metadata by candidate id;
/// a candidate without it was made by the old extractor.
pub(crate) fn sweep_engine(
    engine: &mut FocusEngine,
    meta: &HashMap<String, CandidateMeta>,
    now: Timestamp,
) -> Result<FocusSweepReport, FocusError> {
    let mut snap = engine.export_snapshot();
    let mut report = FocusSweepReport::default();

    let before = snap.candidates.len();
    snap.candidates.retain(|c| meta.contains_key(c.id.as_str()));
    report.legacy_candidates = before - snap.candidates.len();

    let before = snap.candidates.len();
    snap.candidates
        .retain(|c| now.as_secs() - c.last_seen_at.as_secs() <= CANDIDATE_TTL_SECS);
    report.expired_candidates = before - snap.candidates.len();

    if snap.candidates.len() > MAX_VISIBLE_CANDIDATES {
        let confidence = |id: &str| meta.get(id).map_or(0.0, |m| m.confidence);
        snap.candidates.sort_by(|a, b| {
            confidence(b.id.as_str())
                .total_cmp(&confidence(a.id.as_str()))
                .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
                .then_with(|| a.id.cmp(&b.id))
        });
        report.capped_candidates = snap.candidates.len() - MAX_VISIBLE_CANDIDATES;
        snap.candidates.truncate(MAX_VISIBLE_CANDIDATES);
    }

    let legacy_steps: BTreeSet<StepId> = snap
        .steps
        .iter()
        .filter(|s| is_legacy_task_step(s.id.as_str()))
        .map(|s| s.id.clone())
        .collect();
    report.legacy_task_steps = legacy_steps.len();
    snap.steps.retain(|s| !legacy_steps.contains(&s.id));

    let framed_steps: BTreeSet<&FrameId> = snap.steps.iter().map(|s| &s.frame_id).collect();
    let mut doomed: BTreeSet<FrameId> = BTreeSet::new();
    for frame in &snap.frames {
        if frame.pinned || framed_steps.contains(&frame.id) {
            continue;
        }
        let id = frame.id.as_str();
        if is_work_frame(id) {
            report.placeholder_task_frames += 1;
            doomed.insert(frame.id.clone());
        } else if id.starts_with(LEGACY_PROMOTED_PREFIX) || is_ack_title(&frame.title) {
            report.legacy_frames += 1;
            doomed.insert(frame.id.clone());
        }
    }
    // A frame parenting a kept frame stays: its progress rolls up from the child.
    let parents: BTreeSet<FrameId> = snap
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Dominance)
        .filter_map(|e| match (&e.from, &e.to) {
            (NodeRef::Frame(parent), NodeRef::Frame(child)) if !doomed.contains(child) => {
                Some(parent.clone())
            }
            _ => None,
        })
        .collect();
    for parent in &parents {
        if doomed.remove(parent) {
            if is_work_frame(parent.as_str()) {
                report.placeholder_task_frames -= 1;
            } else {
                report.legacy_frames -= 1;
            }
        }
    }

    if !report.changed() {
        let _ = prune_terminal_focus_stack(engine, &HashMap::new(), &HashMap::new(), now)?;
        return Ok(report);
    }

    snap.frames.retain(|f| !doomed.contains(&f.id));
    snap.steps.retain(|s| !doomed.contains(&s.frame_id));
    let live_steps: BTreeSet<StepId> = snap.steps.iter().map(|s| s.id.clone()).collect();
    let node_live = |node: &NodeRef| match node {
        NodeRef::Frame(id) => !doomed.contains(id),
        NodeRef::Step(id) => live_steps.contains(id),
    };
    snap.edges
        .retain(|e| node_live(&e.from) && node_live(&e.to));
    snap.stack.retain(|id| !doomed.contains(id));
    normalize_focus_stack_statuses(&mut snap);

    *engine = FocusEngine::from_snapshot(snap)?;
    let _ = prune_terminal_focus_stack(engine, &HashMap::new(), &HashMap::new(), now)?;
    Ok(report)
}

fn normalize_focus_stack_statuses(snap: &mut opensecond_focus::FocusSnapshot) {
    let top = snap.stack.last().cloned();
    for frame in &mut snap.frames {
        if Some(&frame.id) == top.as_ref() {
            frame.status = FocusStatus::Active;
        } else if frame.status == FocusStatus::Active {
            frame.status = FocusStatus::Suspended;
        }
    }
}

/// Prunes terminal (`Done` / `Canceled` / `Completed` / `Archived`) frames from `engine`'s
/// active and suspended return stack via [`opensecond_durable::reconcile()`]
/// (`ReconcileAction::PruneTerminalFromFocus`).
///
/// Frame metadata and DAG steps are retained on `snap.frames` for history/rollup, while the
/// terminal frames are removed from `snap.stack` and updated to `Completed` / `Archived`.
pub(crate) fn prune_terminal_focus_stack(
    engine: &mut FocusEngine,
    task_statuses: &HashMap<TaskId, CoreTaskStatus>,
    room_to_task: &HashMap<opensecond_core::RoomId, TaskId>,
    now: Timestamp,
) -> Result<Vec<FrameId>, FocusError> {
    if engine.focus_stack().is_empty() {
        return Ok(Vec::new());
    }

    let mut durable_snap = DurableSnapshot::new();
    let mut by_work = BTreeMap::new();
    for frame_id in engine.focus_stack() {
        let frame = engine.frame(frame_id);
        let linked_status = resolve_frame_task_id(frame_id.as_str(), room_to_task)
            .and_then(|id| task_statuses.get(&id).copied());
        let frame_completed = frame.is_some_and(|f| f.status == FocusStatus::Completed);
        let frame_archived = frame.is_none_or(|f| f.status == FocusStatus::Archived);
        let created_at = frame.map_or(0, |f| u64::try_from(f.created_at.as_secs()).unwrap_or(0));
        let updated_at = frame.map_or(0, |f| u64::try_from(f.updated_at.as_secs()).unwrap_or(0));
        let Ok(item) = focus_item_to_work_item(
            frame_id.as_str(),
            linked_status,
            frame_completed,
            frame_archived,
            created_at,
            updated_at,
        ) else {
            continue;
        };
        let work_id = item.id.clone();
        if durable_snap.upsert_work(item).is_ok() {
            durable_snap.add_focus(work_id.clone());
            by_work.insert(work_id, frame_id.clone());
        }
    }

    let now_secs = u64::try_from(now.as_secs()).unwrap_or(0);
    let Ok(plan) = reconcile(&durable_snap, &ReconcilePolicy::default(), now_secs) else {
        return Ok(Vec::new());
    };
    if let Err(error) = apply_plan(&mut durable_snap, &plan, now_secs) {
        tracing::warn!(%error, "durable focus reconciliation plan failed to apply");
        return Ok(Vec::new());
    }

    let doomed: BTreeSet<FrameId> = plan
        .actions
        .iter()
        .filter_map(|action| match action {
            ReconcileAction::PruneTerminalFromFocus { work_id } => by_work.get(work_id).cloned(),
            _ => None,
        })
        .collect();
    if doomed.is_empty() {
        return Ok(Vec::new());
    }

    let mut snap = engine.export_snapshot();
    let pruned: Vec<FrameId> = snap
        .stack
        .iter()
        .filter(|id| doomed.contains(*id))
        .cloned()
        .collect();
    snap.stack.retain(|id| !doomed.contains(id));
    for frame in &mut snap.frames {
        if !doomed.contains(&frame.id) {
            continue;
        }
        match resolve_frame_task_id(frame.id.as_str(), room_to_task)
            .and_then(|id| task_statuses.get(&id).copied())
        {
            Some(CoreTaskStatus::Canceled) => {
                frame.status = FocusStatus::Archived;
                frame.updated_at = now;
            }
            Some(CoreTaskStatus::Done) => {
                frame.status = FocusStatus::Completed;
                frame.updated_at = now;
            }
            _ => {}
        }
    }
    normalize_focus_stack_statuses(&mut snap);
    *engine = FocusEngine::from_snapshot(snap)?;
    Ok(pruned)
}

#[cfg(test)]
mod tests {
    use opensecond_focus::{FocusFrame, FocusStep, ScopeId, StepStatus, TurnRecord};

    use super::*;

    fn scope() -> ScopeId {
        ScopeId::new("room:1")
    }

    #[test]
    fn ack_titles_are_recognized_regardless_of_case_and_punctuation() {
        assert!(is_ack_title("Yes please!"));
        assert!(is_ack_title("  okay "));
        assert!(!is_ack_title("Landing page redesign"));
    }

    #[test]
    fn sweep_keeps_pinned_stepped_and_parent_frames() -> Result<(), FocusError> {
        let mut engine = FocusEngine::new(scope());
        let t = Timestamp::new(100);
        engine.create_frame(
            FocusFrame::new(FrameId::new("frame-cand-x"), scope(), "Yes please", t),
            true,
        )?;
        engine.create_frame(
            FocusFrame::new(FrameId::new("frame-cand-y"), scope(), "Okay I like", t)
                .with_pinned(true),
            false,
        )?;
        engine.create_frame(
            FocusFrame::new(FrameId::new("task-7"), scope(), "Parent task", t),
            false,
        )?;
        engine.create_frame(
            FocusFrame::new(FrameId::new("task-8"), scope(), "Child task", t),
            false,
        )?;
        engine.add_step(FocusStep::new("task-8-step-1", "task-8", "Do it", t))?;
        engine.add_edge(
            opensecond_focus::FocusEdge::dominance("task-7", "task-8"),
            t,
        )?;
        engine.create_frame(
            FocusFrame::new(FrameId::new("task-9"), scope(), "Empty task", t),
            false,
        )?;

        let report = sweep_engine(&mut engine, &HashMap::new(), t)?;
        let ids: Vec<&str> = engine.frames().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, vec!["frame-cand-y", "task-7", "task-8"]);
        assert_eq!(report.legacy_frames, 1);
        assert_eq!(report.placeholder_task_frames, 1);
        assert!(engine.active_frame().is_none());

        let again = sweep_engine(&mut engine, &HashMap::new(), t)?;
        assert!(!again.changed());
        Ok(())
    }

    #[test]
    fn candidates_are_capped_by_confidence_and_expire() -> Result<(), FocusError> {
        let mut snap = FocusEngine::new(scope()).export_snapshot();
        let mut meta = HashMap::new();
        for i in 0..8_u8 {
            let id = format!("cand-{i}");
            snap.candidates.push(opensecond_focus::CandidateFrame {
                id: opensecond_focus::CandidateId::new(id.clone()),
                scope: scope(),
                provisional_title: format!("Workstream number {i}"),
                keywords: BTreeSet::new(),
                embedding: None,
                evidence_turns: vec![TurnRecord::new(
                    format!("t{i}"),
                    scope(),
                    "x",
                    Timestamp::new(1_000),
                )],
                reinforcements: 1,
                created_at: Timestamp::new(1_000),
                last_seen_at: Timestamp::new(1_000 + i64::from(i)),
            });
            if i != 0 {
                meta.insert(
                    id.clone(),
                    CandidateMeta {
                        candidate_id: id,
                        confidence: f32::from(i) / 10.0,
                        goal_summary: String::new(),
                        steps: Vec::new(),
                    },
                );
            }
        }
        let mut engine = FocusEngine::from_snapshot(snap)?;

        let report = sweep_engine(&mut engine, &meta, Timestamp::new(2_000))?;
        assert_eq!(report.legacy_candidates, 1);
        assert_eq!(report.capped_candidates, 2);
        let kept: BTreeSet<&str> = engine.candidates().map(|c| c.id.as_str()).collect();
        assert_eq!(
            kept,
            ["cand-3", "cand-4", "cand-5", "cand-6", "cand-7"]
                .into_iter()
                .collect()
        );

        let report = sweep_engine(
            &mut engine,
            &meta,
            Timestamp::new(2_000 + CANDIDATE_TTL_SECS),
        )?;
        assert_eq!(engine.candidates().count(), 0);
        assert_eq!(report.expired_candidates, 5);
        Ok(())
    }

    #[test]
    fn prune_terminal_focus_stack_removes_done_and_canceled_frames_via_bayt_durable()
    -> Result<(), FocusError> {
        let mut engine = FocusEngine::new(scope());
        let t = Timestamp::new(100);

        engine.create_frame(
            FocusFrame::new(FrameId::new("task-1"), scope(), "Done suspended task", t),
            true,
        )?;
        engine.add_step(
            FocusStep::new("task-1-step-1", "task-1", "All done", t).with_status(StepStatus::Done),
        )?;

        engine.create_frame(
            FocusFrame::new(
                FrameId::new("task-2"),
                scope(),
                "Canceled suspended task",
                t,
            ),
            true,
        )?;
        engine.add_step(FocusStep::new("task-2-step-1", "task-2", "Pending", t))?;

        engine.create_frame(
            FocusFrame::new(FrameId::new("task-3"), scope(), "Active working task", t),
            true,
        )?;
        engine.add_step(
            FocusStep::new("task-3-step-1", "task-3", "Doing now", t)
                .with_status(StepStatus::Doing),
        )?;

        assert_eq!(
            engine
                .focus_stack()
                .iter()
                .map(FrameId::as_str)
                .collect::<Vec<_>>(),
            vec!["task-1", "task-2", "task-3"]
        );

        let statuses = HashMap::from([
            (TaskId::new(1), CoreTaskStatus::Done),
            (TaskId::new(2), CoreTaskStatus::Canceled),
            (TaskId::new(3), CoreTaskStatus::Working),
        ]);
        let pruned = prune_terminal_focus_stack(
            &mut engine,
            &statuses,
            &HashMap::new(),
            Timestamp::new(200),
        )?;
        assert_eq!(pruned, vec![FrameId::new("task-1"), FrameId::new("task-2")]);
        assert_eq!(
            engine
                .focus_stack()
                .iter()
                .map(FrameId::as_str)
                .collect::<Vec<_>>(),
            vec!["task-3"]
        );
        assert_eq!(engine.active_frame().map(|f| f.id.as_str()), Some("task-3"));
        assert_eq!(
            engine.frame(&FrameId::new("task-1")).map(|f| f.status),
            Some(FocusStatus::Completed)
        );
        assert_eq!(
            engine.frame(&FrameId::new("task-2")).map(|f| f.status),
            Some(FocusStatus::Archived)
        );
        assert_eq!(
            engine.frame(&FrameId::new("task-3")).map(|f| f.status),
            Some(FocusStatus::Active)
        );

        // Fixed point: second reconciliation pass produces zero pruning actions.
        let again = prune_terminal_focus_stack(
            &mut engine,
            &statuses,
            &HashMap::new(),
            Timestamp::new(210),
        )?;
        assert_eq!(again, Vec::<FrameId>::new());
        Ok(())
    }
}
