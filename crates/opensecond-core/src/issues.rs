//! Pure domain rules for the Space `# issues` tracker: channel identity, duplicate detection
//! across open issues, and lightweight intent classification for structured `# issues` queries.

use std::collections::BTreeSet;

/// Canonical channel name for the Space issue tracker.
pub const ISSUES_CHANNEL_NAME: &str = "issues";

/// Default geometric emblem shape for `# issues` (`ROOM_GEOMETRY_SHAPES`).
pub const ISSUES_CHANNEL_ICON_SHAPE: &str = "concentric";

/// Default Sky deep hex color for `# issues` (maps to `#38BDF8` in dark and `#0284C7` in light).
pub const ISSUES_CHANNEL_ICON_COLOR: &str = "#0284C7";

/// Stopwords ignored during duplicate matching so generic prose doesn't cause false positives.
const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "this", "that", "from", "have", "been", "just", "some", "into",
    "your", "ours", "please", "issue", "bug", "problem", "broken", "thing", "when", "what", "will",
    "can", "not", "are", "was", "were", "has", "had", "does", "did", "but", "you", "our", "out",
    "about", "also", "more", "than", "very", "still", "need", "needs", "want", "make", "like",
    "gets", "getting", "here", "there", "they", "them", "their", "then", "now", "after", "before",
    "over", "under", "again", "only", "one", "two", "new", "fix", "fixed", "track", "report",
    "log",
];

/// An open issue candidate fed into [`find_duplicates`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DuplicateCandidate<'a> {
    /// Task id.
    pub id: i64,
    /// Task title.
    pub title: &'a str,
    /// Optional brief/description body.
    pub body: Option<&'a str>,
}

/// Ranked duplicate match returned by [`find_duplicates`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateScore {
    /// Matching task id.
    pub id: i64,
    /// Match strength in basis points (`0..=10_000`).
    pub score_bps: u32,
    /// Normalized stems shared between query and candidate.
    pub matched_terms: Vec<String>,
}

/// Lightweight intent classification for a message posted in `# issues`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssuesIntent {
    /// Lookup a specific task by key (`T-<n>` or `OS-<n>`).
    LookupKey(i64),
    /// Ask which issues wait on the owner.
    NeedsOwner,
    /// Ask what a specific agent (by id) is currently working on.
    ForAgent(String),
    /// Ask what shipped / was resolved.
    Shipped,
    /// Ask what is currently open.
    OpenList,
    /// Friendly greeting or acknowledgement.
    Greeting,
    /// Unrecognized question needing a short help reply.
    Help,
    /// Declarative statement reporting an issue to track.
    Report(String),
}

/// Returns `true` when `name` refers to the canonical `# issues` channel (case-insensitive).
#[must_use]
pub fn is_issues_channel_name(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(ISSUES_CHANNEL_NAME)
}

/// Normalizes text to lowercase alphanumeric words separated by single spaces.
#[must_use]
pub fn normalize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = true;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Applies light English suffix stripping when the remaining stem is at least 4 characters.
#[must_use]
pub fn stem_token(token: &str) -> String {
    if token.len() >= 7 && token.ends_with("ing") {
        let stem = &token[..token.len() - 3];
        if stem.len() >= 4 {
            return stem.to_owned();
        }
    }
    if token.len() >= 6 && token.ends_with("ies") {
        return format!("{}y", &token[..token.len() - 3]);
    }
    if token.len() >= 6 && token.ends_with("es") {
        let stem = &token[..token.len() - 2];
        if stem.len() >= 4 {
            return stem.to_owned();
        }
    }
    if token.len() >= 6 && token.ends_with("ed") {
        let stem = &token[..token.len() - 2];
        if stem.len() >= 4 {
            return stem.to_owned();
        }
    }
    if token.len() >= 5 && token.ends_with('s') && !token.ends_with("ss") {
        let stem = &token[..token.len() - 1];
        if stem.len() >= 4 {
            return stem.to_owned();
        }
    }
    token.to_owned()
}

/// Extracts distinctive stemmed terms from `text`, keeping numbers/short codes (`>= 2` digits)
/// and words of at least 3 chars not in `STOPWORDS`.
#[must_use]
pub fn distinctive_stems(text: &str) -> BTreeSet<String> {
    normalize_text(text)
        .split_whitespace()
        .filter(|tok| {
            let is_code = tok.chars().any(|c| c.is_ascii_digit()) && tok.len() >= 2;
            (is_code || tok.len() >= 3) && !STOPWORDS.contains(tok)
        })
        .map(stem_token)
        .collect()
}

/// Finds up to 3 likely duplicate open issues for `query`, sorted by descending score then id.
#[must_use]
pub fn find_duplicates(query: &str, candidates: &[DuplicateCandidate<'_>]) -> Vec<DuplicateScore> {
    let norm_query = normalize_text(query);
    if norm_query.is_empty() {
        return Vec::new();
    }
    let query_stems = distinctive_stems(query);
    if query_stems.is_empty() && norm_query.len() < 6 {
        return Vec::new();
    }

    let mut matches = Vec::new();
    for candidate in candidates {
        let norm_title = normalize_text(candidate.title);
        let title_stems = distinctive_stems(candidate.title);
        let body_stems = candidate.body.map_or_default(distinctive_stems);

        let exact_title = norm_query.len() >= 6
            && !norm_title.is_empty()
            && (norm_title.contains(&norm_query) || norm_query.contains(&norm_title));

        let mut shared_terms: Vec<String> = Vec::new();
        let mut weighted_hits: u32 = 0;
        let mut has_distinctive_long = false;
        for stem in &query_stems {
            let in_title = title_stems.contains(stem);
            let in_body = body_stems.contains(stem);
            if in_title || in_body {
                if stem.len() >= 5 {
                    has_distinctive_long = true;
                }
                weighted_hits = weighted_hits.saturating_add(if in_title { 2 } else { 1 });
                shared_terms.push(stem.clone());
            }
        }

        let max_weighted = u32::try_from(query_stems.len().max(1))
            .unwrap_or(1)
            .saturating_mul(2);
        let containment_bps = weighted_hits.saturating_mul(10_000) / max_weighted;

        let title_union = title_stems.union(&query_stems).count().max(1);
        let title_inter = title_stems.intersection(&query_stems).count();
        let jaccard_bps =
            u32::try_from(title_inter.saturating_mul(10_000) / title_union).unwrap_or(0);

        let mut score_bps = containment_bps.max(jaccard_bps);
        if exact_title {
            score_bps = score_bps.max(9_200);
        }

        let qualifies = exact_title
            || shared_terms.len() >= 2
            || (score_bps >= 3_500 && has_distinctive_long && !shared_terms.is_empty());

        if qualifies {
            matches.push(DuplicateScore {
                id: candidate.id,
                score_bps: score_bps.min(10_000),
                matched_terms: shared_terms,
            });
        }
    }

    matches.sort_by(|a, b| b.score_bps.cmp(&a.score_bps).then_with(|| b.id.cmp(&a.id)));
    matches.truncate(3);
    matches
}

/// Extracts a task id referenced as `T-<n>` or `OS-<n>` (case-insensitive).
#[must_use]
pub fn extract_issue_key(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let mut i = 0;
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
                    && let Ok(id) = text[start..end].parse::<i64>()
                    && id > 0
                {
                    return Some(id);
                }
            }
        }
        i += 1;
    }
    None
}

fn is_question_text(trimmed_lower: &str) -> bool {
    if trimmed_lower.ends_with('?') {
        return true;
    }
    let first = trimmed_lower.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "what"
            | "whats"
            | "what's"
            | "who"
            | "how"
            | "when"
            | "is"
            | "are"
            | "show"
            | "list"
            | "which"
    )
}

fn is_greeting(norm: &str) -> bool {
    let first = norm.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "hi" | "hey" | "hello" | "thanks" | "thank" | "ok" | "okay" | "great"
    ) && norm.split_whitespace().count() <= 5
}

fn contains_word_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let padded_h = format!(" {haystack} ");
    let padded_n = format!(" {needle} ");
    padded_h.contains(&padded_n)
}

/// Classifies a user message sent inside `# issues`.
///
/// `agent_names` contains `(agent_id, display_name)` pairs visible in the channel's Space.
#[must_use]
pub fn classify_issues_message(text: &str, agent_names: &[(String, String)]) -> IssuesIntent {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return IssuesIntent::Help;
    }
    if let Some(id) = extract_issue_key(trimmed) {
        return IssuesIntent::LookupKey(id);
    }

    let lower = trimmed.to_lowercase();
    let norm = normalize_text(trimmed);
    let question = is_question_text(&lower);

    if contains_word_phrase(&norm, "need me")
        || contains_word_phrase(&norm, "needs me")
        || contains_word_phrase(&norm, "need my")
        || contains_word_phrase(&norm, "needs my")
        || contains_word_phrase(&norm, "waiting on me")
        || contains_word_phrase(&norm, "waiting for me")
    {
        return IssuesIntent::NeedsOwner;
    }

    if question {
        for (agent_id, display_name) in agent_names {
            let norm_name = normalize_text(display_name);
            let norm_id = normalize_text(agent_id);
            if (!norm_name.is_empty() && contains_word_phrase(&norm, &norm_name))
                || (!norm_id.is_empty()
                    && norm_id != "main"
                    && contains_word_phrase(&norm, &norm_id))
            {
                return IssuesIntent::ForAgent(agent_id.clone());
            }
        }
        if ["ship", "done", "finish", "resolved", "closed"]
            .iter()
            .any(|word| norm.contains(word))
        {
            return IssuesIntent::Shipped;
        }
        if [
            "open", "list", "all", "issue", "issues", "progress", "status", "working",
        ]
        .iter()
        .any(|word| contains_word_phrase(&norm, word))
        {
            return IssuesIntent::OpenList;
        }
        return IssuesIntent::Help;
    }

    if is_greeting(&norm) {
        return IssuesIntent::Greeting;
    }

    IssuesIntent::Report(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_name_matching_is_case_insensitive_and_trimmed() {
        assert!(is_issues_channel_name("issues"));
        assert!(is_issues_channel_name("  Issues  "));
        assert!(!is_issues_channel_name("product-issues"));
    }

    #[test]
    fn duplicate_detection_handles_stemming_and_ignores_unrelated() {
        let candidates = [
            DuplicateCandidate {
                id: 419,
                title: "Push tokens expire overnight on iOS",
                body: Some("iOS push notifications stop arriving after midnight."),
            },
            DuplicateCandidate {
                id: 422,
                title: "Which search vendor?",
                body: Some("Typesense vs Algolia pricing trial."),
            },
            DuplicateCandidate {
                id: 418,
                title: "A roomier add-member sheet",
                body: Some("The old modal felt cramped."),
            },
        ];

        let push_dup = find_duplicates("iOS push notification stopped expiring", &candidates);
        assert_eq!(push_dup.first().map(|m| m.id), Some(419));
        assert!(push_dup[0].score_bps >= 3_500);

        let unrelated = find_duplicates("Dark mode border contrast on settings", &candidates);
        assert_eq!(unrelated, []);

        let exact = find_duplicates("search vendor", &candidates);
        assert_eq!(exact.first().map(|m| m.id), Some(422));
    }

    #[test]
    fn classify_intents_covers_all_routes() {
        let agents = vec![
            ("main".to_owned(), "Juniper".to_owned()),
            ("theo".to_owned(), "Theo".to_owned()),
        ];
        assert_eq!(
            classify_issues_message("How is OS-419?", &agents),
            IssuesIntent::LookupKey(419)
        );
        assert_eq!(
            classify_issues_message("check T-77 please", &agents),
            IssuesIntent::LookupKey(77)
        );
        assert_eq!(
            classify_issues_message("What needs me?", &agents),
            IssuesIntent::NeedsOwner
        );
        assert_eq!(
            classify_issues_message("What is Theo on?", &agents),
            IssuesIntent::ForAgent("theo".to_owned())
        );
        assert_eq!(
            classify_issues_message("What shipped?", &agents),
            IssuesIntent::Shipped
        );
        assert_eq!(
            classify_issues_message("What is open?", &agents),
            IssuesIntent::OpenList
        );
        assert_eq!(
            classify_issues_message("thanks!", &agents),
            IssuesIntent::Greeting
        );
        assert_eq!(
            classify_issues_message("What is the meaning of life?", &agents),
            IssuesIntent::Help
        );
        assert_eq!(
            classify_issues_message("Android login screen flickers twice", &agents),
            IssuesIntent::Report("Android login screen flickers twice".to_owned())
        );
    }
}
