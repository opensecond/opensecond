//! What is actually happening on a task, from its runs (a task's `live`).
//!
//! A task's status is the assistant's intent; its live state is the fact: a run open and
//! started, one queued behind another turn, a watch that looks now and then, nothing running at
//! all. A client words a task from this, not from its status.
//!
//! On a server that keeps plans, a task with no run on it whose last turn ended `STATUS:
//! working` (or `blocked`) is `between` turns for a while (the server's stall time, 30 minutes
//! by default), with what it waits on in `waitingOn`; with nothing run by then it is `stalled`,
//! and its assistant is woken for it once.

use serde::{Deserialize, Serialize};

use crate::ids::{MachineId, SessionId, TaskId, WatchId};
use crate::open_enum::open_enum;
use crate::serde_util::is_false;
use crate::time::Timestamp;

/// SSE `event:` name for live task state updates pushed over `/api/live`.
pub const TASK_LIVE_EVENT: &str = "task_live";

open_enum! {
    /// What is happening on a task now.
    pub enum LiveState {
        /// A run of its own is open and started.
        Running = "running",
        /// Sent, waiting behind another turn.
        Queued = "queued",
        /// Nothing runs until its next look (a watch, or a check-in that names it).
        Scheduled = "scheduled",
        /// It waits on the person.
        Waiting = "waiting",
        /// Nothing runs, but its last turn ended saying it works on, waiting on something
        /// (`waitingOn`), a short while ago (since `since`, that turn's end): `Waiting on
        /// <waitingOn>`, never "Running".
        Between = "between",
        /// Open, nothing running and nothing asked.
        Stalled = "stalled",
        /// The person's own, not started.
        Todo = "todo",
        /// Put off until a day.
        Parked = "parked",
        /// Held by its parent, which waits on the person.
        Held = "held",
        /// Done.
        Done = "done",
        /// Put away for good (shown as Archived).
        Canceled = "canceled",
    }
}

open_enum! {
    /// Why an open assistant-assigned task is not running right now.
    pub enum IdleCode {
        /// The task has no brief (body) yet for a worker to act on.
        NoBrief = "no_brief",
        /// No agent CLI is configured on this server.
        NoAgent = "no_agent",
        /// No model provider or working Claude login is ready.
        ProviderNotReady = "provider_not_ready",
        /// Every worker concurrency slot is busy.
        SlotsBusy = "slots_busy",
        /// The pinned hut machine for this task is offline.
        HutOffline = "hut_offline",
        /// The configured agent that owns this task is disabled or missing.
        AgentDisabled = "agent_disabled",
        /// The task is parked until a later time.
        Parked = "parked",
        /// Host placement or provider compatibility check failed at dispatch time.
        PlacementFailed = "placement_failed",
        /// Task failed to acquire a live runner before its 2-minute start deadline.
        StartDeadlineExceeded = "start_deadline_exceeded",
        /// The task is ready to start when kicked off or picked up by the worker loop.
        ReadyToStart = "ready_to_start",
    }
}

/// Plain-English explanation of why an open assistant-assigned task is not running right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TaskIdle {
    /// Machine-readable diagnostic code.
    pub code: IdleCode,
    /// Plain-English explanation shown in the UI.
    pub message: String,
}

/// Live task status, worker activity, or idle diagnostic event on `/api/live` (`event: task_live`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TaskLiveEvent {
    /// The task id.
    pub task_id: TaskId,
    /// The task's current status (`todo`, `working`, `waiting`, `done`, `canceled`).
    pub status: crate::tasks::TaskStatus,
    /// The task's derived live state (`running`, `queued`, `todo`, `waiting`, etc.).
    pub state: LiveState,
    /// Current live activity line while running, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// Plain-English reason why the task is idle/not running, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<TaskIdle>,
    /// Title of the active plan step, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_step: Option<String>,
    /// Timestamp when this update was emitted.
    pub updated_at: Timestamp,
    /// Canonical `opensecond-supervise` contract state. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_state: Option<crate::execution::SuperviseWorkState>,
    /// Canonical task-thread badge state. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_state: Option<crate::execution::ThreadState>,
    /// Canonical room-threads group. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_group: Option<crate::execution::ThreadGroup>,
    /// Canonical attention surface. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<crate::execution::AttentionSurface>,
    /// Branch lead whose team drawer hosts this task when tucked. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawer_lead: Option<String>,
    /// Canonical short status badge label. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_label: Option<String>,
    /// Canonical single-line status summary. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_summary: Option<String>,
    /// Extended quiet thread phase metadata (`Running`, `Waiting for you`, `In CI · n/m`, `Merging…`, `Blocked`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<crate::execution::ThreadPhase>,
}

/// What is happening on a task. The fields after `alarm` are sent only when they say something.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TaskLive {
    /// What is happening.
    pub state: LiveState,
    /// Since when.
    #[serde(default)]
    pub since: Option<Timestamp>,
    /// Stalled, its assistant woken for it, and still nothing run 15 minutes later: it needs
    /// a look.
    #[serde(default)]
    pub alarm: bool,
    /// The run's task was guessed from its words rather than named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inferred: Option<bool>,
    /// The run open on it, running or queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<LiveRun>,
    /// What does the work when it isn't a turn: `browser`, `watch:<id>`, `unit:<name>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// Parked until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// Held by this parent, which waits on the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<TaskId>,
    /// Scheduled: the watch that looks at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<LiveWatch>,
    /// Scheduled: the check-in that names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkin: Option<LiveCheckin>,
    /// Scheduled: a look is on now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checking: Option<bool>,
    /// The last run that ended, and its first line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<LiveLast>,
    /// Between turns or stalled: what the last turn's `STATUS: working: …` line says it waits
    /// on, without a leading "waiting for" or "waiting on" (`the merge queue`), 120 characters
    /// at most; none when the line says nothing more, or the turn didn't end working.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<String>,
    /// Between turns or stalled: the last turn ended `STATUS: blocked: …`, and `waitingOn` is
    /// what blocks it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub blocked: bool,
    /// What its worker is doing right now, when known (`Starting worker…`, `Reading main.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// Why an assistant-assigned open task is not running right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<TaskIdle>,
    /// Canonical `opensecond-supervise` contract state. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_state: Option<crate::execution::SuperviseWorkState>,
    /// Canonical task-thread badge state. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_state: Option<crate::execution::ThreadState>,
    /// Canonical room-threads group. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_group: Option<crate::execution::ThreadGroup>,
    /// Canonical attention surface. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<crate::execution::AttentionSurface>,
    /// Branch lead whose team drawer hosts this task when tucked. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawer_lead: Option<String>,
    /// Canonical short status badge label. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_label: Option<String>,
    /// Canonical single-line status summary. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_summary: Option<String>,
    /// Canonical Thread lifecycle status. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_status: Option<crate::execution::ThreadStatus>,
    /// Canonical live execution activity indicator. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_activity: Option<crate::execution::ExecutionActivity>,
    /// Extended quiet thread phase metadata (`Running`, `Waiting for you`, `In CI · n/m`, `Merging…`, `Blocked`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<crate::execution::ThreadPhase>,
}

/// The run open on a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveRun {
    /// The machine it runs on.
    pub machine: MachineId,
    /// That machine in words (`the Mac`); older servers don't send it.
    #[serde(default)]
    pub place: Option<String>,
    /// Its thread or session.
    pub thread: String,
    /// The session's title (a worker's: its task's), when the server knows it.
    pub title: Option<String>,
    /// It is the task's own worker.
    pub worker: bool,
    /// When it was sent.
    pub requested: Option<Timestamp>,
    /// When it started; none while queued.
    pub started: Option<Timestamp>,
    /// The session whose transcript shows it (`r-...`, or `w-<task>` for a worker), at
    /// `GET /api/runner/sessions/{session}/transcript`; none from an older server, or when
    /// the server keeps no transcript of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionId>,
}

/// The last run that ended on a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveLast {
    /// When it ended.
    pub ended: Option<Timestamp>,
    /// Its first line.
    pub line: Option<String>,
}

/// The watch that looks at a scheduled task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveWatch {
    /// Its id.
    pub id: WatchId,
    /// What it watches.
    pub title: Option<String>,
    /// Its next look.
    pub next_at: Timestamp,
    /// How often it looks, in minutes.
    pub every: f64,
    /// What it saw last.
    pub note: Option<String>,
    /// When it saw that.
    pub note_at: Option<Timestamp>,
}

/// The check-in that names a scheduled task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveCheckin {
    /// When it is.
    pub at: Timestamp,
    /// Why.
    pub why: String,
}
