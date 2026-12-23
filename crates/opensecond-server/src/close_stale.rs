//! `opensecond-server runs close-stale [--dry-run]`: closes, over the whole database, every open
//! run with no process behind it any more, by the rule the server's own sweep follows
//! ([`crate::services::tasks::stale`]), and prints how many by kind and a sample.
//!
//! It runs beside a serving server: the database is opened as it is (never migrated here),
//! each run is closed in a short write transaction of its own, and a worker's run whose task
//! still names it as its worker is left to the server, which alone sees whether that worker
//! runs (its sweep, or its next start, closes it when it doesn't). With `--dry-run` it reads
//! and prints, and writes nothing.

use std::collections::BTreeMap;
use std::io::{self, Write};

use jiff::Timestamp;
use opensecond_core::task::TaskId;
use opensecond_core::task::live::RunKind;
use opensecond_core::task::wire::KEY_PREFIX;
use opensecond_db::{Database, DbError};

use crate::RunError;
use crate::config::CloseStaleConfig;
use crate::services::tasks::{StaleReport, StaleRun, StaleRuns, TaskWorkers, Workers};

/// Reconciles stale open runs (`ended IS NULL`) on server startup, preserving all historical rows
/// by closing orphaned runs as `lost` at their best known end timestamp.
///
/// # Errors
///
/// [`DbError`] when reading or updating runs fails.
pub async fn reconcile_on_startup(
    db: &Database,
    workers: &dyn TaskWorkers,
    now: Timestamp,
) -> Result<StaleReport, DbError> {
    let report = StaleRuns::new(db)
        .sweep(Workers::Server(workers), now, false)
        .await?;
    if !report.closed.is_empty() {
        let worker_count = report
            .closed
            .iter()
            .filter(|r| r.kind == RunKind::Worker)
            .count();
        let thread_count = report.closed.len().saturating_sub(worker_count);
        tracing::info!(
            closed = report.closed.len(),
            workers = worker_count,
            threads = thread_count,
            "reconciled stale open runs on startup"
        );
    }
    Ok(report)
}

/// Runs the command, printing to `out`.
///
/// # Errors
///
/// [`RunError::Database`] when the database is missing, isn't up to date, or fails;
/// [`RunError::Print`] when `out` can't be written.
pub async fn run(config: &CloseStaleConfig, out: &mut impl Write) -> Result<(), RunError> {
    run_at(config, Timestamp::now(), out).await
}

/// [`run`], as of `now`.
///
/// # Errors
///
/// As [`run`].
pub async fn run_at(
    config: &CloseStaleConfig,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<(), RunError> {
    let db = Database::open_existing(&config.database.url).await?;
    let report = StaleRuns::new(&db)
        .sweep(Workers::Outside, now, config.dry_run)
        .await;
    db.close().await?;
    let tasks: Vec<TaskId> = config.tasks.iter().filter_map(|t| task_of(t)).collect();
    print(&report?, config.dry_run, config.sample, &tasks, out).map_err(RunError::Print)
}

/// A task as the command line names it: its number, or its key.
fn task_of(word: &str) -> Option<TaskId> {
    let word = word.trim();
    let digits = word.strip_prefix(KEY_PREFIX).unwrap_or(word);
    digits.parse().ok().filter(|n| *n > 0).map(TaskId::new)
}

/// A run's kind, and whether it was imported, in words.
fn kind_of(run: &StaleRun) -> &'static str {
    match (run.kind, run.imported) {
        (RunKind::Thread, false) => "thread",
        (RunKind::Thread, true) => "imported thread",
        (RunKind::Worker, false) => "worker",
        (RunKind::Worker, true) => "imported worker",
    }
}

/// The report: the count, by kind, the runs left to the server, and a sample: the oldest
/// `sample`, then those of `tasks` not among them.
fn print(
    report: &StaleReport,
    dry_run: bool,
    sample: usize,
    tasks: &[TaskId],
    out: &mut impl Write,
) -> io::Result<()> {
    let done = if dry_run {
        "to close (dry run: nothing written)"
    } else {
        "closed"
    };
    writeln!(out, "Stale runs {done}: {}", report.closed.len())?;
    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    for run in &report.closed {
        *by_kind.entry(kind_of(run)).or_default() += 1;
    }
    for (kind, count) in &by_kind {
        writeln!(out, "  {kind}: {count}")?;
    }
    if report.left > 0 {
        writeln!(
            out,
            "Left to the server: {} worker runs whose task still names their worker (its sweep \
             closes them when the worker doesn't run)",
            report.left
        )?;
    }
    let shown: Vec<&StaleRun> = report
        .closed
        .iter()
        .take(sample)
        .chain(
            report
                .closed
                .iter()
                .skip(sample)
                .filter(|run| run.task.is_some_and(|task| tasks.contains(&task))),
        )
        .collect();
    if shown.is_empty() {
        return Ok(());
    }
    writeln!(out, "Sample (task, run, kind, started, end, from):")?;
    for run in shown {
        writeln!(
            out,
            "  {} run {} {}: started {}, end {} ({})",
            run.task.map_or_else(|| "no task".to_owned(), TaskId::key),
            run.run.get(),
            kind_of(run),
            run.started
                .map_or_else(|| "unknown".to_owned(), |at| at.to_string()),
            run.end,
            run.from.as_str()
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use opensecond_core::task::RunId;
    use opensecond_core::task::live::EndFrom;

    use super::*;

    fn stale(id: i64, task: i64, kind: RunKind, imported: bool) -> StaleRun {
        StaleRun {
            run: RunId::new(id),
            task: Some(TaskId::new(task)),
            kind,
            imported,
            machine: "worker".to_owned(),
            thread: format!("worker-{task}-1"),
            started: Some(Timestamp::UNIX_EPOCH),
            end: Timestamp::UNIX_EPOCH,
            from: EndFrom::AgentLine,
        }
    }

    #[test]
    fn a_task_is_named_by_its_number_or_its_key() {
        assert_eq!(task_of("T-12"), Some(TaskId::new(12)));
        assert_eq!(task_of(" 12 "), Some(TaskId::new(12)));
        assert_eq!(task_of("T-x"), None);
        assert_eq!(task_of("0"), None);
    }

    #[test]
    fn the_report_counts_by_kind_and_samples_the_named_tasks_too() {
        let report = StaleReport {
            closed: vec![
                stale(1, 10, RunKind::Thread, false),
                stale(2, 11, RunKind::Worker, true),
                stale(3, 12, RunKind::Worker, true),
            ],
            left: 2,
        };
        let mut out = Vec::new();
        print(&report, true, 1, &[TaskId::new(12)], &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.starts_with("Stale runs to close (dry run: nothing written): 3\n"),
            "{out}"
        );
        assert!(out.contains("  imported worker: 2\n  thread: 1\n"), "{out}");
        assert!(out.contains("Left to the server: 2 worker runs"), "{out}");
        assert!(out.contains("T-10 run 1 thread"), "{out}");
        assert!(
            !out.contains("T-11 run 2"),
            "past the sample and not named: {out}"
        );
        assert!(
            out.contains(
                "T-12 run 3 imported worker: started 1970-01-01T00:00:00Z, end \
                 1970-01-01T00:00:00Z (its worker's last line)"
            ),
            "{out}"
        );
    }
}
