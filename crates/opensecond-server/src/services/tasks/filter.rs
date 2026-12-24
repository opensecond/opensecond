//! The Tasks list's filters, worked out over tasks already shaped for the contract: where each
//! task stands (its one section), the values it has for each facet, which tasks a filter keeps,
//! each value's count, and the orders.
//!
//! Pure: what time it is and the names of things come in [`Facts`], so the rules are tested
//! without a database.

use std::collections::{BTreeMap, BTreeSet};

use api::task_filter::{Facet, FacetCounts, FacetValue, TaskFilter, TaskSort, TaskState, TaskView};
use api::task_live::LiveState;
use api::task_plan::StepState;
use api::tasks::{Issue, TaskStatus};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use opensecond_api as api;

/// How long a live run may go without moving before it counts as stuck.
pub(crate) const STUCK_HOURS: i64 = 6;

/// What the rules need besides the tasks: the time and the names of things.
#[derive(Debug, Clone)]
pub(crate) struct Facts {
    /// Now.
    pub now: Timestamp,
    /// The server's time zone: days are its.
    pub zone: TimeZone,
    /// The projects, in the list's order: id, name, paused (or archived), its goal.
    pub projects: Vec<ProjectFact>,
    /// The areas' names.
    pub areas: BTreeMap<i64, String>,
    /// The goals' names.
    pub goals: BTreeMap<i64, String>,
    /// The huts' names, by machine id.
    pub huts: BTreeMap<String, String>,
}

/// A project as the rules see it.
#[derive(Debug, Clone)]
pub(crate) struct ProjectFact {
    pub id: i64,
    pub name: String,
    /// Paused or archived: its tasks wait.
    pub resting: bool,
    pub goal: Option<i64>,
}

impl Facts {
    fn today(&self) -> Date {
        self.now.to_zoned_datetime(self.zone.clone()).date()
    }

    fn project(&self, id: i64) -> Option<&ProjectFact> {
        self.projects.iter().find(|p| p.id == id)
    }
}

/// A task with what its rows don't carry: the kinds of what it is linked to.
#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    pub issue: Issue,
    /// `thread`, `ticket`, `chat` (its links), and `pr` (a pull request among its results).
    pub links: BTreeSet<String>,
    /// The machines its linked threads run on.
    pub huts: BTreeSet<String>,
}

/// A task worked out: its section, its last movement and its value for each facet.
#[derive(Debug, Clone)]
pub(crate) struct Profiled {
    pub issue: Issue,
    pub state: TaskState,
    /// When anything last moved on it.
    pub last: Option<Timestamp>,
    /// Hours since then.
    pub quiet_hours: i64,
    values: BTreeMap<&'static str, Vec<String>>,
}

fn time(text: Option<&api::time::Timestamp>) -> Option<Timestamp> {
    text.and_then(|t| t.as_str().parse().ok())
}

fn day(text: Option<&api::time::Day>) -> Option<Date> {
    text.and_then(|d| d.as_str().get(..10))
        .and_then(|d| d.parse().ok())
}

/// Whether its plan is stuck: it names a blocker, or the step it is on is blocked.
fn plan_blocked(task: &Issue) -> bool {
    task.plan.as_ref().is_some_and(|p| {
        p.blocker.is_some()
            || p.current
                .as_ref()
                .is_some_and(|c| c.state == StepState::Blocked)
    })
}

/// Where a task stands: the first that holds of archived, done, needs you, running, blocked,
/// waiting on others, not started, idle. A configured agent's task that asks something waits on
/// its agent, not on the person. A run going on now wins over a blocked plan: the
/// session at work is what the task is doing, whatever its plan last said.
#[must_use]
pub(crate) fn state_of(task: &Issue) -> TaskState {
    match task.status {
        TaskStatus::Canceled => return TaskState::Archived,
        TaskStatus::Done => return TaskState::Done,
        // Legacy system start-failure escalations belong with Main, not the owner.
        TaskStatus::Waiting if super::working::is_system_start_failure_issue(task) => {
            return TaskState::WaitingOthers;
        }
        // A configured agent's task without an explicit owner decision card waits on its agent.
        TaskStatus::Waiting if task.agent.is_some() && task.decision.is_none() => {
            return TaskState::WaitingOthers;
        }
        TaskStatus::Waiting => return TaskState::NeedsYou,
        _ => {}
    }
    let live = task.live.as_ref();
    if matches!(
        live.map(|l| &l.state),
        Some(LiveState::Running | LiveState::Queued)
    ) {
        return TaskState::Running;
    }
    if super::working::is_actionable_failure(task) {
        return TaskState::NeedsYou;
    }
    let blocked = plan_blocked(task);
    // Its last turn ended `STATUS: blocked: …` and nothing has run since.
    let said_blocked = live
        .is_some_and(|l| l.blocked && matches!(l.state, LiveState::Between | LiveState::Stalled));
    if blocked || said_blocked {
        return TaskState::Blocked;
    }
    match live.map(|l| &l.state) {
        Some(LiveState::Waiting) if super::working::is_system_start_failure_issue(task) => {
            TaskState::WaitingOthers
        }
        Some(LiveState::Waiting) if task.agent.is_some() && task.decision.is_none() => {
            TaskState::WaitingOthers
        }
        Some(LiveState::Waiting) => TaskState::NeedsYou,
        // Between turns: its last turn ended still working, waiting on something; nothing runs
        // now, so it is never Running. A stall that names what it waits on waits on it still.
        Some(LiveState::Scheduled | LiveState::Held | LiveState::Parked | LiveState::Between) => {
            TaskState::WaitingOthers
        }
        Some(LiveState::Stalled) if live.is_some_and(|l| l.waiting_on.is_some()) => {
            TaskState::WaitingOthers
        }
        _ if task.parked_until.is_some() => TaskState::WaitingOthers,
        _ => {
            let ran = live.is_some_and(|l| l.run.is_some() || l.last.is_some());
            if ran {
                TaskState::Idle
            } else {
                TaskState::NotStarted
            }
        }
    }
}

/// When anything last moved on a task: the task itself, its plan, its run.
fn last_moved(task: &Issue) -> Option<Timestamp> {
    let live = task.live.as_ref();
    [
        time(Some(&task.updated)),
        time(task.plan.as_ref().and_then(|p| p.updated.as_ref())),
        time(live.and_then(|l| l.since.as_ref())),
        time(
            live.and_then(|l| l.run.as_ref())
                .and_then(|r| r.started.as_ref()),
        ),
    ]
    .into_iter()
    .flatten()
    .max()
}

fn bucket(days: i64) -> &'static str {
    match days {
        ..0 => "overdue",
        0 => "today",
        1..=6 => "week",
        7..=30 => "month",
        _ => "later",
    }
}

/// Works out each facet's values for a task.
#[must_use]
#[expect(clippy::too_many_lines, reason = "one block per facet")]
pub(crate) fn profile(c: Candidate, facts: &Facts) -> Profiled {
    let task = &c.issue;
    let state = state_of(task);
    let today = facts.today();
    let last = last_moved(task);
    let quiet_hours = last.map_or(i64::MAX, |l| facts.now.duration_since(l).as_hours());
    let mut values: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut put = |facet: &'static str, value: String| values.entry(facet).or_default().push(value);
    put("state", state.as_str().to_owned());
    put(
        "project",
        task.pid
            .map_or_else(|| "none".to_owned(), |p| p.get().to_string()),
    );
    put(
        "area",
        task.area
            .map_or_else(|| "none".to_owned(), |a| a.get().to_string()),
    );
    put(
        "owner",
        if task.owner == opensecond_core::task::wire::PERSON {
            "mine"
        } else {
            "ember"
        }
        .to_owned(),
    );
    let own = day(task.due.as_ref());
    let deadline = own.or_else(|| day(task.deadline.as_ref()));
    match deadline {
        Some(d) => {
            put("deadline", bucket((d - today).get_days().into()).to_owned());
            let hard = if own.is_some() {
                task.hard
            } else {
                task.hard_deadline
            };
            put("hard", if hard { "hard" } else { "soft" }.to_owned());
        }
        None => put("deadline", "none".to_owned()),
    }
    if state == TaskState::NeedsYou {
        let resting = task
            .pid
            .and_then(|p| facts.project(p.get()))
            .is_some_and(|p| p.resting);
        let when = match day(task.decide_by.as_ref()) {
            _ if resting => "later",
            // An ask with no day yet is this week's, as the server asks it.
            None => "week",
            Some(d) => match bucket((d - today).get_days().into()) {
                "overdue" => "today",
                other => other,
            },
        };
        put("decide", when.to_owned());
    }
    let goal = task.goal.map(api::ids::GoalId::get).or_else(|| {
        task.pid
            .and_then(|p| facts.project(p.get()))
            .and_then(|p| p.goal)
    });
    put(
        "goal",
        goal.map_or_else(|| "none".to_owned(), |g| g.to_string()),
    );
    let live = task.live.as_ref();
    // Where it runs: its run's machine, else the machines its threads run on.
    match live.and_then(|l| l.run.as_ref()) {
        Some(run) => put("hut", run.machine.as_str().to_owned()),
        None if c.huts.is_empty() => put("hut", "none".to_owned()),
        None => {
            for hut in &c.huts {
                put("hut", hut.clone());
            }
        }
    }
    let open = state.is_open();
    if let Some(l) = last {
        let moved = l.to_zoned_datetime(facts.zone.clone()).date();
        if moved == today {
            put("fresh", "today".to_owned());
        }
        if facts.now.duration_since(l).as_hours() < 24 * 7 {
            put("fresh", "week".to_owned());
        }
    }
    let live_run = matches!(
        live.map(|l| &l.state),
        Some(LiveState::Running | LiveState::Queued)
    );
    if open && !live_run {
        put("fresh", "stale".to_owned());
    }
    // Stuck: blocked (a running one too), a live run gone quiet, or stalled after the assistant
    // was woken for it.
    let alarm = live.is_some_and(|l| l.alarm);
    let blocked = state == TaskState::Blocked || plan_blocked(task);
    if open && (blocked || alarm || (live_run && quiet_hours >= STUCK_HOURS)) {
        put("fresh", "stuck".to_owned());
    }
    let planned = task.plan.as_ref().is_some_and(|p| p.total > 0);
    put("plan", if planned { "has" } else { "none" }.to_owned());
    put(
        "size",
        task.size
            .as_ref()
            .map_or_else(|| "none".to_owned(), |s| s.as_str().to_owned()),
    );
    put("priority", task.priority.clamp(0, 4).to_string());
    if c.links.is_empty() {
        put("link", "none".to_owned());
    } else {
        for kind in &c.links {
            put("link", kind.clone());
        }
    }
    Profiled {
        issue: c.issue,
        state,
        last,
        quiet_hours,
        values,
    }
}

/// `quiet:N`'s hours.
fn quiet_hours(value: &str) -> Option<i64> {
    value
        .strip_prefix("quiet:")
        .and_then(|h| h.trim().parse().ok())
}

impl Profiled {
    /// The huts it runs on (`none` when it has none).
    pub(crate) fn hut_values(&self) -> &[String] {
        self.values(&Facet::Hut)
    }

    fn values(&self, facet: &Facet) -> &[String] {
        self.values.get(facet.as_str()).map_or(&[], Vec::as_slice)
    }

    /// Whether it has one of `picked` for `facet`.
    fn has_any(&self, facet: &Facet, picked: &[String]) -> bool {
        if picked.is_empty() {
            return true;
        }
        let mine = self.values(facet);
        picked.iter().any(|value| {
            if *facet == Facet::Fresh
                && let Some(hours) = quiet_hours(value)
            {
                return self.state.is_open() && self.quiet_hours >= hours;
            }
            mine.contains(value)
        })
    }

    fn matches_text(&self, words: &[String], key: Option<i64>) -> bool {
        if words.is_empty() {
            return true;
        }
        if key == Some(self.issue.id.get()) {
            return true;
        }
        let title = self.issue.title.to_lowercase();
        let body = self
            .issue
            .body
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        words.iter().all(|w| title.contains(w) || body.contains(w))
    }
}

/// A filter's words, lowered, and the task number it may name ("T-212", "212").
fn text_of(filter: &TaskFilter) -> (Vec<String>, Option<i64>) {
    let words: Vec<String> = filter
        .text
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let key = match words.as_slice() {
        [one] => one
            .rsplit('-')
            .next()
            .and_then(|n| n.parse::<i64>().ok())
            .filter(|n| *n > 0),
        _ => None,
    };
    (words, key)
}

/// Whether `task` is kept by `filter`, leaving `skip` out (for its own counts). With no state
/// picked, only open tasks are kept, and those of paused projects only when a project is picked.
fn keeps(task: &Profiled, filter: &TaskFilter, skip: Option<&Facet>, facts: &Facts) -> bool {
    let (words, key) = text_of(filter);
    if !task.matches_text(&words, key) {
        return false;
    }
    let state_picked = !filter.values(&Facet::State).is_empty();
    if skip != Some(&Facet::State) && !state_picked && !task.state.is_open() {
        return false;
    }
    let project_picked = !filter.values(&Facet::Project).is_empty();
    if !project_picked && skip != Some(&Facet::Project) {
        let resting = task
            .issue
            .pid
            .and_then(|p| facts.project(p.get()))
            .is_some_and(|p| p.resting);
        if resting && task.state.is_open() {
            return false;
        }
    }
    filter
        .facets
        .iter()
        .filter(|p| Some(&p.facet) != skip)
        .all(|p| task.has_any(&p.facet, &p.values))
}

/// The tasks `filter` keeps, in `sort`'s order.
#[must_use]
pub(crate) fn apply<'a>(
    tasks: &'a [Profiled],
    filter: &TaskFilter,
    sort: &TaskSort,
    facts: &Facts,
) -> Vec<&'a Profiled> {
    let mut kept: Vec<&Profiled> = tasks
        .iter()
        .filter(|t| keeps(t, filter, None, facts))
        .collect();
    sort_tasks(&mut kept, sort, facts);
    kept
}

/// How many tasks `filter` keeps.
#[must_use]
pub(crate) fn count(tasks: &[Profiled], filter: &TaskFilter, facts: &Facts) -> u32 {
    let n = tasks
        .iter()
        .filter(|t| keeps(t, filter, None, facts))
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn priority_rank(p: i32) -> i32 {
    if p <= 0 { 5 } else { p }
}

fn deadline_of(t: &Issue) -> Option<Date> {
    day(t.due.as_ref()).or_else(|| day(t.deadline.as_ref()))
}

fn sort_tasks(tasks: &mut [&Profiled], sort: &TaskSort, facts: &Facts) {
    let section = |t: &Profiled| {
        TaskState::LIST_ORDER
            .iter()
            .position(|s| *s == t.state)
            .unwrap_or(TaskState::LIST_ORDER.len())
    };
    let board = |a: &Profiled, b: &Profiled| {
        section(a)
            .cmp(&section(b))
            .then_with(|| b.issue.today.cmp(&a.issue.today))
            .then_with(|| b.issue.score.total_cmp(&a.issue.score))
            .then_with(|| priority_rank(a.issue.priority).cmp(&priority_rank(b.issue.priority)))
            .then_with(|| a.issue.id.cmp(&b.issue.id))
    };
    let by_deadline =
        |a: &Profiled, b: &Profiled| match (deadline_of(&a.issue), deadline_of(&b.issue)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
    let project_place = |t: &Profiled| {
        t.issue
            .pid
            .and_then(|p| facts.projects.iter().position(|f| f.id == p.get()))
            .unwrap_or(usize::MAX)
    };
    match sort {
        TaskSort::Deadline => tasks.sort_by(|a, b| {
            by_deadline(a, b)
                .then_with(|| priority_rank(a.issue.priority).cmp(&priority_rank(b.issue.priority)))
                .then_with(|| board(a, b))
        }),
        TaskSort::Updated => tasks.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| board(a, b))),
        TaskSort::Priority => tasks.sort_by(|a, b| {
            priority_rank(a.issue.priority)
                .cmp(&priority_rank(b.issue.priority))
                .then_with(|| by_deadline(a, b))
                .then_with(|| board(a, b))
        }),
        TaskSort::Project => tasks.sort_by(|a, b| {
            project_place(a)
                .cmp(&project_place(b))
                .then_with(|| board(a, b))
        }),
        _ => tasks.sort_by(|a, b| board(a, b)),
    }
}

/// A value's words.
#[expect(clippy::too_many_lines, reason = "one arm per facet")]
fn label(facet: &Facet, value: &str, facts: &Facts) -> String {
    let none = |what: &str| format!("No {what}");
    let named = |map: &BTreeMap<i64, String>, what: &str| {
        if value == "none" {
            return none(what);
        }
        value
            .parse::<i64>()
            .ok()
            .and_then(|id| map.get(&id).cloned())
            .unwrap_or_else(|| value.to_owned())
    };
    match facet {
        Facet::State => TaskState::from(value).label().to_owned(),
        Facet::Project => {
            if value == "none" {
                return none("project");
            }
            value
                .parse::<i64>()
                .ok()
                .and_then(|id| facts.project(id))
                .map_or_else(|| value.to_owned(), |p| p.name.clone())
        }
        Facet::Area => named(&facts.areas, "area"),
        Facet::Goal => named(&facts.goals, "goal"),
        Facet::Owner => match value {
            "mine" => "Mine".to_owned(),
            "ember" => "Ember's".to_owned(),
            other => other.to_owned(),
        },
        Facet::Deadline => match value {
            "overdue" => "Overdue",
            "today" => "Due today",
            "week" => "Due this week",
            "month" => "Due this month",
            "later" => "Due later",
            "none" => "No deadline",
            other => other,
        }
        .to_owned(),
        Facet::Hard => match value {
            "hard" => "Hard deadline",
            "soft" => "Soft deadline",
            other => other,
        }
        .to_owned(),
        Facet::Decide => match value {
            "today" => "Decide today",
            "week" => "Decide this week",
            "month" => "Decide this month",
            "later" => "Decide later",
            other => other,
        }
        .to_owned(),
        Facet::Hut => {
            if value == "none" {
                return "No hut".to_owned();
            }
            facts
                .huts
                .get(value)
                .cloned()
                .unwrap_or_else(|| value.to_owned())
        }
        Facet::Fresh => match (value, quiet_hours(value)) {
            (_, Some(h)) => format!("Quiet {h}h+"),
            ("today", _) => "Moved today".to_owned(),
            ("week", _) => "Moved this week".to_owned(),
            ("stale", _) => "No live run".to_owned(),
            ("stuck", _) => "Stuck".to_owned(),
            (other, _) => other.to_owned(),
        },
        Facet::Plan => match value {
            "has" => "Has a plan",
            "none" => "No plan",
            other => other,
        }
        .to_owned(),
        Facet::Size => {
            if value == "none" {
                "Not sized".to_owned()
            } else {
                format!("Size {value}")
            }
        }
        Facet::Priority => match value {
            "1" => "Urgent",
            "2" => "High",
            "3" => "Medium",
            "4" => "Low",
            "0" => "No priority",
            other => other,
        }
        .to_owned(),
        Facet::Link => match value {
            "pr" => "Pull request",
            "ticket" => "Ticket",
            "chat" => "Chat",
            "thread" => "Coding thread",
            "none" => "Not linked",
            other => other,
        }
        .to_owned(),
        _ => value.to_owned(),
    }
}

/// The values a facet offers in its menu, in order, before counting.
fn menu(facet: &Facet, facts: &Facts) -> Vec<String> {
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    match facet {
        Facet::State => TaskState::LIST_ORDER
            .iter()
            .map(|s| s.as_str().to_owned())
            .collect(),
        Facet::Project => facts
            .projects
            .iter()
            .map(|p| p.id.to_string())
            .chain(["none".to_owned()])
            .collect(),
        Facet::Area => facts
            .areas
            .keys()
            .map(i64::to_string)
            .chain(["none".to_owned()])
            .collect(),
        Facet::Goal => facts
            .goals
            .keys()
            .map(i64::to_string)
            .chain(["none".to_owned()])
            .collect(),
        Facet::Owner => words(&["mine", "ember"]),
        Facet::Deadline => words(&["overdue", "today", "week", "month", "later", "none"]),
        Facet::Hard => words(&["hard", "soft"]),
        Facet::Decide => words(&["today", "week", "month", "later"]),
        Facet::Hut => facts
            .huts
            .keys()
            .cloned()
            .chain(["none".to_owned()])
            .collect(),
        Facet::Fresh => words(&["today", "week", "quiet:6", "stale", "stuck"]),
        Facet::Plan => words(&["has", "none"]),
        Facet::Size => words(&["S", "M", "L", "XL", "none"]),
        Facet::Priority => words(&["1", "2", "3", "4", "0"]),
        Facet::Link => words(&["pr", "ticket", "chat", "thread", "none"]),
        _ => Vec::new(),
    }
}

/// Each facet's values with their counts: how many tasks the filter keeps with that value in
/// place of the facet's own picks. A value no task has is left out unless it is picked; a hut
/// or value the menu doesn't know is added when a task has it.
#[must_use]
pub(crate) fn counts(tasks: &[Profiled], filter: &TaskFilter, facts: &Facts) -> Vec<FacetCounts> {
    Facet::ALL
        .iter()
        .map(|facet| {
            let picked = filter.values(facet);
            let pool: Vec<&Profiled> = tasks
                .iter()
                .filter(|t| keeps(t, filter, Some(facet), facts))
                .collect();
            let mut order = menu(facet, facts);
            if *facet == Facet::Fresh {
                for value in picked {
                    if quiet_hours(value).is_some() && !order.contains(value) {
                        order.retain(|v| quiet_hours(v).is_none());
                        order.insert(2, value.clone());
                    }
                }
            }
            for t in &pool {
                for value in t.values(facet) {
                    if !order.contains(value) {
                        order.push(value.clone());
                    }
                }
            }
            let state_picked = !filter.values(&Facet::State).is_empty();
            let values = order
                .into_iter()
                .filter_map(|value| {
                    let one = std::slice::from_ref(&value);
                    let n = pool
                        .iter()
                        .filter(|t| {
                            // With no state picked, closed tasks count only for the closed chips.
                            (*facet == Facet::State || state_picked || t.state.is_open())
                                && t.has_any(facet, one)
                        })
                        .count();
                    let n = u32::try_from(n).unwrap_or(u32::MAX);
                    (n > 0 || picked.contains(&value)).then(|| FacetValue {
                        label: label(facet, &value, facts),
                        value,
                        count: n,
                    })
                })
                .collect();
            FacetCounts {
                facet: facet.clone(),
                label: facet.label().to_owned(),
                values,
            }
        })
        .collect()
}

/// The built-in smart views, in their order.
#[must_use]
pub(crate) fn builtin_views() -> Vec<TaskView> {
    let view = |id: &str, name: &str, filter: TaskFilter, sort: Option<TaskSort>| TaskView {
        id: id.to_owned(),
        name: name.to_owned(),
        builtin: true,
        pinned: true,
        position: 0,
        filter,
        sort,
        count: 0,
        updated: None,
    };
    let f = TaskFilter::default;
    vec![
        view(
            "needs-today",
            "Needs you today",
            f().with(Facet::State, &["needs_you"])
                .with(Facet::Decide, &["today"]),
            Some(TaskSort::Deadline),
        ),
        view(
            "running",
            "Running now",
            f().with(Facet::State, &["running"]),
            Some(TaskSort::Updated),
        ),
        view(
            "stuck",
            "Stuck",
            f().with(Facet::Fresh, &["stuck"]),
            Some(TaskSort::Updated),
        ),
        view(
            "due-week",
            "Due this week",
            f().with(Facet::Deadline, &["overdue", "today", "week"]),
            Some(TaskSort::Deadline),
        ),
        view("mine", "Mine", f().with(Facet::Owner, &["mine"]), None),
        view(
            "done-recent",
            "Recently done",
            f().with(Facet::State, &["done"])
                .with(Facet::Fresh, &["week"]),
            Some(TaskSort::Updated),
        ),
    ]
}

#[cfg(test)]
mod tests;
