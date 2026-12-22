//! Quick notes and daily diary domain service.

use std::sync::{Arc, OnceLock};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_api::ids::NoteUid;
use opensecond_api::notes::{Note as ApiNote, NoteAuthor as ApiNoteAuthor};
use opensecond_api::time::Day;
use opensecond_core::Clock;
use opensecond_core::memory::notes::{
    Note, NoteAuthor, NoteRefusal, check_day, check_uid, checked_text, day_of, news, written_at,
};
use opensecond_plugin_sdk::{KernelEventPublisher, timestamp_to_api};

use crate::storage::{NoteStorage, NoteStorageError, NotesTelemetryStore, OwnerNoteSave};

/// Setting key tracking when Main's assistant last consumed new owner notes.
pub const NOTES_SEEN_KEY: &str = "notesSeen";

/// Why a note was not saved.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NoteError {
    /// The note is not one the diary takes.
    #[error(transparent)]
    Refused(#[from] NoteRefusal),
    /// The backing storage failed.
    #[error(transparent)]
    Storage(#[from] NoteStorageError),
}

/// Keeps the owner's quick notes and the assistant's daily diary entries.
#[derive(Clone, Debug)]
pub struct NoteService {
    storage: Arc<dyn NoteStorage>,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
    telemetry: Arc<OnceLock<(NotesTelemetryStore, Option<KernelEventPublisher>)>>,
}

impl NoteService {
    /// Creates a note service backed by `storage`, whose calendar days follow `zone`.
    #[must_use]
    pub fn new(storage: Arc<dyn NoteStorage>, clock: Arc<dyn Clock>, zone: TimeZone) -> Self {
        Self {
            storage,
            clock,
            zone,
            telemetry: Arc::new(OnceLock::new()),
        }
    }

    /// Attaches plugin-isolated telemetry storage and optional kernel event publisher.
    pub(crate) fn attach_telemetry(
        &self,
        store: NotesTelemetryStore,
        events: Option<KernelEventPublisher>,
    ) {
        drop(self.telemetry.set((store, events)));
    }

    /// The time zone notes' days are in.
    #[must_use]
    pub fn zone(&self) -> &TimeZone {
        &self.zone
    }

    /// Today, in the notes' time zone.
    #[must_use]
    pub fn today(&self) -> String {
        day_of(self.clock.now(), &self.zone)
    }

    /// Returns notes for days `from..=to` (`None`: unbounded), newest first.
    ///
    /// # Errors
    ///
    /// [`NoteStorageError`] when the backing store fails.
    pub async fn list(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<Note>, NoteStorageError> {
        self.storage.list(from, to).await
    }

    /// Saves a new note or updates an existing one by `uid`; an empty `text` deletes it.
    ///
    /// # Errors
    ///
    /// [`NoteError::Refused`] for an invalid `uid` or text; [`NoteError::Storage`] on store failure.
    pub async fn save(
        &self,
        uid: &str,
        text: &str,
        at: Option<&str>,
    ) -> Result<Option<Note>, NoteError> {
        check_uid(uid)?;
        let text = checked_text(text)?;
        let now = self.clock.now();
        if text.is_empty() {
            self.storage.delete_owners(uid).await?;
            self.record_telemetry(
                format!("del:{uid}:{}", now.as_nanosecond()),
                "note_deleted",
                None,
                now,
            )
            .await;
            return Ok(None);
        }
        let at = written_at(at, now);
        let day = day_of(at, &self.zone);
        let saved = self
            .storage
            .save_owners(
                OwnerNoteSave {
                    uid: uid.to_owned(),
                    text: text.to_owned(),
                    at,
                    day: day.clone(),
                },
                now,
            )
            .await?;
        self.record_telemetry(
            format!("save:{uid}:{}", now.as_nanosecond()),
            "note_saved",
            Some(day),
            now,
        )
        .await;
        Ok(Some(saved))
    }

    /// Writes the assistant's diary entry for `day` (`None`: today), replacing any prior entry.
    ///
    /// # Errors
    ///
    /// [`NoteError::Refused`] for a malformed or future `day`; [`NoteError::Storage`] on store failure.
    pub async fn write(&self, text: &str, day: Option<&str>) -> Result<Note, NoteError> {
        let today = self.today();
        let day = day.filter(|d| !d.is_empty()).unwrap_or(&today);
        check_day(day, &today)?;
        let now = self.clock.now();
        let saved = self
            .storage
            .write_assistants(day.to_owned(), text.trim().to_owned(), now)
            .await?;
        self.record_telemetry(
            format!("diary:{day}:{}", now.as_nanosecond()),
            "diary_written",
            Some(saved.day.clone()),
            now,
        )
        .await;
        Ok(saved)
    }

    /// Returns owner notes created or edited since Main's assistant last consumed them, formatted
    /// as a paragraph (empty when none), advancing the `notesSeen` watermark once.
    ///
    /// # Errors
    ///
    /// [`NoteStorageError`] when reading or advancing the store fails.
    pub async fn take_new(&self) -> Result<String, NoteStorageError> {
        let seen = self
            .storage
            .get_notes_seen()
            .await?
            .and_then(|value| value.parse::<Timestamp>().ok());
        let fresh = self.storage.owners_changed_after(seen).await?;
        let Some(newest) = fresh.iter().map(|note| note.updated).max() else {
            return Ok(String::new());
        };
        self.storage
            .set_notes_seen(opensecond_core::memory::iso(newest))
            .await?;
        Ok(news(&fresh, seen, &self.today(), &self.zone))
    }

    async fn record_telemetry(
        &self,
        entry_id: String,
        action: &str,
        day: Option<String>,
        now: Timestamp,
    ) {
        if let Some((store, events)) = self.telemetry.get() {
            if let Err(err) = store
                .record(entry_id, action, day.clone(), now.as_second())
                .await
            {
                tracing::debug!(%err, "failed to record notes telemetry");
            }
            if let Some(publisher) = events
                && let Err(err) = publisher.publish(action, serde_json::json!({ "day": day }))
            {
                tracing::debug!(%err, "failed to publish notes event");
            }
        }
    }
}

/// Converts a core [`Note`] to the API wire representation.
#[must_use]
pub fn note_to_api(note: Note) -> ApiNote {
    ApiNote {
        uid: NoteUid::new(note.uid),
        who: match note.who {
            NoteAuthor::Owner => ApiNoteAuthor::Person,
            NoteAuthor::Assistant => ApiNoteAuthor::Assistant,
        },
        day: Day::new(note.day),
        at: timestamp_to_api(note.at),
        text: note.text,
        created: timestamp_to_api(note.created),
        updated: timestamp_to_api(note.updated),
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use opensecond_core::ManualClock;

    use super::*;
    use crate::storage::MemoryNoteStorage;

    #[tokio::test]
    async fn save_edit_delete_diary_write_and_take_new_watermark() {
        let clock = Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap()));
        let svc = NoteService::new(
            Arc::new(MemoryNoteStorage::new()),
            clock.clone(),
            TimeZone::UTC,
        );

        assert_eq!(svc.today(), "2026-10-21");
        assert!(matches!(
            svc.save("bad", "hi", None).await,
            Err(NoteError::Refused(_))
        ));

        let saved = svc
            .save("note-0001", "  Slept well  ", Some("2020-01-01T08:00:00Z"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.text, "Slept well");
        assert_eq!(saved.day, "2020-01-01");
        let api_note = note_to_api(saved.clone());
        assert_eq!(api_note.who, ApiNoteAuthor::Person);

        let edited = svc
            .save("note-0001", "Slept better", None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(edited.at, saved.at);
        assert_eq!(edited.text, "Slept better");

        let news_once = svc.take_new().await.unwrap();
        assert!(news_once.contains("Slept better"));
        assert_eq!(svc.take_new().await.unwrap(), "");

        clock.advance(SignedDuration::from_mins(5));
        let entry = svc.write("A calm and productive day.", None).await.unwrap();
        assert_eq!(entry.day, "2026-10-21");
        assert_eq!(note_to_api(entry).who, ApiNoteAuthor::Assistant);
        assert!(matches!(
            svc.write("Future entry.", Some("2999-01-01")).await,
            Err(NoteError::Refused(_))
        ));

        assert!(svc.save("note-0001", "", None).await.unwrap().is_none());
        assert_eq!(svc.list(None, None).await.unwrap().len(), 1);
    }
}
