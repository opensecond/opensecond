//! The Goals Compass: each goal's links to the Spaces, Channels and task subtrees that serve
//! it, its momentum week by week (every task done that serves it, tagged or not), its open work,
//! and the drift nudges; and the goal's own changes (links, deadline, snooze).

use std::collections::{BTreeMap, BTreeSet};

use jiff::{SignedDuration, Timestamp};
use opensecond_api as api;
use opensecond_api::goals::{
    CompassGoal, DriftNudge, GoalCompass, GoalHealth, GoalLinkKind, GoalLinkRef, GoalLinkWrite,
    GoalLinks, GoalMomentum, GoalPatch,
};
use opensecond_api::task_actions::Edit;
use opensecond_core::task::board::week_start;
use opensecond_core::task::compass::{self, GoalIndex, GoalLink, Health, LinkKind};
use opensecond_core::task::rollup::Family;
use opensecond_core::task::{GoalId, Status, Task, TaskId};
use opensecond_core::{RoomId, SpaceId};

use super::{TaskError, TaskService, shape};
use opensecond_server_foundation::convert::timestamp_to_api;

use crate::plan::{GoalChange, day_or_instant};

/// A nudge's snooze when no day is given: a week.
const SNOOZE_DEFAULT_DAYS: i64 = 7;

fn link_kind(kind: &GoalLinkKind) -> Result<LinkKind, TaskError> {
    LinkKind::parse(kind.as_str()).ok_or_else(|| {
        TaskError::refused(format!(
            "a goal links to a space, a channel or a task, not \"{}\"",
            kind.as_str()
        ))
    })
}

fn health(h: Health) -> GoalHealth {
    GoalHealth::from(h.as_str())
}

/// The goals each of `tasks` serves, through `index` and its ancestors in `family`.
pub(super) fn served(
    index: &GoalIndex,
    family: &Family,
    tasks: &[Task],
) -> BTreeMap<TaskId, BTreeSet<GoalId>> {
    tasks
        .iter()
        .map(|t| (t.id, index.goals_of(t, &family.ancestors(t.id))))
        .collect()
}

impl TaskService {
    /// Which goals each Space, Channel and subtree serves, from every goal's links.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub(super) async fn goal_index(&self) -> Result<GoalIndex, TaskError> {
        Ok(GoalIndex::new(&self.goal_links.all().await?))
    }

    /// The goal `id`, when there is one.
    async fn known_goal(&self, id: i64) -> Result<api::tasks::Goal, TaskError> {
        self.plan
            .goals()
            .await?
            .into_iter()
            .find(|g| g.id.get() == id)
            .ok_or_else(|| TaskError::refused(format!("no goal {id}")))
    }

    /// Whether there is a goal `id`.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn has_goal(&self, id: i64) -> Result<bool, TaskError> {
        Ok(self.plan.goals().await?.iter().any(|g| g.id.get() == id))
    }

    /// A link to make, checked: its target exists.
    async fn checked_link(&self, goal: i64, write: &GoalLinkWrite) -> Result<GoalLink, TaskError> {
        let kind = link_kind(&write.target_kind)?;
        let target: i64 = write
            .target_id
            .trim()
            .parse()
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(|| {
                TaskError::refused(format!(
                    "\"{}\" is not a {} id",
                    write.target_id,
                    kind.as_str()
                ))
            })?;
        let exists = match kind {
            LinkKind::Space => self.spaces.get(SpaceId::new(target)).await?.is_some(),
            LinkKind::Channel => self.rooms.get(RoomId::new(target)).await?.is_some(),
            LinkKind::Task => self.tasks.get(TaskId::new(target)).await?.is_some(),
        };
        if !exists {
            return Err(TaskError::refused(format!("no {} {target}", kind.as_str())));
        }
        Ok(GoalLink {
            goal: GoalId::new(goal),
            kind,
            target,
        })
    }

    /// `links` as the contract writes them, with what each points at by name (a link whose
    /// target is gone is left out).
    async fn link_refs(&self, links: &[GoalLink]) -> Result<Vec<GoalLinkRef>, TaskError> {
        let mut refs = Vec::with_capacity(links.len());
        for link in links {
            let found = match link.kind {
                LinkKind::Space => self
                    .spaces
                    .get(SpaceId::new(link.target))
                    .await?
                    .map(|space| (space.name, None, Some(space.id.get()))),
                LinkKind::Channel => match self.rooms.get(RoomId::new(link.target)).await? {
                    Some(room) => Some((
                        room.name,
                        None,
                        self.tasks.space_of_room(room.id).await?.map(SpaceId::get),
                    )),
                    None => None,
                },
                LinkKind::Task => self.tasks.get(TaskId::new(link.target)).await?.map(|t| {
                    let key = t.key();
                    (t.title, Some(key), t.space.map(SpaceId::get))
                }),
            };
            if let Some((name, key, space_id)) = found {
                refs.push(GoalLinkRef {
                    target_kind: GoalLinkKind::from(link.kind.as_str()),
                    target_id: link.target.to_string(),
                    name,
                    key,
                    space_id,
                });
            }
        }
        Ok(refs)
    }

    /// The links of the goal `goal`.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a goal that isn't there; [`TaskError::Db`].
    pub async fn goal_links(&self, goal: i64) -> Result<GoalLinks, TaskError> {
        self.known_goal(goal).await?;
        let links = self.goal_links.of_goal(GoalId::new(goal)).await?;
        Ok(GoalLinks {
            goal_id: api::ids::GoalId::new(goal),
            links: self.link_refs(&links).await?,
        })
    }

    /// Links the goal `goal` to a Space, a Channel or a task subtree; its links after.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a goal or a target that isn't there; [`TaskError::Db`].
    pub async fn link_goal(
        &self,
        goal: i64,
        write: &GoalLinkWrite,
    ) -> Result<GoalLinks, TaskError> {
        self.known_goal(goal).await?;
        let link = self.checked_link(goal, write).await?;
        self.goal_links.add(link, self.now()).await?;
        self.plan.announce(Some(goal), "links");
        self.goal_links(goal).await
    }

    /// Unlinks the goal `goal` from a target (nothing when it wasn't linked); its links after.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a goal that isn't there or a link it can't read;
    /// [`TaskError::Db`].
    pub async fn unlink_goal(
        &self,
        goal: i64,
        write: &GoalLinkWrite,
    ) -> Result<GoalLinks, TaskError> {
        self.known_goal(goal).await?;
        let kind = link_kind(&write.target_kind)?;
        if let Ok(target) = write.target_id.trim().parse::<i64>() {
            self.goal_links
                .remove(GoalLink {
                    goal: GoalId::new(goal),
                    kind,
                    target,
                })
                .await?;
        }
        self.plan.announce(Some(goal), "links");
        self.goal_links(goal).await
    }

    /// Replaces every link of the goal `goal` with `writes`; its links after.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a goal or a target that isn't there (nothing changes then);
    /// [`TaskError::Db`].
    pub async fn set_goal_links(
        &self,
        goal: i64,
        writes: &[GoalLinkWrite],
    ) -> Result<GoalLinks, TaskError> {
        self.known_goal(goal).await?;
        let mut links = Vec::with_capacity(writes.len());
        for write in writes {
            links.push(self.checked_link(goal, write).await?);
        }
        self.goal_links
            .replace(GoalId::new(goal), &links, self.now())
            .await?;
        self.plan.announce(Some(goal), "links");
        self.goal_links(goal).await
    }

    /// Removes the goal `id` and its links.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn drop_goal(&self, id: i64) -> Result<(), TaskError> {
        self.plan.drop_goal(id).await?;
        self.goal_links.drop_goal(GoalId::new(id)).await?;
        Ok(())
    }

    /// Snoozes the goal's drift nudges until `until` (a day or an instant; none: a week from
    /// now); the goal after.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a goal that isn't there or a time it can't read;
    /// [`TaskError::Db`].
    pub async fn snooze_nudge(
        &self,
        goal: i64,
        until: Option<&str>,
    ) -> Result<api::tasks::Goal, TaskError> {
        self.known_goal(goal).await?;
        let until = match until.map(str::trim).filter(|u| !u.is_empty()) {
            Some(until) => day_or_instant(until)?,
            None => (self.now() + SignedDuration::from_hours(24 * SNOOZE_DEFAULT_DAYS)).to_string(),
        };
        let saved = self
            .plan
            .set_goal(GoalChange {
                id: Some(goal),
                nudge_snoozed_until: Some(Some(until)),
                ..GoalChange::default()
            })
            .await?;
        self.plan.announce(Some(goal), "snoozed");
        Ok(saved)
    }

    /// Changes the goal `goal` as `patch` says; the goal after.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a goal that isn't there or a value it doesn't take;
    /// [`TaskError::Db`].
    pub async fn patch_goal(
        &self,
        goal: i64,
        patch: &GoalPatch,
    ) -> Result<api::tasks::Goal, TaskError> {
        self.known_goal(goal).await?;
        let edit = |e: &Edit<String>| match e {
            Edit::Keep => None,
            Edit::Clear => Some(None),
            Edit::Set(text) => Some(Some(text.clone())),
        };
        Ok(self
            .plan
            .set_goal(GoalChange {
                id: Some(goal),
                title: patch.title.clone().filter(|t| !t.trim().is_empty()),
                why: patch.why.clone().filter(|w| !w.trim().is_empty()),
                rank: patch.rank,
                status: None,
                short: edit(&patch.short),
                deadline: match &patch.deadline {
                    Edit::Keep => None,
                    Edit::Clear => Some(None),
                    Edit::Set(day) => Some(Some(day.as_str().to_owned())),
                },
                nudge_snoozed_until: edit(&patch.nudge_snoozed_until),
            })
            .await?)
    }

    /// The Goals Compass: every goal, ranked, with its links, momentum and open work, and the
    /// drift nudges in front of the owner now.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn compass(&self) -> Result<GoalCompass, TaskError> {
        let now = self.now();
        let this_week = week_start(now, &self.zone);
        let starts = compass::week_starts(this_week);
        let first = starts.first().copied().unwrap_or(this_week);
        let records = self.plan.goal_records().await?;
        let links = self.goal_links.all().await?;
        let index = GoalIndex::new(&links);
        let family = self.tasks.family().await?;
        let done = self
            .tasks
            .done_between(first, now + SignedDuration::from_secs(1))
            .await?;
        let open = self.tasks.open().await?;
        let done_goals = served(&index, &family, &done);
        let open_goals = served(&index, &family, &open);
        let mut steps: BTreeMap<GoalId, Vec<Timestamp>> = BTreeMap::new();
        for t in &done {
            if let Some(at) = t.done_at {
                for goal in done_goals.get(&t.id).into_iter().flatten() {
                    steps.entry(*goal).or_default().push(at);
                }
            }
        }
        let elsewhere = u32::try_from(
            done.iter()
                .filter(|t| t.done_at.is_some_and(|at| at >= this_week))
                .count(),
        )
        .unwrap_or(u32::MAX);
        let today = now.to_zoned_datetime(self.zone.clone()).date();
        let mut goals = Vec::with_capacity(records.len());
        let mut watched = Vec::with_capacity(records.len());
        for record in records {
            let g = record.goal;
            let id = GoalId::new(g.id.get());
            let momentum = compass::momentum(
                steps.get(&id).map_or(&[][..], Vec::as_slice),
                this_week,
                record.since,
            );
            let serving: Vec<&Task> = open
                .iter()
                .filter(|t| t.status != Status::Canceled)
                .filter(|t| {
                    open_goals
                        .get(&t.id)
                        .is_some_and(|goals| goals.contains(&id))
                })
                .collect();
            let mine: Vec<GoalLink> = links.iter().filter(|l| l.goal == id).copied().collect();
            watched.push(compass::Watched {
                goal: id,
                title: g.title.clone(),
                rank: g.rank,
                deadline: g.deadline.as_ref().and_then(|d| d.as_str().parse().ok()),
                snoozed_until: g.nudge_snoozed_until.clone(),
                this_week: momentum.this_week,
            });
            goals.push(CompassGoal {
                id: g.id,
                rank: g.rank,
                title: g.title,
                short: g.short,
                why: g.why,
                status: g.status,
                deadline: g.deadline,
                nudge_snoozed_until: g.nudge_snoozed_until,
                links: self.link_refs(&mine).await?,
                open_tasks_count: u32::try_from(serving.len()).unwrap_or(u32::MAX),
                next_deadline: serving.iter().filter_map(|t| t.due).min().map(shape::day),
                momentum: GoalMomentum {
                    done_this_week: momentum.this_week,
                    done_last_week: momentum.last_week,
                    weekly_trend: momentum.weekly,
                    week_starts: starts.iter().copied().map(timestamp_to_api).collect(),
                    health: health(momentum.health),
                },
            });
        }
        let nudges = compass::nudges(&watched, elsewhere, today, &now.to_string())
            .into_iter()
            .map(|n| DriftNudge {
                goal_id: api::ids::GoalId::new(n.goal.get()),
                reason: n.reason,
                suggested_action: n.suggested_action,
                can_snooze: true,
            })
            .collect();
        Ok(GoalCompass {
            ultimate_concern: self.plan.concern().await?,
            goals,
            nudges,
            week_start: timestamp_to_api(this_week),
        })
    }
}
