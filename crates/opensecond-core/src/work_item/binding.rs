// License: PolyForm-Noncommercial-1.0.0

//! Pure zero-I/O GitHub PR binding parsers, revert-commit SHA extraction, CI check-run/status
//! aggregation, and pull-request merge-state resolution.

use std::collections::{BTreeMap, BTreeSet};

use super::types::{CiSuiteEvidenceInfo, EvidenceState, MergeState};

/// One GitHub check-run sample fed into [`aggregate_ci_counts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CiCheckRunSample<'a> {
    /// Numeric GitHub check-run identifier (higher wins when deduplicating re-runs).
    pub id: u64,
    /// Optional GitHub App slug owning the check run.
    pub app_slug: Option<&'a str>,
    /// Check run name.
    pub name: &'a str,
    /// GitHub check-run status (`queued`, `in_progress`, `completed`, ...).
    pub status: &'a str,
    /// GitHub check-run conclusion when completed (`success`, `failure`, ...).
    pub conclusion: Option<&'a str>,
}

/// One legacy GitHub commit-status sample fed into [`aggregate_ci_counts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitStatusSample<'a> {
    /// Commit status context name.
    pub context: &'a str,
    /// Commit status state (`success`, `failure`, `error`, `pending`, ...).
    pub state: &'a str,
}

/// Structured inputs used by [`resolve_pr_merge_state`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors distinct GitHub pull-request lifecycle booleans"
)]
pub struct PrMergeStateInput {
    /// Whether the pull request is a draft.
    pub draft: bool,
    /// Whether the pull request is closed.
    pub closed: bool,
    /// Whether the pull request is merged.
    pub merged: bool,
    /// Whether the pull request was reverted.
    pub reverted: bool,
    /// Whether GitHub auto-merge is enabled on the pull request.
    pub auto_merge_enabled: bool,
    /// Whether the pull request is currently in a merge queue.
    pub in_merge_queue: bool,
    /// Optional 1-based merge queue position reported by `GraphQL`.
    pub merge_queue_position: Option<u32>,
    /// Whether the pull request has an approving review.
    pub approved: bool,
    /// Aggregated CI suite state for the PR head SHA, when known.
    pub ci_state: Option<EvidenceState>,
}

/// Canonicalizes a GitHub `"owner/repo"` slug to ASCII lowercase.
///
/// Rejects blank segments, extra slashes, or embedded whitespace.
#[must_use]
pub fn canonicalize_github_repo(repo: &str) -> Option<String> {
    let trimmed = repo.trim();
    let (owner, name) = trimmed.split_once('/')?;
    if name.contains('/') || owner.is_empty() || name.is_empty() {
        return None;
    }
    if owner.chars().any(char::is_whitespace) || name.chars().any(char::is_whitespace) {
        return None;
    }
    Some(format!("{owner}/{name}").to_ascii_lowercase())
}

/// Formats a canonical PR target reference (`github:<owner>/<repo>#<number>`).
///
/// Returns `None` when `number == 0` or `repo` is not a valid `owner/repo` slug.
#[must_use]
pub fn format_pr_target_ref(repo: &str, number: u64) -> Option<String> {
    if number == 0 {
        return None;
    }
    let canonical = canonicalize_github_repo(repo)?;
    Some(format!("github:{canonical}#{number}"))
}

/// Strictly parses a `github:<owner>/<repo>#<number>` reference into `(canonical_repo, number)`.
///
/// Enforces the case-sensitive `"github:"` prefix, a valid `owner/repo` slug, and a strictly
/// positive all-digit PR number.
#[must_use]
pub fn parse_pr_target_ref(raw: &str) -> Option<(String, u64)> {
    let rest = raw.trim().strip_prefix("github:")?;
    let (repo_raw, num_raw) = rest.rsplit_once('#')?;
    let repo = canonicalize_github_repo(repo_raw)?;
    if num_raw.is_empty() || !num_raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = num_raw.parse::<u64>().ok().filter(|n| *n > 0)?;
    Some((repo, number))
}

/// Strict inverse of [`crate::delegation::deterministic_worktree_branch`].
///
/// Accepts only `os/thread-<positive-digits>` after trimming surrounding whitespace.
#[must_use]
pub fn parse_worktree_branch_thread_id(branch: &str) -> Option<i64> {
    let suffix = branch.trim().strip_prefix("os/thread-")?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    suffix.parse::<i64>().ok().filter(|id| *id > 0)
}

/// Parses an explicit `OpenSecond-Thread: thread-<id>` trailer line from a PR body.
///
/// Returns `None` when absent, malformed, or ambiguous (two or more distinct thread IDs).
/// Repeated references to the same thread ID succeed and return that ID.
#[must_use]
pub fn parse_thread_trailer(body: &str) -> Option<i64> {
    const KEY: &str = "opensecond-thread:";
    const VALUE_PREFIX: &str = "thread-";

    let mut found: Option<i64> = None;
    for line in body.lines() {
        let trimmed = line.trim();
        let Some(head) = trimmed.get(..KEY.len()) else {
            continue;
        };
        if !head.eq_ignore_ascii_case(KEY) {
            continue;
        }
        let value = trimmed[KEY.len()..].trim();
        let Some(prefix) = value.get(..VALUE_PREFIX.len()) else {
            continue;
        };
        if !prefix.eq_ignore_ascii_case(VALUE_PREFIX) {
            continue;
        }
        let digits = &value[VALUE_PREFIX.len()..];
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(id) = digits.parse::<i64>() else {
            continue;
        };
        if id <= 0 {
            continue;
        }
        match found {
            None => found = Some(id),
            Some(prev) if prev == id => {}
            Some(_) => return None,
        }
    }
    found
}

/// Extracts a single unambiguous `OS-<n>` or `T-<n>` issue key from `body`.
///
/// Mirrors the word-boundary rules of [`crate::issues::extract_issue_key`], returning `Some(id)`
/// only when exactly one distinct positive key appears.
#[must_use]
pub fn extract_unique_issue_key(body: &str) -> Option<i64> {
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut found: Option<i64> = None;
    while i < bytes.len() {
        let prefix_len =
            if i + 2 <= bytes.len() && bytes[i].eq_ignore_ascii_case(&b't') && bytes[i + 1] == b'-'
            {
                2
            } else if i + 3 <= bytes.len()
                && bytes[i].eq_ignore_ascii_case(&b'o')
                && bytes[i + 1].eq_ignore_ascii_case(&b's')
                && bytes[i + 2] == b'-'
            {
                3
            } else {
                i += 1;
                continue;
            };
        let boundary_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if boundary_ok {
            let start = i + prefix_len;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start {
                let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
                if after_ok
                    && let Ok(id) = body[start..end].parse::<i64>()
                    && id > 0
                {
                    match found {
                        None => found = Some(id),
                        Some(prev) if prev == id => {}
                        Some(_) => return None,
                    }
                }
            }
        }
        i += 1;
    }
    found
}

/// Extracts deduplicated lowercase 40-hex commit SHAs referenced by
/// `This reverts commit <40-hex-sha>` phrases, preserving encounter order.
#[must_use]
pub fn extract_reverted_commit_shas(text: &str) -> Vec<String> {
    const MARKER: &[u8] = b"this reverts commit ";
    const SHA_LEN: usize = 40;

    let bytes = text.as_bytes();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    if bytes.len() < MARKER.len() + SHA_LEN {
        return out;
    }

    let mut i = 0;
    while i + MARKER.len() + SHA_LEN <= bytes.len() {
        let starts_clean = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if starts_clean && bytes[i..i + MARKER.len()].eq_ignore_ascii_case(MARKER) {
            let sha_start = i + MARKER.len();
            let sha_end = sha_start + SHA_LEN;
            let ends_clean = sha_end == bytes.len() || !bytes[sha_end].is_ascii_alphanumeric();
            if ends_clean && bytes[sha_start..sha_end].iter().all(u8::is_ascii_hexdigit) {
                let sha = text[sha_start..sha_end].to_ascii_lowercase();
                if seen.insert(sha.clone()) {
                    out.push(sha);
                }
                i = sha_end;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheckBucket {
    Passed,
    Failed,
    Pending,
}

fn classify_check_run(status: &str, conclusion: Option<&str>) -> CheckBucket {
    if !status.trim().eq_ignore_ascii_case("completed") {
        return CheckBucket::Pending;
    }
    let Some(raw) = conclusion.map(str::trim).filter(|s| !s.is_empty()) else {
        return CheckBucket::Pending;
    };
    if raw.eq_ignore_ascii_case("success")
        || raw.eq_ignore_ascii_case("neutral")
        || raw.eq_ignore_ascii_case("skipped")
    {
        CheckBucket::Passed
    } else if raw.eq_ignore_ascii_case("failure")
        || raw.eq_ignore_ascii_case("timed_out")
        || raw.eq_ignore_ascii_case("cancelled")
        || raw.eq_ignore_ascii_case("action_required")
        || raw.eq_ignore_ascii_case("startup_failure")
        || raw.eq_ignore_ascii_case("stale")
    {
        CheckBucket::Failed
    } else {
        CheckBucket::Pending
    }
}

fn classify_commit_status(state: &str) -> CheckBucket {
    let raw = state.trim();
    if raw.eq_ignore_ascii_case("success") {
        CheckBucket::Passed
    } else if raw.eq_ignore_ascii_case("failure") || raw.eq_ignore_ascii_case("error") {
        CheckBucket::Failed
    } else {
        CheckBucket::Pending
    }
}

fn to_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Deduplicates and aggregates GitHub check-runs and legacy commit statuses for `head_sha`.
///
/// Check-runs are deduplicated by `(app_slug, name)` keeping the highest `id` so re-runs replace
/// earlier failed attempts. Legacy statuses are deduplicated by `context` keeping the latest entry.
/// An empty suite (`0` total checks) always evaluates to [`EvidenceState::Pending`].
#[must_use]
pub fn aggregate_ci_counts(
    head_sha: &str,
    check_runs: &[CiCheckRunSample<'_>],
    commit_statuses: &[CommitStatusSample<'_>],
) -> (EvidenceState, CiSuiteEvidenceInfo) {
    let mut latest_runs: BTreeMap<(String, String), &CiCheckRunSample<'_>> = BTreeMap::new();
    for run in check_runs {
        let key = (
            run.app_slug
                .map_or_else(String::new, |slug| slug.trim().to_ascii_lowercase()),
            run.name.trim().to_ascii_lowercase(),
        );
        match latest_runs.get(&key) {
            Some(existing) if existing.id >= run.id => {}
            _ => {
                latest_runs.insert(key, run);
            }
        }
    }

    let mut latest_statuses: BTreeMap<String, &CommitStatusSample<'_>> = BTreeMap::new();
    for status in commit_statuses {
        let key = status.context.trim().to_ascii_lowercase();
        latest_statuses.insert(key, status);
    }

    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut pending = 0usize;

    for run in latest_runs.into_values() {
        match classify_check_run(run.status, run.conclusion) {
            CheckBucket::Passed => passed += 1,
            CheckBucket::Failed => failed += 1,
            CheckBucket::Pending => pending += 1,
        }
    }
    for status in latest_statuses.into_values() {
        match classify_commit_status(status.state) {
            CheckBucket::Passed => passed += 1,
            CheckBucket::Failed => failed += 1,
            CheckBucket::Pending => pending += 1,
        }
    }

    let total = passed + failed + pending;
    let state = if total == 0 || pending > 0 && failed == 0 {
        EvidenceState::Pending
    } else if failed > 0 {
        EvidenceState::Failed
    } else {
        EvidenceState::Passed
    };

    (
        state,
        CiSuiteEvidenceInfo {
            head_sha: head_sha.trim().to_owned(),
            passed_count: to_u32(passed),
            failed_count: to_u32(failed),
            pending_count: to_u32(pending),
            total_count: to_u32(total),
        },
    )
}

/// Resolves the canonical [`MergeState`] from GitHub pull-request flags and CI status.
#[must_use]
pub const fn resolve_pr_merge_state(input: &PrMergeStateInput) -> MergeState {
    if input.reverted {
        MergeState::Reverted
    } else if input.merged {
        MergeState::Merged
    } else if input.closed {
        MergeState::Closed
    } else if input.draft {
        MergeState::Draft
    } else if input.in_merge_queue || input.merge_queue_position.is_some() {
        MergeState::InMergeQueue
    } else if matches!(input.ci_state, Some(EvidenceState::Failed)) {
        MergeState::ChecksFailed
    } else if matches!(input.ci_state, Some(EvidenceState::Pending)) {
        MergeState::ChecksRunning
    } else if input.auto_merge_enabled {
        MergeState::AutoMergeEnabled
    } else if input.approved {
        MergeState::Approved
    } else {
        MergeState::Open
    }
}
