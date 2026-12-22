//! The structured facts a program's event states, read from its kind and its words: a pull
//! request merged or closed, a release published, a build uploaded. Deterministic, no model.

use std::sync::LazyLock;

use regex::Regex;

use crate::refs::{Ref, RefKind, refs_in};

/// One fact an event states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fact {
    /// A pull request is now `merged` or `closed`.
    Pull(Ref, &'static str),
    /// A release went out.
    Released(Ref),
    /// A build was uploaded.
    Uploaded(Ref),
}

#[expect(
    clippy::expect_used,
    reason = "constant patterns; the tests compile each"
)]
fn rx(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid constant pattern")
}

static MERGED: LazyLock<Regex> = LazyLock::new(|| rx(r"(?i)\bmerged\b"));
static CLOSED: LazyLock<Regex> = LazyLock::new(|| rx(r"(?i)\bclosed\b"));
static RELEASED: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)\b(?:released|published|shipped|is out|went out)\b"));
static UPLOADED: LazyLock<Regex> = LazyLock::new(|| rx(r"(?i)\buploaded\b"));
/// Where one clause ends: a new line, a semicolon, or a full stop or comma before a space.
static CLAUSE: LazyLock<Regex> = LazyLock::new(|| rx(r"[;\n]|[.,](?:\s|$)"));

/// The facts an event of `kind` saying `text` states. A kind that names the fact (`merged`,
/// `release`, `upload`) states it of everything the event names; otherwise the words must say
/// it in the same clause as the thing.
pub(crate) fn facts(kind: &str, text: &str) -> Vec<Fact> {
    let kind = kind.to_ascii_lowercase();
    let of_kind = |kinds: &[&str]| kinds.iter().any(|k| kind.contains(k));
    let mut out: Vec<Fact> = Vec::new();
    for clause in CLAUSE.split(text) {
        let merged = of_kind(&["merge"]) || MERGED.is_match(clause);
        let closed = !merged && (of_kind(&["pr_closed", "pull_closed"]) || CLOSED.is_match(clause));
        let released = of_kind(&["release", "publish", "ship"]) || RELEASED.is_match(clause);
        let uploaded = of_kind(&["upload"]) || UPLOADED.is_match(clause);
        for r in refs_in(clause, None) {
            let fact = match r.kind {
                RefKind::Pull if merged => Fact::Pull(r, "merged"),
                RefKind::Pull if closed => Fact::Pull(r, "closed"),
                RefKind::Release if released => Fact::Released(r),
                RefKind::Build if uploaded => Fact::Uploaded(r),
                _ => continue,
            };
            if !out.contains(&fact) {
                out.push(fact);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_state_facts_by_kind_or_words() {
        assert_eq!(
            facts("merged", "acme/app#12 into main"),
            [Fact::Pull(Ref::new(RefKind::Pull, "acme/app#12"), "merged")]
        );
        assert_eq!(
            facts("ci", "PR #7 merged; PR #8 still open"),
            [Fact::Pull(Ref::new(RefKind::Pull, "#7"), "merged")]
        );
        assert_eq!(
            facts("release", "v0.1.0-alpha.16 is live"),
            [Fact::Released(Ref::new(RefKind::Release, "0.1.0-alpha.16"))]
        );
        assert_eq!(
            facts("store", "build 10016 uploaded to internal testing"),
            [Fact::Uploaded(Ref::new(RefKind::Build, "10016"))]
        );
        assert_eq!(facts("checkin", "PR #7 needs a look"), Vec::new());
        assert_eq!(facts("release", "build 10016 is ready"), Vec::new());
    }
}
