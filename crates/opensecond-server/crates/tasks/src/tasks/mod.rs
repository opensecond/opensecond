//! Tasks: the person's and the assistant's work, with its projects, areas, history, asks,
//! findings, artifacts, links and runs. Every route, settings action and tool of the area goes
//! through this service; its rules are `opensecond-core`'s and its writes `opensecond-db`'s.
//!
//! The work itself is done elsewhere: a worker (a session doing one task) is the workers'
//! area, reached through [`TaskWorkers`]; this service keeps what the workers read and write
//! (a task's brief, what it carries on with next, its runs).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opensecond_api as api;
use opensecond_core::event::NewEvent;
use opensecond_core::message::preview;
use opensecond_core::task::ask::AskRefusal;
use opensecond_core::task::board::{self, Board, FOCUS_HOURS, Project, week_start};
use opensecond_core::task::live::{self, live_of};
use opensecond_core::task::rollup::Family;
use opensecond_core::task::search::TaskSearch;
use opensecond_core::task::{Owner, ProjectId, Status, Task, TaskChange, TaskId, TaskRefusal, Who};
use opensecond_core::thread::ThreadStatus;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    AgentStore, AreaStore, AreaStoreError, ArtifactStore, Database, DbError, EventStore,
    GoalLinkStore, LineKind, LinkStore, MessageBlockStore, MessageStore, NewArtifact, NewTask,
    ProjectStore, ProjectStoreError, RoomStore, RunStore, SettingKey, SettingStore, SpaceStore,
    TaskStore, TaskStoreError, TaskViewStore, ThreadStore, UsageStore,
};

use opensecond_server_chat::agent_scope::{self as scope, TaskOwner};
use opensecond_server_foundation::activity::ActivityLog;
use opensecond_server_foundation::convert::{message_to_api, room_to_api, timestamp_to_api};

use crate::plan::{PlanError, PlanService};
use send_result::{RESULTS, SendResult};

mod asks;
mod changes;
mod compass;
pub mod files;
mod filter;
mod judge;
mod needs;
mod outline;
mod parse;
mod places;
pub mod plan;
mod projection;
pub mod rooms;
pub mod send_result;
mod session_tasks;
mod sessions;
mod shape;
pub mod stale;
mod stalls;
mod views;
pub mod working;

pub use asks::{AskInput, MessageFile, TaskDoneOutcome};
pub use changes::{FindingsItem, ProgressItem, QuickAdd, reply_posts};
pub use files::{ArtifactFiles, Ffmpeg, Thumbnailer};
pub use judge::{Judge, NoJudge};
pub use needs::{ask_of, needs_count};
pub use places::ChannelMove;
pub use plan::{ASSISTANT_RULE, WORKER_RULE, lane_rule, session_rule};
pub use rooms::RoomTask;
pub use session_tasks::{SessionMove, SessionMoveError, SessionTask};
pub use sessions::SessionTurn;
pub use stale::{StaleReport, StaleRun, StaleRuns, Workers};
pub use stalls::{START_DEADLINE_BASELINE_KEY, START_DEADLINE_SWEEP_EVERY};

/// Receives post-commit task lifecycle events for plugins without coupling this crate to
/// `opensecond-server`'s plugin hook bus.
pub trait TaskHooksPort: fmt::Debug + Send + Sync {
    /// Dispatches one post-commit lifecycle event off-transaction.
    fn on_task_event(&self, event: opensecond_plugin_sdk::TaskLifecycleEvent);
}

/// Converts a core [`opensecond_core::needs_you::UrgencyTier`] into its API wire representation.
#[must_use]
pub(crate) fn urgency_to_api(
    tier: opensecond_core::needs_you::UrgencyTier,
) -> api::needs_you::UrgencyTier {
    api::needs_you::UrgencyTier::from(tier.as_str())
}

/// Builds a wire [`api::chat::ChatMessage`] from a stored domain message.
pub(super) fn chat_message_from_stored(
    msg: &opensecond_core::message::Message,
    now: Timestamp,
    blocks: Vec<api::chat::MessageBlock>,
) -> api::chat::ChatMessage {
    api::chat::ChatMessage {
        id: message_to_api(msg.id),
        mine: msg.author == opensecond_core::message::Author::User,
        event: msg.author == opensecond_core::message::Author::Event,
        text: msg.text.clone(),
        time: opensecond_core::message::age_label(msg.created_at, now),
        at: timestamp_to_api(msg.created_at),
        files: Vec::new(),
        reply: None,
        quotes: Vec::new(),
        refs: Vec::new(),
        trace: None,
        threads: Vec::new(),
        rollup: None,
        pinned: false,
        proposals: Vec::new(),
        author_agent_id: msg
            .author_agent_id
            .as_ref()
            .map(|id| api::ids::ConfiguredAgentId::new(id.as_str())),
        suggested_replies: Vec::new(),
        blocks,
        recalled_from: Vec::new(),
        queued: false,
    }
}

/// The account `id`'s name: `machine`'s runner's, else another runner's, else the id.
fn account_name_in(
    accounts: &[opensecond_core::account::AccountUse],
    machine: &str,
    id: &str,
) -> String {
    accounts
        .iter()
        .find(|account| account.machine == machine && account.id == id)
        .or_else(|| accounts.iter().find(|account| account.id == id))
        .map_or_else(|| id.to_owned(), |account| account.name.clone())
}

/// `GET /api/tasks`'s query, read leniently: every value is
/// text, and one that isn't what it should be narrows nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TasksQuery {
    /// A task's key, its bare number, or words of its title and description.
    #[serde(default)]
    pub q: Option<String>,
    /// At most this many (the default 50, at most 200).
    #[serde(default)]
    pub limit: Option<String>,
    /// A project's id, or `none` for tasks with no project.
    #[serde(default)]
    pub project: Option<String>,
    /// `1`: only done and canceled ones.
    #[serde(default)]
    pub closed: Option<String>,
    /// `1`: only canceled ones (the Archived list).
    #[serde(default)]
    pub archived: Option<String>,
    /// An area's id.
    #[serde(default)]
    pub area: Option<String>,
    /// Statuses, comma separated.
    #[serde(default)]
    pub status: Option<String>,
    /// Whose: the person's or the assistant's id.
    #[serde(default)]
    pub owner: Option<String>,
    /// A Space's id: only its tasks.
    #[serde(default, rename = "spaceId")]
    pub space_id: Option<String>,
    /// A Channel's (room's) id: only the tasks made in or moved to it.
    #[serde(default, rename = "channelId")]
    pub channel_id: Option<String>,
}

/// Why a task call has no ordinary answer.
#[derive(Debug, thiserror::Error)]
pub enum TaskError {
    /// A rule says no; the text is for the person or the assistant, as is.
    #[error("{0}")]
    Refused(String),
    /// The database failed.
    #[error("the tasks could not be read or written")]
    Db(#[from] DbError),
}

impl TaskError {
    /// Builds a refusal error with a user-facing message.
    #[must_use]
    pub fn refused(text: impl Into<String>) -> Self {
        Self::Refused(text.into())
    }
}

impl From<TaskRefusal> for TaskError {
    fn from(refusal: TaskRefusal) -> Self {
        Self::Refused(refusal.to_string())
    }
}

impl From<AskRefusal> for TaskError {
    fn from(refusal: AskRefusal) -> Self {
        Self::Refused(refusal.to_string())
    }
}

impl From<TaskStoreError> for TaskError {
    fn from(error: TaskStoreError) -> Self {
        match error {
            TaskStoreError::Refused(refusal) => refusal.into(),
            TaskStoreError::Db(error) => Self::Db(error),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<ProjectStoreError> for TaskError {
    fn from(error: ProjectStoreError) -> Self {
        match error {
            ProjectStoreError::Db(error) => Self::Db(error),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<AreaStoreError> for TaskError {
    fn from(error: AreaStoreError) -> Self {
        match error {
            AreaStoreError::Db(error) => Self::Db(error),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<PlanError> for TaskError {
    fn from(error: PlanError) -> Self {
        match error {
            PlanError::Db(error) => Self::Db(error),
            PlanError::Refused(text) => Self::Refused(text),
        }
    }
}

/// Outcome of trying to start an assistant task's worker immediately.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KickoffOutcome {
    /// A worker was started (or its slot is reserved and starting).
    Started,
    /// A worker or linked runner session is already working on the task.
    AlreadyRunning,
    /// Immediate kickoff was deferred without failing the task mutation; `0` explains why.
    Deferred(api::task_live::TaskIdle),
}

/// The workers' area, as tasks need it: a worker started on a task, or stopped.
pub trait TaskWorkers: fmt::Debug + Send + Sync {
    /// Starts a worker on the task now.
    fn start(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>>;
    /// Starts a worker on the task now, refusing if `max_working` active worker slots are busy.
    fn start_capped(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        self.start(task)
    }
    /// Tries to start a newly ready assistant task's worker immediately without failing creation
    /// when slots are busy or the CLI/provider isn't ready yet.
    fn kickoff(&self, _task: TaskId) -> BoxFuture<'_, KickoffOutcome> {
        Box::pin(async {
            KickoffOutcome::Deferred(api::task_live::TaskIdle {
                code: api::task_live::IdleCode::NoAgent,
                message: "No agent CLI is configured on this server yet. Open Setup to configure Claude or a model provider.".to_owned(),
            })
        })
    }
    /// Resumes an idle worker with a newly queued steering message immediately when possible.
    fn resume(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        self.start(task)
    }
    /// Stops the worker's session on the task; the task's side (its run, its status) is the
    /// tasks' own.
    fn stop(&self, task: TaskId) -> BoxFuture<'_, Result<(), String>>;
    /// The task's worker, when the one `unit` names runs now in this server, or the task's
    /// worker is being started (its unit isn't kept yet); none when it doesn't run.
    fn working(&self, task: TaskId, unit: &str) -> Option<WorkerNow>;
    /// Whether this task currently holds a reserved starting slot before its worker loop begins.
    fn is_starting(&self, _task: TaskId) -> bool {
        false
    }
    /// Live activity summary for a running or starting worker, when available.
    fn doing(&self, _task: TaskId) -> Option<String> {
        None
    }
    /// Plain-English explanation when an open assistant task has no active run.
    fn idle_reason<'a>(
        &'a self,
        _task: &'a Task,
    ) -> BoxFuture<'a, Option<api::task_live::TaskIdle>> {
        Box::pin(async { None })
    }
    /// Latest hard placement or dispatch failure recorded for `task`, if any.
    fn failure_of(
        &self,
        _task: TaskId,
    ) -> Option<opensecond_core::task::lifecycle::TaskFailureCause> {
        None
    }
    /// Records a hard placement, dispatch, or start-deadline failure for `task`.
    fn record_failure(
        &self,
        _task: TaskId,
        _cause: opensecond_core::task::lifecycle::TaskFailureCause,
    ) {
    }
    /// Timestamp of the most recent explicit dispatch/kickoff attempt for `task`, if any.
    fn dispatched_at(&self, _task: TaskId) -> Option<Timestamp> {
        None
    }
    /// Whether all configured runner concurrency slots are currently occupied.
    fn slots_busy(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { false })
    }
    /// Drains queued open assistant tasks into any free runner slots, respecting `max_working`.
    fn drain_queued(&self) -> BoxFuture<'_, Result<usize, String>> {
        Box::pin(async { Ok(0) })
    }
}

/// A worker running now, as tasks see it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkerNow {
    /// The account it runs on, by id, when it was given one.
    pub account: Option<String>,
}

/// Another area that may take the person's answer on a task as its own (the assistant's own
/// WhatsApp number takes its linking task's `Link` and the phone number written on it): then
/// the task's own handling stops there.
pub trait AnswerTaker: fmt::Debug + Send + Sync {
    /// Whether the person's `choice` on `task` (already in its history) was this area's.
    fn decide<'a>(&'a self, task: TaskId, choice: &'a str) -> BoxFuture<'a, bool>;
    /// Whether the person's reply `text` on `task`'s page (already in its history) was this
    /// area's.
    fn message<'a>(&'a self, task: TaskId, text: &'a str) -> BoxFuture<'a, bool>;
}

/// A server with no workers: nothing can be started, and there is nothing to stop.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoWorkers;

impl TaskWorkers for NoWorkers {
    fn start(&self, _task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Err("this server runs no workers".to_owned()) })
    }

    fn kickoff(&self, _task: TaskId) -> BoxFuture<'_, KickoffOutcome> {
        Box::pin(async {
            KickoffOutcome::Deferred(api::task_live::TaskIdle {
                code: api::task_live::IdleCode::NoAgent,
                message: "No agent CLI is configured on this server yet. Open Setup to configure Claude or a model provider.".to_owned(),
            })
        })
    }

    fn stop(&self, _task: TaskId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn working(&self, _task: TaskId, _unit: &str) -> Option<WorkerNow> {
        None
    }

    fn idle_reason<'a>(
        &'a self,
        task: &'a Task,
    ) -> BoxFuture<'a, Option<api::task_live::TaskIdle>> {
        Box::pin(async move {
            if task.owner != Owner::Assistant
                || task.tracked
                || task.finding
                || !matches!(task.status, Status::Todo | Status::Working)
            {
                return None;
            }
            if task.body.as_deref().is_none_or(|b| b.trim().is_empty()) {
                return Some(api::task_live::TaskIdle {
                    code: api::task_live::IdleCode::NoBrief,
                    message: "Add a short brief so the assistant knows what to do.".to_owned(),
                });
            }
            if let Some(until) = task
                .parked_until
                .as_deref()
                .filter(|p| !p.trim().is_empty())
            {
                return Some(api::task_live::TaskIdle {
                    code: api::task_live::IdleCode::Parked,
                    message: format!("Parked until {until}."),
                });
            }
            Some(api::task_live::TaskIdle {
                code: api::task_live::IdleCode::NoAgent,
                message: "No agent CLI is configured on this server yet. Open Setup to configure Claude or a model provider.".to_owned(),
            })
        })
    }
}

/// Everything the state shows of the tasks and the plan, built at once.
#[derive(Clone, Debug, Default)]
pub struct PlanState {
    /// The board's tasks: open ones, this week's done ones and open parents' subtasks.
    pub issues: Vec<api::tasks::Issue>,
    /// Today's ids, ranked.
    pub today: Vec<api::ids::TaskId>,
    /// Today's tasks grouped by Space, in Today's order.
    pub today_spaces: Vec<api::goals::TodaySpace>,
    /// The projects, in board order.
    pub projects: Vec<api::tasks::Project>,
    /// The goals, with this week's steps.
    pub goals: Vec<api::tasks::Goal>,
    /// The tasks as steps: open ones, then this week's done ones.
    pub todos: Vec<api::plan::Todo>,
    /// Where the week starts.
    pub week_start: Option<api::time::Timestamp>,
    /// Every project's areas.
    pub areas: Vec<api::areas::Area>,
    /// The weekly report.
    pub report: Option<api::plan::WeekReport>,
}

/// What the task service is made of.
#[derive(Clone, Debug)]
pub struct TaskParts {
    /// The database.
    pub db: Database,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// The server's time zone: days, the week and deadlines are its.
    pub zone: TimeZone,
    /// The goals, the Focus list and the concern.
    pub plan: PlanService,
    /// The activity log.
    pub activity: ActivityLog,
    /// Where a task's files may come from.
    pub files: ArtifactFiles,
    /// The workers' area.
    pub workers: Arc<dyn TaskWorkers>,
    /// Tasks carry plans: each listed task and task page shows its own.
    pub task_plans: bool,
    /// With plans: how long a task sits between turns, nothing run, before it is stalled.
    pub stall_after: SignedDuration,
}

/// A list kept with when it was made.
type Kept<T> = Arc<std::sync::Mutex<Option<(Timestamp, Vec<T>)>>>;

/// The tasks.
#[derive(Clone, Debug)]
pub struct TaskService {
    tasks: TaskStore,
    work_items: opensecond_db::WorkItemStore,
    agents: AgentStore,
    projects: ProjectStore,
    areas: AreaStore,
    artifacts: ArtifactStore,
    links: LinkStore,
    task_views: TaskViewStore,
    spaces: SpaceStore,
    goal_links: GoalLinkStore,
    /// The state's view counts and when they were counted.
    views_cache: Kept<api::task_filter::TaskView>,
    /// The huts' names, by machine id, for the filters.
    hut_names: Arc<std::sync::RwLock<BTreeMap<String, String>>>,
    /// The state's view counts are being counted again.
    views_counting: Arc<std::sync::atomic::AtomicBool>,
    /// The filters' tasks the board doesn't list, shaped, and when.
    extras_cache: Kept<api::tasks::Issue>,
    runs: RunStore,
    events: EventStore,
    rooms: RoomStore,
    threads: ThreadStore,
    messages: MessageStore,
    blocks: MessageBlockStore,
    settings: SettingStore,
    usage: UsageStore,
    stale: StaleRuns,
    activity: ActivityLog,
    plan: PlanService,
    clock: Arc<dyn Clock>,
    /// When this service started (default baseline for start-deadline sweeping if none is stored).
    started_at: Timestamp,
    zone: TimeZone,
    files: ArtifactFiles,
    workers: Arc<dyn TaskWorkers>,
    /// Tasks carry plans.
    task_plans: bool,
    /// With plans: how long a task sits between turns before it is stalled; none without.
    stall_after: Option<SignedDuration>,
    /// When the assistant or its sessions last changed each task with a tool that writes no
    /// history line (`task_update`, `task_progress`), in this process: the stall clock counts it
    /// ([`Self::worked_on`]).
    worked: Arc<std::sync::Mutex<BTreeMap<TaskId, Timestamp>>>,
    /// The areas that may take the person's answers first, in the order they were handed
    /// them (they are built after the tasks, over them).
    answers: Arc<std::sync::RwLock<Vec<Arc<dyn AnswerTaker>>>>,
    /// Node card / link / roll-up coordinator, bound after construction.
    nodes: Arc<OnceLock<opensecond_server_chat::nodes::NodeService>>,
    /// Broadcast channel for real-time `task_live` SSE frames on `GET /api/live`.
    live_events: tokio::sync::broadcast::Sender<api::task_live::TaskLiveEvent>,
    /// Microkernel plugin hook port bound after construction.
    hooks: Arc<OnceLock<Arc<dyn TaskHooksPort>>>,
    /// Room live stream hub bound after construction so mirrored checkpoints, asks, and summaries
    /// reach open Thread views immediately.
    room_live: Arc<OnceLock<opensecond_server_foundation::live::LiveHub>>,
    /// State versioner bumped whenever task live events emit.
    versioner: Arc<OnceLock<opensecond_server_foundation::state_version::StateVersioner>>,
    /// Push notification service bound after construction for urgency-tier routing.
    push: Arc<OnceLock<opensecond_server_infra::push::PushService>>,
}

/// The records of the sessions read for one answer, by machine and session.
type Records = BTreeMap<(String, String), Option<opensecond_core::thread::CodingThread>>;

/// What is behind a run now ([`TaskService::run_now`]).
#[derive(Clone, Debug, Default)]
struct RunNow {
    /// A process is behind it.
    live: bool,
    /// The account it runs (or ran) on, by id, when known.
    account: Option<String>,
}

/// Setting key storing scheduled watches (shared with `services::wake`).
const WATCHES: SettingKey<Vec<api::wake::Watch>> = SettingKey::new("watches");

/// Maximum character length of a watch status line surfaced on a task.
const WATCH_DOING_MAX: usize = 140;

fn clip_doing(text: String) -> String {
    if text.chars().count() <= WATCH_DOING_MAX {
        return text;
    }
    let cut: String = text.chars().take(WATCH_DOING_MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

fn watch_doing_line(watch: &api::wake::Watch) -> String {
    let title = watch
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| watch.what.lines().map(str::trim).find(|s| !s.is_empty()));
    let note = watch.note.lines().map(str::trim).find(|s| !s.is_empty());
    let line = match (title, note) {
        (Some(title), Some(note)) => format!("Watching: {title} · {note}"),
        (Some(title), None) => format!("Watching: {title}"),
        (None, Some(note)) => format!("Watching #{}: {note}", watch.id),
        (None, None) => format!("Watching #{}", watch.id),
    };
    clip_doing(line)
}

fn unit_doing_line(unit: &str) -> String {
    format!("Unit: {}", unit.trim())
}

fn bare_task_live(state: api::task_live::LiveState) -> api::task_live::TaskLive {
    api::task_live::TaskLive {
        state,
        since: None,
        alarm: false,
        inferred: None,
        run: None,
        runner: None,
        until: None,
        by: None,
        watch: None,
        checkin: None,
        checking: None,
        last: None,
        waiting_on: None,
        blocked: false,
        doing: None,
        idle: None,
        work_state: None,
        thread_state: None,
        thread_group: None,
        surface: None,
        drawer_lead: None,
        status_label: None,
        status_summary: None,
        thread_status: None,
        execution_activity: None,
        phase: None,
    }
}

fn is_active_runner_for(runner: &str, active_watches: &BTreeMap<i64, api::wake::Watch>) -> bool {
    if let Some(watch_id) = runner
        .strip_prefix("watch:")
        .and_then(|id| id.parse::<i64>().ok())
    {
        return active_watches.contains_key(&watch_id);
    }
    runner
        .strip_prefix("unit:")
        .map(str::trim)
        .is_some_and(|u| !u.is_empty())
}

/// Promotes an open (`todo` or `working`) shaped `Issue` to `LiveState::Running` when its
/// backing thread room currently has an active in-memory `LiveHub` turn.
pub fn promote_live_room_turn(issue: &mut api::tasks::Issue, doing: Option<String>) {
    if !matches!(
        issue.status,
        api::tasks::TaskStatus::Todo | api::tasks::TaskStatus::Working
    ) {
        return;
    }
    let live = issue
        .live
        .get_or_insert_with(|| bare_task_live(api::task_live::LiveState::Running));
    live.state = api::task_live::LiveState::Running;
    if live.doing.is_none() {
        live.doing = doing;
    }
    live.alarm = false;
    live.idle = None;
    issue.section = Some(filter::state_of(issue));
}

fn apply_active_runner(
    t: &Task,
    issue: &mut api::tasks::Issue,
    active_watches: &BTreeMap<i64, api::wake::Watch>,
) {
    let Some(runner) = t.runner.as_deref() else {
        return;
    };
    if let Some(watch_id) = runner
        .strip_prefix("watch:")
        .and_then(|id| id.parse::<i64>().ok())
        && let Some(watch) = active_watches.get(&watch_id)
    {
        let live = issue
            .live
            .get_or_insert_with(|| bare_task_live(api::task_live::LiveState::Scheduled));
        live.state = api::task_live::LiveState::Scheduled;
        live.runner = Some(runner.to_owned());
        live.watch = Some(api::task_live::LiveWatch {
            id: api::ids::WatchId::new(watch.id),
            title: watch.title.clone(),
            next_at: watch.next_at.clone(),
            every: watch.every,
            note: Some(watch.note.clone()).filter(|n| !n.trim().is_empty()),
            note_at: watch.note_at.clone(),
        });
        live.doing = Some(watch_doing_line(watch));
        live.alarm = false;
        live.idle = None;
        issue.section = Some(filter::state_of(issue));
        return;
    }
    if let Some(unit) = runner
        .strip_prefix("unit:")
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        let live = issue
            .live
            .get_or_insert_with(|| bare_task_live(api::task_live::LiveState::Running));
        live.state = api::task_live::LiveState::Running;
        live.runner = Some(runner.to_owned());
        live.doing = Some(unit_doing_line(unit));
        live.alarm = false;
        live.idle = None;
        issue.section = Some(filter::state_of(issue));
    }
}

/// The days of the weekly report's chart.
const REPORT_WEEKS: i64 = 8;

struct ShapeInputs {
    names: BTreeMap<ProjectId, String>,
    artifacts: BTreeMap<TaskId, Vec<opensecond_db::StoredArtifact>>,
    there: BTreeSet<String>,
    lives: BTreeMap<TaskId, (live::Live, Option<live::Run>)>,
    asked: BTreeMap<TaskId, Asked>,
    sends: BTreeMap<String, SendResult>,
    plans_raw: BTreeMap<TaskId, opensecond_db::StoredPlan>,
    thread_rooms: BTreeMap<TaskId, opensecond_core::room::Room>,
    all_agents: Vec<opensecond_core::agents::Agent>,
    agent_rooms: BTreeMap<RoomId, String>,
    agent_room_ids: BTreeMap<RoomId, String>,
    made_in: BTreeMap<TaskId, RoomId>,
    active_watches: BTreeMap<i64, api::wake::Watch>,
}

impl TaskService {
    /// A service over `parts`.
    #[must_use]
    pub fn new(parts: TaskParts) -> Self {
        let TaskParts {
            db,
            clock,
            zone,
            plan,
            activity,
            files,
            workers,
            task_plans,
            stall_after,
        } = parts;
        let (live_events, _) = tokio::sync::broadcast::channel(256);
        Self {
            tasks: db.tasks(),
            work_items: db.work_items(),
            agents: db.agents(),
            projects: db.projects(),
            areas: db.areas(),
            artifacts: db.artifacts(),
            links: db.links(),
            task_views: db.task_views(),
            spaces: db.spaces(),
            goal_links: db.goal_links(),
            views_cache: Arc::default(),
            extras_cache: Arc::default(),
            hut_names: Arc::default(),
            views_counting: Arc::default(),
            runs: db.runs(),
            events: db.events(),
            rooms: db.rooms(),
            threads: db.threads(),
            messages: db.messages(),
            blocks: db.message_blocks(),
            settings: db.settings(),
            usage: db.usage(),
            stale: StaleRuns::new(&db),
            activity,
            plan,
            started_at: Timestamp::from_millisecond(clock.now().as_millisecond())
                .unwrap_or_else(|_| clock.now()),
            clock,
            zone,
            files,
            workers,
            task_plans,
            stall_after: task_plans.then_some(stall_after),
            worked: Arc::default(),
            answers: Arc::default(),
            nodes: Arc::default(),
            live_events,
            hooks: Arc::default(),
            room_live: Arc::default(),
            versioner: Arc::default(),
            push: Arc::default(),
        }
    }

    /// Attaches the [`PushService`](opensecond_server_infra::push::PushService) used for urgency-tier
    /// Needs You notifications.
    pub fn use_push(&self, push: opensecond_server_infra::push::PushService) {
        drop(self.push.set(push));
    }

    /// Settings store handle used by companion Needs You digest scheduling.
    #[must_use]
    pub fn settings(&self) -> &SettingStore {
        &self.settings
    }

    /// Backing work-item lifecycle store.
    #[must_use]
    pub fn work_items(&self) -> &opensecond_db::WorkItemStore {
        &self.work_items
    }

    /// Clock handle reused by companion Needs You digest scheduling.
    #[must_use]
    pub fn clock_arc(&self) -> Arc<dyn Clock> {
        Arc::clone(&self.clock)
    }

    /// Attaches the [`StateVersioner`](opensecond_server_foundation::state_version::StateVersioner) bumped on
    /// task live events.
    pub fn use_versioner(
        &self,
        versioner: opensecond_server_foundation::state_version::StateVersioner,
    ) {
        drop(self.versioner.set(versioner));
    }

    /// Binds [`LiveHub`](opensecond_server_foundation::live::LiveHub) so mirrored Thread checkpoints, asks,
    /// and completion summaries broadcast live into open Thread streams.
    pub fn use_live(&self, live: opensecond_server_foundation::live::LiveHub) {
        drop(self.room_live.set(live));
    }

    /// Room message blocks store (for hydrating inline cards inside Thread reads).
    #[must_use]
    pub fn message_blocks(&self) -> &MessageBlockStore {
        &self.blocks
    }

    /// Broadcast sender for live task status updates streamed on `GET /api/live`.
    #[must_use]
    pub fn live_events(&self) -> &tokio::sync::broadcast::Sender<api::task_live::TaskLiveEvent> {
        &self.live_events
    }

    /// Broadcasts a `task_live` SSE update to connected room stream listeners.
    pub fn emit_task_live(
        &self,
        task_id: TaskId,
        status: api::tasks::TaskStatus,
        state: api::task_live::LiveState,
        doing: Option<String>,
        idle: Option<api::task_live::TaskIdle>,
        plan_step: Option<String>,
    ) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
        drop(self.live_events.send(api::task_live::TaskLiveEvent {
            task_id: shape::task_to_api(task_id),
            status,
            state,
            doing,
            idle,
            plan_step,
            updated_at: timestamp_to_api(self.now()),
            work_state: None,
            thread_state: None,
            thread_group: None,
            surface: None,
            drawer_lead: None,
            status_label: None,
            status_summary: None,
            phase: None,
        }));
    }

    /// Loads task `id` and broadcasts its current live state as a `task_live` SSE frame.
    pub async fn emit_task_live_snapshot(&self, id: TaskId) {
        let Ok(Some(issue)) = self.issue(id).await else {
            return;
        };
        let state = issue.live.as_ref().map_or_else(
            || match issue.status {
                api::tasks::TaskStatus::Working => api::task_live::LiveState::Stalled,
                api::tasks::TaskStatus::Waiting => api::task_live::LiveState::Waiting,
                api::tasks::TaskStatus::Done => api::task_live::LiveState::Done,
                api::tasks::TaskStatus::Canceled => api::task_live::LiveState::Canceled,
                _ => api::task_live::LiveState::Todo,
            },
            |live| live.state.clone(),
        );
        let live_ref = issue.live.as_ref();
        let doing = live_ref.and_then(|live| live.doing.clone());
        let idle = live_ref.and_then(|live| live.idle.clone());
        let plan_step = issue
            .plan
            .and_then(|plan| plan.current.map(|step| step.title));
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
        drop(self.live_events.send(api::task_live::TaskLiveEvent {
            task_id: shape::task_to_api(id),
            status: issue.status,
            state,
            doing,
            idle,
            plan_step,
            updated_at: timestamp_to_api(self.now()),
            work_state: live_ref.and_then(|live| live.work_state.clone()),
            thread_state: live_ref.and_then(|live| live.thread_state.clone()),
            thread_group: live_ref.and_then(|live| live.thread_group.clone()),
            surface: live_ref.and_then(|live| live.surface.clone()),
            drawer_lead: live_ref.and_then(|live| live.drawer_lead.clone()),
            status_label: live_ref.and_then(|live| live.status_label.clone()),
            status_summary: live_ref.and_then(|live| live.status_summary.clone()),
            phase: live_ref.and_then(|live| live.phase.clone()),
        }));
    }

    /// Binds [`NodeService`](opensecond_server_chat::nodes::NodeService) so task completion, asks, and blocks roll up.
    pub fn use_nodes(&self, nodes: opensecond_server_chat::nodes::NodeService) {
        drop(self.nodes.set(nodes));
    }

    /// Binds a [`TaskHooksPort`] so post-commit task lifecycle hooks run off-transaction.
    pub fn use_hooks(&self, hooks: Arc<dyn TaskHooksPort>) {
        drop(self.hooks.set(hooks));
    }

    pub(super) async fn emit_plugin_task_event(
        &self,
        id: TaskId,
        kind: opensecond_plugin_sdk::TaskLifecycleKind,
        previous_status: Option<Status>,
        summary: Option<String>,
    ) {
        let Some(hooks) = self.hooks.get() else {
            return;
        };
        let task = self.tasks.get(id).await.ok().flatten();
        hooks.on_task_event(opensecond_plugin_sdk::TaskLifecycleEvent {
            task_id: id,
            kind,
            status: task.as_ref().map(|t| t.status),
            previous_status,
            title: task.map(|t| t.title),
            summary,
            occurred_at: self.now(),
        });
    }

    pub(super) fn emit_plugin_task_snapshot(
        &self,
        task: &Task,
        kind: opensecond_plugin_sdk::TaskLifecycleKind,
        previous_status: Option<Status>,
        summary: Option<String>,
    ) {
        let Some(hooks) = self.hooks.get() else {
            return;
        };
        hooks.on_task_event(opensecond_plugin_sdk::TaskLifecycleEvent {
            task_id: task.id,
            kind,
            status: Some(task.status),
            previous_status,
            title: Some(task.title.clone()),
            summary,
            occurred_at: self.now(),
        });
    }

    pub(super) async fn maybe_rollup(
        &self,
        id: TaskId,
        trigger: api::node::RollupTrigger,
        summary_hint: &str,
    ) {
        let Some(nodes) = self.nodes.get() else {
            return;
        };
        if let Err(error) = nodes.rollup_for_task(id, trigger, summary_hint).await {
            tracing::warn!(task = id.get(), %error, "node roll-up failed");
        }
    }

    /// Lets `taker` take the person's answers on tasks first, after the areas handed them
    /// before it: the first that takes an answer ends its handling (each one before it heard
    /// it too).
    pub fn hand_answers_to(&self, taker: Arc<dyn AnswerTaker>) {
        self.answers
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(taker);
    }

    fn takers(&self) -> Vec<Arc<dyn AnswerTaker>> {
        self.answers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Whether an area the answers go to took the person's `choice` on `id`.
    async fn answer_taken(&self, id: TaskId, choice: &str) -> bool {
        for taker in self.takers() {
            if taker.decide(id, choice).await {
                return true;
            }
        }
        false
    }

    /// Whether an area the answers go to took the person's reply `text` on `id`.
    async fn reply_taken(&self, id: TaskId, text: &str) -> bool {
        for taker in self.takers() {
            if taker.message(id, text).await {
                return true;
            }
        }
        false
    }

    /// Returns the assigned agent id for `id`, if the task is assigned to an agent.
    pub async fn assignee_agent_id(&self, id: TaskId) -> Option<opensecond_core::agents::AgentId> {
        self.tasks
            .assignee_of_task(id)
            .await
            .ok()
            .flatten()
            .and_then(|(_, assignee)| assignee.agent_id().cloned())
    }

    /// A task's status; none when there is no such task.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn status_of(&self, id: TaskId) -> Result<Option<Status>, TaskError> {
        Ok(self.tasks.get(id).await?.map(|task| task.status))
    }

    /// The assistant or one of its sessions changed `ids` with `task_update` or `task_progress`:
    /// their stall clock starts again now. Kept in this process only (such a change writes no
    /// line to the task's history; one that does is read from there).
    pub fn worked_on(&self, ids: &[TaskId]) {
        let now = self.now();
        if let Ok(mut worked) = self.worked.lock() {
            for id in ids {
                worked.insert(*id, now);
            }
        }
    }

    /// The model a task's sessions run on, when it names one; none for a task without one, or
    /// no such task.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn model_of(&self, id: TaskId) -> Result<Option<String>, TaskError> {
        Ok(self
            .tasks
            .get(id)
            .await?
            .and_then(|task| task.model)
            .filter(|model| !model.is_empty()))
    }

    /// A subtask's parent; none for a task without one, or no such task.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn parent_of(&self, id: TaskId) -> Result<Option<TaskId>, TaskError> {
        Ok(self.tasks.get(id).await?.and_then(|task| task.parent))
    }

    /// Dates done task `id`'s finish `at`, the moment it really happened (a walk logged from the
    /// phone's day); false when there is no such task or it isn't done.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn done_on(&self, id: TaskId, at: Timestamp) -> Result<bool, TaskError> {
        Ok(self.tasks.done_on(id, at).await?)
    }

    /// A task's history, oldest first.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn history_of(
        &self,
        id: TaskId,
    ) -> Result<Vec<opensecond_db::HistoryLine>, TaskError> {
        Ok(self.tasks.history(id).await?)
    }

    /// The server's time zone.
    #[must_use]
    pub fn zone(&self) -> &TimeZone {
        &self.zone
    }

    /// The findings filed under a scan.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn findings_of(&self, scan: TaskId) -> Result<Vec<Task>, TaskError> {
        Ok(self.tasks.findings(scan).await?)
    }

    fn now(&self) -> Timestamp {
        self.clock.now()
    }

    fn iso(&self) -> String {
        timestamp_to_api(self.now()).as_str().to_owned()
    }

    /// Tells the owner's assistant `text` in Main, news about no one task (a project, the
    /// plan), once per `key` when one is given.
    async fn tell(&self, kind: &str, text: String, key: Option<String>) -> Result<(), TaskError> {
        self.tell_in(RoomId::MAIN, kind, text, key)
            .await
            .map(|_| ())
    }

    /// Tells whoever `task` is for about it, once per `key` when one is given: the owner's
    /// assistant in Main (`text`) for the owner's task; for a configured agent's task, that
    /// agent in its own room, a neutral line saying the task `agent_news` (naming only the
    /// agent's own tools), never Main, so nothing of an agent's task (its title, what its worker
    /// wrote) reaches the owner's session; nobody for a task no one owns. Whether it was told
    /// now (`false`: its key was used already, or nobody is told).
    async fn tell_about(
        &self,
        task: &Task,
        kind: &str,
        text: String,
        agent_news: &str,
        key: Option<String>,
    ) -> Result<bool, TaskError> {
        self.tell_about_as(task, kind, text, agent_news, key, false)
            .await
    }

    /// [`Self::tell_about`], the event stored as already read when `handled`: kept for the
    /// record (and its key used), but nobody is woken for it.
    async fn tell_about_as(
        &self,
        task: &Task,
        kind: &str,
        text: String,
        agent_news: &str,
        key: Option<String>,
        handled: bool,
    ) -> Result<bool, TaskError> {
        match scope::task_owner(&self.tasks, &self.agents, task.id).await? {
            TaskOwner::Owner => {
                self.tell_in_as(RoomId::MAIN, kind, text, key, handled)
                    .await
            }
            TaskOwner::Agent(agent) => {
                let news = format!(
                    "Your task {} \"{}\" {agent_news}. Read it with tasks (its id) if you need to.",
                    task.key(),
                    task.title
                );
                self.tell_in_as(
                    agent.dm_room_id.unwrap_or(RoomId::MAIN),
                    kind,
                    news,
                    key,
                    handled,
                )
                .await
            }
            TaskOwner::Orphaned => {
                tracing::info!(task = %task.key(), "a task no one owns: nobody is told");
                Ok(false)
            }
        }
    }

    /// Adds `text` as a `kind` event in `room`, once per `key` when one is given; whether it
    /// was added now.
    async fn tell_in(
        &self,
        room: RoomId,
        kind: &str,
        text: String,
        key: Option<String>,
    ) -> Result<bool, TaskError> {
        self.tell_in_as(room, kind, text, key, false).await
    }

    /// Resolves `start` (a channel or task thread room) up through task thread parents to the
    /// hosting owner channel, if that channel exists, is unarchived, and is not owned by a
    /// configured agent.
    async fn resolve_owner_channel(&self, start: RoomId) -> Result<Option<RoomId>, DbError> {
        let mut current = start;
        for _ in 0..8 {
            let Some(room) = self.rooms.get(current).await? else {
                return Ok(None);
            };
            if room.task.is_none() {
                let is_main = self
                    .agents
                    .by_dm_room(room.id)
                    .await?
                    .is_none_or(|a| a.id.is_main());
                return Ok((room.archived_at.is_none() && is_main).then_some(room.id));
            }
            let Some(parent) = room.parent else {
                return Ok(None);
            };
            current = parent;
        }
        Ok(None)
    }

    /// The owner room that should receive wakes for `task`: its channel (`task.room`), else its
    /// task thread's hosting channel, else its project's room, else Main.
    pub(super) async fn owner_task_room(&self, task: &Task) -> Result<RoomId, DbError> {
        if let Some(room) = task.room
            && let Some(channel) = self.resolve_owner_channel(room).await?
        {
            return Ok(channel);
        }
        if let Some(thread) = self.rooms.of_task(task.id).await?
            && let Some(channel) = self.resolve_owner_channel(thread.id).await?
        {
            return Ok(channel);
        }
        match task.pid {
            Some(project) => self.project_room(project).await,
            None => Ok(RoomId::MAIN),
        }
    }

    /// [`Self::tell_in`], the event stored as already read when `handled`.
    async fn tell_in_as(
        &self,
        room: RoomId,
        kind: &str,
        text: String,
        key: Option<String>,
        handled: bool,
    ) -> Result<bool, TaskError> {
        let mut event = NewEvent::new(room, kind, text);
        event.key = key;
        event.handled = handled;
        Ok(self.events.add(event, self.now()).await?.is_some())
    }

    async fn task(&self, id: TaskId) -> Result<Task, TaskError> {
        self.tasks
            .get(id)
            .await?
            .ok_or_else(|| TaskRefusal::NoTask(id).into())
    }

    /// Tasks as the contract writes them: with their project's name, rollup, artifacts (the
    /// files still there) and live state, and their board place when `board` has them.
    async fn shape(
        &self,
        tasks: &[Task],
        board: Option<&Board>,
    ) -> Result<Vec<api::tasks::Issue>, TaskError> {
        let family = self.tasks.family().await?;
        self.shape_with(tasks, board, &family).await
    }

    /// Returns the subset of `tasks` that genuinely have a live active run right now
    /// (starting worker, active worker process, open live runner session turn, active
    /// non-expired watch, or active detached unit). Never treats bare DB `status == "working"`
    /// as running.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading runs, threads, or watch settings fails.
    pub async fn live_running_task_ids(&self, tasks: &[Task]) -> Result<BTreeSet<TaskId>, DbError> {
        let candidates: Vec<Task> = tasks
            .iter()
            .filter(|t| matches!(t.status, Status::Todo | Status::Working) && !t.finding)
            .cloned()
            .collect();
        if candidates.is_empty() {
            return Ok(BTreeSet::new());
        }
        let candidate_ids: Vec<TaskId> = candidates.iter().map(|t| t.id).collect();
        let mut records = Records::new();
        let (at_work, active_watches) = tokio::try_join!(
            self.at_work(&candidate_ids, &mut records),
            self.load_active_watches(&candidates),
        )?;
        let mut running = BTreeSet::new();
        for t in &candidates {
            let live_worker = t
                .worker
                .as_deref()
                .is_some_and(|unit| self.workers.working(t.id, unit).is_some());
            let live_runner = t.status == Status::Working
                && t.runner
                    .as_deref()
                    .is_some_and(|r| is_active_runner_for(r, &active_watches));
            if self.workers.is_starting(t.id)
                || at_work.contains_key(&t.id)
                || live_worker
                || live_runner
            {
                running.insert(t.id);
            }
        }
        Ok(running)
    }

    async fn load_active_watches(
        &self,
        tasks: &[Task],
    ) -> Result<BTreeMap<i64, api::wake::Watch>, DbError> {
        let needs_watches = tasks.iter().any(|t| {
            t.status == Status::Working
                && t.runner.as_deref().is_some_and(|r| r.starts_with("watch:"))
        });
        if !needs_watches {
            return Ok(BTreeMap::new());
        }
        let now_iso = timestamp_to_api(self.now());
        Ok(self
            .settings
            .get(&WATCHES)
            .await?
            .unwrap_or_default()
            .into_iter()
            .filter(|w| w.until.as_str() > now_iso.as_str())
            .map(|w| (w.id, w))
            .collect())
    }

    async fn load_artifacts_with_existence(
        &self,
        ids: &[TaskId],
    ) -> Result<
        (
            BTreeMap<TaskId, Vec<opensecond_db::StoredArtifact>>,
            BTreeSet<String>,
        ),
        DbError,
    > {
        let artifacts = self.artifacts.of(ids).await?;
        // Check file existence in one blocking batch instead of hundreds of task spawns.
        let files: Vec<String> = artifacts
            .values()
            .flatten()
            .filter(|a| a.kind != "link" && a.kind != opensecond_db::X_REPLY)
            .map(|a| a.reference.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let there = if files.is_empty() {
            BTreeSet::new()
        } else {
            tokio::task::spawn_blocking(move || {
                files
                    .into_iter()
                    .filter(|reference| std::path::Path::new(reference).exists())
                    .collect::<BTreeSet<_>>()
            })
            .await
            .unwrap_or_default()
        };
        Ok((artifacts, there))
    }

    async fn load_agent_task_origins(
        &self,
    ) -> Result<
        (
            Vec<opensecond_core::agents::Agent>,
            BTreeMap<RoomId, String>,
            BTreeMap<RoomId, String>,
            BTreeMap<TaskId, RoomId>,
        ),
        DbError,
    > {
        let all_agents = self.agents.list().await?;
        let agent_rooms: BTreeMap<RoomId, String> = all_agents
            .iter()
            .filter(|agent| !agent.id.is_main())
            .filter_map(|agent| agent.dm_room_id.map(|r| (r, agent.name.clone())))
            .collect();
        let agent_room_ids: BTreeMap<RoomId, String> = all_agents
            .iter()
            .filter(|agent| !agent.id.is_main())
            .filter_map(|agent| agent.dm_room_id.map(|r| (r, agent.id.as_str().to_owned())))
            .collect();
        let room_ids: Vec<RoomId> = agent_rooms.keys().copied().collect();
        let made_in = self.tasks.made_in(&room_ids).await?;
        Ok((all_agents, agent_rooms, agent_room_ids, made_in))
    }

    async fn load_shape_inputs(
        &self,
        tasks: &[Task],
        family: &Family,
    ) -> Result<ShapeInputs, TaskError> {
        // Box the fan-out future so callers of `shape_with` do not carry the full join frame.
        Box::pin(async move {
            let ids: Vec<TaskId> = tasks.iter().map(|t| t.id).collect();
            let (
                projects_res,
                artifacts_res,
                lives_res,
                asked_res,
                sends_res,
                plans_raw_res,
                thread_rooms_res,
                agents_made_res,
                active_watches_res,
            ) = tokio::join!(
                self.projects.list(),
                self.load_artifacts_with_existence(&ids),
                self.lives(tasks, family),
                self.asked_for(tasks, family),
                self.send_results(),
                async {
                    if self.task_plans {
                        self.tasks.plans(&ids).await
                    } else {
                        Ok(BTreeMap::new())
                    }
                },
                self.rooms.of_tasks(&ids),
                self.load_agent_task_origins(),
                self.load_active_watches(tasks),
            );
            let names = projects_res?.into_iter().map(|p| (p.id, p.name)).collect();
            let (artifacts, there) = artifacts_res?;
            let (all_agents, agent_rooms, agent_room_ids, made_in) = agents_made_res?;
            Ok(ShapeInputs {
                names,
                artifacts,
                there,
                lives: lives_res?,
                asked: asked_res?,
                sends: sends_res?,
                plans_raw: plans_raw_res?,
                thread_rooms: thread_rooms_res?,
                all_agents,
                agent_rooms,
                agent_room_ids,
                made_in,
                active_watches: active_watches_res?,
            })
        })
        .await
    }

    async fn shape_with(
        &self,
        tasks: &[Task],
        board: Option<&Board>,
        family: &Family,
    ) -> Result<Vec<api::tasks::Issue>, TaskError> {
        let mut inputs = self.load_shape_inputs(tasks, family).await?;
        let running: BTreeSet<TaskId> = inputs
            .lives
            .iter()
            .filter(|(id, (live, _))| {
                live.state == live::LiveState::Running || self.workers.is_starting(**id)
            })
            .map(|(id, _)| *id)
            .collect();
        let mut plans: BTreeMap<TaskId, api::task_plan::PlanSummary> = inputs
            .plans_raw
            .iter()
            .map(|(id, stored)| (*id, plan::summary(stored, running.contains(id))))
            .collect();
        let supervision_tree = projection::build_agent_tree_from_core(&inputs.all_agents);
        let name_to_id: BTreeMap<String, String> = inputs
            .all_agents
            .iter()
            .filter(|agent| !agent.id.is_main())
            .map(|agent| (agent.name.clone(), agent.id.as_str().to_owned()))
            .collect();
        let now = self.now();
        let today = now.to_zoned_datetime(self.zone.clone()).date();
        let mut issues = Vec::with_capacity(tasks.len());
        for t in tasks {
            let (requested, requested_by) = inputs.asked.get(&t.id).cloned().unwrap_or_default();
            let shown = inputs.artifacts.get(&t.id).map_or_default(|list| {
                list.iter()
                    .filter(|a| {
                        a.kind == "link"
                            || a.kind == opensecond_db::X_REPLY
                            || inputs.there.contains(&a.reference)
                    })
                    .map(shape::artifact)
                    .collect()
            });
            let mut issue = shape::issue(
                t,
                shape::Extras {
                    project: t.pid.and_then(|pid| inputs.names.get(&pid).cloned()),
                    sub: family.rollup(t.id),
                    artifacts: shown,
                    live: inputs.lives.remove(&t.id).map(|(live, _)| live),
                    scored: board.and_then(|b| b.scores.get(&t.id).copied()),
                    requested,
                    requested_by,
                    send: inputs.sends.get(&t.id.get().to_string()).map(send_to_api),
                    plan: plans.remove(&t.id),
                    thread_room: inputs.thread_rooms.get(&t.id).map(|r| room_to_api(r.id)),
                    agent: t
                        .assignee_agent_id
                        .as_ref()
                        .filter(|id| !id.is_main())
                        .and_then(|id| {
                            inputs
                                .all_agents
                                .iter()
                                .find(|a| a.id == *id)
                                .map(|a| a.name.clone())
                        })
                        .or_else(|| {
                            inputs
                                .made_in
                                .get(&t.id)
                                .and_then(|room| inputs.agent_rooms.get(room))
                                .cloned()
                        }),
                    assignee_agent_id: t
                        .assignee_agent_id
                        .as_ref()
                        .map(|id| id.as_str().to_owned())
                        .or_else(|| {
                            inputs
                                .made_in
                                .get(&t.id)
                                .and_then(|room| inputs.agent_room_ids.get(room))
                                .cloned()
                        })
                        .or_else(|| {
                            (t.owner == Owner::Assistant)
                                .then(|| opensecond_core::agents::AgentId::MAIN.as_str().to_owned())
                        }),
                },
                now,
                today,
            );
            self.enrich_issue_live(t, &mut issue, &inputs.active_watches)
                .await;
            projection::apply_issue_projection(&supervision_tree, &name_to_id, &mut issue, now);
            issues.push(issue);
        }
        Ok(issues)
    }

    async fn enrich_issue_live(
        &self,
        t: &Task,
        issue: &mut api::tasks::Issue,
        active_watches: &BTreeMap<i64, api::wake::Watch>,
    ) {
        if self.workers.is_starting(t.id) {
            let doing = self
                .workers
                .doing(t.id)
                .or_else(|| Some("Starting worker…".to_owned()));
            let live = issue
                .live
                .get_or_insert_with(|| bare_task_live(api::task_live::LiveState::Running));
            live.state = api::task_live::LiveState::Running;
            live.doing = doing;
            live.idle = None;
            issue.section = Some(filter::state_of(issue));
        } else if let Some(live) = issue.live.as_mut()
            && live.state == api::task_live::LiveState::Running
        {
            // A worker's line, else the line of the runner session whose turn runs it: a task
            // worked by a session shows what that session does, as a worker's does (ADR 0044).
            let session_doing = match live.run.as_ref().filter(|run| !run.worker) {
                Some(run) => self
                    .threads
                    .get(run.machine.as_str(), &run.thread)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|thread| thread.doing),
                None => None,
            };
            live.doing = self.workers.doing(t.id).or(session_doing);
        } else if t.status == Status::Working
            && issue.live.as_ref().is_none_or(|l| l.run.is_none())
            && t.runner.is_some()
        {
            apply_active_runner(t, issue, active_watches);
        } else if t.owner == Owner::Assistant
            && !t.tracked
            && !t.finding
            && matches!(t.status, Status::Todo | Status::Working)
            && !issue.live.as_ref().is_some_and(|l| {
                matches!(
                    l.state,
                    api::task_live::LiveState::Running
                        | api::task_live::LiveState::Queued
                        | api::task_live::LiveState::Waiting
                        | api::task_live::LiveState::Done
                        | api::task_live::LiveState::Canceled
                        | api::task_live::LiveState::Held
                        | api::task_live::LiveState::Scheduled
                ) || (l.state == api::task_live::LiveState::Between
                    && (l.waiting_on.is_some() || l.blocked))
            })
        {
            let mut idle = self.workers.idle_reason(t).await;
            if idle
                .as_ref()
                .is_some_and(|reason| reason.code == api::task_live::IdleCode::NoBrief)
            {
                let has_run_history = issue.live.as_ref().is_some_and(|l| l.last.is_some());
                let has_linked_session = !self
                    .linked_sessions(t.id)
                    .await
                    .unwrap_or_default()
                    .is_empty();
                if has_run_history || has_linked_session {
                    idle = None;
                }
            }
            if let Some(live) = issue.live.as_mut() {
                live.idle = idle;
            }
        }
    }

    /// Each of `tasks`' live state, with the last run that ended on it. Only a run with a
    /// process behind it, and a worker that runs, is work going on; the run at work carries its
    /// session's title (a worker's: its task's) on a server that keeps plans.
    ///
    /// With plans: the stall clock counts the assistant's last change to the task
    /// ([`opensecond_db::TaskStore::last_worked`]); a parent whose subtask (at any depth, from
    /// `family`) runs or is between turns is between turns, waiting on that subtask, not
    /// stalled; and the alarm shows only once the assistant was woken for the stall
    /// ([`live::ALARM_AFTER`] after its wake).
    async fn lives(
        &self,
        tasks: &[Task],
        family: &Family,
    ) -> Result<BTreeMap<TaskId, (live::Live, Option<live::Run>)>, DbError> {
        let plans = self.stall_after.is_some();
        let under = if plans {
            Self::open_under(tasks, family)
        } else {
            Vec::new()
        };
        let kids = self.tasks.many(&under).await?;
        let every: Vec<&Task> = tasks.iter().chain(kids.iter()).collect();
        let ids: Vec<TaskId> = every.iter().map(|t| t.id).collect();
        let runs = self.runs.latest(&ids).await?;
        let mut records = Records::new();
        let at_work = self.at_work(&ids, &mut records).await?;
        let worked = if plans {
            self.last_worked(&ids).await?
        } else {
            BTreeMap::new()
        };
        let parent_ids: Vec<TaskId> = every
            .iter()
            .filter_map(|t| t.parent)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let parents: BTreeMap<TaskId, Task> = self
            .tasks
            .many(&parent_ids)
            .await?
            .into_iter()
            .map(|t| (t.id, t))
            .collect();
        let now = self.now();
        let mut lives: BTreeMap<TaskId, (live::Live, Option<live::Run>)> = every
            .iter()
            .map(|t| {
                let (_, last) = runs.get(&t.id).cloned().unwrap_or_default();
                let open = at_work.get(&t.id);
                let gone = t
                    .worker
                    .as_deref()
                    .is_some_and(|unit| self.workers.working(t.id, unit).is_none());
                let as_is = if gone {
                    std::borrow::Cow::Owned(Task {
                        worker: None,
                        ..(*t).clone()
                    })
                } else {
                    std::borrow::Cow::Borrowed(*t)
                };
                let mut live = live_of(
                    &as_is,
                    open,
                    last.as_ref(),
                    t.parent.and_then(|p| parents.get(&p)),
                    now,
                    self.stall_after,
                    worked.get(&t.id).copied(),
                );
                if let Some(run) = &mut live.run
                    && plans
                {
                    run.title = if run.worker {
                        Some(t.title.clone())
                    } else {
                        records
                            .get(&(run.machine.clone(), run.thread.clone()))
                            .and_then(|record| record.as_ref())
                            .map(|record| record.title.clone())
                            .filter(|title| !title.is_empty())
                    };
                }
                (t.id, (live, last))
            })
            .collect();
        if plans {
            Self::held_by_subtasks(&every, family, &mut lives);
            self.finished_plans_wait(&mut lives, now).await?;
            self.alarm_after_a_wake(&mut lives, now).await?;
        }
        Ok(tasks
            .iter()
            .filter_map(|t| lives.remove(&t.id).map(|live| (t.id, live)))
            .collect())
    }

    /// The open subtasks, at any depth, of `tasks` that aren't among them (findings left out).
    fn open_under(tasks: &[Task], family: &Family) -> Vec<TaskId> {
        let listed: BTreeSet<TaskId> = tasks.iter().map(|t| t.id).collect();
        tasks
            .iter()
            .flat_map(|t| family.descendants(t.id))
            .filter(|id| !listed.contains(id))
            .filter(|id| {
                family.get(*id).is_some_and(|light| {
                    !light.finding && !matches!(light.status, Status::Done | Status::Canceled)
                })
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// When the assistant or its sessions last changed each of `ids`: its history's last line
    /// of theirs ([`opensecond_db::TaskStore::last_worked`]) or a change in this process that
    /// wrote none ([`Self::worked_on`]), the later.
    async fn last_worked(&self, ids: &[TaskId]) -> Result<BTreeMap<TaskId, Timestamp>, DbError> {
        let mut worked = self.tasks.last_worked(ids).await?;
        if let Ok(changed) = self.worked.lock() {
            for id in ids {
                if let Some(at) = changed.get(id) {
                    let entry = worked.entry(*id).or_insert(*at);
                    *entry = (*entry).max(*at);
                }
            }
        }
        Ok(worked)
    }

    /// A stalled task with a subtask (at any depth) that runs, is queued or is between turns is
    /// between turns itself, waiting on that subtask (`T-14 "its title"`), since its since:
    /// its work goes on there, and the subtask wakes the assistant for its own stall.
    fn held_by_subtasks(
        every: &[&Task],
        family: &Family,
        lives: &mut BTreeMap<TaskId, (live::Live, Option<live::Run>)>,
    ) {
        let busy = |live: &live::Live| {
            matches!(
                live.state,
                live::LiveState::Running | live::LiveState::Queued | live::LiveState::Between
            )
        };
        let titles: BTreeMap<TaskId, &Task> = every.iter().map(|t| (t.id, *t)).collect();
        let held: Vec<(TaskId, live::Live)> = lives
            .iter()
            .filter(|(_, (live, _))| live.state == live::LiveState::Stalled)
            .filter_map(|(id, (live, _))| {
                let (kid, kid_live) = family.descendants(*id).into_iter().find_map(|kid| {
                    lives
                        .get(&kid)
                        .filter(|(kid_live, _)| busy(kid_live))
                        .map(|(kid_live, _)| (kid, kid_live))
                })?;
                let named = titles.get(&kid).map_or_else(
                    || kid.key(),
                    |kid_task| format!("{} \"{}\"", kid.key(), kid_task.title),
                );
                Some((
                    *id,
                    live::Live {
                        since: kid_live.since,
                        last: live.last.clone(),
                        waiting_on: Some(named),
                        ..live::Live::bare(live::LiveState::Between)
                    },
                ))
            })
            .collect();
        for (id, live) in held {
            if let Some(entry) = lives.get_mut(&id) {
                entry.0 = live;
            }
        }
    }

    /// The alarm of a stalled task shows only once its assistant was woken for this stall and
    /// [`live::ALARM_AFTER`] has gone by since: not for a stall recorded as told without a wake.
    /// A stalled task whose plan is all done is between turns until its stall clock runs out
    /// ([`live::finished_plan_waits`]): its close is on the way.
    async fn finished_plans_wait(
        &self,
        lives: &mut BTreeMap<TaskId, (live::Live, Option<live::Run>)>,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let Some(after) = self.stall_after else {
            return Ok(());
        };
        let stalled: Vec<TaskId> = lives
            .iter()
            .filter(|(_, (live, _))| live.state == live::LiveState::Stalled)
            .map(|(id, _)| *id)
            .collect();
        if stalled.is_empty() {
            return Ok(());
        }
        for (id, stored) in self.tasks.plans(&stalled).await? {
            if let Some((live, _)) = lives.get_mut(&id) {
                let glance = opensecond_core::task::plan::summary(&stored.steps);
                live::finished_plan_waits(live, glance.done, glance.total, now, after);
            }
        }
        Ok(())
    }

    async fn alarm_after_a_wake(
        &self,
        lives: &mut BTreeMap<TaskId, (live::Live, Option<live::Run>)>,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let keys: Vec<String> = lives
            .iter()
            .filter(|(_, (live, _))| live.alarm)
            .map(|(id, (_, last))| stalls::stall_key(*id, last.as_ref()))
            .collect();
        let woken = self.events.told_at(stalls::STALLED, &keys).await?;
        for (id, (live, last)) in lives.iter_mut() {
            if live.alarm {
                live.alarm = woken
                    .get(&stalls::stall_key(*id, last.as_ref()))
                    .and_then(|at| at.checked_add(live::ALARM_AFTER).ok())
                    .is_some_and(|alarm| now >= alarm);
            }
        }
        Ok(())
    }

    /// For each of `tasks` with one, the open run with a process behind it now
    /// ([`Self::run_now`]): a started one before a queued one, the newest first. `records`
    /// keeps the sessions' records read.
    async fn at_work(
        &self,
        tasks: &[TaskId],
        records: &mut Records,
    ) -> Result<BTreeMap<TaskId, live::Run>, DbError> {
        let open = self.runs.open_of(tasks).await?;
        let every: Vec<live::Run> = open.values().flatten().cloned().collect();
        let imported = self.runs.imported(&every).await?;
        let mut found = BTreeMap::new();
        for (task, runs) in open {
            let mut best = None;
            for run in runs {
                if !self
                    .run_now(&run, imported.contains(&run.id), records)
                    .await?
                    .live
                {
                    continue;
                }
                if run.started.is_some() {
                    best = Some(run);
                    break;
                }
                best.get_or_insert(run);
            }
            if let Some(run) = best {
                found.insert(task, run);
            }
        }
        Ok(found)
    }

    /// What is behind `run` now. A thread's open run is live while its session's record (kept
    /// from the runners' events) says it is queued or running, or says a status the server
    /// doesn't know (as the sweep reads it); the account is the record's. A worker's open run is
    /// live while its worker runs in this server, on the account it runs on; an `imported` one
    /// never is, its worker having run in the other installation. `records` keeps the records
    /// read, by machine and session.
    async fn run_now(
        &self,
        run: &live::Run,
        imported: bool,
        records: &mut Records,
    ) -> Result<RunNow, DbError> {
        match run.kind {
            live::RunKind::Thread => {
                let key = (run.machine.clone(), run.thread.clone());
                let record = if let Some(record) = records.get(&key) {
                    record.clone()
                } else {
                    let record = self.threads.get(&run.machine, &run.thread).await?;
                    records.insert(key, record.clone());
                    record
                };
                Ok(RunNow {
                    live: run.ended.is_none()
                        && record.as_ref().is_some_and(|thread| {
                            matches!(
                                thread.status,
                                ThreadStatus::Queued
                                    | ThreadStatus::Running
                                    | ThreadStatus::Other(_)
                            )
                        }),
                    account: record.and_then(|thread| thread.account),
                })
            }
            live::RunKind::Worker => {
                let now = match run.task {
                    Some(task) if run.ended.is_none() && !imported => {
                        self.workers.working(task, &run.thread)
                    }
                    _ => None,
                };
                Ok(RunNow {
                    live: now.is_some(),
                    account: now.and_then(|now| now.account),
                })
            }
        }
    }

    /// Who asked for each of `tasks`: the person's request and someone else's, each its own or
    /// else its nearest ancestor's that has one.
    async fn asked_for(
        &self,
        tasks: &[Task],
        family: &Family,
    ) -> Result<BTreeMap<TaskId, Asked>, TaskError> {
        let ancestors: BTreeMap<TaskId, Vec<TaskId>> = tasks
            .iter()
            .filter(|t| t.requested.is_none() || t.requested_by.is_none())
            .map(|t| (t.id, family.ancestors(t.id)))
            .collect();
        let wanted: Vec<TaskId> = ancestors
            .values()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let above: BTreeMap<TaskId, Task> = self
            .tasks
            .many(&wanted)
            .await?
            .into_iter()
            .map(|t| (t.id, t))
            .collect();
        Ok(tasks
            .iter()
            .map(|t| {
                let line = ancestors.get(&t.id).map_or(&[][..], Vec::as_slice);
                let up = || line.iter().filter_map(|id| above.get(id));
                let requested = t
                    .requested
                    .as_deref()
                    .or_else(|| up().find_map(|a| a.requested.as_deref()))
                    .and_then(|text| parse_or_log(t.id, "requested", text));
                let requested_by = t
                    .requested_by
                    .as_deref()
                    .or_else(|| up().find_map(|a| a.requested_by.as_deref()))
                    .and_then(|text| parse_or_log(t.id, "requested_by", text));
                (t.id, (requested, requested_by))
            })
            .collect())
    }

    /// The person's last tap on each task's send card, by task id as text. A value that is not
    /// of its shape is logged and read as none, so the tasks still show.
    async fn send_results(&self) -> Result<BTreeMap<String, SendResult>, TaskError> {
        match self.settings.get_or(&RESULTS, BTreeMap::new()).await {
            Ok(results) => Ok(results),
            Err(DbError::Setting { key, source }) => {
                tracing::warn!(%key, %source, "the send taps are not of their shape");
                Ok(BTreeMap::new())
            }
            Err(error) => Err(error.into()),
        }
    }

    /// The task `id` as the contract writes it.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn issue(&self, id: TaskId) -> Result<Option<api::tasks::Issue>, TaskError> {
        let Some(task) = self.tasks.get(id).await? else {
            return Ok(None);
        };
        Ok(self.shape(&[task], None).await?.into_iter().next())
    }

    /// The active project matching `name` (case-insensitive), returning `(id, goal)`.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn active_project_named(
        &self,
        name: &str,
    ) -> Result<Option<(ProjectId, Option<opensecond_core::task::GoalId>)>, TaskError> {
        let target = name.to_lowercase();
        let projects = self.projects.list().await?;
        Ok(projects
            .into_iter()
            .find(|p| p.status == board::ProjectStatus::Active && p.name.to_lowercase() == target)
            .map(|p| (p.id, p.goal)))
    }

    /// Open, unparked, top-level non-finding tasks in `pid` as `(id, title)`, ordered by id.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn open_top_tasks_in_project(
        &self,
        pid: ProjectId,
    ) -> Result<Vec<(i64, String)>, TaskError> {
        Ok(self
            .tasks
            .open_top_in_project(pid, self.now())
            .await?
            .into_iter()
            .map(|(id, title)| (id.get(), title))
            .collect())
    }

    /// The board: every project's health, every listed task's score, and Today; with the
    /// listed tasks (canceled ones left out), the projects and the tree.
    async fn board(&self) -> Result<(Board, Vec<Task>, Vec<Project>, Family), TaskError> {
        let (board, listed, projects, family, _, _) = self.board_full().await?;
        Ok((board, listed, projects, family))
    }

    /// Like [`Self::board`], returning loaded `goals` and `goal_index` so `plan_state_for` and
    /// `report` reuse them instead of re-querying.
    async fn board_full(
        &self,
    ) -> Result<
        (
            Board,
            Vec<Task>,
            Vec<Project>,
            Family,
            Vec<api::tasks::Goal>,
            opensecond_core::task::compass::GoalIndex,
        ),
        TaskError,
    > {
        let now = self.now();
        let since = week_start(now, &self.zone);
        let (listed_res, projects_res, family_res, plan_goals_res, index_res) = tokio::join!(
            self.tasks.listed(since, now),
            self.projects.list(),
            self.tasks.family(),
            self.plan.goals(),
            self.goal_index(),
        );
        let listed_raw = listed_res?;
        let projects = projects_res?;
        let family = family_res?;
        let plan_goals = plan_goals_res?;
        let index = index_res?;
        let listed: Vec<Task> = listed_raw
            .into_iter()
            .filter(|t| t.status != Status::Canceled)
            .collect();
        let waits_below: BTreeSet<TaskId> = listed
            .iter()
            .filter(|t| family.rollup(t.id).is_some_and(|r| !r.waiting.is_empty()))
            .map(|t| t.id)
            .collect();
        let focus = Self::focus_with(&listed, &projects, &family, &plan_goals, &index);
        let board = board::board_with(
            &projects,
            &listed,
            &waits_below,
            now,
            &self.zone,
            FOCUS_HOURS,
            &focus,
        );
        Ok((board, listed, projects, family, plan_goals, index))
    }

    /// What the goals add to the board: each of `listed`'s best goal rank, from the goals it
    /// serves (its own, its Space's, its Channel's, its subtree's, and its legacy project's).
    fn focus_with(
        listed: &[Task],
        projects: &[Project],
        family: &Family,
        plan_goals: &[api::tasks::Goal],
        index: &opensecond_core::task::compass::GoalIndex,
    ) -> board::Focus {
        let ranks: BTreeMap<opensecond_core::task::GoalId, i32> = plan_goals
            .iter()
            .map(|g| (opensecond_core::task::GoalId::new(g.id.get()), g.rank))
            .collect();
        if ranks.is_empty() {
            return board::Focus::default();
        }
        let project_goal: BTreeMap<ProjectId, opensecond_core::task::GoalId> = projects
            .iter()
            .filter_map(|p| Some((p.id, p.goal?)))
            .collect();
        let served = compass::served(index, family, listed);
        board::Focus {
            goal_rank: listed
                .iter()
                .filter_map(|t| {
                    let legacy = t.pid.and_then(|pid| project_goal.get(&pid));
                    served
                        .get(&t.id)
                        .into_iter()
                        .flatten()
                        .chain(legacy)
                        .filter_map(|goal| ranks.get(goal))
                        .min()
                        .map(|rank| (t.id, *rank))
                })
                .collect(),
        }
    }

    /// Everything the state shows of the tasks and the plan.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn plan_state(&self) -> Result<PlanState, TaskError> {
        self.plan_state_for(false).await
    }

    /// Everything the state shows of the tasks and the plan, omitting finding details when
    /// `slim` is true.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn plan_state_for(&self, slim: bool) -> Result<PlanState, TaskError> {
        let (board, listed, projects, family, plan_goals, index) = self.board_full().await?;
        let (issues, spaces, area_trees) = tokio::try_join!(
            self.shape_with(&listed, Some(&board), &family),
            async { self.spaces.list().await.map_err(TaskError::from) },
            self.area_trees_for(None, slim),
        )?;
        let space_names: BTreeMap<i64, String> = spaces
            .into_iter()
            .map(|space| (space.id.get(), space.name))
            .collect();
        let lines: BTreeMap<ProjectId, &board::ProjectLine> =
            board.projects.iter().map(|l| (l.id, l)).collect();
        let api_projects: Vec<api::tasks::Project> = projects
            .iter()
            .map(|p| shape::project(p, lines.get(&p.id).copied()))
            .collect();
        let goal_of: BTreeMap<ProjectId, i64> = projects
            .iter()
            .filter_map(|p| Some((p.id, p.goal?.get())))
            .collect();
        let steps: Vec<&Task> = listed.iter().filter(|t| t.parent.is_none()).collect();
        let rank_of: BTreeMap<i64, i32> = plan_goals.iter().map(|g| (g.id.get(), g.rank)).collect();
        let served = compass::served(&index, &family, &listed);
        let (mut open, done, done_goals) = build_plan_todos(&steps, &goal_of, &served, &rank_of);
        let goals = attach_goal_weeks(plan_goals, &done, &done_goals);
        open.extend(done);
        let report = self
            .report(&api_projects, &goals, &family, &index, &space_names)
            .await?;
        let today_spaces = Self::today_spaces_with(&board.today, &listed, &space_names);
        Ok(PlanState {
            today_spaces,
            issues,
            today: board
                .today
                .iter()
                .map(|id| shape::task_to_api(*id))
                .collect(),
            projects: api_projects,
            goals,
            todos: open,
            week_start: Some(timestamp_to_api(week_start(self.now(), &self.zone))),
            areas: area_trees.iter().map(shape::area).collect(),
            report: Some(report),
        })
    }

    /// Today's tasks grouped by Space, in Today's order: each Space where its first task on
    /// Today comes, its tasks in Today's order. A task with no Space is the Personal Space's.
    fn today_spaces_with(
        today: &[TaskId],
        listed: &[Task],
        names: &BTreeMap<i64, String>,
    ) -> Vec<api::goals::TodaySpace> {
        if today.is_empty() {
            return Vec::new();
        }
        let space_of: BTreeMap<TaskId, i64> = listed
            .iter()
            .map(|t| {
                (
                    t.id,
                    t.space.unwrap_or(opensecond_core::SpaceId::PERSONAL).get(),
                )
            })
            .collect();
        let mut groups: Vec<api::goals::TodaySpace> = Vec::new();
        for id in today {
            let space = space_of
                .get(id)
                .copied()
                .unwrap_or(opensecond_core::SpaceId::PERSONAL.get());
            let task = shape::task_to_api(*id);
            if let Some(group) = groups.iter_mut().find(|g| g.space_id == space) {
                group.tasks.push(task);
            } else {
                groups.push(api::goals::TodaySpace {
                    space_id: space,
                    name: names.get(&space).cloned().unwrap_or_default(),
                    tasks: vec![task],
                });
            }
        }
        groups
    }

    /// The weekly report: the concern, each goal with the projects that moved it this week,
    /// the week's done top-level tasks, and how many were done in each of the last 8 weeks.
    async fn report(
        &self,
        projects: &[api::tasks::Project],
        goals: &[api::tasks::Goal],
        family: &Family,
        index: &opensecond_core::task::compass::GoalIndex,
        space_names: &BTreeMap<i64, String>,
    ) -> Result<api::plan::WeekReport, TaskError> {
        let start = week_start(self.now(), &self.zone);
        let week = SignedDuration::from_hours(24 * 7);
        let oldest = start - week * i32::try_from(REPORT_WEEKS.saturating_sub(1)).unwrap_or(0);
        let (done_ts, done, concern, since) = tokio::try_join!(
            async {
                self.tasks
                    .done_timestamps_between(oldest, start + week)
                    .await
                    .map_err(TaskError::from)
            },
            async { self.tasks.done_since(start).await.map_err(TaskError::from) },
            async { self.plan.concern().await.map_err(TaskError::from) },
            async { self.tasks.first_created().await.map_err(TaskError::from) },
        )?;
        let report_weeks = usize::try_from(REPORT_WEEKS).unwrap_or(0);
        let mut weeks = vec![0_u32; report_weeks];
        let mut starts = Vec::with_capacity(report_weeks);
        let mut bounds = Vec::with_capacity(report_weeks);
        for back in (0..REPORT_WEEKS).rev() {
            let from = start - week * i32::try_from(back).unwrap_or(0);
            bounds.push((from, from + week));
            starts.push(timestamp_to_api(from));
        }
        for ts in done_ts {
            for (idx, (from, to)) in bounds.iter().enumerate() {
                if ts >= *from && ts < *to {
                    weeks[idx] = weeks[idx].saturating_add(1);
                    break;
                }
            }
        }
        // A step counts toward a goal it serves through a linked Space, Channel or subtree too,
        // not only when it is tagged with it.
        let served = compass::served(index, family, &done);
        let moves_goal = |t: &Task, goal: api::ids::GoalId| {
            served.get(&t.id).is_some_and(|goals| {
                goals.contains(&opensecond_core::task::GoalId::new(goal.get()))
            })
        };
        let project_of = |t: &Task| {
            t.pid
                .and_then(|pid| projects.iter().find(|p| p.id.get() == pid.get()))
        };
        Ok(api::plan::WeekReport {
            concern,
            weeks,
            week_starts: Some(starts),
            since: since.map(timestamp_to_api),
            goals: goals
                .iter()
                .map(|g| api::plan::ReportGoal {
                    id: g.id,
                    title: g.title.clone(),
                    short: g.short.clone(),
                    done: u32::try_from(
                        done.iter()
                            .filter(|t| {
                                t.goal.is_some_and(|goal| goal.get() == g.id.get())
                                    || project_of(t).is_some_and(|p| p.goal == Some(g.id))
                                    || moves_goal(t, g.id)
                            })
                            .count(),
                    )
                    .unwrap_or(u32::MAX),
                    projects: projects
                        .iter()
                        .filter(|p| p.goal == Some(g.id))
                        .map(|p| api::plan::ReportProject {
                            id: p.id,
                            name: p.name.clone(),
                            done_week: p.done_week,
                            open: p.open,
                            health: p.health.clone(),
                        })
                        .collect(),
                })
                .collect(),
            done: done
                .iter()
                .take(30)
                .map(|t| api::plan::ReportDone {
                    id: shape::task_to_api(t.id),
                    title: t.title.clone(),
                    owner: t.owner.as_str().to_owned(),
                    project: project_of(t).map(|p| p.name.clone()),
                    space: t
                        .space
                        .and_then(|space| space_names.get(&space.get()).cloned()),
                })
                .collect(),
        })
    }

    /// Any task, done and canceled ones too, as the app searches and filters them.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn search(&self, query: &TasksQuery) -> Result<Vec<api::tasks::Issue>, TaskError> {
        let number = |text: &Option<String>| {
            text.as_deref()
                .and_then(|t| t.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite() && *n != 0.0)
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a limit or an id the app sends as a number, truncated"
        )]
        let whole = |n: f64| n.trunc() as i64;
        let mut search = TaskSearch::new(query.q.as_deref().unwrap_or_default())
            .limited(number(&query.limit).map(|n| u64::try_from(whole(n)).unwrap_or(0)));
        search.project = if query.project.as_deref() == Some("none") {
            Some(None)
        } else {
            number(&query.project).map(|n| Some(ProjectId::new(whole(n))))
        };
        search.area = number(&query.area).map(whole);
        search.statuses = query
            .status
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter_map(|word| Status::parse(word.trim()))
            .collect();
        search.owner = query.owner.as_deref().and_then(Owner::parse);
        search.closed = query.closed.as_deref() == Some("1");
        search.archived = query.archived.as_deref() == Some("1");
        search.space = number(&query.space_id).map(|n| opensecond_core::SpaceId::new(whole(n)));
        search.room = number(&query.channel_id).map(|n| RoomId::new(whole(n)));
        let found = self.tasks.search(&search).await?;
        self.shape(&found, None).await
    }

    /// Gives every task without a bounded Scope its own (ADR 0045); how many were made.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn ensure_all_scopes(&self) -> Result<usize, TaskError> {
        Ok(self.tasks.ensure_all_threads(self.now()).await?)
    }

    /// Ensures task `id` owns a bounded Thread room, returning it when present.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] or [`TaskError::Db`].
    pub async fn ensure_thread_room(
        &self,
        id: TaskId,
    ) -> Result<Option<opensecond_core::room::Room>, TaskError> {
        self.tasks.ensure_thread(id, self.now()).await?;
        Ok(self.rooms.of_task(id).await?)
    }

    /// Reads the raw domain [`Task`] record for `id`, if it exists.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn get_task_row(&self, id: TaskId) -> Result<Option<Task>, TaskError> {
        Ok(self.tasks.get(id).await?)
    }

    /// Underlying task store for atomic thread creation inside `CanonicalThreadService`.
    #[must_use]
    pub fn store(&self) -> &TaskStore {
        &self.tasks
    }

    /// Shapes the given tasks (by id) into [`api::tasks::Issue`] rows.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn issues_for(&self, ids: &[TaskId]) -> Result<Vec<api::tasks::Issue>, TaskError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = self.tasks.many(ids).await?;
        let family = self.tasks.family().await?;
        self.shape_with(&rows, None, &family).await
    }

    /// A task with everything its page shows.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn detail(&self, id: TaskId) -> Result<Option<api::task_page::TaskPage>, TaskError> {
        let Some(task) = self.tasks.get(id).await? else {
            return Ok(None);
        };
        // A task made before every task owned a bounded Scope gets its own now, so its page
        // always has a chat (`threadRoom`).
        self.tasks.ensure_thread(id, self.now()).await?;
        let family = self.tasks.family().await?;
        let subtasks = self.tasks.subtasks(id).await?;
        let findings = self.tasks.findings(id).await?;
        let mut shaped = self.shape_with(&[task], None, &family).await?.into_iter();
        let Some(task) = shaped.next() else {
            return Ok(None);
        };
        let history = self
            .tasks
            .history(id)
            .await?
            .into_iter()
            .map(|line| api::task_page::Moment {
                at: timestamp_to_api(line.at),
                who: line.who.as_str().to_owned(),
                text: line.text,
                kind: line.kind.map(|kind| kind.as_str().to_owned()),
                round: line.round,
            })
            .collect();
        let mut links = Vec::new();
        for link in self.links.of(id).await? {
            let thread = match (&link.machine, link.kind.as_str()) {
                (Some(machine), "thread") => self.threads.get(machine, &link.reference).await?,
                _ => None,
            };
            links.push(api::task_page::TaskLink {
                title: thread.as_ref().map_or_else(
                    || {
                        if link.kind == "thread" {
                            "A thread".to_owned()
                        } else {
                            link.reference.clone()
                        }
                    },
                    |t| t.title.clone(),
                ),
                status: thread
                    .as_ref()
                    .map(|t| t.status.as_str().to_owned())
                    .or_else(|| (link.kind == "thread").then(|| "unknown".to_owned())),
                at: thread.as_ref().map(|t| timestamp_to_api(t.updated_at)),
                line: thread
                    .as_ref()
                    .and_then(|t| t.last.as_deref())
                    .and_then(live::plain_line),
                kind: api::task_page::LinkKind::from(link.kind),
                reference: link.reference,
                machine: link.machine.map(api::ids::MachineId::new),
            });
        }
        let runs = self.page_runs(id).await?;
        let thread = self.thread_meta_of(id, &task).await?;
        let running = task
            .live
            .as_ref()
            .is_some_and(|l| matches!(l.state, api::task_live::LiveState::Running));
        Ok(Some(api::task_page::TaskPage {
            task,
            history,
            subtasks: self.shape_with(&subtasks, None, &family).await?,
            findings: self.shape_with(&findings, None, &family).await?,
            links,
            runs: Some(runs),
            sessions: Vec::new(),
            ultra_run: None,
            plan: self.plan_of_live(id, running).await?,
            thread,
        }))
    }

    async fn thread_meta_of(
        &self,
        id: TaskId,
        task: &api::tasks::Issue,
    ) -> Result<Option<api::task_thread::ThreadMeta>, TaskError> {
        let Some(row) = self.rooms.of_task(id).await? else {
            return Ok(None);
        };
        let parent_id = row.parent.unwrap_or(RoomId::MAIN);
        let parent_name = self
            .rooms
            .get(parent_id)
            .await?
            .map_or_else(|| "Main".to_owned(), |p| p.name);
        let anchor_preview = match row.anchor {
            Some(anchor_id) => self
                .messages
                .get(anchor_id)
                .await?
                .map(|m| preview(&m.text, 120))
                .filter(|s| !s.is_empty()),
            None => None,
        };
        let running = task
            .live
            .as_ref()
            .is_some_and(|l| matches!(l.state, api::task_live::LiveState::Running));
        Ok(Some(api::task_thread::ThreadMeta {
            room: room_to_api(row.id),
            parent: room_to_api(parent_id),
            parent_name,
            task: shape::task_to_api(id),
            anchor: row.anchor.map(message_to_api),
            anchor_preview,
            anchor_message: None,
            running,
        }))
    }

    /// A task's runs as its page lists them, newest first, 40 at most: each with the account
    /// it ran on, whether a process is behind it now, the session that shows it and whether it
    /// was imported.
    async fn page_runs(&self, id: TaskId) -> Result<Vec<api::task_page::Run>, TaskError> {
        let found = self.runs.of_task(id, 40).await?;
        let imported = self.runs.imported(&found).await?;
        let accounts = self.usage.all().await?;
        let mut records = Records::new();
        let mut now = Vec::with_capacity(found.len());
        for run in &found {
            now.push(
                self.run_now(run, imported.contains(&run.id), &mut records)
                    .await?,
            );
        }
        Ok(found
            .into_iter()
            .zip(now)
            .map(|(run, now)| {
                let imported = imported.contains(&run.id);
                let session = live::session_of(&run, imported).map(api::ids::SessionId::from);
                let clip = |text: Option<&str>, n: usize| {
                    text.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
                        .map(|t| t.chars().take(n).collect::<String>())
                        .filter(|t| !t.is_empty())
                };
                let asked = run.asked.as_deref().map(live::asked_text);
                let answer = run.last.as_deref().map(live::answer_text);
                api::task_page::Run {
                    id: api::ids::RunId::new(run.id.get()),
                    kind: run.kind.as_str().to_owned(),
                    // A runner session's title is its thread's, which the runners' area keeps:
                    // it waits for that area (a worker's run has none anyway).
                    title: None,
                    asked: clip(asked.as_deref(), 240),
                    answer: clip(answer.as_deref(), 280),
                    status: run
                        .last
                        .as_deref()
                        .and_then(live::parse_status)
                        .map(|s| s.raw)
                        .or(run.status_line),
                    requested: run.requested.map(timestamp_to_api),
                    started: run.started.map(timestamp_to_api),
                    ended: run.ended.map(timestamp_to_api),
                    outcome: run.outcome,
                    account: now
                        .account
                        .as_deref()
                        .filter(|id| !id.is_empty())
                        .map(|id| account_name_in(&accounts, &run.machine, id)),
                    live: now.live,
                    session,
                    imported,
                    machine: api::ids::MachineId::new(run.machine),
                    thread: run.thread,
                }
            })
            .collect())
    }

    /// A file a task produced, opened, and its content type, when it may be served: its path
    /// is resolved and checked again now, and the file opened is the one checked.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn artifact_file(
        &self,
        id: opensecond_core::task::ArtifactId,
    ) -> Result<Option<(tokio::fs::File, &'static str)>, TaskError> {
        let Some(found) = self.artifacts.get(id).await? else {
            return Ok(None);
        };
        if found.kind == "link" || found.kind == opensecond_db::X_REPLY {
            return Ok(None);
        }
        Ok(self.files.open(&found.reference).await)
    }

    /// The thumbnail of a picture or a video a task produced, made once.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn artifact_thumb(
        &self,
        id: opensecond_core::task::ArtifactId,
    ) -> Result<Option<std::path::PathBuf>, TaskError> {
        let Some(found) = self.artifacts.get(id).await? else {
            return Ok(None);
        };
        if !matches!(found.kind.as_str(), "image" | "video") {
            return Ok(None);
        }
        let Some(source) = self.files.resolve(&found.reference).await else {
            return Ok(None);
        };
        match self
            .files
            .thumbnail(id.get(), &source, found.kind == "video")
            .await
        {
            Ok(path) => Ok(Some(path)),
            Err(error) => {
                tracing::warn!(%error, artifact = id.get(), "no thumbnail");
                Ok(None)
            }
        }
    }

    /// Makes a task, as `by` asked; the person's own add is their request.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn create(&self, mut new: NewTask, by: Who) -> Result<Task, TaskError> {
        opensecond_core::task::check_lengths(Some(&new.title), new.body.as_deref())?;
        if by == Who::Person {
            new.requested = Some(self.requested());
        }
        let made = self.tasks.create(new, by, self.now()).await?;
        self.activity
            .note(format!("Task {}: {}", made.key(), made.title))
            .await?;
        self.emit_plugin_task_snapshot(
            &made,
            opensecond_plugin_sdk::TaskLifecycleKind::Created,
            None,
            None,
        );
        Ok(made)
    }

    fn requested(&self) -> String {
        serde_json::json!({ "at": self.iso(), "msg": null, "room": null }).to_string()
    }

    /// Changes a task, as `by` asked.
    ///
    /// Neutralizes legacy unguarded auto-Done paths (`Status::Done` direct writes,
    /// `progress >= total` auto-Done, and finding `Landed | Superseded` auto-Done) by routing
    /// completion requests through [`opensecond_db::WorkItemStore`].
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn update(
        &self,
        id: TaskId,
        change: TaskChange,
        by: Who,
        said: Option<&str>,
    ) -> Result<Task, TaskError> {
        self.update_with_actor(id, change, by, said, None).await
    }

    /// Applies `change` with an optional explicit [`WorkActor`](opensecond_core::work_item::WorkActor)
    /// for `DoD` audit attribution (`is_lead` and non-person `is_human_owner` flags are always
    /// cleared so callers can never self-elevate).
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    #[expect(
        clippy::too_many_lines,
        reason = "validates task changes, neutralizes legacy auto-Done paths, guards done exits, and routes Done through WorkItemStore"
    )]
    pub async fn update_with_actor(
        &self,
        id: TaskId,
        mut change: TaskChange,
        by: Who,
        said: Option<&str>,
        actor: Option<opensecond_core::work_item::WorkActor>,
    ) -> Result<Task, TaskError> {
        opensecond_core::task::check_lengths(
            change.title.as_deref(),
            change.body.as_ref().and_then(Option::as_deref),
        )?;
        let before = self.tasks.get(id).await?;
        let before_status = before.as_ref().map(|task| task.status);

        // Site 4: neutralize `settle_change()` `progress >= total` auto-Done.
        if change.status.is_none()
            && let Some(ref b) = before
            && let Some(progress) = change.progress
            && let Some(total) = change.total.or(b.total)
            && total != 0
            && progress >= total
        {
            change.status = Some(if b.status == Status::Todo {
                Status::Working
            } else {
                b.status
            });
        }

        // Site 5: neutralize `settle_change()` finding `Landed | Superseded` auto-Done.
        if change.status.is_none()
            && let Some(ref b) = before
            && b.finding
            && matches!(
                change.landed,
                Some(
                    opensecond_core::task::Landed::Landed
                        | opensecond_core::task::Landed::Superseded
                )
            )
        {
            change.status = Some(b.status);
        }

        // Guard direct `Done -> !Done` mutations on non-personal_todo work items.
        let leaving_done = before.as_ref().is_some_and(|b| {
            b.status == Status::Done
                && (change.status.is_some_and(|s| s != Status::Done)
                    || matches!(&change.action, Some(Some(a)) if !a.trim().is_empty())
                    || (b.finding
                        && change.status.is_none()
                        && change.landed.is_some_and(|l| l.status() != Status::Done)))
        });
        if leaving_done {
            let room_id = self.scope_of(id).await?;
            let is_personal = self
                .work_items
                .get(room_id)
                .await
                .map_err(|e| TaskError::refused(e.to_string()))?
                .is_some_and(|item| {
                    item.work_kind == opensecond_core::work_item::WorkKind::PersonalTodo
                });
            if !is_personal {
                return Err(TaskError::refused(
                    "cannot reopen or cancel a done work item directly; use revert-before-ship for unshipped items",
                ));
            }
        }

        // Site 2: route `Status::Done` through `WorkItemStore` DoD guards.
        if change.status == Some(Status::Done)
            && before_status != Some(Status::Done)
            && let Ok(room_id) = self.scope_of(id).await
        {
            let now = self.now();
            if by == Who::Person
                && actor
                    .as_ref()
                    .is_none_or(opensecond_core::work_item::WorkActor::is_verified_human_owner)
            {
                let resolved_actor = actor
                    .unwrap_or_else(|| opensecond_core::work_item::WorkActor::human_owner("owner"));
                self.work_items
                    .transition_stage(
                        opensecond_db::TransitionStageInput {
                            thread_id: room_id,
                            to: opensecond_core::work_item::WorkStatus::Done,
                            actor: resolved_actor,
                            reason: said.map(str::to_owned),
                            manual_close: true,
                            idempotency_key: None,
                        },
                        now,
                    )
                    .await
                    .map_err(|e| TaskError::refused(e.to_string()))?;
            } else {
                let resolved_actor = match actor {
                    Some(explicit) => opensecond_core::work_item::WorkActor {
                        is_human_owner: false,
                        is_lead: false,
                        ..explicit
                    },
                    None => opensecond_core::work_item::WorkActor::system(),
                };
                let resolution = self
                    .work_items
                    .resolve_done(
                        opensecond_db::ResolveDoneInput {
                            thread_id: room_id,
                            actor: resolved_actor,
                            manual_close: false,
                            reason: said.map(str::to_owned),
                            idempotency_key: None,
                        },
                        now,
                    )
                    .await
                    .map_err(|e| TaskError::refused(e.to_string()))?;
                if let opensecond_db::ResolveDoneOutcome::DemotedToInReview { .. } = resolution {
                    change.status = None;
                    if change.is_empty() {
                        return self
                            .tasks
                            .get(id)
                            .await?
                            .ok_or_else(|| TaskError::from(TaskRefusal::NoTask(id)));
                    }
                    let current_status = self
                        .tasks
                        .get(id)
                        .await?
                        .map_or(Status::Working, |t| t.status);
                    change.status = Some(current_status);
                }
            }
        }

        let updated = self.tasks.update(id, change, by, said, self.now()).await?;
        if before_status != Some(Status::Done) && updated.status == Status::Done {
            let hint = updated.last.as_deref().unwrap_or(&updated.title);
            self.maybe_rollup(id, api::node::RollupTrigger::Done, hint)
                .await;
        }
        let kind = if before_status.is_some() && before_status != Some(updated.status) {
            opensecond_plugin_sdk::TaskLifecycleKind::StatusChanged
        } else {
            opensecond_plugin_sdk::TaskLifecycleKind::Updated
        };
        self.emit_plugin_task_snapshot(&updated, kind, before_status, said.map(str::to_owned));
        Ok(updated)
    }

    /// Adds a trace line to a task's history; the files and links it names become its
    /// artifacts (`files` false: links only).
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn note(
        &self,
        id: TaskId,
        who: Who,
        text: &str,
        files: bool,
    ) -> Result<(), TaskError> {
        self.note_as(id, who, text, LineKind::Trace, files).await
    }

    /// [`Self::note`], of `kind`: `message` for the person's own words on the task.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn note_as(
        &self,
        id: TaskId,
        who: Who,
        text: &str,
        kind: LineKind,
        files: bool,
    ) -> Result<(), TaskError> {
        // A key or token in it is masked: the history is shown in the apps and read by the
        // assistant.
        let text = &opensecond_core::guard::key_mask::mask(text, &[], None);
        let msg = self
            .tasks
            .note_as_returning_message(id, who, text, kind, None, self.now())
            .await?
            .ok_or(TaskRefusal::NoTask(id))?;
        if kind == LineKind::Checkpoint {
            self.broadcast_message_to_live(&msg);
        }
        self.scan(id, text, files, None).await
    }

    /// A note that publishes results: `files` (each with its caption, in order) are attached
    /// first, as the task's next result round when they hold new pictures or videos (named
    /// `round_label`), then the line goes to the history with that round, then what the line
    /// itself names joins the same round. The answer names the files that couldn't be attached.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn publish(
        &self,
        id: TaskId,
        who: Who,
        text: &str,
        kind: LineKind,
        files: &[(String, Option<String>)],
        round_label: Option<&str>,
    ) -> Result<String, TaskError> {
        let text = &opensecond_core::guard::key_mask::mask(text, &[], None);
        self.task(id).await?;
        let (round, off) = self.attach_round(id, files, None, round_label).await?;
        let msg = self
            .tasks
            .note_as_returning_message(id, who, text, kind, round, self.now())
            .await?
            .ok_or(TaskRefusal::NoTask(id))?;
        if kind == LineKind::Checkpoint {
            self.broadcast_message_to_live(&msg);
        }
        self.scan(id, text, true, round).await?;
        Ok(off)
    }

    fn broadcast_message_to_live(&self, msg: &opensecond_core::message::Message) {
        if let Some(live) = self.room_live.get() {
            let chat_msg = chat_message_from_stored(msg, msg.created_at, Vec::new());
            live.push_message(msg.room, None, chat_msg);
        }
    }

    async fn scan(
        &self,
        id: TaskId,
        text: &str,
        files: bool,
        round: Option<i64>,
    ) -> Result<(), TaskError> {
        let mut batch = Vec::new();
        for reference in self.files.named_in(text, files).await {
            if let Some((reference, kind)) = self.files.attachable(&reference).await {
                batch.push(NewArtifact {
                    reference,
                    kind: kind.to_owned(),
                    caption: None,
                });
            }
        }
        if !batch.is_empty() {
            self.artifacts
                .attach_batch(id, &batch, round, None, self.now())
                .await?;
        }
        Ok(())
    }

    /// Attaches each of `refs` (a file on this machine or a link) to the task, as one batch:
    /// its new pictures and videos are the task's next result round. The answer names those
    /// that couldn't be.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn attach(&self, id: TaskId, refs: &[String]) -> Result<String, TaskError> {
        let files: Vec<(String, Option<String>)> = refs.iter().map(|r| (r.clone(), None)).collect();
        Ok(self.attach_round(id, &files, None, None).await?.1)
    }

    /// Attaches `files` (each with its caption) as one batch: the round its new pictures and
    /// videos made (`round` when given), and the words naming those that couldn't be.
    async fn attach_round(
        &self,
        id: TaskId,
        files: &[(String, Option<String>)],
        round: Option<i64>,
        round_label: Option<&str>,
    ) -> Result<(Option<i64>, String), TaskError> {
        let mut off = Vec::new();
        let mut batch = Vec::new();
        for (reference, caption) in files {
            match self.files.attachable(reference).await {
                Some((path, kind)) => batch.push(NewArtifact {
                    reference: path,
                    kind: kind.to_owned(),
                    caption: caption.clone().filter(|c| !c.trim().is_empty()),
                }),
                None => off.push(reference.clone()),
            }
        }
        let made = if batch.is_empty() {
            None
        } else {
            self.artifacts
                .attach_batch(id, &batch, round, round_label, self.now())
                .await?
                .round
        };
        let off = if off.is_empty() {
            String::new()
        } else {
            format!(
                " Not attached (missing, private, or not something the app opens): {}.",
                off.join(", ")
            )
        };
        Ok((made, off))
    }

    /// The artifact a file or link became on the task, if it did.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn attached_as(
        &self,
        id: TaskId,
        reference: &str,
    ) -> Result<Option<opensecond_core::task::ArtifactId>, TaskError> {
        let Some((path, _)) = self.files.attachable(reference).await else {
            return Ok(None);
        };
        Ok(self.artifacts.find(id, &path).await?.map(|a| a.id))
    }

    /// Links work to a task: a thread (on its machine), a ticket or a chat.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn link(
        &self,
        id: TaskId,
        kind: &str,
        reference: &str,
        machine: Option<&str>,
    ) -> Result<(), TaskError> {
        self.task(id).await?;
        self.links.link(id, kind, reference, machine).await?;
        Ok(())
    }

    /// Takes a link off a task.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn unlink(&self, id: TaskId, reference: &str) -> Result<(), TaskError> {
        self.links.unlink(id, reference).await?;
        Ok(())
    }

    /// Starts a worker on the assistant's task now.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] with the workers' reason.
    pub async fn start_worker(&self, id: TaskId) -> Result<(), TaskError> {
        let task = self.task(id).await?;
        if task.owner != Owner::Assistant
            || task.body.as_deref().is_none_or(|b| b.trim().is_empty())
        {
            return Err(TaskError::refused(format!(
                "{} needs a brief (a body) and to be the assistant's",
                task.key()
            )));
        }
        self.workers
            .start_capped(id)
            .await
            .map_err(TaskError::Refused)?;
        self.emit_task_live_snapshot(id).await;
        Ok(())
    }

    /// Stops the worker on a task: its session stops (one gone already is no matter), its run
    /// closes, and a task still marked working goes back to the assistant's to do.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn stop_worker(&self, id: TaskId) -> Result<(), TaskError> {
        let task = self.task(id).await?;
        let should_stop =
            task.worker.is_some() || task.status == Status::Working || self.workers.is_starting(id);
        if should_stop && let Err(error) = self.workers.stop(id).await {
            tracing::warn!(%error, task = id.get(), "the worker didn't stop; gone already?");
        }
        if let Some(unit) = task.worker.as_deref() {
            self.worker_ended(unit).await?;
        }
        if task.status == Status::Working {
            self.update(
                id,
                TaskChange {
                    status: Some(Status::Todo),
                    owner: Some(Owner::Assistant),
                    ..TaskChange::default()
                },
                Who::Person,
                None,
            )
            .await?;
        } else {
            self.tasks
                .reconcile_plan(id, task.status, self.now())
                .await?;
        }
        self.tasks.set_worker(id, None, None).await?;
        self.emit_task_live_snapshot(id).await;
        Ok(())
    }
}

/// Who asked for a task: the person's request and someone else's.
type Asked = (
    Option<api::tasks::Requested>,
    Option<api::tasks::RequestedBy>,
);

/// `text`, a task's stored JSON, read as `T`; a value that is not is logged and read as none.
fn parse_or_log<T: serde::de::DeserializeOwned>(task: TaskId, what: &str, text: &str) -> Option<T> {
    serde_json::from_str(text)
        .inspect_err(|error| tracing::warn!(task = task.get(), what, %error, "not of its shape"))
        .ok()
}

/// A send tap's result as the contract writes it.
fn send_to_api(result: &SendResult) -> api::tasks::TaskSend {
    api::tasks::TaskSend {
        state: result.state.clone(),
        at: api::time::Timestamp::new(result.at.clone()),
        why: result.why.clone(),
        via: result.via.clone(),
        to: result.to.clone(),
    }
}

fn build_plan_todos(
    steps: &[&Task],
    goal_of: &BTreeMap<ProjectId, i64>,
    served: &BTreeMap<TaskId, BTreeSet<opensecond_core::task::GoalId>>,
    rank_of: &BTreeMap<i64, i32>,
) -> (
    Vec<api::plan::Todo>,
    Vec<api::plan::Todo>,
    BTreeMap<api::ids::TaskId, BTreeSet<i64>>,
) {
    // Every goal a step serves: its own, its legacy project's, and those linked to its
    // Space, Channel or subtree.
    let served_goals = |t: &Task| -> BTreeSet<i64> {
        let mut goals: BTreeSet<i64> = served
            .get(&t.id)
            .into_iter()
            .flatten()
            .map(|g| g.get())
            .collect();
        goals.extend(t.pid.and_then(|pid| goal_of.get(&pid).copied()));
        goals
    };
    let todo = |t: &Task| api::plan::Todo {
        id: shape::task_to_api(t.id),
        goal: t
            .goal
            .map(opensecond_core::task::GoalId::get)
            .or_else(|| t.pid.and_then(|pid| goal_of.get(&pid).copied()))
            .or_else(|| {
                served_goals(t)
                    .into_iter()
                    .filter(|g| rank_of.contains_key(g))
                    .min_by_key(|g| rank_of.get(g).copied().unwrap_or(i32::MAX))
            })
            .map(api::ids::GoalId::new),
        text: t.title.clone(),
        who: t.owner.as_str().to_owned(),
        today: t.today,
        done: (t.status == Status::Done)
            .then(|| t.done_at.map(timestamp_to_api))
            .flatten(),
        parked_until: t.parked_until.clone().map(api::time::Timestamp::from),
        at: timestamp_to_api(t.updated),
    };
    let open: Vec<api::plan::Todo> = steps
        .iter()
        .filter(|t| t.status != Status::Done)
        .map(|t| todo(t))
        .collect();
    let mut done: Vec<api::plan::Todo> = steps
        .iter()
        .filter(|t| t.status == Status::Done)
        .map(|t| todo(t))
        .collect();
    done.sort_by(|a, b| b.done.cmp(&a.done));
    let done_goals: BTreeMap<api::ids::TaskId, BTreeSet<i64>> = steps
        .iter()
        .filter(|t| t.status == Status::Done)
        .map(|t| (shape::task_to_api(t.id), served_goals(t)))
        .collect();
    (open, done, done_goals)
}

fn attach_goal_weeks(
    plan_goals: Vec<api::tasks::Goal>,
    done: &[api::plan::Todo],
    done_goals: &BTreeMap<api::ids::TaskId, BTreeSet<i64>>,
) -> Vec<api::tasks::Goal> {
    plan_goals
        .into_iter()
        .map(|mut g| {
            let count = |owner: Owner| {
                u32::try_from(
                    done.iter()
                        .filter(|t| {
                            t.goal == Some(g.id)
                                || done_goals
                                    .get(&t.id)
                                    .is_some_and(|goals| goals.contains(&g.id.get()))
                        })
                        .filter(|t| t.who == owner.as_str())
                        .count(),
                )
                .unwrap_or(u32::MAX)
            };
            g.week = api::plan::GoalWeek(
                [Owner::Person, Owner::Assistant]
                    .into_iter()
                    .map(|owner| (owner.as_str().to_owned(), count(owner)))
                    .collect(),
            );
            g
        })
        .collect()
}
