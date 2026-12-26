//! Unified runner-backed task dispatcher implementing [`TaskWorkers`] and [`WorkerSessions`]
//! directly over [`RunnerService`], [`ComputeService`], and [`RoomTargetService`] (ADR 0044/0047).
//!
//! Replaces the legacy in-process `WorkerService` and `ultra` spawners:
//! - Configured agents dispatch cleanly through their configured provider/compute target with no
//!   hard ACP ban.
//! - Host/provider compatibility is validated at dispatch time using
//!   [`opensecond_core::task::lifecycle::validate_host_placement`] so mismatches fail fast with
//!   actionable causes instead of looping silently.
//! - Dispatched sessions update task state and plans via `/mcp/runner` only — never posting chat
//!   messages directly behind the server's back.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use futures_util::future::BoxFuture;
use opensecond_api as api;
use opensecond_api::task_live::{IdleCode, TaskIdle};
use opensecond_api::wire::session_meta;
use opensecond_core::compute::DriverKind as ComputeDriverKind;
use opensecond_core::room_target::ResolvedTarget;
use opensecond_core::task::lifecycle::{
    HostCapabilities, PlacementDecision, PlacementRequest, TaskFailureCause,
    validate_host_placement,
};
use opensecond_core::task::live::RunKind;
use opensecond_core::task::{Owner, Status, Task, TaskId};
use opensecond_core::{Clock, MessageId, RoomId};
use opensecond_db::{Database, DbError, RunStore, TaskStore};
use serde_json::{Map, Value, json};

use crate::services::agents::scope::{self, TaskOwner};
use crate::services::compute::roles::WorkResolution;
use crate::services::compute::{ComputeError, ComputeService, WorkerComputeAsk};
use crate::services::room_target::RoomTargetService;
use crate::services::runners::{RunnerService, SessionId, WorkSession};
use crate::services::tasks::{KickoffOutcome, TaskService, TaskWorkers, WorkerNow};
use crate::services::workers_view::WorkerSessions;

struct ResolvedPlacement {
    decision: PlacementDecision,
    cwd: Option<String>,
    worktree: Option<Value>,
    model: Option<String>,
    account: Option<String>,
    effort: Option<String>,
    directive: Option<api::compute::ComputeDirectiveDto>,
}

impl ResolvedPlacement {
    fn fail(decision: PlacementDecision) -> Self {
        Self {
            decision,
            cwd: None,
            worktree: None,
            model: None,
            account: None,
            effort: None,
            directive: None,
        }
    }
}

/// Default working folder passed when a runner target has no explicit pinned directory.
const DEFAULT_RUNNER_CWD: &str = "~";

/// Unified runner-backed dispatcher for assistant and configured-agent tasks.
#[derive(Clone, Debug)]
pub struct RunnerTaskDispatcher {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    db: Database,
    tasks_store: TaskStore,
    runs: RunStore,
    runners: RunnerService,
    room_targets: RoomTargetService,
    clock: Arc<dyn Clock>,
    max_working: Option<usize>,
    compute: OnceLock<ComputeService>,
    tasks: OnceLock<TaskService>,
    live: OnceLock<crate::services::live::LiveHub>,
    sync: OnceLock<crate::services::sync::SyncService>,
    starting: Mutex<HashSet<TaskId>>,
    queued: Mutex<HashSet<TaskId>>,
    draining: tokio::sync::Mutex<()>,
    last_failures: Mutex<HashMap<TaskId, TaskFailureCause>>,
    last_dispatched: Mutex<HashMap<TaskId, jiff::Timestamp>>,
}

impl RunnerTaskDispatcher {
    /// Creates a new unified dispatcher over `db`, `runners`, `room_targets`, and `clock`.
    #[must_use]
    pub fn new(
        db: Database,
        runners: RunnerService,
        room_targets: RoomTargetService,
        clock: Arc<dyn Clock>,
        max_working: Option<usize>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                tasks_store: db.tasks(),
                runs: db.runs(),
                db,
                runners,
                room_targets,
                clock,
                max_working,
                compute: OnceLock::new(),
                tasks: OnceLock::new(),
                live: OnceLock::new(),
                sync: OnceLock::new(),
                starting: Mutex::default(),
                queued: Mutex::default(),
                draining: tokio::sync::Mutex::new(()),
                last_failures: Mutex::default(),
                last_dispatched: Mutex::default(),
            }),
        }
    }

    /// Binds [`ComputeService`] after construction.
    pub fn use_compute(&self, compute: ComputeService) {
        drop(self.inner.compute.set(compute));
    }

    /// Binds [`TaskService`] after construction so dispatch emits live snapshots and links
    /// opened runner sessions cleanly.
    pub fn use_tasks(&self, tasks: TaskService) {
        drop(self.inner.tasks.set(tasks));
    }

    /// Binds [`LiveHub`](crate::services::live::LiveHub) so clearing queued messages notifies
    /// active thread views immediately.
    pub fn use_live(&self, live: crate::services::live::LiveHub) {
        drop(self.inner.live.set(live));
    }

    /// Binds [`SyncService`](crate::services::sync::SyncService) so clearing queued messages
    /// publishes updated `chat_message` (`queued: false`) frames to home SSE v5 streams.
    pub fn use_sync(&self, sync: crate::services::sync::SyncService) {
        drop(self.inner.sync.set(sync));
    }

    async fn clear_thread_queued(&self, task: TaskId, context: &str) {
        let Ok(Some(thread_room)) = self.inner.db.rooms().of_task(task).await else {
            return;
        };
        let key = crate::services::task_threads::queued_key(thread_room.id);
        let existing = self
            .inner
            .db
            .settings()
            .get(&key)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        if let Err(error) = self.inner.db.settings().remove(&key).await {
            tracing::debug!(%error, task = task.get(), context, "failed clearing threadQueued");
            return;
        }
        let cleared: Vec<MessageId> = existing
            .into_iter()
            .map(|e| MessageId::new(e.message_id))
            .collect();
        if cleared.is_empty() {
            return;
        }
        if let Some(live) = self.inner.live.get() {
            crate::services::task_threads::notify_queued_cleared(
                &self.inner.db,
                live,
                self.inner.sync.get(),
                self.inner.clock.as_ref(),
                thread_room.id,
                &cleared,
            )
            .await;
        } else {
            let space_id = self
                .inner
                .db
                .rooms()
                .space_of(thread_room.id)
                .await
                .ok()
                .flatten();
            let now = self.inner.clock.now();
            let changes = self.inner.db.sync_changes();
            for msg_id in cleared {
                if let Err(error) = changes
                    .record(&opensecond_db::NewSyncChange::new(
                        opensecond_core::sync::SyncEntityKind::Message,
                        msg_id.get().to_string(),
                        Some(thread_room.id),
                        space_id,
                        opensecond_core::sync::SyncOp::Upsert,
                        now,
                    ))
                    .await
                {
                    tracing::debug!(%error, task = task.get(), "failed recording sync_changes for cleared queued message");
                }
            }
        }
    }

    fn lock_starting(&self) -> std::sync::MutexGuard<'_, HashSet<TaskId>> {
        self.inner
            .starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_queued(&self) -> std::sync::MutexGuard<'_, HashSet<TaskId>> {
        self.inner
            .queued
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn mark_queued(&self, task: TaskId) {
        self.lock_queued().insert(task);
    }

    fn clear_queued(&self, task: TaskId) {
        self.lock_queued().remove(&task);
    }

    fn is_queued(&self, task: TaskId) -> bool {
        self.lock_queued().contains(&task)
    }

    fn lock_failures(&self) -> std::sync::MutexGuard<'_, HashMap<TaskId, TaskFailureCause>> {
        self.inner
            .last_failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn record_failure(&self, task: TaskId, cause: TaskFailureCause) {
        self.lock_failures().insert(task, cause);
    }

    fn clear_failure(&self, task: TaskId) {
        self.lock_failures().remove(&task);
    }

    fn lock_dispatched(&self) -> std::sync::MutexGuard<'_, HashMap<TaskId, jiff::Timestamp>> {
        self.inner
            .last_dispatched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn record_dispatch(&self, task: TaskId) {
        self.lock_dispatched().insert(task, self.inner.clock.now());
    }

    fn clear_dispatch(&self, task: TaskId) {
        self.lock_dispatched().remove(&task);
    }

    /// Timestamp of the most recent explicit dispatch/kickoff attempt for `task`, if any.
    #[must_use]
    pub fn dispatched_at(&self, task: TaskId) -> Option<jiff::Timestamp> {
        self.lock_dispatched().get(&task).copied()
    }

    /// Latest recorded dispatch/placement failure for `task`, if any.
    #[must_use]
    pub fn failure_of(&self, task: TaskId) -> Option<TaskFailureCause> {
        self.lock_failures().get(&task).cloned()
    }

    fn parked(&self, task: &Task) -> bool {
        let Some(until) = task.parked_until.as_deref().map(str::trim) else {
            return false;
        };
        if until.is_empty() {
            return false;
        }
        let now = self.inner.clock.now();
        if let Ok(ts) = until.parse::<jiff::Timestamp>() {
            return ts > now;
        }
        let today = now.to_string();
        let today_day = today.get(..10).unwrap_or(today.as_str());
        until.get(..10).unwrap_or(until) > today_day
    }

    async fn host_capabilities(&self) -> Result<Vec<HostCapabilities>, DbError> {
        let now = self.inner.clock.now();
        let statuses = self.inner.room_targets.hut_statuses().await?;
        let mut hosts = Vec::with_capacity(statuses.len());
        for hut in statuses {
            let engines = self.inner.runners.engines(&hut.machine);
            let supports_codex = engines
                .advert
                .iter()
                .any(|e| e.kind.as_str().eq_ignore_ascii_case("codex"));
            // Treat Claude as available unless the runner explicitly reported it absent and has
            // zero logged-in accounts.
            let supports_claude = !matches!(
                (engines.claude_installed, engines.claude_accounts),
                (Some(false), _) | (_, Some(false))
            );
            let online = hut.is_online(now);
            hosts.push(HostCapabilities {
                machine: hut.machine,
                online,
                supports_claude,
                supports_acp: hut.acp || engines.acp,
                acp_models: engines.acp_models,
                supports_codex,
            });
        }
        Ok(hosts)
    }

    async fn task_room(&self, task: &Task) -> Result<RoomId, DbError> {
        if let Some(thread_room) = self.inner.db.rooms().of_task(task.id).await? {
            return Ok(thread_room.id);
        }
        if let Some(origin) = task.room {
            return Ok(origin);
        }
        Ok(RoomId::MAIN)
    }

    async fn active_session(&self, task: TaskId) -> Result<Option<(String, String)>, DbError> {
        let Some(tasks) = self.inner.tasks.get() else {
            return Ok(None);
        };
        let sessions = tasks.linked_sessions(task).await?;
        for sid in sessions {
            if let Some(record) = self.inner.runners.session(&sid).await?
                && matches!(
                    record.status,
                    opensecond_core::thread::ThreadStatus::Running
                        | opensecond_core::thread::ThreadStatus::Waiting
                )
            {
                return Ok(Some((record.machine, record.id)));
            }
        }
        Ok(None)
    }

    async fn any_linked_session(&self, task: TaskId) -> Result<Option<(String, String)>, DbError> {
        let Some(tasks) = self.inner.tasks.get() else {
            return Ok(None);
        };
        for sid in tasks.linked_sessions(task).await? {
            if let Some(record) = self.inner.runners.session(&sid).await? {
                return Ok(Some((record.machine, record.id)));
            }
        }
        Ok(None)
    }

    async fn resolve_placement(&self, task: &Task) -> Result<ResolvedPlacement, String> {
        let owner_agent = match self.resolve_owner_agent(task.id).await? {
            Ok(agent) => agent,
            Err(fail) => return Ok(ResolvedPlacement::fail(fail)),
        };

        let task_room = self.task_room(task).await.map_err(|e| e.to_string())?;
        let target = self
            .inner
            .room_targets
            .resolve_for(task_room)
            .await
            .map_err(|e| e.to_string())?;
        let (pinned_machine, cwd, worktree) = match &target {
            ResolvedTarget::Hut { pinned, .. } => (
                Some(pinned.machine.clone()),
                Some(pinned.cwd.clone()),
                pinned.worktree.then_some(Value::Bool(true)),
            ),
            ResolvedTarget::Server => (None, None, None),
        };

        let hosts = self.host_capabilities().await.map_err(|e| e.to_string())?;
        let (required_driver, strict_provider, requested_model, has_explicit_model) =
            self.brain_constraints_for(task, &owner_agent).await?;

        let decision = validate_host_placement(
            &PlacementRequest {
                agent_id: owner_agent.clone(),
                required_driver,
                strict_provider,
                requested_model: requested_model.clone(),
                pinned_machine,
            },
            &hosts,
        );
        let selected_machine = match &decision {
            PlacementDecision::Assign { machine, .. } => machine.clone(),
            PlacementDecision::Fail(_) => {
                return Ok(ResolvedPlacement {
                    decision,
                    cwd,
                    worktree,
                    model: requested_model,
                    account: None,
                    effort: None,
                    directive: None,
                });
            }
        };

        let mut placement = ResolvedPlacement {
            decision,
            cwd,
            worktree,
            model: requested_model,
            account: None,
            effort: None,
            directive: None,
        };
        if !has_explicit_model {
            self.apply_compute_resolution(
                task,
                &owner_agent,
                &selected_machine,
                required_driver,
                &mut placement,
            )
            .await?;
        }
        Ok(placement)
    }

    async fn resolve_owner_agent(
        &self,
        task_id: TaskId,
    ) -> Result<Result<opensecond_core::agents::AgentId, PlacementDecision>, String> {
        match scope::task_owner(&self.inner.tasks_store, &self.inner.db.agents(), task_id)
            .await
            .map_err(|e| e.to_string())?
        {
            TaskOwner::Agent(agent) if !agent.enabled => Ok(Err(PlacementDecision::Fail(
                TaskFailureCause::AgentDisabled { agent: agent.id },
            ))),
            TaskOwner::Orphaned => Ok(Err(PlacementDecision::Fail(
                TaskFailureCause::AgentDisabled {
                    agent: opensecond_core::agents::AgentId::LEGACY_ORPHANED,
                },
            ))),
            TaskOwner::Agent(agent) => Ok(Ok(agent.id)),
            TaskOwner::Owner => Ok(Ok(opensecond_core::agents::AgentId::MAIN)),
        }
    }

    async fn brain_constraints_for(
        &self,
        task: &Task,
        owner_agent: &opensecond_core::agents::AgentId,
    ) -> Result<(Option<ComputeDriverKind>, bool, Option<String>, bool), String> {
        let has_explicit_model = task
            .model
            .as_deref()
            .map(str::trim)
            .is_some_and(|m| !m.is_empty());
        let mut required_driver: Option<ComputeDriverKind> = None;
        let mut strict_provider = false;
        let mut requested_model = task
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned);

        if !has_explicit_model
            && let Some(brain) = self
                .inner
                .db
                .compute()
                .get_brain(owner_agent.as_str())
                .await
                .map_err(|e| e.to_string())?
        {
            if let Some(work) = brain.work {
                required_driver = Some(work.driver);
                strict_provider = brain.strict_provider;
                requested_model = Some(work.model);
            } else if brain.strict_provider
                && let Some(primary) = brain.primary
            {
                required_driver = Some(primary.driver);
                strict_provider = true;
                requested_model = Some(primary.model);
            }
        }
        if has_explicit_model
            && required_driver.is_none()
            && requested_model
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().contains("gemini"))
        {
            required_driver = Some(ComputeDriverKind::Acp);
        }
        Ok((
            required_driver,
            strict_provider,
            requested_model,
            has_explicit_model,
        ))
    }

    async fn apply_compute_resolution(
        &self,
        task: &Task,
        owner_agent: &opensecond_core::agents::AgentId,
        selected_machine: &str,
        required_driver: Option<ComputeDriverKind>,
        placement: &mut ResolvedPlacement,
    ) -> Result<(), String> {
        let Some(compute) = self.inner.compute.get() else {
            return Ok(());
        };
        match compute
            .resolve_agent_work(owner_agent, task.room, selected_machine)
            .await
        {
            Ok(WorkResolution::Target(work)) => {
                placement.model = Some(work.target.model.clone());
                placement.account = work.account();
                placement.effort = work.effort();
                let space_id = task.space.unwrap_or(opensecond_core::SpaceId::PERSONAL);
                placement.directive = Some(compute.directive_for_work(
                    space_id,
                    task.id.get(),
                    opensecond_core::compute::WorkerProfile::Coding,
                    &work,
                ));
            }
            Ok(WorkResolution::LockedDriver { .. }) => {}
            Ok(WorkResolution::PolicyDefault) => {
                let ask = WorkerComputeAsk {
                    task,
                    profile: opensecond_core::compute::WorkerProfile::Coding,
                    swarm_demand: None,
                    swarm_caps: opensecond_core::compute::SwarmCaps::default(),
                    fence_token: Some(task.fence_token.max(1)),
                    exclude_targets: Vec::new(),
                    work: None,
                };
                if let Ok(Some(resolved)) = compute.resolve_task_worker(ask).await {
                    placement.model = Some(resolved.decision.selected.model.clone());
                    if !matches!(resolved.decision.selected.driver, ComputeDriverKind::Acp) {
                        placement.account = Some(resolved.decision.selected.instance_id.clone());
                    }
                    placement.directive =
                        Some(crate::services::compute::convert::directive_to_api(
                            &resolved.directive,
                            None,
                        ));
                }
            }
            Err(ComputeError::Database(db)) => return Err(db.to_string()),
            Err(other) => {
                let cause = TaskFailureCause::ProviderIncompatible {
                    agent: owner_agent.clone(),
                    driver: required_driver.map_or_else(
                        || "configured".to_owned(),
                        |d| crate::services::compute::roles::driver_label(d).to_owned(),
                    ),
                    machine: selected_machine.to_owned(),
                    detail: other.to_string(),
                };
                placement.decision = PlacementDecision::Fail(cause);
            }
        }
        Ok(())
    }

    async fn active_slot_count(&self) -> Result<usize, DbError> {
        let starting = self.lock_starting().len();
        let active_sessions = self
            .inner
            .runs
            .open_all()
            .await?
            .into_iter()
            .filter(|r| r.kind == RunKind::Thread)
            .count();
        Ok(starting + active_sessions)
    }

    /// Whether all configured runner concurrency slots are currently occupied.
    pub async fn slots_busy(&self) -> bool {
        let Some(max) = self.inner.max_working else {
            return false;
        };
        self.active_slot_count()
            .await
            .is_ok_and(|active| active >= max)
    }

    async fn check_capacity(&self) -> Result<(), String> {
        let Some(max) = self.inner.max_working else {
            return Ok(());
        };
        let active = self.active_slot_count().await.map_err(|e| e.to_string())?;
        if active >= max {
            return Err(format!(
                "Queued behind {active}/{max} active runner slots. It will start automatically when a slot opens."
            ));
        }
        Ok(())
    }

    async fn dispatch(&self, id: TaskId, respect_cap: bool) -> Result<(), String> {
        let Some(task) = self
            .inner
            .tasks_store
            .get(id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Err(format!("no task {}", id.key()));
        };
        if task.status.is_closed() {
            return Err(format!(
                "{} is already {}",
                task.key(),
                task.status.as_str()
            ));
        }
        if task.tracked {
            return Err(format!(
                "{} is tracked work (done elsewhere), not a runner task",
                task.key()
            ));
        }
        if task.body.as_deref().is_none_or(|b| b.trim().is_empty()) {
            return Err(format!("{} has no brief: give it a body first", task.key()));
        }
        if self
            .active_session(id)
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Ok(());
        }
        if respect_cap && let Err(err) = self.check_capacity().await {
            self.mark_queued(id);
            return Err(err);
        }
        self.record_dispatch(id);
        self.clear_failure(id);
        let placement = self.resolve_placement(&task).await?;
        let machine = match placement.decision.clone() {
            PlacementDecision::Assign { machine, .. } => machine,
            PlacementDecision::Fail(cause) => {
                let msg = cause.message();
                self.clear_queued(id);
                self.record_failure(id, cause);
                if let Some(tasks) = self.inner.tasks.get() {
                    tasks.emit_task_live_snapshot(id).await;
                }
                return Err(msg);
            }
        };

        // Reserve starting slot before async runner launch.
        if !self.lock_starting().insert(id) {
            return Ok(());
        }
        let _guard = StartingGuard {
            dispatcher: self,
            task: id,
        };
        self.launch_and_link_runner(&task, machine, placement).await
    }

    async fn launch_and_link_runner(
        &self,
        task: &Task,
        machine: String,
        placement: ResolvedPlacement,
    ) -> Result<(), String> {
        let id = task.id;
        if let Some(tasks) = self.inner.tasks.get() {
            tasks.emit_task_live(
                id,
                api::tasks::TaskStatus::Working,
                api::task_live::LiveState::Running,
                Some("Starting runner session…".to_owned()),
                None,
                None,
            );
        }

        let next = self
            .inner
            .db
            .workers()
            .take_next(id)
            .await
            .map_err(|e| e.to_string())?
            .filter(|n| !n.trim().is_empty());
        if next.is_some() {
            self.clear_thread_queued(id, "worker launch").await;
        }
        let brief = build_runner_brief(task, next.as_deref());
        let mut meta = Map::new();
        meta.insert(session_meta::TASK.to_owned(), json!(id.get()));
        let why: String = task.title.chars().take(80).collect();

        let opened = self
            .inner
            .runners
            .start_work(
                WorkSession {
                    machine: machine.clone(),
                    cwd: placement
                        .cwd
                        .unwrap_or_else(|| DEFAULT_RUNNER_CWD.to_owned()),
                    project: task.project.clone(),
                    title: task.title.clone(),
                    message: brief,
                    account: placement.account,
                    model: placement.model,
                    effort: placement.effort,
                    worktree: placement.worktree,
                    meta,
                    parent: None,
                    compute_directive: placement.directive,
                },
                &why,
            )
            .await;

        match opened {
            Ok(opened) => {
                self.clear_queued(id);
                self.clear_failure(id);
                self.clear_dispatch(id);
                if let Some(tasks) = self.inner.tasks.get() {
                    let asked = opensecond_core::runner::asked(
                        task.body.as_deref().unwrap_or(task.title.as_str()),
                    );
                    if let Err(err) = tasks
                        .session_turn(
                            id,
                            &machine,
                            &opened.id,
                            crate::services::tasks::SessionTurn::Running {
                                asked: (!asked.is_empty()).then_some(&asked),
                            },
                            true,
                        )
                        .await
                    {
                        tracing::warn!(%err, task = id.get(), session = %opened.id, "failed linking runner session turn");
                    }
                    tasks.emit_task_live_snapshot(id).await;
                }
                Ok(())
            }
            Err(err) => {
                let cause = TaskFailureCause::DispatchError {
                    detail: err.to_string(),
                };
                self.clear_queued(id);
                self.record_failure(id, cause);
                if let Some(tasks) = self.inner.tasks.get() {
                    tasks.emit_task_live_snapshot(id).await;
                }
                Err(err.to_string())
            }
        }
    }

    /// Drains queued open assistant tasks into any free runner slots, respecting `max_working`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when querying open tasks or run history fails.
    pub async fn drain_queued(&self) -> Result<usize, DbError> {
        let _draining = self.inner.draining.lock().await;
        let active = self.active_slot_count().await?;
        let mut free = self
            .inner
            .max_working
            .map_or(usize::MAX, |max| max.saturating_sub(active));
        if free == 0 {
            return Ok(0);
        }
        let mut candidates: Vec<Task> = self
            .inner
            .tasks_store
            .open()
            .await?
            .into_iter()
            .filter(|t| {
                t.owner == Owner::Assistant
                    && matches!(t.status, Status::Todo | Status::Working)
                    && !t.tracked
                    && !t.finding
                    && t.runner.is_none()
                    && t.body.as_deref().is_some_and(|b| !b.trim().is_empty())
                    && !self.parked(t)
                    && !self.is_starting(t.id)
                    && self.failure_of(t.id).is_none()
            })
            .collect();
        if candidates.is_empty() {
            return Ok(0);
        }
        let has_next_msg = |t: &Task| t.next.as_deref().is_some_and(|n| !n.trim().is_empty());
        candidates.sort_by_key(|t| {
            (
                !has_next_msg(t),
                !t.today,
                t.priority,
                t.due,
                t.created,
                t.id,
            )
        });
        let ids: Vec<TaskId> = candidates.iter().map(|t| t.id).collect();
        let latest_runs = self.inner.runs.latest(&ids).await?;
        let mut started = 0;
        for task in candidates {
            if free == 0 {
                break;
            }
            let has_next = has_next_msg(&task);
            let explicitly_queued = self.is_queued(task.id);
            let has_prior_run = latest_runs
                .get(&task.id)
                .is_some_and(|(open, last)| open.is_some() || last.is_some());
            let eligible = match task.status {
                Status::Todo => !has_prior_run || has_next || explicitly_queued,
                Status::Working => has_next || explicitly_queued,
                _ => false,
            };
            if !eligible {
                continue;
            }
            if self.active_session(task.id).await?.is_some()
                || self.inner.runners.is_starting_for(task.id)
                || (!has_next && !explicitly_queued && self.inner.runners.works_on(task.id).await?)
            {
                continue;
            }
            match self.dispatch(task.id, true).await {
                Ok(()) => {
                    started += 1;
                    free = free.saturating_sub(1);
                }
                Err(err) => {
                    tracing::debug!(%err, task = task.id.get(), "queued runner drain skipped task");
                    if self.slots_busy().await {
                        break;
                    }
                }
            }
        }
        Ok(started)
    }

    /// Re-evaluates open scheduled tasks targeting `machine` once that runner reconnects, and
    /// drains unpinned queued tasks into any available slots without restarting completed or
    /// manually stopped tasks.
    ///
    /// # Errors
    ///
    /// [`DbError`] when querying open tasks or run history fails.
    pub async fn wake_tasks_for_runner(&self, machine: &str) -> Result<usize, DbError> {
        let open: Vec<Task> = self
            .inner
            .tasks_store
            .open()
            .await?
            .into_iter()
            .filter(|t| {
                t.owner == Owner::Assistant
                    && !t.tracked
                    && !t.finding
                    && matches!(t.status, Status::Todo | Status::Working)
                    && t.body.as_deref().is_some_and(|b| !b.trim().is_empty())
                    && !self.parked(t)
            })
            .collect();
        if open.is_empty() {
            return self.drain_queued().await;
        }
        let ids: Vec<TaskId> = open.iter().map(|t| t.id).collect();
        let latest_runs = self.inner.runs.latest(&ids).await?;
        for task in open {
            if self.active_session(task.id).await?.is_some() {
                continue;
            }
            let retryable_failure = self.failure_of(task.id).is_some_and(|failure| {
                matches!(&failure, TaskFailureCause::HostOffline { machine: m } if m == machine)
                    || matches!(
                        failure,
                        TaskFailureCause::NoCompatibleRunner { .. }
                            | TaskFailureCause::DispatchError { .. }
                            | TaskFailureCause::StartDeadlineExceeded { .. }
                    )
            });
            let has_next = task.next.as_deref().is_some_and(|n| !n.trim().is_empty());
            let has_prior_run = latest_runs
                .get(&task.id)
                .is_some_and(|(open, last)| open.is_some() || last.is_some());
            let room = self.task_room(&task).await?;
            let resolved = self.inner.room_targets.resolve_for(room).await?;
            let matches_machine = matches!(resolved, ResolvedTarget::Server)
                || matches!(resolved, ResolvedTarget::Hut { ref pinned, .. } if pinned.machine == machine);
            if matches_machine && retryable_failure {
                self.clear_failure(task.id);
                if !has_prior_run || has_next {
                    self.mark_queued(task.id);
                }
            }
        }
        self.drain_queued().await
    }

    async fn kickoff_inner(&self, id: TaskId) -> KickoffOutcome {
        if self.active_session(id).await.ok().flatten().is_some() {
            return KickoffOutcome::AlreadyRunning;
        }
        let Ok(Some(task)) = self.inner.tasks_store.get(id).await else {
            return KickoffOutcome::Deferred(TaskIdle {
                code: IdleCode::AgentDisabled,
                message: "Task could not be loaded for runner dispatch.".to_owned(),
            });
        };
        if task.owner != Owner::Assistant
            || task.tracked
            || task.finding
            || !matches!(task.status, Status::Todo | Status::Working)
            || task.body.as_deref().is_none_or(|b| b.trim().is_empty())
            || self.parked(&task)
        {
            return KickoffOutcome::Deferred(self.compute_idle_reason(&task).await.unwrap_or_else(
                || TaskIdle {
                    code: IdleCode::NoBrief,
                    message: "Add a short brief so the assistant knows what to do.".to_owned(),
                },
            ));
        }
        match self.dispatch(id, true).await {
            Ok(()) => KickoffOutcome::Started,
            Err(err) => {
                tracing::info!(%err, task = id.get(), "runner dispatch deferred or failed");
                let idle = self.compute_idle_reason(&task).await.unwrap_or(TaskIdle {
                    code: IdleCode::PlacementFailed,
                    message: err,
                });
                KickoffOutcome::Deferred(idle)
            }
        }
    }

    async fn compute_idle_reason(&self, task: &Task) -> Option<TaskIdle> {
        if task.owner != Owner::Assistant
            || task.tracked
            || task.finding
            || !matches!(task.status, Status::Todo | Status::Working)
        {
            return None;
        }
        if self.active_session(task.id).await.ok().flatten().is_some() || task.runner.is_some() {
            return None;
        }
        if task.body.as_deref().is_none_or(|b| b.trim().is_empty()) {
            return Some(TaskIdle {
                code: IdleCode::NoBrief,
                message: "Add a short brief so the assistant knows what to do.".to_owned(),
            });
        }
        if self.parked(task) {
            let until = task.parked_until.as_deref().unwrap_or("later");
            return Some(TaskIdle {
                code: IdleCode::Parked,
                message: format!("Parked until {until}."),
            });
        }
        if let Some(failure) = self.failure_of(task.id) {
            let code = match &failure {
                TaskFailureCause::HostOffline { .. } => IdleCode::HutOffline,
                TaskFailureCause::AgentDisabled { .. } => IdleCode::AgentDisabled,
                TaskFailureCause::StartDeadlineExceeded { .. } => IdleCode::StartDeadlineExceeded,
                _ => IdleCode::PlacementFailed,
            };
            return Some(TaskIdle {
                code,
                message: failure.message(),
            });
        }
        if let Ok(placement) = self.resolve_placement(task).await
            && let PlacementDecision::Fail(cause) = placement.decision
        {
            let code = match &cause {
                TaskFailureCause::HostOffline { .. } => IdleCode::HutOffline,
                TaskFailureCause::AgentDisabled { .. } => IdleCode::AgentDisabled,
                TaskFailureCause::StartDeadlineExceeded { .. } => IdleCode::StartDeadlineExceeded,
                _ => IdleCode::PlacementFailed,
            };
            return Some(TaskIdle {
                code,
                message: cause.message(),
            });
        }
        if let Some(max) = self.inner.max_working
            && let Ok(active) = self.active_slot_count().await
            && active >= max
        {
            return Some(TaskIdle {
                code: IdleCode::SlotsBusy,
                message: format!(
                    "Queued behind {active}/{max} active runner slots. It will start automatically when a slot opens."
                ),
            });
        }
        Some(TaskIdle {
            code: IdleCode::ReadyToStart,
            message: if task.status == Status::Working {
                "Waiting for a runner session to start.".to_owned()
            } else {
                "Scheduled to start on an available runner.".to_owned()
            },
        })
    }
}

struct StartingGuard<'a> {
    dispatcher: &'a RunnerTaskDispatcher,
    task: TaskId,
}

impl Drop for StartingGuard<'_> {
    fn drop(&mut self) {
        self.dispatcher.lock_starting().remove(&self.task);
    }
}

/// Builds a concise task brief instructing the runner session to report exclusively through
/// task/plan tools (`/mcp/runner`) and never post chat directly behind the server's back.
fn build_runner_brief(task: &Task, follow_up: Option<&str>) -> String {
    let mut out = String::new();
    out.push_str("# ");
    out.push_str(&task.key());
    out.push_str(": ");
    out.push_str(task.title.trim());
    out.push_str("\n\n");
    if let Some(body) = task
        .body
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        out.push_str(body);
        out.push_str("\n\n");
    }
    if let Some(next) = follow_up.map(str::trim).filter(|n| !n.is_empty()) {
        out.push_str("## Follow-up\n");
        out.push_str(next);
        out.push_str("\n\n");
    }
    out.push_str(
        "Begin with a short 1-2 sentence opening reply in the thread via `thread_reply` \
         summarizing what you will do (or why you opened the thread if agent-initiated). Never \
         repeat this brief verbatim.\n\n\
         Update this task's state and plan only through the MCP task/plan tools \
         (`plan_set`, `plan_step`, `thread_update`, `thread_ask`, `task_note`, `task_done`). \
         Do not post directly to chat rooms.",
    );
    out
}

impl TaskWorkers for RunnerTaskDispatcher {
    fn start(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        let this = self.clone();
        Box::pin(async move { this.dispatch(task, false).await })
    }

    fn start_capped(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        let this = self.clone();
        Box::pin(async move { this.dispatch(task, true).await })
    }

    fn kickoff(&self, task: TaskId) -> BoxFuture<'_, KickoffOutcome> {
        let this = self.clone();
        Box::pin(async move { this.kickoff_inner(task).await })
    }

    fn resume(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        let this = self.clone();
        Box::pin(async move {
            if let Some((_, sid)) = this.active_session(task).await.map_err(|e| e.to_string())?
                && let Some(next) = this
                    .inner
                    .db
                    .workers()
                    .take_next(task)
                    .await
                    .map_err(|e| e.to_string())?
                    .filter(|n| !n.trim().is_empty())
            {
                let session_id = SessionId::parse(&sid).map_err(|e| e.to_string())?;
                this.inner
                    .runners
                    .reply(&session_id, &next, &[])
                    .await
                    .map_err(|e| e.to_string())?;
                this.clear_thread_queued(task, "worker resume").await;
                return Ok(());
            }
            this.dispatch(task, false).await
        })
    }

    fn stop(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        let this = self.clone();
        Box::pin(async move {
            this.clear_queued(task);
            this.clear_dispatch(task);
            if let Some((machine, sid)) =
                this.active_session(task).await.map_err(|e| e.to_string())?
            {
                if let Ok(session_id) = SessionId::parse(&sid) {
                    this.inner
                        .runners
                        .halt(&session_id, true)
                        .await
                        .map_err(|e| e.to_string())?;
                }
                if let Ok(Some(mut thread)) = this.inner.db.threads().get(&machine, &sid).await {
                    thread.status = opensecond_core::thread::ThreadStatus::Interrupted;
                    thread.doing = None;
                    thread.updated_at = this.inner.clock.now();
                    if let Err(err) = this.inner.db.threads().record(&thread).await {
                        tracing::warn!(%err, task = task.get(), session = %sid, "failed recording interrupted runner thread status");
                    }
                }
                if let Some(tasks) = this.inner.tasks.get()
                    && let Err(err) = tasks
                        .session_turn(
                            task,
                            &machine,
                            &sid,
                            crate::services::tasks::SessionTurn::Stopped {
                                status: "stopped",
                                last: None,
                            },
                            false,
                        )
                        .await
                {
                    tracing::warn!(%err, task = task.get(), session = %sid, "failed closing stopped runner session turn");
                }
            }
            Ok(())
        })
    }

    fn working(&self, _task: TaskId, _unit: &str) -> Option<WorkerNow> {
        None
    }

    fn is_starting(&self, task: TaskId) -> bool {
        self.lock_starting().contains(&task)
    }

    fn doing(&self, task: TaskId) -> Option<String> {
        self.lock_starting()
            .contains(&task)
            .then(|| "Starting runner session…".to_owned())
    }

    fn idle_reason<'a>(&'a self, task: &'a Task) -> BoxFuture<'a, Option<TaskIdle>> {
        let this = self.clone();
        let task = task.clone();
        Box::pin(async move { this.compute_idle_reason(&task).await })
    }

    fn failure_of(&self, task: TaskId) -> Option<TaskFailureCause> {
        Self::failure_of(self, task)
    }

    fn record_failure(&self, task: TaskId, cause: TaskFailureCause) {
        Self::record_failure(self, task, cause);
    }

    fn dispatched_at(&self, task: TaskId) -> Option<jiff::Timestamp> {
        Self::dispatched_at(self, task)
    }

    fn slots_busy(&self) -> BoxFuture<'_, bool> {
        let this = self.clone();
        Box::pin(async move { Self::slots_busy(&this).await })
    }

    fn drain_queued(&self) -> BoxFuture<'_, Result<usize, String>> {
        let this = self.clone();
        Box::pin(async move { Self::drain_queued(&this).await.map_err(|e| e.to_string()) })
    }
}

impl WorkerSessions for RunnerTaskDispatcher {
    fn head(&self, task: i64) -> BoxFuture<'_, Option<Map<String, Value>>> {
        let this = self.clone();
        Box::pin(async move {
            let task_id = TaskId::new(task);
            let t = this.inner.tasks_store.get(task_id).await.ok().flatten()?;
            let session = this.any_linked_session(task_id).await.ok().flatten();
            let (running, place, doing) = match session {
                Some((machine, sid)) => {
                    let rec = this
                        .inner
                        .db
                        .threads()
                        .get(&machine, &sid)
                        .await
                        .ok()
                        .flatten();
                    (
                        rec.as_ref().is_some_and(|r| {
                            r.status == opensecond_core::thread::ThreadStatus::Running
                        }),
                        this.inner.runners.place(&machine),
                        rec.and_then(|r| r.doing),
                    )
                }
                None => (this.is_starting(task_id), String::new(), None),
            };
            let mut map = Map::new();
            map.insert("id".to_owned(), json!(format!("w-{task}")));
            map.insert("title".to_owned(), json!(t.title));
            map.insert(
                "status".to_owned(),
                json!(if running {
                    "running"
                } else {
                    t.status.as_str()
                }),
            );
            map.insert("running".to_owned(), json!(running));
            map.insert("doing".to_owned(), json!(doing));
            map.insert("since".to_owned(), json!(t.updated.to_string()));
            map.insert("place".to_owned(), json!(place));
            map.insert("tasks".to_owned(), json!([task]));
            map.insert("project".to_owned(), json!(t.project));
            map.insert("cwd".to_owned(), Value::Null);
            Some(map)
        })
    }

    fn steps<'a>(
        &'a self,
        task: i64,
        after: u64,
        _agent: Option<&'a str>,
    ) -> BoxFuture<'a, Vec<Value>> {
        let this = self.clone();
        Box::pin(async move {
            let Some((_, sid)) = this
                .any_linked_session(TaskId::new(task))
                .await
                .ok()
                .flatten()
            else {
                return Vec::new();
            };
            let Ok(session_id) = SessionId::parse(&sid) else {
                return Vec::new();
            };
            let after_str = after.to_string();
            let Ok(value) = this
                .inner
                .runners
                .transcript(&session_id, &after_str, "200")
                .await
            else {
                return Vec::new();
            };
            value
                .get("events")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
    }

    fn message(
        &self,
        task: i64,
        text: String,
    ) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        let this = self.clone();
        Box::pin(async move {
            let task_id = TaskId::new(task);
            let Some((_, sid)) = this
                .any_linked_session(task_id)
                .await
                .map_err(|e| e.to_string())?
            else {
                return Err("no such task".to_owned());
            };
            let session_id = SessionId::parse(&sid).map_err(|e| e.to_string())?;
            let sent = this
                .inner
                .runners
                .reply(&session_id, &text, &[])
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Map::new();
            out.insert("ok".to_owned(), json!(true));
            out.extend(sent);
            Ok(out)
        })
    }

    fn stop(&self, task: i64) -> BoxFuture<'_, ()> {
        let this = self.clone();
        Box::pin(async move {
            drop(TaskWorkers::stop(&this, TaskId::new(task)).await);
        })
    }
}

/// Late-bound [`TaskWorkers`] handle broken out so `TaskService` can be constructed before
/// `RunnerService` and `RunnerTaskDispatcher` are wired together.
#[derive(Clone, Debug, Default)]
pub struct LateRunnerDispatch(Arc<OnceLock<RunnerTaskDispatcher>>);

impl LateRunnerDispatch {
    /// Binds the constructed [`RunnerTaskDispatcher`].
    pub fn set(&self, dispatcher: RunnerTaskDispatcher) {
        drop(self.0.set(dispatcher));
    }
}

impl TaskWorkers for LateRunnerDispatch {
    fn start(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        let inner = self.0.clone();
        Box::pin(async move {
            match inner.get() {
                Some(d) => TaskWorkers::start(d, task).await,
                None => Err("runner dispatcher is not ready yet".to_owned()),
            }
        })
    }

    fn start_capped(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        let inner = self.0.clone();
        Box::pin(async move {
            match inner.get() {
                Some(d) => TaskWorkers::start_capped(d, task).await,
                None => Err("runner dispatcher is not ready yet".to_owned()),
            }
        })
    }

    fn kickoff(&self, task: TaskId) -> BoxFuture<'_, KickoffOutcome> {
        let inner = self.0.clone();
        Box::pin(async move {
            match inner.get() {
                Some(d) => TaskWorkers::kickoff(d, task).await,
                None => crate::services::tasks::NoWorkers.kickoff(task).await,
            }
        })
    }

    fn resume(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        let inner = self.0.clone();
        Box::pin(async move {
            match inner.get() {
                Some(d) => TaskWorkers::resume(d, task).await,
                None => Err("runner dispatcher is not ready yet".to_owned()),
            }
        })
    }

    fn stop(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        let inner = self.0.clone();
        Box::pin(async move {
            match inner.get() {
                Some(d) => TaskWorkers::stop(d, task).await,
                None => Ok(()),
            }
        })
    }

    fn working(&self, task: TaskId, unit: &str) -> Option<WorkerNow> {
        self.0
            .get()
            .and_then(|d| TaskWorkers::working(d, task, unit))
    }

    fn is_starting(&self, task: TaskId) -> bool {
        self.0
            .get()
            .is_some_and(|d| TaskWorkers::is_starting(d, task))
    }

    fn doing(&self, task: TaskId) -> Option<String> {
        self.0.get().and_then(|d| TaskWorkers::doing(d, task))
    }

    fn idle_reason<'a>(&'a self, task: &'a Task) -> BoxFuture<'a, Option<TaskIdle>> {
        let inner = self.0.clone();
        let task = task.clone();
        Box::pin(async move {
            match inner.get() {
                Some(d) => TaskWorkers::idle_reason(d, &task).await,
                None => crate::services::tasks::NoWorkers.idle_reason(&task).await,
            }
        })
    }

    fn failure_of(&self, task: TaskId) -> Option<TaskFailureCause> {
        self.0.get().and_then(|d| TaskWorkers::failure_of(d, task))
    }

    fn record_failure(&self, task: TaskId, cause: TaskFailureCause) {
        if let Some(d) = self.0.get() {
            TaskWorkers::record_failure(d, task, cause);
        }
    }

    fn dispatched_at(&self, task: TaskId) -> Option<jiff::Timestamp> {
        self.0
            .get()
            .and_then(|d| TaskWorkers::dispatched_at(d, task))
    }

    fn slots_busy(&self) -> BoxFuture<'_, bool> {
        let inner = self.0.clone();
        Box::pin(async move {
            match inner.get() {
                Some(d) => TaskWorkers::slots_busy(d).await,
                None => false,
            }
        })
    }

    fn drain_queued(&self) -> BoxFuture<'_, Result<usize, String>> {
        let inner = self.0.clone();
        Box::pin(async move {
            match inner.get() {
                Some(d) => TaskWorkers::drain_queued(d).await,
                None => Ok(0),
            }
        })
    }
}
