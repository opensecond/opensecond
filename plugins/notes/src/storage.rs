//! Domain-neutral persistence, recall bridge, and plugin-isolated telemetry for Notes & Diary.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::memory::notes::{Note, NoteAuthor, assistant_uid};
use opensecond_core::memory::recall::Found;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam};
use serde_json::Value;

/// Maximum telemetry entries retained in `plugin_notes_activity`.
const MAX_ACTIVITY_KEPT: usize = 200;

/// Error returned by a [`NoteStorage`] or [`NoteRecallBridge`] backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct NoteStorageError(pub String);

/// Owned payload representing an owner quick note to insert or update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerNoteSave {
    /// Client-assigned stable note ID.
    pub uid: String,
    /// Trimmed note text.
    pub text: String,
    /// Timestamp when the note was written.
    pub at: Timestamp,
    /// Local calendar day (`YYYY-MM-DD`).
    pub day: String,
}

/// Domain-neutral persistence port injected by the microkernel host.
pub trait NoteStorage: fmt::Debug + Send + Sync {
    /// Returns notes within `from..=to` (inclusive; `None` means unbounded), newest first.
    fn list(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> BoxFuture<'_, Result<Vec<Note>, NoteStorageError>>;

    /// Deletes the owner note identified by `uid` (no-op if absent).
    fn delete_owners(&self, uid: &str) -> BoxFuture<'_, Result<(), NoteStorageError>>;

    /// Inserts or updates an owner note, preserving its original `at` timestamp on edits.
    fn save_owners(
        &self,
        note: OwnerNoteSave,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<Note, NoteStorageError>>;

    /// Replaces the assistant's diary entry for `day`.
    fn write_assistants(
        &self,
        day: String,
        text: String,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<Note, NoteStorageError>>;

    /// Returns owner notes created or updated strictly after `seen` (all when `None`).
    fn owners_changed_after(
        &self,
        seen: Option<Timestamp>,
    ) -> BoxFuture<'_, Result<Vec<Note>, NoteStorageError>>;

    /// Reads the `notesSeen` watermark string.
    fn get_notes_seen(&self) -> BoxFuture<'_, Result<Option<String>, NoteStorageError>>;

    /// Persists the `notesSeen` watermark string.
    fn set_notes_seen(&self, iso: String) -> BoxFuture<'_, Result<(), NoteStorageError>>;
}

/// Narrow bridge delegating `note_search` queries to the kernel's recall index.
pub trait NoteRecallBridge: fmt::Debug + Send + Sync {
    /// Searches indexed quick notes for `query`, returning up to `limit` hits.
    fn search_notes<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Found, NoteStorageError>>;
}

/// Default recall bridge returning zero hits until bound by the kernel host.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoNoteRecall;

impl NoteRecallBridge for NoNoteRecall {
    fn search_notes<'a>(
        &'a self,
        _query: &'a str,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Found, NoteStorageError>> {
        Box::pin(async {
            Ok(Found {
                hits: Vec::new(),
                meaning: false,
                indexed: 0,
                embedded: 0,
            })
        })
    }
}

/// In-memory [`NoteStorage`] implementation for standalone unit tests.
#[derive(Debug, Default)]
pub struct MemoryNoteStorage {
    state: Mutex<MemoryState>,
}

#[derive(Debug, Default)]
struct MemoryState {
    notes: BTreeMap<String, Note>,
    notes_seen: Option<String>,
}

impl MemoryNoteStorage {
    /// Creates an empty in-memory note store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl NoteStorage for MemoryNoteStorage {
    fn list(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> BoxFuture<'_, Result<Vec<Note>, NoteStorageError>> {
        let from = from.map(ToOwned::to_owned);
        let to = to.map(ToOwned::to_owned);
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let mut out: Vec<Note> = guard
                .notes
                .values()
                .filter(|note| {
                    from.as_deref()
                        .is_none_or(|start| note.day.as_str() >= start)
                        && to.as_deref().is_none_or(|end| note.day.as_str() <= end)
                })
                .cloned()
                .collect();
            out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.uid.cmp(&a.uid)));
            Ok(out)
        })
    }

    fn delete_owners(&self, uid: &str) -> BoxFuture<'_, Result<(), NoteStorageError>> {
        let uid = uid.to_owned();
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if guard
                .notes
                .get(&uid)
                .is_some_and(|n| n.who == NoteAuthor::Owner)
            {
                guard.notes.remove(&uid);
            }
            Ok(())
        })
    }

    fn save_owners(
        &self,
        note: OwnerNoteSave,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<Note, NoteStorageError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let saved = if let Some(existing) = guard.notes.get(&note.uid) {
                Note {
                    uid: existing.uid.clone(),
                    who: NoteAuthor::Owner,
                    day: existing.day.clone(),
                    at: existing.at,
                    text: note.text,
                    created: existing.created,
                    updated: now,
                }
            } else {
                Note {
                    uid: note.uid.clone(),
                    who: NoteAuthor::Owner,
                    day: note.day,
                    at: note.at,
                    text: note.text,
                    created: now,
                    updated: now,
                }
            };
            guard.notes.insert(note.uid, saved.clone());
            Ok(saved)
        })
    }

    fn write_assistants(
        &self,
        day: String,
        text: String,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<Note, NoteStorageError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let uid = assistant_uid(&day);
            let created = guard
                .notes
                .get(&uid)
                .map_or(now, |existing| existing.created);
            let saved = Note {
                uid: uid.clone(),
                who: NoteAuthor::Assistant,
                day,
                at: now,
                text,
                created,
                updated: now,
            };
            guard.notes.insert(uid, saved.clone());
            Ok(saved)
        })
    }

    fn owners_changed_after(
        &self,
        seen: Option<Timestamp>,
    ) -> BoxFuture<'_, Result<Vec<Note>, NoteStorageError>> {
        Box::pin(async move {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let mut out: Vec<Note> = guard
                .notes
                .values()
                .filter(|note| {
                    note.who == NoteAuthor::Owner && seen.is_none_or(|ts| note.updated > ts)
                })
                .cloned()
                .collect();
            out.sort_by(|a, b| a.updated.cmp(&b.updated).then_with(|| a.uid.cmp(&b.uid)));
            Ok(out)
        })
    }

    fn get_notes_seen(&self) -> BoxFuture<'_, Result<Option<String>, NoteStorageError>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .notes_seen
                .clone())
        })
    }

    fn set_notes_seen(&self, iso: String) -> BoxFuture<'_, Result<(), NoteStorageError>> {
        Box::pin(async move {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .notes_seen = Some(iso);
            Ok(())
        })
    }
}

/// Plugin-isolated SQLite telemetry store backed by `plugin_notes_activity`.
#[derive(Clone, Debug)]
pub(crate) struct NotesTelemetryStore {
    store: PluginStoreHandle,
}

impl NotesTelemetryStore {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn record(
        &self,
        entry_id: String,
        action: &str,
        day: Option<String>,
        created_at_secs: i64,
    ) -> Result<(), PluginError> {
        let day_param = day.map_or(SqlParam::Null, SqlParam::Text);
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_notes_activity \
                 (entry_id, action, day, created_at_secs) \
                 VALUES (?, ?, ?, ?)",
                vec![
                    SqlParam::Text(entry_id),
                    SqlParam::Text(action.to_owned()),
                    day_param,
                    SqlParam::Integer(created_at_secs),
                ],
            )
            .await?;
        self.prune().await
    }

    async fn prune(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_ACTIVITY_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT entry_id FROM plugin_notes_activity \
                 ORDER BY created_at_secs DESC, entry_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Some(id) = row.get("entry_id").and_then(Value::as_str) {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_notes_activity WHERE entry_id = ?",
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
                "SELECT COUNT(*) AS cnt FROM plugin_notes_activity",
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
