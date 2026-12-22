//! Domain-neutral storage, Mac recorder port, and telemetry for the Calls plugin.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::calls::{
    Call, CallHint, CallId, CallStatus, HeardLine, LiveLine, NewCall, Track,
};
use opensecond_core::event::NewEvent;
use opensecond_core::message::NewMessage;
use opensecond_core::room::Room;
use opensecond_plugin_sdk::{MacError, PluginError, PluginStoreHandle, RecorderCommand, SqlParam};
use serde_json::{Map, Value};

/// Maximum telemetry rows retained in `plugin_calls_events`.
const MAX_TELEMETRY_ROWS: usize = 200;

/// Error returned by a [`CallsStorage`] implementation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CallStorageError(pub String);

/// A call being recorded that received a live line recently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveCall {
    /// The call.
    pub id: CallId,
    /// Its room.
    pub room: RoomId,
    /// Its title.
    pub title: String,
}

/// Narrow port reaching the Mac helper's call recorder endpoints.
pub trait CallRecorderPort: fmt::Debug + Send + Sync {
    /// Sends `action` with `body` to the Mac's call recorder.
    fn record(
        &self,
        action: RecorderCommand,
        body: Value,
    ) -> BoxFuture<'_, Result<Map<String, Value>, MacError>>;
}

/// No Mac call recorder configured.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoCallRecorder;

impl CallRecorderPort for NoCallRecorder {
    fn record(
        &self,
        _action: RecorderCommand,
        _body: Value,
    ) -> BoxFuture<'_, Result<Map<String, Value>, MacError>> {
        Box::pin(async { Err(MacError::NotSetUp) })
    }
}

/// Domain-neutral persistence port for calls, live lines, copilot hints, rooms, events, and quiet
/// chat lines.
pub trait CallsStorage: fmt::Debug + Send + Sync {
    /// Stores `new`, started at `at`, with no tracks yet.
    fn create_call(
        &self,
        new: NewCall,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CallStorageError>>;

    /// Stores `new` unless a call with its id exists; returns whether it was inserted.
    fn create_call_if_missing(
        &self,
        new: NewCall,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, CallStorageError>>;

    /// Looks up call `id`.
    fn get_call<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Option<Call>, CallStorageError>>;

    /// Deletes call `id`, returning whether a row was removed.
    fn delete_call<'a>(&'a self, id: &'a CallId) -> BoxFuture<'a, Result<bool, CallStorageError>>;

    /// Sets the call's tracks and optional length in seconds.
    fn set_tracks<'a>(
        &'a self,
        id: &'a CallId,
        tracks: &'a [Track],
        seconds: Option<f64>,
    ) -> BoxFuture<'a, Result<(), CallStorageError>>;

    /// Sets the call's single track and source upload path.
    fn set_source<'a>(
        &'a self,
        id: &'a CallId,
        tracks: &'a [Track],
        source: &'a str,
    ) -> BoxFuture<'a, Result<(), CallStorageError>>;

    /// Updates the call's status.
    fn set_status<'a>(
        &'a self,
        id: &'a CallId,
        status: CallStatus,
    ) -> BoxFuture<'a, Result<(), CallStorageError>>;

    /// Re-queues calls left in `transcribing` across a restart; returns the count.
    fn requeue_transcribing(&self) -> BoxFuture<'_, Result<u64, CallStorageError>>;

    /// Returns the oldest queued call waiting for transcription.
    fn next_queued(&self) -> BoxFuture<'_, Result<Option<Call>, CallStorageError>>;

    /// Marks call `id` done with `transcript` path at `at`.
    fn mark_done<'a>(
        &'a self,
        id: &'a CallId,
        transcript: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>>;

    /// Marks call `id` failed with `error` at `at`.
    fn mark_failed<'a>(
        &'a self,
        id: &'a CallId,
        error: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>>;

    /// Returns the newest call still recording that started after `since`.
    fn recording_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Option<Call>, CallStorageError>>;

    /// Returns the newest `limit` calls, newest first.
    fn latest_calls(&self, limit: u64) -> BoxFuture<'_, Result<Vec<Call>, CallStorageError>>;

    /// Returns done/failed calls with audio still on disk that finished before `before`.
    fn audio_older_than(
        &self,
        before: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Call>, CallStorageError>>;

    /// Marks a call's audio as deleted.
    fn mark_audio_gone<'a>(&'a self, id: &'a CallId)
    -> BoxFuture<'a, Result<(), CallStorageError>>;

    /// Stores a live transcript line heard at `at`.
    fn add_line<'a>(
        &'a self,
        id: &'a CallId,
        heard: HeardLine,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>>;

    /// Returns the latest `limit` lines of call `id`, oldest first.
    fn last_lines<'a>(
        &'a self,
        id: &'a CallId,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<LiveLine>, CallStorageError>>;

    /// Returns call `id`'s lines strictly after `t` seconds, in order.
    fn lines_after<'a>(
        &'a self,
        id: &'a CallId,
        t: f64,
    ) -> BoxFuture<'a, Result<Vec<LiveLine>, CallStorageError>>;

    /// Returns the dominant confident language of call `id`.
    fn call_lang<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Option<String>, CallStorageError>>;

    /// Returns calls still recording that had a live line heard after `since`.
    fn live_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<LiveCall>, CallStorageError>>;

    /// Stores a copilot hint at `t` seconds into call `id`.
    fn add_hint<'a>(
        &'a self,
        id: &'a CallId,
        t: Option<f64>,
        text: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>>;

    /// Returns call `id`'s hints in order.
    fn hints<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Vec<CallHint>, CallStorageError>>;

    /// Looks up a room by id.
    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<Room>, CallStorageError>>;

    /// Lists all rooms.
    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<Room>, CallStorageError>>;

    /// Appends an event at `at`; returns whether it was inserted (deduped by `key`).
    fn add_event(
        &self,
        new: NewEvent,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, CallStorageError>>;

    /// Appends a quiet message line to a room.
    fn append_message(
        &self,
        new: NewMessage,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CallStorageError>>;
}

/// In-memory [`CallsStorage`] for standalone plugin tests.
#[derive(Debug, Default)]
pub struct MemoryCallsStorage {
    state: Mutex<MemoryState>,
}

#[derive(Debug, Default)]
struct MemoryState {
    calls: BTreeMap<String, Call>,
    lines: BTreeMap<String, Vec<(HeardLine, Timestamp)>>,
    hints: BTreeMap<String, Vec<CallHint>>,
    rooms: Vec<Room>,
    events: Vec<NewEvent>,
    messages: Vec<NewMessage>,
}

impl MemoryCallsStorage {
    /// Creates an empty in-memory store with the Main room seeded.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Seeds a room for lookup tests.
    pub fn seed_room(&self, room: Room) {
        self.lock().rooms.push(room);
    }

    /// Returns recorded events.
    #[must_use]
    pub fn events(&self) -> Vec<NewEvent> {
        self.lock().events.clone()
    }

    /// Returns recorded quiet messages.
    #[must_use]
    pub fn messages(&self) -> Vec<NewMessage> {
        self.lock().messages.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemoryState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CallsStorage for MemoryCallsStorage {
    fn create_call(
        &self,
        new: NewCall,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CallStorageError>> {
        Box::pin(async move {
            let mut state = self.lock();
            let key = new.id.as_str().to_owned();
            if state.calls.contains_key(&key) {
                return Err(CallStorageError(format!("duplicate call id {key}")));
            }
            state.calls.insert(
                key,
                Call {
                    id: new.id,
                    title: new.title,
                    task: new.task,
                    room: new.room,
                    status: new.status,
                    tracks: Vec::new(),
                    source: None,
                    transcript: None,
                    error: None,
                    seconds: None,
                    at,
                    done_at: None,
                    audio_gone: false,
                },
            );
            Ok(())
        })
    }

    fn create_call_if_missing(
        &self,
        new: NewCall,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, CallStorageError>> {
        Box::pin(async move {
            let mut state = self.lock();
            let key = new.id.as_str().to_owned();
            if state.calls.contains_key(&key) {
                return Ok(false);
            }
            state.calls.insert(
                key,
                Call {
                    id: new.id,
                    title: new.title,
                    task: new.task,
                    room: new.room,
                    status: new.status,
                    tracks: Vec::new(),
                    source: None,
                    transcript: None,
                    error: None,
                    seconds: None,
                    at,
                    done_at: None,
                    audio_gone: false,
                },
            );
            Ok(true)
        })
    }

    fn get_call<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Option<Call>, CallStorageError>> {
        Box::pin(async move { Ok(self.lock().calls.get(id.as_str()).cloned()) })
    }

    fn delete_call<'a>(&'a self, id: &'a CallId) -> BoxFuture<'a, Result<bool, CallStorageError>> {
        Box::pin(async move { Ok(self.lock().calls.remove(id.as_str()).is_some()) })
    }

    fn set_tracks<'a>(
        &'a self,
        id: &'a CallId,
        tracks: &'a [Track],
        seconds: Option<f64>,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            if let Some(call) = self.lock().calls.get_mut(id.as_str()) {
                call.tracks = tracks.to_vec();
                if let Some(seconds) = seconds {
                    call.seconds = Some(seconds);
                }
            }
            Ok(())
        })
    }

    fn set_source<'a>(
        &'a self,
        id: &'a CallId,
        tracks: &'a [Track],
        source: &'a str,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            if let Some(call) = self.lock().calls.get_mut(id.as_str()) {
                call.tracks = tracks.to_vec();
                call.source = Some(source.to_owned());
            }
            Ok(())
        })
    }

    fn set_status<'a>(
        &'a self,
        id: &'a CallId,
        status: CallStatus,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            if let Some(call) = self.lock().calls.get_mut(id.as_str()) {
                call.status = status;
            }
            Ok(())
        })
    }

    fn requeue_transcribing(&self) -> BoxFuture<'_, Result<u64, CallStorageError>> {
        Box::pin(async move {
            let mut count = 0_u64;
            for call in self.lock().calls.values_mut() {
                if call.status == CallStatus::Transcribing {
                    call.status = CallStatus::Queued;
                    count += 1;
                }
            }
            Ok(count)
        })
    }

    fn next_queued(&self) -> BoxFuture<'_, Result<Option<Call>, CallStorageError>> {
        Box::pin(async move {
            Ok(self
                .lock()
                .calls
                .values()
                .filter(|call| call.status == CallStatus::Queued)
                .min_by_key(|call| call.at)
                .cloned())
        })
    }

    fn mark_done<'a>(
        &'a self,
        id: &'a CallId,
        transcript: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            if let Some(call) = self.lock().calls.get_mut(id.as_str()) {
                call.status = CallStatus::Done;
                call.transcript = Some(transcript.to_owned());
                call.done_at = Some(at);
            }
            Ok(())
        })
    }

    fn mark_failed<'a>(
        &'a self,
        id: &'a CallId,
        error: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            if let Some(call) = self.lock().calls.get_mut(id.as_str()) {
                call.status = CallStatus::Failed;
                call.error = Some(error.to_owned());
                call.done_at = Some(at);
            }
            Ok(())
        })
    }

    fn recording_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Option<Call>, CallStorageError>> {
        Box::pin(async move {
            Ok(self
                .lock()
                .calls
                .values()
                .filter(|call| call.status == CallStatus::Recording && call.at > since)
                .max_by_key(|call| call.at)
                .cloned())
        })
    }

    fn latest_calls(&self, limit: u64) -> BoxFuture<'_, Result<Vec<Call>, CallStorageError>> {
        Box::pin(async move {
            let mut calls: Vec<Call> = self.lock().calls.values().cloned().collect();
            calls.sort_by_key(|call| std::cmp::Reverse(call.at));
            let take = usize::try_from(limit).unwrap_or(usize::MAX);
            calls.truncate(take);
            Ok(calls)
        })
    }

    fn audio_older_than(
        &self,
        before: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Call>, CallStorageError>> {
        Box::pin(async move {
            Ok(self
                .lock()
                .calls
                .values()
                .filter(|call| {
                    !call.audio_gone
                        && matches!(call.status, CallStatus::Done | CallStatus::Failed)
                        && call.done_at.is_some_and(|done| done < before)
                })
                .cloned()
                .collect())
        })
    }

    fn mark_audio_gone<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            if let Some(call) = self.lock().calls.get_mut(id.as_str()) {
                call.audio_gone = true;
            }
            Ok(())
        })
    }

    fn add_line<'a>(
        &'a self,
        id: &'a CallId,
        heard: HeardLine,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.lock()
                .lines
                .entry(id.as_str().to_owned())
                .or_default()
                .push((heard, at));
            Ok(())
        })
    }

    fn last_lines<'a>(
        &'a self,
        id: &'a CallId,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<LiveLine>, CallStorageError>> {
        Box::pin(async move {
            let state = self.lock();
            let mut lines: Vec<(usize, LiveLine)> =
                state.lines.get(id.as_str()).map_or_default(|rows| {
                    rows.iter()
                        .enumerate()
                        .map(|(idx, (heard, _))| (idx, heard.line.clone()))
                        .collect()
                });
            lines.sort_by(|(ia, a), (ib, b)| a.t.total_cmp(&b.t).then(ia.cmp(ib)));
            let take = usize::try_from(limit).unwrap_or(usize::MAX);
            let skip = lines.len().saturating_sub(take);
            Ok(lines.into_iter().skip(skip).map(|(_, line)| line).collect())
        })
    }

    fn lines_after<'a>(
        &'a self,
        id: &'a CallId,
        t: f64,
    ) -> BoxFuture<'a, Result<Vec<LiveLine>, CallStorageError>> {
        Box::pin(async move {
            let state = self.lock();
            let mut lines: Vec<(usize, LiveLine)> =
                state.lines.get(id.as_str()).map_or_default(|rows| {
                    rows.iter()
                        .enumerate()
                        .filter(|(_, (heard, _))| heard.line.t > t)
                        .map(|(idx, (heard, _))| (idx, heard.line.clone()))
                        .collect()
                });
            lines.sort_by(|(ia, a), (ib, b)| a.t.total_cmp(&b.t).then(ia.cmp(ib)));
            Ok(lines.into_iter().map(|(_, line)| line).collect())
        })
    }

    fn call_lang<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Option<String>, CallStorageError>> {
        Box::pin(async move {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            if let Some(rows) = self.lock().lines.get(id.as_str()) {
                for (heard, _) in rows {
                    if heard.sure
                        && let Some(lang) = &heard.lang
                    {
                        *counts.entry(lang.clone()).or_default() += 1;
                    }
                }
            }
            Ok(counts
                .into_iter()
                .max_by_key(|(_, count)| *count)
                .map(|(lang, _)| lang))
        })
    }

    fn live_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<LiveCall>, CallStorageError>> {
        Box::pin(async move {
            let state = self.lock();
            let mut out = Vec::new();
            for (call_id, rows) in &state.lines {
                if rows.iter().any(|(_, at)| *at > since)
                    && let Some(call) = state.calls.get(call_id)
                    && call.status == CallStatus::Recording
                {
                    out.push(LiveCall {
                        id: call.id.clone(),
                        room: call.room,
                        title: call.title.clone(),
                    });
                }
            }
            Ok(out)
        })
    }

    fn add_hint<'a>(
        &'a self,
        id: &'a CallId,
        t: Option<f64>,
        text: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.lock()
                .hints
                .entry(id.as_str().to_owned())
                .or_default()
                .push(CallHint {
                    t,
                    text: text.to_owned(),
                    at,
                });
            Ok(())
        })
    }

    fn hints<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Vec<CallHint>, CallStorageError>> {
        Box::pin(async move {
            Ok(self
                .lock()
                .hints
                .get(id.as_str())
                .cloned()
                .unwrap_or_default())
        })
    }

    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<Room>, CallStorageError>> {
        Box::pin(async move { Ok(self.lock().rooms.iter().find(|room| room.id == id).cloned()) })
    }

    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<Room>, CallStorageError>> {
        Box::pin(async move { Ok(self.lock().rooms.clone()) })
    }

    fn add_event(
        &self,
        new: NewEvent,
        _at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, CallStorageError>> {
        Box::pin(async move {
            let mut state = self.lock();
            if let Some(key) = &new.key
                && state
                    .events
                    .iter()
                    .any(|ev| ev.key.as_deref() == Some(key.as_str()))
            {
                return Ok(false);
            }
            state.events.push(new);
            Ok(true)
        })
    }

    fn append_message(
        &self,
        new: NewMessage,
        _at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.lock().messages.push(new);
            Ok(())
        })
    }
}

/// Bounded telemetry store backed by `plugin_calls_events`.
#[derive(Clone, Debug)]
pub struct CallsTelemetryStore {
    store: PluginStoreHandle,
}

impl CallsTelemetryStore {
    /// Wraps the plugin-scoped SQLite handle.
    #[must_use]
    pub fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    /// Inserts a call event telemetry entry and prunes rows beyond `MAX_TELEMETRY_ROWS`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the underlying plugin store query fails.
    pub async fn record(
        &self,
        id: String,
        call_id: &str,
        kind: &str,
        detail: Option<&str>,
        recorded_at: Timestamp,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT INTO plugin_calls_events (id, call_id, kind, detail, recorded_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                vec![
                    SqlParam::Text(id),
                    SqlParam::Text(call_id.to_owned()),
                    SqlParam::Text(kind.to_owned()),
                    detail.map_or(SqlParam::Null, |v| SqlParam::Text(v.to_owned())),
                    SqlParam::Text(recorded_at.to_string()),
                ],
            )
            .await?;
        self.store
            .execute(
                "DELETE FROM plugin_calls_events WHERE id NOT IN (\
                 SELECT id FROM plugin_calls_events ORDER BY recorded_at DESC LIMIT ?1)",
                vec![SqlParam::Integer(
                    i64::try_from(MAX_TELEMETRY_ROWS).unwrap_or(200),
                )],
            )
            .await?;
        Ok(())
    }

    /// Counts retained telemetry rows.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the underlying plugin store query fails.
    pub async fn count(&self) -> Result<i64, PluginError> {
        let rows = self
            .store
            .query("SELECT COUNT(*) AS cnt FROM plugin_calls_events", vec![])
            .await?;
        Ok(rows
            .first()
            .and_then(|row| row.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0))
    }
}
