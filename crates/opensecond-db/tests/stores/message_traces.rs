//! `message_traces` and room-scoped waiting turns against a real SQLite database.

use opensecond_core::message::{Author, NewMessage};
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{StoredTrace, TurnMark};

use crate::common::{at, database};

#[tokio::test]
async fn a_trace_is_stored_updated_and_batch_summarized() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let traces = db.message_traces();

    let first = messages
        .append_attributed(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::Assistant,
                text: "First".to_owned(),
                reply_to: None,
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    let second = messages
        .append_attributed(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::Assistant,
                text: "Second".to_owned(),
                reply_to: None,
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(2),
        )
        .await
        .unwrap();

    assert_eq!(traces.get(first.id).await.unwrap(), None);
    assert!(traces.summaries_of(&[]).await.unwrap().is_empty());

    let stored = StoredTrace {
        message: first.id,
        summary: r#"{"steps":2,"files":1,"added":3,"removed":1,"commands":1}"#.to_owned(),
        steps: r#"[{"id":"call-1","kind":"tool","label":"Reading main.rs","status":"done"}]"#
            .to_owned(),
        cut: false,
        session: None,
    };
    traces.set(stored.clone()).await.unwrap();
    assert_eq!(traces.get(first.id).await.unwrap(), Some(stored));

    // Upsert replaces summary, steps, cut, and session.
    let updated = StoredTrace {
        message: first.id,
        summary: r#"{"steps":4,"files":1,"added":5,"removed":2,"commands":1}"#.to_owned(),
        steps: r#"[{"id":"call-1","kind":"tool","label":"Editing main.rs","status":"done"}]"#
            .to_owned(),
        cut: true,
        session: Some("r-1a2b3c4d".to_owned()),
    };
    traces.set(updated.clone()).await.unwrap();
    assert_eq!(traces.get(first.id).await.unwrap(), Some(updated));

    // Batch summaries only include messages that have traces.
    let summaries = traces.summaries_of(&[first.id, second.id]).await.unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(
        summaries.get(&first.id).map(String::as_str),
        Some(r#"{"steps":4,"files":1,"added":5,"removed":2,"commands":1}"#)
    );

    // Foreign key enforces that the message exists.
    assert!(
        traces
            .set(StoredTrace {
                message: MessageId::new(9999),
                summary: "{}".to_owned(),
                steps: "[]".to_owned(),
                cut: false,
                session: None,
            })
            .await
            .is_err()
    );
}

#[tokio::test]
async fn marked_in_room_lists_only_that_rooms_waiting_messages_in_order() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let messages = db.messages();

    let other = rooms.create("api", at(0)).await.unwrap();
    let m1 = messages
        .append(
            NewMessage {
                room: other.id,
                author: Author::User,
                text: "First".to_owned(),
                reply_to: None,
            },
            at(1),
        )
        .await
        .unwrap();
    let m2 = messages
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Main".to_owned(),
                reply_to: None,
            },
            at(2),
        )
        .await
        .unwrap();
    let m3 = messages
        .append(
            NewMessage {
                room: other.id,
                author: Author::User,
                text: "Second".to_owned(),
                reply_to: None,
            },
            at(3),
        )
        .await
        .unwrap();

    messages
        .mark_turns(&[m1.id, m2.id, m3.id], Some(TurnMark::Waiting))
        .await
        .unwrap();
    assert!(
        messages
            .has_marked_in_room(other.id, TurnMark::Waiting)
            .await
            .unwrap()
    );
    let waiting = messages
        .marked_in_room(other.id, TurnMark::Waiting)
        .await
        .unwrap();
    let ids: Vec<MessageId> = waiting.into_iter().map(|m| m.id).collect();
    assert_eq!(ids, [m1.id, m3.id]);

    messages.mark_turns(&[m1.id, m3.id], None).await.unwrap();
    assert!(
        !messages
            .has_marked_in_room(other.id, TurnMark::Waiting)
            .await
            .unwrap()
    );
    assert!(
        messages
            .has_marked_in_room(RoomId::MAIN, TurnMark::Waiting)
            .await
            .unwrap()
    );
}
