//! Capability-gated read-only kernel reader traits (`TaskReader`, `RoomReader`, `TurnReader`,
//! `CalendarReader`, `MemoryReader`, `HealthReader`, `DarkStatusReader`), and the ungated
//! `OutageReader`.

use std::fmt;
use std::time::Duration;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::health_today::HealthToday;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::forget::Tombstone;
use opensecond_core::memory::learning::{Correction, Lesson, Trial};
use opensecond_core::memory::recall::{Doc, Filter, Found};
use opensecond_core::task::{ProjectId, Status, TaskId};
use opensecond_core::{MessageId, RoomId, SpaceId};
use serde_json::Value;

use crate::error::PluginError;

/// Read-only task summary exposed to plugins holding `Capability::ReadTasks`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSummary {
    /// Task identifier.
    pub id: TaskId,
    /// Task title.
    pub title: String,
    /// Current workflow status.
    pub status: Status,
    /// Last modification timestamp.
    pub updated_at: Timestamp,
    /// Parent task identifier for subtasks.
    pub parent: Option<TaskId>,
    /// Associated project identifier, if any (legacy: Spaces own tasks now).
    pub project: Option<ProjectId>,
    /// The Space the task belongs to.
    pub space: Option<SpaceId>,
}

/// One step of a task's plan, exposed to plugins holding `Capability::ReadTasks`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskPlanStepSummary {
    /// Step id, unique within its task.
    pub id: u32,
    /// The top-level step it is a sub-step of; none for a top-level step.
    pub parent: Option<u32>,
    /// One short line.
    pub title: String,
    /// Where it is.
    pub state: opensecond_core::task::plan::StepState,
    /// What it came to, or what blocks it.
    pub note: Option<String>,
}

/// Read-only room summary exposed to plugins holding `Capability::ReadRooms`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomSummary {
    /// Room identifier.
    pub id: RoomId,
    /// Room display name.
    pub name: String,
    /// Linked task identifier when this room is a task thread.
    pub task: Option<TaskId>,
    /// Its parent room in the conversation tree (`None` for Main).
    pub parent: Option<RoomId>,
    /// The project the room belongs to, if any.
    pub project: Option<ProjectId>,
    /// Whether the room is archived.
    pub archived: bool,
}

/// Read-only turn message summary exposed to plugins holding `Capability::ReadTurns`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnMessageSummary {
    /// Message identifier.
    pub id: MessageId,
    /// Room containing the message.
    pub room: RoomId,
    /// Canonical author label (`"owner"`, `"assistant"`, `"event"`, ...).
    pub author: String,
    /// Message text content.
    pub text: String,
    /// Message creation timestamp.
    pub created_at: Timestamp,
}

/// Read-only access to tasks, injected on `PluginContext` for `Capability::ReadTasks`.
pub trait TaskReader: Send + Sync + fmt::Debug {
    /// Fetches a single task summary by identifier.
    fn get_task(&self, id: TaskId) -> BoxFuture<'_, Result<Option<TaskSummary>, PluginError>>;

    /// Lists open tasks (newest updated first), bounded by `limit`.
    fn list_open_tasks(&self, limit: usize)
    -> BoxFuture<'_, Result<Vec<TaskSummary>, PluginError>>;

    /// The steps of a task's plan, in order (each top-level step, then its sub-steps); empty
    /// when the task has no plan or the kernel exposes none.
    fn task_plan(
        &self,
        _id: TaskId,
    ) -> BoxFuture<'_, Result<Vec<TaskPlanStepSummary>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Read-only access to rooms, injected on `PluginContext` for `Capability::ReadRooms`.
pub trait RoomReader: Send + Sync + fmt::Debug {
    /// Fetches a single room summary by identifier.
    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<RoomSummary>, PluginError>>;

    /// Lists all active and archived rooms.
    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<RoomSummary>, PluginError>>;
}

/// Read-only access to room turns, injected on `PluginContext` for `Capability::ReadTurns`.
pub trait TurnReader: Send + Sync + fmt::Debug {
    /// Fetches recent messages in `room` in chronological order, bounded by `limit`.
    fn recent_messages(
        &self,
        room: RoomId,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<TurnMessageSummary>, PluginError>>;
}

/// Read-only upcoming calendar event summary exposed to plugins holding `Capability::ReadCalendar`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarEventSummary {
    /// Event title.
    pub title: String,
    /// RFC 3339 or local start string.
    pub start: String,
    /// Optional end timestamp string.
    pub end: Option<String>,
    /// Optional calendar event kind (e.g., `"focus"`).
    pub kind: Option<String>,
    /// Optional event location.
    pub location: Option<String>,
    /// Optional attendee count.
    pub people: Option<u32>,
    /// Optional meeting notes.
    pub notes: Option<String>,
    /// Whether this event spans the whole day.
    pub all_day: bool,
}

/// Read-only access to upcoming calendar events, injected on `PluginContext` for
/// `Capability::ReadCalendar`.
pub trait CalendarReader: Send + Sync + fmt::Debug {
    /// Lists timed events starting strictly between `from` and `to`.
    fn events_starting(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<CalendarEventSummary>, PluginError>>;
}

/// Something a routine had to skip because a connection behind one of its plugin's declared
/// capabilities is out (ADR 0046): a brief says so instead of quietly leaving it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedSource {
    /// The capability it reads through (`read_calendar`).
    pub capability: String,
    /// The connection that is out (`google-calendar:work`).
    pub connection: String,
    /// Its name in words.
    pub label: String,
    /// Why it is out: `auth_expired`, `paused` or `down`.
    pub reason: String,
    /// The line to say (`Skipped calendar check because Google Calendar needs sign-in`).
    pub line: String,
}

/// What a plugin's routines have to skip while a connection is out. Every plugin may hold one:
/// it only ever says what lies behind the capabilities the plugin declared.
pub trait OutageReader: Send + Sync + fmt::Debug {
    /// What the routine `routine` (`morning_brief`) has to skip now; empty when nothing is out.
    fn skipped(&self, routine: &str) -> BoxFuture<'_, Result<Vec<SkippedSource>, PluginError>>;
}

/// Read-only memory state snapshot exposed to plugins holding `Capability::ReadMemory`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemorySnapshot {
    /// Active rules on trial, oldest first.
    pub trials: Vec<Trial>,
    /// Corrections logged within the trial review lookback window.
    pub recent_corrections: Vec<Correction>,
    /// Noticed correction candidates awaiting triage.
    pub untriaged_candidates: Vec<Correction>,
    /// Facts awaiting owner confirmation.
    pub pending_facts: Vec<Fact>,
}

/// Read-only recall index telemetry exposed via [`MemoryReader::recall_stats`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecallIndexStats {
    /// Total indexed document pieces in the recall index.
    pub indexed_docs: u64,
    /// Number of pieces currently holding an embedding vector.
    pub embedded_docs: usize,
    /// Whether an external embedding model is configured and active.
    pub has_embedder: bool,
    /// Recorded embedding model mark (`<model> <dim>`), if known.
    pub embed_model: Option<String>,
}

/// A bounded search of past episodes (what was said in chats, sessions, tasks and notes) run
/// while a turn is being prepared: it must answer within `budget`, and gives up on the meaning
/// search (searching words alone) when the embedding model hasn't answered within
/// `embed_budget`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpisodeQuery {
    /// What to look for.
    pub query: String,
    /// At most this many hits.
    pub limit: usize,
    /// Only these kinds of piece (`opensecond_core::memory::recall::source`); empty: every kind.
    pub sources: Vec<String>,
    /// The whole search's time.
    pub budget: Duration,
    /// The embedding model's time, within `budget`.
    pub embed_budget: Duration,
}

/// A piece an [`EpisodeQuery`] found, with how and how well.
#[derive(Clone, Debug, PartialEq)]
pub struct EpisodeHit {
    /// The piece.
    pub doc: Doc,
    /// Its fused rank score, with its recency boost (`fuse_with_recency`).
    pub score: f64,
    /// The word search found it.
    pub word_hit: bool,
    /// How close its meaning is to the query's (a cosine), when the meaning search found it.
    pub closeness: Option<f32>,
    /// The room a chat piece was said in.
    pub room: Option<RoomId>,
    /// That room's name.
    pub room_name: Option<String>,
}

/// What an [`EpisodeQuery`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EpisodeSearch {
    /// The hits, best first.
    pub hits: Vec<EpisodeHit>,
    /// The meaning search ran.
    pub meaning: bool,
    /// The meaning search was skipped: the model was slow, unreachable or not ready.
    pub degraded: bool,
}

/// Read-only access to memory facts, rules, tombstones, and recall, injected on `PluginContext`
/// for `Capability::ReadMemory`.
pub trait MemoryReader: Send + Sync + fmt::Debug {
    /// Captures the current read-only memory snapshot used by review and digest plugins.
    fn snapshot(&self) -> BoxFuture<'_, Result<MemorySnapshot, PluginError>>;

    /// Lists facts (optionally filtered to `category`), newest updated first.
    fn list_facts<'a>(
        &'a self,
        _category: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Fact>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Lists owner-approved standing rules (`lessons`), ordered by id.
    fn list_lessons(&self) -> BoxFuture<'_, Result<Vec<Lesson>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Lists recorded forget tombstones.
    fn list_tombstones(&self) -> BoxFuture<'_, Result<Vec<Tombstone>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Executes a read-only hybrid search against the recall index.
    fn search_recall<'a>(
        &'a self,
        _query: &'a str,
        _limit: usize,
        _filter: &'a Filter,
    ) -> BoxFuture<'a, Result<Found, PluginError>> {
        Box::pin(async {
            Ok(Found {
                hits: Vec::new(),
                meaning: false,
                indexed: 0,
                embedded: 0,
            })
        })
    }

    /// Searches past episodes within the query's time budget (none found by default).
    fn search_episodes<'a>(
        &'a self,
        _query: &'a EpisodeQuery,
    ) -> BoxFuture<'a, Result<EpisodeSearch, PluginError>> {
        Box::pin(async { Ok(EpisodeSearch::default()) })
    }

    /// Reads current recall index counts and embedding model metadata.
    fn recall_stats(&self) -> BoxFuture<'_, Result<RecallIndexStats, PluginError>> {
        Box::pin(async { Ok(RecallIndexStats::default()) })
    }

    /// Resolves a project's display name by identifier.
    fn project_name(&self, _id: ProjectId) -> BoxFuture<'_, Result<Option<String>, PluginError>> {
        Box::pin(async { Ok(None) })
    }
}

/// Read-only snapshot of personal health and screen-time sync metadata exposed to plugins holding
/// `Capability::ReadHealth`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HealthSyncSnapshot {
    /// RFC 3339 timestamp when the phone last sent health days.
    pub health_at: Option<String>,
    /// RFC 3339 timestamp when the Mac helper last sent screen time.
    pub screentime_at: Option<String>,
    /// Phone IANA time zone name if known.
    pub time_zone: Option<String>,
    /// Daily steps target currently configured.
    pub steps_target: f64,
    /// Optional reason why the phone last sent zero days.
    pub not_sent_why: Option<String>,
    /// RFC 3339 timestamp when the phone reported `not_sent_why`.
    pub not_sent_at: Option<String>,
    /// Count of days on which a walk has closed or logged a task.
    pub logged_walk_days: usize,
}

/// Read-only access to personal health summaries and screen-time totals, injected on
/// `PluginContext` for `Capability::ReadHealth`.
pub trait HealthReader: Send + Sync + fmt::Debug {
    /// Returns today's health summary and open walk tasks.
    fn today(&self) -> BoxFuture<'_, Result<Option<HealthToday>, PluginError>> {
        Box::pin(async { Ok(None) })
    }

    /// Returns up to `limit` newest daily health summary JSON objects.
    fn recent_health_days(&self, _limit: u64) -> BoxFuture<'_, Result<Vec<Value>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Returns screen-time entries for the last `days` UTC days.
    fn recent_screentime_days(&self, _days: i64) -> BoxFuture<'_, Result<Vec<Value>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Returns current sync timestamps, phone status, and steps target metadata.
    fn sync_snapshot(&self) -> BoxFuture<'_, Result<HealthSyncSnapshot, PluginError>> {
        Box::pin(async { Ok(HealthSyncSnapshot::default()) })
    }
}

/// Non-sensitive operational status snapshot of the off-the-record Dark room, exposed to plugins
/// holding `Capability::ReadDarkStatus` (never exposes chat text or message history).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DarkStatusSnapshot {
    /// Configured cloud fallback model display label.
    pub cloud_label: String,
    /// Configured local model display label, if any.
    pub local_label: Option<String>,
    /// Whether a local model endpoint is configured.
    pub local_configured: bool,
    /// Whether a Dark room reply or clear operation is currently in flight.
    pub busy: bool,
    /// Whether the isolated `dark.db` file has been created on disk.
    pub store_initialized: bool,
    /// Isolated SQLite file name (`dark.db`).
    pub isolated_file_name: String,
}

/// Read-only non-sensitive status reader for the off-the-record Dark room, injected on
/// `PluginContext` for `Capability::ReadDarkStatus`.
pub trait DarkStatusReader: Send + Sync + fmt::Debug {
    /// Reads non-sensitive routing and isolation status without opening `dark.db`.
    fn status(&self) -> BoxFuture<'_, Result<DarkStatusSnapshot, PluginError>> {
        Box::pin(async { Ok(DarkStatusSnapshot::default()) })
    }
}
