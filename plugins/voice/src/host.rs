//! Domain-neutral host bridge traits and plugin-isolated session telemetry for Voice.

use std::fmt;
use std::sync::{Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::voice::LastCall;
use opensecond_core::{MessageId, RoomId};
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam};
use serde_json::Value;

/// Maximum telemetry rows retained in `plugin_voice_sessions`.
const MAX_SESSIONS_KEPT: usize = 200;

/// Error returned by a [`VoiceStorage`] backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct VoiceStorageError(pub String);

/// Error returned by a [`VoiceTalkBridge`] implementation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct VoiceTalkError(pub String);

/// Result of routing a voice ask into a room's conversation loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceAskOutcome {
    /// The message was accepted into chat with identifier `id`.
    Message {
        /// Identifier of the newly persisted user message.
        id: MessageId,
        /// Whether the server is draining for restart and will reply after restart.
        draining: bool,
    },
    /// The message was queued behind active room work.
    Queued,
}

/// Domain-neutral persistence port injected by the microkernel host.
pub trait VoiceStorage: fmt::Debug + Send + Sync {
    /// Reads the saved report of the last voice call.
    fn get_last_call(&self) -> BoxFuture<'_, Result<Option<LastCall>, VoiceStorageError>>;

    /// Stores the report of the most recent voice call.
    fn set_last_call(&self, call: &LastCall) -> BoxFuture<'_, Result<(), VoiceStorageError>>;

    /// Returns the owner's configured custom assistant name, if any.
    fn assistant_name(&self) -> BoxFuture<'_, Result<Option<String>, VoiceStorageError>>;

    /// Appends a follow-up `voice` event into `room` at timestamp `at`.
    fn add_voice_event(
        &self,
        room: RoomId,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), VoiceStorageError>>;

    /// Returns the first non-empty assistant reply in `room` created strictly after `after`.
    fn assistant_reply_after(
        &self,
        room: RoomId,
        after: MessageId,
    ) -> BoxFuture<'_, Result<Option<String>, VoiceStorageError>>;
}

/// In-memory [`VoiceStorage`] implementation for standalone unit tests.
#[derive(Debug, Default)]
pub struct MemoryVoiceStorage {
    state: Mutex<MemoryState>,
}

#[derive(Debug, Default)]
struct MemoryState {
    last_call: Option<LastCall>,
    assistant_name: Option<String>,
    events: Vec<(RoomId, String, Timestamp)>,
    reply: Option<String>,
}

impl MemoryVoiceStorage {
    /// Creates an empty in-memory voice storage backend.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures a canned assistant reply returned by `assistant_reply_after`.
    pub fn set_reply(&self, reply: impl Into<String>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reply = Some(reply.into());
    }

    /// Returns recorded voice follow-up events.
    #[must_use]
    pub fn events(&self) -> Vec<(RoomId, String, Timestamp)> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .events
            .clone()
    }
}

impl VoiceStorage for MemoryVoiceStorage {
    fn get_last_call(&self) -> BoxFuture<'_, Result<Option<LastCall>, VoiceStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .last_call
                .clone())
        })
    }

    fn set_last_call(&self, call: &LastCall) -> BoxFuture<'_, Result<(), VoiceStorageError>> {
        let call = call.clone();
        Box::pin(async move {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .last_call = Some(call);
            Ok(())
        })
    }

    fn assistant_name(&self) -> BoxFuture<'_, Result<Option<String>, VoiceStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .assistant_name
                .clone())
        })
    }

    fn add_voice_event(
        &self,
        room: RoomId,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), VoiceStorageError>> {
        Box::pin(async move {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .events
                .push((room, text, at));
            Ok(())
        })
    }

    fn assistant_reply_after(
        &self,
        _room: RoomId,
        _after: MessageId,
    ) -> BoxFuture<'_, Result<Option<String>, VoiceStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .reply
                .clone())
        })
    }
}

/// Narrow kernel bridge forwarding `POST /api/voice/ask` into the room conversation loop.
pub trait VoiceTalkBridge: fmt::Debug + Send + Sync {
    /// Posts `text` into `room` as a user turn and returns its acceptance outcome.
    fn say_voice(
        &self,
        room: RoomId,
        text: String,
    ) -> BoxFuture<'_, Result<VoiceAskOutcome, VoiceTalkError>>;
}

/// Default bridge rejecting voice asks until the kernel binds a talk handler.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoVoiceTalkBridge;

impl VoiceTalkBridge for NoVoiceTalkBridge {
    fn say_voice(
        &self,
        _room: RoomId,
        _text: String,
    ) -> BoxFuture<'_, Result<VoiceAskOutcome, VoiceTalkError>> {
        Box::pin(async { Err(VoiceTalkError("voice talk bridge not bound".to_owned())) })
    }
}

/// Plugin-isolated SQLite telemetry store backed by `plugin_voice_sessions`.
#[derive(Clone, Debug)]
pub(crate) struct VoiceTelemetryStore {
    store: PluginStoreHandle,
}

impl VoiceTelemetryStore {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn record(
        &self,
        session_id: String,
        kind: &str,
        room_id: Option<i64>,
        seconds: Option<f64>,
        summary: Option<String>,
        created_at_secs: i64,
    ) -> Result<(), PluginError> {
        let room_param = room_id.map_or(SqlParam::Null, SqlParam::Integer);
        let seconds_param = seconds.map_or(SqlParam::Null, SqlParam::Real);
        let summary_param = summary.map_or(SqlParam::Null, SqlParam::Text);
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_voice_sessions \
                 (session_id, kind, room_id, seconds, summary, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(session_id),
                    SqlParam::Text(kind.to_owned()),
                    room_param,
                    seconds_param,
                    summary_param,
                    SqlParam::Integer(created_at_secs),
                ],
            )
            .await?;
        self.prune().await
    }

    async fn prune(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_SESSIONS_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT session_id FROM plugin_voice_sessions \
                 ORDER BY created_at_secs DESC, session_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Some(id) = row.get("session_id").and_then(Value::as_str) {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_voice_sessions WHERE session_id = ?",
                        vec![SqlParam::Text(id.to_owned())],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn count(&self) -> Result<usize, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT COUNT(*) AS cnt FROM plugin_voice_sessions",
                Vec::new(),
            )
            .await?;
        let cnt = rows
            .first()
            .and_then(|r| r.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        Ok(usize::try_from(cnt).unwrap_or(0))
    }
}
