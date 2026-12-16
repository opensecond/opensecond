//! `GET /api/tasks/{id}`: one task with everything its page shows. Any task, done or archived
//! ones too, so a task done weeks ago still opens; 404 with an [`ErrorBody`] when there is none.
//!
//! The answer is the task's own fields ([`Issue`], without the board's `deadline`, `hardDeadline`
//! and `score`, which take their defaults) with its history, subtasks, findings, links, runs,
//! sessions and ultra run spread in.
//!
//! [`ErrorBody`]: crate::error::ErrorBody

use serde::{Deserialize, Serialize};

use crate::ids::{MachineId, RunId, SessionId};
use crate::open_enum::open_enum;
use crate::task_plan::Plan;
use crate::tasks::Issue;
use crate::time::Timestamp;
use crate::ultra::UltraRun;
use crate::work::RunnerSession;

/// A task's page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TaskPage {
    /// The task.
    #[serde(flatten)]
    pub task: Issue,
    /// Every step of it, oldest first.
    #[serde(default)]
    pub history: Vec<Moment>,
    /// Its subtasks, in order.
    #[serde(default)]
    pub subtasks: Vec<Issue>,
    /// The findings filed under it (a scan's or a review's), in order.
    #[serde(default)]
    pub findings: Vec<Issue>,
    /// The work that moves it: threads, tickets, chats, with the latest word on each.
    #[serde(default)]
    pub links: Vec<TaskLink>,
    /// Every run of work on it, newest first; none from an older server, whose finished turns
    /// are only in the history.
    #[serde(default)]
    pub runs: Option<Vec<Run>>,
    /// Its sessions on the runners.
    #[serde(default)]
    pub sessions: Vec<RunnerSession>,
    /// Its run's lead and sub-agents, when it is an ultra run, has sub-agents or a worker to
    /// watch.
    #[serde(default)]
    pub ultra_run: Option<UltraRun>,
    /// Its plan, step by step, on a server that keeps plans. On the wire it is `fullPlan`: the
    /// page's task is flattened into it, and the task's own `plan` is its plan at a glance.
    #[serde(default, rename = "fullPlan", skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    /// Task thread metadata when this task has an anchored conversation thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<crate::task_thread::ThreadMeta>,
}

/// One step of a task's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Moment {
    /// When.
    pub at: Timestamp,
    /// Who: the person's id, the assistant's, or `worker`; empty when the server has none
    /// (it may send `null`).
    #[serde(default, deserialize_with = "crate::serde_util::null_as_default")]
    pub who: String,
    /// What happened, or what was said; empty when the server has none (it may send `null`).
    #[serde(default, deserialize_with = "crate::serde_util::null_as_default")]
    pub text: String,
    /// Where the apps show it: `trace` and `ask` in the activity log, `checkpoint` and
    /// `message` in the conversation. None from an older server or for an older line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The result round the line published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<i64>,
}

/// One run of work on a task: a turn of a thread, or a worker's session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Run {
    /// Its id.
    pub id: RunId,
    /// `thread` or `worker`.
    pub kind: String,
    /// The machine it ran on.
    pub machine: MachineId,
    /// Its thread or session.
    pub thread: String,
    /// Its thread's title (a worker's has none).
    pub title: Option<String>,
    /// What it was asked, cut short.
    pub asked: Option<String>,
    /// Its answer, cut short.
    pub answer: Option<String>,
    /// Its STATUS line (`STATUS: done`, `STATUS: needs …: …`).
    pub status: Option<String>,
    /// When it was sent.
    pub requested: Option<Timestamp>,
    /// When it started.
    pub started: Option<Timestamp>,
    /// When it ended; none while it runs.
    pub ended: Option<Timestamp>,
    /// How it ended: `completed`, `failed`, `stopped`, `lost` (closed by the server when no
    /// process was behind it any more), ...
    pub outcome: Option<String>,
    /// The account it ran on, by name; none when the server doesn't know it (a run from an
    /// older server or an import, a session that named none).
    #[serde(default)]
    pub account: Option<String>,
    /// A process is behind it now: a runner session whose turn is queued or running, or a
    /// worker of this server that still runs. A run that is not live is over, whether or not
    /// its end was heard; `false` from an older server.
    #[serde(default)]
    pub live: bool,
    /// The session whose transcript shows it, at `GET /api/runner/sessions/{session}/transcript`
    /// (and, while it is live, its stream at `.../live`): `r-...` for a runner session's turn,
    /// `w-<task>` for a worker's run (the task's worker session: its turns in order, each step's
    /// `turn` naming its own). None when this server keeps no transcript of it (an imported
    /// run, a coding-thread app's turn): then `asked` and `answer` are all there is of it.
    #[serde(default)]
    pub session: Option<SessionId>,
    /// It came from an import of another installation's archive.
    #[serde(default)]
    pub imported: bool,
}

open_enum! {
    /// What a task's link is.
    pub enum LinkKind {
        /// A thread on a machine.
        Thread = "thread",
        /// A ticket.
        Ticket = "ticket",
        /// A chat.
        Chat = "chat",
    }
}

/// A piece of work that moves a task, with the latest word on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TaskLink {
    /// What it is.
    pub kind: LinkKind,
    /// Its reference: a thread id, a ticket key, a chat.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The machine a thread runs on.
    pub machine: Option<MachineId>,
    /// Its title.
    #[serde(default)]
    pub title: String,
    /// Where it stands, in its own words (`completed`, `failed`, `Waiting`, ...).
    pub status: Option<String>,
    /// When it last moved.
    pub at: Option<Timestamp>,
    /// Its latest line.
    pub line: Option<String>,
}
