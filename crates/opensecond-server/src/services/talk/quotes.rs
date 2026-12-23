//! Reply quote normalization, resolution, formatting, queued previews, and error formatting.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;

use opensecond_api::live::LiveStepKind;
use opensecond_api::talk::{MAX_REPLY_QUOTES, QuoteInput};
use opensecond_core::MessageId;
use opensecond_core::message::{Author, Message, ReplyQuote};
use opensecond_core::upload::FileKind;
use opensecond_db::{DbError, MessageStore};

use super::types::{QUEUED_PREVIEW_LENGTH, QUOTED_LENGTH};
use crate::convert::message_from_api;
use crate::services::live_steps::RecordedTrace;
use crate::services::uploads::Attachment;

/// Trims `reply_quote`, drops blanks, and bounds it to [`opensecond_api::talk::REPLY_QUOTE_MAX`].
pub(crate) fn normalize_reply_quote(reply_quote: Option<String>) -> Option<String> {
    let trimmed = reply_quote?.trim().to_owned();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        trimmed
            .chars()
            .take(opensecond_api::talk::REPLY_QUOTE_MAX)
            .collect(),
    )
}

/// Trims `comment`, drops blanks, and bounds it to [`opensecond_api::talk::QUOTE_COMMENT_MAX`].
pub(crate) fn normalize_quote_comment(comment: Option<String>) -> Option<String> {
    let trimmed = comment?.trim().to_owned();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        trimmed
            .chars()
            .take(opensecond_api::talk::QUOTE_COMMENT_MAX)
            .collect(),
    )
}

/// Whether any of `quotes` carries a comment.
pub(crate) fn any_comment(quotes: &[ReplyQuote]) -> bool {
    quotes.iter().any(|quote| {
        quote
            .comment
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty())
    })
}

/// Builds an ordered list of normalized [`ReplyQuote`] entries from incoming wire fields.
pub(crate) fn normalize_quotes(
    reply_to: Option<MessageId>,
    reply_quote: Option<String>,
    quotes: Vec<QuoteInput>,
) -> Vec<ReplyQuote> {
    if !quotes.is_empty() {
        return quotes
            .into_iter()
            .take(MAX_REPLY_QUOTES)
            .map(|q| ReplyQuote {
                target: message_from_api(q.message_id),
                excerpt: normalize_reply_quote(q.excerpt),
                comment: normalize_quote_comment(q.comment),
            })
            .collect();
    }
    match reply_to {
        Some(target) => vec![ReplyQuote {
            target,
            excerpt: normalize_reply_quote(reply_quote),
            comment: None,
        }],
        None => Vec::new(),
    }
}

/// Resolves `raw` quotes against `messages`, preserving order and dropping missing targets.
pub(crate) async fn resolve_quotes(
    messages: &MessageStore,
    raw: Vec<ReplyQuote>,
) -> Result<Vec<(Message, ReplyQuote)>, DbError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<MessageId> = raw
        .iter()
        .map(|q| q.target)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let fetched = messages.get_many(&ids).await?;
    let by_id: HashMap<MessageId, Message> = fetched.into_iter().map(|m| (m.id, m)).collect();
    Ok(raw
        .into_iter()
        .filter_map(|q| by_id.get(&q.target).map(|quoted| (quoted.clone(), q)))
        .collect())
}

/// Batch-loads persisted quotes (with legacy fallback) for `lost` messages.
pub(super) async fn load_resolved_quotes(
    messages: &MessageStore,
    lost: &[Message],
) -> Result<BTreeMap<MessageId, Vec<(Message, ReplyQuote)>>, DbError> {
    let ids: Vec<MessageId> = lost.iter().map(|m| m.id).collect();
    let mut stored_quotes = messages.quotes(&ids).await?;
    let mut legacy_excerpts = messages.reply_quotes(&ids).await?;
    let mut per_message: Vec<(MessageId, Vec<ReplyQuote>)> = Vec::with_capacity(lost.len());
    let mut target_ids: BTreeSet<MessageId> = BTreeSet::new();
    for msg in lost {
        let entries = match stored_quotes.remove(&msg.id) {
            Some(found) if !found.is_empty() => found,
            _ => match msg.reply_to {
                Some(target) => vec![ReplyQuote {
                    target,
                    excerpt: legacy_excerpts.remove(&msg.id),
                    comment: None,
                }],
                None => Vec::new(),
            },
        };
        for q in &entries {
            target_ids.insert(q.target);
        }
        per_message.push((msg.id, entries));
    }
    let ids_vec: Vec<MessageId> = target_ids.into_iter().collect();
    let fetched = messages.get_many(&ids_vec).await?;
    let by_id: HashMap<MessageId, Message> = fetched.into_iter().map(|m| (m.id, m)).collect();
    let mut out = BTreeMap::new();
    for (msg_id, entries) in per_message {
        let resolved: Vec<(Message, ReplyQuote)> = entries
            .into_iter()
            .filter_map(|q| by_id.get(&q.target).map(|m| (m.clone(), q)))
            .collect();
        if !resolved.is_empty() {
            out.insert(msg_id, resolved);
        }
    }
    Ok(out)
}

fn commented_clause(quoted: &Message, quote: &ReplyQuote) -> String {
    let clause = quote_clause(quoted, quote.excerpt.as_deref());
    match quote
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        Some(comment) => format!("{clause}: {comment}"),
        None => clause,
    }
}

fn quote_clause(quoted: &Message, excerpt: Option<&str>) -> String {
    let who = match quoted.author {
        Author::User => "their own message",
        Author::Assistant => "your message",
        Author::Event => "an event line",
    };
    let when = quoted.created_at.strftime("%Y-%m-%d %H:%M UTC");
    if let Some(excerpt) = excerpt.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("quoting from {who}, {when}: \u{201c}{excerpt}\u{201d}");
    }
    let text = opensecond_core::message::preview(&quoted.text, QUOTED_LENGTH);
    let text = if text.is_empty() {
        "(no text)".to_owned()
    } else {
        text
    };
    format!("replying to {who}, {when}: \u{201c}{text}\u{201d}")
}

#[cfg(test)]
pub(super) fn replying_to(quoted: Option<&Message>, excerpt: Option<&str>) -> String {
    let Some(quoted) = quoted else {
        return String::new();
    };
    format!("({})\n\n", quote_clause(quoted, excerpt))
}

/// Formats zero, one, or multiple resolved quotes as prompt context ahead of the reply text.
pub(crate) fn replying_to_quotes(quotes: &[(Message, ReplyQuote)]) -> String {
    match quotes {
        [] => String::new(),
        [(parent, quote)] => format!("({})\n\n", commented_clause(parent, quote)),
        many => {
            let lines: Vec<String> = many
                .iter()
                .enumerate()
                .map(|(idx, (parent, quote))| {
                    format!("{}. {}", idx + 1, commented_clause(parent, quote))
                })
                .collect();
            format!(
                "(referencing {} quotes:\n{})\n\n",
                many.len(),
                lines.join("\n")
            )
        }
    }
}

/// A push's words for a reply that is files alone.
pub(super) fn sent_files(files: &[Attachment]) -> String {
    match files {
        [one] if one.file.kind == FileKind::Image => "Sent a picture".to_owned(),
        [_] => "Sent a file".to_owned(),
        many => format!("Sent {} files", many.len()),
    }
}

/// Short single-line snippet of a user message for the queued messages tray.
pub(super) fn queued_preview(
    text: &str,
    quotes: &[(Message, ReplyQuote)],
    files: &[Attachment],
) -> String {
    let single_line = crate::services::chat::one_line(text);
    let comments = one_lines(
        quotes
            .iter()
            .filter_map(|(_, quote)| quote.comment.as_deref()),
    );
    let excerpts = one_lines(
        quotes
            .iter()
            .map(|(quoted, quote)| quote.excerpt.as_deref().unwrap_or(&quoted.text)),
    );
    let line = if !single_line.is_empty() {
        single_line
    } else if !comments.is_empty() {
        comments.join(" \u{b7} ")
    } else if !excerpts.is_empty() {
        excerpts
            .iter()
            .map(|excerpt| format!("\u{201c}{excerpt}\u{201d}"))
            .collect::<Vec<_>>()
            .join(" ")
    } else if !files.is_empty() {
        sent_files(files)
    } else {
        String::new()
    };
    opensecond_core::message::preview(&line, QUEUED_PREVIEW_LENGTH)
}

fn one_lines<'a>(parts: impl Iterator<Item = &'a str>) -> Vec<String> {
    parts
        .map(crate::services::chat::one_line)
        .filter(|line| !line.is_empty())
        .collect()
}

pub(super) fn count_trace_tools(trace: Option<&RecordedTrace>) -> u32 {
    trace.map_or(0, |trace| {
        u32::try_from(
            trace
                .steps
                .iter()
                .filter(|step| step.kind == LiveStepKind::Tool)
                .count(),
        )
        .unwrap_or(u32::MAX)
    })
}

pub(super) fn error_chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}
