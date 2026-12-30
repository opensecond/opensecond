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

use opensecond_server_chat::agent_scope::{self as scope, TaskOwner};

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
            .filter(|task| {
                !task.status.is_closed()
                    && match task.status {
                        Status::Working => live::wakes_on_stall(task, None) || task.tracked,
                        Status::Todo => {
                            live::wakes_on_stall(task, None)
                                && !task_has_brief(task)
                                && (task.next.is_some() || task.requested.is_some())
                        }
                        _ => false,
                    }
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
        if task.status.is_closed()
            || self
                .tasks
                .get(task.id)
                .await?
                .is_none_or(|fresh| fresh.status.is_closed())
        {
            return Ok(false);
        }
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

/// Persistent baseline timestamp before which pre-existing tasks never trigger retroactive
/// start-deadline checks unless explicitly dispatched after the cutoff.
pub const START_DEADLINE_BASELINE_KEY: opensecond_db::SettingKey<String> =
    opensecond_db::SettingKey::new("tasks.start_deadline.baseline_at");

/// Event kind emitted when a task misses its start deadline or fails host placement.
const START_DEADLINE_KIND: &str = "start_deadline";

impl TaskService {
    async fn start_deadline_baseline(&self) -> Result<jiff::Timestamp, TaskError> {
        if let Some(raw) = self.settings.get(&START_DEADLINE_BASELINE_KEY).await?
            && let Ok(parsed) = raw.parse::<jiff::Timestamp>()
        {
            return Ok(jiff::Timestamp::from_millisecond(parsed.as_millisecond()).unwrap_or(parsed));
        }
        let baseline = self.started_at;
        self.settings
            .set(&START_DEADLINE_BASELINE_KEY, &baseline.to_string())
            .await?;
        Ok(baseline)
    }

    /// Sweeps open assistant tasks with briefs and no live runner/unit against the 2-minute
    /// start-deadline rule ([`opensecond_core::task::lifecycle`]): ignores closed tasks and
    /// pre-baseline tasks without an explicit active dispatch, and escalates operational start
    /// failures idempotently to the room's Main/coordinator agent without creating owner Needs You
    /// asks.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn sweep_start_deadlines(&self) -> Result<usize, TaskError> {
        use opensecond_core::task::lifecycle::{
            PlacementDecision, StartDeadlineEligibility, TaskLifecycleInput,
            derive_unfinished_state, evaluate_start_deadline, is_start_deadline_eligible,
        };
        let now = self.now();
        let baseline = self.start_deadline_baseline().await?;
        let candidates: Vec<Task> = self
            .tasks
            .open()
            .await?
            .into_iter()
            .filter(|task| {
                !task.status.is_closed()
                    && task.owner == opensecond_core::task::Owner::Assistant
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
        let slots_busy = self.workers.slots_busy().await;
        let mut acted = 0;
        for task in &candidates {
            let Some((live, last_run)) = lives.get(&task.id) else {
                continue;
            };
            if matches!(
                live.state,
                live::LiveState::Running | live::LiveState::Waiting
            ) || self.workers.is_starting(task.id)
            {
                continue;
            }
            let dispatched_at = self.workers.dispatched_at(task.id);
            let last_run_at = last_run
                .as_ref()
                .and_then(|run| run.started.or(run.requested).or(run.ended));
            let failure = self.workers.failure_of(task.id);
            if !is_start_deadline_eligible(StartDeadlineEligibility {
                is_closed: task.status.is_closed(),
                created_at: task.created,
                dispatched_at,
                sweeper_baseline: Some(baseline),
                last_run_at,
                slots_busy,
                has_hard_failure: failure.is_some(),
            }) {
                continue;
            }
            let main_key = format!("start_deadline_main:{}", task.id.get());
            if self.events.exists(&main_key).await? {
                continue;
            }
            let placement = failure.clone().map(PlacementDecision::Fail);
            let state = derive_unfinished_state(
                &TaskLifecycleInput {
                    live_session_or_unit: None,
                    waiting_party: None,
                    waiting_reason: None,
                    waiting_since: None,
                    failure,
                    scheduled_start_by: None,
                    queued_since: dispatched_at.unwrap_or(task.updated).max(baseline),
                },
                now,
            );
            let action = evaluate_start_deadline(&state, placement.as_ref(), false, now);
            if self
                .apply_start_deadline_action(task, action, main_key)
                .await?
            {
                acted += 1;
            }
        }
        Ok(acted)
    }

    async fn apply_start_deadline_action(
        &self,
        task: &Task,
        action: opensecond_core::task::lifecycle::StartDeadlineAction,
        main_key: String,
    ) -> Result<bool, TaskError> {
        use opensecond_core::task::lifecycle::StartDeadlineAction;
        match action {
            StartDeadlineAction::NoAction => Ok(false),
            StartDeadlineAction::EscalateToMainAndFail { cause } => {
                if task.status.is_closed()
                    || self
                        .tasks
                        .get(task.id)
                        .await?
                        .is_none_or(|fresh| fresh.status.is_closed())
                {
                    return Ok(false);
                }
                let msg = format!(
                    "{} \"{}\" failed to start: {}",
                    task.key(),
                    task.title,
                    cause.message()
                );
                let room = self
                    .owner_task_room(task)
                    .await
                    .unwrap_or(opensecond_core::RoomId::MAIN);
                if !self
                    .tell_in_as(room, START_DEADLINE_KIND, msg, Some(main_key), false)
                    .await?
                {
                    return Ok(false);
                }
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
                Ok(true)
            }
        }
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
            if let Err(error) = self.workers.drain_queued().await {
                tracing::warn!(%error, "queued runner task drain failed");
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
