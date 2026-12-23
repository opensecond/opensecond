//! `message_blocks` against a real SQLite database: ordered by `position`, replaced via `set`,
//! appended via `append`, and cascaded when a message is deleted.

use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_db::NewMessageBlock;

use crate::common::{at, database};

fn block(kind: &str, payload_json: &str) -> NewMessageBlock {
    NewMessageBlock {
        kind: kind.to_owned(),
        payload_json: payload_json.to_owned(),
    }
}

#[tokio::test]
async fn message_blocks_persist_ordered_replace_and_append() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let blocks = db.message_blocks();

    let first = messages
        .append_attributed(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::Assistant,
                text: "Welcome".to_owned(),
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
                text: "Next".to_owned(),
                reply_to: None,
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(2),
        )
        .await
        .unwrap();

    assert!(blocks.of_messages(&[]).await.unwrap().is_empty());

    blocks
        .set(
            first.id,
            &[
                block("first_steps", r#"{"doneCount":0}"#),
                block("connect_apps", r#"{"connectedCount":0}"#),
            ],
            at(3),
        )
        .await
        .unwrap();
    blocks
        .append(
            first.id,
            &[block("how_tasks_work", r#"{"pillars":[]}"#)],
            at(4),
        )
        .await
        .unwrap();
    blocks
        .set(
            second.id,
            &[block("memory_intro", r#"{"factsCount":1}"#)],
            at(5),
        )
        .await
        .unwrap();
    // `set` replaces existing blocks on the message in place from position 0.
    blocks
        .set(
            second.id,
            &[block("agents_intro", r#"{"customAgentsCount":0}"#)],
            at(6),
        )
        .await
        .unwrap();

    let found = blocks.of_messages(&[first.id, second.id]).await.unwrap();
    assert_eq!(found[&first.id].len(), 3);
    assert_eq!(
        found[&first.id]
            .iter()
            .map(|b| (b.position, b.kind.as_str()))
            .collect::<Vec<_>>(),
        [
            (0, "first_steps"),
            (1, "connect_apps"),
            (2, "how_tasks_work")
        ]
    );
    assert_eq!(found[&second.id].len(), 1);
    assert_eq!(found[&second.id][0].position, 0);
    assert_eq!(found[&second.id][0].kind, "agents_intro");
}

#[tokio::test]
async fn deleting_a_message_cascades_to_message_blocks() {
    let (dir, db) = database().await;
    let first = db
        .messages()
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
    let second = db
        .messages()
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

    db.message_blocks()
        .set(first.id, &[block("first_steps", "{}")], at(3))
        .await
        .unwrap();
    db.message_blocks()
        .set(second.id, &[block("agents_intro", "{}")], at(4))
        .await
        .unwrap();

    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    sea_orm::ConnectionTrait::execute_unprepared(
        &conn,
        &format!(
            "PRAGMA foreign_keys = ON; DELETE FROM messages WHERE id = {};",
            first.id.get()
        ),
    )
    .await
    .unwrap();
    conn.close().await.unwrap();

    let remaining = db
        .message_blocks()
        .of_messages(&[first.id, second.id])
        .await
        .unwrap();
    assert!(!remaining.contains_key(&first.id));
    assert_eq!(remaining[&second.id].len(), 1);
}
