//! The work going on, as one list (the state's `executions`, ADR 0044): each task with
//! something live on it (a worker's run, a runner session's turn, an ask for the person, a plan
//! just finished) and each live session no such task covers. A session linked to a task is
//! folded into that task's entry, so the sidebar's live pill and a room's island read the same
//! list and show each piece of work once.

use serde::{Deserialize, Serialize};

use crate::ids::{MachineId, RoomId, SessionId, TaskId};
use crate::open_enum::open_enum;
use crate::time::Timestamp;

open_enum! {
    /// The rules a session runs under.
    pub enum ExecutionPolicy {
        /// Conversational turn in a DM, Channel, or Thread.
        Interactive = "interactive",
        /// An unattended worker for one of the assistant's tasks: its shell commands through the
        /// gate, outward steps held until the person's words cover them.
        Guarded = "guarded",
        /// A coding session the assistant opened for a task on a runner.
        Coding = "coding",
        /// The person's own session.
        Direct = "direct",
    }
}

open_enum! {
    /// Where a piece of work stands.
    pub enum ExecutionState {
        /// A turn runs now.
        Running = "running",
        /// Sent, waiting to start.
        Queued = "queued",
        /// It waits on the person.
        Waiting = "waiting",
        /// Just finished: its plan is all done (ready for review), or it was closed a short
        /// while ago.
        Finished = "finished",
    }
}

open_enum! {
    /// Canonical supervision work-contract state from `opensecond-supervise`.
    pub enum SuperviseWorkState {
        /// Queued and eligible for lease acquisition.
        Pending = "pending",
        /// Claimed under a fenced lease, awaiting active start.
        Leased = "leased",
        /// Actively executing under a fenced lease.
        Working = "working",
        /// Waiting for delegated child contracts to finish.
        WaitingChild = "waiting_child",
        /// Paused awaiting intervention by a supervisor or human root.
        Escalated = "escalated",
        /// Irreversibly finished.
        Done = "done",
        /// Irreversibly terminated due to failure.
        Failed = "failed",
        /// Irreversibly canceled before completion.
        Canceled = "canceled",
    }
}

open_enum! {
    /// Canonical room-threads list section.
    pub enum ThreadGroup {
        /// Actively executing or queued work.
        Working = "working",
        /// Waiting on a person's reply or decision.
        Waiting = "waiting",
        /// Open and at rest.
        Idle = "idle",
        /// Completed, canceled, archived, or finished standalone session.
        Resolved = "resolved",
    }
}

open_enum! {
    /// Canonical top-level lifecycle status of a unified Thread.
    pub enum ThreadStatus {
        /// Open and active (running or ready for the next turn).
        Active = "active",
        /// Waiting on a human decision, approval, or reply.
        NeedsYou = "needs_you",
        /// Completed successfully.
        Done = "done",
        /// Snoozed or deferred until a future date.
        Parked = "parked",
        /// Closed, canceled, or archived out of the active workspace.
        Archived = "archived",
    }
}

open_enum! {
    /// Canonical live execution activity indicator for a unified Thread.
    pub enum ExecutionActivity {
        /// No active turn, runner, or pending prompt.
        Idle = "idle",
        /// Active turn or model generation without an explicit tool step.
        Thinking = "thinking",
        /// Actively executing tool calls, shell commands, watches, or detached runners.
        RunningTools = "running_tools",
        /// Blocked waiting for user input, decision, or approval.
        WaitingInput = "waiting_input",
        /// Most recent live execution attempt failed or crashed.
        Error = "error",
    }
}

open_enum! {
    /// Canonical task-thread badge state.
    pub enum ThreadState {
        /// Actively running, queued, or carried by an active runner.
        Running = "running",
        /// Waiting on a reply or decision.
        Waiting = "waiting",
        /// Open and not currently running.
        Ready = "ready",
        /// Done, canceled, or archived.
        Done = "done",
        /// Most recent live attempt failed or crashed.
        Failed = "failed",
    }
}

open_enum! {
    /// Calm-by-default UI attention surface computed from the supervision tree.
    pub enum AttentionSurface {
        /// Interrupts the Needs-You surface (human escalations only).
        NeedsYou = "needs_you",
        /// Shown directly on the calm home list.
        HomeDirect = "home_direct",
        /// Tucked inside the owning branch lead's team drawer.
        TeamDrawer = "team_drawer",
    }
}

open_enum! {
    /// Extended quiet thread phase pill category.
    pub enum ThreadPhaseKind {
        /// Actively running work.
        Running = "running",
        /// Waiting on a human reply, decision, or approval.
        WaitingForYou = "waiting_for_you",
        /// Waiting on CI / checks, optionally with `done/total` progress.
        InCi = "in_ci",
        /// Merging or queued to merge.
        Merging = "merging",
        /// Blocked, failed, or stalled awaiting unblocking.
        Blocked = "blocked",
        /// Queued behind active work.
        Queued = "queued",
        /// All plan steps complete and ready for review.
        ReadyForReview = "ready_for_review",
        /// Open and idle / ready to continue.
        Ready = "ready",
        /// Completed successfully.
        Done = "done",
        /// Archived or canceled.
        Archived = "archived",
    }
}

/// Optional numeric progress displayed inside a [`ThreadPhase`] pill (for example `5/7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadPhaseProgress {
    /// Completed checks/items.
    pub done: u32,
    /// Total checks/items.
    pub total: u32,
}

/// Extended quiet thread phase metadata displayed instead of coarse spinners.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadPhase {
    /// Semantic phase category.
    pub kind: ThreadPhaseKind,
    /// Concise human-facing label (`"Running"`, `"Waiting for you"`, `"In CI · 5/7"`, `"Merging…"`, `"Blocked"`, ...).
    pub label: String,
    /// Optional numeric progress (`done/total`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<ThreadPhaseProgress>,
}

/// One piece of work going on, waiting on the person, or just finished.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Execution {
    /// Its id in the list: `task:<id>`, or `session:<id>` for a session no listed task covers.
    pub id: String,
    /// The rules it runs under.
    pub policy: ExecutionPolicy,
    /// Where it stands.
    pub state: ExecutionState,
    /// Its task (for a session, the first it works on).
    #[serde(default)]
    pub task: Option<TaskId>,
    /// Its task's key (`T-12`).
    #[serde(default)]
    pub key: Option<String>,
    /// The session doing it (`r-…`, or `w-<task>` for a worker), when one is.
    #[serde(default)]
    pub session: Option<SessionId>,
    /// The room it belongs to: the room its task's thread sits in, else its project's room,
    /// else Main; a session's own room otherwise.
    pub room: RoomId,
    /// Its title.
    pub title: String,
    /// What it is on now: its plan's current step, else its session's live line.
    #[serde(default)]
    pub step: Option<String>,
    /// The machine it runs on.
    #[serde(default)]
    pub machine: Option<MachineId>,
    /// That machine in words.
    #[serde(default)]
    pub place: Option<String>,
    /// Its plan's steps done.
    #[serde(default)]
    pub plan_done: Option<u32>,
    /// Its plan's steps counted (none: no plan).
    #[serde(default)]
    pub plan_total: Option<u32>,
    /// Since when its state holds.
    #[serde(default)]
    pub since: Option<Timestamp>,
    /// When it last changed.
    pub updated: Timestamp,
    /// Canonical `opensecond-supervise` contract state. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_state: Option<SuperviseWorkState>,
    /// Canonical room-threads group (`working`, `waiting`, `idle`, `resolved`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_group: Option<ThreadGroup>,
    /// Canonical task-thread badge state (`running`, `waiting`, `ready`, `done`, `failed`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_state: Option<ThreadState>,
    /// Canonical attention surface (`needs_you`, `home_direct`, `team_drawer`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<AttentionSurface>,
    /// Branch lead whose team drawer hosts this item when tucked. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawer_lead: Option<String>,
    /// Canonical short status badge label. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_label: Option<String>,
    /// Canonical single-line status summary. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_summary: Option<String>,
    /// Canonical bounded Thread room id backing this execution, when known. Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<RoomId>,
    /// Canonical Thread lifecycle status (`active`, `needs_you`, `done`, `parked`, `archived`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_status: Option<ThreadStatus>,
    /// Canonical live execution activity (`idle`, `thinking`, `running_tools`, `waiting_input`, `error`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_activity: Option<ExecutionActivity>,
    /// Extended quiet thread phase metadata (`Running`, `Waiting for you`, `In CI · n/m`, `Merging…`, `Blocked`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<ThreadPhase>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_execution_reads_and_writes_in_camel_case() {
        let json = r#"{"id":"task:5","policy":"coding","state":"running","task":5,"key":"T-5",
            "session":"r-ab","room":4,"title":"Fix the lexer","step":"Run the tests",
            "machine":"pc","place":"Linux PC","planDone":2,"planTotal":7,
            "since":"2026-12-09T10:00:00Z","updated":"2026-12-09T10:05:00Z"}"#;
        let e: Execution = serde_json::from_str(json).unwrap();
        assert_eq!(e.policy, ExecutionPolicy::Coding);
        assert_eq!(e.state, ExecutionState::Running);
        assert_eq!(e.plan_total, Some(7));
        assert_eq!(e.work_state, None);
        assert_eq!(e.thread_group, None);
        assert_eq!(e.thread_state, None);
        assert_eq!(e.surface, None);
        assert_eq!(e.drawer_lead, None);
        assert_eq!(e.status_label, None);
        assert_eq!(e.status_summary, None);
        let back = serde_json::to_value(&e).unwrap();
        assert_eq!(back["planDone"], 2);
        assert_eq!(back["room"], 4);
        assert!(back.get("workState").is_none());
        assert!(back.get("threadGroup").is_none());
        assert!(back.get("surface").is_none());
    }

    #[test]
    fn canonical_supervision_fields_round_trip_and_tolerate_unknown_words() {
        let json = r#"{"id":"task:9","policy":"guarded","state":"waiting","task":9,"key":"T-9",
            "room":2,"title":"Review draft","updated":"2026-12-09T10:05:00Z",
            "workState":"escalated","threadGroup":"waiting","threadState":"waiting",
            "surface":"needs_you","drawerLead":"eng-lead","statusLabel":"Needs you",
            "statusSummary":"Approve draft?"}"#;
        let e: Execution = serde_json::from_str(json).unwrap();
        assert_eq!(e.work_state, Some(SuperviseWorkState::Escalated));
        assert_eq!(e.thread_group, Some(ThreadGroup::Waiting));
        assert_eq!(e.thread_state, Some(ThreadState::Waiting));
        assert_eq!(e.surface, Some(AttentionSurface::NeedsYou));
        assert_eq!(e.drawer_lead.as_deref(), Some("eng-lead"));
        assert_eq!(e.status_label.as_deref(), Some("Needs you"));
        assert_eq!(e.status_summary.as_deref(), Some("Approve draft?"));
        let back = serde_json::to_value(&e).unwrap();
        assert_eq!(back["workState"], "escalated");
        assert_eq!(back["threadGroup"], "waiting");
        assert_eq!(back["surface"], "needs_you");
        assert_eq!(back["drawerLead"], "eng-lead");

        let future: Execution = serde_json::from_str(
            r#"{"id":"task:10","policy":"guarded","state":"running","room":1,"title":"x",
                "updated":"2026-12-09T10:05:00Z","workState":"suspended","threadGroup":"pinned",
                "threadState":"paused","surface":"digest"}"#,
        )
        .unwrap();
        assert_eq!(
            future.work_state,
            Some(SuperviseWorkState::Other("suspended".to_owned()))
        );
        assert_eq!(
            future.thread_group,
            Some(ThreadGroup::Other("pinned".to_owned()))
        );
        assert_eq!(
            future.thread_state,
            Some(ThreadState::Other("paused".to_owned()))
        );
        assert_eq!(
            future.surface,
            Some(AttentionSurface::Other("digest".to_owned()))
        );
    }

    #[test]
    fn a_word_it_does_not_know_still_reads() {
        let e: Execution = serde_json::from_str(
            r#"{"id":"session:r-1","policy":"remote","state":"paused","room":1,"title":"x",
                "updated":"2026-12-09T10:05:00Z"}"#,
        )
        .unwrap();
        assert_eq!(e.task, None);
        assert_ne!(e.policy, ExecutionPolicy::Direct);
        assert_ne!(e.state, ExecutionState::Running);
    }
}
