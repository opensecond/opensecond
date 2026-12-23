//! Learning from corrections (`opensecond_core::memory::learning`), owned by
//! `opensecond-plugin-memory`.

use std::sync::Arc;

use jiff::SignedDuration;
use opensecond_core::memory::learning::{
    ChatLine, ChatPage, Correction, Lesson, Trial, TrialJudge, trial_window,
};
use opensecond_core::{Clock, RoomId};

use crate::host::{LearningStorage, MemoryStorageError};
use crate::learning::{
    LogCorrection, apply_lesson_drop, apply_lesson_upsert, build_new_correction, decode_lessons,
    detect_correction_candidate, format_chat_log_page, format_rules_text, select_open_trials,
};

/// Keeps what the assistant learns over a [`LearningStorage`] backend.
#[derive(Clone, Debug)]
pub struct LearningService {
    storage: Arc<dyn LearningStorage>,
    clock: Arc<dyn Clock>,
}

impl LearningService {
    /// Creates a [`LearningService`] backed by `storage` and `clock`.
    #[must_use]
    pub fn new(storage: Arc<dyn LearningStorage>, clock: Arc<dyn Clock>) -> Self {
        Self { storage, clock }
    }

    /// Logs a correction the assistant gives; returns its id (trial rule is `T<id>`).
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn log(&self, correction: LogCorrection) -> Result<i64, MemoryStorageError> {
        let entry = build_new_correction(correction, self.clock.now());
        self.storage.log_correction(entry).await
    }

    /// Logs the owner's message `said` as a candidate correction when it sounds like one.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn notice(
        &self,
        said: &str,
        last_answer: Option<&str>,
    ) -> Result<Option<i64>, MemoryStorageError> {
        let Some(candidate) = detect_correction_candidate(said, last_answer, self.clock.now())
        else {
            return Ok(None);
        };
        let id = self.storage.log_correction(candidate).await?;
        Ok(Some(id))
    }

    /// The corrections of the last `days` days, oldest first.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn corrections(&self, days: i64) -> Result<Vec<Correction>, MemoryStorageError> {
        self.storage
            .corrections_since(self.clock.now() - SignedDuration::from_hours(24 * days))
            .await
    }

    /// Candidates noticed in the last `days` days waiting for triage, oldest first.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn untriaged(&self, days: i64) -> Result<Vec<Correction>, MemoryStorageError> {
        self.storage
            .untriaged_since(self.clock.now() - SignedDuration::from_hours(24 * days))
            .await
    }

    /// Triages candidate `id`.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn triage(
        &self,
        id: i64,
        lesson: Option<&str>,
        lesson_to_owner: Option<&str>,
    ) -> Result<bool, MemoryStorageError> {
        self.storage.triage(id, lesson, lesson_to_owner).await
    }

    /// The standing rules, by number.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn lessons(&self) -> Result<Vec<Lesson>, MemoryStorageError> {
        Ok(decode_lessons(self.storage.get_stored_lessons().await?))
    }

    /// Keeps a standing rule (new when `id` is `None`).
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn set_lesson(
        &self,
        id: Option<i64>,
        text: &str,
        trial: Option<i64>,
    ) -> Result<i64, MemoryStorageError> {
        self.keep_rule(id, text, trial.map(|trial| (trial, TrialJudge::Review)))
            .await
    }

    /// Keeps trial rule `id` now, promoting it to a standing rule.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn keep_trial(
        &self,
        id: i64,
        by: TrialJudge,
    ) -> Result<Option<i64>, MemoryStorageError> {
        let Some(trial) = self
            .trials()
            .await?
            .into_iter()
            .find(|trial| trial.id == id)
        else {
            return Ok(None);
        };
        self.keep_rule(None, &trial.text, Some((id, by)))
            .await
            .map(Some)
    }

    async fn keep_rule(
        &self,
        id: Option<i64>,
        text: &str,
        trial: Option<(i64, TrialJudge)>,
    ) -> Result<i64, MemoryStorageError> {
        let now = self.clock.now();
        let mut stored = self.storage.get_stored_lessons().await?;
        let id = apply_lesson_upsert(&mut stored, id, text, now);
        self.storage.set_stored_lessons(stored).await?;
        if let Some((trial, by)) = trial {
            self.storage.keep_trial(trial, id, by, now).await?;
        }
        Ok(id)
    }

    /// Drops standing rule `id`.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn drop_lesson(&self, id: i64) -> Result<(), MemoryStorageError> {
        let mut stored = self.storage.get_stored_lessons().await?;
        if apply_lesson_drop(&mut stored, id) {
            self.storage.set_stored_lessons(stored).await?;
        }
        Ok(())
    }

    /// The rules on trial now, oldest first.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn trials(&self) -> Result<Vec<Trial>, MemoryStorageError> {
        let rows = self
            .storage
            .open_trials(trial_window(self.clock.now()))
            .await?;
        Ok(select_open_trials(&rows))
    }

    /// Drops trial rule `id`.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn drop_trial(&self, id: i64, by: TrialJudge) -> Result<bool, MemoryStorageError> {
        let now = self.clock.now();
        self.storage
            .drop_trial(id, by, now, trial_window(now))
            .await
    }

    /// The standing and trial rules formatted for an agent session's prompt.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn rules_text(&self) -> Result<String, MemoryStorageError> {
        Ok(format_rules_text(
            &self.lessons().await?,
            &self.trials().await?,
        ))
    }

    /// A page of the chat with the assistant over the last `days` days.
    ///
    /// # Errors
    ///
    /// [`MemoryStorageError`].
    pub async fn chat_log(
        &self,
        days: i64,
        after: Option<&str>,
    ) -> Result<ChatPage, MemoryStorageError> {
        let since = self.clock.now() - SignedDuration::from_hours(24 * days);
        let lines: Vec<ChatLine> = self
            .storage
            .said_since(since)
            .await?
            .into_iter()
            .map(|said| ChatLine {
                at: said.at,
                mine: said.mine,
                room: (said.room != RoomId::MAIN).then_some(said.room_name),
                text: said.text,
            })
            .collect();
        Ok(format_chat_log_page(&lines, after))
    }
}
