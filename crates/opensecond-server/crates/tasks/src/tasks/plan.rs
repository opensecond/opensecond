//! A task's plan, as its agents keep it (the plan tools) and the apps read it (every task the
//! state lists, and its page), on a server that keeps plans (`--task-plans`).
//!
//! Every change writes one line of the task's history and changes the task's `updated`, so the
//! state's fingerprint changes and an open task list or page fetches it again. A turn of work
//! that ends while the task's plan is empty is noted ([`TaskService::turn_ended`]).

use opensecond_api as api;
use opensecond_core::guard::key_mask;
use opensecond_core::runner::THREAD_PLAN_ASK_START;
use opensecond_core::task::live::LiveState;
use opensecond_core::task::plan::{self, Edit, NewStep, Step};
use opensecond_core::task::{TaskId, TaskRefusal, Who};
use opensecond_db::StoredPlan;

use super::{TaskError, TaskService};
use opensecond_server_foundation::convert::timestamp_to_api;

/// What the assistant's rules say of plans, on a server that keeps them.
pub const ASSISTANT_RULE: &str = "Threads carry plans: the steps of the work, which the owner \
follows live in their apps. Whoever works in a Thread keeps its plan with plan_set and plan_step: \
the whole plan first, each step marked doing when it starts and done the moment it's finished, \
blocked with a note when stuck, and kept true as the work changes. A brief you write for a \
session or a worker asks it to keep its Thread's plan; work you do in a Thread yourself, you keep \
its plan yourself. Never make an HTML progress page or a progress report for a Thread: its plan \
is what the owner reads.";

/// The line of a worker's brief about its Thread's plan, on a server that keeps plans.
pub const WORKER_RULE: &str = "- Keep the Thread's plan with plan_set and plan_step: your first \
act is plan_set with the whole plan (every step of the work, in order); mark a step doing when \
you start it and done the moment it's finished, blocked with a note when you're stuck, and keep \
it true as the work changes. The owner follows the Thread by it, live: it replaces HTML progress \
pages and progress notes.";

/// What a runner session started for the Thread `handle` is asked about its plan, after its brief
/// and a blank line, on a server that keeps plans (it starts with [`THREAD_PLAN_ASK_START`], where
/// the ask kept of the turn stops). Its status line stays as the runner asks for it.
#[must_use]
pub fn session_rule(handle: &str) -> String {
    format!(
        "{THREAD_PLAN_ASK_START}{handle}. Keep its plan with the opensecond tools plan_set and \
         plan_step (they act on {handle} by default): your first act is plan_set with the whole \
         plan; mark each step doing when you start it and done the moment it's finished, blocked \
         with a note when you're stuck, and keep it true as the work changes. The plan replaces \
         any HTML progress page or progress report. End each reply with its STATUS line as before."
    )
}

/// What an ultra run's lane in Thread `handle` is told about its plan, on a server that keeps
/// plans: the lead keeps it.
#[must_use]
pub fn lane_rule(handle: &str) -> String {
    format!(
        "The lead keeps {handle}'s plan: don't write it (plan_set, plan_step); report what your \
         part did in your answer."
    )
}

impl TaskService {
    /// Whether this server keeps tasks' plans.
    #[must_use]
    pub fn keeps_plans(&self) -> bool {
        self.task_plans
    }

    /// The live workers tracker used for stale-run reconciliation.
    #[must_use]
    pub fn workers(&self) -> &dyn super::TaskWorkers {
        self.workers.as_ref()
    }

    /// The task `id`'s whole plan as its page shows it; none when the server keeps no plans,
    /// or there is no such task.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn plan_of(&self, id: TaskId) -> Result<Option<api::task_plan::Plan>, TaskError> {
        if !self.task_plans {
            return Ok(None);
        }
        let Some(task) = self.tasks.get(id).await? else {
            return Ok(None);
        };
        let family = self.tasks.family().await?;
        let lives = self.lives(&[task], &family).await?;
        let running = lives
            .get(&id)
            .is_some_and(|(live, _)| live.state == LiveState::Running);
        self.plan_of_live(id, running).await
    }

    /// The task `id`'s whole plan with its live `running` state already known.
    pub(super) async fn plan_of_live(
        &self,
        id: TaskId,
        running: bool,
    ) -> Result<Option<api::task_plan::Plan>, TaskError> {
        if !self.task_plans {
            return Ok(None);
        }
        Ok(self
            .tasks
            .plan(id)
            .await?
            .as_ref()
            .map(|stored| whole(stored, running)))
    }

    /// The task `id`'s plan, as stored.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] when there is no such task, [`TaskError::Db`].
    pub async fn stored_plan(&self, id: TaskId) -> Result<StoredPlan, TaskError> {
        self.tasks
            .plan(id)
            .await?
            .ok_or_else(|| TaskRefusal::NoTask(id).into())
    }

    /// Plain human-readable [`api::live::ThinkingStep`] lines derived strictly from the
    /// persisted plan of the task linked to `room`, when plans are enabled.
    pub async fn thinking_steps_for_room(
        &self,
        room: opensecond_core::RoomId,
    ) -> Vec<api::live::ThinkingStep> {
        if !self.task_plans {
            return Vec::new();
        }
        let Ok(Some(room_row)) = self.rooms.get(room).await else {
            return Vec::new();
        };
        let Some(task_id) = room_row.task else {
            return Vec::new();
        };
        let Ok(Some(stored)) = self.tasks.plan(task_id).await else {
            return Vec::new();
        };
        opensecond_core::live_delivery::thinking_steps_from_task_plan(&stored.steps)
            .into_iter()
            .map(|step| api::live::ThinkingStep {
                id: step.id,
                label: step.label,
                state: api::live::ThinkingStepState::from(step.state.as_str()),
            })
            .collect()
    }

    /// Mirrors a persisted task plan update into the task thread's live room stream when active.
    async fn sync_live_plan(&self, id: TaskId, saved: &StoredPlan) {
        let Some(hub) = self.room_live.get() else {
            return;
        };
        let Ok(Some(room)) = self.rooms.of_task(id).await else {
            return;
        };
        let items = stored_plan_to_live_items(&saved.steps);
        hub.push_plan_if_working(room.id, Some("task_plan".to_owned()), &items);
    }

    /// Replaces the task `id`'s plan with `steps`, as `who` wrote it ([`plan::set`]); its
    /// estimate too when `eta` is given (`Some(None)` clears it). A key or token in a title,
    /// note or link is masked: the plan is shown in the apps.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] with the rule's reason, [`TaskError::Db`].
    pub async fn set_plan(
        &self,
        id: TaskId,
        mut steps: Vec<NewStep>,
        eta: Option<Option<String>>,
        who: Who,
    ) -> Result<StoredPlan, TaskError> {
        let prev = self.tasks.plan(id).await?.map(|p| summary(&p, true));
        for step in &mut steps {
            mask_new(step);
        }
        let saved = self
            .tasks
            .set_plan(id, &steps, eta, who, self.now())
            .await?;
        self.rollup_plan_change(id, prev.as_ref(), &saved).await;
        self.sync_live_plan(id, &saved).await;
        self.emit_task_live_snapshot(id).await;
        self.emit_plugin_task_event(
            id,
            opensecond_plugin_sdk::TaskLifecycleKind::PlanSet,
            None,
            None,
        )
        .await;
        Ok(saved)
    }

    /// Changes one step of the task `id`'s plan, or adds one, as `who` asked ([`plan::edit`]);
    /// its estimate too when `eta` is given (`Some(None)` clears it). Keys are masked as in
    /// [`Self::set_plan`].
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] with the rule's reason, [`TaskError::Db`].
    pub async fn edit_plan(
        &self,
        id: TaskId,
        mut edit: Edit,
        eta: Option<Option<String>>,
        who: Who,
    ) -> Result<StoredPlan, TaskError> {
        let prev = self.tasks.plan(id).await?.map(|p| summary(&p, true));
        if let Some(add) = &mut edit.add {
            add.title = masked(&add.title);
        }
        edit.title = edit.title.as_deref().map(masked);
        edit.note = edit.note.as_deref().map(masked);
        edit.link = edit.link.as_deref().map(masked);
        let saved = self
            .tasks
            .edit_plan(id, &edit, eta, who, self.now())
            .await?;
        self.rollup_plan_change(id, prev.as_ref(), &saved).await;
        self.sync_live_plan(id, &saved).await;
        self.emit_task_live_snapshot(id).await;
        self.emit_plugin_task_event(
            id,
            opensecond_plugin_sdk::TaskLifecycleKind::PlanStepUpdated,
            None,
            None,
        )
        .await;
        Ok(saved)
    }

    /// Rolls a plan change up to the task's parent room, but only when it newly blocks: a
    /// blocker the plan didn't have before (or a different one). A step moving along (to do,
    /// doing, done) posts nothing in the parent room and wakes nothing there: the apps show it
    /// live from the task's own `task_live` frame and plan, and the task's outcome (done, an
    /// ask) rolls up on its own.
    async fn rollup_plan_change(
        &self,
        id: TaskId,
        prev: Option<&api::task_plan::PlanSummary>,
        saved: &StoredPlan,
    ) {
        let next = summary(saved, true);
        let prev_blocker = prev.and_then(|p| p.blocker.as_deref());
        if let Some(blocker) = &next.blocker
            && prev_blocker != Some(blocker.as_str())
        {
            self.maybe_rollup(id, api::node::RollupTrigger::Blocked, blocker)
                .await;
        }
    }

    /// A turn of work on the task `id` ended (a worker's session, a runner session's turn):
    /// on a server that keeps plans, a task whose plan is still empty is marked, and the first
    /// such turn in a row noted in its history.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn turn_ended(&self, id: TaskId) -> Result<(), TaskError> {
        if self.task_plans {
            let now = self.now();
            self.tasks.reconcile_plan_parents(id, now).await?;
            if self.tasks.turn_unplanned(id, now).await? {
                tracing::info!(task = %id.key(), "a turn of work ended with no plan");
            }
        }
        Ok(())
    }
}

/// `text` with any key or token in it masked.
fn masked(text: &str) -> String {
    key_mask::mask(text, &[], None)
}

/// `step` and its sub-steps with their titles, notes and links masked.
fn mask_new(step: &mut NewStep) {
    step.title = masked(&step.title);
    step.note = step.note.as_deref().map(masked);
    step.link = step.link.as_deref().map(masked);
    for sub in &mut step.steps {
        mask_new(sub);
    }
}

/// A plan at a glance as the contract writes it.
#[must_use]
pub fn summary(stored: &StoredPlan, running: bool) -> api::task_plan::PlanSummary {
    let glance = plan::summary(&stored.steps);
    api::task_plan::PlanSummary {
        done: glance.done,
        total: glance.total,
        current: glance.current.map(|step| {
            let state = if !running && step.state == plan::StepState::Doing {
                api::task_plan::StepState::Todo
            } else {
                api::task_plan::StepState::from(step.state.as_str())
            };
            api::task_plan::CurrentStep {
                id: step.id,
                title: step.title.clone(),
                state,
            }
        }),
        blocker: glance.blocker,
        eta: stored.eta.clone(),
        updated: stored.updated.map(timestamp_to_api),
        unplanned_turn: stored.unplanned_turn.map(timestamp_to_api),
    }
}

/// A whole plan as the contract writes it.
pub(crate) fn whole(stored: &StoredPlan, running: bool) -> api::task_plan::Plan {
    api::task_plan::Plan {
        steps: stored.steps.iter().map(step).collect(),
        summary: summary(stored, running),
    }
}

/// Maps persisted task plan steps onto live checklist items for an active thread turn.
fn stored_plan_to_live_items(steps: &[Step]) -> Vec<api::live::LivePlanItem> {
    steps
        .iter()
        .map(|s| api::live::LivePlanItem {
            id: s.id.to_string(),
            title: s.title.clone(),
            status: match s.state {
                plan::StepState::Done => api::live::LivePlanStatus::Done,
                plan::StepState::Doing => api::live::LivePlanStatus::InProgress,
                plan::StepState::Skipped => api::live::LivePlanStatus::Skipped,
                plan::StepState::Todo | plan::StepState::Blocked => {
                    api::live::LivePlanStatus::Pending
                }
            },
            active_label: None,
        })
        .collect()
}

/// A step as the contract writes it.
fn step(step: &Step) -> api::task_plan::PlanStep {
    api::task_plan::PlanStep {
        id: step.id,
        parent: step.parent,
        title: step.title.clone(),
        state: api::task_plan::StepState::from(step.state.as_str()),
        note: step.note.clone(),
        link: step.link.clone(),
        started: step.started.map(timestamp_to_api),
        finished: step.finished.map(timestamp_to_api),
        updated: timestamp_to_api(step.updated),
        blocked_reason: step.blocked_reason.clone(),
    }
}
