//! Parsers and classifiers for inline model errors and RPC/transport failures from ACP agents.
//!
//! Antigravity (`agy acp`) reports upstream model refusals and HTTP transport errors as a final
//! assistant text line such as `⚠ NOT_FOUND (code 404): Requested entity was not found.` while
//! still ending `session/prompt` with `stopReason: "end_turn"`. This module extracts those lines
//! cleanly so OpenSecond never mistakes an upstream failure for a finished reply, and identifies
//! `NOT_FOUND` (404) and `INVALID_ARGUMENT` (400) errors for automatic fresh-session recovery.

use std::fmt;

/// A model refusal or upstream error surfaced inline by an ACP agent as its turn's last line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpModelError {
    /// Upstream status name (`NOT_FOUND`, `INVALID_ARGUMENT`, `RESOURCE_EXHAUSTED`, `UNAVAILABLE`).
    pub status: String,
    /// HTTP status code carried by the inline error (`404`, `400`, `429`, `503`).
    pub code: u16,
    /// Error description after the colon.
    pub message: String,
}

impl AcpModelError {
    /// Parses a single line emitted by `agy acp`, returning [`None`] for ordinary prose.
    ///
    /// Supports both direct lines (`⚠ NOT_FOUND (code 404): Requested entity was not found.`) and
    /// wrapped high-traffic warnings (`⚠ Our servers... (UNAVAILABLE (code 503): ...)`).
    #[must_use]
    pub fn parse_line(line: &str) -> Option<Self> {
        let rest = line.trim().strip_prefix('⚠')?.trim_start();
        if let Some(parsed) = parse_status_code_message(rest) {
            return Some(parsed);
        }
        let inner = rest.strip_suffix(')')?;
        let code_idx = inner.rfind(" (code ")?;
        let open = inner[..code_idx].rfind('(')?;
        parse_status_code_message(&inner[open + 1..])
    }

    /// Inspects the last line of `text` for an inline ACP error, returning the parsed error and
    /// any preceding non-empty reply text before that line.
    #[must_use]
    pub fn split_from_text(text: &str) -> Option<(Self, String)> {
        let trimmed = text.trim_end();
        let (before, last_line) = trimmed.rsplit_once('\n').unwrap_or(("", trimmed));
        let err = Self::parse_line(last_line)?;
        Some((err, before.trim().to_owned()))
    }

    /// Whether this error is a missing entity / stale session failure (`NOT_FOUND`, HTTP 404).
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        self.code == 404 || self.status == "NOT_FOUND"
    }

    /// Whether this error is a rejected / invalid request failure (`INVALID_ARGUMENT`, HTTP 400).
    #[must_use]
    pub fn is_invalid_argument(&self) -> bool {
        self.code == 400 || self.status == "INVALID_ARGUMENT"
    }

    /// Whether this error is a plan quota or rate-limit refusal (`RESOURCE_EXHAUSTED`, HTTP 429).
    #[must_use]
    pub fn is_limit(&self) -> bool {
        self.code == 429 || self.status == "RESOURCE_EXHAUSTED"
    }

    /// Whether this error is an authentication failure (`UNAUTHENTICATED`, HTTP 401).
    #[must_use]
    pub fn is_auth(&self) -> bool {
        self.code == 401 || self.status == "UNAUTHENTICATED"
    }
}

fn parse_status_code_message(raw: &str) -> Option<AcpModelError> {
    let (status, rest) = raw.split_once(" (code ")?;
    let (code_str, message) = rest.split_once("):")?;
    let message = message.trim();
    let status_ok =
        !status.is_empty() && status.chars().all(|c| c.is_ascii_uppercase() || c == '_');
    let code = code_str.trim().parse::<u16>().ok()?;
    (status_ok && (100..600).contains(&code) && !message.is_empty()).then(|| AcpModelError {
        status: status.to_owned(),
        code,
        message: message.to_owned(),
    })
}

impl fmt::Display for AcpModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let said = self.message.trim_end_matches('.');
        let lead = if self.is_limit() {
            "Gemini's plan limit was reached"
        } else if self.is_not_found() {
            "Gemini lost its session entity"
        } else if (400..500).contains(&self.code) {
            "Gemini refused this request"
        } else {
            "Gemini couldn't answer"
        };
        write!(f, "{lead}: {said} ({}, HTTP {})", self.status, self.code)
    }
}

/// Returns `true` when an error, RPC, or refusal string describes an ACP `NOT_FOUND (404)` or
/// stale-session failure.
///
/// Intended strictly for error/RPC/refusal messages, never arbitrary assistant prose.
#[must_use]
pub fn is_not_found_error(text: &str) -> bool {
    if AcpModelError::split_from_text(text).is_some_and(|(err, _)| err.is_not_found()) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("requested entity was not found")
        || (lower.contains("not_found") && (lower.contains("404") || lower.contains("not found")))
        || (lower.contains("notfound") && lower.contains("404"))
        || lower.contains("session not found")
        || lower.contains("conversation not found")
        || lower.contains("unknown session")
}

/// Returns `true` when an error, RPC, or refusal string describes an ACP
/// `INVALID_ARGUMENT (400)` refusal.
///
/// Intended strictly for error/RPC/refusal messages, never arbitrary assistant prose.
#[must_use]
pub fn is_invalid_argument_error(text: &str) -> bool {
    if AcpModelError::split_from_text(text).is_some_and(|(err, _)| err.is_invalid_argument()) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("request contains an invalid argument")
        || (lower.contains("invalid_argument")
            && (lower.contains("400") || lower.contains("invalid argument")))
        || (lower.contains("invalidargument") && lower.contains("400"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_direct_and_wrapped_inline_acp_errors() {
        let not_found =
            AcpModelError::parse_line("⚠ NOT_FOUND (code 404): Requested entity was not found.")
                .unwrap();
        assert_eq!(
            not_found,
            AcpModelError {
                status: "NOT_FOUND".to_owned(),
                code: 404,
                message: "Requested entity was not found.".to_owned(),
            }
        );
        assert!(not_found.is_not_found());
        assert!(!not_found.is_limit());
        assert_eq!(
            not_found.to_string(),
            "Gemini lost its session entity: Requested entity was not found (NOT_FOUND, HTTP 404)"
        );

        let invalid = AcpModelError::parse_line(
            "⚠ INVALID_ARGUMENT (code 400): Request contains an invalid argument.",
        )
        .unwrap();
        assert!(invalid.is_invalid_argument());
        assert!(!invalid.is_not_found());
        assert_eq!(
            invalid.to_string(),
            "Gemini refused this request: Request contains an invalid argument (INVALID_ARGUMENT, HTTP 400)"
        );

        let limit =
            AcpModelError::parse_line("⚠ RESOURCE_EXHAUSTED (code 429): Quota exceeded.").unwrap();
        assert!(limit.is_limit());
        assert_eq!(
            limit.to_string(),
            "Gemini's plan limit was reached: Quota exceeded (RESOURCE_EXHAUSTED, HTTP 429)"
        );

        let unavailable = AcpModelError::parse_line("⚠ UNAVAILABLE (code 503): Try later").unwrap();
        assert_eq!(
            unavailable.to_string(),
            "Gemini couldn't answer: Try later (UNAVAILABLE, HTTP 503)"
        );

        let wrapped = AcpModelError::parse_line(
            "⚠ Our servers are experiencing high traffic right now, please try again in a minute. (UNAVAILABLE (code 503): No capacity available for model gemini-pro-orchestrator-neon on the server)",
        )
        .unwrap();
        assert_eq!(wrapped.status, "UNAVAILABLE");
        assert_eq!(wrapped.code, 503);
        assert!(wrapped.message.contains("No capacity available"));
    }

    #[test]
    fn splits_preceding_text_and_ignores_non_errors() {
        let (err, before) = AcpModelError::split_from_text(
            "Half an answer.\n\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n",
        )
        .unwrap();
        assert!(err.is_not_found());
        assert_eq!(before, "Half an answer.");

        for non_error in [
            "All done. ⚠ NOT_FOUND is a status name.",
            "Fixed NOT_FOUND (code 404): Requested entity was not found.",
            "⚠ Careful: this deletes the branch.",
            "⚠ not_found (code 404): lowercase status",
            "⚠ NOT_FOUND (code 4040): bad code",
            "⚠ NOT_FOUND (code 404):",
        ] {
            assert_eq!(AcpModelError::parse_line(non_error), None, "{non_error}");
            assert_eq!(
                AcpModelError::split_from_text(non_error),
                None,
                "{non_error}"
            );
        }
    }

    #[test]
    fn classifies_not_found_errors_without_false_positives() {
        for matched in [
            "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n",
            "transport error (NotFound, HTTP 404): Requested entity was not found.",
            "NOT_FOUND (code 404): Requested entity was not found.",
            "session not found: abc-123",
            "Conversation not found",
            "Unknown session id",
        ] {
            assert!(is_not_found_error(matched), "expected match: {matched}");
        }

        for unrelated in [
            "The API returned 404 for /users",
            "INVALID_ARGUMENT (code 400): bad request",
            "quota exhausted",
        ] {
            assert!(
                !is_not_found_error(unrelated),
                "unexpected match: {unrelated}"
            );
        }
    }

    #[test]
    fn classifies_invalid_argument_errors_without_false_positives() {
        for matched in [
            "\n⚠ INVALID_ARGUMENT (code 400): Request contains an invalid argument.\n",
            "transport error (InvalidArgument, HTTP 400): Request contains an invalid argument.",
            "INVALID_ARGUMENT (code 400): Request contains an invalid argument.",
            "Gemini refused this request: Request contains an invalid argument (INVALID_ARGUMENT, HTTP 400)",
            "Gemini refused this request: bad field (INVALID_ARGUMENT, HTTP 400)",
            "InvalidArgument (400): rejected",
        ] {
            assert!(
                is_invalid_argument_error(matched),
                "expected match: {matched}"
            );
        }

        for unrelated in [
            "The API returned 400 for /users",
            "NOT_FOUND (code 404): Requested entity was not found.",
            "quota exhausted",
        ] {
            assert!(
                !is_invalid_argument_error(unrelated),
                "unexpected match: {unrelated}"
            );
        }
    }
}
