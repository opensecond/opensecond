//! Domain-neutral persistence, theme port, host bridge, and audit telemetry for Family Rooms.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fmt;
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};

use axum::response::sse::Event;
use futures_util::Stream;
use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::ids::MessageId as ApiMessageId;
use opensecond_api::live::Live;
use opensecond_api::theme::{ThemeChoice, ThemePage};
use opensecond_core::message::Message;
use opensecond_core::push::{ApnsEnv, ApnsToken};
use opensecond_core::room::Room;
use opensecond_core::{MessageId, RoomId};
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam};
use serde_json::Value;

/// Maximum audit entries retained in `plugin_family_audit`.
const MAX_AUDIT_KEPT: usize = 200;

/// Error returned by a [`FamilyStorage`] or host bridge backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct FamilyStorageError(pub String);

/// Error returned by a [`FamilyThemePort`] backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FamilyThemeError {
    /// Theme change rejected as invalid.
    #[error("{0}")]
    Refused(String),
    /// Backing storage failed.
    #[error("{0}")]
    Storage(String),
}

/// Error returned when sending a family member's message into their room.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FamilyTalkError {
    /// Too many messages are already waiting in the room.
    #[error("{0}")]
    TooManyWaiting(String),
    /// The server is shutting down.
    #[error("{0}")]
    Draining(String),
    /// Unexpected failure posting the message.
    #[error("{0}")]
    Failed(String),
}

/// Domain-neutral persistence port for family rooms and push devices.
pub trait FamilyStorage: fmt::Debug + Send + Sync {
    /// Lists all rooms belonging to `person`.
    fn rooms_of<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Room>, FamilyStorageError>>;

    /// Returns `person`'s Home room, creating it on first access.
    fn home_room<'a>(
        &'a self,
        person: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Room, FamilyStorageError>>;

    /// Returns up to `limit` messages in `room` strictly older than `before`, oldest first.
    fn conversation(
        &self,
        room: RoomId,
        before: Option<MessageId>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<Message>, FamilyStorageError>>;

    /// Returns the family member owning `room`, or `None` for owner rooms.
    fn person_of(&self, room: RoomId) -> BoxFuture<'_, Result<Option<String>, FamilyStorageError>>;

    /// Registers a family member's APNs device token separately from owner devices.
    fn register_device<'a>(
        &'a self,
        token: &'a ApnsToken,
        env: ApnsEnv,
        person: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), FamilyStorageError>>;

    /// Returns `(token, env)` pairs registered for `person`.
    fn devices_of<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<Vec<(String, String)>, FamilyStorageError>>;
}

/// Narrow port isolating `plugins/family` from sibling theme plugin crates.
pub trait FamilyThemePort: fmt::Debug + Send + Sync {
    /// Returns `person`'s current [`ThemeChoice`].
    fn choice<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<ThemeChoice, FamilyThemeError>>;

    /// Returns `person`'s full [`ThemePage`].
    fn page<'a>(&'a self, person: &'a str) -> BoxFuture<'a, Result<ThemePage, FamilyThemeError>>;

    /// Applies `change` to `person`'s theme (or previews it without saving) and returns the page.
    fn change<'a>(
        &'a self,
        person: &'a str,
        change: &'a Value,
        preview: bool,
    ) -> BoxFuture<'a, Result<ThemePage, FamilyThemeError>>;
}

/// Narrow host bridge providing presence, live SSE streams, room messaging, and read receipts.
pub trait FamilyHostBridge: fmt::Debug + Send + Sync {
    /// Marks `room` as actively viewed (suppressing push alerts for replies).
    fn presence_looking(&self, room: RoomId);

    /// Returns the current live snapshot for `room`, if working.
    fn live_now(&self, room: RoomId) -> Option<Live>;

    /// Subscribes to live SSE events for `room`.
    fn live_stream(
        &self,
        room: RoomId,
    ) -> Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>>;

    /// Posts `text` into `room` and returns the message (or queued) identifier.
    fn talk(
        &self,
        room: RoomId,
        text: String,
    ) -> BoxFuture<'_, Result<ApiMessageId, FamilyTalkError>>;

    /// Marks `room` as read.
    fn seen(&self, room: RoomId) -> BoxFuture<'_, Result<(), FamilyStorageError>>;
}

/// Default no-op theme port returning default theme values until bound by the kernel host.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFamilyTheme;

impl FamilyThemePort for NoFamilyTheme {
    fn choice<'a>(
        &'a self,
        _person: &'a str,
    ) -> BoxFuture<'a, Result<ThemeChoice, FamilyThemeError>> {
        Box::pin(async { Ok(ThemeChoice::default()) })
    }

    fn page<'a>(&'a self, _person: &'a str) -> BoxFuture<'a, Result<ThemePage, FamilyThemeError>> {
        Box::pin(async {
            Err(FamilyThemeError::Storage(
                "family theme port not bound".to_owned(),
            ))
        })
    }

    fn change<'a>(
        &'a self,
        _person: &'a str,
        _change: &'a Value,
        _preview: bool,
    ) -> BoxFuture<'a, Result<ThemePage, FamilyThemeError>> {
        Box::pin(async {
            Err(FamilyThemeError::Storage(
                "family theme port not bound".to_owned(),
            ))
        })
    }
}

/// Default host bridge returning empty state and rejecting writes until bound.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFamilyHost;

impl FamilyHostBridge for NoFamilyHost {
    fn presence_looking(&self, _room: RoomId) {}

    fn live_now(&self, _room: RoomId) -> Option<Live> {
        None
    }

    fn live_stream(
        &self,
        _room: RoomId,
    ) -> Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> {
        Box::pin(futures_util::stream::empty())
    }

    fn talk(
        &self,
        _room: RoomId,
        _text: String,
    ) -> BoxFuture<'_, Result<ApiMessageId, FamilyTalkError>> {
        Box::pin(async { Err(FamilyTalkError::Failed("family host not bound".to_owned())) })
    }

    fn seen(&self, _room: RoomId) -> BoxFuture<'_, Result<(), FamilyStorageError>> {
        Box::pin(async { Ok(()) })
    }
}

/// In-memory [`FamilyStorage`] implementation for standalone unit tests.
#[derive(Debug, Default)]
pub struct MemoryFamilyStorage {
    state: Mutex<MemoryState>,
}

#[derive(Debug, Default)]
struct MemoryState {
    next_room_id: i64,
    rooms: BTreeMap<String, Vec<Room>>,
    owners: BTreeMap<RoomId, String>,
    devices: BTreeMap<String, Vec<(String, String)>>,
}

impl MemoryFamilyStorage {
    /// Creates an empty in-memory family store.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MemoryState {
                next_room_id: 10,
                ..MemoryState::default()
            }),
        }
    }
}

impl FamilyStorage for MemoryFamilyStorage {
    fn rooms_of<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Room>, FamilyStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .rooms
                .get(person)
                .cloned()
                .unwrap_or_default())
        })
    }

    fn home_room<'a>(
        &'a self,
        person: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Room, FamilyStorageError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(existing) = guard
                .rooms
                .get(person)
                .and_then(|list| list.first())
                .cloned()
            {
                return Ok(existing);
            }
            let id = RoomId::new(guard.next_room_id);
            guard.next_room_id += 1;
            let room = Room {
                id,
                name: "Home".to_owned(),
                created_at: now,
                seen_at: None,
                seen_through: None,
                project: None,
                parent: None,
                task: None,
                anchor: None,
                archived_at: None,
                group_brief: None,
                group_brief_version: 0,
                group_brief_updated_by: None,
                lead_agent_id: None,
            };
            guard
                .rooms
                .entry(person.to_owned())
                .or_default()
                .push(room.clone());
            guard.owners.insert(id, person.to_owned());
            Ok(room)
        })
    }

    fn conversation(
        &self,
        _room: RoomId,
        _before: Option<MessageId>,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<Message>, FamilyStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn person_of(&self, room: RoomId) -> BoxFuture<'_, Result<Option<String>, FamilyStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .owners
                .get(&room)
                .cloned())
        })
    }

    fn register_device<'a>(
        &'a self,
        token: &'a ApnsToken,
        env: ApnsEnv,
        person: &'a str,
        _now: Timestamp,
    ) -> BoxFuture<'a, Result<(), FamilyStorageError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .devices
                .entry(person.to_owned())
                .or_default()
                .push((token.as_str().to_owned(), env.as_str().to_owned()));
            Ok(())
        })
    }

    fn devices_of<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<Vec<(String, String)>, FamilyStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .devices
                .get(person)
                .cloned()
                .unwrap_or_default())
        })
    }
}

/// Plugin-isolated SQLite audit store backed by `plugin_family_audit`.
#[derive(Clone, Debug)]
pub(crate) struct FamilyAuditStore {
    store: PluginStoreHandle,
}

impl FamilyAuditStore {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn record(
        &self,
        event_id: String,
        person: String,
        action: &str,
        room_id: Option<i64>,
        created_at_secs: i64,
    ) -> Result<(), PluginError> {
        let room_param = room_id.map_or(SqlParam::Null, SqlParam::Integer);
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_family_audit \
                 (event_id, person, action, room_id, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(event_id),
                    SqlParam::Text(person),
                    SqlParam::Text(action.to_owned()),
                    room_param,
                    SqlParam::Integer(created_at_secs),
                ],
            )
            .await?;
        self.prune().await
    }

    async fn prune(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_AUDIT_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT event_id FROM plugin_family_audit \
                 ORDER BY created_at_secs DESC, event_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Some(id) = row.get("event_id").and_then(Value::as_str) {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_family_audit WHERE event_id = ?",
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
                "SELECT COUNT(*) AS cnt FROM plugin_family_audit",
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
