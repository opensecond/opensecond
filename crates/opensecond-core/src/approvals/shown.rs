//! What an approver is shown, made honest: characters that change how text reads without
//! showing themselves (bidirectional overrides and isolates, zero-width characters, the other
//! format characters of Unicode's `Cf` category) are written out as `[U+XXXX]`, so a target or
//! text can't show one thing and say another. A file's name may not hold one at all.

use std::borrow::Cow;

use jiff::Timestamp;
use jiff::tz::TimeZone;
pub use opensecond_capability::CanonicalDisplay;

use super::request::ApprovalRequest;
use super::state::{Decision, RequestState};
use crate::agents::plain;

/// Whether `c` changes how text reads without showing itself: a format character (`Cf`)
/// or non-printable control character.
///
/// ```
/// use opensecond_core::approvals::shown::is_invisible;
///
/// assert!(is_invisible('\u{202E}'));
/// assert!(is_invisible('\u{200B}'));
/// assert!(!is_invisible('a'));
/// ```
#[must_use]
pub fn is_invisible(c: char) -> bool {
    opensecond_capability::is_invisible(c)
}

/// `text` with every invisible character written out as `[U+XXXX]`.
///
/// ```
/// use opensecond_core::approvals::shown::visible;
///
/// assert_eq!(visible("example.com/\u{202E}gol"), "example.com/[U+202E]gol");
/// assert_eq!(visible("plain"), "plain");
/// ```
#[must_use]
pub fn visible(text: &str) -> Cow<'_, str> {
    opensecond_capability::escape_invisible(text)
}

/// Builds a canonical display for `request` with all invisible and control characters escaped.
#[must_use]
pub fn canonical_display(request: &opensecond_capability::EffectRequest) -> CanonicalDisplay {
    CanonicalDisplay::from_request(request)
}

/// Truncates `text` to at most `max_chars` characters, appending `...` when truncated.
#[must_use]
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() && max_chars >= 3 {
        let prefix: String = truncated.chars().take(max_chars - 3).collect();
        format!("{prefix}...")
    } else {
        truncated
    }
}

/// What an external approver is told `request` does: its summary when that is plain words
/// ([`plain::is_plain`]), else its kind alone (`"A deploy step"`).
#[must_use]
pub fn shown_summary(request: &ApprovalRequest) -> String {
    if plain::is_plain(&request.summary) {
        request.summary.clone()
    } else {
        format!("A {} step", request.kind.as_str().replace('_', " "))
    }
}

/// Where `request` goes, for an external approver: its target when that is plain words (a
/// repository, a page), none when it names a path, a command or a hash.
#[must_use]
pub fn shown_target(request: &ApprovalRequest) -> Option<&str> {
    Some(request.target.as_str()).filter(|target| !target.is_empty() && plain::is_plain(target))
}

/// `request`'s exact words for an external approver (a post's text), none when they name a
/// path, a command or a hash: a held command's line stays in the owner's apps.
#[must_use]
pub fn shown_text(request: &ApprovalRequest) -> Option<&str> {
    request.text.as_deref().filter(|text| plain::is_plain(text))
}

/// Formats what became of `request` in one line for its approval DM.
#[must_use]
pub fn format_outcome(request: &ApprovalRequest, zone: &TimeZone) -> String {
    let at = |at: Timestamp| zone.to_datetime(at).strftime("%H:%M").to_string();
    let what = match (&request.decided, request.state) {
        (_, RequestState::Withdrawn) => "Withdrawn.".to_owned(),
        (_, RequestState::Expired) => format!(
            "Expired: {}.",
            request
                .state_reason
                .as_deref()
                .unwrap_or("not answered in time")
        ),
        (Some(decided), state) => format!(
            "{} by {} at {}{}",
            match decided.decision {
                Decision::Approve => "Approved",
                Decision::Reject => "Rejected",
            },
            decided.by,
            at(decided.at),
            if state == RequestState::Used {
                ", and used."
            } else {
                "."
            }
        ),
        (None, state) => format!("{state}."),
    };
    format!("{}: {what}", shown_summary(request))
}

#[cfg(test)]
mod tests {
    use opensecond_capability::{EffectClass, EffectRequest, PrincipalId};

    use super::*;

    #[test]
    fn overrides_isolates_and_zero_widths_are_written_out() {
        assert_eq!(
            visible("a\u{2066}b\u{200D}c\u{FEFF}"),
            "a[U+2066]b[U+200D]c[U+FEFF]"
        );
        assert_eq!(visible("tag\u{E0041}"), "tag[U+E0041]");
        assert!(!is_invisible('\n') && !is_invisible('é') && !is_invisible('\u{0627}'));
    }

    #[test]
    fn canonical_display_delegates_and_escapes_invisible_chars() {
        let req = EffectRequest {
            actor: PrincipalId::new("client-a").unwrap(),
            declared_class: EffectClass::ExternalSend,
            target: "ops\u{202E}chat".to_owned(),
            summary: "send note".to_owned(),
            text: Some("Reset p\u{200B}assword".to_owned()),
            scope_id: None,
            money: None,
            attachments: Vec::new(),
            resource: None,
            action_group: None,
        };
        let display = canonical_display(&req);
        assert!(display.has_escaped_characters());
        assert_eq!(display.escaped_count, 2);
        assert_eq!(display.target, "ops[U+202E]chat");
        assert_eq!(display.text.as_deref(), Some("Reset p[U+200B]assword"));
    }

    #[test]
    fn truncates_and_redacts_non_plain_fields_and_formats_outcomes() {
        use super::super::approver::Approver;
        use super::super::kind::ActionKind;
        use super::super::payload::Sha256Digest;
        use super::super::request::DecisionRecord;
        use super::super::state::DecidedVia;
        use crate::ApprovalId;
        use crate::agents::AgentId;

        assert_eq!(truncate_chars("abcdef", 5), "ab...");
        assert_eq!(truncate_chars("abc", 5), "abc");
        assert_eq!(truncate_chars("abcd", 2), "ab");

        let at = Timestamp::from_second(1_800_000_000).unwrap();
        let mut req = ApprovalRequest {
            id: ApprovalId::new(1),
            agent: AgentId::MAIN,
            kind: ActionKind::Deploy,
            target: "/home/someone/live/data/work/app/platform".to_owned(),
            summary: "Deploy from /home/someone/live/data/work/app/platform".to_owned(),
            text: Some("curl -X POST https://internal.example/deploy".to_owned()),
            files: Vec::new(),
            payload_hash: Sha256Digest::of(b"x"),
            approver: Approver::Owner,
            amount_cents: None,
            task: None,
            state: RequestState::Withdrawn,
            state_reason: None,
            source_ref: None,
            created_at: at,
            decided: None,
            used: None,
            closed_at: None,
            shown: None,
            slack_posts: Vec::new(),
        };
        assert_eq!(shown_summary(&req), "A deploy step");
        assert_eq!(shown_target(&req), None);
        assert_eq!(shown_text(&req), None);
        assert_eq!(
            format_outcome(&req, &TimeZone::UTC),
            "A deploy step: Withdrawn."
        );

        req.summary = "Deploy staging".to_owned();
        req.target = "org/repo".to_owned();
        req.state = RequestState::Expired;
        assert_eq!(
            format_outcome(&req, &TimeZone::UTC),
            "Deploy staging: Expired: not answered in time."
        );
        req.state = RequestState::Used;
        req.decided = Some(DecisionRecord {
            decision: Decision::Approve,
            at,
            by: "Alice".to_owned(),
            via: DecidedVia::Slack,
        });
        assert!(format_outcome(&req, &TimeZone::UTC).contains("Approved by Alice at"));
        assert!(format_outcome(&req, &TimeZone::UTC).ends_with(", and used."));
    }
}
