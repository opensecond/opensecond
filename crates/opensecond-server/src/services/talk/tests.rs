//! Unit tests for quote normalization, formatting, and queued message previews.

use jiff::Timestamp;
use opensecond_api::talk::{MAX_REPLY_QUOTES, QuoteInput};
use opensecond_core::message::{Author, Message, ReplyQuote};
use opensecond_core::upload::{FileKind, StoredFile};
use opensecond_core::{FileId, MessageId, RoomId};

use super::quotes::{
    any_comment, normalize_quotes, normalize_reply_quote, queued_preview, replying_to,
    replying_to_quotes,
};
use super::types::QUEUED_PREVIEW_LENGTH;
use crate::services::uploads::Attachment;

fn msg(id: i64, author: Author, text: &str) -> Message {
    Message {
        id: MessageId::new(id),
        room: RoomId::MAIN,
        author,
        text: text.to_owned(),
        created_at: Timestamp::from_second(1_800_000_000).unwrap(),
        reply_to: None,
        author_agent_id: None,
        author_is_guest: false,
        hop: 0,
        run_id: None,
        client_id: None,
    }
}

#[test]
fn normalize_reply_quote_trims_drops_blanks_and_bounds_length() {
    assert_eq!(normalize_reply_quote(None), None);
    assert_eq!(normalize_reply_quote(Some("  \n\t ".to_owned())), None);
    assert_eq!(
        normalize_reply_quote(Some("  exact clause  ".to_owned())).as_deref(),
        Some("exact clause")
    );
    let over = "é".repeat(opensecond_api::talk::REPLY_QUOTE_MAX + 25);
    let bounded = normalize_reply_quote(Some(over)).unwrap();
    assert_eq!(
        bounded.chars().count(),
        opensecond_api::talk::REPLY_QUOTE_MAX
    );
}

#[test]
fn replying_to_formats_custom_excerpt_distinctly_from_full_reply() {
    let quoted = msg(1, Author::Assistant, "Long opening sentence in a message.");
    let custom = replying_to(Some(&quoted), Some("  exact clause  "));
    assert!(custom.starts_with("(quoting from your message, "));
    assert!(custom.contains(": \u{201c}exact clause\u{201d})\n\n"));

    let full = replying_to(Some(&quoted), None);
    assert!(full.starts_with("(replying to your message, "));
    assert!(full.contains("Long opening sentence"));
}

#[test]
fn normalize_quotes_prefers_array_falls_back_to_legacy_and_bounds_count() {
    use opensecond_api::ids::MessageId as ApiMessageId;

    let empty = normalize_quotes(None, Some("ignored".to_owned()), Vec::new());
    assert_eq!(empty, Vec::<ReplyQuote>::new());

    let legacy = normalize_quotes(
        Some(MessageId::new(7)),
        Some("  legacy excerpt ".to_owned()),
        Vec::new(),
    );
    assert_eq!(
        legacy,
        vec![ReplyQuote {
            target: MessageId::new(7),
            excerpt: Some("legacy excerpt".to_owned()),
            comment: None,
        }]
    );

    let many: Vec<QuoteInput> = (1..=10)
        .map(|i| QuoteInput::excerpt(ApiMessageId::new(i), format!("  item {i}  ")))
        .collect();
    let normalized = normalize_quotes(Some(MessageId::new(99)), None, many);
    assert_eq!(normalized.len(), MAX_REPLY_QUOTES);
    assert_eq!(normalized[0].target, MessageId::new(1));
    assert_eq!(normalized[0].excerpt.as_deref(), Some("item 1"));
    assert_eq!(normalized[7].target, MessageId::new(8));
}

#[test]
fn replying_to_quotes_formats_empty_single_and_numbered_multi() {
    assert_eq!(replying_to_quotes(&[]), "");

    let first = msg(1, Author::Assistant, "First full text.");
    let second = msg(2, Author::User, "Second user message.");

    let single = replying_to_quotes(&[(first.clone(), excerpt(&first, Some("First")))]);
    assert_eq!(single, replying_to(Some(&first), Some("First")));

    let multi = replying_to_quotes(&[
        (first.clone(), excerpt(&first, Some("  First  "))),
        (second.clone(), excerpt(&second, None)),
    ]);
    assert!(multi.starts_with("(referencing 2 quotes:\n"));
    assert!(multi.contains("\n1. quoting from your message, "));
    assert!(multi.contains(": \u{201c}First\u{201d}\n"));
    assert!(multi.contains("\n2. replying to their own message, "));
    assert!(multi.contains(": \u{201c}Second user message.\u{201d})\n\n"));
}

fn excerpt(quoted: &Message, excerpt: Option<&str>) -> ReplyQuote {
    ReplyQuote {
        target: quoted.id,
        excerpt: excerpt.map(str::to_owned),
        comment: None,
    }
}

fn commented(quoted: &Message, excerpt: Option<&str>, comment: &str) -> ReplyQuote {
    ReplyQuote {
        comment: Some(comment.to_owned()),
        ..self::excerpt(quoted, excerpt)
    }
}

#[test]
fn replying_to_quotes_pairs_each_quote_with_its_own_comment() {
    let first = msg(
        1,
        Author::Assistant,
        "Plan: ship on Friday. Then write the docs.",
    );
    let second = msg(2, Author::Assistant, "Second whole answer.");

    let single = replying_to_quotes(&[(
        first.clone(),
        commented(&first, Some("ship on Friday"), "  why not Thursday?  "),
    )]);
    assert!(single.starts_with("(quoting from your message, "));
    assert!(single.ends_with(": \u{201c}ship on Friday\u{201d}: why not Thursday?)\n\n"));

    let multi = replying_to_quotes(&[
        (
            first.clone(),
            commented(&first, Some("ship on Friday"), "why not Thursday?"),
        ),
        (first.clone(), excerpt(&first, Some("write the docs"))),
        (second.clone(), commented(&second, None, "summarise this")),
    ]);
    assert!(multi.starts_with("(referencing 3 quotes:\n"));
    assert!(multi.contains("\n1. quoting from your message, "));
    assert!(multi.contains(": \u{201c}ship on Friday\u{201d}: why not Thursday?\n2. "));
    assert!(multi.contains(": \u{201c}write the docs\u{201d}\n3. replying to your message, "));
    assert!(multi.ends_with(": \u{201c}Second whole answer.\u{201d}: summarise this)\n\n"));

    let blank = replying_to_quotes(&[(first.clone(), commented(&first, Some("Plan"), "  "))]);
    assert_eq!(blank, replying_to(Some(&first), Some("Plan")));
}

#[test]
fn normalize_quotes_keeps_trimmed_bounded_comments() {
    use opensecond_api::ids::MessageId as ApiMessageId;

    let over = "x".repeat(opensecond_api::talk::QUOTE_COMMENT_MAX + 5);
    let quotes = normalize_quotes(
        None,
        None,
        vec![
            QuoteInput::excerpt(ApiMessageId::new(1), "a").with_comment(" first "),
            QuoteInput::message(ApiMessageId::new(2)),
            QuoteInput {
                comment: Some("   ".to_owned()),
                ..QuoteInput::message(ApiMessageId::new(3))
            },
            QuoteInput {
                comment: Some(over),
                ..QuoteInput::message(ApiMessageId::new(4))
            },
        ],
    );
    assert_eq!(quotes[0].comment.as_deref(), Some("first"));
    assert_eq!(quotes[1].comment, None);
    assert_eq!(quotes[2].comment, None);
    assert_eq!(
        quotes[3].comment.as_ref().map(|c| c.chars().count()),
        Some(opensecond_api::talk::QUOTE_COMMENT_MAX)
    );
    assert!(any_comment(&quotes));
    assert!(!any_comment(&quotes[1..3]));
}

fn picture() -> Attachment {
    Attachment {
        file: StoredFile {
            id: FileId::new(1),
            stored_name: "1.png".to_owned(),
            name: "shot.png".to_owned(),
            kind: FileKind::Image,
            size: 10,
            width: None,
            height: None,
            thumbhash: None,
            created_at: Timestamp::from_second(1_800_000_000).unwrap(),
        },
        path: std::path::PathBuf::from("1.png"),
    }
}

#[test]
fn queued_preview_shows_a_lone_quote_comment_when_the_text_is_blank() {
    let plan = msg(1, Author::Assistant, "Plan: ship on Friday.");
    let quotes = [(
        plan.clone(),
        commented(&plan, Some("ship on Friday"), "  why not\n Thursday?  "),
    )];
    assert_eq!(queued_preview("  \n ", &quotes, &[]), "why not Thursday?");
}

#[test]
fn queued_preview_joins_every_quote_comment_and_skips_blank_ones() {
    let first = msg(
        1,
        Author::Assistant,
        "Plan: ship on Friday. Then write the docs.",
    );
    let second = msg(2, Author::Assistant, "Second whole answer.");
    let quotes = [
        (
            first.clone(),
            commented(&first, Some("ship on Friday"), "why not Thursday?"),
        ),
        (
            first.clone(),
            commented(&first, Some("write the docs"), "   "),
        ),
        (second.clone(), commented(&second, None, "summarise this")),
    ];
    assert_eq!(
        queued_preview("", &quotes, &[picture()]),
        "why not Thursday? \u{b7} summarise this"
    );

    let long = "word ".repeat(60);
    let quotes = [
        (first.clone(), commented(&first, None, &long)),
        (second.clone(), commented(&second, None, &long)),
    ];
    let shown = queued_preview("", &quotes, &[]);
    assert!(shown.ends_with('\u{2026}'));
    assert!(shown.chars().count() <= QUEUED_PREVIEW_LENGTH + 1);
}

#[test]
fn queued_preview_falls_back_to_what_is_quoted_then_to_the_files() {
    let first = msg(1, Author::Assistant, "Plan: ship on Friday.");
    let second = msg(2, Author::User, "  Whole\nmessage  ");
    let quotes = [
        (first.clone(), excerpt(&first, Some("ship on Friday"))),
        (second.clone(), excerpt(&second, None)),
    ];
    assert_eq!(
        queued_preview("", &quotes, &[picture()]),
        "\u{201c}ship on Friday\u{201d} \u{201c}Whole message\u{201d}"
    );

    let silent = msg(3, Author::Assistant, "  ");
    let quotes = [(silent.clone(), excerpt(&silent, None))];
    assert_eq!(queued_preview("", &quotes, &[picture()]), "Sent a picture");
    assert_eq!(
        queued_preview("", &[], &[picture(), picture()]),
        "Sent 2 files"
    );
}

#[test]
fn queued_preview_keeps_the_message_text_when_there_is_some() {
    let plan = msg(1, Author::Assistant, "Plan: ship on Friday.");
    let quotes = [(
        plan.clone(),
        commented(&plan, Some("ship on Friday"), "why not Thursday?"),
    )];
    assert_eq!(
        queued_preview(" Also\n check the docs ", &quotes, &[picture()]),
        "Also check the docs"
    );
}
