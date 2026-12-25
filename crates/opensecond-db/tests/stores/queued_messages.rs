//! `queued_messages` against a real SQLite database: a held message stays out of the chat until
//! it is promoted, which writes it after what came before it, with its quotes and files, and
//! drops it from the queue in the same step.

use opensecond_core::RoomId;
use opensecond_core::message::{Author, HistoryQuery, NewMessage, ReplyQuote};
use opensecond_core::upload::{FileKind, NewFile};
use opensecond_db::TurnMark;

use crate::common::{at, database};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies full queued-message promotion lifecycle with quote and file metadata"
)]
async fn a_held_message_reaches_the_chat_only_when_promoted_after_the_reply_before_it() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let held = db.queued_messages();
    let first = messages
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Plan the launch".to_owned(),
                reply_to: None,
            },
            at(1),
        )
        .await
        .unwrap();
    let file = db
        .files()
        .add(
            NewFile {
                stored_name: "1-notes.png".to_owned(),
                name: "notes.png".to_owned(),
                kind: FileKind::Image,
                size: 9,
                width: None,
                height: None,
                thumbhash: None,
            },
            at(1),
        )
        .await
        .unwrap();
    let quote = ReplyQuote {
        target: first.id,
        excerpt: Some("the launch".to_owned()),
        comment: Some("which week?".to_owned()),
    };
    let waiting = held
        .hold(
            RoomId::MAIN,
            "short".to_owned(),
            std::slice::from_ref(&quote),
            &[file.id],
            at(2),
        )
        .await
        .unwrap();
    let chat = |db: &opensecond_db::Database| {
        let messages = db.messages();
        async move {
            messages
                .page(RoomId::MAIN, HistoryQuery::default())
                .await
                .unwrap()
                .into_iter()
                .map(|m| m.text)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(chat(&db).await, ["Plan the launch"], "held out of the chat");

    let long = "Also check every step. ".repeat(20);
    let edited = held.edit(waiting.id, long.clone()).await.unwrap().unwrap();
    assert_eq!(edited.text, long);
    assert_eq!(edited.quotes, std::slice::from_ref(&quote));
    assert_eq!(edited.files, [file.id]);

    let reply_msg = NewMessage {
        room: RoomId::MAIN,
        author: Author::Assistant,
        text: "Done.".to_owned(),
        reply_to: None,
    };
    let main = opensecond_core::agents::AgentId::MAIN;
    let reply = messages
        .append_attributed(reply_msg, Some(&main), 0, None, at(3))
        .await
        .unwrap();
    let said = held
        .promote(waiting.id, at(4), Some(TurnMark::Waiting))
        .await
        .unwrap()
        .unwrap();
    assert!(said.id > reply.id, "after the reply it waited for");
    assert_eq!(said.text, long);
    assert_eq!(said.reply_to, Some(first.id));
    assert_eq!(chat(&db).await, ["Plan the launch", "Done.", long.as_str()]);
    assert_eq!(
        messages.quotes(&[said.id]).await.unwrap()[&said.id],
        [quote]
    );
    assert_eq!(
        db.files().of_messages(&[said.id]).await.unwrap()[&said.id][0].id,
        file.id
    );
    assert_eq!(
        messages.turn_marks(&[said.id]).await.unwrap()[&said.id],
        TurnMark::Waiting
    );
    assert_eq!(held.all().await.unwrap(), []);
    assert_eq!(held.promote(waiting.id, at(5), None).await.unwrap(), None);
    assert_eq!(
        held.edit(waiting.id, "late".to_owned()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn a_removed_held_message_leaves_nothing_behind() {
    let (_dir, db) = database().await;
    let held = db.queued_messages();
    let one = held
        .hold(RoomId::MAIN, "one".to_owned(), &[], &[], at(1))
        .await
        .unwrap();
    let two = held
        .hold(RoomId::MAIN, "two".to_owned(), &[], &[], at(2))
        .await
        .unwrap();
    assert!(held.remove(one.id).await.unwrap());
    assert!(!held.remove(one.id).await.unwrap());
    let left: Vec<String> = held
        .all()
        .await
        .unwrap()
        .into_iter()
        .map(|h| h.text)
        .collect();
    assert_eq!(left, ["two"]);
    assert_eq!(held.get(two.id).await.unwrap().unwrap().text, "two");
    assert_eq!(
        db.messages()
            .page(RoomId::MAIN, HistoryQuery::default())
            .await
            .unwrap(),
        []
    );
}
