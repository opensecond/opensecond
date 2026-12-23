//! Level-triggered reconciliation of stalled assistant tasks via [`opensecond_durable`].
//!
//! Instead of suppressing pre-existing stalls on the first tick after startup, [`TaskService::wake_stalled`]
//! maps open candidate tasks into a [`opensecond_durable::DurableSnapshot`], evaluates
//! [`opensecond_durable::reconcile()`], and surfaces every [`ReconcileAction::SurfaceStall`]
//! (`StallKind::MissingHandler` and `StallKind::UnclaimedPastSla`) idempotently against the
//! persistent event history (`stalled:<task_id>:<run_id>`). Already-notified stalls emit zero
//! duplicate wakes across ticks and restarts, while any un-notified stall (including tasks left
//! open across a crash/restart or approved `Todo` tasks with no brief and no live runner) wakes
//! its project room (or agent room / Main fallback) cleanly.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::durable::{
    DEFAULT_WORKER_LEASE_TTL_SECS, TaskDurableView, stall_idempotency_key, task_has_brief,
    task_to_work_item, timestamp_secs,
};
use opensecond_core::task::live::{self, RunKind};
use opensecond_core::task::{RunId, Status, Task, TaskId};
use opensecond_durable::{
    DurableSnapshot, IdempotencyKey, ReconcileAction, ReconcilePolicy, StallKind, WorkId, reconcile,
};

use crate::services::agents::scope::{self, TaskOwner};

use super::{TaskError, TaskService};

/// The kind of the event that wakes the assistant for a stalled task.
pub(super) const STALLED: &str = "stalled";

/// The key of the stall of `task` whose last ended run is `last`: one per stall.
pub(super) fn stall_key(task: TaskId, last: Option<&live::Run>) -> String {
    let run_id = last.map(|run| run.id);
    stall_idempotency_key(task, run_id).map_or_else(
        |_| format!("{STALLED}:{}:{}", task.get(), run_id.map_or(0, RunId::get)),
        |key| key.to_string(),
    )
}

impl TaskService {
    /// Evaluates open assistant tasks through [`opensecond_durable::reconcile()`] and wakes each task's
    /// project/agent room once per persistent `(task_id, last_run_id)` stall key.
    ///
    /// Never suppresses pre-existing un-notified stalls across restarts, and never emits duplicate
    /// wakes for already-recorded stall keys. Returns the number of rooms woken in this tick.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn wake_stalled(&self) -> Result<usize, TaskError> {
        let Some(after) = self.stall_after else {
            return Ok(0);
        };
        let now = self.now();
        let candidates: Vec<Task> = self
            .tasks
            .open()
            .await?
            .into_iter()
            .filter(|task| match task.status {
                Status::Working => live::wakes_on_stall(task, None) || task.tracked,
                Status::Todo => {
                    live::wakes_on_stall(task, None)
                        && !task_has_brief(task)
                        && (task.next.is_some() || task.requested.is_some())
                }
                _ => false,
            })
            .collect();
        if candidates.is_empty() {
            return Ok(0);
        }

        let family = self.tasks.family().await?;
        let lives = self.lives(&candidates, &family).await?;

        let (snapshot, by_work) = project_stall_snapshot(&candidates, &lives, now);
        let claim_sla_secs = u64::try_from(after.as_secs()).unwrap_or(1).max(1);
        let policy = ReconcilePolicy {
            claim_sla_secs,
            suspend_sla_secs: u64::MAX,
            ..ReconcilePolicy::default()
        };
        let plan = match reconcile(&snapshot, &policy, timestamp_secs(now)) {
            Ok(plan) => plan,
            Err(error) => {
                tracing::warn!(%error, "durable stall reconciliation failed");
                return Ok(0);
            }
        };

        let mut emitted = BTreeSet::new();
        let mut told = 0;
        for action in &plan.actions {
            let ReconcileAction::SurfaceStall { work_id, kind, .. } = action else {
                continue;
            };
            if !matches!(
                kind,
                StallKind::MissingHandler | StallKind::UnclaimedPastSla
            ) {
                continue;
            }
            let Some(&(task, live, last)) = by_work.get(work_id) else {
                continue;
            };
            if !emitted.insert(task.id) {
                continue;
            }
            let key = match stall_idempotency_key(task.id, last.map(|run| run.id)) {
                Ok(key) => key,
                Err(error) => {
                    tracing::warn!(%error, task = task.id.get(), "invalid stall idempotency key");
                    continue;
                }
            };
            if self.events.exists(key.as_str()).await? {
                continue;
            }
            let (text, agent_news) = self.format_stall_wake(task, live, last, *kind, now).await?;
            let now_told = self.tell_stall(task, text, &agent_news, key).await?;
            if now_told {
                tracing::info!(task = %task.key(), ?kind, "a stalled task woke its assistant");
                told += 1;
            }
        }
        Ok(told)
    }

    async fn format_stall_wake(
        &self,
        task: &Task,
        live: &live::Live,
        last: Option<&live::Run>,
        kind: StallKind,
        now: jiff::Timestamp,
    ) -> Result<(String, String), TaskError> {
        match kind {
            StallKind::MissingHandler => {
                let handle = self
                    .rooms
                    .of_task(task.id)
                    .await
                    .ok()
                    .flatten()
                    .map_or_else(|| task.key(), |r| format!("thread-{}", r.id.get()));
                let text = format!(
                    "Thread \"{}\" ({handle}) is stalled (missing handler): marked {}, has no \
                     brief and no active runner session, worker, or unit. Add a brief \
                     (thread_update), start a runner in it (thread_open), ask the owner \
                     (thread_ask), or close it (thread_update). You hear of this stall once.",
                    task.title,
                    task.status.as_str(),
                );
                let agent_news = "is stalled (missing handler): it has no brief and no live \
                                  runner or unit (add a brief, start it, or close it)"
                    .to_owned();
                Ok((text, agent_news))
            }
            StallKind::UnclaimedPastSla | StallKind::SuspendedPastSla => {
                let session_title = match last {
                    Some(run) if run.kind == RunKind::Thread => self
                        .threads
                        .get(&run.machine, &run.thread)
                        .await?
                        .map(|record| record.title),
                    _ => None,
                };
                let idle = now.duration_since(live.since.unwrap_or(now));
                let text = live::stall_news(task, last, session_title.as_deref(), idle);
                let minutes = idle.as_mins();
                let agent_news = format!(
                    "is stalled: nothing has run on it for {minutes} minutes (carry it on, \
                     or close it)"
                );
                Ok((text, agent_news))
            }
        }
    }

    async fn tell_stall(
        &self,
        task: &Task,
        text: String,
        agent_news: &str,
        key: IdempotencyKey,
    ) -> Result<bool, TaskError> {
        match scope::task_owner(&self.tasks, &self.agents, task.id).await? {
            TaskOwner::Owner => {
                let room = self.owner_task_room(task).await?;
                self.tell_in_as(room, STALLED, text, Some(key.as_str().to_owned()), false)
                    .await
            }
            TaskOwner::Agent(agent) => {
                let handle = self
                    .rooms
                    .of_task(task.id)
                    .await
                    .ok()
                    .flatten()
                    .map_or_else(|| task.key(), |r| format!("thread-{}", r.id.get()));
                let news = format!(
                    "Your thread \"{}\" ({handle}) {agent_news}. Read it with thread_read if you need to.",
                    task.title
                );
                self.tell_in_as(
                    agent.dm_room_id.unwrap_or(opensecond_core::RoomId::MAIN),
                    STALLED,
                    news,
                    Some(key.as_str().to_owned()),
                    false,
                )
                .await
            }
            TaskOwner::Orphaned => {
                tracing::info!(task = %task.key(), "a task no one owns: nobody is told");
                Ok(false)
            }
        }
    }
}

/// How often the 2-minute start-deadline sweeper checks unfinished tasks.
pub const START_DEADLINE_SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

/// Event kind emitted when a task misses its start deadline or fails host placement.
const START_DEADLINE_KIND: &str = "start_deadline";

impl TaskService {
    /// Sweeps open assistant tasks with briefs and no live runner/unit against the 2-minute
    /// start-deadline rule ([`opensecond_core::task::lifecycle`]): escalates system failures to
    /// Main first (idempotently), then automatically surfaces owner-actionable stalls in the
    /// server-computed Needs You queue.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    #[expect(
        clippy::too_many_lines,
        reason = "evaluates open assistant tasks against the 2-minute start-deadline state machine"
    )]
    pub async fn sweep_start_deadlines(&self) -> Result<usize, TaskError> {
        use opensecond_core::task::ask::OptionIn;
        use opensecond_core::task::lifecycle::{
            PlacementDecision, StartDeadlineAction, TaskLifecycleInput, derive_unfinished_state,
            evaluate_start_deadline,
        };
        let now = self.now();
        let candidates: Vec<Task> = self
            .tasks
            .open()
            .await?
            .into_iter()
            .filter(|task| {
                task.owner == opensecond_core::task::Owner::Assistant
                    && !task.tracked
                    && !task.finding
                    && matches!(task.status, Status::Todo | Status::Working)
                    && task_has_brief(task)
                    && task.runner.is_none()
                    && !is_parked_now(task, now)
            })
            .collect();
        if candidates.is_empty() {
            return Ok(0);
        }
        let family = self.tasks.family().await?;
        let lives = self.lives(&candidates, &family).await?;
        let mut acted = 0;
        for task in &candidates {
            let Some((live, _)) = lives.get(&task.id) else {
                continue;
            };
            if matches!(
                live.state,
                live::LiveState::Running | live::LiveState::Waiting
            ) || self.workers.is_starting(task.id)
            {
                continue;
            }
            let main_key = format!("start_deadline_main:{}", task.id.get());
            let ny_key = format!("start_deadline_needs_you:{}", task.id.get());
            let told_map = self
                .events
                .told_at(START_DEADLINE_KIND, std::slice::from_ref(&main_key))
                .await?;
            let escalated_at = told_map.get(&main_key).copied();
            let escalated_to_main = escalated_at.is_some();
            if self.events.exists(&ny_key).await? {
                continue;
            }
            let failure = self.workers.failure_of(task.id);
            let placement = failure.clone().map(PlacementDecision::Fail);
            let state = derive_unfinished_state(
                &TaskLifecycleInput {
                    live_session_or_unit: None,
                    waiting_party: None,
                    waiting_reason: None,
                    waiting_since: None,
                    failure,
                    scheduled_start_by: None,
                    queued_since: if escalated_to_main {
                        task.created
                    } else {
                        task.updated
                    },
                },
                now,
            );
            match evaluate_start_deadline(
                &state,
                placement.as_ref(),
                escalated_to_main,
                escalated_at,
                now,
            ) {
                StartDeadlineAction::NoAction => {}
                StartDeadlineAction::EscalateToMainAndFail { cause } => {
                    let msg = format!(
                        "{} \"{}\" failed to start: {}",
                        task.key(),
                        task.title,
                        cause.message()
                    );
                    if self
                        .tell_in_as(
                            opensecond_core::RoomId::MAIN,
                            START_DEADLINE_KIND,
                            msg,
                            Some(main_key),
                            false,
                        )
                        .await?
                    {
                        self.workers.record_failure(task.id, cause.clone());
                        if let Err(err) = self
                            .note(
                                task.id,
                                opensecond_core::task::Who::Assistant,
                                &format!("Start failure: {}", cause.message()),
                                false,
                            )
                            .await
                        {
                            tracing::warn!(%err, task = task.id.get(), "failed recording start failure note");
                        }
                        self.emit_task_live_snapshot(task.id).await;
                        acted += 1;
                    }
                }
                StartDeadlineAction::SurfaceInNeedsYou { cause } => {
                    let recorded = self
                        .tell_in_as(
                            opensecond_core::RoomId::MAIN,
                            START_DEADLINE_KIND,
                            format!("Surfaced {} in Needs You: {}", task.key(), cause.message()),
                            Some(ny_key),
                            true,
                        )
                        .await?;
                    if recorded {
                        self.workers.record_failure(task.id, cause.clone());
                        if let Err(err) = self
                            .ask(
                                task.id,
                                super::AskInput {
                                    action: Some(format!("Fix start failure on {}", task.key())),
                                    question: cause.message(),
                                    options: vec![
                                        OptionIn::Plain("Retry now".to_owned()),
                                        OptionIn::Plain("Cancel task".to_owned()),
                                    ],
                                    context: Some(
                                        "Escalated automatically after failing to start."
                                            .to_owned(),
                                    ),
                                    kind: Some("do".to_owned()),
                                    ..super::AskInput::default()
                                },
                                opensecond_core::task::Who::Assistant,
                            )
                            .await
                        {
                            tracing::warn!(%err, task = task.id.get(), "failed surfacing start failure in Needs You");
                        }
                        self.emit_task_live_snapshot(task.id).await;
                        acted += 1;
                    }
                }
            }
        }
        Ok(acted)
    }

    /// Periodic background loop running [`Self::sweep_start_deadlines`] until `stop` cancels.
    pub async fn keep_sweeping_start_deadlines(
        self,
        every: std::time::Duration,
        stop: tokio_util::sync::CancellationToken,
    ) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            if let Err(error) = self.sweep_start_deadlines().await {
                tracing::warn!(%error, "start-deadline sweep failed");
            }
        }
    }
}

fn is_parked_now(task: &Task, now: jiff::Timestamp) -> bool {
    let Some(until) = task.parked_until.as_deref().map(str::trim) else {
        return false;
    };
    if until.is_empty() {
        return false;
    }
    if let Ok(ts) = until.parse::<jiff::Timestamp>() {
        return ts > now;
    }
    let today = now.to_string();
    let today_day = today.get(..10).unwrap_or(today.as_str());
    until.get(..10).unwrap_or(until) > today_day
}

type ProjectedStallMap<'a> = BTreeMap<WorkId, (&'a Task, &'a live::Live, Option<&'a live::Run>)>;

fn project_stall_snapshot<'a>(
    candidates: &'a [Task],
    lives: &'a BTreeMap<TaskId, (live::Live, Option<live::Run>)>,
    now: jiff::Timestamp,
) -> (DurableSnapshot, ProjectedStallMap<'a>) {
    let mut snapshot = DurableSnapshot::new();
    let mut by_work: ProjectedStallMap<'a> = BTreeMap::new();
    for task in candidates {
        let Some((live, last)) = lives.get(&task.id) else {
            continue;
        };
        if !live::wakes_on_stall(task, last.as_ref()) {
            continue;
        }
        let view = TaskDurableView {
            task,
            live,
            last_run: last.as_ref(),
            active_lease: None,
            lease_ttl_secs: DEFAULT_WORKER_LEASE_TTL_SECS,
        };
        let item = match task_to_work_item(&view, now) {
            Ok(item) => item,
            Err(error) => {
                tracing::warn!(%error, task = task.id.get(), "failed to project task for stall reconciliation");
                continue;
            }
        };
        let work_id = item.id.clone();
        if let Err(error) = snapshot.upsert_work(item) {
            tracing::warn!(%error, task = task.id.get(), "failed to insert task into durable snapshot");
            continue;
        }
        by_work.insert(work_id, (task, live, last.as_ref()));
    }
    (snapshot, by_work)
}
