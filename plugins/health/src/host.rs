//! Kernel-supplied storage and task-closure ports for Personal Health & Screen Time.

use std::fmt;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use serde_json::Value;

use crate::ingest::HealthProject;

/// Failure reading or writing health/screen-time storage.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{0}")]
pub struct HealthStorageError(pub String);

/// Storage backend for daily health summaries, screen time, settings, and activity notes.
pub trait HealthDataStorage: fmt::Debug + Send + Sync {
    /// Stores each `(date, json_data)` health summary at `at` (replacing existing day rows).
    fn put_health_days(
        &self,
        days: Vec<(String, String)>,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), HealthStorageError>>;

    /// Reads the stored JSON string for a single health summary `date`.
    fn health_day<'a>(
        &'a self,
        date: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, HealthStorageError>>;

    /// Reads the newest `limit` health summary JSON strings, newest first.
    fn recent_health_days(
        &self,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<String>, HealthStorageError>>;

    /// Stores each `(date, device, json_data)` screen-time entry at `at`.
    fn put_screentime_days(
        &self,
        days: Vec<(String, String, String)>,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), HealthStorageError>>;

    /// Reads screen-time JSON strings from `from` (`YYYY-MM-DD`) onward, newest first.
    fn screentime_since<'a>(
        &'a self,
        from: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, HealthStorageError>>;

    /// Reads a JSON-encoded kernel setting by key.
    fn get_setting_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, HealthStorageError>>;

    /// Writes a JSON-encoded kernel setting by key.
    fn set_setting_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), HealthStorageError>>;

    /// Removes a kernel setting by key.
    fn remove_setting<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), HealthStorageError>>;

    /// Records a human-readable activity log entry.
    fn record_activity(&self, note: String) -> BoxFuture<'_, Result<(), HealthStorageError>>;
}

/// Why the tasks could not be read or changed.
#[derive(Debug, thiserror::Error)]
#[error("the tasks could not be read or changed")]
pub struct WalkTaskError(#[source] pub Box<dyn std::error::Error + Send + Sync>);

/// The health project's tasks, as the walk rules use them.
pub trait WalkTasks: fmt::Debug + Send + Sync {
    /// The active project named "Health" (any case), if there is one.
    fn project(&self) -> BoxFuture<'_, Result<Option<HealthProject>, WalkTaskError>>;

    /// The project's open tasks (not subtasks), by id: their ids and titles.
    fn open_tasks(
        &self,
        project: HealthProject,
    ) -> BoxFuture<'_, Result<Vec<(i64, String)>, WalkTaskError>>;

    /// Closes `task` with `evidence` as its note, done at `done_at`.
    fn close(
        &self,
        task: i64,
        evidence: String,
        done_at: Timestamp,
    ) -> BoxFuture<'_, Result<(), WalkTaskError>>;

    /// Logs a done task `title` under `project`, with `evidence` as its note, done at
    /// `done_at`: its id.
    fn log(
        &self,
        project: HealthProject,
        title: String,
        evidence: String,
        done_at: Timestamp,
    ) -> BoxFuture<'_, Result<i64, WalkTaskError>>;
}

/// No tasks: there is no health project, so no walk closes anything.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoWalkTasks;

impl WalkTasks for NoWalkTasks {
    fn project(&self) -> BoxFuture<'_, Result<Option<HealthProject>, WalkTaskError>> {
        Box::pin(async { Ok(None) })
    }

    fn open_tasks(
        &self,
        _project: HealthProject,
    ) -> BoxFuture<'_, Result<Vec<(i64, String)>, WalkTaskError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn close(
        &self,
        _task: i64,
        _evidence: String,
        _done_at: Timestamp,
    ) -> BoxFuture<'_, Result<(), WalkTaskError>> {
        Box::pin(async { Ok(()) })
    }

    fn log(
        &self,
        _project: HealthProject,
        _title: String,
        _evidence: String,
        _done_at: Timestamp,
    ) -> BoxFuture<'_, Result<i64, WalkTaskError>> {
        Box::pin(async { Ok(0) })
    }
}
