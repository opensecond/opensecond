//! `message_suggested_replies` against a real SQLite database: kept per answer, replaced in
//! place, and dropped room by room when the person writes again.

use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage};

use crate::common::{at, database};

#[tokio::test]
async fn suggested_replies_are_kept_per_answer_and_dropped_by_room() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let replies = db.suggested_replies();
    let other = db.rooms().create("Project", at(0)).await.unwrap();
    let answer = |room: RoomId, text: &str| NewMessage {
        room,
        author: Author::Assistant,
        text: text.to_owned(),
        reply_to: None,
    };
    let first = messages
        .append_attributed(
            answer(RoomId::MAIN, "one?"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    let second = messages
        .append_attributed(
            answer(RoomId::MAIN, "two?"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(2),
        )
        .await
        .unwrap();
    let elsewhere = messages
        .append_attributed(
            answer(other.id, "three?"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(3),
        )
        .await
        .unwrap();

    assert!(replies.of_messages(&[]).await.unwrap().is_empty());
    replies.set(first.id, "[1]".to_owned()).await.unwrap();
    replies.set(second.id, "[2]".to_owned()).await.unwrap();
    replies.set(second.id, "[22]".to_owned()).await.unwrap();
    replies.set(elsewhere.id, "[3]".to_owned()).await.unwrap();

    let found = replies
        .of_messages(&[first.id, second.id, elsewhere.id])
        .await
        .unwrap();
    assert_eq!(found[&first.id], "[1]");
    assert_eq!(found[&second.id], "[22]");
    assert_eq!(found[&elsewhere.id], "[3]");

    assert_eq!(replies.clear_room(RoomId::MAIN).await.unwrap(), 2);
    let left = replies
        .of_messages(&[first.id, second.id, elsewhere.id])
        .await
        .unwrap();
    assert_eq!(left.keys().copied().collect::<Vec<_>>(), [elsewhere.id]);
    assert_eq!(replies.clear_room(RoomId::MAIN).await.unwrap(), 0);
}
