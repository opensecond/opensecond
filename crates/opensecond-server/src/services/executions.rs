//! The state's `executions` (ADR 0044): the work going on as one list, from the state's own
//! `issues` and the runners' sessions, by `opensecond-core`'s rules ([`rule::task_state`],
//! [`rule::task_room`], [`rule::unify`]). The apps' live pill and each room's island read it, so
//! a task worked by a session shows once and in the room its thread sits in.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use opensecond_api as api;
use opensecond_api::execution::{
    AttentionSurface as ApiAttentionSurface, Execution, ExecutionActivity as ApiExecutionActivity,
    SuperviseWorkState as ApiWorkState, ThreadGroup as ApiThreadGroup,
    ThreadState as ApiThreadState, ThreadStatus as ApiThreadStatus,
};
use opensecond_api::task_filter::TaskState;
use opensecond_api::tasks::Issue;
use opensecond_api::work::RunnerSession;
use opensecond_core::RoomId;
use opensecond_core::agents::Agent;
use opensecond_core::execution::{self as rule, ExecutionState, SessionWork, TaskFacts, TaskWork};
use opensecond_core::room::Room;
use opensecond_core::supervise::{
    self, ExecutionProjectionContext, LiveWorkProjection, SessionProjectionInput,
    SupervisedAgentInput, SupervisionTree, TaskProjectionInput, ThreadProjectionInput,
    VisibilityOverride,
};
use opensecond_core::task::TaskId;
use opensecond_core::task::wire::ASSISTANT;
use opensecond_core::tree::RoomTree;

use crate::convert::{room_from_api, room_to_api, task_from_api, task_to_api, timestamp_to_api};

fn api_visibility_override(mode: Option<api::agents::AgentVisibilityMode>) -> VisibilityOverride {
    match mode {
        Some(api::agents::AgentVisibilityMode::HomeDirect) => VisibilityOverride::Pinned,
        Some(api::agents::AgentVisibilityMode::TeamDrawer) => VisibilityOverride::Hidden,
        Some(api::agents::AgentVisibilityMode::Auto) | None => VisibilityOverride::Auto,
    }
}

/// Builds a tolerant [`SupervisionTree`] from the state's [`api::agents::AgentRow`] entries.
pub(crate) fn build_agent_tree(agents: &[api::agents::AgentRow]) -> SupervisionTree {
    let inputs = agents.iter().map(|agent| SupervisedAgentInput {
        id: agent.id.as_str(),
        reports_to: agent
            .reports_to
            .as_ref()
            .map(api::ids::ConfiguredAgentId::as_str),
        role_tier: None,
        visibility_override: api_visibility_override(agent.visibility_mode),
    });
    supervise::build_supervision_tree_for_state(inputs)
}

/// Builds a tolerant [`SupervisionTree`] from domain [`Agent`] records.
pub(crate) fn build_agent_tree_from_core(agents: &[Agent]) -> SupervisionTree {
    let inputs = agents.iter().map(supervise::agent_to_supervise_input);
    supervise::build_supervision_tree_for_state(inputs)
}

/// Resolves an `issue.agent` label (which may hold a configured agent's name or id) to its id.
pub(crate) fn resolve_agent_id<'a>(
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

pub(crate) fn api_thread_phase(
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

struct BoundedFlags {
    has_pending_approval: bool,
    room_busy: bool,
    has_tool_step: bool,
}

fn issue_execution_policy(issue: &Issue) -> rule::ExecutionPolicy {
    let run = issue.live.as_ref().and_then(|l| l.run.as_ref());
    if run.is_some_and(|r| r.worker) {
        rule::ExecutionPolicy::Guarded
    } else if run.and_then(|r| r.session.as_ref()).is_some_and(|s| {
        s.as_ref()
            .starts_with(opensecond_core::task::wire::RUNNER_SESSION_PREFIX)
    }) {
        rule::ExecutionPolicy::Coding
    } else if issue.owner == ASSISTANT {
        rule::ExecutionPolicy::Guarded
    } else {
        rule::ExecutionPolicy::Direct
    }
}

fn bounded_task_input<'a>(
    room: &Room,
    issue: &'a Issue,
    agent_id: Option<&'a str>,
    flags: &BoundedFlags,
    replies: u32,
    now: Timestamp,
) -> TaskProjectionInput<'a> {
    let live = issue.live.as_ref();
    let run = live.and_then(|l| l.run.as_ref());
    let plan = issue.plan.as_ref().map(|p| (p.done, p.total));
    let waiting_children = issue
        .sub
        .as_ref()
        .map_or_default(|s| s.waiting.iter().copied().map(task_from_api).collect());
    let since = live
        .and_then(|l| {
            l.since
                .as_ref()
                .or_else(|| run.and_then(|r| r.started.as_ref()))
        })
        .and_then(instant);
    let system_start_failure = issue.status == api::tasks::TaskStatus::Waiting
        && opensecond_core::needs_you::is_system_start_failure_ask(
            issue.action.as_deref(),
            issue.decision.as_ref().and_then(|d| d.context.as_deref()),
        );
    TaskProjectionInput {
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
        archived: room.archived_at.is_some() || issue.section == Some(TaskState::Archived),
        parked: is_issue_parked(issue, now),
        has_pending_approval: flags.has_pending_approval
            && !matches!(
                issue.status,
                api::tasks::TaskStatus::Done | api::tasks::TaskStatus::Canceled
            ),
        room_busy: flags.room_busy,
        has_tool_step: flags.has_tool_step,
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
        has_run: run.is_some(),
        active_runner: is_issue_active_runner(issue),
        policy: Some(issue_execution_policy(issue)),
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
        replies: Some(replies),
        waiting_children,
        done_at: issue.done_at.as_ref().and_then(instant),
        since,
        updated: instant(&issue.updated).unwrap_or(room.created_at),
        blocked: live.is_some_and(|l| l.blocked)
            || issue.plan.as_ref().is_some_and(|p| p.blocker.is_some()),
        waiting_on: if system_start_failure {
            Some("Main")
        } else {
            live.and_then(|l| l.waiting_on.as_deref())
        },
    }
}

/// Projects a bounded Thread room (with optional Work facet and/or execution lease) into one
/// canonical [`LiveWorkProjection`] using `opensecond-supervise`.
#[expect(
    clippy::too_many_arguments,
    reason = "combines bounded room, optional work/session facets, live state, and supervision tree"
)]
pub(crate) fn project_bounded_thread(
    tree: &SupervisionTree,
    name_to_id: &BTreeMap<String, String>,
    room: &Room,
    issue: Option<&Issue>,
    session: Option<&RunnerSession>,
    has_pending_approval: bool,
    room_busy: bool,
    has_tool_step: bool,
    room_doing: Option<&str>,
    last_message: Option<&str>,
    replies: u32,
    now: Timestamp,
) -> LiveWorkProjection {
    let agent_id = issue.and_then(|i| resolve_agent_id(i.agent.as_deref(), name_to_id));
    let flags = BoundedFlags {
        has_pending_approval,
        room_busy,
        has_tool_step,
    };
    let task_input = issue.map(|i| bounded_task_input(room, i, agent_id, &flags, replies, now));
    let session_input = session.map(|s| SessionProjectionInput {
        session_id: s.id.as_ref(),
        status: s.status.as_str(),
        question: s.question.as_deref(),
        direct: s.direct,
        doing: s.doing.as_deref().or(s.status_line.as_deref()),
        place: Some(s.place.as_str()).filter(|p| !p.is_empty()),
        since: s.since.as_ref().and_then(instant),
        updated: instant(&s.updated_at).unwrap_or(now),
    });
    let updated = issue
        .and_then(|i| instant(&i.updated))
        .into_iter()
        .chain(session.and_then(|s| instant(&s.updated_at)))
        .chain(std::iter::once(room.created_at))
        .max()
        .unwrap_or(now);
    let parked = issue.is_some_and(|i| is_issue_parked(i, now));
    supervise::project_thread(
        tree,
        &ThreadProjectionInput {
            room_id: room.id,
            task: task_input,
            session: session_input,
            agent_id,
            archived: room.archived_at.is_some()
                || issue.is_some_and(|i| i.section == Some(TaskState::Archived)),
            parked,
            has_pending_approval,
            room_busy,
            has_tool_step,
            doing: room_doing,
            last_message,
            replies,
            updated,
        },
        now,
    )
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

/// Computes the canonical [`LiveWorkProjection`] for an [`Issue`] against `tree` at `now`.
#[cfg(test)]
pub(crate) fn project_issue(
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
        && opensecond_core::needs_you::is_system_start_failure_ask(
            issue.action.as_deref(),
            issue.decision.as_ref().and_then(|d| d.context.as_deref()),
        );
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
#[cfg(test)]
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

/// Copies canonical projection fields onto an [`api::task_thread::AnchorThread`] from its
/// [`Issue`], or computes them directly from the anchor's own summary fields.
#[cfg(test)]
pub(crate) fn apply_anchor_projection(
    tree: &SupervisionTree,
    name_to_id: &BTreeMap<String, String>,
    anchor: &mut api::task_thread::AnchorThread,
    issue: Option<&Issue>,
    now: Timestamp,
) {
    if let Some(live) = issue.and_then(|i| i.live.as_ref())
        && live.thread_group.is_some()
        && live.surface.is_some()
        && live.status_summary.is_some()
        && live.thread_status.is_some()
        && live.execution_activity.is_some()
        && live.phase.is_some()
    {
        anchor.thread_group.clone_from(&live.thread_group);
        anchor.surface.clone_from(&live.surface);
        anchor.status_summary.clone_from(&live.status_summary);
        anchor.thread_status.clone_from(&live.thread_status);
        anchor
            .execution_activity
            .clone_from(&live.execution_activity);
        anchor.phase.clone_from(&live.phase);
        return;
    }
    let projection = if let Some(issue) = issue {
        let agent_id = resolve_agent_id(issue.agent.as_deref(), name_to_id);
        project_issue(tree, issue, agent_id, now)
    } else {
        let plan = match (anchor.plan_done, anchor.plan_total) {
            (Some(done), Some(total)) if total > 0 => Some((done, total)),
            _ => None,
        };
        let input = TaskProjectionInput {
            task_id: task_from_api(anchor.task),
            parent_task_id: None,
            status: anchor.status.as_str(),
            live_state: anchor.live.as_ref().map(api::task_live::LiveState::as_str),
            archived: false,
            parked: false,
            has_pending_approval: false,
            room_busy: false,
            has_tool_step: false,
            assistant: true,
            agent_id: None,
            plan,
            plan_step: None,
            doing: None,
            runner: None,
            has_watch: false,
            has_run: false,
            active_runner: false,
            policy: Some(rule::ExecutionPolicy::Guarded),
            place: None,
            action: None,
            decision_question: None,
            last: None,
            replies: Some(anchor.replies),
            waiting_children: Vec::new(),
            done_at: None,
            since: None,
            updated: anchor.last_at.as_ref().and_then(instant).unwrap_or(now),
            blocked: false,
            waiting_on: None,
        };
        supervise::project_task(tree, &input, now)
    };
    anchor.thread_group = Some(api_thread_group(projection.thread_group));
    anchor.surface = Some(api_surface(projection.surface));
    anchor.status_summary = Some(projection.status_summary);
    anchor.thread_status = Some(api_thread_status(projection.thread_status));
    anchor.execution_activity = Some(api_execution_activity(projection.execution_activity));
    anchor.phase = Some(api_thread_phase(&projection.phase));
}

/// An instant the contract wrote.
fn instant(at: &api::time::Timestamp) -> Option<Timestamp> {
    at.as_str().parse().ok()
}

/// Where a runner session stands, from its status word: a turn under way, or a question for the
/// person; anything else (idle, completed, failed) is nothing live.
fn session_state(session: &RunnerSession) -> Option<ExecutionState> {
    match session.status.to_ascii_lowercase().as_str() {
        "running" | "working" | "busy" => Some(ExecutionState::Running),
        "queued" => Some(ExecutionState::Queued),
        "waiting" => Some(ExecutionState::Waiting),
        _ if session.question.is_some() => Some(ExecutionState::Waiting),
        _ => None,
    }
}

/// The room of a project: its top room (not a thread, not Main, not put away).
fn project_room(rooms: &[Room], project: Option<i64>) -> Option<RoomId> {
    let project = project?;
    rooms
        .iter()
        .find(|r| {
            r.task.is_none()
                && !r.is_main()
                && r.archived_at.is_none()
                && r.project.map(opensecond_core::task::ProjectId::get) == Some(project)
        })
        .map(|r| r.id)
}

/// A task as the rules read it, with its live state at `now`.
fn task_work(issue: &Issue, tree: &RoomTree, rooms: &[Room], now: Timestamp) -> TaskWork {
    let live = issue.live.as_ref();
    let run = live.and_then(|l| l.run.as_ref());
    let plan = issue.plan.as_ref().map(|p| (p.done, p.total));
    let has_run = run.is_some();
    let active_runner = issue.status == api::tasks::TaskStatus::Working
        && !has_run
        && live.is_some_and(|l| {
            l.watch.is_some()
                || supervise::is_active_runner_marker(l.runner.as_deref(), Some(l.state.as_str()))
        });
    let facts = TaskFacts {
        status: issue.status.as_str(),
        live: live.map(|l| l.state.as_str()),
        archived: issue.section == Some(TaskState::Archived),
        assistant: issue.owner == ASSISTANT,
        plan,
        done_at: issue.done_at.as_ref().and_then(instant),
        has_run,
        active_runner,
    };
    let doing = live.and_then(|l| l.doing.clone());
    let plan_step = issue
        .plan
        .as_ref()
        .and_then(|p| p.current.as_ref())
        .map(|c| c.title.clone());
    let step = if active_runner {
        doing.clone().or(plan_step)
    } else {
        plan_step
    };
    TaskWork {
        task: task_from_api(issue.id),
        key: issue.key.clone(),
        title: issue.title.clone(),
        parent: issue.parent.map(task_from_api),
        room: rule::task_room_with_channel(
            tree,
            issue.thread_room.map(room_from_api),
            issue.channel_id.map(room_from_api),
            project_room(rooms, issue.pid.map(api::ids::ProjectId::get)),
        ),
        thread_room: issue.thread_room.map(room_from_api),
        state: rule::task_state(&facts, now),
        assistant: facts.assistant,
        worker: run.is_some_and(|r| r.worker),
        session: run
            .and_then(|r| r.session.as_ref())
            .map(|s| s.as_ref().to_owned()),
        machine: run.map(|r| r.machine.as_str().to_owned()),
        place: run.and_then(|r| r.place.clone()),
        step,
        doing,
        plan,
        since: live
            .and_then(|l| {
                l.since
                    .as_ref()
                    .or_else(|| run.and_then(|r| r.started.as_ref()))
            })
            .and_then(instant),
        updated: instant(&issue.updated).unwrap_or(now),
    }
}

/// A runner session as the rules read it.
fn session_work(session: &RunnerSession, tree: &RoomTree, now: Timestamp) -> SessionWork {
    let room = room_from_api(session.thread_room.unwrap_or(session.room));
    SessionWork {
        id: session.id.as_ref().to_owned(),
        machine: session.machine.as_str().to_owned(),
        place: session.place.clone(),
        title: session.title.clone(),
        room: tree.root_room(room),
        thread_room: session.thread_room.map(room_from_api),
        tasks: session.tasks.iter().copied().map(task_from_api).collect(),
        direct: session.direct,
        state: session_state(session),
        doing: session
            .doing
            .clone()
            .or_else(|| session.status_line.clone()),
        since: session.since.as_ref().and_then(instant),
        updated: instant(&session.updated_at).unwrap_or(now),
    }
}

/// The contract's shape of one execution, enriched with canonical supervision fields.
fn to_api(e: rule::Execution, projection: LiveWorkProjection) -> Execution {
    Execution {
        id: e.id,
        policy: e.policy.as_str().into(),
        state: e.state.as_str().into(),
        task: e.task.map(task_to_api),
        key: e.key,
        session: e.session.map(api::ids::SessionId::from),
        room: room_to_api(e.room),
        title: e.title,
        step: e.step,
        machine: e.machine.map(api::ids::MachineId::new),
        place: e.place,
        plan_done: e.plan.map(|(done, _)| done),
        plan_total: e.plan.map(|(_, total)| total),
        since: e.since.map(timestamp_to_api),
        updated: timestamp_to_api(e.updated),
        work_state: Some(api_work_state(&projection.work_state)),
        thread_group: Some(api_thread_group(projection.thread_group)),
        thread_state: Some(api_thread_state(projection.thread_state)),
        surface: Some(api_surface(projection.surface)),
        drawer_lead: projection.drawer_lead,
        status_label: Some(projection.status_label),
        status_summary: Some(projection.status_summary),
        thread_id: e.thread_room.map(room_to_api),
        thread_status: Some(api_thread_status(projection.thread_status)),
        execution_activity: Some(api_execution_activity(projection.execution_activity)),
        phase: Some(api_thread_phase(&projection.phase)),
    }
}

/// The work going on at `now`, enriched with canonical `opensecond-supervise` projection fields
/// evaluated against `supervision_tree`.
pub(crate) fn executions_with_tree<'a>(
    issues: &[Issue],
    sessions: impl IntoIterator<Item = &'a RunnerSession>,
    rooms: &[Room],
    supervision_tree: &SupervisionTree,
    name_to_id: &BTreeMap<String, String>,
    now: Timestamp,
) -> Vec<Execution> {
    let room_tree = RoomTree::from_rooms(rooms);
    let sessions: Vec<SessionWork> = sessions
        .into_iter()
        .map(|s| session_work(s, &room_tree, now))
        .filter(|s| s.state.is_some())
        .collect();
    let named: BTreeSet<TaskId> = sessions.iter().flat_map(|s| s.tasks.clone()).collect();
    let issue_by_task: BTreeMap<i64, &Issue> = issues.iter().map(|i| (i.id.get(), i)).collect();
    let tasks: Vec<TaskWork> = issues
        .iter()
        .filter(|issue| issue.kind.as_deref() != Some("finding"))
        .map(|issue| task_work(issue, &room_tree, rooms, now))
        .filter(|t| t.state.is_some() || named.contains(&t.task))
        .collect();
    rule::unify(tasks, sessions)
        .into_iter()
        .map(|exec| {
            let issue = exec
                .task
                .filter(|_| exec.id.starts_with("task:"))
                .and_then(|tid| issue_by_task.get(&tid.get()).copied());
            let agent_id = issue.and_then(|i| resolve_agent_id(i.agent.as_deref(), name_to_id));
            let done_at = issue.and_then(|i| i.done_at.as_ref()).and_then(instant);
            let ctx = ExecutionProjectionContext {
                parent_task_id: issue.and_then(|i| i.parent.map(task_from_api)),
                agent_id,
                active_runner: issue.is_some_and(is_issue_active_runner),
                has_run: issue
                    .and_then(|i| i.live.as_ref())
                    .is_some_and(|l| l.run.is_some()),
                assistant: issue.map(|i| i.owner == ASSISTANT),
                action: issue.and_then(|i| i.action.as_deref()),
                decision_question: issue
                    .and_then(|i| i.decision.as_ref())
                    .map(|d| d.question.as_str()),
                done_at,
                last: issue.and_then(|i| i.last.as_deref()),
            };
            let mut projection = supervise::project_execution(supervision_tree, &exec, &ctx, now);
            if let Some(issue) = issue {
                let live = issue.live.as_ref();
                let plan_complete = issue
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.total > 0 && p.done >= p.total);
                let blocked = live.is_some_and(|l| l.blocked)
                    || issue.plan.as_ref().is_some_and(|p| p.blocker.is_some());
                projection.phase = opensecond_core::thread_phase::classify_thread_phase(
                    &opensecond_core::thread_phase::ThreadPhaseInput {
                        thread_state: projection.thread_state,
                        thread_status: projection.thread_status,
                        live_state: live.map(|l| l.state.as_str()),
                        archived: issue.section == Some(TaskState::Archived),
                        plan_complete,
                        blocked,
                        waiting_on: live.and_then(|l| l.waiting_on.as_deref()),
                        doing: live
                            .and_then(|l| l.doing.as_deref())
                            .or(exec.step.as_deref()),
                        plan_step: issue
                            .plan
                            .as_ref()
                            .and_then(|p| p.current.as_ref())
                            .map(|c| c.title.as_str()),
                    },
                );
            }
            to_api(exec, projection)
        })
        .collect()
}

/// The work going on at `now`, using a default single-owner supervision tree.
#[cfg(test)]
pub(crate) fn executions<'a>(
    issues: &[Issue],
    sessions: impl IntoIterator<Item = &'a RunnerSession>,
    rooms: &[Room],
    now: Timestamp,
) -> Vec<Execution> {
    let tree = build_agent_tree(&[]);
    let empty_names = BTreeMap::new();
    executions_with_tree(issues, sessions, rooms, &tree, &empty_names, now)
}

#[cfg(test)]
mod tests {
    use opensecond_api::execution::{ExecutionPolicy, ExecutionState};
    use opensecond_core::task::ProjectId;
    use serde_json::{Value, json};

    use super::*;

    fn now() -> Timestamp {
        "2026-12-09T10:30:00Z".parse().unwrap()
    }

    fn room(id: i64, parent: Option<i64>, project: Option<i64>, task: Option<i64>) -> Room {
        Room {
            id: RoomId::new(id),
            name: format!("Room {id}"),
            created_at: now(),
            seen_at: None,
            seen_through: None,
            project: project.map(ProjectId::new),
            parent: parent.map(RoomId::new),
            task: task.map(TaskId::new),
            anchor: None,
            archived_at: None,
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
        }
    }

    /// Main, a project's room under it (as every room's parent is Main), and a task's thread in
    /// that room.
    fn rooms() -> Vec<Room> {
        vec![
            room(1, None, None, None),
            room(14, Some(1), Some(12), None),
            room(17, Some(14), None, Some(5348)),
        ]
    }

    fn issue(id: i64, extra: &Value) -> Issue {
        let mut base = json!({
            "id": id, "key": format!("T-{id}"), "title": format!("Task {id}"),
            "owner": "assistant", "status": "working", "priority": 0, "today": false,
            "updated": "2026-12-09T10:00:00Z",
        });
        if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
            base.extend(extra.clone());
        }
        serde_json::from_value(base).unwrap()
    }

    fn session(id: &str, extra: &Value) -> RunnerSession {
        let mut base = json!({
            "id": id, "machine": "pc", "title": format!("Session {id}"), "project": "",
            "status": "running", "updatedAt": "2026-12-09T10:20:00Z", "place": "Linux PC",
            "doing": "Running: cargo nextest run", "direct": false, "tasks": [], "room": 1,
        });
        if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
            base.extend(extra.clone());
        }
        serde_json::from_value(base).unwrap()
    }

    fn running_on(session: &str) -> Value {
        json!({ "live": { "state": "running", "run": {
            "machine": "pc", "place": "Linux PC", "thread": session, "title": null,
            "worker": false, "requested": null, "started": "2026-12-09T10:10:00Z",
            "session": session,
        } } })
    }

    #[test]
    fn a_task_worked_by_a_runner_session_shows_once_in_its_threads_room() {
        let mut extra = running_on("r-ab12");
        extra["threadRoom"] = json!(17);
        extra["pid"] = json!(12);
        extra["plan"] = json!({ "done": 2, "total": 7, "current": null });
        let issues = [issue(5348, &extra)];
        let sessions = [session("r-ab12", &json!({ "tasks": [5348] }))];
        let list = executions(&issues, &sessions, &rooms(), now());
        assert_eq!(list.len(), 1, "{list:?}");
        let e = &list[0];
        assert_eq!(e.id, "task:5348");
        assert_eq!(e.policy, ExecutionPolicy::Coding);
        assert_eq!(e.state, ExecutionState::Running);
        assert_eq!(e.room.get(), 14, "the project's room, not Main");
        assert_eq!(e.step.as_deref(), Some("Running: cargo nextest run"));
        assert_eq!((e.plan_done, e.plan_total), (Some(2), Some(7)));
        assert_eq!(e.place.as_deref(), Some("Linux PC"));
    }

    #[test]
    fn a_task_with_no_thread_lives_in_its_projects_room() {
        let mut extra = running_on("w-9");
        extra["pid"] = json!(12);
        extra["live"]["run"]["worker"] = json!(true);
        extra["live"]["run"]["machine"] = json!("worker");
        let list = executions(&[issue(9, &extra)], [], &rooms(), now());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].room.get(), 14);
        assert_eq!(list[0].policy, ExecutionPolicy::Guarded);
        assert_eq!(list[0].session.as_ref().map(AsRef::as_ref), Some("w-9"));
    }

    #[test]
    fn the_persons_own_session_shows_in_its_room_and_idle_ones_dont() {
        let sessions = [
            session("r-1", &json!({ "direct": true, "room": 14 })),
            session("r-2", &json!({ "status": "completed" })),
            session(
                "r-3",
                &json!({ "status": "completed", "question": "Which branch?" }),
            ),
        ];
        let mine = [session("r-1", &json!({ "direct": true, "room": 14 }))];
        let list = executions(&[], sessions.iter().chain(&mine), &rooms(), now());
        let ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            ["session:r-1", "session:r-3"],
            "deduped, idle left out"
        );
        assert_eq!(list[0].policy, ExecutionPolicy::Direct);
        assert_eq!(list[0].room.get(), 14);
        assert_eq!(list[1].state, ExecutionState::Waiting);
    }

    #[test]
    fn findings_and_quiet_tasks_are_left_out() {
        let issues = [
            issue(
                1,
                &json!({ "kind": "finding", "live": { "state": "running" } }),
            ),
            issue(2, &json!({ "status": "todo" })),
            issue(3, &json!({ "status": "waiting" })),
        ];
        let list = executions(&issues, [], &rooms(), now());
        let ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["task:3"]);
        assert_eq!(list[0].state, ExecutionState::Waiting);
    }

    #[test]
    fn active_runs_and_active_watch_or_unit_runners_stay_running_past_plan_completion() {
        let mut active_complete = running_on("r-complete");
        active_complete["plan"] = json!({ "done": 6, "total": 6, "current": null });
        active_complete["live"]["doing"] = json!("Running: final verification");

        let stale_complete = json!({
            "plan": { "done": 5, "total": 5, "current": null },
            "live": { "state": "running", "alarm": false, "doing": "Starting worker…" },
        });

        let watched = json!({
            "channelId": 14,
            "plan": { "done": 6, "total": 6, "current": null },
            "live": {
                "state": "scheduled",
                "alarm": false,
                "runner": "watch:12",
                "doing": "Watching: CI pipeline · waiting on checks",
                "watch": {
                    "id": 12,
                    "title": "CI pipeline",
                    "nextAt": "2026-12-09T10:35:00Z",
                    "every": 5.0,
                    "note": "waiting on checks",
                },
            },
        });

        let unit = json!({
            "channelId": 14,
            "live": {
                "state": "running",
                "alarm": false,
                "runner": "unit:deploy-job",
                "doing": "Unit: deploy-job",
            },
        });

        let issues = [
            issue(10, &active_complete),
            issue(11, &stale_complete),
            issue(12, &watched),
            issue(13, &unit),
        ];
        let list = executions(&issues, [], &rooms(), now());
        let by_id: BTreeMap<_, _> = list.iter().map(|e| (e.id.as_str(), e)).collect();

        assert_eq!(by_id["task:10"].state, ExecutionState::Running);
        assert_eq!(
            by_id["task:10"].step.as_deref(),
            Some("Running: final verification")
        );
        assert_eq!(by_id["task:11"].state, ExecutionState::Finished);
        assert_eq!(by_id["task:12"].state, ExecutionState::Running);
        assert_eq!(by_id["task:12"].room.get(), 14);
        assert_eq!(
            by_id["task:12"].step.as_deref(),
            Some("Watching: CI pipeline · waiting on checks")
        );
        assert_eq!(by_id["task:13"].state, ExecutionState::Running);
        assert_eq!(by_id["task:13"].room.get(), 14);
        assert_eq!(by_id["task:13"].step.as_deref(), Some("Unit: deploy-job"));
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies canonical projection fields across issues, executions, and anchors"
    )]
    fn canonical_supervision_fields_are_populated_on_executions_issues_and_anchors() {
        use opensecond_api::execution::{
            AttentionSurface, SuperviseWorkState, ThreadGroup, ThreadState,
        };
        use opensecond_core::supervise::{
            SupervisedAgentInput, VisibilityOverride, build_supervision_tree_for_state,
        };

        let tree = build_supervision_tree_for_state([
            SupervisedAgentInput {
                id: "eng-lead",
                reports_to: None,
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
            SupervisedAgentInput {
                id: "qa-bot",
                reports_to: Some("eng-lead"),
                role_tier: None,
                visibility_override: VisibilityOverride::Auto,
            },
        ]);
        let mut name_to_id = BTreeMap::new();
        name_to_id.insert("QA Bot".to_owned(), "qa-bot".to_owned());

        let mut waiting = issue(
            20,
            &json!({
                "status": "waiting",
                "decision": { "question": "Approve rollout?", "options": ["Yes", "No"] },
                "live": { "state": "waiting", "alarm": false },
            }),
        );
        apply_issue_projection(&tree, &name_to_id, &mut waiting, now());
        let waiting_live = waiting.live.as_ref().unwrap();
        assert_eq!(waiting_live.work_state, Some(SuperviseWorkState::Escalated));
        assert_eq!(waiting_live.thread_group, Some(ThreadGroup::Waiting));
        assert_eq!(waiting_live.thread_state, Some(ThreadState::Waiting));
        assert_eq!(waiting_live.surface, Some(AttentionSurface::NeedsYou));
        assert_eq!(waiting_live.status_label.as_deref(), Some("Needs you"));
        assert_eq!(
            waiting_live.status_summary.as_deref(),
            Some("Approve rollout?")
        );

        let mut child_running = issue(
            21,
            &json!({
                "parent": 20,
                "agent": "QA Bot",
                "live": {
                    "state": "running",
                    "alarm": false,
                    "doing": "Checking fixtures",
                    "run": {
                        "machine": "pc", "place": "Linux PC", "thread": "r-21",
                        "title": null, "worker": false, "requested": null,
                        "started": "2026-12-09T10:15:00Z", "session": "r-21",
                    },
                },
                "plan": { "done": 2, "total": 4, "current": { "id": 3, "title": "Run checks", "state": "doing" } },
            }),
        );
        apply_issue_projection(&tree, &name_to_id, &mut child_running, now());
        let child_live = child_running.live.as_ref().unwrap();
        assert_eq!(child_live.surface, Some(AttentionSurface::TeamDrawer));
        assert_eq!(child_live.drawer_lead.as_deref(), Some("eng-lead"));
        assert_eq!(child_live.thread_group, Some(ThreadGroup::Working));

        let execs = executions_with_tree(
            &[waiting.clone(), child_running.clone()],
            &[session("r-21", &json!({ "tasks": [21] }))],
            &rooms(),
            &tree,
            &name_to_id,
            now(),
        );
        let by_id: BTreeMap<_, _> = execs.iter().map(|e| (e.id.as_str(), e)).collect();
        assert_eq!(by_id["task:20"].surface, Some(AttentionSurface::NeedsYou));
        assert_eq!(by_id["task:20"].thread_group, Some(ThreadGroup::Waiting));
        assert_eq!(by_id["task:21"].surface, Some(AttentionSurface::TeamDrawer));
        assert_eq!(by_id["task:21"].drawer_lead.as_deref(), Some("eng-lead"));
        assert_eq!(by_id["task:21"].thread_group, Some(ThreadGroup::Working));

        let mut anchor = api::task_thread::AnchorThread {
            room: api::ids::RoomId::new(17),
            task: api::ids::TaskId::new(20),
            key: "T-20".to_owned(),
            title: "Task 20".to_owned(),
            status: api::tasks::TaskStatus::Waiting,
            live: Some(api::task_live::LiveState::Waiting),
            plan_done: None,
            plan_total: None,
            replies: 1,
            unread: 0,
            last_at: None,
            thread_group: None,
            surface: None,
            status_summary: None,
            thread_status: None,
            execution_activity: None,
            phase: None,
        };
        apply_anchor_projection(&tree, &name_to_id, &mut anchor, Some(&waiting), now());
        assert_eq!(anchor.thread_group, Some(ThreadGroup::Waiting));
        assert_eq!(anchor.surface, Some(AttentionSurface::NeedsYou));
        assert_eq!(anchor.status_summary.as_deref(), Some("Approve rollout?"));
        assert_eq!(
            anchor.phase.as_ref().map(|p| p.label.as_str()),
            Some("Waiting for you")
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies all quiet thread phases across issues and executions"
    )]
    fn projects_extended_quiet_thread_phases_on_issue_execution_and_anchor() {
        let tree = build_agent_tree(&[]);
        let name_to_id = BTreeMap::new();
        let mut ci_issue = issue(
            31,
            &json!({
                "status": "working",
                "live": {
                    "state": "between",
                    "since": "2026-12-09T10:00:00Z",
                    "alarm": false,
                    "waitingOn": "CI checks 5/7"
                }
            }),
        );
        apply_issue_projection(&tree, &name_to_id, &mut ci_issue, now());
        let phase = ci_issue.live.as_ref().unwrap().phase.as_ref().unwrap();
        assert_eq!(phase.kind, api::execution::ThreadPhaseKind::InCi);
        assert_eq!(phase.label, "In CI · 5/7");
        assert_eq!(
            phase.progress,
            Some(api::execution::ThreadPhaseProgress { done: 5, total: 7 })
        );

        let mut merging_issue = issue(
            32,
            &json!({
                "status": "working",
                "live": {
                    "state": "between",
                    "since": "2026-12-09T10:00:00Z",
                    "alarm": false,
                    "waitingOn": "the merge queue"
                }
            }),
        );
        apply_issue_projection(&tree, &name_to_id, &mut merging_issue, now());
        assert_eq!(
            merging_issue
                .live
                .as_ref()
                .unwrap()
                .phase
                .as_ref()
                .unwrap()
                .label,
            "Merging…"
        );

        let mut blocked_issue = issue(
            33,
            &json!({
                "status": "working",
                "live": {
                    "state": "between",
                    "since": "2026-12-09T10:00:00Z",
                    "alarm": false,
                    "blocked": true,
                    "waitingOn": "review feedback"
                }
            }),
        );
        apply_issue_projection(&tree, &name_to_id, &mut blocked_issue, now());
        assert_eq!(
            blocked_issue
                .live
                .as_ref()
                .unwrap()
                .phase
                .as_ref()
                .unwrap()
                .label,
            "Blocked"
        );

        let mut running_issue = issue(
            34,
            &json!({
                "status": "working",
                "live": {
                    "state": "running",
                    "since": "2026-12-09T10:00:00Z",
                    "alarm": false,
                    "doing": "Editing handler"
                }
            }),
        );
        apply_issue_projection(&tree, &name_to_id, &mut running_issue, now());
        assert_eq!(
            running_issue
                .live
                .as_ref()
                .unwrap()
                .phase
                .as_ref()
                .unwrap()
                .label,
            "Running"
        );

        let execs = executions_with_tree(
            &[ci_issue, merging_issue, blocked_issue, running_issue],
            &[
                session("r-31", &json!({ "tasks": [31] })),
                session("r-32", &json!({ "tasks": [32] })),
                session("r-33", &json!({ "tasks": [33] })),
            ],
            &rooms(),
            &tree,
            &name_to_id,
            now(),
        );
        let by_id: BTreeMap<_, _> = execs.iter().map(|e| (e.id.as_str(), e)).collect();
        assert_eq!(
            by_id["task:31"].phase.as_ref().unwrap().label,
            "In CI · 5/7"
        );
        assert_eq!(by_id["task:32"].phase.as_ref().unwrap().label, "Merging…");
        assert_eq!(by_id["task:33"].phase.as_ref().unwrap().label, "Blocked");
        assert_eq!(by_id["task:34"].phase.as_ref().unwrap().label, "Running");
    }
}
