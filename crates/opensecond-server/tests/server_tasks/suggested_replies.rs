//! `suggest_replies`: one-tap answers ride on the reply of their turn, in the state's `chat` and
//! in `GET /api/history`; nothing is made and nothing asks the person; a silent turn carries
//! none; the person's next message drops them.

use opensecond_api::chat::{ChatPage, SuggestedReply};
use opensecond_api::paths;
use opensecond_core::RoomId;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, text};

#[tokio::test]
pub(crate) async fn suggested_replies_ride_on_the_reply_until_the_person_writes() {
    let app = TestApp::new().await;

    // Five are too many, and a label past 40 characters too long.
    for options in [
        json!([{ "label": "a" }, { "label": "b" }, { "label": "c" }, { "label": "d" }, { "label": "e" }]),
        json!([{ "label": "x".repeat(41) }]),
        json!([]),
    ] {
        let refused = app
            .call_tool("suggest_replies", json!({ "options": options }))
            .await;
        assert_eq!(refused.is_error, Some(true), "{}", text(&refused));
    }
    // A second call replaces the first.
    for options in [
        json!([{ "label": "Maybe" }]),
        json!([
            { "label": "Yes" },
            { "label": "No", "message": "No, leave it as it is" },
        ]),
    ] {
        let said = app
            .call_tool("suggest_replies", json!({ "options": options }))
            .await;
        assert_ne!(said.is_error, Some(true), "{}", text(&said));
    }

    app.assistant.answers(&[], Some("Ship the fix today?"));
    app.state
        .talk()
        .talk(RoomId::MAIN, "The fix is ready.".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;

    let want = [
        SuggestedReply {
            label: "Yes".to_owned(),
            message: None,
        },
        SuggestedReply {
            label: "No".to_owned(),
            message: Some("No, leave it as it is".to_owned()),
        },
    ];
    let session = app.sign_in().await;
    let state: Value = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let last = state["chat"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["text"], "Ship the fix today?");
    assert_eq!(
        last["suggestedReplies"],
        json!([{ "label": "Yes" }, { "label": "No", "message": "No, leave it as it is" }])
    );
    let history: ChatPage = app
        .call(Call::get(paths::HISTORY).query("room=1").token(&session))
        .await
        .read_as();
    let reply = history.chat.last().unwrap();
    assert_eq!(reply.suggested_replies, want);
    assert!(
        history
            .chat
            .iter()
            .filter(|m| m.mine)
            .all(|m| m.suggested_replies.is_empty())
    );

    // A silent turn's offer goes nowhere, and the person's message drops the old ones.
    let offered = app
        .call_tool(
            "suggest_replies",
            json!({ "options": [{ "label": "Ignored" }] }),
        )
        .await;
    assert_ne!(offered.is_error, Some(true));
    app.assistant.answers(&[], Some("NO_REPLY"));
    app.state
        .talk()
        .talk(RoomId::MAIN, "Yes".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let history: ChatPage = app
        .call(Call::get(paths::HISTORY).query("room=1").token(&session))
        .await
        .read_as();
    assert!(
        history.chat.iter().all(|m| m.suggested_replies.is_empty()),
        "no chips left anywhere"
    );
}
