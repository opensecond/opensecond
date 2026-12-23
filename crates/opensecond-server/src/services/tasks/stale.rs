//! Runs with no process behind them any more, closed as `lost` at their last known moment: a
//! run stays open until its end is heard, and an end the server never heard (it was down, the
//! session was deleted, the run came from an import of another installation) would keep its
//! task running for good.
//!
//! Which open runs are stale:
//!
//! - **A thread's run** (a runner session's turn, a coding-thread app's): by the server's record
//!   of its session, as the runners' events leave it: the record says it is not working, or
//!   there is no record, ten minutes after it was last heard of; the record still says it
//!   works, after twelve hours with nothing heard. An imported one is judged the same way: its
//!   session may have carried on here.
//! - **A worker's run**: its worker is not running in this server (its task's worker runs on
//!   another unit, or none does). An imported one always is: its worker ran in the other
//!   installation. Judged from outside the server (the admin command), where the running
//!   workers can't be seen, a run of this server's is stale only when its task no longer names
//!   its unit as its worker and it opened ten minutes ago or more (its worker may be starting);
//!   the others are left to the server, whose sweep, or next start, closes them.
//!
//! The end is `opensecond-core`'s [`stale_end`]: its session's last event, else its worker's last
//! line in the task's history while it ran, else its task's done time, else its task's last
//! change; never before it started, nor after now or the task's next run. A closed worker's
//! run that its task still names as its worker clears the task's worker, as a worker's end
//! does. Each run is closed in a write transaction of its own, so the sweep keeps no writer
//! waiting.

use jiff::{SignedDuration, Timestamp};
use opensecond_core::task::live::{EndClues, EndFrom, Run, RunKind, StaleEnd, stale_end};
use opensecond_core::task::{RunId, TaskId, Who};
use opensecond_core::thread::ThreadStatus;
use opensecond_db::{Database, DbError, RunStore, TaskStore, TaskStoreError, ThreadStore};

use super::TaskWorkers;

/// How a run whose end the server never heard is closed.
pub(crate) const LOST: &str = "lost";

/// How long an open run waits, after its session's last event, once the server's record of the
/// session says it is not working or the session is no longer known: its turn's end may still
/// be on its way. A worker's run judged from outside the server waits as long after it opened.
const LOST_AFTER: SignedDuration = SignedDuration::from_mins(10);

/// How long an open run waits while the server's record of its session still says it works but
/// nothing has been heard from it: a running turn reports what it does every few seconds, so
/// half a day of silence means its end was missed (the server was down, the session went).
const SILENT_AFTER: SignedDuration = SignedDuration::from_hours(12);

/// How the sweep knows whether a worker runs.
#[derive(Clone, Copy, Debug)]
pub enum Workers<'a> {
    /// In the server: its workers say which run now.
    Server(&'a dyn TaskWorkers),
    /// From outside the server (the admin command): the running workers can't be seen.
    Outside,
}

/// A stale run, closed (or, in a dry run, that would be).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleRun {
    /// Its id.
    pub run: RunId,
    /// Its task.
    pub task: Option<TaskId>,
    /// Its kind.
    pub kind: RunKind,
    /// It came from an import.
    pub imported: bool,
    /// Its machine.
    pub machine: String,
    /// Its thread, session or unit.
    pub thread: String,
    /// When it started (or was sent).
    pub started: Option<Timestamp>,
    /// The end it is given.
    pub end: Timestamp,
    /// Where that end was taken from.
    pub from: EndFrom,
}

/// What a sweep found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaleReport {
    /// The stale runs, the oldest first: closed, or in a dry run, to close.
    pub closed: Vec<StaleRun>,
    /// Worker runs judged from outside the server that its workers may still own: left to it.
    pub left: usize,
}

/// The runs, the tasks and the sessions' records a sweep reads.
#[derive(Clone, Debug)]
pub struct StaleRuns {
    runs: RunStore,
    tasks: TaskStore,
    threads: ThreadStore,
}

impl StaleRuns {
    /// Over `db`.
    #[must_use]
    pub fn new(db: &Database) -> Self {
        Self {
            runs: db.runs(),
            tasks: db.tasks(),
            threads: db.threads(),
        }
    }

    /// Finds every stale open run, as of `now`, and closes it as `lost` unless `dry_run`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn sweep(
        &self,
        workers: Workers<'_>,
        now: Timestamp,
        dry_run: bool,
    ) -> Result<StaleReport, DbError> {
        let open = self.runs.open_all().await?;
        let imported = self.runs.imported(&open).await?;
        let mut report = StaleReport::default();
        for run in open {
            let imported = imported.contains(&run.id);
            let found = match run.kind {
                RunKind::Thread => self.thread_end(&run, now).await?,
                RunKind::Worker => match self.worker_stale(&run, imported, workers, now).await? {
                    Judged::Stale => Some(self.end(&run, None, None, now).await?),
                    Judged::Live => None,
                    Judged::Left => {
                        report.left += 1;
                        None
                    }
                },
            };
            let Some(end) = found else { continue };
            if !dry_run && !self.close(&run, &end).await? {
                continue;
            }
            report.closed.push(StaleRun {
                run: run.id,
                task: run.task,
                kind: run.kind,
                imported,
                machine: run.machine.clone(),
                thread: run.thread.clone(),
                started: run.started.or(run.requested),
                end: end.at,
                from: end.from,
            });
        }
        Ok(report)
    }

    /// A thread's run's end when it is stale, by its session's record.
    async fn thread_end(&self, run: &Run, now: Timestamp) -> Result<Option<StaleEnd>, DbError> {
        let record = self.threads.get(&run.machine, &run.thread).await?;
        let opened = opened(run);
        let heard = record
            .as_ref()
            .map_or(opened, |thread| opened.max(thread.updated_at));
        let working = record.as_ref().is_some_and(|thread| {
            matches!(
                thread.status,
                ThreadStatus::Queued | ThreadStatus::Running | ThreadStatus::Other(_)
            )
        });
        let wait = if working { SILENT_AFTER } else { LOST_AFTER };
        if now.duration_since(heard) < wait {
            return Ok(None);
        }
        let last = record.as_ref().and_then(|thread| thread.last.as_deref());
        Ok(Some(
            self.end(run, record.as_ref().map(|_| heard), last, now)
                .await?,
        ))
    }

    /// Whether a worker's run is stale.
    async fn worker_stale(
        &self,
        run: &Run,
        imported: bool,
        workers: Workers<'_>,
        now: Timestamp,
    ) -> Result<Judged, DbError> {
        let Some(task) = run.task else {
            return Ok(Judged::Stale);
        };
        if imported {
            return Ok(Judged::Stale);
        }
        match workers {
            Workers::Server(workers) => Ok(if workers.working(task, &run.thread).is_some() {
                Judged::Live
            } else {
                Judged::Stale
            }),
            Workers::Outside => {
                let named = self
                    .tasks
                    .get(task)
                    .await?
                    .is_some_and(|t| t.worker.as_deref() == Some(run.thread.as_str()));
                Ok(if named || now.duration_since(opened(run)) < LOST_AFTER {
                    Judged::Left
                } else {
                    Judged::Stale
                })
            }
        }
    }

    /// A stale run's end, from its task's history and runs ([`stale_end`]).
    async fn end(
        &self,
        run: &Run,
        heard: Option<Timestamp>,
        last: Option<&str>,
        now: Timestamp,
    ) -> Result<StaleEnd, DbError> {
        let Some(id) = run.task else {
            return Ok(stale_end(
                run,
                &EndClues {
                    heard,
                    agent_lines: &[],
                    next: None,
                    done_at: None,
                    updated: None,
                    last,
                    now,
                },
            ));
        };
        let task = self.tasks.get(id).await?;
        let history = if run.kind == RunKind::Worker {
            self.tasks.history(id).await?
        } else {
            Vec::new()
        };
        let lines: Vec<(Timestamp, &str)> = history
            .iter()
            .filter(|line| line.who == Who::Worker)
            .map(|line| (line.at, line.text.as_str()))
            .collect();
        let start = opened(run);
        let next = self
            .runs
            .of_task(id, u64::MAX)
            .await?
            .into_iter()
            .filter(|other| other.id != run.id)
            .map(|other| opened(&other))
            .filter(|at| *at > start)
            .min();
        Ok(stale_end(
            run,
            &EndClues {
                heard,
                agent_lines: &lines,
                next,
                done_at: task.as_ref().and_then(|t| t.done_at),
                updated: task.as_ref().map(|t| t.updated),
                last,
                now,
            },
        ))
    }

    /// Closes a stale run; `false` when it was closed meanwhile.
    async fn close(&self, run: &Run, end: &StaleEnd) -> Result<bool, DbError> {
        if !self
            .runs
            .close_at(run.id, LOST, end.last.as_deref(), end.at)
            .await?
        {
            return Ok(false);
        }
        if let Some(id) = run.task {
            self.tasks.reconcile_plan_parents(id, end.at).await?;
        }
        if run.kind == RunKind::Worker
            && let Some(id) = run.task
            && self
                .tasks
                .get(id)
                .await?
                .is_some_and(|t| t.worker.as_deref() == Some(run.thread.as_str()))
        {
            // A task gone meanwhile names no worker any more: only a database failure counts.
            if let Err(TaskStoreError::Db(error)) = self.tasks.set_worker(id, None, None).await {
                return Err(error);
            }
        }
        Ok(true)
    }
}

/// What a worker's run is.
enum Judged {
    Stale,
    Live,
    Left,
}

/// When a run started, or was sent.
fn opened(run: &Run) -> Timestamp {
    run.started
        .or(run.requested)
        .unwrap_or(Timestamp::UNIX_EPOCH)
}
