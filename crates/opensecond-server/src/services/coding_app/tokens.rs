//! The tokens file: a `NAME=TOKEN` line per machine, the bearer token its coding-thread app
//! takes. It is read at every call, with tokio's file system calls (off the async workers), so a
//! new token works without a restart. Line parsing, validation, and secret redaction delegate to
//! `opensecond_mcp_client`.

use std::path::Path;

use opensecond_mcp_client::{BearerToken, TokenMap, TokenParseError, parse_token_lines};

use super::CodingAppError;

/// `machine`'s token in the tokens file at `path`, read now; `None` when the file has none.
pub(super) async fn read(
    path: &Path,
    machine: &str,
) -> Result<Option<BearerToken>, CodingAppError> {
    let text =
        tokio::fs::read_to_string(path)
            .await
            .map_err(|error| CodingAppError::Unreachable {
                machine: machine.to_owned(),
                reason: format!("cannot read the tokens file: {error}"),
            })?;
    token_in(&text, machine).map_err(|error| CodingAppError::Unreachable {
        machine: machine.to_owned(),
        reason: format!("invalid tokens file: {error}"),
    })
}

/// `machine`'s token in a tokens file's `text`, parsed via [`parse_token_lines`].
/// Named entries with an empty value (`NAME=`) are skipped so they mean "no token".
fn token_in(text: &str, machine: &str) -> Result<Option<BearerToken>, TokenParseError> {
    Ok(parse_tokens(text)?.lookup(machine).cloned())
}

fn parse_tokens(text: &str) -> Result<TokenMap, TokenParseError> {
    let mut sanitized = String::with_capacity(text.len());
    for raw in text.lines() {
        let line = raw.trim();
        let empty_entry = !line.starts_with('#')
            && matches!(
                line.split_once('='),
                Some((name, value)) if !name.trim().is_empty() && value.trim().is_empty()
            );
        if !empty_entry {
            sanitized.push_str(raw);
        }
        // Keep line breaks so `TokenParseError` reports the original 1-indexed line number.
        sanitized.push('\n');
    }
    parse_token_lines(&sanitized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_found_by_its_machine() {
        let file = "# tokens\nlaptop = abc\n\ndesk=def=g\nempty=\n";
        assert_eq!(
            token_in(file, "laptop")
                .unwrap()
                .as_ref()
                .map(BearerToken::expose),
            Some("abc")
        );
        assert_eq!(
            token_in(file, "desk")
                .unwrap()
                .as_ref()
                .map(BearerToken::expose),
            Some("def=g")
        );
        assert_eq!(token_in(file, "empty").unwrap(), None);
        assert_eq!(token_in(file, "other").unwrap(), None);
    }

    #[test]
    fn invalid_lines_report_original_line_numbers() {
        let file = "empty=\n=secret\n";
        assert_eq!(
            token_in(file, "laptop").unwrap_err(),
            TokenParseError::EmptyName { line: 2 }
        );
    }
}
