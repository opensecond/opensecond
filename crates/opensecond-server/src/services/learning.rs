//! Kernel adapter bridging `opensecond-plugin-memory`'s [`LearningService`] to `opensecond-db`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::Clock;
use opensecond_core::memory::learning::{Correction, NewCorrection, TrialJudge};
use opensecond_db::{ConversationStore, CorrectionStore, SettingKey, SettingStore};
pub use opensecond_plugin_memory::learning::LogCorrection;
use opensecond_plugin_memory::learning::StoredLesson;
pub use opensecond_plugin_memory::{
    LearningService, LearningStorage, MemoryStorageError, SaidRecord,
};

const LESSONS: SettingKey<Vec<StoredLesson>> = SettingKey::new("lessons");

/// Builds a [`LearningService`] backed by kernel SQLite stores.
#[must_use]
pub fn build_learning_service(
    corrections: CorrectionStore,
    settings: SettingStore,
    conversation: ConversationStore,
    clock: Arc<dyn Clock>,
) -> LearningService {
    LearningService::new(
        Arc::new(KernelLearningStorage {
            corrections,
            settings,
            conversation,
        }),
        clock,
    )
}

#[derive(Clone, Debug)]
struct KernelLearningStorage {
    corrections: CorrectionStore,
    settings: SettingStore,
    conversation: ConversationStore,
}

impl LearningStorage for KernelLearningStorage {
    fn log_correction(
        &self,
        entry: NewCorrection,
    ) -> BoxFuture<'_, Result<i64, MemoryStorageError>> {
        Box::pin(async move {
            self.corrections
                .log(entry)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn corrections_since(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Correction>, MemoryStorageError>> {
        Box::pin(async move {
            self.corrections
                .since(after)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn untriaged_since(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Correction>, MemoryStorageError>> {
        Box::pin(async move {
            self.corrections
                .untriaged(after)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn triage<'a>(
        &'a self,
        id: i64,
        lesson: Option<&'a str>,
        lesson_to_owner: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, MemoryStorageError>> {
        Box::pin(async move {
            self.corrections
                .triage(id, lesson, lesson_to_owner)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn open_trials(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Correction>, MemoryStorageError>> {
        Box::pin(async move {
            self.corrections
                .open_trials(after)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn keep_trial(
        &self,
        id: i64,
        lesson_id: i64,
        by: TrialJudge,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<(), MemoryStorageError>> {
        Box::pin(async move {
            self.corrections
                .keep_trial(id, lesson_id, by, now)
                .await
                .map(|_| ())
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn drop_trial(
        &self,
        id: i64,
        by: TrialJudge,
        now: Timestamp,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<bool, MemoryStorageError>> {
        Box::pin(async move {
            self.corrections
                .drop_trial(id, by, now, after)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn get_stored_lessons(&self) -> BoxFuture<'_, Result<Vec<StoredLesson>, MemoryStorageError>> {
        Box::pin(async move {
            Ok(self
                .settings
                .get(&LESSONS)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))?
                .unwrap_or_default())
        })
    }

    fn set_stored_lessons(
        &self,
        lessons: Vec<StoredLesson>,
    ) -> BoxFuture<'_, Result<(), MemoryStorageError>> {
        Box::pin(async move {
            self.settings
                .set(&LESSONS, &lessons)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn said_since(
        &self,
        after: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<SaidRecord>, MemoryStorageError>> {
        Box::pin(async move {
            Ok(self
                .conversation
                .said_since(after)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))?
                .into_iter()
                .map(|said| SaidRecord {
                    id: said.id,
                    room: said.room,
                    room_name: said.room_name,
                    mine: said.mine,
                    is_guest: false,
                    text: said.text,
                    at: said.at,
                })
                .collect())
        })
    }
}
