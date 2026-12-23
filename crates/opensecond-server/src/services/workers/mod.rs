//! The assistant's workers: an assistant-owned task with a brief gets its own session of the
//! agent CLI ([`crate::services::claude::worker`]), or of the ACP agent when its model is one
//! of that agent's ([`engine`], [`crate::services::acp::worker`]), with a tool set that only
//! reaches its own task (`POST /mcp/worker`): notes into its history, one question to the
//! owner, done. The job
//! is done end to end; outward steps (a push, a merge, a message as the owner, a payment) are
//! prepared and asked, never done without the owner's OK ([`crate::services::guard`]). An
//! answer from the owner resumes the same session with it.
//!
//! A worker runs as a child of the server, in a process group of its own: its stream (each
//! line the CLI writes) goes to a turn file in the task's folder (`<work>/<task key>/turn-<ms>
//! .json`), which is where its steps are read back from for the app ([`steps`]) and where an
//! ultra run's sub-agents are seen ([`ultra`]). A server that stops ends its workers
//! ([`WorkerService::close_all`]: each CLI's whole process group, killed once the grace is
//! over); at the next start each task they had is picked up again by the tick.
//!
//! One task has one worker at most: a start takes the task's slot (check and reserve under one
//! lock) before it reads or spawns anything, and gives it back on every way out.
//!
//! Every 30 seconds the tick wraps up the workers that ended (their run closed; one that stopped
//! without finishing asks the owner whether to try again; the assistant hears what came of the
//! task), resumes the tasks the owner answered, and starts every assistant task with a brief
//! that has no worker yet.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use jiff::{SignedDuration, Timestamp};
use opensecond_core::compute::{
    DriverKind as ComputeDriverKind, QuotaHit, SwarmDemand, infer_worker_profile,
    render_swarm_budget_block,
};
use opensecond_core::durable::{FencedTaskClaim, TaskClaimRegistry, worker_reclaim_policy};
use opensecond_core::event::NewEvent;
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::providers::DriverKind as CoreDriverKind;
use opensecond_core::room_target::ResolvedTarget;
use opensecond_core::task::ask::OptionIn;
use opensecond_core::task::{Owner, Status, Task, TaskChange, TaskId, Who};
use opensecond_core::{Clock, FileId, RoomId};
use opensecond_db::{
    Database, DbError, EventStore, MessageStore, MessageTraceStore, RoomStore, TaskStore,
    WorkerStore,
};
use opensecond_durable::{DurableError, FenceToken, Lease, LeaseConfig, LeaseError};
use serde_json::{Map, Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio_util::sync::CancellationToken;

use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::acp::worker::AcpWorkers;
use crate::services::activity::ActivityLog;
use crate::services::agent_provider::{AgentLogin, ThinksWith};
use crate::services::agents::scope::TaskOwner;
use crate::services::claude::worker::{AgentWorker, WorkerConfig};
use crate::services::claude::{CliSpawner, Said};
use crate::services::compute::{
    ComputeError, ComputeService, WorkerComputeAsk, handoff::MAX_HANDOFFS_PER_TURN,
};
use crate::services::ember_model::EmberModels;
use crate::services::guard::Guard;
use crate::services::hut_turns::{HutAssistant, HutWorkerTurn};
use crate::services::live::LiveHub;
use crate::services::live_steps::{Activity, RecordedTrace};
use crate::services::machines::MachineService;
use crate::services::private::PrivatePaths;
use crate::services::room_target::RoomTargetService;
use crate::services::runners::RunnerService;
use crate::services::talk::{LiveSink, TalkService};
use crate::services::tasks::{AskInput, KickoffOutcome, TaskService, TaskWorkers, WorkerNow};
use crate::services::workers_view::WorkerSessions;
use opensecond_api::task_live::{IdleCode, LiveState, TaskIdle};
use opensecond_api::tasks::TaskStatus;

use self::engine::{Route, WorkerRun, hut_session};
use self::handoff::{
    ActiveRunCtx, HandoffOutcome, SpawnRunAsk, detect_quota_hit, route_for_target,
};

pub mod engine;
mod handoff;
pub mod steps;
pub mod ultra;
pub mod working;

/// How often the workers' tick runs.
pub const TICK: Duration = Duration::from_secs(30);

/// How long an assistant task with a brief may sit in to do with no worker before the
/// assistant hears of it.
const UNSTARTED: SignedDuration = SignedDuration::from_mins(3);

/// How long a new task waits before the tick gives it a worker: the assistant often starts a
/// runner session for a task it has just made, and the session's link lands a moment later.
/// `task_work` starts one at once.
pub const PICKUP_GRACE: SignedDuration = SignedDuration::from_secs(90);

/// How often [`WorkerService::close_all`] looks whether every worker has ended.
const CLOSE_POLL: Duration = Duration::from_millis(50);

/// The newest lines of a task's history a fresh worker's brief carries, in bytes.
const HISTORY_BYTES: usize = 48 * 1024;

/// How a server runs workers: the CLI and how it is started.
#[derive(Clone, Debug)]
pub struct WorkerRuntime {
    /// What starts the CLI.
    pub spawner: Arc<dyn CliSpawner>,
    /// How the CLI runs.
    pub config: WorkerConfig,
}

/// What the workers are built from.
#[derive(Clone, Debug)]
pub struct WorkerParts {
    /// The database.
    pub db: Database,
    /// The tasks.
    pub tasks: TaskService,
    /// The guard rails.
    pub guard: Guard,
    /// The runners (an ultra run's lanes).
    pub runners: RunnerService,
    /// The machines (a lane's machine has to have room).
    pub machines: MachineService,
    /// The activity log.
    pub activity: ActivityLog,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// Scoped execution token registry issuing worker tokens.
    pub tokens: ExecutionTokenRegistry,
    /// Where the tasks' folders are.
    pub work_dir: PathBuf,
    /// The CLI; none: this server runs no workers.
    pub runtime: Option<WorkerRuntime>,
    /// The ACP agent workers whose task wants one of its models run on; none: every worker
    /// runs on the CLI.
    pub acp: Option<AcpWorkers>,
    /// The ultra runs' caps.
    pub limits: opensecond_core::ultra::Limits,
    /// The runner machine an ultra run's lanes start on; none: the first runner configured.
    pub lane_machine: Option<String>,
    /// The most workers at once; none: no ceiling.
    pub max_working: Option<usize>,
}

/// A worker running now.
#[derive(Debug, Clone)]
struct Running {
    stop: CancellationToken,
    unit: String,
    session: Option<String>,
    started: Timestamp,
    account: Option<String>,
    claim: FencedTaskClaim,
}

/// What a worker's lead did last, as its stream says.
#[derive(Debug, Clone, Default)]
pub(crate) struct LeadSeen {
    pub(crate) doing: Option<String>,
    pub(crate) tokens: f64,
}

#[derive(Debug, Default)]
struct Live {
    running: HashMap<i64, Running>,
    /// Tasks whose worker is being started: their slot is taken until it runs or fails.
    starting: HashSet<i64>,
    /// The server is stopping: no worker starts any more.
    closed: bool,
    /// Workers stopped on purpose: their end is the stop's, nothing to wrap up.
    stopping: HashSet<i64>,
    /// The unstarted warnings given, by task and when it last changed.
    warned: HashSet<(i64, i64)>,
    leads: HashMap<i64, LeadSeen>,
    /// Monotonic fenced claim registry guarding active task leases.
    claims: TaskClaimRegistry,
}

/// Late-bound dependencies for task-thread target resolution, model inheritance, hut execution,
/// and live/trace mirroring inside a task's thread room.
#[derive(Clone, Debug)]
pub(crate) struct ThreadRuntime {
    pub(crate) rooms: RoomStore,
    pub(crate) messages: MessageStore,
    pub(crate) traces: MessageTraceStore,
    pub(crate) live: LiveHub,
    pub(crate) targets: RoomTargetService,
    pub(crate) models: EmberModels,
    pub(crate) huts: Arc<HutAssistant>,
    pub(crate) talk: TalkService,
    pub(crate) private: PrivatePaths,
}

/// The assistant's workers. Cheap to clone.
#[derive(Clone, Debug)]
pub struct WorkerService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    parts: WorkerParts,
    store: TaskStore,
    db: WorkerStore,
    events: EventStore,
    live: Mutex<Live>,
    threads: OnceLock<ThreadRuntime>,
    nodes: OnceLock<crate::services::nodes::NodeService>,
    browser: OnceLock<crate::services::browser::BrowserService>,
    compute: OnceLock<ComputeService>,
    versioner: OnceLock<crate::services::state_version::StateVersioner>,
}

/// Why a worker didn't start or could not apply a fenced state update.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WorkerError {
    /// A rule says no; the words are for the assistant.
    #[error("{0}")]
    Refused(String),
    /// The database failed.
    #[error(transparent)]
    Db(#[from] DbError),
    /// A stale or expired fencing token attempted to mutate a claimed task.
    #[error("stale worker fence: {0}")]
    StaleFence(#[from] LeaseError),
}

impl From<crate::services::tasks::TaskError> for WorkerError {
    fn from(error: crate::services::tasks::TaskError) -> Self {
        Self::Refused(error.to_string())
    }
}

impl From<crate::services::guard::GuardError> for WorkerError {
    fn from(error: crate::services::guard::GuardError) -> Self {
        Self::Refused(error.to_string())
    }
}

impl From<opensecond_db::TaskStoreError> for WorkerError {
    fn from(error: opensecond_db::TaskStoreError) -> Self {
        match error {
            opensecond_db::TaskStoreError::Db(db) => Self::Db(db),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl WorkerService {
    /// The workers over `parts`.
    #[must_use]
    pub fn new(parts: WorkerParts) -> Self {
        Self {
            inner: Arc::new(Inner {
                store: parts.db.tasks(),
                db: parts.db.workers(),
                events: parts.db.events(),
                parts,
                live: Mutex::default(),
                threads: OnceLock::new(),
                nodes: OnceLock::new(),
                browser: OnceLock::new(),
                compute: OnceLock::new(),
                versioner: OnceLock::new(),
            }),
        }
    }

    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) bumped on
    /// active worker slot and claim transitions.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.inner.versioner.set(versioner));
    }

    fn bump_version(&self) {
        if let Some(versioner) = self.inner.versioner.get() {
            versioner.bump_global();
        }
    }

    /// Binds [`ComputeService`] for unified worker routing, quota-aware swarm gating,
    /// and lossless cross-engine handoff.
    pub fn use_compute(&self, compute: ComputeService) {
        drop(self.inner.compute.set(compute));
    }

    /// Validates an HTTP `X-Opensecond-Fence` token presented on `/mcp/worker` or `/ultra/gate`.
    pub(crate) fn has_active_claim(&self, task: TaskId) -> bool {
        self.live().claims.current_fence(task).is_some()
    }

    pub(crate) fn verify_fence(&self, task: TaskId, presented: &str) -> Result<(), String> {
        let parsed = presented
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("invalid worker fence token `{}`", presented.trim()))?;
        let live = self.live();
        match live.claims.current_fence(task) {
            Some(current) if current.get() == parsed => Ok(()),
            Some(current) => Err(format!(
                "stale worker fence {parsed} (current claim is {})",
                current.get()
            )),
            None => Err(format!(
                "stale worker fence {parsed} (task {} has no active claim)",
                task.get()
            )),
        }
    }

    /// Binds task-thread stores and hut execution dependencies after construction.
    pub(crate) fn use_threads(&self, runtime: ThreadRuntime) {
        drop(self.inner.threads.set(runtime));
    }

    /// Binds [`NodeService`](crate::services::nodes::NodeService) so fresh task-thread worker
    /// briefs receive budgeted tree/linked context.
    pub fn use_nodes(&self, nodes: crate::services::nodes::NodeService) {
        drop(self.inner.nodes.set(nodes));
    }

    /// Binds [`BrowserService`](crate::services::browser::BrowserService) so worker runs release
    /// their browser leases when they exit.
    pub fn use_browser(&self, browser: crate::services::browser::BrowserService) {
        drop(self.inner.browser.set(browser));
    }

    fn live(&self) -> MutexGuard<'_, Live> {
        self.inner
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> Timestamp {
        self.inner.parts.clock.now()
    }

    pub(crate) fn tasks(&self) -> &TaskService {
        &self.inner.parts.tasks
    }

    pub(crate) fn guard(&self) -> &Guard {
        &self.inner.parts.guard
    }

    /// What the workers keep: the sub-agents, the streams read, the ultra runs.
    #[must_use]
    pub fn store(&self) -> &WorkerStore {
        &self.inner.db
    }

    /// The task's folder: its scratch space and its turn files.
    #[must_use]
    pub fn folder(&self, task: TaskId) -> PathBuf {
        self.inner.parts.work_dir.join(task.key())
    }

    async fn task(&self, id: TaskId) -> Result<Task, WorkerError> {
        self.inner
            .store
            .get(id)
            .await?
            .ok_or_else(|| WorkerError::Refused(format!("no task {}", id.key())))
    }

    /// Whether the task's worker runs now (or is being started).
    #[must_use]
    pub fn is_running(&self, task: TaskId) -> bool {
        let live = self.live();
        live.running.contains_key(&task.get()) || live.starting.contains(&task.get())
    }

    /// Whether the task's worker slot is currently in its startup handshake.
    #[must_use]
    pub fn is_starting(&self, task: TaskId) -> bool {
        self.live().starting.contains(&task.get())
    }

    /// Configures the lease TTL parameters used by the fenced worker claim registry.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError`] if `config` fails validation.
    pub fn set_lease_config(&self, config: LeaseConfig) -> Result<(), LeaseError> {
        self.live().claims.set_lease_config(config)
    }

    /// Returns the current monotonic [`FenceToken`] recorded for `task`, if any.
    #[must_use]
    pub fn active_fence(&self, task: TaskId) -> Option<FenceToken> {
        self.live().claims.current_fence(task)
    }

    /// Acquires (or reclaims if expired) an exclusive fenced lease on `task` for `unit`.
    ///
    /// # Errors
    ///
    /// Returns [`DurableError`] if `task` already holds an unexpired lease or validation fails.
    pub fn claim_fence(&self, task: TaskId, unit: &str) -> Result<FencedTaskClaim, DurableError> {
        let now = self.now();
        let claim = self.live().claims.claim(task, unit, now)?;
        self.bump_version();
        Ok(claim)
    }

    /// Atomically supersedes any prior lease on `task`, issuing a strictly monotonic fence token.
    ///
    /// # Errors
    ///
    /// Returns [`DurableError`] if lease issuance fails.
    pub fn supersede_fence(
        &self,
        task: TaskId,
        unit: &str,
    ) -> Result<FencedTaskClaim, DurableError> {
        let now = self.now();
        let claim = self.live().claims.supersede_claim(task, unit, now)?;
        self.bump_version();
        Ok(claim)
    }

    /// Renews an active [`FencedTaskClaim`] at the server clock's current timestamp.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError::StaleFence`] if superseded or [`LeaseError::Expired`] if expired.
    pub fn renew_claim(&self, claim: &FencedTaskClaim) -> Result<Lease, LeaseError> {
        let now = self.now();
        self.live().claims.renew(claim, now)
    }

    /// Reclaims all expired worker leases via [`opensecond_durable::reconcile()`], canceling any local
    /// running handles still holding an expired fence.
    ///
    /// # Errors
    ///
    /// Returns [`DurableError`] if reconciliation fails.
    pub fn reclaim_expired_claims(&self) -> Result<usize, DurableError> {
        let now = self.now();
        let count = {
            let mut live = self.live();
            let reclaimed = live.claims.reclaim_expired(now, &worker_reclaim_policy())?;
            for (task, expired_fence) in &reclaimed {
                if let Some(running) = live.running.get(&task.get())
                    && running.claim.fence == *expired_fence
                {
                    running.stop.cancel();
                    live.running.remove(&task.get());
                    live.stopping.remove(&task.get());
                    live.leads.remove(&task.get());
                }
            }
            reclaimed.len()
        };
        if count > 0 {
            self.bump_version();
        }
        Ok(count)
    }

    /// Appends a worker note to `claim.task` only if `claim` presents the active, non-expired
    /// fence.
    ///
    /// # Errors
    ///
    /// Returns [`WorkerError::StaleFence`] if `claim` was superseded, expired, or mismatched.
    pub async fn apply_fenced_note(
        &self,
        claim: &FencedTaskClaim,
        note: &str,
    ) -> Result<(), WorkerError> {
        {
            let now = self.now();
            let live = self.live();
            live.claims.verify(claim, now)?;
        }
        self.tasks()
            .note(claim.task, Who::Worker, note, false)
            .await?;
        Ok(())
    }

    /// Completes a fenced worker claim and records its final note, rejecting stale fences with
    /// [`WorkerError::StaleFence`] before mutating DB or active running slots.
    ///
    /// # Errors
    ///
    /// Returns [`WorkerError::StaleFence`] if `claim` was superseded, expired, or mismatched.
    pub async fn complete_fenced(
        &self,
        claim: &FencedTaskClaim,
        said: &str,
    ) -> Result<(), WorkerError> {
        {
            let now = self.now();
            let mut live = self.live();
            live.claims.complete(claim, said.as_bytes(), now)?;
            if live
                .running
                .get(&claim.task.get())
                .is_some_and(|r| r.claim.fence == claim.fence)
            {
                live.running.remove(&claim.task.get());
                live.stopping.remove(&claim.task.get());
                live.leads.remove(&claim.task.get());
            }
        }
        self.bump_version();
        let line = said.trim();
        if !line.is_empty() {
            self.tasks()
                .note(claim.task, Who::Worker, line, false)
                .await?;
        }
        Ok(())
    }

    fn claim_for_start(&self, task: TaskId, unit: &str) -> Result<FencedTaskClaim, WorkerError> {
        let now = self.now();
        self.live()
            .claims
            .supersede_claim(task, unit, now)
            .map_err(|error| match error {
                DurableError::Lease(lease_err) => WorkerError::StaleFence(lease_err),
                other => WorkerError::Refused(other.to_string()),
            })
    }

    fn claim_is_current(&self, claim: &FencedTaskClaim) -> bool {
        let live = self.live();
        live.claims.current_fence(claim.task) == Some(claim.fence)
            && live
                .running
                .get(&claim.task.get())
                .is_some_and(|r| r.claim.fence == claim.fence)
    }

    fn renew_or_detect_superseded(&self, claim: &FencedTaskClaim) -> bool {
        let now = self.now();
        let mut live = self.live();
        if live.claims.current_fence(claim.task) != Some(claim.fence) {
            return false;
        }
        match live.claims.renew(claim, now) {
            Ok(_) | Err(LeaseError::Expired { .. }) => true,
            Err(_) => false,
        }
    }

    /// Current live activity summary for a starting or running worker.
    #[must_use]
    pub fn doing(&self, task: TaskId) -> Option<String> {
        let live = self.live();
        if live.starting.contains(&task.get()) {
            return Some("Starting worker…".to_owned());
        }
        if live.running.contains_key(&task.get()) {
            return live
                .leads
                .get(&task.get())
                .and_then(|lead| lead.doing.clone())
                .or_else(|| Some("Starting worker…".to_owned()));
        }
        None
    }

    /// Takes the task's slot for a start under one lock; returns why it was not reserved when
    /// another worker holds it, the server is closing, or `respect_cap` hits `max_working`.
    fn reserve_slot(&self, task: TaskId, respect_cap: bool) -> ReserveOutcome {
        let mut live = self.live();
        if live.closed {
            return ReserveOutcome::Closed;
        }
        if live.running.contains_key(&task.get()) || live.starting.contains(&task.get()) {
            return ReserveOutcome::AlreadyRunning;
        }
        let active = live.running.len() + live.starting.len();
        if respect_cap
            && let Some(max) = self.inner.parts.max_working
            && active >= max
        {
            return ReserveOutcome::AtCapacity { active, max };
        }
        live.starting.insert(task.get());
        ReserveOutcome::Reserved(Slot {
            workers: self.clone(),
            task: task.get(),
            held: true,
        })
    }

    /// The ids of `tasks` a worker may start on: the owner's and enabled agents'; never a
    /// disabled agent's or no one's.
    async fn startable(&self, tasks: impl Iterator<Item = &Task>) -> Result<HashSet<i64>, DbError> {
        let mut startable = HashSet::new();
        for t in tasks {
            let may = match self.guard().task_owner(t.id).await? {
                TaskOwner::Owner => true,
                TaskOwner::Agent(agent) => agent.enabled,
                TaskOwner::Orphaned => false,
            };
            if may {
                startable.insert(t.id.get());
            }
        }
        Ok(startable)
    }

    /// Tells the assistant about `task`: in Main for the owner's task; in its agent's room for a
    /// configured agent's (`agent_text`, the line that agent reads), never in Main, so nothing
    /// its worker wrote reaches the owner's session; nobody for a task no one owns.
    async fn tell(
        &self,
        task: TaskId,
        kind: &str,
        text: String,
        agent_text: impl FnOnce() -> String,
        key: Option<String>,
    ) -> Result<(), DbError> {
        let (room, text) = match self.guard().task_owner(task).await? {
            TaskOwner::Owner => (RoomId::MAIN, text),
            TaskOwner::Agent(agent) => (agent.dm_room_id.unwrap_or(RoomId::MAIN), agent_text()),
            TaskOwner::Orphaned => {
                tracing::info!(task = %task.key(), "a task no one owns: nobody is told");
                return Ok(());
            }
        };
        let mut event = NewEvent::new(room, kind, text);
        event.key = key;
        self.inner.events.add(event, self.now()).await?;
        Ok(())
    }

    /// The task's history as a fresh brief carries it: its newest lines within
    /// [`HISTORY_BYTES`], each line at most 2,000 characters.
    async fn history(&self, task: TaskId) -> Result<String, WorkerError> {
        let lines: Vec<String> = self
            .tasks()
            .history_of(task)
            .await?
            .into_iter()
            .map(|h| {
                format!(
                    "- {} {}: {}",
                    crate::convert::timestamp_to_api(h.at).as_str(),
                    h.who.as_str(),
                    h.text.chars().take(2000).collect::<String>()
                )
            })
            .collect();
        let mut kept = Vec::new();
        let mut bytes = 0;
        for (i, line) in lines.iter().enumerate().rev() {
            bytes += line.len() + 1;
            if bytes > HISTORY_BYTES {
                kept.push(format!("- ({} older lines left out)", i + 1));
                break;
            }
            kept.push(line.clone());
        }
        kept.reverse();
        Ok(kept.join("\n"))
    }

    /// A worker's brief: the task, its history and how a worker works; or, resumed, what it
    /// carries on with.
    async fn brief(
        &self,
        t: &Task,
        resume_with: Option<&str>,
        resume: bool,
        owner_tools: bool,
    ) -> Result<String, WorkerError> {
        let key = t.key();
        let plans = self.tasks().keeps_plans();
        if resume && let Some(with) = resume_with {
            let lead = if t.ultra {
                " You're still the lead of its ultra run (the plan, the gate and the caps as before)."
            } else {
                ""
            };
            let plan = if plans {
                " Keep its plan true with plan_step."
            } else {
                ""
            };
            return Ok(format!(
                "{with}\n\nCarry on with {key}. Report with task_note, finish with task_done or task_ask.{plan}{lead}"
            ));
        }
        let folder = self.folder(t.id);
        let body = t
            .body
            .as_deref()
            .map_or(String::new(), |b| format!("Brief: {b}\n"));
        let with = resume_with.map_or(String::new(), |w| format!("{w}\n"));
        let project = t
            .project
            .as_deref()
            .map_or(String::new(), |p| format!("Project: {p}\n"));
        let history = self.history(t.id).await?;
        let thread_room = match self.inner.threads.get() {
            Some(rt) => rt.rooms.of_task(t.id).await?.map(|r| r.id),
            None => None,
        };
        let node_context = match (thread_room, self.inner.nodes.get()) {
            (Some(room), Some(nodes)) => {
                let ctx = nodes
                    .assemble_start_context(room, opensecond_core::tree::Budget::default())
                    .await?;
                if ctx.text.trim().is_empty() {
                    String::new()
                } else {
                    format!("\nNode context:\n{}\n", ctx.text)
                }
            }
            _ => String::new(),
        };
        let card_rule = if thread_room.is_some() {
            "\n- Keep this Thread's node card current with card_set on key decisions, \
             interfaces, and before finishing with thread_update or thread_ask."
        } else {
            ""
        };
        let plan = if plans {
            format!("\n{}", crate::services::tasks::WORKER_RULE)
        } else {
            String::new()
        };
        let browser_mac = if owner_tools {
            "\n- You have full browser (browser_*, chrome_pair) and Mac (mac_*) tools \
             automatically scoped to your Thread (omit task_id or pass your own). For logins, \
             passwords, 2FA codes, or CAPTCHAs call browser_handoff and stop: you resume \
             automatically when the owner hands the browser back. Final steps (submit, send, pay, \
             delete) go through the owner's Go ahead gate automatically."
        } else {
            ""
        };
        let ultra = if t.ultra {
            let (parallel, budget) = self.caps(t.id).await?;
            opensecond_core::ultra::lead_brief(&self.inner.parts.limits, parallel, budget)
        } else {
            String::new()
        };
        let handle = thread_room.map_or_else(|| key.clone(), |r| format!("thread-{}", r.get()));
        Ok(format!(
            "You are one of the owner's assistant's workers: you own exactly one Thread and work on it alone.

Thread: {title} ({handle})
{body}{with}{project}{node_context}
History so far:
{history}

How you work:
- Do the work now: research, reading the repositories and docs, analysis, drafts, code on a new branch (a git worktree under {folder} if you change code). Your scratch folder is {folder}.
- After each meaningful step, call thread_reply with one plain line the owner can read.{plan}{card_rule}{browser_mac}
- The owner's request is their go: do the work end to end, never stop to ask \"should I go ahead?\". Payments, passwords, codes and account security ask on the step, by themselves. Only these are never yours to do without them: messages as the owner (Slack, WhatsApp, email, PR comments), public posts, pushing to main or merging, and deleting their data outside the job. When you need one, prepare it completely (the branch, the exact text) and call thread_ask with the exact question and short options, then stop.
- A message the owner will send to a person is plain text in their voice, no markdown. Put it in thread_ask's draft, with the chat it goes to and a \"Send it\" option: their tap then sends that exact draft there as them.
- Anything you start that keeps running after you (a long render, a server): run it detached and call thread_update with detached_unit right away, so the owner sees it running and the assistant hears when it ends.
- A scan, review or audit files every finding it reports with thread_update's findings field, so none drops between your report and the fix.
- Finish with thread_update (status \"done\" and summary) when nothing is needed from the owner, or thread_ask when it is. Plain words for a phone.
- thread_ask's action is the line the owner's app shows in bold: what they should do. Ask only when they really have to act or decide: never for an OK on work the Thread already asks for. The server checks each ask against their words first: one their request or their messages already cover comes back \"Not asked: covered, do it\" with their quote; then do it.{ultra}",
            title = t.title,
            folder = folder.display(),
        ))
    }

    /// An ultra task's sub-agents at a time and spending cap.
    pub(crate) async fn caps(&self, task: TaskId) -> Result<(u32, f64), DbError> {
        let limits = self.inner.parts.limits;
        let (parallel, budget) = self.inner.db.ultra_caps(task).await?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a token cap stays far below 2^52"
        )]
        let budget = budget.map_or(limits.budget, |b| b as f64);
        Ok((
            parallel
                .and_then(|p| u32::try_from(p).ok())
                .unwrap_or(limits.parallel),
            budget,
        ))
    }

    async fn thread_target(&self, id: TaskId) -> Result<Option<(RoomId, ResolvedTarget)>, DbError> {
        let Some(rt) = self.inner.threads.get() else {
            return Ok(None);
        };
        let Some(room) = rt.rooms.of_task(id).await? else {
            return Ok(None);
        };
        let resolved = rt.targets.resolve_for(room.id).await?;
        Ok(Some((room.id, resolved)))
    }

    async fn mirror_answer(
        &self,
        thread_room: Option<RoomId>,
        actor_agent_id: &opensecond_core::agents::AgentId,
        answer: &str,
        trace: Option<RecordedTrace>,
    ) {
        let (Some(room), Some(rt)) = (thread_room, self.inner.threads.get()) else {
            return;
        };
        let masked = mask_secrets(answer, &[], None);
        let text = masked.trim();
        let files = rt.talk.take_outbox(room);
        if text.is_empty() && files.is_empty() {
            return;
        }
        let ids: Vec<FileId> = files.iter().map(|f| f.file.id).collect();
        match rt
            .messages
            .append_attributed_with_files(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: text.to_owned(),
                    reply_to: None,
                },
                &ids,
                Some(actor_agent_id),
                0,
                None,
                self.now(),
            )
            .await
        {
            Ok(msg) => {
                if let Some(trace) = trace
                    && let Err(error) =
                        crate::services::traces::keep(&rt.traces, msg.id, trace).await
                {
                    tracing::warn!(%room, %error, "worker thread trace could not be saved");
                }
            }
            Err(error) => {
                tracing::warn!(%room, %error, "worker reply could not be written to thread");
            }
        }
    }

    async fn record_started(
        &self,
        t: &Task,
        unit: &str,
        session: Option<String>,
        asked: &str,
        note_line: &str,
    ) -> Result<(), WorkerError> {
        let id = t.id;
        let change = TaskChange {
            status: Some(Status::Working),
            action: Some(None),
            decide_by: Some(None),
            ..TaskChange::default()
        };
        self.tasks()
            .update(id, change, Who::Assistant, None)
            .await?;
        self.tasks().worker_started(id, unit, asked).await?;
        self.inner
            .store
            .set_worker(id, Some(unit.to_owned()), session)
            .await
            .map_err(|error| WorkerError::Refused(error.to_string()))?;
        self.tasks()
            .note(id, Who::Assistant, note_line, false)
            .await?;
        self.inner
            .parts
            .activity
            .note(format!("Working on {}: {}", t.key(), t.title))
            .await?;
        Ok(())
    }

    fn resume_note(resume_with: Option<&str>) -> &'static str {
        match resume_with {
            None => "A worker started on it",
            Some(with) if with.starts_with("The owner handed") => {
                "Picked up again after the owner handed the browser back"
            }
            Some(with) if with.starts_with("The person") || with.starts_with("The owner") => {
                "Picked up again with the owner's answer"
            }
            Some(_) => "Picked up again with its new brief",
        }
    }

    /// Starts (or resumes) the worker on a task: with `resume_with` (the owner's answer, a
    /// new brief), the same session carries on with it.
    ///
    /// # Errors
    ///
    /// [`WorkerError::Refused`] when the task can't have a worker (tracked work, a runner
    /// session holds it, no brief, pinned hut offline, no CLI here, it couldn't start).
    pub async fn start(&self, id: TaskId, resume_with: Option<String>) -> Result<(), WorkerError> {
        self.start_inner(id, resume_with, false).await
    }

    /// Starts the worker on a task now, enforcing `max_working` concurrency limits when set,
    /// with the message queued for it (the owner's answer), when one is: taken now, put back if
    /// the start fails, so the task never runs once without it and then again with it.
    ///
    /// # Errors
    ///
    /// [`WorkerError::Refused`] when the task cannot start or worker slots are at capacity.
    pub async fn start_capped(&self, id: TaskId) -> Result<(), WorkerError> {
        self.start_queued(id, true).await
    }

    /// Starts the worker on `id` with its queued message, taken now, when it has one: a start
    /// that left it queued would run the task once without it (the owner's answer, a new
    /// brief) and then again with it. A start that fails puts the message back. A task whose
    /// worker runs keeps its message for that worker's end.
    async fn start_queued(&self, id: TaskId, respect_cap: bool) -> Result<(), WorkerError> {
        if self.is_running(id) {
            return self.start_inner(id, None, respect_cap).await;
        }
        let next = self.inner.db.take_next(id).await?;
        match self.start_inner(id, next.clone(), respect_cap).await {
            Ok(()) => Ok(()),
            Err(error) => {
                if let Some(next) = next {
                    self.inner
                        .store
                        .queue_next(id, &next, false, self.now())
                        .await?;
                }
                Err(error)
            }
        }
    }

    async fn start_inner(
        &self,
        id: TaskId,
        resume_with: Option<String>,
        respect_cap: bool,
    ) -> Result<(), WorkerError> {
        let t = self.task(id).await?;
        if t.tracked {
            return Err(WorkerError::Refused(format!(
                "{} is tracked work (done elsewhere), not a worker's job",
                t.key()
            )));
        }
        // One task, one live session (ADR 0044): a runner session linked to the task holds it,
        // so neither `task_work` nor an answer's resume starts a second engine on it.
        if !opensecond_core::execution::worker_may_take(t.tracked, self.session_owns(id).await?) {
            return Err(WorkerError::Refused(format!(
                "{} is worked by a runner session: send to that session instead",
                t.key()
            )));
        }
        if t.body.as_deref().is_none_or(|b| b.trim().is_empty()) {
            return Err(WorkerError::Refused(format!(
                "{} has no brief: give it a body first",
                t.key()
            )));
        }
        let target = self.thread_target(id).await?;
        let res = match target {
            Some((
                thread_room,
                ResolvedTarget::Hut {
                    pinned,
                    hut_label,
                    online,
                    ..
                },
            )) => {
                if !online {
                    return Err(WorkerError::Refused(format!("hut {hut_label} is offline")));
                }
                self.start_on_hut(
                    &t,
                    resume_with,
                    thread_room,
                    &pinned.machine,
                    &pinned.cwd,
                    pinned.worktree,
                    &hut_label,
                    respect_cap,
                )
                .await
            }
            Some((thread_room, ResolvedTarget::Server)) => {
                self.start_local(&t, resume_with, Some(thread_room), respect_cap)
                    .await
            }
            None => self.start_local(&t, resume_with, None, respect_cap).await,
        };
        if res.is_err() {
            // Ensure any transient "Starting worker…" state emitted at reservation is cleared
            // now that `Slot::drop` released the starting reservation.
            self.tasks().emit_task_live_snapshot(id).await;
        }
        res
    }

    fn emit_starting(&self, id: TaskId) {
        self.tasks().emit_task_live(
            id,
            TaskStatus::Working,
            LiveState::Running,
            Some("Starting worker…".to_owned()),
            None,
            None,
        );
    }

    async fn ensure_hut_task_owner(&self, t: &Task) -> Result<bool, WorkerError> {
        match self.guard().task_owner(t.id).await? {
            TaskOwner::Agent(agent) if !agent.enabled => Err(WorkerError::Refused(format!(
                "{}'s agent is disabled: its tasks take no worker",
                t.key()
            ))),
            TaskOwner::Owner => Ok(true),
            TaskOwner::Agent(_) => Ok(false),
            TaskOwner::Orphaned => Err(WorkerError::Refused(format!(
                "{}'s agent is gone: the task is no one's",
                t.key()
            ))),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "pinned hut machine, cwd, worktree, thread room, and capacity flag"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "starts fenced hut worker with DB fence bump, attribution, and scoped token"
    )]
    async fn start_on_hut(
        &self,
        t: &Task,
        resume_with: Option<String>,
        thread_room: RoomId,
        machine: &str,
        cwd: &str,
        worktree: bool,
        hut_label: &str,
        respect_cap: bool,
    ) -> Result<(), WorkerError> {
        let Some(rt) = self.inner.threads.get().cloned() else {
            return Err(WorkerError::Refused(
                "task thread runtime is not configured".to_owned(),
            ));
        };
        let id = t.id;
        let owner_tools = self.ensure_hut_task_owner(t).await?;
        let slot = match self.reserve_slot(id, respect_cap) {
            ReserveOutcome::Reserved(slot) => slot,
            ReserveOutcome::AlreadyRunning | ReserveOutcome::Closed => return Ok(()),
            ReserveOutcome::AtCapacity { active, max } => {
                return Err(WorkerError::Refused(format!(
                    "Queued behind {active}/{max} active worker slots. It will start automatically when a slot opens."
                )));
            }
        };
        self.emit_starting(id);
        let resume_with = resume_with.filter(|r| !r.trim().is_empty());
        let existing_session = if resume_with.is_some() {
            t.session
                .as_deref()
                .and_then(hut_session)
                .filter(|(m, _)| *m == machine)
                .map(|(_, sid)| sid.to_owned())
        } else {
            None
        };
        let (model, account) = self
            .resolve_hut_model_and_account(&rt, t, thread_room, machine)
            .await?;
        let brief = self
            .brief(
                t,
                resume_with.as_deref(),
                existing_session.is_some(),
                owner_tools,
            )
            .await?;
        let system = self
            .tasks()
            .keeps_plans()
            .then(|| crate::services::tasks::WORKER_RULE.to_owned());
        let ms = self.now().as_millisecond();
        let unit = format!("hut-worker-{}-{ms}", id.get());
        let kept_session = existing_session
            .as_deref()
            .map(|sid| format!("hut:{machine}:{sid}"));
        let asked = resume_with
            .clone()
            .or_else(|| t.body.clone())
            .unwrap_or_else(|| t.title.clone());
        let note_line = format!(
            "{}, on {hut_label}",
            Self::resume_note(resume_with.as_deref())
        );
        self.record_started(t, &unit, kept_session.clone(), &asked, &note_line)
            .await?;
        let db_fence = self
            .inner
            .store
            .bump_fence_token_for_task(id)
            .await?
            .map_or(1, |(_, f)| f);
        let claim = self
            .live()
            .claims
            .supersede_claim_with_fence(id, &unit, db_fence, self.now())
            .map_err(|error| WorkerError::Refused(error.to_string()))?;
        let stop = CancellationToken::new();
        slot.run(Running {
            stop: stop.clone(),
            unit: unit.clone(),
            session: kept_session,
            started: self.now(),
            account: account.clone(),
            claim: claim.clone(),
        });
        self.emit_starting(id);
        let actor_agent_id = match self.guard().task_owner(id).await? {
            TaskOwner::Agent(a) => a.id,
            TaskOwner::Owner => opensecond_core::agents::AgentId::MAIN,
            TaskOwner::Orphaned => {
                return Err(WorkerError::Refused(
                    "orphaned task cannot run a hut worker".to_owned(),
                ));
            }
        };
        let me = self.clone();
        let machine = machine.to_owned();
        let cwd = cwd.to_owned();
        tokio::spawn(async move {
            me.run_hut_turn(
                rt,
                id,
                unit,
                claim,
                HutWorkerTurn {
                    room: thread_room,
                    task_id: id,
                    actor_agent_id,
                    fence_token: db_fence,
                    machine,
                    cwd,
                    worktree,
                    prompt: brief,
                    system,
                    model,
                    account,
                    existing_session,
                    stop,
                },
            )
            .await;
        });
        Ok(())
    }

    async fn resolve_hut_model_and_account(
        &self,
        rt: &ThreadRuntime,
        t: &Task,
        thread_room: RoomId,
        machine: &str,
    ) -> Result<(Option<String>, Option<String>), WorkerError> {
        let has_explicit_model = t
            .model
            .as_deref()
            .map(str::trim)
            .is_some_and(|m| !m.is_empty());
        if !has_explicit_model && let Some(compute) = self.inner.compute.get() {
            let owner_agent = compute.task_agent(t).await.map_err(|err| match err {
                ComputeError::Database(db) => WorkerError::Db(db),
                other => WorkerError::Refused(other.to_string()),
            })?;
            match compute
                .resolve_agent_work(&owner_agent, t.room, machine)
                .await
            {
                Ok(crate::services::compute::roles::WorkResolution::Target(work)) => {
                    let account = work.account();
                    return Ok((Some(work.target.model), account));
                }
                Ok(crate::services::compute::roles::WorkResolution::LockedDriver { driver }) => {
                    if driver == ComputeDriverKind::Acp
                        && !self.inner.parts.runners.runs_acp(machine).await
                    {
                        return Err(WorkerError::Refused(format!(
                            "Agent `{owner_agent}` is locked to provider `acp`, which is not available on `{machine}`."
                        )));
                    }
                }
                Ok(crate::services::compute::roles::WorkResolution::PolicyDefault) => {}
                Err(ComputeError::Database(db)) => return Err(WorkerError::Db(db)),
                Err(other) => return Err(WorkerError::Refused(other.to_string())),
            }
        }
        let (model, on_acp) = match t.model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            Some(m) => {
                // The hut's own ACP agent's models count, beside the server's.
                let mut acp_models = self.inner.parts.runners.engines(machine).acp_models;
                if let Some(acp) = self.inner.parts.acp.as_ref() {
                    acp_models.extend(acp.config.models.iter().cloned());
                }
                let is_acp = crate::services::providers::runs_on_acp(m, &acp_models);
                (Some(m.to_owned()), is_acp)
            }
            None => match rt.models.of(thread_room).await? {
                Some((choice, _)) => (
                    Some(choice.model).filter(|m| !m.trim().is_empty()),
                    choice.provider == crate::services::ember_model::Provider::Gemini,
                ),
                None => (None, false),
            },
        };
        let account = if on_acp {
            None
        } else {
            let pick_acc = rt
                .models
                .of(thread_room)
                .await?
                .and_then(|(c, _)| c.account);
            match pick_acc {
                Some(acc) => Some(acc),
                None => self.compute_fallback_account(t).await,
            }
        };
        Ok((model, account))
    }

    async fn compute_fallback_account(&self, t: &Task) -> Option<String> {
        let compute = self.inner.compute.get()?;
        let profile = infer_worker_profile(&t.title, t.body.as_deref(), t.ultra);
        let ask = WorkerComputeAsk {
            task: t,
            profile,
            swarm_demand: None,
            swarm_caps: self.inner.parts.limits.to_swarm_caps(),
            fence_token: None,
            exclude_targets: Vec::new(),
            work: None,
        };
        match compute.resolve_task_worker(ask).await {
            Ok(Some(resolved))
                if !matches!(resolved.decision.selected.driver, ComputeDriverKind::Acp) =>
            {
                Some(resolved.decision.selected.instance_id)
            }
            _ => None,
        }
    }

    async fn ultra_swarm_demand(&self, t: &Task) -> Result<Option<SwarmDemand>, DbError> {
        if !t.ultra {
            return Ok(None);
        }
        let caps = self.inner.parts.limits.to_swarm_caps();
        let existing = self.run_of(t.id).await?;
        let demand = match existing.and_then(|r| r.plan) {
            Some(plan) => {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "plan token estimate fits cleanly in u64"
                )]
                let tokens = if plan.tokens.is_finite() && plan.tokens > 0.0 {
                    plan.tokens.round() as u64
                } else {
                    caps.max_run_tokens
                };
                SwarmDemand {
                    decomposable: true,
                    ultra_requested: true,
                    estimated_parts: u32::try_from(plan.parts.len()).unwrap_or(u32::MAX).max(1),
                    estimated_tokens: tokens,
                    requires_heterogeneous_profiles: false,
                }
            }
            None => SwarmDemand {
                decomposable: true,
                ultra_requested: true,
                estimated_parts: 2,
                estimated_tokens: caps.max_run_tokens,
                requires_heterogeneous_profiles: false,
            },
        };
        Ok(Some(demand))
    }

    async fn run_hut_turn(
        &self,
        rt: ThreadRuntime,
        id: TaskId,
        unit: String,
        claim: FencedTaskClaim,
        turn: HutWorkerTurn,
    ) {
        let room = turn.room;
        let machine = turn.machine.clone();
        let actor_agent_id = turn.actor_agent_id.clone();
        let (said, cancelled) = match rt.huts.run_worker_turn(turn).await {
            Ok(res) => {
                if self.claim_is_current(&claim) {
                    let full_session = format!("hut:{machine}:{}", res.session_id);
                    if let Err(error) = self
                        .inner
                        .store
                        .set_worker(id, Some(unit.clone()), Some(full_session))
                        .await
                    {
                        tracing::warn!(%error, "hut worker session id wasn't kept");
                    }
                    if !res.cancelled {
                        self.mirror_answer(Some(room), &actor_agent_id, &res.answer, res.trace)
                            .await;
                    }
                }
                (res.answer, res.cancelled)
            }
            Err(err) => {
                rt.live.set(room, None);
                (err, false)
            }
        };
        if let Err(error) = self.ended_with(id, &unit, &claim, &said, cancelled).await {
            tracing::warn!(%error, task = id.get(), "the hut worker's end wasn't wrapped up");
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one rule, kept whole to read in one go"
    )]
    async fn start_local(
        &self,
        t: &Task,
        resume_with: Option<String>,
        thread_room: Option<RoomId>,
        respect_cap: bool,
    ) -> Result<(), WorkerError> {
        let id = t.id;
        let Some(runtime) = self.inner.parts.runtime.clone() else {
            return Err(WorkerError::Refused(
                "this server runs no workers".to_owned(),
            ));
        };
        let agent = match self.guard().task_owner(id).await? {
            TaskOwner::Owner => None,
            TaskOwner::Agent(agent) if agent.enabled => Some(AgentWorker {
                shell: agent.worker_shell,
            }),
            TaskOwner::Agent(_) => {
                return Err(WorkerError::Refused(format!(
                    "{}'s agent is disabled: its tasks take no worker",
                    t.key()
                )));
            }
            TaskOwner::Orphaned => {
                return Err(WorkerError::Refused(format!(
                    "{}'s agent is gone: the task is no one's",
                    t.key()
                )));
            }
        };
        let models = self.inner.threads.get().map(|rt| &rt.models);
        let swarm_demand = self.ultra_swarm_demand(t).await?;
        let has_explicit_model = t
            .model
            .as_deref()
            .map(str::trim)
            .is_some_and(|m| !m.is_empty());
        let resolved_worker = if let Some(compute) = self.inner.compute.get() {
            let work = if has_explicit_model {
                None
            } else {
                let owner_agent = compute.task_agent(t).await.map_err(|err| match err {
                    ComputeError::Database(db) => WorkerError::Db(db),
                    other => WorkerError::Refused(other.to_string()),
                })?;
                let res = compute
                    .resolve_agent_work(
                        &owner_agent,
                        t.room,
                        crate::services::providers::SERVER_DEVICE,
                    )
                    .await
                    .map_err(|err| match err {
                        ComputeError::Database(db) => WorkerError::Db(db),
                        other => WorkerError::Refused(other.to_string()),
                    })?;
                if (agent.is_some() || t.ultra)
                    && let crate::services::compute::roles::WorkResolution::Target(ref target) = res
                    && target.strict_provider
                    && target.target.driver == ComputeDriverKind::Acp
                {
                    return Err(WorkerError::Refused(format!(
                        "Agent `{owner_agent}` is locked to provider `acp`, which cannot run this task worker."
                    )));
                }
                Some(res)
            };
            let ask = WorkerComputeAsk {
                task: t,
                profile: infer_worker_profile(&t.title, t.body.as_deref(), t.ultra),
                swarm_demand: swarm_demand.clone(),
                swarm_caps: self.inner.parts.limits.to_swarm_caps(),
                fence_token: None,
                exclude_targets: Vec::new(),
                work,
            };
            match compute.resolve_task_worker(ask).await {
                Ok(rw) => rw,
                Err(ComputeError::Database(db_err)) => return Err(WorkerError::Db(db_err)),
                Err(other) => return Err(WorkerError::Refused(other.to_string())),
            }
        } else {
            None
        };
        let selected_target = (!has_explicit_model)
            .then(|| {
                resolved_worker
                    .as_ref()
                    .map(|rw| rw.decision.selected.clone())
            })
            .flatten();
        let wanted = self.wanted_for(t, thread_room, models).await?;
        let route = route_for_target(
            selected_target.as_ref(),
            wanted,
            self.inner.parts.acp.as_ref(),
            agent,
            t.ultra,
        )?;
        let swarm_budget = resolved_worker
            .as_ref()
            .and_then(|rw| rw.swarm_budget.clone());
        let swarm_decision = resolved_worker
            .as_ref()
            .and_then(|rw| rw.decision.swarm.clone());
        let swarm_reason = resolved_worker
            .as_ref()
            .and_then(|rw| rw.swarm_reason.clone());
        let resolved_policy = resolved_worker.as_ref().map(|rw| rw.policy.clone());
        let handoff_target = resolved_worker.map(|rw| rw.decision.selected);
        // Read before anything is reserved or begun: a failure here changes nothing. A worker
        // on the ACP agent runs on none of the CLI's providers or accounts.
        let provider = match route {
            Route::Cli { .. } => runtime.config.session_provider().await?,
            Route::Acp { .. } => None,
        };
        let persisted_mode = if agent.is_none() {
            crate::services::agent_permissions::saved_mode(&self.inner.parts.db.settings()).await?
        } else {
            opensecond_api::agent_permissions::AgentPermissionMode::Full
        };
        let slot = match self.reserve_slot(id, respect_cap) {
            ReserveOutcome::Reserved(slot) => slot,
            ReserveOutcome::AlreadyRunning | ReserveOutcome::Closed => return Ok(()),
            ReserveOutcome::AtCapacity { active, max } => {
                return Err(WorkerError::Refused(format!(
                    "Queued behind {active}/{max} active worker slots. It will start automatically when a slot opens."
                )));
            }
        };
        self.emit_starting(id);
        let resume_with = resume_with.filter(|r| !r.trim().is_empty());
        let resume =
            resume_with.is_some() && t.session.as_deref().is_some_and(|s| route.resumes(s));
        let mut brief = self
            .brief(t, resume_with.as_deref(), resume, agent.is_none())
            .await?;
        if !resume
            && let (Some(sw_decision), Some(budget)) =
                (swarm_decision.as_ref(), swarm_budget.as_ref())
        {
            brief.push_str("\n\n");
            brief.push_str(&render_swarm_budget_block(sw_decision, budget));
        }
        let ms = self.now().as_millisecond();
        let unit = format!("worker-{}-{ms}", id.get());
        let db_fence = self
            .inner
            .store
            .bump_fence_token_for_task(id)
            .await?
            .map_or(1, |(_, f)| f);
        let actor_agent_id = match self.guard().task_owner(id).await? {
            TaskOwner::Agent(a) => a.id,
            TaskOwner::Owner => opensecond_core::agents::AgentId::MAIN,
            TaskOwner::Orphaned => {
                return Err(WorkerError::Refused(
                    "orphaned task cannot start a worker".to_owned(),
                ));
            }
        };
        let scope_id = thread_room.unwrap_or(RoomId::MAIN);
        let space_id = match self.inner.store.space_of_room(scope_id).await? {
            Some(s) => s,
            None => opensecond_core::SpaceId::PERSONAL,
        };
        let worker_identity = opensecond_core::execution::ExecutionIdentity {
            actor_agent_id: actor_agent_id.clone(),
            space_id,
            scope_id,
            thread_id: thread_room,
            run_id: None,
            session_id: Some(unit.clone()),
            runtime_kind: opensecond_core::execution::RuntimeKind::GuardedWorker,
            policy: opensecond_core::execution::ExecutionPolicy::Guarded,
            lane: opensecond_core::execution::ExecutionLaneKey::ThreadWork {
                thread_id: scope_id,
                agent_id: actor_agent_id.clone(),
            },
            fence_token: db_fence,
            delegation: None,
        };
        let token = self
            .inner
            .parts
            .tokens
            .issue_in_memory(
                worker_identity,
                opensecond_core::execution::EndpointKind::Worker,
                Some(id),
                None,
            )
            .map_err(|error| WorkerError::Refused(error.to_string()))?;
        // The owner's commands a worker may not run without their OK. Not on an agent's task:
        // no OK of the owner's ever covers one, and its gate decides every shell command by
        // the agent's policy and exemptions, so a step its approver approved (or no approver
        // needs) runs.
        let deny_outward = agent.is_none() && self.guard().covered_by(id).await?.is_none();
        let folder = self.folder(id);
        if let Err(error) = tokio::fs::create_dir_all(&folder).await {
            return Err(WorkerError::Refused(format!(
                "its folder couldn't be made: {error}"
            )));
        }
        let file = folder.join(format!("turn-{ms}.json"));
        let session = if resume { t.session.clone() } else { None };
        let launch_route = match &route {
            Route::Cli { model, account } => {
                let mut resolved_account = account.clone();
                if resolved_account.is_none()
                    && let Some(room) = thread_room
                    && let Some(rt) = self.inner.threads.get()
                {
                    resolved_account = rt.models.of(room).await?.and_then(|(c, _)| c.account);
                }
                if resolved_account.is_none()
                    && let Some(target) = handoff_target.as_ref()
                    && !matches!(target.driver, ComputeDriverKind::Acp)
                {
                    resolved_account = Some(target.instance_id.clone());
                }
                if t.ultra {
                    self.begin_run(id, session.clone(), resolved_account.clone(), resume)
                        .await?;
                    if swarm_budget.is_some() {
                        self.set_run_swarm_budget(id, swarm_budget.clone(), swarm_reason.clone())
                            .await?;
                    }
                }
                Route::Cli {
                    model: model.clone(),
                    account: resolved_account,
                }
            }
            Route::Acp { model } => Route::Acp {
                model: model.clone(),
            },
        };
        let claim = self
            .live()
            .claims
            .supersede_claim_with_fence(id, &unit, db_fence, self.now())
            .map_err(|error| WorkerError::Refused(error.to_string()))?;
        let spawn_ask = SpawnRunAsk {
            task_id: id,
            route: &launch_route,
            brief: &brief,
            session: session.clone(),
            folder: &folder,
            ultra: t.ultra,
            deny_outward,
            agent,
            fence_token: claim.fence.get().to_string(),
            swarm_budget: swarm_budget.clone(),
            persisted_mode: &persisted_mode,
            runtime: Some(&runtime),
            provider: provider.as_ref(),
            acp: self.inner.parts.acp.as_ref(),
            token: token.as_str(),
        };
        let (cli, kept_account) = match self.spawn_worker_run(&spawn_ask) {
            Ok(spawned) => spawned,
            Err(error) => {
                let release_res = self.live().claims.release(&claim, self.now());
                drop(release_res);
                return Err(error);
            }
        };
        let asked = resume_with
            .clone()
            .or_else(|| t.body.clone())
            .unwrap_or_else(|| t.title.clone());
        let line = Self::resume_note(resume_with.as_deref());
        let line = match &launch_route {
            Route::Acp { model } => format!(
                "{line}, on {}",
                model.as_deref().map_or_else(
                    || "the ACP agent".to_owned(),
                    crate::services::ember_model::label_of
                )
            ),
            Route::Cli { .. } => line.to_owned(),
        };
        if let Err(error) = self
            .record_started(t, &unit, session.clone(), &asked, &line)
            .await
        {
            let release_res = self.live().claims.release(&claim, self.now());
            drop(release_res);
            cli.close().await;
            return Err(error);
        }
        if let Err(error) = self
            .inner
            .db
            .set_turn_file(id, Some(&file.display().to_string()))
            .await
        {
            let release_res = self.live().claims.release(&claim, self.now());
            drop(release_res);
            cli.close().await;
            return Err(WorkerError::Db(error));
        }
        if let (Some(compute), Some(target)) = (self.inner.compute.get(), handoff_target.as_ref()) {
            compute.acquire_session(&target.device, &target.instance_id);
        }
        let stop = CancellationToken::new();
        slot.run(Running {
            stop: stop.clone(),
            unit: unit.clone(),
            session,
            started: self.now(),
            account: kept_account,
            claim: claim.clone(),
        });
        self.emit_starting(id);
        let run_ctx = ActiveRunCtx {
            task: t.clone(),
            agent,
            thread_room,
            folder,
            runtime: Some(runtime),
            provider,
            acp: self.inner.parts.acp.clone(),
            token: token.as_str().to_owned(),
            persisted_mode,
            deny_outward,
            target: handoff_target,
            policy: resolved_policy,
            swarm_demand,
        };
        let me = self.clone();
        tokio::spawn(async move {
            let (said, trace, cancelled, final_unit, final_claim) =
                Box::pin(me.run(run_ctx, cli, file, stop, unit, claim)).await;
            if !cancelled && me.claim_is_current(&final_claim) {
                me.mirror_answer(thread_room, &actor_agent_id, &said, trace)
                    .await;
            }
            if let Err(error) = me
                .ended_with(id, &final_unit, &final_claim, &said, cancelled)
                .await
            {
                tracing::warn!(%error, task = id.get(), "the worker's end wasn't wrapped up");
            }
        });
        Ok(())
    }

    /// Reads a worker's stream until its result (or its stop): each line goes to its turn
    /// file, its session's id is kept, an ultra run's sub-agents are seen, live activity /
    /// trace are streamed to `thread_room` if present, and quota limits trigger seamless
    /// same-family or cross-engine handoffs under monotonic fencing.
    #[expect(
        clippy::too_many_lines,
        reason = "stream loop handles CLI events, trace recording, fenced lease renewals, and compute handoffs"
    )]
    async fn run(
        &self,
        ctx: ActiveRunCtx,
        mut cli: WorkerRun,
        file: PathBuf,
        stop: CancellationToken,
        mut unit: String,
        mut claim: FencedTaskClaim,
    ) -> (String, Option<RecordedTrace>, bool, String, FencedTaskClaim) {
        let id = ctx.task.id;
        let thread_room = ctx.thread_room;
        let mut out = match tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .await
        {
            Ok(out) => Some(out),
            Err(error) => {
                tracing::warn!(%error, "a worker's turn file couldn't be written");
                None
            }
        };
        let sink = thread_room.and_then(|room| {
            self.inner
                .threads
                .get()
                .map(|rt| LiveSink::new(rt.live.clone(), room).with_private(rt.private.clone()))
        });
        let mut activity = sink.as_ref().map(|s| Activity::new(s.clone()));
        let mut current_target = ctx.target.clone();
        let mut session_seen = ctx.task.session.clone();
        let mut failed_targets = Vec::new();
        let mut handoffs = 0_usize;
        let said;
        let mut cancelled = false;

        loop {
            let mut turn_said = String::new();
            let mut last_words = String::new();
            let mut rate_hit: Option<QuotaHit> = None;
            let mut is_error_result = false;
            loop {
                let line = tokio::select! {
                    () = stop.cancelled() => {
                        cancelled = true;
                        break;
                    }
                    line = cli.line() => line,
                };
                let Some(line) = line else { break };
                if !self.renew_or_detect_superseded(&claim) {
                    tracing::warn!(task = id.get(), fence = %claim.fence, "worker lease superseded mid-run; aborting stale stream");
                    cancelled = true;
                    break;
                }
                if let Some(out) = out.as_mut()
                    && let Err(error) = out.write_all(format!("{line}\n").as_bytes()).await
                {
                    tracing::warn!(%error, "a worker's line wasn't kept");
                }
                if let Err(error) = self.scan_line(id, &line).await {
                    tracing::debug!(%error, "a worker's line wasn't read");
                }
                let parsed = Said::read(&line);
                if let Some(act) = activity.as_mut() {
                    crate::services::claude::show(act, &parsed);
                }
                match parsed {
                    Said::Init { session_id, .. } if !session_id.is_empty() => {
                        session_seen = Some(session_id.clone());
                        let held_unit = if self.claim_is_current(&claim) {
                            let mut held = self.live();
                            held.running.get_mut(&id.get()).and_then(|r| {
                                if r.claim.fence == claim.fence {
                                    r.session = Some(session_id.clone());
                                    Some(r.unit.clone())
                                } else {
                                    None
                                }
                            })
                        } else {
                            None
                        };
                        if let Some(held_unit) = held_unit
                            && let Err(error) = self
                                .inner
                                .store
                                .set_worker(id, Some(held_unit), Some(session_id.clone()))
                                .await
                        {
                            tracing::warn!(%error, "a worker's session wasn't kept");
                        }
                        if self.claim_is_current(&claim)
                            && let Err(error) = self.lead_session(id, &session_id).await
                        {
                            tracing::debug!(%error, "an ultra run's session wasn't kept");
                        }
                    }
                    Said::RateLimit {
                        rejected: true,
                        kind,
                        resets_at,
                    } => {
                        rate_hit = Some(QuotaHit {
                            kind: kind.unwrap_or_else(|| "rate_limit".to_owned()),
                            retry_after_ms: None,
                            reset_at_ms: resets_at.map(Timestamp::as_millisecond),
                            message: "rate limit rejected turn".to_owned(),
                        });
                    }
                    Said::Assistant {
                        text, rate_limited, ..
                    } => {
                        if rate_limited && rate_hit.is_none() {
                            rate_hit = Some(QuotaHit {
                                kind: "rate_limit".to_owned(),
                                retry_after_ms: None,
                                reset_at_ms: None,
                                message: "assistant reported rate limit".to_owned(),
                            });
                        }
                        if !text.trim().is_empty() {
                            last_words = text;
                        }
                    }
                    Said::Result { is_error, text, .. } => {
                        is_error_result = is_error;
                        turn_said = text;
                        break;
                    }
                    _ => {}
                }
            }

            if !cancelled && turn_said.trim().is_empty() && !last_words.trim().is_empty() {
                turn_said = last_words;
            }
            cli.close().await;

            let active_driver = current_target.as_ref().map_or(CoreDriverKind::Claude, |t| {
                opensecond_core::compute::compute_to_driver(t.driver)
            });
            if !cancelled
                && handoffs < MAX_HANDOFFS_PER_TURN
                && let Some(hit) = detect_quota_hit(
                    &active_driver,
                    rate_hit.as_ref(),
                    is_error_result,
                    &turn_said,
                )
                && let (Some(from_target), Some(policy)) =
                    (current_target.as_ref(), ctx.policy.as_ref())
            {
                match self
                    .attempt_handoff(
                        &ctx,
                        from_target,
                        policy,
                        &hit,
                        &mut failed_targets,
                        &claim,
                        session_seen.as_deref(),
                    )
                    .await
                {
                    Ok(HandoffOutcome::Continued {
                        cli: next_cli,
                        unit: next_unit,
                        claim: next_claim,
                        target: next_target,
                        session: next_session,
                    }) => {
                        cli = next_cli;
                        unit = next_unit;
                        claim = next_claim;
                        current_target = Some(*next_target);
                        session_seen = next_session;
                        handoffs += 1;
                        continue;
                    }
                    Ok(HandoffOutcome::Exhausted(reason)) => {
                        current_target = None;
                        said = reason;
                        break;
                    }
                    Err(error) => {
                        tracing::warn!(%error, task = id.get(), "worker handoff failed");
                        said = turn_said;
                        break;
                    }
                }
            }
            said = turn_said;
            break;
        }

        if let (Some(compute), Some(target)) = (self.inner.compute.get(), current_target.as_ref()) {
            compute.release_session(&target.device, &target.instance_id);
        }
        if let Some(mut act) = activity {
            act.finish();
        }
        if let (Some(room), Some(rt)) = (thread_room, self.inner.threads.get()) {
            rt.live.set(room, None);
        }
        if let Some(mut out) = out
            && let Err(error) = out.flush().await
        {
            tracing::debug!(%error, "a worker's turn file wasn't flushed");
        }
        let trace = if cancelled {
            None
        } else {
            sink.and_then(|s| s.take_trace())
        };
        (said, trace, cancelled, unit, claim)
    }

    /// A worker ended: verifies its monotonic [`FenceToken`], closes its run, cleans up its
    /// sub-agents, and immediately resumes any queued follow-up message (`next`).
    async fn ended_with(
        &self,
        id: TaskId,
        unit: &str,
        claim: &FencedTaskClaim,
        said: &str,
        cancelled: bool,
    ) -> Result<(), WorkerError> {
        let owns_slot = {
            let now = self.now();
            let mut live = self.live();
            let res = if cancelled {
                live.claims.release(claim, now)
            } else {
                live.claims.complete(claim, said.as_bytes(), now)
            };
            match res {
                Ok(()) => true,
                Err(LeaseError::Expired { .. })
                    if live.claims.current_fence(id) == Some(claim.fence)
                        && live
                            .running
                            .get(&id.get())
                            .is_some_and(|r| r.claim.fence == claim.fence) =>
                {
                    true
                }
                Err(err) => return Err(WorkerError::StaleFence(err)),
            }
        };
        let resume_next = self.wrap_up(id, unit, said, cancelled).await;
        if owns_slot {
            {
                let mut live = self.live();
                if live
                    .running
                    .get(&id.get())
                    .is_some_and(|r| r.claim.fence == claim.fence)
                {
                    live.running.remove(&id.get());
                    live.stopping.remove(&id.get());
                    live.leads.remove(&id.get());
                }
            }
            self.bump_version();
        }
        if owns_slot && let Some(browser) = self.inner.browser.get() {
            browser.release_task(id.get());
        }
        self.tasks().emit_task_live_snapshot(id).await;
        if resume_next? {
            self.resume_next_now(id).await?;
        }
        Ok(())
    }

    /// Plain-English explanation of why open assistant task `t` is not running right now.
    pub async fn idle_reason(&self, t: &Task) -> Option<TaskIdle> {
        if t.owner != Owner::Assistant
            || t.tracked
            || t.finding
            || !matches!(t.status, Status::Todo | Status::Working)
            || self.is_running(t.id)
        {
            return None;
        }
        if self.session_owns(t.id).await.unwrap_or(false) || t.runner.is_some() {
            return None;
        }
        if t.body.as_deref().is_none_or(|b| b.trim().is_empty()) {
            return Some(TaskIdle {
                code: IdleCode::NoBrief,
                message: "Add a short brief so the assistant knows what to do.".to_owned(),
            });
        }
        if self.parked(t, self.now()) {
            let until = t.parked_until.as_deref().unwrap_or("later");
            return Some(TaskIdle {
                code: IdleCode::Parked,
                message: format!("Parked until {until}."),
            });
        }
        if let Ok(owner) = self.guard().task_owner(t.id).await {
            match owner {
                TaskOwner::Agent(agent) if !agent.enabled => {
                    return Some(TaskIdle {
                        code: IdleCode::AgentDisabled,
                        message: "This task's agent is disabled.".to_owned(),
                    });
                }
                TaskOwner::Owner | TaskOwner::Agent(_) => {}
                TaskOwner::Orphaned => {
                    return Some(TaskIdle {
                        code: IdleCode::AgentDisabled,
                        message: "This task's agent is no longer configured.".to_owned(),
                    });
                }
            }
        }
        let target = self.thread_target(t.id).await.ok().flatten();
        if let Some((
            _,
            ResolvedTarget::Hut {
                hut_label, online, ..
            },
        )) = &target
        {
            if !online {
                return Some(TaskIdle {
                    code: IdleCode::HutOffline,
                    message: format!(
                        "Hut {hut_label} is offline. Work will start once it reconnects."
                    ),
                });
            }
        } else if let Some(idle) = self.local_runtime_idle_reason(t).await {
            return Some(idle);
        }
        let busy = {
            let live = self.live();
            let active = live.running.len() + live.starting.len();
            self.inner
                .parts
                .max_working
                .filter(|max| active >= *max)
                .map(|max| (active, max))
        };
        if let Some((active, max)) = busy {
            return Some(TaskIdle {
                code: IdleCode::SlotsBusy,
                message: format!(
                    "Queued behind {active}/{max} active worker slots. It will start automatically when a slot opens."
                ),
            });
        }
        let message = if t.status == Status::Working {
            "Marked working, but no worker is running right now."
        } else {
            "Ready to start — click Start now or wait for the next worker check."
        };
        Some(TaskIdle {
            code: IdleCode::ReadyToStart,
            message: message.to_owned(),
        })
    }

    async fn local_runtime_idle_reason(&self, t: &Task) -> Option<TaskIdle> {
        let Some(runtime) = &self.inner.parts.runtime else {
            return Some(TaskIdle {
                code: IdleCode::NoAgent,
                message: "No agent CLI is configured on this server yet. Open Setup to configure Claude or a model provider.".to_owned(),
            });
        };
        let on_acp = self.on_acp(t).await.unwrap_or(false);
        if on_acp {
            return None;
        }
        let store = runtime.config.provider.as_ref()?;
        let login = match runtime.config.accounts.len() {
            0 => AgentLogin::Saved,
            accounts => AgentLogin::Accounts(accounts),
        };
        let thinks = store.thinks_with(login).await.ok()?;
        match thinks {
            ThinksWith::NoAgent => Some(TaskIdle {
                code: IdleCode::NoAgent,
                message: "No agent CLI is configured on this server yet. Open Setup to configure Claude or a model provider.".to_owned(),
            }),
            ThinksWith::SignedOut => Some(TaskIdle {
                code: IdleCode::ProviderNotReady,
                message: "Claude CLI is signed out. Open Setup to sign in or choose a model provider.".to_owned(),
            }),
            ThinksWith::Unsaved { answered: false } => Some(TaskIdle {
                code: IdleCode::ProviderNotReady,
                message: "No model provider or confirmed Claude sign-in yet. Open Setup to connect Claude or save an API key.".to_owned(),
            }),
            ThinksWith::KeyMissing(provider) => Some(TaskIdle {
                code: IdleCode::ProviderNotReady,
                message: format!(
                    "The saved {} API key is missing. Open Setup to save it again.",
                    provider.name()
                ),
            }),
            ThinksWith::BridgeOff(provider) => Some(TaskIdle {
                code: IdleCode::ProviderNotReady,
                message: format!(
                    "{} requires the provider bridge, which is off on this server. Open Setup to switch providers.",
                    provider.name()
                ),
            }),
            ThinksWith::ModelMissing(provider) => Some(TaskIdle {
                code: IdleCode::ProviderNotReady,
                message: format!(
                    "{} needs a model selected in Setup before workers can start.",
                    provider.name()
                ),
            }),
            ThinksWith::Accounts { .. }
            | ThinksWith::Unsaved { answered: true }
            | ThinksWith::Claude { .. }
            | ThinksWith::Saved { .. } => None,
        }
    }

    /// Tries to start `id` immediately on creation or update without failing callers when slots
    /// are full or the agent/provider isn't ready yet.
    pub async fn kickoff(&self, id: TaskId) -> KickoffOutcome {
        if self.is_running(id) {
            return KickoffOutcome::AlreadyRunning;
        }
        let Ok(t) = self.task(id).await else {
            return KickoffOutcome::Deferred(TaskIdle {
                code: IdleCode::AgentDisabled,
                message: "Task could not be loaded for worker kickoff.".to_owned(),
            });
        };
        if t.owner != Owner::Assistant
            || t.tracked
            || t.finding
            || !matches!(t.status, Status::Todo | Status::Working)
            || t.body.as_deref().is_none_or(|b| b.trim().is_empty())
            || self.parked(&t, self.now())
        {
            return KickoffOutcome::Deferred(self.idle_reason(&t).await.unwrap_or_else(|| {
                TaskIdle {
                    code: IdleCode::NoBrief,
                    message: "Add a short brief so the assistant knows what to do.".to_owned(),
                }
            }));
        }
        if self.session_owns(id).await.unwrap_or(false) {
            return KickoffOutcome::AlreadyRunning;
        }
        if self
            .startable(std::iter::once(&t))
            .await
            .is_ok_and(|set| !set.contains(&id.get()))
        {
            return KickoffOutcome::Deferred(self.idle_reason(&t).await.unwrap_or_else(|| {
                TaskIdle {
                    code: IdleCode::AgentDisabled,
                    message: "This task's agent is disabled or missing.".to_owned(),
                }
            }));
        }
        let thinks = self.may_start().await.unwrap_or(false);
        if !self.can_run_task(&t, thinks).await.unwrap_or(false) {
            return KickoffOutcome::Deferred(self.idle_reason(&t).await.unwrap_or_else(|| {
                TaskIdle {
                    code: IdleCode::ProviderNotReady,
                    message: "No model provider or working Claude login is ready yet. Open Setup to finish configuring an agent.".to_owned(),
                }
            }));
        }
        match self.start_queued(id, true).await {
            Ok(()) => KickoffOutcome::Started,
            Err(error) => {
                tracing::info!(%error, task = id.get(), "immediate worker kickoff deferred");
                let idle = self.idle_reason(&t).await.unwrap_or_else(|| TaskIdle {
                    code: IdleCode::ReadyToStart,
                    message: error.to_string(),
                });
                KickoffOutcome::Deferred(idle)
            }
        }
    }

    fn resume_next_now(&self, id: TaskId) -> BoxFuture<'_, Result<(), WorkerError>> {
        Box::pin(async move {
            let Some(next) = self
                .inner
                .db
                .take_next(id)
                .await?
                .filter(|n| !n.trim().is_empty())
            else {
                return Ok(());
            };
            if let Err(error) = self.start(id, Some(next.clone())).await {
                tracing::info!(%error, task = id.get(), "immediate worker continuation deferred");
                self.inner
                    .store
                    .queue_next(id, &next, true, self.now())
                    .await?;
            }
            Ok(())
        })
    }

    /// Resumes `id` immediately with its queued `next` message when idle, or starts it fresh if
    /// not running.
    ///
    /// # Errors
    ///
    /// [`WorkerError`] when reading task state or starting the worker fails.
    pub async fn resume_now(&self, id: TaskId) -> Result<(), WorkerError> {
        if self.is_running(id) {
            return Ok(());
        }
        let t = self.task(id).await?;
        if t.next.as_deref().is_some_and(|n| !n.trim().is_empty()) {
            return self.resume_next_now(id).await;
        }
        self.start(id, None).await
    }

    async fn wrap_up(
        &self,
        id: TaskId,
        unit: &str,
        said: &str,
        cancelled: bool,
    ) -> Result<bool, WorkerError> {
        let (was, stopped) = {
            let live = self.live();
            (
                live.running.get(&id.get()).cloned(),
                live.stopping.contains(&id.get()),
            )
        };
        self.tasks().worker_ended(unit).await?;
        if let Some(session) = was.as_ref().and_then(|w| w.session.clone()) {
            self.end_run(id, &session).await?;
        }
        if stopped || cancelled {
            return Ok(false);
        }
        let t = self.task(id).await?;
        if t.next.as_deref().is_some_and(|n| !n.trim().is_empty()) && t.status != Status::Canceled {
            return Ok(true);
        }
        if t.status == Status::Working && self.stood_down(id).await? {
            return Ok(false);
        }
        if t.status == Status::Working {
            let said = said.replace('\0', "");
            let said = said.trim();
            let words: String = said.chars().take(600).collect();
            self.tasks()
                .note(
                    id,
                    Who::Worker,
                    &format!(
                        "Stopped without finishing: {}",
                        if words.is_empty() {
                            "no answer"
                        } else {
                            &words
                        }
                    ),
                    false,
                )
                .await?;
            self.tasks()
                .ask(
                    id,
                    AskInput {
                        question: "The worker stopped before finishing. Try again?".to_owned(),
                        options: vec![
                            OptionIn::Plain("Try again".to_owned()),
                            OptionIn::Plain("Leave it".to_owned()),
                        ],
                        action: Some("Say if the assistant should try again".to_owned()),
                        ..AskInput::default()
                    },
                    Who::Assistant,
                )
                .await?;
        }
        let t = self.task(id).await?;
        let last = t.last.clone().unwrap_or_else(|| "null".to_owned());
        let (kind, text) = if t.status == Status::Waiting {
            let question = t
                .decision
                .as_deref()
                .and_then(|d| serde_json::from_str::<opensecond_api::tasks::Decision>(d).ok())
                .map_or_else(|| last.clone(), |d| d.question);
            (
                "ask",
                format!(
                    "{} \"{}\" needs the owner: {}. {question}. Tell them in one line (the app shows the action and the buttons).",
                    t.key(),
                    t.title,
                    t.action.as_deref().unwrap_or("null")
                ),
            )
        } else if t.status == Status::Done && t.priority == 1 {
            (
                "ask",
                format!(
                    "{} \"{}\" is ready: {last}. Send it to the owner now, short.",
                    t.key(),
                    t.title
                ),
            )
        } else {
            (
                "work",
                format!(
                    "{} \"{}\" is {}: {last}. Mention it in the next brief if it matters.",
                    t.key(),
                    t.title,
                    t.status.as_str()
                ),
            )
        };
        self.tell(id, kind, text, || agent_news(&t, &last), None)
            .await?;
        Ok(false)
    }

    async fn can_run_task(&self, t: &Task, thinks: bool) -> Result<bool, WorkerError> {
        if self.session_owns(t.id).await? {
            return Ok(false);
        }
        if let Some((_, ResolvedTarget::Hut { online, .. })) = self.thread_target(t.id).await? {
            return Ok(online);
        }
        Ok(self.inner.parts.runtime.is_some() && (thinks || self.on_acp(t).await?))
    }

    /// Wakes open worker tasks whose thread room resolves onto `machine` (just connected).
    ///
    /// # Errors
    ///
    /// [`WorkerError::Db`] when reading open tasks or room targets fails.
    pub async fn wake_for_hut(&self, machine: &str) -> Result<(), WorkerError> {
        let open = self.inner.store.open().await?;
        let candidate = |t: &&Task| {
            t.owner == Owner::Assistant
                && (t.status == Status::Todo
                    || (t.status == Status::Working
                        && t.next.as_deref().is_some_and(|n| !n.trim().is_empty())))
                && !t.tracked
                && !t.finding
                && t.worker.is_none()
                && t.body.as_deref().is_some_and(|b| !b.trim().is_empty())
                && !self.is_running(t.id)
        };
        let startable = self.startable(open.iter().filter(candidate)).await?;
        for t in open
            .iter()
            .filter(|t| startable.contains(&t.id.get()) && !self.is_running(t.id))
        {
            if self.session_owns(t.id).await? {
                continue;
            }
            let Some((_, ResolvedTarget::Hut { pinned, online, .. })) =
                self.thread_target(t.id).await?
            else {
                continue;
            };
            if !online || pinned.machine != machine {
                continue;
            }
            let next = if t.next.is_some() {
                self.inner.db.take_next(t.id).await?
            } else {
                None
            };
            if let Err(error) = self.start(t.id, next).await {
                tracing::info!(%error, task = t.id.get(), %machine, "hut worker wake failed");
            }
        }
        Ok(())
    }

    /// Stops the worker on a task: its session ends (one gone already is no matter). The
    /// task's side (its run, its status) is the tasks' own.
    pub fn stop(&self, id: TaskId) {
        let mut live = self.live();
        if let Some(running) = live.running.get(&id.get()) {
            running.stop.cancel();
            live.stopping.insert(id.get());
        }
    }

    /// The tick's work: the tasks the owner answered (or gave a new brief) resume first, with
    /// it; then every assistant task with a brief and no worker starts; one that sat unstarted
    /// in to do for three minutes with room for it is the assistant's to look at (once). None
    /// of it while the agent has nothing to think with
    /// ([`crate::services::claude::worker::WorkerConfig::thinks`]).
    ///
    /// # Errors
    ///
    /// [`WorkerError::Db`].
    pub async fn tick(&self) -> Result<(), WorkerError> {
        if let Err(error) = self.reclaim_expired_claims() {
            tracing::warn!(%error, "expired worker claim reconciliation failed");
        }
        if let Err(error) = self.sweep().await {
            tracing::warn!(%error, "the sub-agents' sweep failed");
        }
        let thinks = self.may_start().await?;
        let now = self.now();
        let open = self.inner.store.open().await?;
        let mut free = self.inner.parts.max_working.map_or(usize::MAX, |max| {
            max.saturating_sub(self.live().running.len())
        });
        let candidate = |t: &&Task| {
            t.owner == Owner::Assistant
                && t.status == Status::Todo
                && !t.tracked
                && !t.finding
                && t.worker.is_none()
                && t.body.as_deref().is_some_and(|b| !b.trim().is_empty())
                && !self.is_running(t.id)
        };
        // A disabled agent's task, or no one's, takes no worker: it is left out before its
        // queued message is taken, so the message waits for the agent to be enabled again.
        let startable = self.startable(open.iter().filter(candidate)).await?;
        let ours = |t: &&Task| startable.contains(&t.id.get()) && !self.is_running(t.id);
        let mut resumed = Vec::new();
        for t in open.iter().filter(ours).filter(|t| t.next.is_some()) {
            if free == 0 {
                break;
            }
            if !self.can_run_task(t, thinks).await? {
                continue;
            }
            let next = self.inner.db.take_next(t.id).await?;
            match self.start(t.id, next).await {
                Ok(()) => free -= 1,
                Err(error) => tracing::info!(%error, task = t.id.get(), "a worker didn't start"),
            }
            resumed.push(t.id);
        }
        let parked = |t: &Task| self.parked(t, now);
        let new = |t: &Task| t.session.is_none() && now.duration_since(t.created) < PICKUP_GRACE;
        let mut fresh: Vec<&Task> = open
            .iter()
            .filter(ours)
            .filter(|t| t.session.is_none() && !resumed.contains(&t.id) && !parked(t) && !new(t))
            .collect();
        fresh.sort_by_key(|t| (!t.today, t.priority, t.due, t.id));
        for t in fresh {
            if free == 0 {
                break;
            }
            // Asked at the moment it would start: a session's link can land after the list
            // was read.
            if !self.can_run_task(t, thinks).await? {
                continue;
            }
            match self.start(t.id, None).await {
                Ok(()) => free -= 1,
                Err(error) => tracing::info!(%error, task = t.id.get(), "a worker didn't start"),
            }
        }
        if free > 0 {
            for t in open.iter().filter(ours).filter(|t| !parked(t)) {
                if now.duration_since(t.updated) < UNSTARTED
                    || self.is_running(t.id)
                    || !self.can_run_task(t, thinks).await?
                {
                    continue;
                }
                let key = (t.id.get(), t.updated.as_millisecond());
                if !self.live().warned.insert(key) {
                    continue;
                }
                let before = if t.session.is_some() {
                    " (it had a worker before)"
                } else {
                    ""
                };
                self.tell(
                    t.id,
                    "urgent",
                    format!(
                        "{} \"{}\" has a brief and has sat in to do with a worker slot free, and no worker started on it{before}. Start it (task_work), give it a new brief (task_update body), park it, or hand it to the owner.",
                        t.key(),
                        t.title
                    ),
                    || {
                        format!(
                            "Your task {} \"{}\" has not started: start it again with task_send, \
                             or cancel it.",
                            t.key(),
                            t.title
                        )
                    },
                    Some(format!("unstarted:{}:{}", t.id.get(), key.1)),
                )
                .await?;
            }
        }
        Ok(())
    }

    /// A worker that stopped on a task a runner session works on: a duplicate, so its stop
    /// isn't the task's. Noted on the task, and `true`, when it was one.
    async fn stood_down(&self, id: TaskId) -> Result<bool, WorkerError> {
        if !self.session_owns(id).await? {
            return Ok(false);
        }
        self.tasks()
            .note(
                id,
                Who::Assistant,
                "A worker started on it while a runner session works on it, and stopped; the session carries on",
                false,
            )
            .await?;
        Ok(true)
    }

    /// Whether `t` is parked at `now`: until a time, or a day after today.
    fn parked(&self, t: &Task, now: Timestamp) -> bool {
        t.parked_until.as_deref().is_some_and(|p| {
            p.parse::<Timestamp>().map_or_else(
                |_| {
                    p.parse::<jiff::civil::Date>().is_ok_and(|d| {
                        d > now.to_zoned_datetime(self.tasks().zone().clone()).date()
                    })
                },
                |at| at > now,
            )
        })
    }

    /// Whether a runner session works for `task` (or one is being started for it): then no
    /// worker takes it.
    async fn session_owns(&self, task: TaskId) -> Result<bool, WorkerError> {
        Ok(self.inner.parts.runners.works_on(task).await?)
    }

    /// Whether the tick may start workers: a runtime is configured and the agent has something
    /// to think with (otherwise the tasks wait in to do for the first tick it can).
    async fn may_start(&self) -> Result<bool, WorkerError> {
        Ok(match &self.inner.parts.runtime {
            Some(runtime) => runtime.config.thinks().await?,
            None => false,
        })
    }

    /// Runs [`Self::tick`] every `every` until `stop`; a tick in flight is dropped at `stop`.
    /// On `stop`, the workers running are told to end; [`Self::close_all`] waits for them.
    pub async fn keep_ticking(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                _ = ticks.tick() => {}
            }
            tokio::select! {
                () = stop.cancelled() => break,
                ticked = self.tick() => {
                    if let Err(error) = ticked {
                        tracing::warn!(%error, "the workers' tick failed");
                    }
                }
            }
        }
        self.stop_all();
    }

    /// Tells every worker running to end, and starts no more. Its CLI's process group gets
    /// `SIGTERM`, and `SIGKILL` after the spawner's grace.
    fn stop_all(&self) {
        let mut live = self.live();
        live.closed = true;
        for running in live.running.values() {
            running.stop.cancel();
        }
    }

    /// Ends every worker as the server stops: none starts any more, each one running is
    /// stopped (its CLI's whole process group gets `SIGTERM`, and `SIGKILL` once the spawner's
    /// grace is over), and this waits up to `grace` for each to exit and be wrapped up. A
    /// start under way when it is called is waited for and stopped too. Give `grace` more than
    /// the spawner's ([`crate::services::claude::STOP_GRACE`]), so the kill lands before
    /// the server goes.
    pub async fn close_all(&self, grace: Duration) {
        let deadline = tokio::time::Instant::now() + grace;
        loop {
            self.stop_all();
            let left = {
                let live = self.live();
                live.running.len() + live.starting.len()
            };
            if left == 0 {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!(left, ?grace, "workers still running after the grace period");
                return;
            }
            tokio::time::sleep(CLOSE_POLL).await;
        }
    }

    /// The worker session `w-<task>`'s head, as the app shows it.
    async fn session_head(&self, task: i64) -> Option<Map<String, Value>> {
        let id = TaskId::new(task);
        let t = self.inner.store.get(id).await.ok()??;
        let running = self.live().running.get(&task).cloned();
        let lead = self.live().leads.get(&task).cloned().unwrap_or_default();
        let last_run = self
            .lead_of(id, true)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let status = if running.is_some() {
            "running"
        } else {
            match last_run.get("state").and_then(Value::as_str) {
                Some("failed") => "failed",
                Some("stopped") => "interrupted",
                _ => "completed",
            }
        };
        let since = running.as_ref().map(|r| {
            crate::convert::timestamp_to_api(r.started)
                .as_str()
                .to_owned()
        });
        let head = json!({
            "id": format!("w-{task}"),
            "title": format!("{} {}", t.key(), t.title),
            "status": status,
            "running": running.is_some(),
            "doing": if running.is_some() { lead.doing } else { None },
            "since": since.or_else(|| last_run.get("started").and_then(Value::as_str).map(str::to_owned)),
            "place": "this server",
            "tasks": [task],
            "project": t.project,
            "cwd": Value::Null,
        });
        match head {
            Value::Object(map) => Some(map),
            _ => None,
        }
    }
}

impl TaskWorkers for WorkerService {
    fn start(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            Self::start(self, task, None)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn start_capped(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            Self::start_capped(self, task)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn kickoff(&self, task: TaskId) -> BoxFuture<'_, KickoffOutcome> {
        Box::pin(Self::kickoff(self, task))
    }

    fn resume(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            Self::resume_now(self, task)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn stop(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Self::stop(self, task);
        Box::pin(async { Ok(()) })
    }

    fn working(&self, task: TaskId, unit: &str) -> Option<WorkerNow> {
        let live = self.live();
        if let Some(running) = live.running.get(&task.get()) {
            return (running.unit == unit).then(|| WorkerNow {
                account: running.account.clone(),
            });
        }
        live.starting.contains(&task.get()).then(WorkerNow::default)
    }

    fn is_starting(&self, task: TaskId) -> bool {
        Self::is_starting(self, task)
    }

    fn doing(&self, task: TaskId) -> Option<String> {
        Self::doing(self, task)
    }

    fn idle_reason<'a>(&'a self, task: &'a Task) -> BoxFuture<'a, Option<TaskIdle>> {
        Box::pin(Self::idle_reason(self, task))
    }
}

impl WorkerSessions for WorkerService {
    fn head(&self, task: i64) -> BoxFuture<'_, Option<Map<String, Value>>> {
        Box::pin(self.session_head(task))
    }

    fn steps<'a>(
        &'a self,
        task: i64,
        after: u64,
        agent: Option<&'a str>,
    ) -> BoxFuture<'a, Vec<Value>> {
        Box::pin(async move {
            let dir = self.folder(TaskId::new(task));
            let agent = agent.map(str::to_owned);
            tokio::task::spawn_blocking(move || steps::more(task, &dir, after, agent.as_deref()))
                .await
                .unwrap_or_default()
        })
    }

    fn message(
        &self,
        task: i64,
        text: String,
    ) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            let reply = self
                .tasks()
                .message(TaskId::new(task), &text, &[])
                .await
                .map_err(|e| e.to_string())?;
            match serde_json::to_value(reply) {
                Ok(Value::Object(mut map)) => {
                    map.remove("ok");
                    Ok(map)
                }
                _ => Ok(Map::new()),
            }
        })
    }

    fn stop(&self, task: i64) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Err(error) = self.tasks().stop_worker(TaskId::new(task)).await {
                tracing::warn!(%error, task, "the worker didn't stop");
            }
        })
    }
}

/// Why reserving a worker slot succeeded or did not.
enum ReserveOutcome {
    Reserved(Slot),
    AlreadyRunning,
    Closed,
    AtCapacity { active: usize, max: usize },
}

/// A task's worker slot, taken for a start ([`WorkerService::reserve_slot`]): given back when it
/// is dropped, unless the worker runs ([`Slot::run`]).
#[derive(Debug)]
struct Slot {
    workers: WorkerService,
    task: i64,
    /// Still the start's: given back when dropped.
    held: bool,
}

impl Slot {
    /// The worker runs: it holds the task's slot from now on. A server that started stopping
    /// meanwhile stops it at once.
    fn run(mut self, running: Running) {
        {
            let mut live = self.workers.live();
            if live.closed {
                running.stop.cancel();
            }
            live.starting.remove(&self.task);
            live.running.insert(self.task, running);
        }
        self.workers.bump_version();
        self.held = false;
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if self.held {
            self.workers.live().starting.remove(&self.task);
        }
    }
}

/// The workers, wired into the tasks after both are built: the tasks are built first and
/// reach the workers through this.
#[derive(Clone, Debug, Default)]
pub struct LateWorkers(Arc<OnceLock<WorkerService>>);

impl LateWorkers {
    /// Hands it the workers.
    pub fn set(&self, workers: WorkerService) {
        if self.0.set(workers).is_err() {
            tracing::warn!("the workers were wired in already");
        }
    }
}

impl TaskWorkers for LateWorkers {
    fn start(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            match self.0.get() {
                Some(workers) => TaskWorkers::start(workers, task).await,
                None => Err("this server runs no workers".to_owned()),
            }
        })
    }

    fn start_capped(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            match self.0.get() {
                Some(workers) => TaskWorkers::start_capped(workers, task).await,
                None => Err("this server runs no workers".to_owned()),
            }
        })
    }

    fn kickoff(&self, task: TaskId) -> BoxFuture<'_, KickoffOutcome> {
        Box::pin(async move {
            match self.0.get() {
                Some(workers) => TaskWorkers::kickoff(workers, task).await,
                None => crate::services::tasks::NoWorkers.kickoff(task).await,
            }
        })
    }

    fn resume(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            match self.0.get() {
                Some(workers) => TaskWorkers::resume(workers, task).await,
                None => Err("this server runs no workers".to_owned()),
            }
        })
    }

    fn stop(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            match self.0.get() {
                Some(workers) => TaskWorkers::stop(workers, task).await,
                None => Ok(()),
            }
        })
    }

    fn working(&self, task: TaskId, unit: &str) -> Option<WorkerNow> {
        self.0
            .get()
            .and_then(|workers| TaskWorkers::working(workers, task, unit))
    }

    fn is_starting(&self, task: TaskId) -> bool {
        self.0
            .get()
            .is_some_and(|workers| TaskWorkers::is_starting(workers, task))
    }

    fn doing(&self, task: TaskId) -> Option<String> {
        self.0
            .get()
            .and_then(|workers| TaskWorkers::doing(workers, task))
    }

    fn idle_reason<'a>(&'a self, task: &'a Task) -> BoxFuture<'a, Option<TaskIdle>> {
        Box::pin(async move {
            match self.0.get() {
                Some(workers) => TaskWorkers::idle_reason(workers, task).await,
                None => crate::services::tasks::NoWorkers.idle_reason(task).await,
            }
        })
    }
}

/// What a configured agent is told when its task's worker stops: the task, its state and last
/// line, and what to do with it (never the owner's words).
fn agent_news(t: &Task, last: &str) -> String {
    let state = if t.status == Status::Waiting {
        "asks something (yours and your approvers' to answer, not the owner's)"
    } else {
        t.status.as_str()
    };
    format!(
        "Your task {} \"{}\" {state}: {last}. Read it (tasks with its id), then tell the person \
         who asked, in their thread, with agent_reply, or carry it on with task_send.",
        t.key(),
        t.title
    )
}
