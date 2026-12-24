//! `POST /api/talk` and `POST /api/seen`.

use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::state::State;
use opensecond_api::talk::TalkReply;
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn what_is_said_is_in_the_chat_and_the_reply_comes_after() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.assistant.answers(&["Thinking"], Some("Hello back."));
    let said = app
        .call(
            Call::post("/api/talk")
                .token(&session)
                .json(&json!({ "text": "Hello", "room": 1 })),
        )
        .await;
    assert_eq!(said.status, 200);
    let reply: TalkReply = said.read_as();
    assert!(reply.ok);
    assert!(reply.started);
    assert!(
        reply.id.is_some(),
        "regular room /api/talk returns committed message id"
    );
    assert!(reply.queued.is_none());
    assert!(reply.client_id.is_none());
    app.settle().await;

    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let chat: Vec<(bool, &str)> = state
        .chat
        .iter()
        .map(|m| (m.mine, m.text.as_str()))
        .collect();
    assert_eq!(chat, [(true, "Hello"), (false, "Hello back.")]);
    assert!(state.unread, "the reply is new");
    assert_eq!(state.rooms[0].last.as_deref(), Some("Hello back."));
    assert!(!state.rooms[0].last_mine);

    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].said.text, "Hello");
    assert_eq!(turns[0].history.len(), 1);
}

#[tokio::test]
async fn a_failed_turn_leaves_a_note_in_the_chat() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.assistant.fails();
    app.call(
        Call::post("/api/talk")
            .token(&session)
            .json(&json!({ "text": "Hello" })),
    )
    .await;
    app.settle().await;
    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let note = state.chat.last().unwrap();
    assert!(note.event && !note.mine);
    assert!(
        !note.text.contains("scripted"),
        "the cause stays in the log"
    );
}

#[tokio::test]
async fn a_reply_to_a_message_that_does_not_exist_is_a_plain_message() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let said = app
        .call(
            Call::post("/api/talk")
                .token(&session)
                .json(&json!({ "text": "Hello", "replyTo": 99 })),
        )
        .await;
    assert_eq!(said.status, 200);
    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    assert!(state.chat[0].reply.is_none());
}

#[tokio::test]
pub(crate) async fn a_body_the_route_refuses_is_400_with_the_reason() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    for body in [
        json!({ "text": "   " }),
        json!({ "text": "Hello", "room": 0 }),
        json!({ "text": 42 }),
    ] {
        let refused = app
            .call(Call::post("/api/talk").token(&session).json(&body))
            .await;
        assert_eq!(refused.status, 400, "{body}");
        let error: ErrorBody = refused.read_as();
        assert_ne!(error.error, "");
    }
    let not_json = app
        .call(Call::post("/api/talk").token(&session).raw("{text"))
        .await;
    assert_eq!(not_json.status, 400);
}

#[tokio::test]
pub(crate) async fn talking_needs_a_session() {
    let app = TestApp::new().await;
    let refused = app
        .call(Call::post("/api/talk").json(&json!({ "text": "Hello" })))
        .await;
    assert_eq!(refused.status, 401);
    assert_eq!(
        refused.read_as::<ErrorBody>(),
        ErrorBody::sign_in_required()
    );
    let seen = app
        .call(Call::post("/api/seen").json(&json!({ "room": 1 })))
        .await;
    assert_eq!(seen.status, 401);
}

#[tokio::test]
pub(crate) async fn seeing_a_room_clears_its_unread() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.assistant.answers(&[], Some("Hello back."));
    app.call(
        Call::post("/api/talk")
            .token(&session)
            .json(&json!({ "text": "Hello" })),
    )
    .await;
    app.settle().await;
    app.advance_minutes(1);

    let seen = app
        .call(
            Call::post("/api/seen")
                .token(&session)
                .json(&json!({ "room": 1 })),
        )
        .await;
    assert_eq!(seen.status, 200);
    assert_eq!(seen.read_as::<OkReply>(), OkReply::OK);
    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    assert!(!state.unread);
    assert_eq!(state.rooms[0].unread, 0);

    // An empty body is `{}`: Main.
    let empty = app.call(Call::post("/api/seen").token(&session)).await;
    assert_eq!(empty.status, 200);
    let unknown = app
        .call(
            Call::post("/api/seen")
                .token(&session)
                .json(&json!({ "room": 77 })),
        )
        .await;
    assert_eq!(unknown.status, 200, "an unknown room is Main");
}

#[tokio::test]
pub(crate) async fn a_body_over_the_limit_is_413() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let huge = json!({ "text": "x".repeat(3 * 1024 * 1024) }).to_string();
    for path in ["/api/talk", "/api/seen"] {
        let answer = app.call(Call::post(path).token(&session).raw(&huge)).await;
        assert_eq!(answer.status, 413, "{path}");
        assert_eq!(
            answer.read_as::<ErrorBody>(),
            ErrorBody::new("The request is too large.")
        );
    }
}

#[tokio::test]
pub(crate) async fn seeing_a_room_that_is_not_a_positive_number_is_400() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    for body in [json!({ "room": 0 }), json!({ "room": "two" })] {
        let refused = app
            .call(Call::post("/api/seen").token(&session).json(&body))
            .await;
        assert_eq!(refused.status, 400, "{body}");
    }
}

#[tokio::test]
pub(crate) async fn talk_with_reply_quote_persists_excerpt_prompts_assistant_and_validates() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.assistant.answers(
        &[],
        Some("Opening paragraph that does not match.\nTarget sentence we will highlight."),
    );
    app.call(
        Call::post("/api/talk")
            .token(&session)
            .json(&json!({ "text": "Start", "room": 1 })),
    )
    .await;
    app.settle().await;

    let state_before: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let parent_id = state_before.chat.last().unwrap().id;

    // Over 1,000 characters is rejected with 400.
    let too_long = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Question",
            "room": 1,
            "replyTo": parent_id,
            "replyQuote": "x".repeat(opensecond_api::talk::REPLY_QUOTE_MAX + 1),
        })))
        .await;
    assert_eq!(too_long.status, 400);

    // Reply quoting a non-existent message drops both replyTo and replyQuote.
    let missing_parent = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Orphan quote",
            "room": 1,
            "replyTo": 99_999,
            "replyQuote": "selected clause",
        })))
        .await;
    assert_eq!(missing_parent.status, 200);
    app.settle().await;

    // Reply quoting an exact excerpt from the assistant's message.
    app.assistant.answers(&[], Some("Acknowledged excerpt."));
    let quoted_call = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Follow up on this part",
            "room": 1,
            "replyTo": parent_id,
            "replyQuote": "  Target sentence we will highlight.  ",
        })))
        .await;
    assert_eq!(quoted_call.status, 200);
    app.settle().await;

    let state_after: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let orphan = state_after
        .chat
        .iter()
        .find(|m| m.text == "Orphan quote")
        .unwrap();
    assert!(orphan.reply.is_none());

    let follow_up = state_after
        .chat
        .iter()
        .find(|m| m.text == "Follow up on this part")
        .unwrap();
    let quote = follow_up.reply.as_ref().unwrap();
    assert_eq!(quote.id, parent_id);
    assert!(!quote.mine);
    assert_eq!(quote.text, "Target sentence we will highlight.");
    assert!(quote.quoted);
    assert_eq!(follow_up.quotes, vec![quote.clone()]);

    let turns = app.assistant.turns();
    let prompt_turn = turns
        .iter()
        .find(|t| t.said.text == "Follow up on this part")
        .unwrap();
    assert!(prompt_turn.prompt.contains("(quoting from your message,"));
    assert!(
        prompt_turn
            .prompt
            .contains(": \u{201c}Target sentence we will highlight.\u{201d})")
    );
}

#[tokio::test]
pub(crate) async fn talk_with_multiple_quotes_validates_bounds() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.call(
        Call::post("/api/talk")
            .token(&session)
            .json(&json!({ "text": "Seed message", "room": 1 })),
    )
    .await;
    app.settle().await;

    let state_before: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let msg_id = state_before.chat[0].id;

    // 9 quotes (> MAX_REPLY_QUOTES = 8) is rejected with 400.
    let too_many_quotes: Vec<_> = (0..=opensecond_api::talk::MAX_REPLY_QUOTES)
        .map(|i| json!({ "messageId": msg_id, "excerpt": format!("item {i}") }))
        .collect();
    let rejected_count = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Too many quotes",
            "room": 1,
            "quotes": too_many_quotes,
        })))
        .await;
    assert_eq!(rejected_count.status, 400);

    // Excerpt exceeding REPLY_QUOTE_MAX inside `quotes` is rejected with 400.
    let rejected_len = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Too long excerpt",
            "room": 1,
            "quotes": [{ "messageId": msg_id, "excerpt": "z".repeat(opensecond_api::talk::REPLY_QUOTE_MAX + 1) }],
        })))
        .await;
    assert_eq!(rejected_len.status, 400);

    // Non-positive message id inside `quotes` is rejected with 400.
    let rejected_id = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Invalid target",
            "room": 1,
            "quotes": [{ "messageId": 0, "excerpt": "bad" }],
        })))
        .await;
    assert_eq!(rejected_id.status, 400);
}

#[tokio::test]
pub(crate) async fn talk_with_multiple_quotes_persists_and_prompts_assistant() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.assistant.answers(
        &[],
        Some("First assistant clause. Second assistant clause."),
    );
    app.call(
        Call::post("/api/talk")
            .token(&session)
            .json(&json!({ "text": "Opening user prompt", "room": 1 })),
    )
    .await;
    app.settle().await;

    let state_before: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let user_msg_id = state_before.chat[0].id;
    let assistant_msg_id = state_before.chat[1].id;

    // Non-existent message id before valid quotes is dropped; first valid populates legacy `reply`.
    app.assistant.answers(&[], Some("Addressed all quotes."));
    let multi_call = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Synthesize these",
            "room": 1,
            "quotes": [
                { "messageId": 99_999, "excerpt": "ghost excerpt" },
                { "messageId": assistant_msg_id, "excerpt": "  First assistant clause.  " },
                { "messageId": assistant_msg_id, "excerpt": "Second assistant clause." },
                { "messageId": user_msg_id }
            ]
        })))
        .await;
    assert_eq!(multi_call.status, 200);
    app.settle().await;

    let state_after: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let synthesis = state_after
        .chat
        .iter()
        .find(|m| m.text == "Synthesize these")
        .unwrap();
    assert_eq!(synthesis.quotes.len(), 3);
    assert_eq!(synthesis.quotes[0].id, assistant_msg_id);
    assert!(!synthesis.quotes[0].mine);
    assert_eq!(synthesis.quotes[0].text, "First assistant clause.");
    assert!(synthesis.quotes[0].quoted);
    assert_eq!(synthesis.quotes[1].id, assistant_msg_id);
    assert_eq!(synthesis.quotes[1].text, "Second assistant clause.");
    assert!(synthesis.quotes[1].quoted);
    assert_eq!(synthesis.quotes[2].id, user_msg_id);
    assert!(synthesis.quotes[2].mine);
    assert_eq!(synthesis.quotes[2].text, "Opening user prompt");
    assert!(!synthesis.quotes[2].quoted);
    assert_eq!(synthesis.reply.as_ref(), Some(&synthesis.quotes[0]));

    let turns = app.assistant.turns();
    let prompt_turn = turns
        .iter()
        .find(|t| t.said.text == "Synthesize these")
        .unwrap();
    assert!(prompt_turn.prompt.contains("(referencing 3 quotes:"));
    assert!(prompt_turn.prompt.contains("1. quoting from your message,"));
    assert!(
        prompt_turn
            .prompt
            .contains(": \u{201c}First assistant clause.\u{201d}")
    );
    assert!(prompt_turn.prompt.contains("2. quoting from your message,"));
    assert!(
        prompt_turn
            .prompt
            .contains(": \u{201c}Second assistant clause.\u{201d}")
    );
    assert!(
        prompt_turn
            .prompt
            .contains("3. replying to their own message,")
    );
    assert!(
        prompt_turn
            .prompt
            .contains(": \u{201c}Opening user prompt\u{201d})")
    );
}

#[tokio::test]
pub(crate) async fn talk_pairs_each_quote_with_its_comment() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.assistant
        .answers(&[], Some("Ship on Friday. Then write the docs."));
    app.call(
        Call::post("/api/talk")
            .token(&session)
            .json(&json!({ "text": "Plan the week", "room": 1 })),
    )
    .await;
    app.settle().await;

    let state_before: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let answer_id = state_before.chat[1].id;

    // Comments alone are something to say: the text may be blank.
    app.assistant.answers(&[], Some("Moved it."));
    let call = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "",
            "room": 1,
            "quotes": [
                { "messageId": answer_id, "excerpt": "Ship on Friday.", "comment": "  why not Thursday?  " },
                { "messageId": answer_id, "excerpt": "Then write the docs." }
            ]
        })))
        .await;
    assert_eq!(call.status, 200);
    app.settle().await;

    let state_after: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let reply = state_after
        .chat
        .iter()
        .find(|m| m.mine && m.quotes.len() == 2)
        .unwrap();
    assert_eq!(reply.text, "");
    assert_eq!(reply.quotes[0].text, "Ship on Friday.");
    assert_eq!(
        reply.quotes[0].comment.as_deref(),
        Some("why not Thursday?")
    );
    assert_eq!(reply.quotes[1].text, "Then write the docs.");
    assert_eq!(reply.quotes[1].comment, None);

    let turns = app.assistant.turns();
    let prompt = &turns.last().unwrap().prompt;
    assert!(prompt.starts_with("(referencing 2 quotes:\n1. quoting from your message, "));
    assert!(prompt.contains(": \u{201c}Ship on Friday.\u{201d}: why not Thursday?\n2. "));
    assert!(prompt.contains(": \u{201c}Then write the docs.\u{201d})"));

    // Bare quotes with blank text still have nothing to say.
    let blank = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": " ",
            "room": 1,
            "quotes": [{ "messageId": answer_id, "excerpt": "Ship on Friday.", "comment": "  " }]
        })))
        .await;
    assert_eq!(blank.status, 400);
}
