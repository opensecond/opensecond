//! The state's `executions` (ADR 0044): the work going on as one list, from the state's own
//! `issues` and the runners' sessions, by `opensecond-core`'s rules ([`rule::task_state`],
//! [`rule::task_room`], [`rule::unify`]). The apps' live pill and each room's island read it, so
//! a task worked by a session shows once and in the room its thread sits in.

use std::collections::BTreeSet;

use jiff::Timestamp;
use opensecond_api as api;
use opensecond_api::execution::Execution;
use opensecond_api::task_filter::TaskState;
use opensecond_api::tasks::Issue;
use opensecond_api::work::RunnerSession;
use opensecond_core::RoomId;
use opensecond_core::execution::{self as rule, ExecutionState, SessionWork, TaskFacts, TaskWork};
use opensecond_core::room::Room;
use opensecond_core::task::TaskId;
use opensecond_core::task::wire::ASSISTANT;
use opensecond_core::tree::RoomTree;

use crate::convert::{room_from_api, room_to_api, task_from_api, task_to_api, timestamp_to_api};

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
                || l.runner.as_deref().is_some_and(|r| {
                    r.strip_prefix("unit:")
                        .is_some_and(|u| !u.trim().is_empty())
                })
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

/// The contract's shape of one execution.
fn to_api(e: rule::Execution) -> Execution {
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
    }
}

/// The work going on at `now`, from the state's `issues`, the runners' `sessions` (the
/// assistant's and the person's, either list; a session in both counts once) and every room.
/// Findings are left out; a task is read only when something about it is live, or a live
/// session works on it.
pub(crate) fn executions<'a>(
    issues: &[Issue],
    sessions: impl IntoIterator<Item = &'a RunnerSession>,
    rooms: &[Room],
    now: Timestamp,
) -> Vec<Execution> {
    let tree = RoomTree::from_rooms(rooms);
    let sessions: Vec<SessionWork> = sessions
        .into_iter()
        .map(|s| session_work(s, &tree, now))
        .filter(|s| s.state.is_some())
        .collect();
    let named: BTreeSet<TaskId> = sessions.iter().flat_map(|s| s.tasks.clone()).collect();
    let tasks: Vec<TaskWork> = issues
        .iter()
        .filter(|issue| issue.kind.as_deref() != Some("finding"))
        .map(|issue| task_work(issue, &tree, rooms, now))
        .filter(|t| t.state.is_some() || named.contains(&t.task))
        .collect();
    rule::unify(tasks, sessions)
        .into_iter()
        .map(to_api)
        .collect()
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
        let by_id: std::collections::BTreeMap<_, _> =
            list.iter().map(|e| (e.id.as_str(), e)).collect();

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
}
