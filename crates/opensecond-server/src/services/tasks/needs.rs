//! What waits on the person, counted once: the work rows that wait on them (tasks' asks and
//! sessions' with no task), copies of one ask left out, split into what to decide within a month
//! and Later, and the approval requests waiting on them. Every client reads this number, so the
//! Needs you tab, the Tasks list and a room's header agree.

use std::collections::BTreeSet;

use api::approvals::{Approval, ApprovalState};
use api::task_filter::NeedsCount;
use api::tasks::{Issue, TaskStatus};
use api::work::{WorkKind, WorkRow};
use jiff::civil::Date;
use opensecond_api as api;
use opensecond_core::needs_you::{named_task_key, normalize_ask_text};

/// The task whose ask `task` stands for: itself, or the task its action names ("One yes on
/// T-12") while that one still waits; `None` when it is a legacy system start-failure escalation
/// or stands for an ask that no longer waits.
pub(crate) fn ask_of<'a>(task: &'a Issue, issues: &'a [Issue]) -> Option<&'a Issue> {
    if matches!(task.status, TaskStatus::Done | TaskStatus::Canceled)
        || super::working::is_system_start_failure_issue(task)
    {
        return None;
    }
    if task.decision.is_some() {
        return Some(task);
    }
    let named = task.action.as_deref().and_then(named_task_key);
    let Some(other) = named
        .filter(|id| *id != task.id.get())
        .and_then(|id| issues.iter().find(|i| i.id.get() == id))
    else {
        return Some(task);
    };
    (other.status == TaskStatus::Waiting
        && !super::working::is_system_start_failure_issue(other)
        && (other.decision.is_some() || other.action.is_some()))
    .then_some(other)
}

/// Whether a row's task waits on the person for real.
fn waits(row: &WorkRow, issues: &[Issue]) -> bool {
    let Some(task) = row.task else {
        return true;
    };
    issues
        .iter()
        .find(|i| i.id == task)
        .is_none_or(|issue| ask_of(issue, issues).is_some())
}

fn active_owner_approvals(
    approvals: &[Approval],
    closed_tasks: &BTreeSet<i64>,
) -> (u32, BTreeSet<i64>) {
    let mut seen_approvals: BTreeSet<i64> = BTreeSet::new();
    let mut seen_approval_content: BTreeSet<(String, String)> = BTreeSet::new();
    let mut approval_tasks: BTreeSet<i64> = BTreeSet::new();
    let mut active_approvals = 0u32;
    for approval in approvals {
        if approval.state != ApprovalState::Pending || !approval.waits_on_owner {
            continue;
        }
        if approval
            .task
            .is_some_and(|tid| closed_tasks.contains(&tid.get()))
        {
            continue;
        }
        if !seen_approvals.insert(approval.id.get()) {
            continue;
        }
        let summary_norm = normalize_ask_text(&approval.summary);
        let agent_norm = normalize_ask_text(
            approval
                .agent_name
                .as_deref()
                .unwrap_or(approval.agent.as_str()),
        );
        if !summary_norm.is_empty() && !seen_approval_content.insert((agent_norm, summary_norm)) {
            continue;
        }
        if let Some(tid) = approval.task {
            approval_tasks.insert(tid.get());
        }
        active_approvals = active_approvals.saturating_add(1);
    }
    (active_approvals, approval_tasks)
}

/// Counts what waits on the person. `today` is the server's day.
#[must_use]
pub(crate) fn needs_count(
    working: &[WorkRow],
    issues: &[Issue],
    approvals: &[Approval],
    today: Date,
) -> NeedsCount {
    let closed_tasks: BTreeSet<i64> = issues
        .iter()
        .filter(|i| matches!(i.status, TaskStatus::Done | TaskStatus::Canceled))
        .map(|i| i.id.get())
        .collect();
    let (active_approvals, approval_tasks) = active_owner_approvals(approvals, &closed_tasks);

    let rows: Vec<&WorkRow> = working
        .iter()
        .filter(|r| {
            if let Some(tid) = r.task {
                if closed_tasks.contains(&tid.get()) || approval_tasks.contains(&tid.get()) {
                    return false;
                }
                if issues
                    .iter()
                    .find(|i| i.id == tid)
                    .is_some_and(super::working::is_system_start_failure_issue)
                {
                    return false;
                }
            }
            (r.needs_you() && waits(r, issues))
                || r.task.is_some_and(|tid| {
                    issues
                        .iter()
                        .find(|i| i.id == tid)
                        .is_some_and(super::working::is_actionable_failure)
                })
        })
        .collect();
    // A row standing for another row's ask is the same ask twice.
    let copy = |row: &WorkRow| {
        let Some(issue) = row.task.and_then(|t| issues.iter().find(|i| i.id == t)) else {
            return false;
        };
        ask_of(issue, issues)
            .is_some_and(|ask| ask.id != issue.id && rows.iter().any(|r| r.task == Some(ask.id)))
    };
    let mut seen_tasks: BTreeSet<i64> = BTreeSet::new();
    let mut seen_content: BTreeSet<(bool, String, String)> = BTreeSet::new();
    let mut needs = NeedsCount::default();
    for row in rows.iter().filter(|r| !copy(r)) {
        if let Some(tid) = row.task
            && !seen_tasks.insert(tid.get())
        {
            continue;
        }
        let issue = row.task.and_then(|t| issues.iter().find(|i| i.id == t));
        let decide = row
            .waiting
            .as_ref()
            .and_then(|w| w.deadline.as_ref())
            .and_then(|d| d.decide_by.as_ref())
            .and_then(|d| d.as_str().get(..10)?.parse::<Date>().ok());
        let later = row.paused || decide.is_some_and(|d| (d - today).get_days() > 30);
        let who_norm =
            normalize_ask_text(issue.and_then(|i| i.agent.as_deref()).unwrap_or(&row.who));
        let text_norm = normalize_ask_text(
            issue
                .and_then(|i| {
                    i.action
                        .as_deref()
                        .or_else(|| i.decision.as_ref().map(|d| d.question.as_str()))
                })
                .or(row.action.as_deref())
                .or(row.ask.as_deref())
                .unwrap_or(&row.title),
        );
        if !text_norm.is_empty() && !seen_content.insert((later, who_norm, text_norm)) {
            continue;
        }
        if later {
            needs.later += 1;
        } else if row.kind == WorkKind::Thread {
            needs.sessions += 1;
        } else {
            needs.tasks += 1;
            let sub = issue.is_some_and(|i| i.parent.is_some());
            if sub {
                needs.subtasks += 1;
            }
        }
    }
    needs.approvals = active_approvals;
    needs.total = needs.tasks + needs.sessions + needs.approvals;
    needs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, kind: &str, task: Option<i64>, extra: &serde_json::Value) -> WorkRow {
        let mut row = serde_json::json!({
            "id": id, "kind": kind, "task": task, "machine": null, "thread": null,
            "title": "Work", "pid": null, "who": "assistant", "state": "waiting",
            "progress": null, "line": null, "at": null, "eta": null, "ask": "Pick one",
            "last": null, "action": null, "options": null, "draft": false,
            "need": "choose", "asked": null, "checked": null
        });
        if let (Some(row), Some(extra)) = (row.as_object_mut(), extra.as_object()) {
            row.extend(extra.clone());
        }
        serde_json::from_value(row).unwrap()
    }

    fn issue(id: i64, extra: &serde_json::Value) -> Issue {
        let mut task = serde_json::json!({
            "id": id, "key": format!("T-{id}"), "title": "A task", "owner": "assistant",
            "status": "waiting", "goal": null, "project": null, "pid": null, "priority": 0,
            "due": null, "today": false, "decision": { "question": "Which?", "options": [] },
            "action": null, "updated": "2026-11-28T10:00:00Z", "doneAt": null
        });
        if let (Some(task), Some(extra)) = (task.as_object_mut(), extra.as_object()) {
            task.extend(extra.clone());
        }
        serde_json::from_value(task).unwrap()
    }

    #[test]
    fn asks_sessions_and_approvals_add_up_and_later_is_left_out() {
        let today: Date = "2026-11-28".parse().unwrap();
        let issues = [
            issue(1, &serde_json::json!({})),
            issue(2, &serde_json::json!({})),
            issue(
                3,
                &serde_json::json!({ "decision": null, "action": "One yes on T-1, then go" }),
            ),
        ];
        let working = [
            row("t1", "task", Some(1), &serde_json::json!({})),
            row(
                "t2",
                "task",
                Some(2),
                &serde_json::json!({ "decideBy": "2027-03-01", "hardBy": false }),
            ),
            // T-3 stands for T-1's ask, which has its own row: the same ask twice.
            row("t3", "task", Some(3), &serde_json::json!({})),
            row("s1", "thread", None, &serde_json::json!({})),
            row("s2", "thread", None, &serde_json::json!({ "paused": true })),
            row(
                "r",
                "thread",
                None,
                &serde_json::json!({ "state": "running" }),
            ),
        ];
        let approval: Approval = serde_json::from_value(serde_json::json!({
            "id": 1, "agent": "a", "kind": "send", "target": "a chat", "summary": "Send it",
            "payloadHash": "h", "approver": "owner", "waitsOnOwner": true, "state": "pending",
            "createdAt": "2026-11-28T09:00:00Z"
        }))
        .unwrap();
        let needs = needs_count(&working, &issues, &[approval], today);
        assert_eq!(
            needs,
            NeedsCount {
                total: 3,
                tasks: 1,
                subtasks: 0,
                sessions: 1,
                approvals: 1,
                later: 2
            }
        );
    }

    #[test]
    fn a_key_is_read_only_at_a_word_start() {
        assert_eq!(named_task_key("One yes on T-12, then go"), Some(12));
        assert_eq!(named_task_key("ABT-12 is not it, T-4 is"), Some(4));
        assert_eq!(named_task_key("no key"), None);
    }

    #[test]
    fn excludes_system_start_failures_closed_tasks_and_deduplicates_asks() {
        let today: Date = "2026-11-28".parse().unwrap();
        let issues = vec![
            issue(
                9,
                &serde_json::json!({ "action": "Fix start failure on T-9" }),
            ),
            issue(
                10,
                &serde_json::json!({
                    "status": "working",
                    "decision": null,
                    "live": {
                        "state": "stalled",
                        "idle": { "code": "start_deadline_exceeded", "message": "Timed out" }
                    }
                }),
            ),
            issue(11, &serde_json::json!({ "status": "done" })),
            issue(12, &serde_json::json!({ "action": "Approve deploy" })),
            issue(13, &serde_json::json!({ "action": "  approve deploy! " })),
            issue(14, &serde_json::json!({ "action": "Confirm budget" })),
            issue(15, &serde_json::json!({ "status": "canceled" })),
        ];
        let working = [
            row("t9", "task", Some(9), &serde_json::json!({})),
            row(
                "t10",
                "task",
                Some(10),
                &serde_json::json!({ "state": "stalled" }),
            ),
            row("t11", "task", Some(11), &serde_json::json!({})),
            row("t12", "task", Some(12), &serde_json::json!({})),
            row("t13", "task", Some(13), &serde_json::json!({})),
            row("t14", "task", Some(14), &serde_json::json!({})),
        ];
        let approval_on_done: Approval = serde_json::from_value(serde_json::json!({
            "id": 1, "agent": "a", "kind": "send", "target": "chat", "summary": "Send summary",
            "payloadHash": "h1", "approver": "owner", "waitsOnOwner": true, "state": "pending",
            "task": 11, "createdAt": "2026-11-28T09:00:00Z"
        }))
        .unwrap();
        let approval_on_canceled: Approval = serde_json::from_value(serde_json::json!({
            "id": 2, "agent": "a", "kind": "send", "target": "chat", "summary": "Send canceled",
            "payloadHash": "h2", "approver": "owner", "waitsOnOwner": true, "state": "pending",
            "task": 15, "createdAt": "2026-11-28T09:00:00Z"
        }))
        .unwrap();
        let approval_on_task14: Approval = serde_json::from_value(serde_json::json!({
            "id": 3, "agent": "a", "kind": "deploy", "target": "prod", "summary": "Deploy v2",
            "payloadHash": "h3", "approver": "owner", "waitsOnOwner": true, "state": "pending",
            "task": 14, "createdAt": "2026-11-28T09:00:00Z"
        }))
        .unwrap();

        let needs = needs_count(
            &working,
            &issues,
            &[approval_on_done, approval_on_canceled, approval_on_task14],
            today,
        );
        assert_eq!(
            needs,
            NeedsCount {
                total: 2,
                tasks: 1,
                subtasks: 0,
                sessions: 0,
                approvals: 1,
                later: 0,
            }
        );
    }

    #[test]
    fn closed_tasks_never_produce_asks_or_actionable_failures() {
        let today: Date = "2026-11-28".parse().unwrap();
        let issues = vec![
            issue(
                1,
                &serde_json::json!({
                    "status": "done",
                    "decision": { "question": "Still open?", "options": [] },
                    "live": {
                        "state": "stalled",
                        "idle": { "code": "placement_failed", "message": "No runner" }
                    }
                }),
            ),
            issue(
                2,
                &serde_json::json!({
                    "status": "canceled",
                    "decision": { "question": "Canceled ask?", "options": [] },
                    "live": {
                        "state": "stalled",
                        "idle": { "code": "placement_failed", "message": "No runner" }
                    }
                }),
            ),
        ];
        assert!(ask_of(&issues[0], &issues).is_none());
        assert!(ask_of(&issues[1], &issues).is_none());
        assert!(!super::super::working::is_actionable_failure(&issues[0]));
        assert!(!super::super::working::is_actionable_failure(&issues[1]));

        let working = [
            row("t1", "task", Some(1), &serde_json::json!({})),
            row("t2", "task", Some(2), &serde_json::json!({})),
        ];
        assert_eq!(
            needs_count(&working, &issues, &[], today),
            NeedsCount::default()
        );
    }
}
