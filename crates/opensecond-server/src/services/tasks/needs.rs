//! What waits on the person, counted once: the work rows that wait on them (tasks' asks and
//! sessions' with no task), copies of one ask left out, split into what to decide within a month
//! and Later, and the approval requests waiting on them. Every client reads this number, so the
//! Needs you tab, the Tasks list and a room's header agree.

use api::approvals::{Approval, ApprovalState};
use api::task_filter::NeedsCount;
use api::tasks::{Issue, TaskStatus};
use api::work::{WorkKind, WorkRow};
use jiff::civil::Date;
use opensecond_api as api;

/// The task whose ask `task` stands for: itself, or the task its action names ("One yes on
/// T-12") while that one still waits; `None` when it stands for an ask that no longer waits.
fn ask_of<'a>(task: &'a Issue, issues: &'a [Issue]) -> Option<&'a Issue> {
    if task.decision.is_some() {
        return Some(task);
    }
    let named = task.action.as_deref().and_then(named_key);
    let Some(other) = named
        .filter(|id| *id != task.id.get())
        .and_then(|id| issues.iter().find(|i| i.id.get() == id))
    else {
        return Some(task);
    };
    (other.status == TaskStatus::Waiting && (other.decision.is_some() || other.action.is_some()))
        .then_some(other)
}

/// The first task key in `text` not run on from a word before it.
fn named_key(text: &str) -> Option<i64> {
    let prefix = opensecond_core::task::wire::KEY_PREFIX;
    let mut from = 0;
    while let Some(at) = text[from..].find(prefix) {
        let start = from + at;
        let before = text[..start].chars().next_back();
        let digits: String = text[start + prefix.len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if !before.is_some_and(|c| c.is_alphanumeric() || c == '_') && !digits.is_empty() {
            return digits.parse().ok();
        }
        from = start + prefix.len();
    }
    None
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

/// Counts what waits on the person. `today` is the server's day.
#[must_use]
pub(crate) fn needs_count(
    working: &[WorkRow],
    issues: &[Issue],
    approvals: &[Approval],
    today: Date,
) -> NeedsCount {
    let rows: Vec<&WorkRow> = working
        .iter()
        .filter(|r| {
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
    let mut needs = NeedsCount::default();
    for row in rows.iter().filter(|r| !copy(r)) {
        let decide = row
            .waiting
            .as_ref()
            .and_then(|w| w.deadline.as_ref())
            .and_then(|d| d.decide_by.as_ref())
            .and_then(|d| d.as_str().get(..10)?.parse::<Date>().ok());
        let later = row.paused || decide.is_some_and(|d| (d - today).get_days() > 30);
        if later {
            needs.later += 1;
        } else if row.kind == WorkKind::Thread {
            needs.sessions += 1;
        } else {
            needs.tasks += 1;
            let sub = row
                .task
                .and_then(|t| issues.iter().find(|i| i.id == t))
                .is_some_and(|i| i.parent.is_some());
            if sub {
                needs.subtasks += 1;
            }
        }
    }
    needs.approvals = u32::try_from(
        approvals
            .iter()
            .filter(|a| a.state == ApprovalState::Pending && a.waits_on_owner)
            .count(),
    )
    .unwrap_or(u32::MAX);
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
        assert_eq!(named_key("One yes on T-12, then go"), Some(12));
        assert_eq!(named_key("ABT-12 is not it, T-4 is"), Some(4));
        assert_eq!(named_key("no key"), None);
    }
}
