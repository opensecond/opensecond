//! What waits on which connection (ADR 0046 Section 3, item 3): the `dependency_links` the
//! gate observes and the routines declare, the counts every connection shows, the detail one
//! connection shows, and what a routine has to skip while a connection is out.
//!
//! - **Observed.** A call the gate let through that ended well and carries a task links the
//!   task, and each step of its plan being worked on then, to the connection's action group.
//! - **Declared.** A routine links itself to the connections it reads through in its Space:
//!   the morning brief (the owner's routine, and the briefings plugin's `read_calendar`) to
//!   the calendars and the messaging accounts of the Personal Space. They follow the
//!   connections there are: added, bound to the Space or not, disconnected.

use std::collections::{BTreeMap, BTreeSet};

use super::host::{ConnectionOutage, ConnectionStorageError, DependencyLink, SubjectKind};
use opensecond_api::connections::{
    ConnectionDependenciesPage, ConnectionDependents, ConnectionImpact, ConnectionView,
    DependencyLinkView, ImpactRoutine, ImpactStep, ImpactTask,
};
use opensecond_core::SpaceId;
use opensecond_core::task::TaskId;
use opensecond_core::task::plan::{StepId, StepState};
use opensecond_plugin_sdk::SkippedSource;

use super::catalog::Source;
use super::service::{ConnectionError, ConnectionService, Pass};
use opensecond_plugin_sdk::timestamp_to_api;

/// The morning brief, as a routine's subject id.
pub const MORNING_BRIEF: &str = "morning_brief";
/// Reading a calendar, as a capability.
pub const READ_CALENDAR: &str = "read_calendar";
/// Reading messages and mail, as a capability.
pub const READ_MESSAGES: &str = "read_messages";

/// What the gate saw a call for: kept with its pass until the call has run.
#[derive(Clone, Debug)]
pub(crate) struct Observed {
    pub(crate) connection: String,
    pub(crate) group: String,
    pub(crate) task: TaskId,
}

/// A plan step's subject id: `<task>:<step>`.
pub(crate) fn step_subject(task: TaskId, step: StepId) -> String {
    format!("{}:{step}", task.get())
}

/// The task and step a plan step's subject id names.
pub(crate) fn parse_step_subject(id: &str) -> Option<(TaskId, StepId)> {
    let (task, step) = id.split_once(':')?;
    Some((TaskId::new(task.parse().ok()?), step.parse().ok()?))
}

/// What reads through `source` on a routine's behalf, if anything: a calendar, or messages.
fn routine_capability(source: &Source) -> Option<&'static str> {
    match source {
        // Outlook is mail and calendar both: the brief reads its calendar.
        Source::GoogleCalendar(_) | Source::Hands | Source::Outlook(_) => Some(READ_CALENDAR),
        Source::Gmail(_)
        | Source::Imap(_)
        | Source::Slack(_)
        | Source::WhatsAppAssistant
        | Source::WhatsAppOwner => Some(READ_MESSAGES),
        _ => None,
    }
}

/// A routine's name in words.
fn routine_label(id: &str) -> String {
    match id {
        MORNING_BRIEF => "Morning brief".to_owned(),
        other => other.replace('_', " "),
    }
}

/// What `routine` skips now: each of its links to a connection that is out, with its line.
#[must_use]
pub fn skipped(rows: Vec<(String, String, String, String)>) -> Vec<SkippedSource> {
    let mut out = Vec::new();
    for (connection, capability, label, reason) in rows {
        out.push(SkippedSource {
            line: format!("{label} ({capability}): skipped — {reason}"),
            capability,
            connection,
            label,
            reason,
        });
    }
    // One line per connection and capability, the first of each.
    let mut seen = BTreeSet::new();
    out.retain(|s| seen.insert((s.capability.clone(), s.label.clone())));
    out
}

impl ConnectionService {
    /// Records what a call the gate let through, and that ended well, was for: its task, and
    /// each step of that task's plan being worked on then (sub-steps, not their parents).
    pub(crate) async fn observe(&self, observed: &Observed) {
        let now = self.now();

        let task = observed.task;
        let mut subjects = vec![(SubjectKind::Task, task.get().to_string())];
        if let Ok(Some(plan)) = self.inner.storage.task_plan(task).await {
            let parents: BTreeSet<StepId> = plan.steps.iter().filter_map(|s| s.parent).collect();
            subjects.extend(
                plan.steps
                    .iter()
                    .filter(|s| s.state == StepState::Doing && !parents.contains(&s.id))
                    .map(|s| (SubjectKind::PlanStep, step_subject(task, s.id))),
            );
        }
        for (kind, id) in subjects {
            if let Err(error) = self
                .inner
                .storage
                .dep_observe(kind, &id, &observed.connection, &observed.group, now)
                .await
            {
                tracing::warn!(%error, connection = %observed.connection, "a dependency link wasn't kept");
            }
        }
    }

    /// The observation `pass` carries, for [`Self::finish`].
    pub(crate) fn observed_of(pass: &Pass) -> Option<&Observed> {
        pass.observed.as_ref()
    }

    /// Keeps the routines' declared links in step with the connections `views` lists: the
    /// morning brief reads the calendars and the messaging accounts usable from the Personal
    /// Space (Main's), while it is a routine of the owner's or the briefings plugin runs.
    pub(crate) async fn declare_routines(
        &self,
        views: &[ConnectionView],
    ) -> Result<(), ConnectionError> {
        let brief_routine = self
            .inner
            .host_port
            .has_morning_brief_routine()
            .await
            .map_err(ConnectionError::Store)?;
        let brief_plugin = self.inner.host_port.briefings_reads_calendar();
        let mut wanted = BTreeSet::new();
        for view in views {
            if !view.spaces.contains(&SpaceId::PERSONAL.get()) {
                continue;
            }
            let Some(capability) = Source::of(&view.id).as_ref().and_then(routine_capability)
            else {
                continue;
            };
            let declared = match capability {
                READ_CALENDAR => brief_routine || brief_plugin,
                _ => brief_routine,
            };
            if declared {
                wanted.insert((view.id.clone(), capability.to_owned()));
            }
        }
        self.inner
            .storage
            .dep_declare(SubjectKind::Routine, MORNING_BRIEF, &wanted, self.now())
            .await?;
        Ok(())
    }

    /// How many open tasks, open steps and routines wait on each connection.
    pub(crate) async fn dependents(
        &self,
    ) -> Result<BTreeMap<String, ConnectionDependents>, ConnectionError> {
        let links = self.inner.storage.dep_links().await?;
        let open = self.open_steps(&links).await?;
        let mut tasks: BTreeMap<&str, BTreeSet<TaskId>> = BTreeMap::new();
        let mut out: BTreeMap<String, ConnectionDependents> = BTreeMap::new();
        for link in &links {
            let counts = out.entry(link.connection_id.clone()).or_default();
            match link.subject_kind {
                SubjectKind::Routine => counts.routines += 1,
                SubjectKind::Task => {
                    if let Ok(id) = link.subject_id.parse::<i64>()
                        && open.contains_key(&TaskId::new(id))
                    {
                        tasks
                            .entry(&link.connection_id)
                            .or_default()
                            .insert(TaskId::new(id));
                    }
                }
                SubjectKind::PlanStep => {
                    if let Some((task, step)) = parse_step_subject(&link.subject_id)
                        && open
                            .get(&task)
                            .is_some_and(|steps| steps.contains_key(&step))
                    {
                        counts.steps += 1;
                        tasks.entry(&link.connection_id).or_default().insert(task);
                    }
                }
            }
        }
        for (connection, ids) in tasks {
            if let Some(counts) = out.get_mut(connection) {
                counts.tasks = u32::try_from(ids.len()).unwrap_or(u32::MAX);
            }
        }
        Ok(out)
    }

    /// For each open task the links name: its unfinished steps, with their title and state.
    async fn open_steps(
        &self,
        links: &[DependencyLink],
    ) -> Result<BTreeMap<TaskId, BTreeMap<StepId, (String, StepState, bool)>>, ConnectionError>
    {
        let mut ids: BTreeSet<TaskId> = BTreeSet::new();
        for link in links {
            match link.subject_kind {
                SubjectKind::Task => {
                    if let Ok(id) = link.subject_id.parse::<i64>() {
                        ids.insert(TaskId::new(id));
                    }
                }
                SubjectKind::PlanStep => {
                    if let Some((task, _)) = parse_step_subject(&link.subject_id) {
                        ids.insert(task);
                    }
                }
                SubjectKind::Routine => {}
            }
        }
        let ids: Vec<TaskId> = ids.into_iter().collect();
        let open = self.inner.storage.tasks_open_among(&ids).await?;
        let plans = self.inner.storage.task_plans(&open).await?;
        Ok(open
            .into_iter()
            .map(|task| {
                let steps = plans.get(&task).map_or_else(BTreeMap::new, |plan| {
                    plan.steps
                        .iter()
                        .filter(|s| !s.state.is_finished())
                        .map(|s| (s.id, (s.title.clone(), s.state, s.blocked_reason.is_some())))
                        .collect()
                });
                (task, steps)
            })
            .collect())
    }

    /// What waits on the connection `view`, in detail: its open tasks, their steps that used
    /// it or that it blocked, and its routines with what each means now.
    pub(crate) async fn impact(
        &self,
        view: &ConnectionView,
    ) -> Result<ConnectionImpact, ConnectionError> {
        let links = self.inner.storage.dep_links_to(&view.id).await?;
        let open = self.open_steps(&links).await?;
        let reason = format!("connection:{}", view.id);
        let mut impact = ConnectionImpact::default();
        let mut task_ids: BTreeSet<TaskId> = BTreeSet::new();
        let mut steps: BTreeSet<(TaskId, StepId)> = BTreeSet::new();
        for link in &links {
            match link.subject_kind {
                SubjectKind::Task => {
                    if let Ok(id) = link.subject_id.parse::<i64>()
                        && open.contains_key(&TaskId::new(id))
                    {
                        task_ids.insert(TaskId::new(id));
                    }
                }
                SubjectKind::PlanStep => {
                    if let Some((task, step)) = parse_step_subject(&link.subject_id)
                        && open.get(&task).is_some_and(|s| s.contains_key(&step))
                    {
                        task_ids.insert(task);
                        steps.insert((task, step));
                    }
                }
                SubjectKind::Routine => {
                    let routine = routine_label(&link.subject_id);
                    let line = match self.inner.storage.dep_outage(&view.id).await? {
                        Some(out) => {
                            let what = match link.capability.as_str() {
                                READ_CALENDAR => "calendar",
                                READ_MESSAGES => "messages",
                                other => other,
                            };
                            let why = match out.reason.as_str() {
                                "expired" => "needs re-signing in",
                                "offline" => "is offline",
                                "disconnected" => "is disconnected",
                                other => other,
                            };
                            format!("{routine} skips its {what} while {} {why}.", out.label)
                        }
                        None => format!("{routine} reads through {} here.", view.label),
                    };
                    impact.routines.push(ImpactRoutine {
                        id: link.subject_id.clone(),
                        label: routine,
                        capability: link.capability.clone(),
                        line,
                    });
                }
            }
        }
        // The steps it blocked, even those no link names (a task-wide link blocked them).
        for (task, blocked) in self.inner.storage.tasks_blocked_for(&reason).await? {
            if open.contains_key(&task) || self.task_open(task).await {
                task_ids.insert(task);
                steps.extend(blocked.into_iter().map(|s| (task, s)));
            }
        }
        for task in &task_ids {
            if let Ok(Some(found)) = self.inner.storage.task_get(*task).await {
                impact.tasks.push(ImpactTask {
                    id: task.get(),
                    key: found.key.clone(),
                    title: found.title.clone(),
                    status: found.status.as_str().to_owned(),
                });
            }
        }
        let plans = self
            .inner
            .storage
            .task_plans(&task_ids.iter().copied().collect::<Vec<_>>())
            .await?;
        for (task, step) in steps {
            let Some(found) = plans
                .get(&task)
                .and_then(|p| p.steps.iter().find(|s| s.id == step))
            else {
                continue;
            };
            impact.steps.push(ImpactStep {
                task: task.get(),
                step,
                title: found.title.clone(),
                state: found.state.as_str().to_owned(),
                blocked: found.blocked_reason.as_deref() == Some(reason.as_str()),
            });
        }
        impact.steps.sort_by_key(|s| (!s.blocked, s.task, s.step));
        Ok(impact)
    }

    async fn task_open(&self, task: TaskId) -> bool {
        self.inner
            .storage
            .task_get(task)
            .await
            .ok()
            .flatten()
            .is_some_and(|t| t.status.is_open())
    }

    /// The connection `id`'s dependency links.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::NotFound`] for an id that names no connection, or the database's.
    pub async fn dependency_links(
        &self,
        id: &str,
    ) -> Result<ConnectionDependenciesPage, ConnectionError> {
        if Source::of(id).is_none() {
            return Err(ConnectionError::NotFound);
        }
        Ok(ConnectionDependenciesPage {
            links: self
                .inner
                .storage
                .dep_links_to(id)
                .await?
                .into_iter()
                .map(|link| DependencyLinkView {
                    subject_kind: link.subject_kind.as_str().to_owned(),
                    subject_id: link.subject_id,
                    connection: link.connection_id,
                    capability: link.capability,
                    origin: link.origin.as_str().to_owned(),
                    created_at: timestamp_to_api(link.created_at),
                    last_used_at: link.last_used_at.map(timestamp_to_api),
                })
                .collect(),
        })
    }

    /// The lines the routine `routine` says for what it skips while a connection is out.
    ///
    /// # Errors
    ///
    /// [`ConnectionStorageError`].
    pub async fn brief_skips(&self, routine: &str) -> Result<Vec<String>, ConnectionStorageError> {
        let outages: BTreeMap<String, ConnectionOutage> = self
            .inner
            .storage
            .dep_outages()
            .await?
            .into_iter()
            .map(|o| (o.connection_id.clone(), o))
            .collect();
        let rows = self
            .inner
            .storage
            .dep_links()
            .await?
            .into_iter()
            .filter(|link| link.subject_kind == SubjectKind::Routine && link.subject_id == routine)
            .filter_map(|link| {
                let outage = outages.get(&link.connection_id)?;
                Some((
                    link.connection_id,
                    link.capability,
                    outage.label.clone(),
                    outage.reason.clone(),
                ))
            })
            .collect();
        Ok(skipped(rows).into_iter().map(|s| s.line).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_subject_names_its_task_and_step() {
        assert_eq!(step_subject(TaskId::new(42), 3), "42:3");
        assert_eq!(parse_step_subject("42:3"), Some((TaskId::new(42), 3)));
        assert_eq!(parse_step_subject("42"), None);
        assert_eq!(parse_step_subject("x:3"), None);
    }

    #[test]
    fn routines_read_calendars_and_messages() {
        assert_eq!(
            routine_capability(&Source::GoogleCalendar("work".to_owned())),
            Some(READ_CALENDAR)
        );
        assert_eq!(routine_capability(&Source::Hands), Some(READ_CALENDAR));
        assert_eq!(
            routine_capability(&Source::Slack("acme".to_owned())),
            Some(READ_MESSAGES)
        );
        assert_eq!(routine_capability(&Source::Chrome(3)), None);
    }
}
