//! Conversation tree columns (`rooms.parent`, `rooms.task`, `rooms.anchor`), Core bounded thread
//! creation, switcher/snapshot filtering, and thread stats against a real SQLite database.

use opensecond_core::agents::AgentId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::task::{TaskId, ThreadAssignee};
use opensecond_core::tree::TreeRefusal;
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{NewBoundedThread, NewThreadRoom, RoomStoreError};

use crate::common::{at, database};

#[tokio::test]
async fn existing_rooms_keep_main_parent_and_empty_thread_fields() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();

    let main = rooms.get(RoomId::MAIN).await.unwrap().unwrap();
    assert_eq!(main.parent, None);
    assert_eq!(main.task, None);
    assert_eq!(main.anchor, None);
    assert!(!main.is_thread());

    let api = rooms.create("api", at(1)).await.unwrap();
    assert_eq!(api.parent, Some(RoomId::MAIN));
    assert_eq!(api.task, None);
    assert_eq!(api.anchor, None);
    assert!(!api.is_thread());
}

#[tokio::test]
async fn bounded_threads_validate_anchors_and_nest_under_parent_threads() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let messages = db.messages();

    let project_room = rooms.create("api", at(1)).await.unwrap();
    let anchor = messages
        .append(
            NewMessage {
                room: project_room.id,
                author: Author::User,
                text: "Fix login redirect".to_owned(),
                reply_to: None,
            },
            at(2),
        )
        .await
        .unwrap();

    let parent_thread = rooms
        .create_bounded_thread(
            NewBoundedThread {
                parent: project_room.id,
                anchor: Some(anchor.id),
                name: "Fix login redirect".to_owned(),
                assignee: ThreadAssignee::Agent(AgentId::MAIN),
                root_thread_id: None,
            },
            at(3),
        )
        .await
        .unwrap();
    assert_eq!(parent_thread.parent, Some(project_room.id));
    assert_eq!(parent_thread.anchor, Some(anchor.id));

    let sub_thread = rooms
        .create_bounded_thread(
            NewBoundedThread {
                parent: parent_thread.id,
                anchor: None,
                name: "Add regression test".to_owned(),
                assignee: ThreadAssignee::Agent(AgentId::MAIN),
                root_thread_id: Some(parent_thread.id),
            },
            at(4),
        )
        .await
        .unwrap();
    assert_eq!(sub_thread.parent, Some(parent_thread.id));
    assert_eq!(sub_thread.anchor, None);

    // Invalid anchor room is refused cleanly.
    let err = rooms
        .create_bounded_thread(
            NewBoundedThread {
                parent: RoomId::MAIN,
                anchor: Some(anchor.id),
                name: "Bad anchor".to_owned(),
                assignee: ThreadAssignee::Human,
                root_thread_id: None,
            },
            at(5),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        RoomStoreError::Tree(TreeRefusal::AnchorRoomMismatch { .. })
    ));

    // Missing anchor message id is refused cleanly.
    let missing = rooms
        .create_bounded_thread(
            NewBoundedThread {
                parent: project_room.id,
                anchor: Some(MessageId::new(999_999)),
                name: "Missing anchor".to_owned(),
                assignee: ThreadAssignee::Human,
                root_thread_id: None,
            },
            at(6),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        missing,
        RoomStoreError::Tree(TreeRefusal::MissingAnchor(_))
    ));
}

#[tokio::test]
async fn owners_and_snapshots_exclude_threads_while_preserving_thread_unread_and_stats() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let messages = db.messages();
    let snapshots = db.snapshots();

    let api = rooms.create("api", at(1)).await.unwrap();
    let anchor = messages
        .append(
            NewMessage {
                room: api.id,
                author: Author::User,
                text: "Start thread".to_owned(),
                reply_to: None,
            },
            at(2),
        )
        .await
        .unwrap();

    let task = TaskId::new(42);
    let thread = rooms
        .create_thread(
            NewThreadRoom {
                parent: api.id,
                task,
                anchor: Some(anchor.id),
                name: "Task thread".to_owned(),
                project: None,
            },
            at(3),
        )
        .await
        .unwrap();

    for (author, text, sec) in [
        (Author::User, "Check logs", 4),
        (Author::Assistant, "Found it", 5),
        (Author::Event, "Status changed", 6),
    ] {
        let new = NewMessage {
            room: thread.id,
            author,
            text: text.to_owned(),
            reply_to: None,
        };
        if author == Author::Assistant {
            messages
                .append_attributed(new, Some(&AgentId::MAIN), 0, None, at(sec))
                .await
                .unwrap();
        } else {
            messages.append(new, at(sec)).await.unwrap();
        }
    }

    // `owners()` and `SnapshotStore::read()` list only top-level rooms (Main + api), not `thread`.
    let owner_ids: Vec<RoomId> = rooms
        .owners()
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(owner_ids, vec![RoomId::MAIN, api.id]);

    let snap = snapshots.read(thread.id).await.unwrap();
    assert_eq!(snap.rooms.len(), 2);
    assert!(snap.rooms.iter().all(|line| !line.room.is_thread()));
    assert_eq!(snap.current_room.as_ref().map(|r| r.id), Some(thread.id));
    assert_eq!(snap.current_unread, 1);

    let stats = rooms.thread_stats(&[thread.id]).await.unwrap();
    let st = stats.get(&thread.id).unwrap();
    assert_eq!(st.replies, 2); // user + assistant (event excluded)
    assert_eq!(st.unread, 1);
    assert_eq!(st.last_at, Some(at(5)));

    rooms.mark_seen(thread.id, at(7)).await.unwrap();
    let stats_after = rooms.thread_stats(&[thread.id]).await.unwrap();
    assert_eq!(stats_after.get(&thread.id).unwrap().unread, 0);

    // Duplicate thread creation for same task is rejected by tree check.
    let dup = rooms
        .create_thread(
            NewThreadRoom {
                parent: api.id,
                task,
                anchor: Some(anchor.id),
                name: "dup".to_owned(),
                project: None,
            },
            at(8),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        dup,
        RoomStoreError::Tree(TreeRefusal::TaskAlreadyHasThread { .. })
    ));
}
