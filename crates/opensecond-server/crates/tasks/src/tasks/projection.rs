//! Canonical `opensecond-core::supervise` projection helpers for shaped task issues.

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_api as api;
use opensecond_api::execution::{
    AttentionSurface as ApiAttentionSurface, ExecutionActivity as ApiExecutionActivity,
    SuperviseWorkState as ApiWorkState, ThreadGroup as ApiThreadGroup,
    ThreadState as ApiThreadState, ThreadStatus as ApiThreadStatus,
};
use opensecond_api::task_filter::TaskState;
use opensecond_api::tasks::Issue;
use opensecond_core::agents::Agent;
use opensecond_core::execution as rule;
use opensecond_core::supervise::{self, LiveWorkProjection, SupervisionTree, TaskProjectionInput};
use opensecond_core::task::wire::ASSISTANT;
use opensecond_server_foundation::convert::task_from_api;

/// Builds a tolerant [`SupervisionTree`] from domain [`Agent`] records.
pub(crate) fn build_agent_tree_from_core(agents: &[Agent]) -> SupervisionTree {
    let inputs = agents.iter().map(supervise::agent_to_supervise_input);
    supervise::build_supervision_tree_for_state(inputs)
}

/// Resolves an `issue.agent` label (which may hold a configured agent's name or id) to its id.
fn resolve_agent_id<'a>(
    raw: Option<&'a str>,
    name_to_id: &'a BTreeMap<String, String>,
) -> Option<&'a str> {
    let label = raw.map(str::trim).filter(|s| !s.is_empty())?;
    name_to_id.get(label).map(String::as_str).or(Some(label))
}

fn api_work_state(state: &supervise::WorkState) -> ApiWorkState {
    ApiWorkState::from(state.name())
}

fn api_thread_group(group: supervise::ThreadGroup) -> ApiThreadGroup {
    ApiThreadGroup::from(group.as_str())
}

fn api_thread_state(state: supervise::ThreadState) -> ApiThreadState {
    ApiThreadState::from(state.as_str())
}

fn api_surface(surface: supervise::AttentionSurface) -> ApiAttentionSurface {
    ApiAttentionSurface::from(surface.as_str())
}

fn api_thread_status(status: supervise::ThreadStatus) -> ApiThreadStatus {
    ApiThreadStatus::from(status.as_str())
}

fn api_execution_activity(activity: supervise::ExecutionActivity) -> ApiExecutionActivity {
    ApiExecutionActivity::from(activity.as_str())
}

fn api_thread_phase(
    phase: &opensecond_core::thread_phase::ThreadPhaseMeta,
) -> api::execution::ThreadPhase {
    api::execution::ThreadPhase {
        kind: api::execution::ThreadPhaseKind::from(phase.kind.as_str()),
        label: phase.label.clone(),
        progress: phase.progress.map(|p| api::execution::ThreadPhaseProgress {
            done: p.done,
            total: p.total,
        }),
    }
}

fn instant(at: &api::time::Timestamp) -> Option<Timestamp> {
    at.as_str().parse().ok()
}

fn is_issue_parked(issue: &Issue, now: Timestamp) -> bool {
    let Some(raw) = issue.parked_until.as_deref() else {
        return false;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Ok(ts) = trimmed.parse::<Timestamp>() {
        return ts > now;
    }
    // Compare calendar days (`YYYY-MM-DD`) lexicographically against UTC date of `now`.
    let today = now.to_string();
    let today_day = today.get(..10).unwrap_or(today.as_str());
    trimmed.get(..10).unwrap_or(trimmed) > today_day
}

fn is_issue_active_runner(issue: &Issue) -> bool {
    let Some(live) = issue.live.as_ref() else {
        return false;
    };
    issue.status == api::tasks::TaskStatus::Working
        && (live.watch.is_some()
            || supervise::is_active_runner_marker(
                live.runner.as_deref(),
                Some(live.state.as_str()),
            ))
}

fn project_issue(
    tree: &SupervisionTree,
    issue: &Issue,
    agent_id: Option<&str>,
    now: Timestamp,
) -> LiveWorkProjection {
    let live = issue.live.as_ref();
    let run = live.and_then(|l| l.run.as_ref());
    let plan = issue.plan.as_ref().map(|p| (p.done, p.total));
    let has_run = run.is_some();
    let active_runner = is_issue_active_runner(issue);
    let waiting_children = issue
        .sub
        .as_ref()
        .map_or_default(|s| s.waiting.iter().copied().map(task_from_api).collect());
    let policy = if run.is_some_and(|r| r.worker) {
        Some(rule::ExecutionPolicy::Guarded)
    } else if run.and_then(|r| r.session.as_ref()).is_some_and(|s| {
        s.as_ref()
            .starts_with(opensecond_core::task::wire::RUNNER_SESSION_PREFIX)
    }) {
        Some(rule::ExecutionPolicy::Coding)
    } else if issue.owner == ASSISTANT {
        Some(rule::ExecutionPolicy::Guarded)
    } else {
        Some(rule::ExecutionPolicy::Direct)
    };
    let since = live
        .and_then(|l| {
            l.since
                .as_ref()
                .or_else(|| run.and_then(|r| r.started.as_ref()))
        })
        .and_then(instant);
    let system_start_failure = issue.status == api::tasks::TaskStatus::Waiting
        && super::working::is_system_start_failure_issue(issue);
    let input = TaskProjectionInput {
        task_id: task_from_api(issue.id),
        parent_task_id: issue.parent.map(task_from_api),
        status: if system_start_failure {
            "working"
        } else {
            issue.status.as_str()
        },
        live_state: if system_start_failure {
            Some("stalled")
        } else {
            live.map(|l| l.state.as_str())
        },
        archived: issue.section == Some(TaskState::Archived),
        parked: is_issue_parked(issue, now),
        has_pending_approval: false,
        room_busy: false,
        has_tool_step: false,
        assistant: issue.owner == ASSISTANT,
        agent_id,
        plan,
        plan_step: issue
            .plan
            .as_ref()
            .and_then(|p| p.current.as_ref())
            .map(|c| c.title.as_str()),
        doing: live.and_then(|l| l.doing.as_deref()),
        runner: live.and_then(|l| l.runner.as_deref()),
        has_watch: live.is_some_and(|l| l.watch.is_some()),
        has_run,
        active_runner,
        policy,
        place: run.and_then(|r| r.place.as_deref()),
        action: if system_start_failure {
            None
        } else {
            issue.action.as_deref()
        },
        decision_question: if system_start_failure {
            None
        } else {
            issue.decision.as_ref().map(|d| d.question.as_str())
        },
        last: issue.last.as_deref(),
        replies: None,
        waiting_children,
        done_at: issue.done_at.as_ref().and_then(instant),
        since,
        updated: instant(&issue.updated).unwrap_or(now),
        blocked: live.is_some_and(|l| l.blocked)
            || issue.plan.as_ref().is_some_and(|p| p.blocker.is_some()),
        waiting_on: if system_start_failure {
            Some("Main")
        } else {
            live.and_then(|l| l.waiting_on.as_deref())
        },
    };
    supervise::project_task(tree, &input, now)
}

/// Applies canonical supervision fields onto `issue.live` when `issue.live` is present.
pub(crate) fn apply_issue_projection(
    tree: &SupervisionTree,
    name_to_id: &BTreeMap<String, String>,
    issue: &mut Issue,
    now: Timestamp,
) {
    if issue.live.is_none() {
        return;
    }
    let agent_id = resolve_agent_id(issue.agent.as_deref(), name_to_id);
    let projection = project_issue(tree, issue, agent_id, now);
    if let Some(live) = issue.live.as_mut() {
        live.work_state = Some(api_work_state(&projection.work_state));
        live.thread_state = Some(api_thread_state(projection.thread_state));
        live.thread_group = Some(api_thread_group(projection.thread_group));
        live.surface = Some(api_surface(projection.surface));
        live.drawer_lead = projection.drawer_lead;
        live.status_label = Some(projection.status_label);
        live.status_summary = Some(projection.status_summary);
        live.thread_status = Some(api_thread_status(projection.thread_status));
        live.execution_activity = Some(api_execution_activity(projection.execution_activity));
        live.phase = Some(api_thread_phase(&projection.phase));
    }
}
