use super::*;

const NOW: &str = "2026-11-28T12:00:00Z";

fn facts() -> Facts {
    Facts {
        now: NOW.parse().unwrap(),
        zone: TimeZone::UTC,
        projects: vec![
            ProjectFact {
                id: 1,
                name: "Garden".to_owned(),
                resting: false,
                goal: Some(7),
            },
            ProjectFact {
                id: 2,
                name: "Website".to_owned(),
                resting: false,
                goal: None,
            },
            ProjectFact {
                id: 3,
                name: "Resting".to_owned(),
                resting: true,
                goal: None,
            },
        ],
        areas: BTreeMap::from([(4, "Beds".to_owned())]),
        goals: BTreeMap::from([(7, "Grow food".to_owned())]),
        huts: BTreeMap::from([("pc".to_owned(), "PC".to_owned())]),
    }
}

fn task(id: i64, extra: &serde_json::Value) -> Issue {
    let mut task = serde_json::json!({
        "id": id, "key": format!("K-{id}"), "title": format!("Task {id}"), "owner": "assistant",
        "status": "working", "goal": null, "project": null, "pid": null, "priority": 0,
        "due": null, "today": false, "decision": null, "action": null,
        "updated": "2026-11-28T11:00:00Z", "doneAt": null
    });
    if let (Some(task), Some(extra)) = (task.as_object_mut(), extra.as_object()) {
        task.extend(extra.clone());
    }
    serde_json::from_value(task).unwrap()
}

fn run(machine: &str, since: &str) -> serde_json::Value {
    serde_json::json!({
        "state": "running", "since": since, "alarm": false,
        "run": { "machine": machine, "thread": "t1", "worker": true, "started": since }
    })
}

fn profiled(list: Vec<(Issue, &[&str])>) -> Vec<Profiled> {
    let facts = facts();
    list.into_iter()
        .map(|(issue, links)| {
            profile(
                Candidate {
                    issue,
                    links: links.iter().map(|l| (*l).to_owned()).collect(),
                    huts: BTreeSet::new(),
                },
                &facts,
            )
        })
        .collect()
}

fn ids(kept: &[&Profiled]) -> Vec<i64> {
    kept.iter().map(|t| t.issue.id.get()).collect()
}

fn count_of(counts: &[FacetCounts], facet: &Facet, value: &str) -> Option<u32> {
    counts
        .iter()
        .find(|c| &c.facet == facet)
        .and_then(|c| c.values.iter().find(|v| v.value == value))
        .map(|v| v.count)
}

#[test]
fn each_task_has_exactly_one_state_and_a_live_run_wins_over_a_blocked_plan() {
    let blocked_running = task(
        1,
        &serde_json::json!({
            "live": run("pc", "2026-11-28T11:00:00Z"),
            "plan": { "done": 1, "total": 3, "blocker": "waits on review" }
        }),
    );
    assert_eq!(state_of(&blocked_running), TaskState::Running);
    let step_blocked_running = task(
        11,
        &serde_json::json!({
            "status": "todo",
            "live": run("pc", "2026-11-28T11:00:00Z"),
            "plan": { "done": 1, "total": 3,
                      "current": { "id": 2, "state": "blocked", "title": "Merge" } }
        }),
    );
    assert_eq!(
        state_of(&step_blocked_running),
        TaskState::Running,
        "to do with a blocked step, its session at work"
    );
    let blocked_idle = task(
        12,
        &serde_json::json!({ "plan": { "done": 1, "total": 3, "blocker": "waits on review" } }),
    );
    assert_eq!(state_of(&blocked_idle), TaskState::Blocked);
    assert_eq!(
        state_of(&task(2, &serde_json::json!({ "live": run("pc", NOW) }))),
        TaskState::Running
    );
    assert_eq!(
        state_of(&task(3, &serde_json::json!({ "status": "waiting" }))),
        TaskState::NeedsYou
    );
    assert_eq!(
        state_of(&task(
            6,
            &serde_json::json!({ "status": "waiting", "agent": "Example helper" })
        )),
        TaskState::WaitingOthers,
        "a configured agent's task asks its agent, not the person"
    );
    assert_eq!(
        state_of(&task(4, &serde_json::json!({ "status": "done" }))),
        TaskState::Done
    );
    assert_eq!(
        state_of(&task(5, &serde_json::json!({ "status": "canceled" }))),
        TaskState::Archived
    );
    assert_eq!(
        state_of(&task(6, &serde_json::json!({ "status": "todo" }))),
        TaskState::NotStarted
    );
    let watched = task(
        7,
        &serde_json::json!({ "live": { "state": "scheduled", "alarm": false } }),
    );
    assert_eq!(state_of(&watched), TaskState::WaitingOthers);
    let ran = task(
        8,
        &serde_json::json!({ "live": { "state": "stalled", "alarm": false, "last": { "ended": NOW } } }),
    );
    assert_eq!(state_of(&ran), TaskState::Idle);
    let between = task(
        9,
        &serde_json::json!({ "live": { "state": "between", "alarm": false, "since": NOW } }),
    );
    assert_eq!(
        state_of(&between),
        TaskState::WaitingOthers,
        "between turns is never running"
    );
    let blocked_between = task(
        10,
        &serde_json::json!({ "live": {
            "state": "between", "alarm": false, "since": NOW,
            "waitingOn": "a key from the owner", "blocked": true
        } }),
    );
    assert_eq!(state_of(&blocked_between), TaskState::Blocked);
    let waits = task(
        11,
        &serde_json::json!({ "live": {
            "state": "stalled", "alarm": false, "since": NOW, "waitingOn": "the merge queue"
        } }),
    );
    assert_eq!(state_of(&waits), TaskState::WaitingOthers);
    let nothing = task(
        12,
        &serde_json::json!({ "live": { "state": "stalled", "alarm": false } }),
    );
    assert_eq!(state_of(&nothing), TaskState::NotStarted);
}

#[test]
fn facets_combine_and_values_of_one_facet_are_either() {
    let tasks = profiled(vec![
        (
            task(1, &serde_json::json!({ "pid": 1, "due": "2026-11-27" })),
            &[],
        ),
        (
            task(
                2,
                &serde_json::json!({ "pid": 1, "due": "2026-12-01", "hard": true }),
            ),
            &["pr"],
        ),
        (
            task(3, &serde_json::json!({ "pid": 2, "due": "2026-11-28" })),
            &[],
        ),
        (task(4, &serde_json::json!({ "pid": 1 })), &[]),
        (
            task(5, &serde_json::json!({ "pid": 3, "due": "2026-11-28" })),
            &[],
        ),
    ]);
    let facts = facts();
    let filter = TaskFilter::default()
        .with(Facet::Project, &["1"])
        .with(Facet::Deadline, &["overdue", "today", "week"]);
    assert_eq!(
        ids(&apply(&tasks, &filter, &TaskSort::Deadline, &facts)),
        [1, 2]
    );
    let hard = filter.clone().with(Facet::Hard, &["hard"]);
    assert_eq!(ids(&apply(&tasks, &hard, &TaskSort::Board, &facts)), [2]);
    let linked = TaskFilter::default().with(Facet::Link, &["pr"]);
    assert_eq!(ids(&apply(&tasks, &linked, &TaskSort::Board, &facts)), [2]);
    // A paused project's tasks wait: left out unless their project is picked.
    let due_today = TaskFilter::default().with(Facet::Deadline, &["today"]);
    assert_eq!(
        ids(&apply(&tasks, &due_today, &TaskSort::Board, &facts)),
        [3]
    );
    let resting = due_today.with(Facet::Project, &["3"]);
    assert_eq!(ids(&apply(&tasks, &resting, &TaskSort::Board, &facts)), [5]);
}

#[test]
fn a_chip_counts_what_picking_it_would_keep() {
    let tasks = profiled(vec![
        (
            task(1, &serde_json::json!({ "pid": 1, "status": "waiting" })),
            &[],
        ),
        (
            task(2, &serde_json::json!({ "pid": 1, "live": run("pc", NOW) })),
            &[],
        ),
        (
            task(3, &serde_json::json!({ "pid": 2, "live": run("pc", NOW) })),
            &[],
        ),
        (
            task(4, &serde_json::json!({ "pid": 2, "status": "done" })),
            &[],
        ),
    ]);
    let facts = facts();
    let filter = TaskFilter::default().with(Facet::Project, &["1"]);
    let counts = counts(&tasks, &filter, &facts);
    // The state chips count within Garden; the project chips count every project.
    assert_eq!(count_of(&counts, &Facet::State, "running"), Some(1));
    assert_eq!(count_of(&counts, &Facet::State, "needs_you"), Some(1));
    assert_eq!(count_of(&counts, &Facet::State, "done"), None);
    assert_eq!(count_of(&counts, &Facet::Project, "1"), Some(2));
    assert_eq!(count_of(&counts, &Facet::Project, "2"), Some(1));
    assert_eq!(count_of(&counts, &Facet::Hut, "pc"), Some(1));
    let all = super::counts(&tasks, &TaskFilter::default(), &facts);
    assert_eq!(count_of(&all, &Facet::State, "done"), Some(1));
    assert_eq!(count_of(&all, &Facet::State, "running"), Some(2));
    let project = all.iter().find(|c| c.facet == Facet::Project).unwrap();
    assert_eq!(project.values[0].label, "Garden");
}

#[test]
fn stuck_is_blocked_or_a_live_run_quiet_for_six_hours() {
    let tasks = profiled(vec![
        (
            task(
                5,
                &serde_json::json!({ "live": run("pc", "2026-11-28T11:00:00Z"),
                    "plan": { "done": 0, "total": 2, "blocker": "no key" } }),
            ),
            &[],
        ),
        (
            task(
                1,
                &serde_json::json!({ "plan": { "done": 0, "total": 2, "blocker": "no key" } }),
            ),
            &[],
        ),
        (
            task(
                2,
                &serde_json::json!({ "updated": "2026-11-27T00:00:00Z", "live": run("pc", "2026-11-27T00:00:00Z") }),
            ),
            &[],
        ),
        (
            task(
                3,
                &serde_json::json!({ "live": run("pc", "2026-11-28T10:00:00Z") }),
            ),
            &[],
        ),
        (
            task(4, &serde_json::json!({ "updated": "2026-11-20T00:00:00Z" })),
            &[],
        ),
    ]);
    let facts = facts();
    let stuck = TaskFilter::default().with(Facet::Fresh, &["stuck"]);
    assert_eq!(
        ids(&apply(&tasks, &stuck, &TaskSort::Board, &facts)),
        [1, 2, 5],
        "a blocked plan is stuck while a run goes on too"
    );
    let quiet = TaskFilter::default().with(Facet::Fresh, &["quiet:48"]);
    assert_eq!(ids(&apply(&tasks, &quiet, &TaskSort::Board, &facts)), [4]);
    let stale = TaskFilter::default().with(Facet::Fresh, &["stale"]);
    assert_eq!(
        ids(&apply(&tasks, &stale, &TaskSort::Board, &facts)),
        [1, 4]
    );
}

#[test]
fn sorts_by_deadline_priority_update_and_project() {
    let tasks = profiled(vec![
        (
            task(
                1,
                &serde_json::json!({ "pid": 2, "priority": 4, "due": "2026-12-05", "updated": "2026-11-28T09:00:00Z" }),
            ),
            &[],
        ),
        (
            task(
                2,
                &serde_json::json!({ "pid": 1, "priority": 1, "updated": "2026-11-28T10:00:00Z" }),
            ),
            &[],
        ),
        (
            task(
                3,
                &serde_json::json!({ "priority": 0, "due": "2026-11-29", "updated": "2026-11-28T11:00:00Z" }),
            ),
            &[],
        ),
    ]);
    let facts = facts();
    let all = TaskFilter::default();
    assert_eq!(
        ids(&apply(&tasks, &all, &TaskSort::Deadline, &facts)),
        [3, 1, 2]
    );
    assert_eq!(
        ids(&apply(&tasks, &all, &TaskSort::Priority, &facts)),
        [2, 1, 3]
    );
    assert_eq!(
        ids(&apply(&tasks, &all, &TaskSort::Updated, &facts)),
        [3, 2, 1]
    );
    assert_eq!(
        ids(&apply(&tasks, &all, &TaskSort::Project, &facts)),
        [2, 1, 3]
    );
}

#[test]
fn text_finds_a_key_or_every_word() {
    let tasks = profiled(vec![
        (
            task(12, &serde_json::json!({ "title": "Water the tulips" })),
            &[],
        ),
        (
            task(
                13,
                &serde_json::json!({ "title": "Buy tulip bulbs", "body": "water weekly" }),
            ),
            &[],
        ),
    ]);
    let facts = facts();
    let words = TaskFilter {
        text: "TULIP water".to_owned(),
        ..TaskFilter::default()
    };
    assert_eq!(
        ids(&apply(&tasks, &words, &TaskSort::Board, &facts)),
        [12, 13]
    );
    let key = TaskFilter {
        text: "K-13".to_owned(),
        ..TaskFilter::default()
    };
    assert_eq!(ids(&apply(&tasks, &key, &TaskSort::Board, &facts)), [13]);
}

#[test]
fn the_built_in_views_count_over_the_same_rules() {
    let tasks = profiled(vec![
        (
            task(
                1,
                &serde_json::json!({ "status": "waiting", "decideBy": "2026-11-28" }),
            ),
            &[],
        ),
        (task(2, &serde_json::json!({ "status": "waiting" })), &[]),
        (
            task(
                3,
                &serde_json::json!({ "status": "done", "doneAt": "2026-11-27T10:00:00Z", "updated": "2026-11-27T10:00:00Z" }),
            ),
            &[],
        ),
        (
            task(
                4,
                &serde_json::json!({ "owner": "owner", "status": "todo" }),
            ),
            &[],
        ),
    ]);
    let facts = facts();
    let counted: BTreeMap<String, u32> = builtin_views()
        .into_iter()
        .map(|v| (v.id.clone(), count(&tasks, &v.filter, &facts)))
        .collect();
    assert_eq!(counted["needs-today"], 1);
    assert_eq!(counted["done-recent"], 1);
    assert_eq!(counted["mine"], 1);
    assert_eq!(counted["running"], 0);
}
