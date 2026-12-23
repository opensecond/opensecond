//! Everything in flight (the state's `working`): each task being worked or waiting on the
//! owner (or stalled with an owner-actionable placement/start failure), and each runner thread
//! running that no task covers. Its state derives from live facts, never from stale intent.

use opensecond_api as api;
use opensecond_api::task_live::IdleCode;
use opensecond_api::tasks::{AskKind, Issue, TaskStatus};
use opensecond_api::work::{Waiting, WaitingDeadline, WorkKind, WorkRow, WorkState};

/// The order rows come in, by state.
const ORDER: [&str; 9] = [
    "waiting",
    "running",
    "queued",
    "between",
    "stuck",
    "limit",
    "stalled",
    "scheduled",
    "stopped",
];

fn clean(text: Option<&str>) -> Option<String> {
    let text = text?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.chars().take(220).collect())
}

fn state_word(state: &WorkState) -> String {
    serde_json::to_value(state)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Whether an issue's idle diagnostic represents an owner-actionable hard failure.
#[must_use]
pub(crate) fn is_actionable_failure(issue: &Issue) -> bool {
    issue
        .live
        .as_ref()
        .and_then(|l| l.idle.as_ref())
        .is_some_and(|idle| {
            matches!(
                idle.code,
                IdleCode::PlacementFailed
                    | IdleCode::StartDeadlineExceeded
                    | IdleCode::HutOffline
                    | IdleCode::AgentDisabled
            )
        })
}

/// Projects in-flight work rows from `issues` and `threads`.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "single cohesive projection over issues and runner threads"
)]
pub fn working(issues: &[Issue], threads: &[api::threads::CodingThread]) -> Vec<WorkRow> {
    let mut rows = Vec::new();
    for t in issues {
        let assistant = t.owner == opensecond_core::task::wire::ASSISTANT;
        let queued_work = t.status == TaskStatus::Todo
            && assistant
            && !t.tracked
            && t.body.as_deref().is_some_and(|b| !b.trim().is_empty());
        let in_flight =
            t.status == TaskStatus::Waiting || t.status == TaskStatus::Working || queued_work;
        if !in_flight || t.kind.as_deref() == Some("finding") {
            continue;
        }
        if t.parent.is_some() && t.status == TaskStatus::Working {
            continue;
        }
        let now = t.live.as_ref();
        let live_state = now.map_or_default(|l| l.state.as_str());
        let asks = t.status == TaskStatus::Waiting || live_state == "waiting";
        let waits_on_agent = asks && t.agent.is_some() && t.decision.is_none();
        let failed = is_actionable_failure(t);
        let state = if waits_on_agent {
            WorkState::Between
        } else if asks {
            WorkState::Waiting
        } else if live_state == "running" {
            WorkState::Running
        } else if failed {
            WorkState::Stalled
        } else if live_state == "queued" || queued_work {
            WorkState::Queued
        } else if live_state == "between" {
            WorkState::Between
        } else if live_state == "stalled" {
            WorkState::Stalled
        } else if live_state == "scheduled" {
            WorkState::Scheduled
        } else {
            WorkState::Stopped
        };
        let waiting = state == WorkState::Waiting;
        let failure_msg = now
            .and_then(|l| l.idle.as_ref())
            .map(|idle| idle.message.clone());
        let who = match &state {
            WorkState::Waiting if assistant => "You, then the assistant carries on".to_owned(),
            WorkState::Waiting => "You".to_owned(),
            WorkState::Between if asks => {
                format!("Waiting on {}", t.agent.as_deref().unwrap_or("its agent"))
            }
            WorkState::Stalled if failed => "Action needed".to_owned(),
            WorkState::Stalled => "Nothing running".to_owned(),
            WorkState::Between => now.and_then(|l| l.waiting_on.as_deref()).map_or_else(
                || "Between turns".to_owned(),
                |what| {
                    if now.is_some_and(|l| l.blocked) {
                        format!("Blocked: {what}")
                    } else {
                        format!("Waiting on {what}")
                    }
                },
            ),
            WorkState::Scheduled => "Scheduled to start".to_owned(),
            _ if now.and_then(|l| l.run.as_ref()).is_some() => {
                let run = now.and_then(|l| l.run.as_ref());
                format!(
                    "A session on {}",
                    run.and_then(|r| r.place.clone()).unwrap_or_default()
                )
            }
            _ if !assistant => "You".to_owned(),
            _ if t.status == TaskStatus::Todo => "Scheduled on an available runner".to_owned(),
            _ if t.tracked => "Done elsewhere · the assistant follows".to_owned(),
            _ => "You and the assistant, talking it through".to_owned(),
        };
        let progress = match &t.sub {
            Some(sub) => Some(format!("{}/{} done", sub.done, sub.total)),
            None => t.total.filter(|n| *n != 0).map(|total| {
                format!(
                    "{}/{total} {}",
                    t.progress.unwrap_or(0),
                    t.unit.as_deref().unwrap_or("")
                )
                .trim_end()
                .to_owned()
            }),
        };
        let line = if waiting {
            clean(
                t.decision
                    .as_ref()
                    .map(|d| d.question.as_str())
                    .or(t.last.as_deref()),
            )
        } else if failed {
            clean(failure_msg.as_deref())
        } else {
            clean(
                t.last
                    .as_deref()
                    .or_else(|| t.body.as_deref().and_then(|b| b.lines().next())),
            )
        };
        let at = match (&state, now.and_then(|l| l.since.clone())) {
            (WorkState::Running | WorkState::Between, Some(since)) => Some(since),
            _ => Some(t.updated.clone()),
        };
        let need =
            t.decision
                .as_ref()
                .and_then(|d| d.kind.clone())
                .unwrap_or(if t.decision.is_some() {
                    AskKind::Choose
                } else {
                    AskKind::Do
                });
        let deadline = t
            .decide_by
            .clone()
            .into_iter()
            .chain(t.deadline.clone())
            .min();
        rows.push(WorkRow {
            id: api::ids::WorkId::from(format!("task:{}", t.id.get())),
            area: None,
            thumb: None,
            reply: None,
            kind: WorkKind::Task,
            task: Some(t.id),
            machine: None,
            thread: None,
            title: t.title.clone(),
            pid: t.pid,
            who,
            state,
            progress,
            line,
            at,
            eta: t.eta.clone(),
            ask: None,
            last: clean(t.last.as_deref()),
            action: if waiting {
                t.action.clone()
            } else if failed {
                failure_msg
            } else {
                None
            },
            options: if waiting {
                t.decision.as_ref().map(|d| d.options.clone())
            } else {
                None
            },
            draft: waiting
                && t.decision
                    .as_ref()
                    .is_some_and(|d| d.draft.as_deref().is_some_and(|d| !d.is_empty())),
            waiting: waiting.then(|| Waiting {
                need,
                asked: t
                    .decision
                    .as_ref()
                    .and_then(|d| d.asked.clone())
                    .or_else(|| Some(t.updated.clone())),
                checked: t
                    .decision
                    .as_ref()
                    .and_then(|d| d.checked.clone())
                    .or_else(|| Some(t.updated.clone())),
                deadline: Some(WaitingDeadline {
                    decide_by: deadline,
                    hard_by: t.hard_deadline,
                }),
                urgency: t
                    .decision
                    .as_ref()
                    .and_then(|d| d.urgency.clone())
                    .or_else(|| {
                        Some(crate::services::needs_you_digest::urgency_to_api(
                            opensecond_core::needs_you::classify_ask_urgency(
                                opensecond_core::needs_you::AskUrgencyInput {
                                    kind: t
                                        .decision
                                        .as_ref()
                                        .and_then(|d| d.kind.as_ref())
                                        .map(AskKind::as_str),
                                    priority: t.priority,
                                    hard_deadline: t.hard_deadline,
                                    decide_by_days: None,
                                    blocks_active_work: assistant,
                                    paused: false,
                                },
                            ),
                        ))
                    }),
            }),
            paused: false,
        });
    }
    for th in threads.iter().filter(|th| th.parent.is_none()) {
        let state = match th.status.as_str() {
            "running" => WorkState::Running,
            "waiting" => WorkState::Waiting,
            _ => continue,
        };
        let waiting = state == WorkState::Waiting;
        rows.push(WorkRow {
            id: api::ids::WorkId::from(format!("thread:{}", th.id)),
            area: None,
            thumb: None,
            reply: None,
            kind: WorkKind::Thread,
            task: None,
            machine: Some(th.machine.clone()),
            thread: Some(th.id.clone()),
            title: th.title.clone(),
            pid: None,
            who: format!(
                "A thread on {}",
                serde_json::to_value(&th.machine)
                    .unwrap_or_default()
                    .as_str()
                    .unwrap_or("its machine")
            ),
            state,
            progress: None,
            line: clean(th.last.as_deref()),
            at: Some(th.updated_at.clone()),
            eta: None,
            ask: clean(th.ask.as_deref()),
            last: clean(th.last.as_deref()),
            action: waiting.then(|| "Answer it in its session".to_owned()),
            options: None,
            draft: false,
            waiting: waiting.then(|| Waiting {
                need: AskKind::Do,
                asked: Some(th.updated_at.clone()),
                checked: Some(th.updated_at.clone()),
                deadline: None,
                urgency: Some(api::needs_you::UrgencyTier::Soon),
            }),
            paused: false,
        });
    }
    rows.sort_by(|a, b| {
        let rank = |r: &WorkRow| {
            ORDER
                .iter()
                .position(|s| *s == state_word(&r.state))
                .unwrap_or(ORDER.len())
        };
        rank(a).cmp(&rank(b)).then_with(|| {
            let at = |r: &WorkRow| r.at.as_ref().map_or_default(|t| t.as_str().to_owned());
            at(b).cmp(&at(a))
        })
    });
    rows
}
