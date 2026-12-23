//! `message_proposals` against a real SQLite database: kept per answer in order, read back by
//! id, rewritten in place, and gone with their answer's room.

use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage};

use crate::common::{at, database};

#[tokio::test]
async fn proposals_are_kept_per_answer_in_order_and_rewritten_in_place() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let proposals = db.message_proposals();
    let answer = |text: &str| NewMessage {
        room: RoomId::MAIN,
        author: Author::Assistant,
        text: text.to_owned(),
        reply_to: None,
    };
    let first = messages
        .append_attributed(
            answer("one"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    let second = messages
        .append_attributed(
            answer("two"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(2),
        )
        .await
        .unwrap();

    assert!(proposals.of_messages(&[]).await.unwrap().is_empty());
    let a = proposals
        .add(first.id, "{\"a\":1}".to_owned())
        .await
        .unwrap();
    let b = proposals
        .add(first.id, "{\"b\":2}".to_owned())
        .await
        .unwrap();
    let c = proposals
        .add(second.id, "{\"c\":3}".to_owned())
        .await
        .unwrap();
    assert!(a < b && b < c);

    let found = proposals.of_messages(&[first.id, second.id]).await.unwrap();
    let ids: Vec<i64> = found[&first.id].iter().map(|p| p.id).collect();
    assert_eq!(ids, [a, b]);
    assert_eq!(found[&second.id][0].body, "{\"c\":3}");

    assert!(proposals.set(b, "{\"b\":9}".to_owned()).await.unwrap());
    let kept = proposals.get(b).await.unwrap().unwrap();
    assert_eq!(kept.message, first.id);
    assert_eq!(kept.body, "{\"b\":9}");
    assert!(!proposals.set(9_999, "{}".to_owned()).await.unwrap());
    assert_eq!(proposals.get(9_999).await.unwrap(), None);
}
