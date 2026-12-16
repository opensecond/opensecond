//! The Goals Compass: the owner's few ranked goals, what serves each (its own tasks, and every
//! task in a Space, a Channel or a subtree linked to it), how each one moves week by week, and
//! the drift nudges raised when a goal that matters most stands still while work goes elsewhere.
//!
//! A task serves a goal when it is tagged with it, or when the goal is linked to its Space, to
//! its Channel, or to the task itself or any task above it. Nothing here reads a project.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};

use super::{GoalId, Task, TaskId};
use crate::{RoomId, SpaceId};

/// The weeks a goal's trend covers, this week last.
pub const TREND_WEEKS: usize = 8;

/// A goal whose rank is at most this is one of the top goals a drift nudge watches.
pub const TOP_RANKS: i32 = 2;

/// A goal with a deadline at most this many days away is watched as a top goal is.
pub const DEADLINE_WATCH_DAYS: i64 = 14;

/// The steps done elsewhere in a week that make a still goal's week a drift.
pub const DRIFT_ELSEWHERE: u32 = 3;

/// The most drift nudges shown at once.
pub const MAX_NUDGES: usize = 3;

/// What a goal link points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LinkKind {
    /// A Space: every task in it.
    Space,
    /// A Channel: every task made in or moved to it.
    Channel,
    /// A task: it and everything under it.
    Task,
}

impl LinkKind {
    /// Its wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Space => "space",
            Self::Channel => "channel",
            Self::Task => "task",
        }
    }

    /// The kind `word` names; none for an unknown word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "space" => Some(Self::Space),
            "channel" => Some(Self::Channel),
            "task" => Some(Self::Task),
            _ => None,
        }
    }
}

/// One link of a goal to what serves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GoalLink {
    /// The goal.
    pub goal: GoalId,
    /// What it points at.
    pub kind: LinkKind,
    /// The id of the Space, Channel or task.
    pub target: i64,
}

/// Which goals each Space, Channel and task subtree serves, from the goals' links.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoalIndex {
    spaces: BTreeMap<SpaceId, BTreeSet<GoalId>>,
    rooms: BTreeMap<RoomId, BTreeSet<GoalId>>,
    tasks: BTreeMap<TaskId, BTreeSet<GoalId>>,
}

impl GoalIndex {
    /// The index of `links`.
    #[must_use]
    pub fn new(links: &[GoalLink]) -> Self {
        let mut index = Self::default();
        for link in links {
            match link.kind {
                LinkKind::Space => index
                    .spaces
                    .entry(SpaceId::new(link.target))
                    .or_default()
                    .insert(link.goal),
                LinkKind::Channel => index
                    .rooms
                    .entry(RoomId::new(link.target))
                    .or_default()
                    .insert(link.goal),
                LinkKind::Task => index
                    .tasks
                    .entry(TaskId::new(link.target))
                    .or_default()
                    .insert(link.goal),
            };
        }
        index
    }

    /// The goals `task` serves: its own, its Space's, its Channel's, and those linked to it or
    /// to any of `ancestors` (the tasks above it).
    #[must_use]
    pub fn goals_of(&self, task: &Task, ancestors: &[TaskId]) -> BTreeSet<GoalId> {
        let mut goals: BTreeSet<GoalId> = task.goal.into_iter().collect();
        if let Some(found) = task.space.and_then(|space| self.spaces.get(&space)) {
            goals.extend(found);
        }
        if let Some(found) = task.room.and_then(|room| self.rooms.get(&room)) {
            goals.extend(found);
        }
        for id in std::iter::once(&task.id).chain(ancestors) {
            if let Some(found) = self.tasks.get(id) {
                goals.extend(found);
            }
        }
        goals
    }

    /// The goals linked to the Space `space`.
    #[must_use]
    pub fn of_space(&self, space: SpaceId) -> BTreeSet<GoalId> {
        self.spaces.get(&space).cloned().unwrap_or_default()
    }
}

/// How a goal moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Health {
    /// A step this week.
    Moving,
    /// No step yet this week, but one last week (or it is new).
    Quiet,
    /// No step this week nor last.
    Drifting,
}

impl Health {
    /// Its wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Moving => "moving",
            Self::Quiet => "quiet",
            Self::Drifting => "drifting",
        }
    }
}

/// A goal's steps, week by week.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Momentum {
    /// Steps done this week.
    pub this_week: u32,
    /// Steps done last week.
    pub last_week: u32,
    /// Steps done in each of the last [`TREND_WEEKS`] weeks, oldest first, this week last.
    pub weekly: Vec<u32>,
    /// How it moves.
    pub health: Health,
}

/// The start of each of the last [`TREND_WEEKS`] weeks, oldest first, for this week's start.
#[must_use]
pub fn week_starts(this_week: Timestamp) -> Vec<Timestamp> {
    let week = SignedDuration::from_hours(24 * 7);
    (0..TREND_WEEKS)
        .rev()
        .map(|back| this_week - week * i32::try_from(back).unwrap_or(0))
        .collect()
}

/// The momentum of a goal whose steps were done at `done`, the week starting at `this_week`;
/// `since`: when the goal was set (a goal set after last week began isn't drifting yet).
#[must_use]
pub fn momentum(done: &[Timestamp], this_week: Timestamp, since: Option<Timestamp>) -> Momentum {
    let starts = week_starts(this_week);
    let week = SignedDuration::from_hours(24 * 7);
    let weekly: Vec<u32> = starts
        .iter()
        .map(|from| {
            let to = *from + week;
            u32::try_from(done.iter().filter(|at| **at >= *from && **at < to).count())
                .unwrap_or(u32::MAX)
        })
        .collect();
    let this = weekly.last().copied().unwrap_or(0);
    let last = weekly
        .len()
        .checked_sub(2)
        .and_then(|i| weekly.get(i))
        .copied()
        .unwrap_or(0);
    let last_start = this_week - week;
    let health = if this > 0 {
        Health::Moving
    } else if last > 0 || since.is_some_and(|since| since >= last_start) {
        Health::Quiet
    } else {
        Health::Drifting
    };
    Momentum {
        this_week: this,
        last_week: last,
        weekly,
        health,
    }
}

/// A goal as a drift nudge weighs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watched {
    /// The goal.
    pub goal: GoalId,
    /// Its title.
    pub title: String,
    /// Its rank (1 matters most).
    pub rank: i32,
    /// Its deadline.
    pub deadline: Option<Date>,
    /// Its nudges are hidden until then (a day or an instant, as text).
    pub snoozed_until: Option<String>,
    /// Its steps this week.
    pub this_week: u32,
}

/// A nudge: a goal that matters stands still while work goes elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nudge {
    /// The goal.
    pub goal: GoalId,
    /// Why, in a line.
    pub reason: String,
    /// What to do about it, in a line.
    pub suggested_action: String,
}

/// Whether a goal snoozed `until` (a day or an instant, as text) is still snoozed at `now` (an
/// instant as text): a day snoozes through its own end, an instant until it passes.
#[must_use]
pub fn snoozed(until: Option<&str>, now: &str) -> bool {
    until.is_some_and(|until| {
        let until = until.trim();
        if until.is_empty() {
            return false;
        }
        if until.len() == 10 {
            // A bare day: snoozed through that whole day.
            until >= now.get(..10).unwrap_or(now)
        } else {
            until > now
        }
    })
}

/// The drift nudges for `goals` (ranked or not): a top goal, or one whose deadline is at most
/// [`DEADLINE_WATCH_DAYS`] away, with no step this week while `elsewhere` steps (at least
/// [`DRIFT_ELSEWHERE`]) were done for other work; a snoozed goal is skipped. At most
/// [`MAX_NUDGES`], the best ranked first.
#[must_use]
pub fn nudges(goals: &[Watched], elsewhere: u32, today: Date, now: &str) -> Vec<Nudge> {
    if elsewhere < DRIFT_ELSEWHERE {
        return Vec::new();
    }
    let mut watched: Vec<&Watched> = goals
        .iter()
        .filter(|g| g.this_week == 0)
        .filter(|g| !snoozed(g.snoozed_until.as_deref(), now))
        .filter(|g| {
            g.rank <= TOP_RANKS
                || g.deadline.is_some_and(|d| {
                    (d - today).get_days() <= i32::try_from(DEADLINE_WATCH_DAYS).unwrap_or(14)
                })
        })
        .collect();
    watched.sort_by_key(|g| (g.rank, g.goal));
    watched
        .into_iter()
        .take(MAX_NUDGES)
        .map(|g| {
            let due = g.deadline.map(|d| {
                let days = (d - today).get_days();
                match days.cmp(&0) {
                    std::cmp::Ordering::Less => format!(" Its deadline ({d}) has passed."),
                    std::cmp::Ordering::Equal => " Its deadline is today.".to_owned(),
                    std::cmp::Ordering::Greater => format!(
                        " Its deadline is in {days} day{}.",
                        if days == 1 { "" } else { "s" }
                    ),
                }
            });
            Nudge {
                goal: g.goal,
                reason: format!(
                    "No step on \"{}\" (rank {}) this week, while {elsewhere} step{} went to other work.{}",
                    g.title,
                    g.rank,
                    if elsewhere == 1 { "" } else { "s" },
                    due.unwrap_or_default()
                ),
                suggested_action: match g.deadline {
                    Some(d) => format!(
                        "Pick one small next step for \"{}\" and put it on Today, before {d}.",
                        g.title
                    ),
                    None => format!(
                        "Pick one small next step for \"{}\" and put it on Today.",
                        g.title
                    ),
                },
            }
        })
        .collect()
}

/// A goal's weight in a task's Today score, by the goal's rank (1 matters most).
#[must_use]
pub fn rank_weight(rank: i32) -> f64 {
    match rank {
        i32::MIN..=0 => 0.0,
        1 => 6.0,
        2 => 4.5,
        3 => 3.0,
        4 => 2.0,
        5 => 1.0,
        _ => 0.5,
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::task::tests::task;

    fn at(day: Date) -> Timestamp {
        day.to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            + SignedDuration::from_hours(12)
    }

    #[test]
    fn a_task_serves_its_own_goal_and_those_of_its_space_channel_and_subtree() {
        let index = GoalIndex::new(&[
            GoalLink {
                goal: GoalId::new(1),
                kind: LinkKind::Space,
                target: 2,
            },
            GoalLink {
                goal: GoalId::new(2),
                kind: LinkKind::Channel,
                target: 7,
            },
            GoalLink {
                goal: GoalId::new(3),
                kind: LinkKind::Task,
                target: 10,
            },
        ]);
        let mut t = task(11);
        t.goal = Some(GoalId::new(4));
        t.space = Some(SpaceId::new(2));
        t.room = Some(RoomId::new(7));
        let goals = index.goals_of(&t, &[TaskId::new(10)]);
        assert_eq!(
            goals,
            [1, 2, 3, 4]
                .into_iter()
                .map(GoalId::new)
                .collect::<BTreeSet<_>>()
        );
        let mut other = task(12);
        other.space = Some(SpaceId::PERSONAL);
        assert_eq!(index.goals_of(&other, &[]), BTreeSet::new());
        assert_eq!(index.of_space(SpaceId::new(2)).len(), 1);
    }

    #[test]
    fn momentum_counts_each_week_and_reads_its_health() {
        let this_week = at(date(2026, 12, 13)) - SignedDuration::from_hours(12);
        let done = [
            at(date(2026, 12, 14)),
            at(date(2026, 12, 15)),
            at(date(2026, 12, 8)),
            at(date(2026, 10, 1)),
        ];
        let m = momentum(&done, this_week, None);
        assert_eq!(m.this_week, 2);
        assert_eq!(m.last_week, 1);
        assert_eq!(m.weekly.len(), TREND_WEEKS);
        assert_eq!(
            m.weekly.iter().sum::<u32>(),
            3,
            "a step older than 8 weeks is left out"
        );
        assert_eq!(m.health, Health::Moving);

        let quiet = momentum(&done[2..], this_week, None);
        assert_eq!(quiet.health, Health::Quiet);
        let drifting = momentum(&done[3..], this_week, None);
        assert_eq!(drifting.health, Health::Drifting);
        let new = momentum(&[], this_week, Some(this_week));
        assert_eq!(
            new.health,
            Health::Quiet,
            "a goal set this week isn't drifting yet"
        );
    }

    fn watched(id: i64, rank: i32, this_week: u32) -> Watched {
        Watched {
            goal: GoalId::new(id),
            title: format!("Goal {id}"),
            rank,
            deadline: None,
            snoozed_until: None,
            this_week,
        }
    }

    #[test]
    fn a_still_top_goal_drifts_while_work_goes_elsewhere() {
        let today = date(2026, 12, 16);
        let now = "2026-12-16T09:00:00Z";
        let goals = [
            watched(1, 1, 0),
            watched(2, 2, 3),
            watched(3, 3, 0),
            Watched {
                deadline: Some(date(2026, 12, 20)),
                ..watched(4, 4, 0)
            },
        ];
        let found = nudges(&goals, 5, today, now);
        let ids: Vec<i64> = found.iter().map(|n| n.goal.get()).collect();
        assert_eq!(
            ids,
            [1, 4],
            "the moving goal and a low one with no deadline are left"
        );
        assert!(found[1].reason.contains("in 4 days"), "{}", found[1].reason);
        assert!(
            nudges(&goals, 2, today, now).is_empty(),
            "too little work elsewhere"
        );
    }

    #[test]
    fn a_snoozed_goal_raises_no_nudge_until_the_snooze_passes() {
        let today = date(2026, 12, 16);
        let goal = Watched {
            snoozed_until: Some("2026-12-18".to_owned()),
            ..watched(1, 1, 0)
        };
        let none: [Nudge; 0] = [];
        assert_eq!(
            nudges(
                std::slice::from_ref(&goal),
                5,
                today,
                "2026-12-16T09:00:00Z"
            ),
            none
        );
        assert_eq!(
            nudges(
                std::slice::from_ref(&goal),
                5,
                today,
                "2026-12-18T23:00:00Z"
            ),
            none
        );
        assert_eq!(nudges(&[goal], 5, today, "2026-12-19T00:00:01Z").len(), 1);
        assert!(snoozed(
            Some("2026-12-16T10:00:00Z"),
            "2026-12-16T09:00:00Z"
        ));
        assert!(!snoozed(
            Some("2026-12-16T08:00:00Z"),
            "2026-12-16T09:00:00Z"
        ));
        assert!(!snoozed(None, "2026-12-16T09:00:00Z"));
    }

    #[test]
    fn link_kinds_read_their_words() {
        for kind in [LinkKind::Space, LinkKind::Channel, LinkKind::Task] {
            assert_eq!(LinkKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(LinkKind::parse("project"), None);
        assert!(rank_weight(1) > rank_weight(2));
        assert!((rank_weight(0)).abs() < f64::EPSILON);
    }
}
