//! Pure extended quiet thread phase classification for non-runner phases (`In CI · n/m`,
//! `Merging…`, `Blocked`, `Waiting for you`, `Running`, etc.).

use std::sync::LazyLock;

use regex::Regex;

use crate::supervise::{ThreadState, ThreadStatus};

/// Extended quiet thread status pill category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadPhaseKind {
    /// Actively running work.
    Running,
    /// Waiting on a human reply, decision, or approval.
    WaitingForYou,
    /// Waiting on CI / checks, optionally with `done/total` progress.
    InCi,
    /// Merging or queued to merge.
    Merging,
    /// Blocked, failed, or stalled awaiting unblocking.
    Blocked,
    /// Queued behind active work.
    Queued,
    /// All plan steps complete and ready for review.
    ReadyForReview,
    /// Open and idle / ready to continue.
    Ready,
    /// Completed successfully.
    Done,
    /// Archived or canceled.
    Archived,
}

impl ThreadPhaseKind {
    /// Canonical snake-case wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::WaitingForYou => "waiting_for_you",
            Self::InCi => "in_ci",
            Self::Merging => "merging",
            Self::Blocked => "blocked",
            Self::Queued => "queued",
            Self::ReadyForReview => "ready_for_review",
            Self::Ready => "ready",
            Self::Done => "done",
            Self::Archived => "archived",
        }
    }

    /// Parses a canonical wire word.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "running" => Some(Self::Running),
            "waiting_for_you" => Some(Self::WaitingForYou),
            "in_ci" => Some(Self::InCi),
            "merging" => Some(Self::Merging),
            "blocked" => Some(Self::Blocked),
            "queued" => Some(Self::Queued),
            "ready_for_review" => Some(Self::ReadyForReview),
            "ready" => Some(Self::Ready),
            "done" => Some(Self::Done),
            "archived" => Some(Self::Archived),
            _ => None,
        }
    }
}

/// Optional numeric progress rendered inside a quiet thread phase pill (e.g. `5/7`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThreadPhaseProgress {
    /// Completed checks/items.
    pub done: u32,
    /// Total checks/items.
    pub total: u32,
}

/// Quiet thread phase metadata returned alongside thread/execution projections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadPhaseMeta {
    /// Semantic phase category.
    pub kind: ThreadPhaseKind,
    /// Concise human-facing pill label (`"Running"`, `"In CI · 5/7"`, `"Merging…"`, ...).
    pub label: String,
    /// Optional numeric check progress (`done/total`).
    pub progress: Option<ThreadPhaseProgress>,
}

/// Inputs inspected by [`classify_thread_phase`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadPhaseInput<'a> {
    /// Coarse badge state (`running`, `waiting`, `ready`, `done`, `failed`).
    pub thread_state: ThreadState,
    /// Top-level lifecycle status (`active`, `needs_you`, `done`, `parked`, `archived`).
    pub thread_status: ThreadStatus,
    /// Optional raw live state word (`running`, `queued`, `stalled`, ...).
    pub live_state: Option<&'a str>,
    /// Whether the thread is archived/canceled.
    pub archived: bool,
    /// Whether the thread's plan checklist is complete.
    pub plan_complete: bool,
    /// Whether the thread is explicitly blocked.
    pub blocked: bool,
    /// Optional `waiting_on` text from the latest turn status line.
    pub waiting_on: Option<&'a str>,
    /// Optional live `doing` text.
    pub doing: Option<&'a str>,
    /// Optional current plan step title.
    pub plan_step: Option<&'a str>,
}

static MERGING_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\b(merging|merge queue|auto-merge|automerge)\b").ok());

static CI_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\b(ci|checks|github actions|workflow|build checks)\b").ok());

static CI_PROGRESS_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,3})\s*(?:/|of)\s*(\d{1,3})\b").ok());

fn is_merging(text: &str) -> bool {
    MERGING_RE.as_ref().is_some_and(|re| re.is_match(text))
}

fn ci_progress(text: &str) -> Option<ThreadPhaseProgress> {
    let re = CI_PROGRESS_RE.as_ref()?;
    let caps = re.captures(text)?;
    let done: u32 = caps.get(1)?.as_str().parse().ok()?;
    let total: u32 = caps.get(2)?.as_str().parse().ok()?;
    (total > 0 && done <= total && total <= 999).then_some(ThreadPhaseProgress { done, total })
}

fn is_in_ci(text: &str) -> bool {
    CI_RE.as_ref().is_some_and(|re| re.is_match(text))
}

fn simple_phase(kind: ThreadPhaseKind, label: &str) -> ThreadPhaseMeta {
    ThreadPhaseMeta {
        kind,
        label: label.to_owned(),
        progress: None,
    }
}

/// Classifies the extended quiet thread phase pill metadata for a thread or execution item.
#[must_use]
pub fn classify_thread_phase(input: &ThreadPhaseInput<'_>) -> ThreadPhaseMeta {
    if input.archived || input.thread_status == ThreadStatus::Archived {
        return simple_phase(ThreadPhaseKind::Archived, "Archived");
    }
    if input.thread_state == ThreadState::Done || input.thread_status == ThreadStatus::Done {
        return simple_phase(ThreadPhaseKind::Done, "Done");
    }
    if input.thread_state == ThreadState::Waiting || input.thread_status == ThreadStatus::NeedsYou {
        return simple_phase(ThreadPhaseKind::WaitingForYou, "Waiting for you");
    }
    if input.blocked || input.thread_state == ThreadState::Failed {
        return simple_phase(ThreadPhaseKind::Blocked, "Blocked");
    }

    let cues = [input.waiting_on, input.doing, input.plan_step];
    for text in cues.into_iter().flatten() {
        if is_merging(text) {
            return simple_phase(ThreadPhaseKind::Merging, "Merging…");
        }
    }
    for text in cues.into_iter().flatten() {
        if is_in_ci(text) {
            let progress = ci_progress(text);
            let label = match progress {
                Some(p) => format!("In CI · {}/{}", p.done, p.total),
                None => "In CI".to_owned(),
            };
            return ThreadPhaseMeta {
                kind: ThreadPhaseKind::InCi,
                label,
                progress,
            };
        }
    }

    if input.live_state == Some("queued") {
        return simple_phase(ThreadPhaseKind::Queued, "Queued");
    }
    if input.thread_state == ThreadState::Running {
        return simple_phase(ThreadPhaseKind::Running, "Running");
    }
    if input.live_state == Some("stalled") {
        return simple_phase(ThreadPhaseKind::Blocked, "Blocked");
    }
    if input.plan_complete {
        return simple_phase(ThreadPhaseKind::ReadyForReview, "Ready for review");
    }
    simple_phase(ThreadPhaseKind::Ready, "Ready")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ThreadPhaseInput<'static> {
        ThreadPhaseInput {
            thread_state: ThreadState::Ready,
            thread_status: ThreadStatus::Active,
            live_state: None,
            archived: false,
            plan_complete: false,
            blocked: false,
            waiting_on: None,
            doing: None,
            plan_step: None,
        }
    }

    #[test]
    fn classifies_all_quiet_thread_phases() {
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                archived: true,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Archived, "Archived")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                thread_state: ThreadState::Done,
                thread_status: ThreadStatus::Done,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Done, "Done")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                thread_state: ThreadState::Waiting,
                thread_status: ThreadStatus::NeedsYou,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::WaitingForYou, "Waiting for you")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                blocked: true,
                waiting_on: Some("CI 5/7"),
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Blocked, "Blocked")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                thread_state: ThreadState::Failed,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Blocked, "Blocked")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                waiting_on: Some("the merge queue"),
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Merging, "Merging…")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                doing: Some("Waiting on CI checks 5/7"),
                thread_state: ThreadState::Running,
                ..base()
            }),
            ThreadPhaseMeta {
                kind: ThreadPhaseKind::InCi,
                label: "In CI · 5/7".to_owned(),
                progress: Some(ThreadPhaseProgress { done: 5, total: 7 }),
            }
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                plan_step: Some("Wait for GitHub Actions workflow"),
                ..base()
            }),
            simple_phase(ThreadPhaseKind::InCi, "In CI")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                live_state: Some("queued"),
                thread_state: ThreadState::Running,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Queued, "Queued")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                thread_state: ThreadState::Running,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Running, "Running")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                live_state: Some("stalled"),
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Blocked, "Blocked")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                plan_complete: true,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::ReadyForReview, "Ready for review")
        );
        assert_eq!(
            classify_thread_phase(&base()),
            simple_phase(ThreadPhaseKind::Ready, "Ready")
        );
    }

    #[test]
    fn avoids_false_positives_on_non_phase_words_and_dates() {
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                doing: Some("Handling emergency ticket 12/23"),
                thread_state: ThreadState::Running,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::Running, "Running")
        );
        assert_eq!(
            classify_thread_phase(&ThreadPhaseInput {
                doing: Some("CI note from 12/03"),
                thread_state: ThreadState::Running,
                ..base()
            }),
            simple_phase(ThreadPhaseKind::InCi, "In CI")
        );
    }
}
