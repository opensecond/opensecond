//! Entity tags for responses that clients poll, so an unchanged answer costs a `304`.
//!
//! The tag is a digest of the body the server would send: the same bytes give the same tag,
//! on any server and after any restart, and nothing has to be invalidated when something
//! changes. It is weak (`W/"…"`), because a response may be compressed on its way out, and a
//! strong tag promises the same bytes on the wire.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

/// Digest bytes kept in a tag: 128 bits, far past any chance of two bodies colliding.
const DIGEST_BYTES: usize = 16;

/// A weak entity tag for a response body.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ETag(String);

impl ETag {
    /// The tag of `body`.
    ///
    /// ```
    /// use opensecond_core::ETag;
    ///
    /// let tag = ETag::of(br#"{"room":1}"#);
    /// assert!(tag.as_str().starts_with("W/\""));
    /// assert_eq!(tag, ETag::of(br#"{"room":1}"#));
    /// assert!(tag.matches_if_none_match(tag.as_str()));
    /// ```
    #[must_use]
    pub fn of(body: &[u8]) -> Self {
        let digest = Sha256::digest(body);
        Self(format!(
            "W/\"{}\"",
            URL_SAFE_NO_PAD.encode(&digest[..DIGEST_BYTES])
        ))
    }

    /// A weak entity tag wrapping an opaque version token (`W/"..."`).
    ///
    /// Quotes and line breaks are stripped so the result is always a valid HTTP weak entity tag.
    ///
    /// ```
    /// use opensecond_core::ETag;
    ///
    /// let tag = ETag::weak("sv-1-0-100");
    /// assert_eq!(tag.as_str(), "W/\"sv-1-0-100\"");
    /// assert!(tag.matches_if_none_match("\"sv-1-0-100\""));
    /// ```
    #[must_use]
    pub fn weak(opaque: &str) -> Self {
        let sanitized: String = opaque
            .chars()
            .filter(|c| !matches!(c, '"' | '\r' | '\n'))
            .collect();
        Self(format!("W/\"{sanitized}\""))
    }

    /// The tag as an `ETag` header value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether an `If-None-Match` header value names this tag, so the client's copy is
    /// current. The comparison is weak, as RFC 9110 (§13.1.2 / §8.8.3.2) has it for
    /// `If-None-Match`: `W/"x"` and `"x"` match, the `W/` indicator is case-sensitive, and
    /// commas inside quoted opaque tags are preserved when splitting lists. The header may
    /// also be `*`.
    #[must_use]
    pub fn matches_if_none_match(&self, header: &str) -> bool {
        let ours = opaque(&self.0);
        split_entity_tags(header).any(|raw| {
            let tag = raw.trim_ascii();
            if tag.is_empty() {
                return false;
            }
            if tag == "*" {
                return true;
            }
            let candidate = opaque(tag);
            is_quoted_opaque(candidate) && candidate == ours
        })
    }
}

impl fmt::Display for ETag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A tag without its case-sensitive weakness marker: what a weak comparison compares.
fn opaque(tag: &str) -> &str {
    tag.strip_prefix("W/").unwrap_or(tag)
}

/// Whether `tag` is a double-quoted RFC 9110 opaque-tag (`"..."`).
fn is_quoted_opaque(tag: &str) -> bool {
    tag.len() >= 2 && tag.starts_with('"') && tag.ends_with('"')
}

/// Splits an `If-None-Match` header value on commas outside double quotes.
fn split_entity_tags(header: &str) -> impl Iterator<Item = &str> {
    let mut rest = header;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let mut in_quotes = false;
        for (idx, ch) in rest.char_indices() {
            match ch {
                '"' => in_quotes = !in_quotes,
                ',' if !in_quotes => {
                    let (head, tail) = rest.split_at(idx);
                    rest = &tail[1..];
                    return Some(head);
                }
                _ => {}
            }
        }
        done = true;
        Some(rest)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_follows_the_body() {
        assert_eq!(ETag::of(b"a"), ETag::of(b"a"));
        assert_ne!(ETag::of(b"a"), ETag::of(b"b"));
        // "W/" + quotes + 16 bytes in unpadded base64.
        assert_eq!(ETag::of(b"a").as_str().len(), 2 + 2 + 22);
    }

    #[test]
    fn weak_constructor_sanitizes_and_matches_rfc9110() {
        let tag = ETag::weak("sv-1-0-100");
        assert_eq!(tag.as_str(), "W/\"sv-1-0-100\"");
        assert!(tag.matches_if_none_match("W/\"sv-1-0-100\""));
        assert!(tag.matches_if_none_match("\"sv-1-0-100\""));
        assert!(!tag.matches_if_none_match("w/\"sv-1-0-100\""));
        assert!(!tag.matches_if_none_match("sv-1-0-100"));

        let cleaned = ETag::weak("a\"b\rc\nd");
        assert_eq!(cleaned.as_str(), "W/\"abcd\"");
    }

    #[test]
    fn if_none_match_compares_weakly_and_reads_lists() {
        let tag = ETag::of(b"state");
        let strong = tag.as_str().trim_start_matches("W/").to_owned();
        assert!(tag.matches_if_none_match(tag.as_str()));
        assert!(tag.matches_if_none_match(&strong));
        assert!(tag.matches_if_none_match(&format!("W/\"other\", {}", tag.as_str())));
        assert!(tag.matches_if_none_match(&format!("W/\"a,b\",  {}  , W/\"c\"", tag.as_str())));
        assert!(tag.matches_if_none_match(&format!("  w/\"state\", {strong} ")));
        assert!(tag.matches_if_none_match("*"));
        assert!(tag.matches_if_none_match("  *  "));
        assert!(!tag.matches_if_none_match(&format!("w/{strong}")));
        assert!(!tag.matches_if_none_match("W/\"other\""));
        assert!(!tag.matches_if_none_match(", ,"));
        assert!(!tag.matches_if_none_match(""));

        let comma_tag = ETag::weak("a,b");
        assert!(comma_tag.matches_if_none_match("W/\"x,y\", W/\"a,b\""));
        assert!(!comma_tag.matches_if_none_match("W/\"a\", W/\"b\""));
    }
}
