//! A room's messages as the chat shows them, in the state's `chat` and in `GET /api/history`:
//! each with its files and, on a reply, the quote of the message it answers.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use jiff::Timestamp;
use opensecond_api::chat::{ChatMessage, MemoryAttribution, PinnedMessage, Quote};
use opensecond_core::MessageId;
use opensecond_core::message::{
    Author, Message, PinnedMessage as StoredPin, ReplyQuote, age_label, preview,
};
use opensecond_core::upload::{FileKind, StoredFile};

use opensecond_server_foundation::convert::{message_to_api, timestamp_to_api};
use opensecond_server_infra::uploads::chat_file;

/// Characters of a quoted message shown in a reply's bubble.
const QUOTE_LENGTH: usize = 160;

/// Parses persisted `messages.recalled_from_json` into structured memory attributions, returning
/// an empty list when unset or malformed.
#[must_use]
pub fn parse_recalled_from(raw: Option<&str>) -> Vec<MemoryAttribution> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<MemoryAttribution>>(trimmed) {
        Ok(items) => items,
        Err(error) => {
            tracing::warn!(%error, "ignoring malformed recalled_from_json");
            Vec::new()
        }
    }
}

/// A page of messages as the chat shows them. `quoted` holds the messages the page's replies
/// quote (a reply whose quoted message is gone skips that quote), `message_quotes` holds ordered
/// per-message quotes (`message_quotes` takes precedence over legacy `reply_to` + `reply_quotes`),
/// `files` every file of the page's messages and of the quoted ones, and `pinned` the ids of
/// pinned messages in the room.
#[must_use]
pub fn chat_lines(
    page: &[Message],
    quoted: &[Message],
    message_quotes: &BTreeMap<MessageId, Vec<ReplyQuote>>,
    reply_quotes: &BTreeMap<MessageId, String>,
    files: &BTreeMap<MessageId, Vec<StoredFile>>,
    pinned: &BTreeSet<MessageId>,
    now: Timestamp,
) -> Vec<ChatMessage> {
    let by_id: HashMap<MessageId, &Message> =
        quoted.iter().map(|message| (message.id, message)).collect();
    page.iter()
        .map(|message| {
            let resolved_quotes = match message_quotes.get(&message.id) {
                Some(entries) if !entries.is_empty() => entries
                    .iter()
                    .filter_map(|entry| {
                        by_id
                            .get(&entry.target)
                            .map(|parent| quote(parent, entry, files))
                    })
                    .collect(),
                _ => message
                    .reply_to
                    .and_then(|id| by_id.get(&id))
                    .map_or_default(|parent| {
                        let legacy = ReplyQuote {
                            target: parent.id,
                            excerpt: reply_quotes.get(&message.id).cloned(),
                            comment: None,
                        };
                        vec![quote(parent, &legacy, files)]
                    }),
            };
            ChatMessage {
                id: message_to_api(message.id),
                mine: message.author == Author::User,
                event: message.author == Author::Event,
                text: message.text.clone(),
                time: age_label(message.created_at, now),
                at: timestamp_to_api(message.created_at),
                files: files
                    .get(&message.id)
                    .map_or_default(|files| files.iter().map(chat_file).collect()),
                reply: resolved_quotes.first().cloned(),
                quotes: resolved_quotes,
                refs: Vec::new(),
                trace: None,
                threads: Vec::new(),
                rollup: None,
                pinned: pinned.contains(&message.id),
                proposals: Vec::new(),
                author_agent_id: message
                    .author_agent_id
                    .as_ref()
                    .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
                suggested_replies: Vec::new(),
                blocks: Vec::new(),
                recalled_from: Vec::new(),
                queued: false,
            }
        })
        .collect()
}

/// A room-scoped summary of a pinned message for the pinned bar and drawer.
#[must_use]
pub fn pinned_message(
    entry: &StoredPin,
    files: &BTreeMap<MessageId, Vec<StoredFile>>,
) -> PinnedMessage {
    let message = &entry.message;
    PinnedMessage {
        id: message_to_api(message.id),
        mine: message.author == Author::User,
        at: timestamp_to_api(message.created_at),
        pinned_at: timestamp_to_api(entry.pinned_at),
        text: preview(&one_line(&message.text), QUOTE_LENGTH),
        file: files
            .get(&message.id)
            .and_then(|files| {
                files
                    .iter()
                    .find(|file| file.kind != FileKind::File)
                    .or_else(|| files.first())
            })
            .map(chat_file),
    }
}

/// A reply's quote of `parent`: who said it, when, either the exact selected excerpt or
/// `parent`'s text on one line cut to about 160 characters, its first picture or video, and the
/// person's comment on it.
fn quote(
    parent: &Message,
    entry: &ReplyQuote,
    files: &BTreeMap<MessageId, Vec<StoredFile>>,
) -> Quote {
    let custom = entry
        .excerpt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (text, is_quoted) = match custom {
        Some(excerpt) => (excerpt.to_owned(), true),
        None => (preview(&one_line(&parent.text), QUOTE_LENGTH), false),
    };
    Quote {
        id: message_to_api(parent.id),
        mine: parent.author == Author::User,
        at: Some(timestamp_to_api(parent.created_at)),
        text,
        file: files
            .get(&parent.id)
            .and_then(|files| files.iter().find(|file| file.kind != FileKind::File))
            .map(chat_file),
        quoted: is_quoted,
        comment: entry
            .comment
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_owned),
    }
}

/// `text` on one line: every run of whitespace a single space, none at the ends.
#[must_use]
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use opensecond_core::{FileId, RoomId};

    use super::*;

    fn message(id: i64, author: Author, text: &str, reply_to: Option<i64>) -> Message {
        Message {
            id: MessageId::new(id),
            room: RoomId::MAIN,
            author,
            text: text.to_owned(),
            created_at: Timestamp::from_second(1_800_000_000).unwrap(),
            reply_to: reply_to.map(MessageId::new),
            author_agent_id: None,
            author_is_guest: false,
            hop: 0,
            run_id: None,
            client_id: None,
        }
    }

    fn stored(id: i64, name: &str) -> StoredFile {
        StoredFile {
            id: FileId::new(id),
            stored_name: format!("0000000{id}-{name}"),
            name: name.to_owned(),
            kind: FileKind::of(name),
            size: 1,
            width: None,
            height: None,
            thumbhash: None,
            created_at: Timestamp::from_second(1_800_000_000).unwrap(),
        }
    }

    #[test]
    fn a_reply_quotes_one_line_and_the_first_picture_or_video() {
        let long = format!("first line\n\n  {}", "word ".repeat(60));
        let quoted = message(1, Author::Assistant, &long, None);
        let reply = message(2, Author::User, "yes", Some(1));
        let files = BTreeMap::from([(
            quoted.id,
            vec![
                stored(1, "notes.pdf"),
                stored(2, "a b.png"),
                stored(3, "clip.mov"),
            ],
        )]);
        let now = quoted.created_at + SignedDuration::from_mins(5);
        let pinned = BTreeSet::from([quoted.id]);
        let lines = chat_lines(
            &[quoted.clone(), reply],
            &[quoted],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &files,
            &pinned,
            now,
        );
        assert!(lines[0].pinned);
        assert!(!lines[1].pinned);
        assert_eq!(lines[0].files.len(), 3);
        assert_eq!(lines[0].files[1].url, "/uploads/00000002-a%20b.png");
        assert_eq!(lines[0].files[1].path, None, "a chat line shows no path");
        assert_eq!(lines[0].time, "5m");
        let quote = lines[1].reply.as_ref().unwrap();
        assert!(!quote.mine);
        assert!(quote.text.starts_with("first line word word"));
        assert!(quote.text.ends_with('…'));
        assert!(quote.text.chars().count() <= 161);
        assert_eq!(quote.file.as_ref().unwrap().name, "a b.png");
        assert_eq!(lines[1].files, [] as [opensecond_api::chat::ChatFile; 0]);
    }

    #[test]
    fn a_quote_of_files_alone_has_no_picture() {
        let quoted = message(1, Author::User, "see", None);
        let reply = message(2, Author::Assistant, "ok", Some(1));
        let files = BTreeMap::from([(quoted.id, vec![stored(1, "notes.pdf")])]);
        let now = quoted.created_at;
        let lines = chat_lines(
            &[reply],
            &[quoted],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &files,
            &BTreeSet::new(),
            now,
        );
        let quote = lines[0].reply.as_ref().unwrap();
        assert!(quote.mine);
        assert_eq!(quote.file, None);
    }

    #[test]
    fn lines_are_one_line() {
        assert_eq!(one_line("one\n two\t three "), "one two three");
    }

    #[test]
    fn a_reply_with_an_excerpt_keeps_the_exact_quote_and_parent_link() {
        let parent = message(
            10,
            Author::Assistant,
            "Opening sentence that starts at zero.\nSecond paragraph with exact clause to quote.",
            None,
        );
        let reply = message(11, Author::User, "Can we revisit that clause?", Some(10));
        let full_reply = message(12, Author::User, "Thanks", Some(10));
        let files = BTreeMap::from([(parent.id, vec![stored(5, "diagram.png")])]);
        let reply_quotes = BTreeMap::from([(reply.id, "  exact clause to quote  ".to_owned())]);
        let lines = chat_lines(
            &[parent.clone(), reply, full_reply],
            std::slice::from_ref(&parent),
            &BTreeMap::new(),
            &reply_quotes,
            &files,
            &BTreeSet::new(),
            parent.created_at,
        );

        let excerpt_quote = lines[1].reply.as_ref().unwrap();
        assert_eq!(excerpt_quote.id.get(), 10);
        assert!(!excerpt_quote.mine);
        assert_eq!(excerpt_quote.text, "exact clause to quote");
        assert!(excerpt_quote.quoted);
        assert_eq!(
            excerpt_quote.file.as_ref().map(|f| f.name.as_str()),
            Some("diagram.png")
        );

        let normal_quote = lines[2].reply.as_ref().unwrap();
        assert_eq!(normal_quote.id.get(), 10);
        assert!(normal_quote.text.starts_with("Opening sentence"));
        assert!(!normal_quote.quoted);
    }

    #[test]
    fn pinned_summary_prefers_media_then_first_file() {
        let msg = message(7, Author::User, "line one\n\nline two", None);
        let entry = StoredPin {
            message: msg.clone(),
            pinned_at: msg.created_at + SignedDuration::from_mins(3),
        };
        let files_with_media = BTreeMap::from([(
            msg.id,
            vec![stored(1, "spec.pdf"), stored(2, "preview.png")],
        )]);
        let with_media = pinned_message(&entry, &files_with_media);
        assert_eq!(with_media.text, "line one line two");
        assert_eq!(with_media.file.as_ref().unwrap().name, "preview.png");

        let files_doc_only = BTreeMap::from([(msg.id, vec![stored(1, "spec.pdf")])]);
        let doc_only = pinned_message(&entry, &files_doc_only);
        assert_eq!(doc_only.file.as_ref().unwrap().name, "spec.pdf");
    }

    #[test]
    fn chat_lines_builds_ordered_multi_quotes_and_skips_missing_targets() {
        let first = message(1, Author::User, "First alpha.\nSecond beta.", None);
        let second = message(2, Author::Assistant, "Third gamma whole message.", None);
        let reply = message(3, Author::User, "Synthesis", Some(1));
        let files = BTreeMap::from([(second.id, vec![stored(9, "chart.png")])]);
        let message_quotes = BTreeMap::from([(
            reply.id,
            vec![
                ReplyQuote {
                    target: MessageId::new(999),
                    excerpt: Some("missing target".to_owned()),
                    comment: Some("gone".to_owned()),
                },
                ReplyQuote {
                    target: first.id,
                    excerpt: Some("First alpha.".to_owned()),
                    comment: Some("  why alpha?  ".to_owned()),
                },
                ReplyQuote {
                    target: first.id,
                    excerpt: Some("Second beta.".to_owned()),
                    comment: Some("   ".to_owned()),
                },
                ReplyQuote {
                    target: second.id,
                    excerpt: None,
                    comment: None,
                },
            ],
        )]);

        let lines = chat_lines(
            std::slice::from_ref(&reply),
            &[first.clone(), second.clone()],
            &message_quotes,
            &BTreeMap::new(),
            &files,
            &BTreeSet::new(),
            reply.created_at,
        );
        assert_eq!(lines[0].quotes.len(), 3);
        assert_eq!(lines[0].quotes[0].id.get(), 1);
        assert_eq!(lines[0].quotes[0].text, "First alpha.");
        assert!(lines[0].quotes[0].quoted);
        assert_eq!(lines[0].quotes[1].id.get(), 1);
        assert_eq!(lines[0].quotes[1].text, "Second beta.");
        assert!(lines[0].quotes[1].quoted);
        assert_eq!(lines[0].quotes[2].id.get(), 2);
        assert_eq!(lines[0].quotes[2].text, "Third gamma whole message.");
        assert!(!lines[0].quotes[2].quoted);
        assert_eq!(
            lines[0].quotes[2].file.as_ref().map(|f| f.name.as_str()),
            Some("chart.png")
        );
        assert_eq!(lines[0].reply.as_ref(), Some(&lines[0].quotes[0]));
        assert_eq!(lines[0].quotes[0].comment.as_deref(), Some("why alpha?"));
        assert_eq!(lines[0].quotes[1].comment, None);
        assert_eq!(lines[0].quotes[2].comment, None);
    }

    #[test]
    fn parse_recalled_from_parses_attributions_and_ignores_malformed_json() {
        let parsed = parse_recalled_from(Some(
            r#"[{"roomId":7,"label":"Launch thread","memoryId":"mem-1","snippet":"Ship Friday"}]"#,
        ));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].label, "Launch thread");
        assert_eq!(parsed[0].room_id, Some(opensecond_api::ids::RoomId::new(7)));
        assert_eq!(parsed[0].memory_id.as_deref(), Some("mem-1"));

        assert_eq!(parse_recalled_from(Some("{not-json")), []);
        assert_eq!(parse_recalled_from(Some("   ")), []);
        assert_eq!(parse_recalled_from(None), []);
    }
}
