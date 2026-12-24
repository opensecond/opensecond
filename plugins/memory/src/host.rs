//! Kernel-supplied storage, event, and tool-context ports for the Memory plugin (`ADR 0034`).
//! Keeps `opensecond-plugin-memory` completely independent of `opensecond-db` and sibling plugins.

use std::collections::{HashMap, HashSet};
use std::fmt;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::event::NewEvent;
use opensecond_core::memory::learning::{Correction, NewCorrection, TrialJudge};
use opensecond_core::memory::notes::Note;
use opensecond_core::memory::recall::{Doc, NewDoc, ReadableScope, VectorScope, Vectors};
use opensecond_core::messaging::voice::VoiceNote;
use opensecond_core::task::{ProjectId, TaskId};
use opensecond_core::{MessageId, RoomId, SpaceId};
use serde_json::Value;

use crate::learning::StoredLesson;

/// Failure reading or writing kernel-provided memory storage.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{0}")]
pub struct MemoryStorageError(pub String);

/// Sink delivering fact change events to the owner's Main room.
pub trait FactEventSink: fmt::Debug + Send + Sync {
    /// Stores `event` timestamped at `now`.
    fn record_event(
        &self,
        event: NewEvent,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<(), MemoryStorageError>>;
}

/// No-op event sink used when running `FactService` standalone in unit tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFactEvents;

impl FactEventSink for NoFactEvents {
    fn record_event(
        &self,
        _event: NewEvent,
        _now: Timestamp,
    ) -> BoxFuture<'_, Result<(), MemoryStorageError>> {
        Box::pin(async { Ok(()) })
    }
}

/// One chat message row read by `LearningService::chat_log` or `RecallService::sync_chat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaidRecord {
    /// The message's id.
    pub id: MessageId,
    /// Its room.
    pub room: RoomId,
    /// The room's display name.
    pub room_name: String,
    /// `true` when spoken by the owner.
    pub mine: bool,
    /// `true` when spoken by a cross-Space or bounded-thread Guest (tagged `"guest"` in recall).
    pub is_guest: bool,
    /// Message text.
    pub text: String,
    /// Timestamp.
    pub at: Timestamp,
}

/// Persistence backend for corrections, trial/standing rules, and chat logs.
pub trait LearningStorage: fmt::Debug + Send + Sync {
    /// Logs a correction and returns its id.
    fn log_correction(
        &self,
        entry: NewCorrection,
    ) -> BoxFuture<'_, Result<i64, MemoryStorageError>>;

    /// Corrections recorded at or after `after`.
    fn corrections_since(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Correction>, MemoryStorageError>>;

    /// Auto-flagged candidate corrections waiting for triage since `after`.
    fn untriaged_since(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Correction>, MemoryStorageError>>;

    /// Triages candidate correction `id`; returns `false` if none was waiting.
    fn triage<'a>(
        &'a self,
        id: i64,
        lesson: Option<&'a str>,
        lesson_to_owner: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, MemoryStorageError>>;

    /// Currently open trial rows since `after`.
    fn open_trials(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Correction>, MemoryStorageError>>;

    /// Marks trial `id` kept as standing rule `lesson_id`.
    fn keep_trial(
        &self,
        id: i64,
        lesson_id: i64,
        by: TrialJudge,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<(), MemoryStorageError>>;

    /// Drops trial `id`; returns `false` if no matching trial was open.
    fn drop_trial(
        &self,
        id: i64,
        by: TrialJudge,
        now: Timestamp,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<bool, MemoryStorageError>>;

    /// Reads stored standing lessons JSON array.
    fn get_stored_lessons(&self) -> BoxFuture<'_, Result<Vec<StoredLesson>, MemoryStorageError>>;

    /// Writes stored standing lessons JSON array.
    fn set_stored_lessons(
        &self,
        lessons: Vec<StoredLesson>,
    ) -> BoxFuture<'_, Result<(), MemoryStorageError>>;

    /// Reads chat messages across all rooms since `after`.
    fn said_since(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<SaidRecord>, MemoryStorageError>>;
}

/// Resolves a project's display name for prompt profile slices.
pub trait ProjectNameLookup: fmt::Debug + Send + Sync {
    /// Returns the name of `project`, if it exists.
    fn project_name(
        &self,
        project: ProjectId,
    ) -> BoxFuture<'_, Result<Option<String>, MemoryStorageError>>;
}

/// Index batch passed to [`RecallStorage::index`].
#[derive(Clone, Debug, Default)]
pub struct RecallIndexBatch {
    /// Documents to insert or update.
    pub docs: Vec<NewDoc>,
    /// Sources indexed whole each pass: references absent from the set are removed.
    pub only: Vec<(String, HashSet<String>)>,
    /// Updated high-water marks.
    pub marks: Vec<(String, String)>,
}

/// Transcript reading progress stored per `.jsonl` path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecallTranscriptOffset {
    /// Bytes read, ending at a newline.
    pub offset: u64,
    /// Lines read.
    pub line: u64,
}

/// Task summary row read incrementally by `RecallService::sync_tasks`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecallTaskRecord {
    /// Task key (`T-123`).
    pub key: String,
    /// Title.
    pub title: String,
    /// Wire status name.
    pub status: String,
    /// Brief/body text.
    pub body: Option<String>,
    /// Last updated timestamp.
    pub updated: Timestamp,
}

/// Task history line read incrementally by `RecallService::sync_task_lines`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecallTaskLineRecord {
    /// Line id.
    pub id: i64,
    /// Owning task key (`T-123`).
    pub task_key: String,
    /// Task title.
    pub title: String,
    /// Author label.
    pub who: String,
    /// Line timestamp.
    pub at: Timestamp,
    /// Line text.
    pub text: String,
}

/// Mapping from chat message id to `(room_id, room_name)`.
pub type MessageRoomMap = HashMap<MessageId, (RoomId, String)>;

/// Persistence backend for the hybrid recall index and incremental source readers.
pub trait RecallStorage: fmt::Debug + Send + Sync {
    /// Reads high-water mark `key`.
    fn mark<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, MemoryStorageError>>;

    /// Sets high-water mark `key`.
    fn set_mark<'a>(
        &'a self,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), MemoryStorageError>>;

    /// Applies an index batch; returns `true` when docs changed.
    fn index<'a>(
        &'a self,
        batch: &'a RecallIndexBatch,
    ) -> BoxFuture<'a, Result<bool, MemoryStorageError>>;

    /// Reads all stored transcript offsets.
    fn transcript_offsets(
        &self,
    ) -> BoxFuture<'_, Result<HashMap<String, RecallTranscriptOffset>, MemoryStorageError>>;

    /// Reads a single transcript's offset.
    fn transcript_offset<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<Option<RecallTranscriptOffset>, MemoryStorageError>>;

    /// Stores new docs and updates a transcript's offset; returns `true` when docs changed.
    fn read_transcript<'a>(
        &'a self,
        path: &'a str,
        offset: RecallTranscriptOffset,
        docs: &'a [NewDoc],
    ) -> BoxFuture<'a, Result<bool, MemoryStorageError>>;

    /// Forgets all indexed chunks and offset for `path`.
    fn forget_transcript<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<(), MemoryStorageError>>;

    /// Full-text search returning up to `limit` docs filtered by `scope` before `LIMIT`.
    fn search_words<'a>(
        &'a self,
        query: &'a str,
        limit: u64,
        scope: &'a ReadableScope,
    ) -> BoxFuture<'a, Result<Vec<Doc>, MemoryStorageError>>;

    /// Document frequency of `word`.
    fn word_count<'a>(&'a self, word: &'a str) -> BoxFuture<'a, Result<u64, MemoryStorageError>>;

    /// Deletes indexed pieces by id and returns the count removed.
    fn delete_pieces<'a>(
        &'a self,
        ids: &'a [i64],
    ) -> BoxFuture<'a, Result<u64, MemoryStorageError>>;

    /// Fetches docs by id.
    fn docs<'a>(
        &'a self,
        ids: &'a [i64],
    ) -> BoxFuture<'a, Result<HashMap<i64, Doc>, MemoryStorageError>>;

    /// Total indexed doc count.
    fn count(&self) -> BoxFuture<'_, Result<u64, MemoryStorageError>>;

    /// Returns up to `limit` docs lacking vectors.
    fn unembedded(&self, limit: u64) -> BoxFuture<'_, Result<Vec<Doc>, MemoryStorageError>>;

    /// Persists normalized embedding vectors carrying `(space_id, room_id)` ownership tags.
    fn store_vectors<'a>(
        &'a self,
        vectors: &'a [(i64, VectorScope, Vec<f32>)],
    ) -> BoxFuture<'a, Result<(), MemoryStorageError>>;

    /// Loads the complete vector snapshot block.
    fn load_vectors_block(&self) -> BoxFuture<'_, Result<Vectors, MemoryStorageError>>;

    /// Deletes all stored embedding vectors.
    fn drop_vectors(&self) -> BoxFuture<'_, Result<(), MemoryStorageError>>;

    /// Returns the set of doc ids that currently have stored vectors.
    fn vector_ids(&self) -> BoxFuture<'_, Result<HashSet<i64>, MemoryStorageError>>;

    /// Reads chat messages said after `after` (up to `limit`).
    fn said_after(
        &self,
        after: Option<MessageId>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<SaidRecord>, MemoryStorageError>>;

    /// Resolves `(room_id, room_name)` for each message id.
    fn rooms_of<'a>(
        &'a self,
        messages: &'a [MessageId],
    ) -> BoxFuture<'a, Result<MessageRoomMap, MemoryStorageError>>;

    /// Returns the quick-notes change stamp.
    fn notes_stamp(&self) -> BoxFuture<'_, Result<String, MemoryStorageError>>;

    /// Lists all quick notes.
    fn list_notes(&self) -> BoxFuture<'_, Result<Vec<Note>, MemoryStorageError>>;

    /// Lists tasks updated after `after` (up to `limit`).
    fn tasks_changed_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<RecallTaskRecord>, MemoryStorageError>>;

    /// Lists task history lines after `after` (up to `limit`).
    fn task_lines_after(
        &self,
        after: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<RecallTaskLineRecord>, MemoryStorageError>>;

    /// Returns the Space assigned to `task`, if found.
    fn task_space(
        &self,
        task: TaskId,
    ) -> BoxFuture<'_, Result<Option<SpaceId>, MemoryStorageError>>;

    /// Lists transcribed voice notes completed after `after` (up to `limit`).
    fn voice_done_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<VoiceNote>, MemoryStorageError>>;

    /// Returns a mapping of all room ids to their ADR 0045 Space ids.
    fn room_spaces(&self) -> BoxFuture<'_, Result<HashMap<RoomId, SpaceId>, MemoryStorageError>>;
}

/// Supplies serialized quick notes for `GET /api/memory/export` without depending on `plugins/notes`.
pub trait MemoryExportNotesReader: fmt::Debug + Send + Sync {
    /// Returns all notes encoded in the API wire JSON format.
    fn list_notes_json(&self) -> BoxFuture<'_, Result<Vec<Value>, MemoryStorageError>>;
}

/// Turn provenance snapshot passed to `fact_set` and `fact_confirm` tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryTurnStart {
    /// `true` when the active turn was started directly by the owner.
    pub by_owner: bool,
    /// Originating message id.
    pub message: MessageId,
}

/// Host context queries required by memory MCP tools (`facts`, `fact_set`, `fact_confirm`, `recall`).
pub trait MemoryToolHost: fmt::Debug + Send + Sync {
    /// Resolves the ADR 0045 Space of `room` (defaulting to `SpaceId::PERSONAL`).
    fn room_space(&self, room: RoomId) -> BoxFuture<'_, SpaceId>;

    /// Returns the active turn provenance for `room`, if known.
    fn turn_start(&self, room: RoomId) -> Option<MemoryTurnStart>;

    /// Returns the mandatory fail-closed [`ReadableScope`] for `(room, agent)`.
    /// Trait default fails closed to [`ReadableScope::Denied`].
    fn readable_scope(
        &self,
        _room: RoomId,
        _agent: Option<&opensecond_core::agents::AgentId>,
    ) -> BoxFuture<'_, ReadableScope> {
        Box::pin(async { ReadableScope::Denied })
    }
}

/// Default no-op tool host returning `SpaceId::PERSONAL` and `None` turn provenance.
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultMemoryToolHost;

impl MemoryToolHost for DefaultMemoryToolHost {
    fn room_space(&self, _room: RoomId) -> BoxFuture<'_, SpaceId> {
        Box::pin(async { SpaceId::PERSONAL })
    }

    fn turn_start(&self, _room: RoomId) -> Option<MemoryTurnStart> {
        None
    }

    fn readable_scope(
        &self,
        _room: RoomId,
        _agent: Option<&opensecond_core::agents::AgentId>,
    ) -> BoxFuture<'_, ReadableScope> {
        Box::pin(async {
            ReadableScope::Space {
                space: SpaceId::PERSONAL,
                room_cutoff: None,
            }
        })
    }
}
