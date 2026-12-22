//! Learning domain orchestration: corrections log mapping, standing rules, trial selection,
//! and chat log pagination.

use jiff::Timestamp;
use opensecond_core::memory::iso;
use opensecond_core::memory::learning::{
    ChatLine, ChatPage, Correction, CorrectionSource, Lesson, NewCorrection, Trial, chat_page,
    next_lesson_id, noticed, rules_text, sounds_like_correction, trial_of,
};
use serde::{Deserialize, Serialize};

use crate::dto::MemoryLearningStatsView;

/// A standing rule as stored in core settings (`lessons`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredLesson {
    /// Numeric lesson identifier.
    pub id: i64,
    /// Standing rule text.
    pub text: String,
    /// ISO 8601 timestamp when saved or reworded.
    pub at: String,
}

/// A correction to log, as supplied by the assistant or MCP tool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogCorrection {
    /// What the owner said.
    pub said: String,
    /// What went wrong.
    pub wrong: String,
    /// The rule that would have avoided it.
    pub lesson: Option<String>,
    /// The same lesson as one short line to the owner, in the second person, for the app.
    pub lesson_to_owner: Option<String>,
    /// When it happened (an ISO instant); none or unreadable: now.
    pub at: Option<String>,
}

/// Converts a [`LogCorrection`] request into a normalized [`NewCorrection`].
#[must_use]
pub fn build_new_correction(correction: LogCorrection, now: Timestamp) -> NewCorrection {
    let at = correction
        .at
        .as_deref()
        .and_then(|at| at.trim().parse::<Timestamp>().ok())
        .unwrap_or(now);
    NewCorrection {
        said: correction.said,
        wrong: correction.wrong,
        lesson: correction.lesson,
        lesson_to_owner: correction.lesson_to_owner,
        source: CorrectionSource::Assistant,
        at,
    }
}

/// Returns a candidate [`NewCorrection`] when `said` sounds like a user correction.
#[must_use]
pub fn detect_correction_candidate(
    said: &str,
    last_answer: Option<&str>,
    now: Timestamp,
) -> Option<NewCorrection> {
    if !sounds_like_correction(said) {
        return None;
    }
    Some(noticed(said, last_answer, now))
}

/// Decodes serialized standing rule rows into domain [`Lesson`] items.
#[must_use]
pub fn decode_lessons(stored: Vec<StoredLesson>) -> Vec<Lesson> {
    stored
        .into_iter()
        .map(|lesson| Lesson {
            id: lesson.id,
            at: lesson.at.parse().unwrap_or(Timestamp::UNIX_EPOCH),
            text: lesson.text,
        })
        .collect()
}

/// Inserts or rewords a standing rule inside `stored`, returning the assigned lesson id.
pub fn apply_lesson_upsert(
    stored: &mut Vec<StoredLesson>,
    id: Option<i64>,
    text: &str,
    now: Timestamp,
) -> i64 {
    let id = id.unwrap_or_else(|| next_lesson_id(stored.iter().map(|lesson| lesson.id)));
    stored.retain(|lesson| lesson.id != id);
    stored.push(StoredLesson {
        id,
        text: text.trim().to_owned(),
        at: iso(now),
    });
    stored.sort_by_key(|lesson| lesson.id);
    id
}

/// Removes standing rule `id` from `stored`, returning `true` when one was removed.
pub fn apply_lesson_drop(stored: &mut Vec<StoredLesson>, id: i64) -> bool {
    let before = stored.len();
    stored.retain(|lesson| lesson.id != id);
    stored.len() != before
}

/// Converts active correction rows within the trial window into [`Trial`] rules.
#[must_use]
pub fn select_open_trials(rows: &[Correction]) -> Vec<Trial> {
    rows.iter().filter_map(trial_of).collect()
}

/// Formats standing and trial rules for system-prompt injection.
#[must_use]
pub fn format_rules_text(lessons: &[Lesson], trials: &[Trial]) -> String {
    rules_text(lessons, trials)
}

/// Paginates chat lines for the weekly learning review tool.
#[must_use]
pub fn format_chat_log_page(lines: &[ChatLine], after: Option<&str>) -> ChatPage {
    chat_page(lines, after)
}

/// Summarizes learning counts into [`MemoryLearningStatsView`].
#[must_use]
pub fn summarize_learning(
    lessons_count: usize,
    trials_count: usize,
    recent_corrections_count: usize,
    untriaged_candidates_count: usize,
) -> MemoryLearningStatsView {
    MemoryLearningStatsView {
        lessons: lessons_count,
        active_trials: trials_count,
        recent_corrections: recent_corrections_count,
        untriaged_candidates: untriaged_candidates_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lesson_upsert_and_drop_preserve_order() {
        let now = Timestamp::from_second(1_700_000_000).unwrap();
        let mut stored = Vec::new();
        assert_eq!(
            apply_lesson_upsert(&mut stored, None, " First rule ", now),
            1
        );
        assert_eq!(
            apply_lesson_upsert(&mut stored, None, "Second rule", now),
            2
        );
        assert_eq!(
            apply_lesson_upsert(&mut stored, Some(1), "Updated first", now),
            1
        );
        assert_eq!(stored.len(), 2);
        assert_eq!(stored[0].text, "Updated first");
        assert!(apply_lesson_drop(&mut stored, 1));
        assert!(!apply_lesson_drop(&mut stored, 99));
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, 2);
    }
}
