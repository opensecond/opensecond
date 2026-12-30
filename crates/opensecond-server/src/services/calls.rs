//! Kernel adapter bridging `opensecond-plugin-calls` to `opensecond-db` and `MacService`.

use std::path::PathBuf;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::calls::{
    Call, CallHint, CallId, CallStatus, HeardLine, LiveLine, NewCall, Track,
};
use opensecond_core::event::NewEvent;
use opensecond_core::message::NewMessage;
use opensecond_core::room::Room;
use opensecond_core::{Clock, RandomSource, RoomId};
use opensecond_db::{CallStore, EventStore, MessageStore, RoomStore};
use opensecond_plugin_calls::{
    CallRecorderPort, CallStorageError, CallsStorage, Copilot, LiveCall, LiveCallParts,
    LiveTranscriber,
};
use opensecond_plugin_sdk::{MacError, RecorderCommand};
use serde_json::{Map, Value};

pub use opensecond_plugin_calls::{
    CallError, CallParts, CallService, CallTranscriber, CallsConfig, CommandTranscriber, FOLDER,
    LiveCallService, NoTranscriber, TranscribeFailure, TranscriptionJob, transcriber_args,
};

use opensecond_plugin_hands::mac::MacService;

/// Kernel adapter exposing `CallStore`, `RoomStore`, `EventStore`, and `MessageStore` to
/// `opensecond-plugin-calls`.
#[derive(Clone, Debug)]
struct KernelCallsStorage {
    calls: CallStore,
    rooms: RoomStore,
    events: EventStore,
    messages: Option<MessageStore>,
}

impl CallsStorage for KernelCallsStorage {
    fn create_call(
        &self,
        new: NewCall,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.calls
                .create(new, at)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn create_call_if_missing(
        &self,
        new: NewCall,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .create_if_missing(new, at)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn get_call<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Option<Call>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .get(id)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn delete_call<'a>(&'a self, id: &'a CallId) -> BoxFuture<'a, Result<bool, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .delete(id)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn set_tracks<'a>(
        &'a self,
        id: &'a CallId,
        tracks: &'a [Track],
        seconds: Option<f64>,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.calls
                .set_tracks(id, tracks, seconds)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn set_source<'a>(
        &'a self,
        id: &'a CallId,
        tracks: &'a [Track],
        source: &'a str,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.calls
                .set_source(id, tracks, source)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn set_status<'a>(
        &'a self,
        id: &'a CallId,
        status: CallStatus,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.calls
                .set_status(id, status)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn requeue_transcribing(&self) -> BoxFuture<'_, Result<u64, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .requeue_transcribing()
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn next_queued(&self) -> BoxFuture<'_, Result<Option<Call>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .next_queued()
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn mark_done<'a>(
        &'a self,
        id: &'a CallId,
        transcript: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.calls
                .mark_done(id, transcript, at)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn mark_failed<'a>(
        &'a self,
        id: &'a CallId,
        error: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.calls
                .mark_failed(id, error, at)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn recording_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Option<Call>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .recording_since(since)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn latest_calls(&self, limit: u64) -> BoxFuture<'_, Result<Vec<Call>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .latest(limit)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn audio_older_than(
        &self,
        before: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Call>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .audio_older_than(before)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn mark_audio_gone<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.calls
                .mark_audio_gone(id)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn add_line<'a>(
        &'a self,
        id: &'a CallId,
        heard: HeardLine,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), CallStorageError>> {
        Box::pin(async move {
            self.calls
                .add_line(id, heard, at)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn last_lines<'a>(
        &'a self,
        id: &'a CallId,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<LiveLine>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .last_lines(id, limit)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn lines_after<'a>(
        &'a self,
        id: &'a CallId,
        t: f64,
    ) -> BoxFuture<'a, Result<Vec<LiveLine>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .lines_after(id, t)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn call_lang<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Option<String>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .call_lang(id)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn live_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<LiveCall>, CallStorageError>> {
        Box::pin(async move {
            Ok(self
                .calls
                .live_since(since)
                .await
                .map_err(|err| CallStorageError(err.to_string()))?
                .into_iter()
                .map(|row| LiveCall {
                    id: row.id,
                    room: row.room,
                    title: row.title,
                })
                .collect())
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
            self.calls
                .add_hint(id, t, text, at)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn hints<'a>(
        &'a self,
        id: &'a CallId,
    ) -> BoxFuture<'a, Result<Vec<CallHint>, CallStorageError>> {
        Box::pin(async move {
            self.calls
                .hints(id)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<Room>, CallStorageError>> {
        Box::pin(async move {
            self.rooms
                .get(id)
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<Room>, CallStorageError>> {
        Box::pin(async move {
            self.rooms
                .list()
                .await
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn add_event(
        &self,
        new: NewEvent,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, CallStorageError>> {
        Box::pin(async move {
            self.events
                .add(new, at)
                .await
                .map(|ev| ev.is_some())
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }

    fn append_message(
        &self,
        new: NewMessage,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), CallStorageError>> {
        Box::pin(async move {
            let Some(messages) = &self.messages else {
                return Err(CallStorageError("message store unavailable".to_owned()));
            };
            messages
                .append(new, at)
                .await
                .map(|_| ())
                .map_err(|err| CallStorageError(err.to_string()))
        })
    }
}

/// Kernel adapter exposing [`MacService::record`] to `opensecond-plugin-calls`.
#[derive(Clone, Debug)]
struct KernelCallRecorder(MacService);

impl CallRecorderPort for KernelCallRecorder {
    fn record(
        &self,
        action: RecorderCommand,
        body: Value,
    ) -> BoxFuture<'_, Result<Map<String, Value>, MacError>> {
        Box::pin(async move { self.0.record(action, body).await })
    }
}

/// Parameters for constructing a kernel-backed [`CallService`].
#[derive(Debug)]
pub struct KernelCallParams {
    /// Call store.
    pub calls: CallStore,
    /// Room store.
    pub rooms: RoomStore,
    /// Event store.
    pub events: EventStore,
    /// Mac service providing call recording.
    pub mac: MacService,
    /// Call transcriber implementation.
    pub transcriber: Arc<dyn CallTranscriber>,
    /// Clock.
    pub clock: Arc<dyn Clock>,
    /// Random source.
    pub random: Arc<dyn RandomSource>,
    /// Server data directory.
    pub data_dir: PathBuf,
    /// Uploads directory.
    pub uploads_dir: PathBuf,
    /// Retention config.
    pub config: CallsConfig,
}

/// Builds a [`CallService`] backed by the server's database stores and [`MacService`].
#[must_use]
pub fn build_call_service(params: KernelCallParams) -> CallService {
    CallService::new(CallParts {
        storage: Arc::new(KernelCallsStorage {
            calls: params.calls,
            rooms: params.rooms,
            events: params.events,
            messages: None,
        }),
        recorder: Arc::new(KernelCallRecorder(params.mac)),
        transcriber: params.transcriber,
        clock: params.clock,
        random: params.random,
        data_dir: params.data_dir,
        uploads_dir: params.uploads_dir,
        config: params.config,
    })
}

/// Parameters for constructing a kernel-backed [`LiveCallService`].
#[derive(Debug)]
pub struct KernelLiveCallParams {
    /// Call store.
    pub calls: CallStore,
    /// Room store.
    pub rooms: RoomStore,
    /// Message store.
    pub messages: MessageStore,
    /// Event store.
    pub events: EventStore,
    /// Live transcriber implementation.
    pub transcriber: Arc<dyn LiveTranscriber>,
    /// Live call copilot implementation.
    pub copilot: Arc<dyn Copilot>,
    /// Clock.
    pub clock: Arc<dyn Clock>,
    /// Directory storing call artifacts.
    pub dir: PathBuf,
}

/// Builds a [`LiveCallService`] backed by the server's database stores.
#[must_use]
pub fn build_live_call_service(params: KernelLiveCallParams) -> LiveCallService {
    LiveCallService::new(LiveCallParts {
        storage: Arc::new(KernelCallsStorage {
            calls: params.calls,
            rooms: params.rooms,
            events: params.events,
            messages: Some(params.messages),
        }),
        transcriber: params.transcriber,
        copilot: params.copilot,
        clock: params.clock,
        dir: params.dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calls_folder_is_backed_up() {
        assert!(crate::services::backup::DATA_ENTRIES.contains(&FOLDER));
    }
}
