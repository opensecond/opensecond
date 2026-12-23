//! Conversation tree columns (`rooms.parent`, `rooms.task`, `rooms.anchor`), atomic task+thread
//! creation, switcher/snapshot filtering, thread stats, and tracked-session promotion against a
//! real SQLite database.

use opensecond_core::message::{Author, NewMessage};
use opensecond_core::task::{Owner, ProjectId, Status, Who};
use opensecond_core::tree::TreeRefusal;
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{
    NewTask, NewTaskThread, NewThreadRoom, RoomStoreError, TaskStoreError, TrackedSessionTask,
};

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
async fn task_store_creates_task_and_thread_atomically_and_aligns_subtasks() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let messages = db.messages();
    let tasks = db.tasks();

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

    // Branch a task from that anchor message.
    let (parent_task, parent_thread) = tasks
        .create_with_thread(
            NewTask {
                title: "Fix login redirect".to_owned(),
                body: Some("Investigate redirect loop".to_owned()),
                owner: Some(Owner::Assistant),
                pid: Some(ProjectId::new(7)),
                thread: Some(NewTaskThread {
                    parent: project_room.id,
                    anchor: Some(anchor.id),
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Person,
            at(3),
        )
        .await
        .unwrap();

    let parent_thread = parent_thread.expect("task thread created atomically");
    assert_eq!(parent_thread.parent, Some(project_room.id));
    assert_eq!(parent_thread.task, Some(parent_task.id));
    assert_eq!(parent_thread.anchor, Some(anchor.id));
    assert_eq!(parent_thread.project, Some(ProjectId::new(7)));

    // Subtask created without explicit `thread` puts its thread under parent task's thread.
    let (subtask, sub_thread) = tasks
        .create_with_thread(
            NewTask {
                title: "Add regression test".to_owned(),
                parent: Some(parent_task.id),
                ..NewTask::default()
            },
            Who::Assistant,
            at(4),
        )
        .await
        .unwrap();
    let sub_thread = sub_thread.expect("subtask thread inherits parent task thread");
    assert_eq!(sub_thread.parent, Some(parent_thread.id));
    assert_eq!(sub_thread.task, Some(subtask.id));
    assert_eq!(sub_thread.anchor, None);
}

#[tokio::test]
async fn create_with_thread_rolls_back_on_invalid_anchor_or_parent_mismatch() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let messages = db.messages();
    let tasks = db.tasks();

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
    let (parent_task, _) = tasks
        .create_with_thread(
            NewTask {
                title: "Parent".to_owned(),
                thread: Some(NewTaskThread {
                    parent: project_room.id,
                    anchor: Some(anchor.id),
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Person,
            at(3),
        )
        .await
        .unwrap();

    // Invalid anchor room rolls back the entire transaction (task must not be inserted).
    let before_count = tasks.open().await.unwrap().len();
    let err = tasks
        .create_with_thread(
            NewTask {
                title: "Bad anchor".to_owned(),
                thread: Some(NewTaskThread {
                    parent: RoomId::MAIN,
                    anchor: Some(anchor.id),
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Person,
            at(4),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TaskStoreError::Tree(TreeRefusal::AnchorRoomMismatch { .. })
    ));
    assert_eq!(tasks.open().await.unwrap().len(), before_count);

    // Mismatched parent task thread is refused and rolled back too.
    let err = tasks
        .create_with_thread(
            NewTask {
                title: "Mismatched parent".to_owned(),
                parent: Some(parent_task.id),
                thread: Some(NewTaskThread {
                    parent: project_room.id,
                    anchor: Some(anchor.id),
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Person,
            at(5),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TaskStoreError::Tree(TreeRefusal::ParentTaskMismatch { .. })
    ));
    assert_eq!(tasks.open().await.unwrap().len(), before_count);
}

#[tokio::test]
async fn owners_and_snapshots_exclude_threads_while_preserving_thread_unread_and_stats() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let messages = db.messages();
    let tasks = db.tasks();
    let snapshots = db.snapshots();

    let api = rooms.create("api", at(1)).await.unwrap();
    let anchor = messages
        .append(
            NewMessage {
                room: api.id,
                author: Author::User,
                text: "Start task".to_owned(),
                reply_to: None,
            },
            at(2),
        )
        .await
        .unwrap();

    let (task, thread) = tasks
        .create_with_thread(
            NewTask {
                title: "Task thread".to_owned(),
                thread: Some(NewTaskThread {
                    parent: api.id,
                    anchor: Some(anchor.id),
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Person,
            at(3),
        )
        .await
        .unwrap();
    let thread = thread.unwrap();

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
                .append_attributed(
                    new,
                    Some(&opensecond_core::agents::AgentId::MAIN),
                    0,
                    None,
                    at(sec),
                )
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
                task: task.id,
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

#[tokio::test]
async fn create_tracked_session_task_creates_anchor_task_link_and_thread_atomically() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let tasks = db.tasks();
    let messages = db.messages();

    let work = rooms.create("work", at(1)).await.unwrap();

    let created = tasks
        .create_tracked_session_task(
            TrackedSessionTask {
                room: work.id,
                title: "Refactor auth flow".to_owned(),
                anchor_text: "Started from a session on workstation".to_owned(),
                machine: "workstation".to_owned(),
                session: "r-abc123".to_owned(),
                existing_task: None,
            },
            at(2),
        )
        .await
        .unwrap();

    assert!(!created.reused_task);
    assert_eq!(created.task.status, Status::Working);
    assert_eq!(created.room.parent, Some(work.id));
    assert_eq!(created.room.task, Some(created.task.id));
    assert_eq!(created.room.anchor, Some(created.anchor));

    let anchor_msg = messages.get(created.anchor).await.unwrap().unwrap();
    assert_eq!(anchor_msg.room, work.id);
    assert_eq!(anchor_msg.author, Author::Event);
    assert_eq!(anchor_msg.text, "Started from a session on workstation");

    let linked = db.links().of(created.task.id).await.unwrap();
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].reference, "r-abc123");
    assert_eq!(linked[0].machine.as_deref(), Some("workstation"));
    assert_eq!(
        tasks
            .made_for_session(created.task.id)
            .await
            .unwrap()
            .as_deref(),
        Some("r-abc123")
    );

    // Missing anchor message id is rejected too.
    let missing = rooms
        .create_thread(
            NewThreadRoom {
                parent: work.id,
                task: created.task.id,
                anchor: Some(MessageId::new(999_999)),
                name: "x".to_owned(),
                project: None,
            },
            at(3),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        missing,
        RoomStoreError::Tree(TreeRefusal::TaskAlreadyHasThread { .. })
    ));
}
