//! Pinned messages store and snapshot integration tests against SQLite.

use opensecond_core::RoomId;
use opensecond_core::message::{Author, HistoryQuery, NewMessage, PAGE_SIZE};
use opensecond_core::upload::{FileKind, NewFile};
use opensecond_db::PinError;

use crate::common::{at, database, reopen};

fn user_msg(room: RoomId, text: &str) -> NewMessage {
    NewMessage {
        room,
        author: Author::User,
        text: text.to_owned(),
        reply_to: None,
    }
}

fn assistant_msg(room: RoomId, text: &str) -> NewMessage {
    NewMessage {
        room,
        author: Author::Assistant,
        text: text.to_owned(),
        reply_to: None,
    }
}

fn event_msg(room: RoomId, text: &str) -> NewMessage {
    NewMessage {
        room,
        author: Author::Event,
        text: text.to_owned(),
        reply_to: None,
    }
}

#[tokio::test]
async fn pins_and_unpins_user_and_assistant_messages_idempotently() {
    let (dir, db) = database().await;
    let first = db
        .messages()
        .append(user_msg(RoomId::MAIN, "First message"), at(1))
        .await
        .unwrap();
    let second = db
        .messages()
        .append_attributed(
            assistant_msg(RoomId::MAIN, "Assistant answer"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(2),
        )
        .await
        .unwrap();

    let pins = db.pinned_messages();
    assert_eq!(pins.pin(first.id, at(10)).await.unwrap(), RoomId::MAIN);
    assert_eq!(pins.pin(second.id, at(20)).await.unwrap(), RoomId::MAIN);

    // Re-pinning preserves original pinned_at and order.
    assert_eq!(pins.pin(first.id, at(30)).await.unwrap(), RoomId::MAIN);

    let (listed, _files) = reopen(&dir)
        .await
        .pinned_messages()
        .list_for_room(RoomId::MAIN)
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].message.id, second.id);
    assert_eq!(listed[0].pinned_at, at(20));
    assert_eq!(listed[1].message.id, first.id);
    assert_eq!(
        listed[1].pinned_at,
        at(10),
        "idempotent pin keeps timestamp"
    );

    let ids = db
        .pinned_messages()
        .pinned_ids_in(&[first.id, second.id, opensecond_core::MessageId::new(999)])
        .await
        .unwrap();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&first.id) && ids.contains(&second.id));
    assert_eq!(
        db.pinned_messages().pinned_ids_in(&[]).await.unwrap(),
        std::collections::BTreeSet::new()
    );

    assert_eq!(
        db.pinned_messages().unpin(first.id).await.unwrap(),
        RoomId::MAIN
    );
    // Unpinning again is idempotent.
    assert_eq!(
        db.pinned_messages().unpin(first.id).await.unwrap(),
        RoomId::MAIN
    );

    let (remaining, _) = db
        .pinned_messages()
        .list_for_room(RoomId::MAIN)
        .await
        .unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].message.id, second.id);
}

#[tokio::test]
async fn rejects_missing_and_event_messages_and_isolates_rooms() {
    let (_dir, db) = database().await;
    let missing = opensecond_core::MessageId::new(999_999);
    assert!(matches!(
        db.pinned_messages().pin(missing, at(1)).await,
        Err(PinError::NotFound)
    ));
    assert!(matches!(
        db.pinned_messages().unpin(missing).await,
        Err(PinError::NotFound)
    ));

    let event = db
        .messages()
        .append(event_msg(RoomId::MAIN, "[deploy] complete"), at(2))
        .await
        .unwrap();
    assert!(matches!(
        db.pinned_messages().pin(event.id, at(3)).await,
        Err(PinError::EventNotPinnable)
    ));
    assert!(matches!(
        db.pinned_messages().unpin(event.id).await,
        Err(PinError::EventNotPinnable)
    ));

    let other = db.rooms().create("Project", at(4)).await.unwrap();
    let main_msg = db
        .messages()
        .append(user_msg(RoomId::MAIN, "In main"), at(5))
        .await
        .unwrap();
    let other_msg = db
        .messages()
        .append(user_msg(other.id, "In project"), at(6))
        .await
        .unwrap();

    db.pinned_messages().pin(main_msg.id, at(7)).await.unwrap();
    assert_eq!(
        db.pinned_messages().pin(other_msg.id, at(8)).await.unwrap(),
        other.id
    );

    let (main_pins, _) = db
        .pinned_messages()
        .list_for_room(RoomId::MAIN)
        .await
        .unwrap();
    let (other_pins, _) = db.pinned_messages().list_for_room(other.id).await.unwrap();
    assert_eq!(main_pins.len(), 1);
    assert_eq!(main_pins[0].message.id, main_msg.id);
    assert_eq!(other_pins.len(), 1);
    assert_eq!(other_pins[0].message.id, other_msg.id);
}

#[tokio::test]
async fn snapshot_keeps_older_pinned_messages_with_files_beyond_newest_page() {
    let (_dir, db) = database().await;
    let attachment = db
        .files()
        .add(
            NewFile {
                stored_name: "pinned-spec.png".to_owned(),
                name: "spec.png".to_owned(),
                kind: FileKind::Image,
                size: 128,
                width: None,
                height: None,
                thumbhash: None,
            },
            at(0),
        )
        .await
        .unwrap();

    let old_pinned = db
        .messages()
        .append_with_files(
            user_msg(RoomId::MAIN, "Release architecture snapshot"),
            &[attachment.id],
            at(1),
        )
        .await
        .unwrap();

    for offset in 2..=(i64::try_from(PAGE_SIZE).unwrap() + 5) {
        db.messages()
            .append(
                user_msg(RoomId::MAIN, &format!("Later line {offset}")),
                at(offset),
            )
            .await
            .unwrap();
    }

    db.pinned_messages()
        .pin(old_pinned.id, at(200))
        .await
        .unwrap();

    let snapshot = db.snapshots().read(RoomId::MAIN).await.unwrap();
    assert_eq!(snapshot.chat.len(), usize::try_from(PAGE_SIZE).unwrap());
    assert!(!snapshot.chat.iter().any(|m| m.id == old_pinned.id));
    assert_eq!(snapshot.pinned.len(), 1);
    assert_eq!(snapshot.pinned[0].message.id, old_pinned.id);
    assert!(snapshot.pinned_ids.contains(&old_pinned.id));
    assert_eq!(snapshot.files[&old_pinned.id], vec![attachment]);

    let first_of_newest = snapshot.chat.first().unwrap().id;
    let older_page = db
        .snapshots()
        .history(
            RoomId::MAIN,
            HistoryQuery {
                before: Some(first_of_newest),
                after: None,
            },
        )
        .await
        .unwrap();
    assert!(older_page.chat.iter().any(|m| m.id == old_pinned.id));
    assert!(older_page.pinned_ids.contains(&old_pinned.id));
}
