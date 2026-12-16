//! What an approver is shown, made honest: characters that change how text reads without
//! showing themselves (bidirectional overrides and isolates, zero-width characters, the other
//! format characters of Unicode's `Cf` category) are written out as `[U+XXXX]`, so a target or
//! text can't show one thing and say another. A file's name may not hold one at all.

use std::borrow::Cow;

pub use opensecond_capability::CanonicalDisplay;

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
}
