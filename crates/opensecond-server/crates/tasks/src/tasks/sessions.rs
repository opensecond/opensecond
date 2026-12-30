//! The runner sessions working on tasks: a session the assistant started for a task carries
//! the task in its meta, and each of its runner's events says where its turn is. The session
//! is linked to its task (a `thread` link, which the task's page lists and the plan tools scope
//! a session's calls by), and each of its turns is a run of the task, open while it is queued
//! or running and closed when it ends, so the task shows running while its session works.
//! Linking a session to its task is on a server that keeps plans (`--task-plans`); a session
//! already linked (by `thread_start`, or while plans were on) keeps its turns as its task's
//! runs either way (ADR 0044), so a task worked by a session always shows running.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::RoomId;
use opensecond_core::task::live::{NewRun, RunKind};
use opensecond_core::task::{ProjectId, Status, Task, TaskChange, TaskId, Who};
use opensecond_core::thread::Ending;
use opensecond_db::DbError;

use super::stale::Workers;
use super::{TaskError, TaskService};
use opensecond_server_chat::agent_scope::{self as scope, TaskOwner};
use opensecond_server_chat::threads::FollowedEnd;

/// A task link's kind for a coding thread or a runner session.
pub(crate) const THREAD_LINK: &str = "thread";

/// Where a runner session's turn is, as its latest event says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionTurn<'a> {
    /// Sent, waiting to start.
    Queued {
        /// What it was asked, when known.
        asked: Option<&'a str>,
    },
    /// Running now.
    Running {
        /// What it was asked, when known.
        asked: Option<&'a str>,
    },
    /// The turn just finished.
    Finished {
        /// How it ended (`completed`, `failed`, `cancelled`).
        outcome: &'a str,
        /// Its last answer.
        last: Option<&'a str>,
    },
    /// Not running: between turns, waiting for an answer, or over.
    Stopped {
        /// The session's status word.
        status: &'a str,
        /// Its last answer.
        last: Option<&'a str>,
    },
    /// A status the server doesn't know: nothing changes.
    Unknown,
}

impl TaskService {
    /// A runner's event about the session `session` on `machine`, which works on the task
    /// `task`: its turn opens, starts or closes the task's run (a finished turn is a turn of
    /// work on it, [`Self::turn_ended`]). The session is linked to the task when `link` (a turn
    /// queued or started, a session seen for the first time) or when its run opens now, not on
    /// every event. Nothing for a task that isn't there. Taking the same event twice changes
    /// nothing.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn session_turn(
        &self,
        task: TaskId,
        machine: &str,
        session: &str,
        turn: SessionTurn<'_>,
        link: bool,
    ) -> Result<(), TaskError> {
        let Some(existing) = self.tasks.get(task).await? else {
            tracing::debug!(task = %task.key(), session, "a session names a task that isn't there");
            return Ok(());
        };
        if link {
            self.links
                .link(task, THREAD_LINK, session, Some(machine))
                .await?;
        }
        let now = self.now();
        match turn {
            SessionTurn::Queued { asked } | SessionTurn::Running { asked } => {
                let started = matches!(turn, SessionTurn::Running { .. });
                let (run, opened) = self
                    .runs
                    .open_thread_once(
                        NewRun {
                            task,
                            machine: machine.to_owned(),
                            thread: session.to_owned(),
                            kind: RunKind::Thread,
                            asked: asked.map(str::to_owned),
                            started,
                        },
                        now,
                    )
                    .await?;
                if opened && !link {
                    // Its queued and started events were missed.
                    self.links
                        .link(task, THREAD_LINK, session, Some(machine))
                        .await?;
                }
                if started && !opened {
                    self.runs.start(run.id, now).await?;
                }
                let mut transitioned = false;
                if existing.status == Status::Todo {
                    self.tasks
                        .update(
                            task,
                            TaskChange::status(Status::Working),
                            Who::Assistant,
                            None,
                            now,
                        )
                        .await?;
                    transitioned = true;
                }
                if opened || started || transitioned {
                    self.emit_task_live_snapshot(task).await;
                }
            }
            SessionTurn::Finished { outcome, last } => {
                let closed = if let Some(run) = self.runs.open_thread(machine, session).await? {
                    self.runs.close(run.id, outcome, last, now).await?;
                    true
                } else {
                    false
                };
                self.turn_ended(task).await?;
                self.emit_task_live_snapshot(task).await;
                if closed && let Err(error) = self.workers.drain_queued().await {
                    tracing::warn!(%error, task = task.get(), "failed draining queued runner tasks after turn finished");
                }
            }
            SessionTurn::Stopped { status, last } => {
                let closed = if let Some(run) = self.runs.open_thread(machine, session).await? {
                    self.runs.close(run.id, status, last, now).await?;
                    true
                } else {
                    false
                };
                self.tasks.reconcile_plan_parents(task, now).await?;
                if closed {
                    self.emit_task_live_snapshot(task).await;
                    let still_running = if let Some(row) = self.tasks.get(task).await? {
                        self.live_running_task_ids(std::slice::from_ref(&row))
                            .await?
                            .contains(&task)
                    } else {
                        false
                    };
                    if !still_running {
                        self.clear_orphaned_relay_turn(task).await;
                    }
                    if let Err(error) = self.workers.drain_queued().await {
                        tracing::warn!(%error, task = task.get(), "failed draining queued runner tasks after turn stopped");
                    }
                }
            }
            SessionTurn::Unknown => {}
        }
        Ok(())
    }

    async fn clear_orphaned_relay_turn(&self, task: TaskId) {
        let Some(hub) = self.room_live.get() else {
            return;
        };
        let Ok(Some(room)) = self.rooms.of_task(task).await else {
            return;
        };
        if let Some(live) = hub.now(room.id)
            && live.agent_id.is_none()
        {
            hub.end_turn(
                room.id,
                live.turn,
                opensecond_api::live::TurnEndReason::Idle,
                None,
            );
        }
    }

    /// Closes, as `lost`, every open run with no process behind it any more, on a server that
    /// keeps plans (the tasks' tick, and so start-up too): a thread's run whose turn's end was
    /// missed, a worker's run whose worker doesn't run, an imported worker's run
    /// ([`super::stale`]). How many it closed.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn sweep_runs(&self) -> Result<usize, TaskError> {
        if !self.task_plans {
            return Ok(0);
        }
        let report = self
            .stale
            .sweep(Workers::Server(self.workers.as_ref()), self.now(), false)
            .await?;
        for run in &report.closed {
            tracing::info!(
                run = run.run.get(),
                kind = run.kind.as_str(),
                imported = run.imported,
                machine = %run.machine,
                session = %run.thread,
                ended = %run.end,
                from = run.from.as_str(),
                "no process was behind a run any more: closed as lost"
            );
        }
        let closed_tasks: Vec<TaskId> = report
            .closed
            .iter()
            .filter_map(|run| run.task)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if !closed_tasks.is_empty() {
            let task_rows = self.tasks.many(&closed_tasks).await?;
            let still_running = self.live_running_task_ids(&task_rows).await?;
            for task_id in closed_tasks {
                self.emit_task_live_snapshot(task_id).await;
                if !still_running.contains(&task_id) {
                    self.clear_orphaned_relay_turn(task_id).await;
                }
            }
        }
        if !report.closed.is_empty()
            && let Err(error) = self.workers.drain_queued().await
        {
            tracing::warn!(%error, "failed draining queued runner tasks after sweeping lost runs");
        }
        Ok(report.closed.len())
    }

    /// The tasks the session `session` is linked to, the oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn session_tasks(&self, session: &str) -> Result<Vec<TaskId>, DbError> {
        self.links.tasks_of(THREAD_LINK, session).await
    }

    /// The tasks each of `sessions` is linked to, for those linked to any, in one query.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn sessions_tasks(
        &self,
        sessions: &[String],
    ) -> Result<BTreeMap<String, Vec<TaskId>>, DbError> {
        self.links.tasks_of_each(THREAD_LINK, sessions).await
    }

    /// The sessions and threads linked to the task `task`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn linked_sessions(&self, task: TaskId) -> Result<Vec<String>, DbError> {
        Ok(self
            .links
            .of(task)
            .await?
            .into_iter()
            .filter(|link| link.kind == THREAD_LINK)
            .map(|link| link.reference)
            .collect())
    }
}

impl TaskService {
    /// Tells whoever the tasks `tasks` (a followed session's, the one its turns run for first)
    /// are for that the session came to an end, or waits for an answer: the `thread` event of
    /// `end` ([`FollowedEnd::event`]), once per look of the session, routed as a stall's news
    /// is. The owner's assistant hears it in the first task's channel, its thread's hosting
    /// channel, its project's room, or Main (when none applies or the session works on no task),
    /// naming the owner's tasks; a configured agent hears of its own task in its room, a neutral
    /// line naming only the task; nobody hears of a task no one owns. Whether anyone was told
    /// now (`false`: told of this look already, or nobody to tell).
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn tell_session_end(
        &self,
        end: &FollowedEnd,
        tasks: &[TaskId],
    ) -> Result<bool, TaskError> {
        let mut found = self.tasks.many(tasks).await?;
        found.sort_by_key(|task| tasks.iter().position(|id| *id == task.id));
        let mut owners: Vec<Task> = Vec::with_capacity(found.len());
        for (at, task) in found.into_iter().enumerate() {
            match scope::task_owner(&self.tasks, &self.agents, task.id).await? {
                TaskOwner::Owner => owners.push(task),
                TaskOwner::Agent(agent) if at == 0 => {
                    let what = match end.ending {
                        Ending::Ended => {
                            format!("had its session come to an end ({})", end.thread.status)
                        }
                        Ending::Waiting => "has a session waiting for an answer".to_owned(),
                    };
                    let news = format!(
                        "Your task {} \"{}\" {what}. Read it with tasks (its id) if you need to.",
                        task.key(),
                        task.title
                    );
                    let dm_room = agent.dm_room_id.unwrap_or(RoomId::MAIN);
                    let key = end.event(dm_room, &[]).key;
                    return self.tell_in_as(dm_room, "thread", news, key, false).await;
                }
                TaskOwner::Orphaned if at == 0 => {
                    tracing::info!(task = %task.key(), "a task no one owns: nobody is told");
                    return Ok(false);
                }
                // Another's task, after the owner's: left unnamed.
                TaskOwner::Agent(_) | TaskOwner::Orphaned => {}
            }
        }
        let room = match owners.first() {
            Some(task) => self.owner_task_room(task).await?,
            None => RoomId::MAIN,
        };
        Ok(self
            .events
            .add(end.event(room, &owners), self.now())
            .await?
            .is_some())
    }

    /// The owner's room of `project`: a room that carries it, not a configured agent's; Main
    /// when it has none.
    pub(super) async fn project_room(&self, project: ProjectId) -> Result<RoomId, DbError> {
        for room in self.rooms.owners().await? {
            if room.project == Some(project)
                && room.id != RoomId::MAIN
                && self
                    .agents
                    .by_dm_room(room.id)
                    .await?
                    .is_none_or(|a| a.id.is_main())
            {
                return Ok(room.id);
            }
        }
        Ok(RoomId::MAIN)
    }
}
