//! Runs: every turn of work on a task. A thread's turn is opened when it is sent and closed
//! when it ends; a worker's session is one run from its start to its stop.
//!
//! A run brought in by an import of another installation's archive keeps its id: it is
//! imported when the archive holds a row of a `runs` table (the table the runs mapping reads)
//! whose key is its id and whose thread is its thread ([`RunStore::imported`]).

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use opensecond_core::task::live::{NewRun, Run, RunKind};
use opensecond_core::task::{RunId, TaskId};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityName, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, QuerySelect,
};

use crate::entity::{import_row, import_table, run, thread, thread_work};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// The longest `asked` a run keeps.
const ASKED: usize = 400;

/// Keys per read of the import's archive.
const KEYS: usize = 500;

/// Lightweight run provenance read for incident forensics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunForensics {
    /// Run row id.
    pub id: RunId,
    /// Linked task id, when present.
    pub task: Option<TaskId>,
    /// Machine or runner name.
    pub machine: String,
    /// Runner thread or session identifier.
    pub thread: String,
    /// Attributed agent id, when recorded.
    pub agent_id: Option<String>,
    /// Recorded runtime/driver kind (e.g. `coding_runner`, `guarded_worker`).
    pub runtime_kind: String,
}

/// Reads and writes runs.
#[derive(Clone, Debug)]
pub struct RunStore {
    conn: DatabaseConnection,
}

impl RunStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Returns lightweight provenance for run `id`, if it exists.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn get_forensics(&self, id: RunId) -> Result<Option<RunForensics>, DbError> {
        Ok(run::Entity::find_by_id(id.get())
            .one(&self.conn)
            .await?
            .map(|row| RunForensics {
                id: RunId::new(row.id),
                task: row.task.map(TaskId::new),
                machine: row.machine,
                thread: row.thread,
                agent_id: row.agent_id,
                runtime_kind: row.runtime_kind,
            }))
    }

    /// Returns run `id`, if it exists.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn get(&self, id: RunId) -> Result<Option<Run>, DbError> {
        run::Entity::find_by_id(id.get())
            .one(&self.conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// Opens a run: sent now (and started now, for a worker's session).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open(&self, new: NewRun, now: Timestamp) -> Result<Run, DbError> {
        insert(&self.conn, new, now).await
    }

    /// The open run of the thread or session `new.thread` on `new.machine`, else a new one
    /// opened as [`Self::open`] does, in one write transaction: two events of one turn taken
    /// at once open one run between them. The run, and whether it was opened now.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_thread_once(
        &self,
        new: NewRun,
        now: Timestamp,
    ) -> Result<(Run, bool), DbError> {
        let txn = begin_write(&self.conn).await?;
        let open = open_thread(&txn, &new.machine, &new.thread).await?;
        let (run, opened) = match open {
            Some(run) => (run, false),
            None => (insert(&txn, new, now).await?, true),
        };
        txn.commit().await?;
        Ok((run, opened))
    }

    /// Sets execution attribution (`agent_id`, `runtime_kind`, `fence_token`) on run `id`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_attribution(
        &self,
        id: RunId,
        agent_id: Option<&opensecond_core::agents::AgentId>,
        runtime_kind: opensecond_core::execution::RuntimeKind,
        fence_token: u64,
    ) -> Result<(), DbError> {
        run::Entity::update_many()
            .col_expr(
                run::Column::AgentId,
                Expr::value(agent_id.map(|a| a.as_str().to_owned())),
            )
            .col_expr(
                run::Column::RuntimeKind,
                Expr::value(runtime_kind.as_str().to_owned()),
            )
            .col_expr(
                run::Column::FenceToken,
                Expr::value(i64::try_from(fence_token).unwrap_or(i64::MAX)),
            )
            .filter(run::Column::Id.eq(id.get()))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Closes a run with how it ended and its last answer; `false` when it was closed already.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn close(
        &self,
        id: RunId,
        outcome: &str,
        last: Option<&str>,
        now: Timestamp,
    ) -> Result<bool, DbError> {
        let Some(row) = run::Entity::find_by_id(id.get()).one(&self.conn).await? else {
            return Ok(false);
        };
        if row.ended.is_some() {
            return Ok(false);
        }
        let mut active = row.into_active_model();
        active.ended = Set(Some(millis(now)));
        active.outcome = Set(Some(outcome.to_owned()));
        active.last = Set(last.map(str::to_owned));
        active.applied = Set(true);
        active.update(&self.conn).await?;
        Ok(true)
    }

    /// The open worker run of `unit`, if there is one.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_worker(&self, unit: &str) -> Result<Option<Run>, DbError> {
        run::Entity::find()
            .filter(run::Column::Kind.eq(RunKind::Worker.as_str()))
            .filter(run::Column::Thread.eq(unit))
            .filter(run::Column::Ended.is_null())
            .one(&self.conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// The open run of the thread or session `thread` on `machine` (a turn sent or running),
    /// if there is one.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_thread(&self, machine: &str, thread: &str) -> Result<Option<Run>, DbError> {
        open_thread(&self.conn, machine, thread).await
    }

    /// Every open thread run (a turn sent or running on any machine), the oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_threads(&self) -> Result<Vec<Run>, DbError> {
        run::Entity::find()
            .filter(run::Column::Kind.eq(RunKind::Thread.as_str()))
            .filter(run::Column::Ended.is_null())
            .order_by_asc(run::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Every open worker run (a worker's session not closed), the oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_workers(&self) -> Result<Vec<Run>, DbError> {
        run::Entity::find()
            .filter(run::Column::Kind.eq(RunKind::Worker.as_str()))
            .filter(run::Column::Ended.is_null())
            .order_by_asc(run::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Every open run (`ended IS NULL`), regardless of `kind`, ordered oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_all(&self) -> Result<Vec<Run>, DbError> {
        run::Entity::find()
            .filter(run::Column::Ended.is_null())
            .order_by_asc(run::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// The open runs of each of `tasks`, the newest first, for those that have any.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn open_of(&self, tasks: &[TaskId]) -> Result<BTreeMap<TaskId, Vec<Run>>, DbError> {
        let mut by_task: BTreeMap<TaskId, Vec<Run>> = BTreeMap::new();
        if tasks.is_empty() {
            return Ok(by_task);
        }
        let rows = run::Entity::find()
            .filter(run::Column::Task.is_in(tasks.iter().map(|t| t.get())))
            .filter(run::Column::Ended.is_null())
            .order_by_desc(run::Column::Id)
            .all(&self.conn)
            .await?;
        for row in rows {
            let found = from_row(row)?;
            if let Some(task) = found.task {
                by_task.entry(task).or_default().push(found);
            }
        }
        Ok(by_task)
    }

    /// Which of `runs` came from an import: the archive holds a row of a `runs` table with the
    /// run's id as its key and the run's thread as its `thread`. Empty on a database nothing was
    /// imported into.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn imported(&self, runs: &[Run]) -> Result<BTreeSet<RunId>, DbError> {
        let mut found = BTreeSet::new();
        if runs.is_empty() {
            return Ok(found);
        }
        let present = self
            .conn
            .query_one_raw(sea_orm::Statement::from_string(
                self.conn.get_database_backend(),
                "SELECT COUNT(*) FROM sqlite_master \
                 WHERE type = 'table' AND name IN ('import_tables', 'import_rows')",
            ))
            .await?
            .map_or(Ok(0_i64), |row| row.try_get_by_index::<i64>(0))?;
        if present < 2 {
            return Ok(found);
        }
        let table = run::Entity.table_name();
        let sources: Vec<String> = import_table::Entity::find()
            .filter(import_table::Column::Tbl.eq(table))
            .all(&self.conn)
            .await?
            .into_iter()
            .map(|t| t.source)
            .collect();
        if sources.is_empty() {
            return Ok(found);
        }
        let threads: BTreeMap<String, (RunId, &str)> = runs
            .iter()
            .map(|r| (r.id.get().to_string(), (r.id, r.thread.as_str())))
            .collect();
        let keys: Vec<String> = threads.keys().cloned().collect();
        for chunk in keys.chunks(KEYS) {
            let rows = import_row::Entity::find()
                .filter(import_row::Column::Source.is_in(sources.iter().cloned()))
                .filter(import_row::Column::Tbl.eq(table))
                .filter(import_row::Column::Key.is_in(chunk.iter().cloned()))
                .all(&self.conn)
                .await?;
            for row in rows {
                let Some((id, thread)) = row.key.as_ref().and_then(|key| threads.get(key)) else {
                    continue;
                };
                let same = serde_json::from_str::<serde_json::Value>(&row.row)
                    .ok()
                    .and_then(|value| {
                        value
                            .get("thread")
                            .and_then(serde_json::Value::as_str)
                            .map(|archived| archived == *thread)
                    })
                    .unwrap_or(false);
                if same {
                    found.insert(*id);
                }
            }
        }
        Ok(found)
    }

    /// Closes the open run `id` as `outcome` at `ended`, the moment its end is taken to be,
    /// keeping its answer or, when it has none, giving it `last`, in one write transaction;
    /// `false` when it was closed already, or there is no such run.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn close_at(
        &self,
        id: RunId,
        outcome: &str,
        last: Option<&str>,
        ended: Timestamp,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = run::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Ok(false);
        };
        if row.ended.is_some() {
            return Ok(false);
        }
        let kept = row.last.clone();
        let mut active = row.into_active_model();
        active.ended = Set(Some(millis(ended)));
        active.outcome = Set(Some(outcome.to_owned()));
        active.last = Set(kept.or_else(|| last.map(str::to_owned)));
        active.applied = Set(true);
        active.update(&txn).await?;
        txn.commit().await?;
        Ok(true)
    }

    /// Marks a sent run started at `now`; `false` when it had started, or ended, already.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn start(&self, id: RunId, now: Timestamp) -> Result<bool, DbError> {
        let Some(row) = run::Entity::find_by_id(id.get()).one(&self.conn).await? else {
            return Ok(false);
        };
        if row.started.is_some() || row.ended.is_some() {
            return Ok(false);
        }
        let mut active = row.into_active_model();
        active.started = Set(Some(millis(now)));
        active.update(&self.conn).await?;
        Ok(true)
    }

    /// Moves the open run `id` to the task `task` (its session moved there); `false` when it
    /// has ended, or there is no such run.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn move_to(&self, id: RunId, task: TaskId) -> Result<bool, DbError> {
        let thread_id = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::RoomId)
            .filter(thread_work::Column::TaskId.eq(task.get()))
            .into_tuple::<i64>()
            .one(&self.conn)
            .await?;
        let mut q = run::Entity::update_many().col_expr(run::Column::Task, Expr::value(task.get()));
        if let Some(tid) = thread_id {
            q = q.col_expr(run::Column::ThreadId, Expr::value(tid));
        }
        Ok(q.filter(run::Column::Id.eq(id.get()))
            .filter(run::Column::Ended.is_null())
            .exec(&self.conn)
            .await?
            .rows_affected
            > 0)
    }

    /// A Thread's runs, newest first, `limit` at most.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn of_thread(
        &self,
        thread_room: opensecond_core::RoomId,
        limit: u64,
    ) -> Result<Vec<Run>, DbError> {
        let mut runs = run::Entity::find()
            .filter(run::Column::ThreadId.eq(thread_room.get()))
            .order_by_desc(run::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<_>, _>>()?;
        runs.sort_by(|a, b| {
            b.started
                .or(b.requested)
                .cmp(&a.started.or(a.requested))
                .then_with(|| b.id.cmp(&a.id))
        });
        runs.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok(runs)
    }

    /// A task's runs, newest first, `limit` at most.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn of_task(&self, task: TaskId, limit: u64) -> Result<Vec<Run>, DbError> {
        let mut runs = run::Entity::find()
            .filter(run::Column::Task.eq(task.get()))
            .order_by_desc(run::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<_>, _>>()?;
        runs.sort_by(|a, b| {
            b.started
                .or(b.requested)
                .cmp(&a.started.or(a.requested))
                .then_with(|| b.id.cmp(&a.id))
        });
        runs.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok(runs)
    }

    /// For each of `tasks`: its open run (a started one before a queued one, the newest first)
    /// and its last ended one.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn latest(
        &self,
        tasks: &[TaskId],
    ) -> Result<BTreeMap<TaskId, (Option<Run>, Option<Run>)>, DbError> {
        let mut by_task: BTreeMap<TaskId, (Option<Run>, Option<Run>)> = BTreeMap::new();
        if tasks.is_empty() {
            return Ok(by_task);
        }
        let open = run::Entity::find()
            .filter(run::Column::Task.is_in(tasks.iter().map(|t| t.get())))
            .filter(run::Column::Ended.is_null())
            .order_by_desc(run::Column::Id)
            .all(&self.conn)
            .await?;
        for row in open {
            let found = from_row(row)?;
            let Some(task) = found.task else { continue };
            let slot = &mut by_task.entry(task).or_default().0;
            let better = match slot {
                None => true,
                Some(kept) => kept.started.is_none() && found.started.is_some(),
            };
            if better {
                *slot = Some(found);
            }
        }
        for chunk in tasks.chunks(KEYS) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT id, task, kind, requested, started, ended, machine, thread, \
                        asked, outcome, last, status_line, inferred, applied \
                 FROM ( \
                     SELECT id, task, kind, requested, started, ended, machine, thread, \
                            asked, outcome, last, status_line, inferred, applied, \
                            ROW_NUMBER() OVER (PARTITION BY task ORDER BY ended DESC, id DESC) AS rn \
                     FROM runs \
                     WHERE task IN ({placeholders}) AND ended IS NOT NULL \
                 ) \
                 WHERE rn = 1"
            );
            let values: Vec<sea_orm::Value> = chunk.iter().map(|t| t.get().into()).collect();
            let rows = self
                .conn
                .query_all_raw(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DbBackend::Sqlite,
                    sql,
                    values,
                ))
                .await?;
            for row in rows {
                let ended = Run {
                    id: RunId::new(row.try_get_by_index(0)?),
                    task: row.try_get_by_index::<Option<i64>>(1)?.map(TaskId::new),
                    kind: RunKind::parse(&row.try_get_by_index::<String>(2)?),
                    requested: row
                        .try_get_by_index::<Option<i64>>(3)?
                        .map(instant)
                        .transpose()?,
                    started: row
                        .try_get_by_index::<Option<i64>>(4)?
                        .map(instant)
                        .transpose()?,
                    ended: row
                        .try_get_by_index::<Option<i64>>(5)?
                        .map(instant)
                        .transpose()?,
                    machine: row.try_get_by_index(6)?,
                    thread: row.try_get_by_index(7)?,
                    asked: row.try_get_by_index(8)?,
                    outcome: row.try_get_by_index(9)?,
                    last: row.try_get_by_index(10)?,
                    status_line: row.try_get_by_index(11)?,
                    inferred: row.try_get_by_index(12)?,
                    applied: row.try_get_by_index(13)?,
                };
                if let Some(task) = ended.task {
                    by_task.entry(task).or_default().1 = Some(ended);
                }
            }
        }
        Ok(by_task)
    }
}

/// Opens a run on `conn`: sent `now` (and started now, for a worker's session).
async fn insert(conn: &impl ConnectionTrait, new: NewRun, now: Timestamp) -> Result<Run, DbError> {
    let asked = new
        .asked
        .map(|asked| asked.split_whitespace().collect::<Vec<_>>().join(" "))
        .map(|asked| asked.chars().take(ASKED).collect::<String>())
        .filter(|asked| !asked.is_empty());
    let thread_id = match thread_work::Entity::find()
        .select_only()
        .column(thread_work::Column::RoomId)
        .filter(thread_work::Column::TaskId.eq(new.task.get()))
        .into_tuple::<i64>()
        .one(conn)
        .await?
    {
        Some(tid) => Some(tid),
        None => thread::Entity::find()
            .select_only()
            .column(thread::Column::ThreadId)
            .filter(thread::Column::Machine.eq(new.machine.as_str()))
            .filter(thread::Column::Id.eq(new.thread.as_str()))
            .into_tuple::<Option<i64>>()
            .one(conn)
            .await?
            .flatten(),
    };
    let row = run::ActiveModel {
        thread_id: Set(thread_id),
        task: Set(Some(new.task.get())),
        machine: Set(new.machine),
        thread: Set(new.thread),
        turn: Set(None),
        kind: Set(new.kind.as_str().to_owned()),
        asked: Set(asked),
        requested: Set(Some(millis(now))),
        started: Set(new.started.then(|| millis(now))),
        ended: Set(None),
        outcome: Set(None),
        last: Set(None),
        status_line: Set(None),
        inferred: Set(false),
        applied: Set(false),
        agent_id: Set(None),
        runtime_kind: Set(match new.kind {
            RunKind::Worker => opensecond_core::execution::RuntimeKind::GuardedWorker,
            RunKind::Thread => opensecond_core::execution::RuntimeKind::CodingRunner,
        }
        .as_str()
        .to_owned()),
        fence_token: Set(1),
        ..Default::default()
    }
    .insert(conn)
    .await?;
    from_row(row)
}

/// The open thread run of `thread` on `machine`, the newest, read on `conn`.
async fn open_thread(
    conn: &impl ConnectionTrait,
    machine: &str,
    thread: &str,
) -> Result<Option<Run>, DbError> {
    run::Entity::find()
        .filter(run::Column::Kind.eq(RunKind::Thread.as_str()))
        .filter(run::Column::Machine.eq(machine))
        .filter(run::Column::Thread.eq(thread))
        .filter(run::Column::Ended.is_null())
        .order_by_desc(run::Column::Id)
        .one(conn)
        .await?
        .map(from_row)
        .transpose()
}

fn from_row(row: run::Model) -> Result<Run, DbError> {
    let kind = if row.kind == RunKind::Worker.as_str()
        || row.runtime_kind == opensecond_core::execution::RuntimeKind::GuardedWorker.as_str()
    {
        RunKind::Worker
    } else {
        RunKind::parse(&row.kind)
    };
    Ok(Run {
        id: RunId::new(row.id),
        task: row.task.map(TaskId::new),
        kind,
        requested: row.requested.map(instant).transpose()?,
        started: row.started.map(instant).transpose()?,
        ended: row.ended.map(instant).transpose()?,
        machine: row.machine,
        thread: row.thread,
        asked: row.asked,
        outcome: row.outcome,
        last: row.last,
        status_line: row.status_line,
        inferred: row.inferred,
        applied: row.applied,
    })
}
