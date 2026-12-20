//! The lifecycle of every connection (ADR 0046 Section 3, item 3): when one goes out and when
//! it comes back, acted on once each.
//!
//! The connector library pinned today raises no lifecycle events of its own, so the server
//! raises the same five ([`LifecycleEvent`]) by comparing each connection's state, computed in
//! one place, with the outage it last kept for it (`connection_outages`):
//!
//! - **Out** (`AuthExpired`, `Paused`, or `HealthChanged` to down): the outage is kept; the
//!   plan steps waiting on it (its dependency links) are blocked with `blocked_reason =
//!   connection:<id>` and a note saying what needs attention. An expired sign-in also raises
//!   its one Needs-you item (`connection_auth`): an owner's task waiting on them, however
//!   often the connection fails, out of sight while the owner's snooze lasts and back when it
//!   ends. `connection.auth_expired` goes out on the live stream.
//! - **Back** (`Recovered`, or `Resumed` while healthy): only the steps whose reason is still
//!   exactly `connection:<id>` resume (Risk Guardrail #3): a step anyone changed since stays as
//!   they left it. The Needs-you item is withdrawn with a receipt, and `connection.recovered`
//!   goes out.
//!
//! [`ConnectionService::reconcile`] does all of it, one pass at a time. It runs every minute,
//! at once after a sign-in state changes, after a change through `PATCH`, and when the gate
//! refuses a call because a connection is out.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use jiff::Timestamp;
use opensecond_api::connections::{
    CONNECTION_AUTH_ALERT, ConnectionAlert, ConnectionEvent, ConnectionLifecycle, ConnectionView,
};
use opensecond_core::task::plan::{StepId, StepState};
use opensecond_core::task::{Owner, TaskChange, TaskId, Who};
use opensecond_db::{ConnectionOutage, NewTask, SubjectKind};
use tokio_util::sync::CancellationToken;

use super::dependencies::parse_step_subject;
use super::{ConnectionError, ConnectionService};
use crate::app::AppState;

/// What happened to a connection, as the library's `LifecycleSink` names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifecycleEvent {
    /// Its sign-in expired.
    AuthExpired(String),
    /// It works again after its sign-in expired or it was down.
    Recovered(String),
    /// Its health changed: down (`true`) or back up.
    HealthChanged(String, bool),
    /// The owner paused it.
    Paused(String),
    /// The owner resumed it.
    Resumed(String),
}

/// Why a connection is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutReason {
    /// Its sign-in expired.
    AuthExpired,
    /// The owner paused it.
    Paused,
    /// It doesn't answer.
    Down,
}

impl OutReason {
    /// Its word, as stored and sent.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthExpired => "auth_expired",
            Self::Paused => "paused",
            Self::Down => "down",
        }
    }

    /// The step note for a step waiting on `label`.
    fn note(self, label: &str) -> String {
        match self {
            Self::AuthExpired => {
                format!("Waiting on {label}: it needs sign-in again in Connections")
            }
            Self::Paused => format!("Waiting on {label}: it is paused in Connections"),
            Self::Down => format!("Waiting on {label}: it isn't answering"),
        }
    }
}

/// Why `view` is out, if it is.
#[must_use]
pub fn out_reason(view: &ConnectionView) -> Option<OutReason> {
    if view.paused.is_some() {
        Some(OutReason::Paused)
    } else if view.auth == "expired" {
        Some(OutReason::AuthExpired)
    } else if view.health.as_ref().is_some_and(|h| h.status == "down") {
        Some(OutReason::Down)
    } else {
        None
    }
}

/// The structured reason of a step blocked for the connection `id`.
#[must_use]
pub fn blocked_reason(id: &str) -> String {
    format!("connection:{id}")
}

/// The Needs-you item `outage` carries, if any.
pub(crate) fn alert_of(outage: &ConnectionOutage) -> Option<ConnectionAlert> {
    let task = outage.alert_task?;
    Some(ConnectionAlert {
        kind: CONNECTION_AUTH_ALERT.to_owned(),
        connection: outage.connection_id.clone(),
        task,
        title: alert_title(&outage.label),
        snoozed: outage.alert_snoozed,
        action: "reauth".to_owned(),
        reauth: opensecond_api::paths::connection_reauth(&outage.connection_id),
    })
}

/// `view` with its outage's Needs-you item joined in.
fn joined(view: &ConnectionView, outage: &ConnectionOutage) -> ConnectionView {
    let mut view = view.clone();
    view.alert = alert_of(outage);
    view
}

fn alert_title(label: &str) -> String {
    format!("Sign in to {label} again")
}

impl ConnectionService {
    /// Looks every `every` (and at once when a sign-in state changes) until `stop`: one
    /// [`Self::reconcile`] each time; a failed one is logged and the next tries again.
    pub async fn keep_watching(self, app: AppState, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let nudge = std::sync::Arc::clone(&self.inner.nudge);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
                () = nudge.notified() => {}
            }
            if let Err(error) = self.reconcile(&app).await {
                tracing::warn!(%error, "connections: their lifecycle wasn't looked at");
            }
        }
    }

    /// Compares every connection's state with the outage kept for it and acts on each change
    /// once: declared links kept in step, steps blocked and resumed, Needs-you items raised,
    /// snoozed, brought back and withdrawn, and the live stream told. What happened, in order.
    ///
    /// A connection missing from the list for now (an MCP server no session reports, the Mac
    /// asleep) keeps its outage: only a disconnect ends one without its coming back.
    ///
    /// # Errors
    ///
    /// [`ConnectionError`]: the views, or the database.
    pub async fn reconcile(&self, app: &AppState) -> Result<Vec<LifecycleEvent>, ConnectionError> {
        let _one_at_a_time = self.inner.watching.lock().await;
        let views = self.views(app).await?;
        self.declare_routines(app, &views).await?;
        let outages: BTreeMap<String, ConnectionOutage> = self
            .inner
            .dependencies
            .outages()
            .await?
            .into_iter()
            .map(|o| (o.connection_id.clone(), o))
            .collect();
        let mut events = Vec::new();
        for view in &views {
            let was = outages.get(&view.id);
            match (was, out_reason(view)) {
                (None, None) => {}
                (Some(out), Some(reason)) if out.reason == reason.as_str() => {
                    self.keep_alert(app, view, out.clone()).await?;
                }
                (was, Some(reason)) => {
                    events.push(self.went_out(app, view, was.cloned(), reason).await?);
                }
                (Some(out), None) => events.push(self.came_back(app, view, out).await?),
            }
        }
        Ok(events)
    }

    /// `view` went out for `reason` (or out for another reason than `was`).
    async fn went_out(
        &self,
        app: &AppState,
        view: &ConnectionView,
        was: Option<ConnectionOutage>,
        reason: OutReason,
    ) -> Result<LifecycleEvent, ConnectionError> {
        let now = self.now();
        let first = was.is_none();
        let was_expired = was.as_ref().is_some_and(|o| o.reason == "auth_expired");
        let mut outage = was.unwrap_or_else(|| ConnectionOutage {
            connection_id: view.id.clone(),
            reason: reason.as_str().to_owned(),
            label: view.label.clone(),
            since: now,
            alert_task: None,
            alert_snoozed: false,
        });
        reason.as_str().clone_into(&mut outage.reason);
        outage.label.clone_from(&view.label);
        if reason == OutReason::AuthExpired {
            outage = self.raise_alert(app, view, outage).await;
        } else if was_expired {
            let receipt = format!(
                "{} is signed in again; it is {} now.",
                view.label,
                if reason == OutReason::Paused {
                    "paused"
                } else {
                    "not answering"
                }
            );
            self.withdraw_alert(app, &outage, &receipt).await;
            outage.alert_task = None;
            outage.alert_snoozed = false;
        }
        self.inner.dependencies.put_outage(&outage).await?;
        // Steps are blocked once, when it first goes out: a step the owner moves on by hand
        // while it is still out is theirs.
        let blocked = if first {
            self.block_dependents(app, &view.id, reason.note(&view.label))
                .await?
        } else {
            0
        };
        tracing::info!(connection = %view.id, reason = reason.as_str(), blocked, "a connection went out");
        let event = ConnectionEvent {
            id: view.id.clone(),
            connection: Some(joined(view, &outage)),
            flow: None,
            lifecycle: (reason == OutReason::AuthExpired).then(|| ConnectionLifecycle {
                event: "auth_expired".to_owned(),
                reason: reason.as_str().to_owned(),
                blocked_steps: blocked,
                resumed_steps: 0,
                alert: alert_of(&outage),
            }),
            routing: None,
        };
        self.tell(event);
        Ok(match reason {
            OutReason::AuthExpired => LifecycleEvent::AuthExpired(view.id.clone()),
            OutReason::Paused => LifecycleEvent::Paused(view.id.clone()),
            OutReason::Down => LifecycleEvent::HealthChanged(view.id.clone(), true),
        })
    }

    /// `view` works again after `outage`.
    async fn came_back(
        &self,
        app: &AppState,
        view: &ConnectionView,
        outage: &ConnectionOutage,
    ) -> Result<LifecycleEvent, ConnectionError> {
        let resumed = self.resume_dependents(app, &view.id).await?;
        let alert = alert_of(outage);
        if outage.alert_task.is_some() {
            let receipt = match resumed {
                0 => format!("{} works again: this resolved itself.", view.label),
                1 => format!(
                    "{} works again: this resolved itself, and the step waiting on it carried on.",
                    view.label
                ),
                n => format!(
                    "{} works again: this resolved itself, and the {n} steps waiting on it \
                     carried on.",
                    view.label
                ),
            };
            self.withdraw_alert(app, outage, &receipt).await;
        }
        self.inner
            .dependencies
            .end_outage(&outage.connection_id)
            .await?;
        tracing::info!(connection = %view.id, was = %outage.reason, resumed, "a connection is back");
        self.tell(ConnectionEvent {
            id: view.id.clone(),
            connection: Some(view.clone()),
            flow: None,
            lifecycle: Some(ConnectionLifecycle {
                event: "recovered".to_owned(),
                reason: outage.reason.clone(),
                blocked_steps: 0,
                resumed_steps: resumed,
                alert,
            }),
            routing: None,
        });
        Ok(match outage.reason.as_str() {
            "paused" => LifecycleEvent::Resumed(view.id.clone()),
            "down" => LifecycleEvent::HealthChanged(view.id.clone(), false),
            _ => LifecycleEvent::Recovered(view.id.clone()),
        })
    }

    /// `view` is still out as `outage` says: its Needs-you item follows the owner's snooze
    /// (out of sight while it lasts, back once it ends), and is raised if it never was.
    async fn keep_alert(
        &self,
        app: &AppState,
        view: &ConnectionView,
        outage: ConnectionOutage,
    ) -> Result<(), ConnectionError> {
        if outage.reason != "auth_expired" {
            return Ok(());
        }
        let snoozed = self.snoozed(view);
        if outage.alert_task.is_none() || snoozed != outage.alert_snoozed {
            let kept = self.raise_alert(app, view, outage.clone()).await;
            if kept != outage {
                self.inner.dependencies.put_outage(&kept).await?;
                self.tell(ConnectionEvent {
                    id: view.id.clone(),
                    connection: Some(joined(view, &kept)),
                    flow: None,
                    lifecycle: None,
                    routing: None,
                });
            }
        }
        Ok(())
    }

    /// Whether the owner's snooze of `view` lasts now.
    fn snoozed(&self, view: &ConnectionView) -> bool {
        view.snoozed_until
            .as_ref()
            .and_then(|t| t.as_str().parse::<Timestamp>().ok())
            .is_some_and(|until| until > self.now())
    }

    /// Raises `view`'s one Needs-you item, or keeps the one it has, snoozed or not as the
    /// owner's snooze says: an owner's task waiting on them, with what to do.
    async fn raise_alert(
        &self,
        app: &AppState,
        view: &ConnectionView,
        mut outage: ConnectionOutage,
    ) -> ConnectionOutage {
        let snoozed = self.snoozed(view);
        let tasks = app.tasks();
        let action = format!("Sign in to {} again in Connections", view.label);
        let open = match outage.alert_task {
            Some(id) => tasks
                .status_of(TaskId::new(id))
                .await
                .ok()
                .flatten()
                .is_some_and(opensecond_core::task::Status::is_open),
            None => false,
        };
        let task = if open {
            outage.alert_task.map(TaskId::new)
        } else {
            let made = tasks
                .create(
                    NewTask {
                        title: alert_title(&view.label),
                        body: Some(format!(
                            "{}'s sign-in expired, so the assistant can't use it. Open \
                             Connections and sign in again: the work waiting on it carries on \
                             by itself once it works.",
                            view.label
                        )),
                        owner: Some(Owner::Person),
                        priority: Some(1),
                        ..NewTask::default()
                    },
                    Who::Assistant,
                )
                .await;
            match made {
                Ok(made) => {
                    outage.alert_snoozed = false;
                    Some(made.id)
                }
                Err(error) => {
                    tracing::warn!(%error, connection = %view.id, "a connection's Needs-you item wasn't made");
                    None
                }
            }
        };
        let Some(task) = task else {
            return outage;
        };
        if !open || snoozed != outage.alert_snoozed {
            let change = if snoozed {
                TaskChange {
                    action: Some(None),
                    parked_until: Some(view.snoozed_until.as_ref().map(|t| t.as_str().to_owned())),
                    ..TaskChange::default()
                }
            } else {
                TaskChange {
                    action: Some(Some(action)),
                    parked_until: Some(None),
                    ..TaskChange::default()
                }
            };
            match tasks.update(task, change, Who::Assistant, None).await {
                Ok(_) => outage.alert_snoozed = snoozed,
                Err(error) => {
                    tracing::warn!(%error, connection = %view.id, "a connection's Needs-you item wasn't changed");
                }
            }
        }
        outage.alert_task = Some(task.get());
        outage
    }

    /// Withdraws `outage`'s Needs-you item with `receipt`, if it is still open.
    async fn withdraw_alert(&self, app: &AppState, outage: &ConnectionOutage, receipt: &str) {
        let Some(id) = outage.alert_task.map(TaskId::new) else {
            return;
        };
        let tasks = app.tasks();
        let open = tasks
            .status_of(id)
            .await
            .ok()
            .flatten()
            .is_some_and(opensecond_core::task::Status::is_open);
        if !open {
            return;
        }
        if let Err(error) = tasks.note(id, Who::Assistant, receipt, false).await {
            tracing::warn!(%error, connection = %outage.connection_id, "a Needs-you receipt wasn't written");
        }
        let change = TaskChange {
            action: Some(None),
            status: Some(opensecond_core::task::Status::Done),
            parked_until: Some(None),
            ..TaskChange::default()
        };
        if let Err(error) = tasks.update(id, change, Who::Assistant, None).await {
            tracing::warn!(%error, connection = %outage.connection_id, "a Needs-you item wasn't withdrawn");
        }
    }

    /// Blocks the open plan steps waiting on the connection `id`, with `note`: each step a
    /// link names, and for a task linked as a whole, the step it is on (else its next one).
    /// How many it blocked.
    async fn block_dependents(
        &self,
        app: &AppState,
        id: &str,
        note: String,
    ) -> Result<u32, ConnectionError> {
        let mut wanted: BTreeMap<TaskId, (bool, BTreeSet<StepId>)> = BTreeMap::new();
        for link in self.inner.dependencies.links_to(id).await? {
            match link.subject_kind {
                SubjectKind::Task => {
                    if let Ok(task) = link.subject_id.parse::<i64>() {
                        wanted.entry(TaskId::new(task)).or_default().0 = true;
                    }
                }
                SubjectKind::PlanStep => {
                    if let Some((task, step)) = parse_step_subject(&link.subject_id) {
                        wanted.entry(task).or_default().1.insert(step);
                    }
                }
                SubjectKind::Routine => {}
            }
        }
        let ids: Vec<TaskId> = wanted.keys().copied().collect();
        let open = self.inner.tasks.open_among(&ids).await?;
        let plans = self.inner.tasks.plans(&open).await?;
        let reason = blocked_reason(id);
        let now = self.now();
        let mut blocked = 0_u32;
        for task in open {
            let (whole, mut steps) = wanted.remove(&task).unwrap_or_default();
            if whole && let Some(plan) = plans.get(&task) {
                let parents: BTreeSet<StepId> =
                    plan.steps.iter().filter_map(|s| s.parent).collect();
                let leaves = || plan.steps.iter().filter(|s| !parents.contains(&s.id));
                let doing: Vec<StepId> = leaves()
                    .filter(|s| s.state == StepState::Doing)
                    .map(|s| s.id)
                    .collect();
                if doing.is_empty() {
                    if steps.is_empty()
                        && let Some(next) = leaves().find(|s| s.state == StepState::Todo)
                    {
                        steps.insert(next.id);
                    }
                } else {
                    steps.extend(doing);
                }
            }
            if steps.is_empty() {
                continue;
            }
            let done = self
                .inner
                .tasks
                .block_steps(task, &steps, &reason, &note, now)
                .await?;
            if !done.is_empty() {
                blocked = blocked.saturating_add(u32::try_from(done.len()).unwrap_or(u32::MAX));
                app.tasks().emit_task_live_snapshot(task).await;
            }
        }
        Ok(blocked)
    }

    /// Resumes exactly the steps blocked for the connection `id` that nobody changed since, in
    /// open tasks. How many it resumed.
    async fn resume_dependents(&self, app: &AppState, id: &str) -> Result<u32, ConnectionError> {
        let reason = blocked_reason(id);
        let now = self.now();
        let mut resumed = 0_u32;
        for (task, _) in self.inner.tasks.blocked_for(&reason).await? {
            if self.inner.tasks.open_among(&[task]).await?.is_empty() {
                continue;
            }
            let done = self.inner.tasks.resume_steps(task, &reason, now).await?;
            if !done.is_empty() {
                resumed = resumed.saturating_add(u32::try_from(done.len()).unwrap_or(u32::MAX));
                app.tasks().emit_task_live_snapshot(task).await;
            }
        }
        Ok(resumed)
    }

    /// The connection `id` was disconnected: its outage ends, its Needs-you item is withdrawn
    /// and its links are forgotten. The steps it blocked stay blocked: nothing will bring it
    /// back by itself.
    pub(crate) async fn forget_dependencies(&self, app: &AppState, id: &str, label: &str) {
        if let Ok(Some(outage)) = self.inner.dependencies.outage(id).await {
            self.withdraw_alert(
                app,
                &outage,
                &format!("{label} was disconnected, so there is nothing to sign in to."),
            )
            .await;
        }
        let ended = self.inner.dependencies.end_outage(id).await;
        let forgot = self.inner.dependencies.forget_connection(id).await;
        if let Err(error) = ended.and(forgot) {
            tracing::warn!(%error, connection = %id, "a disconnected connection's links weren't forgotten");
        }
    }
}

#[cfg(test)]
mod tests {
    use opensecond_api::connections::{ConnectionHealthView, ConnectionPause};

    use super::*;

    fn view(auth: &str) -> ConnectionView {
        serde_json::from_value(serde_json::json!({
            "id": "google-calendar:work", "kind": "app", "connector": "google-calendar",
            "label": "Work Calendar", "spaces": [1], "state": "connected", "auth": auth,
            "groups": [], "actionsThisWeek": 0
        }))
        .unwrap()
    }

    #[test]
    fn a_connection_is_out_paused_first_then_expired_then_down() {
        assert_eq!(out_reason(&view("connected")), None);
        assert_eq!(out_reason(&view("expired")), Some(OutReason::AuthExpired));
        let mut down = view("connected");
        down.health = Some(ConnectionHealthView {
            status: "down".to_owned(),
            last_ok_at: None,
            consecutive_failures: 3,
            next_retry_at: None,
            last_error: Some("unreachable".to_owned()),
        });
        assert_eq!(out_reason(&down), Some(OutReason::Down));
        down.paused = Some(ConnectionPause { at: None, by: None });
        assert_eq!(out_reason(&down), Some(OutReason::Paused));
        assert_eq!(
            blocked_reason("google-calendar:work"),
            "connection:google-calendar:work"
        );
    }

    #[test]
    fn an_alert_names_its_task_and_how_to_sign_in_again() {
        let mut outage = ConnectionOutage {
            connection_id: "google-calendar:work".to_owned(),
            reason: "auth_expired".to_owned(),
            label: "Work Calendar".to_owned(),
            since: Timestamp::UNIX_EPOCH,
            alert_task: None,
            alert_snoozed: true,
        };
        assert_eq!(alert_of(&outage), None);
        outage.alert_task = Some(12);
        let alert = alert_of(&outage).unwrap();
        assert_eq!(alert.kind, "connection_auth");
        assert_eq!(alert.task, 12);
        assert_eq!(alert.title, "Sign in to Work Calendar again");
        assert!(alert.snoozed);
        assert_eq!(alert.reauth, "/api/connections/google-calendar:work/reauth");
    }
}
