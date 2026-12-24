//! Kernel adapter bridging `opensecond-plugin-notes` to `opensecond-db` stores and recall.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::Clock;
use opensecond_core::memory::notes::Note;
use opensecond_core::memory::recall::{Filter, Found, source};
use opensecond_db::{NoteStore, OwnerNote, SettingKey, SettingStore};
pub use opensecond_plugin_notes::{
    MemoryNoteStorage, NOTES_SEEN_KEY, NoNoteRecall, NoteError, NoteRecallBridge, NoteService,
    NoteStorage, NoteStorageError, OwnerNoteSave, note_to_api,
};

use crate::services::recall::RecallService;

/// Builds a [`NoteService`] backed by the kernel `NoteStore` and `SettingStore`.
#[must_use]
pub fn build_note_service(
    notes: NoteStore,
    settings: SettingStore,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
) -> NoteService {
    NoteService::new(Arc::new(KernelNoteStorage { notes, settings }), clock, zone)
}

#[derive(Clone, Debug)]
struct KernelNoteStorage {
    notes: NoteStore,
    settings: SettingStore,
}

impl NoteStorage for KernelNoteStorage {
    fn list(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> BoxFuture<'_, Result<Vec<Note>, NoteStorageError>> {
        let from = from.map(ToOwned::to_owned);
        let to = to.map(ToOwned::to_owned);
        Box::pin(async move {
            self.notes
                .list(from.as_deref(), to.as_deref())
                .await
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }

    fn delete_owners(&self, uid: &str) -> BoxFuture<'_, Result<(), NoteStorageError>> {
        let uid = uid.to_owned();
        Box::pin(async move {
            self.notes
                .delete_owners(&uid)
                .await
                .map(|_| ())
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }

    fn save_owners(
        &self,
        note: OwnerNoteSave,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<Note, NoteStorageError>> {
        Box::pin(async move {
            let db_note = OwnerNote {
                uid: &note.uid,
                text: &note.text,
                at: note.at,
                day: &note.day,
            };
            self.notes
                .save_owners(&db_note, now)
                .await
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }

    fn write_assistants(
        &self,
        day: String,
        text: String,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<Note, NoteStorageError>> {
        Box::pin(async move {
            self.notes
                .write_assistants(&day, &text, now)
                .await
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }

    fn owners_changed_after(
        &self,
        seen: Option<Timestamp>,
    ) -> BoxFuture<'_, Result<Vec<Note>, NoteStorageError>> {
        Box::pin(async move {
            self.notes
                .owners_changed_after(seen)
                .await
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }

    fn get_notes_seen(&self) -> BoxFuture<'_, Result<Option<String>, NoteStorageError>> {
        let key: SettingKey<String> = SettingKey::new(NOTES_SEEN_KEY);
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }

    fn set_notes_seen(&self, iso: String) -> BoxFuture<'_, Result<(), NoteStorageError>> {
        let key: SettingKey<String> = SettingKey::new(NOTES_SEEN_KEY);
        Box::pin(async move {
            self.settings
                .set(&key, &iso)
                .await
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }
}

/// Kernel recall bridge restricting `note_search` queries to the `note` source.
#[derive(Clone, Debug)]
pub(crate) struct KernelNoteRecall {
    recall: RecallService,
}

impl KernelNoteRecall {
    pub(crate) fn new(recall: RecallService) -> Self {
        Self { recall }
    }
}

impl NoteRecallBridge for KernelNoteRecall {
    fn search_notes<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Found, NoteStorageError>> {
        Box::pin(async move {
            let filter = Filter {
                source: Some(source::NOTE.to_owned()),
                ..Filter::default()
            };
            let scope = opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            };
            self.recall
                .search(query, limit, &filter, &scope)
                .await
                .map_err(|err| NoteStorageError(err.to_string()))
        })
    }
}
