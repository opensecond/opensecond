use opensecond_api::chat::ChatPage;
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_api::task_page::TaskPage;
use opensecond_api::task_thread::BranchTaskReply;
use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_db::Database;
use serde_json::json;

use crate::common::Call;
use crate::support::{api_msg_id, api_room_id, create_room, send_room_turn, thread_app};

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "end-to-end integration test")]
async fn branch_creates_task_and_thread_atomically_with_anchors_and_switcher_filtering() {
    let app = thread_app(None, false).await;
    let session = app.sign_in().await;
    let api_room = create_room(&app, "API").await;
    let anchor_msg = send_room_turn(&app, &session, api_room.id, "Investigate token lock").await;

    // Auth & validation checks.
    assert_eq!(
        app.call(Call::post(&paths::message_branch(anchor_msg.id)).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/messages/0/branch")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/messages/999999/branch")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        404
    );

    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor_msg.id))
                .token(&session)
                .json(&json!({
                    "title": "Fix token lock race",
                    "brief": "Inspect rwlock ordering in auth service.",
                    "start": false
                })),
        )
        .await
        .read_as();
    assert!(branched.ok);
    assert_eq!(branched.parent, api_room_id(api_room.id));
    assert_eq!(branched.anchor, anchor_msg.id);
    assert_eq!(branched.thread.room, branched.room);
    assert_eq!(branched.thread.task, branched.task);
    assert_eq!(branched.thread.title, "Fix token lock race");
    assert_eq!(branched.thread.replies, 0);
    assert!(
        branched
            .thread
            .summary_line()
            .starts_with("↳ Fix token lock race · "),
        "{}",
        branched.thread.summary_line()
    );

    // State & history populate anchor threads; switcher hides thread rooms.
    let state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(!state.rooms.iter().any(|r| r.id == branched.room));
    let anchored = state
        .chat
        .iter()
        .find(|m| m.id == anchor_msg.id)
        .expect("anchor message in chat");
    assert_eq!(anchored.threads.len(), 1);
    assert_eq!(anchored.threads[0].room, branched.room);
    assert!(
        state
            .task_threads
            .iter()
            .any(|t| t.room == branched.room && t.task == branched.task)
    );
    let issue = state
        .issues
        .iter()
        .find(|i| i.id == branched.task)
        .expect("task issue in state");
    assert_eq!(issue.thread_room, Some(branched.room));

    let history: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!("room={}", api_room.id.get()))
                .token(&session),
        )
        .await
        .read_as();
    let hist_anchor = history
        .chat
        .iter()
        .find(|m| m.id == anchor_msg.id)
        .expect("anchor in history");
    assert_eq!(hist_anchor.threads.len(), 1);

    // Task page carries thread metadata pointing back to API room and anchor.
    let page: TaskPage = app
        .call(Call::get(&paths::task(branched.task)).token(&session))
        .await
        .read_as();
    assert_eq!(page.task.thread_room, Some(branched.room));
    let meta = page.thread.expect("thread metadata on task page");
    assert_eq!(meta.room, branched.room);
    assert_eq!(meta.parent, api_room_id(api_room.id));
    assert_eq!(meta.parent_name, "API");
    assert_eq!(meta.anchor, Some(anchor_msg.id));
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "end-to-end integration test")]
async fn branch_rolls_up_unread_to_root_supports_nesting_and_refuses_family_rooms() {
    let app = thread_app(None, false).await;
    let session = app.sign_in().await;
    let api_room = create_room(&app, "API").await;
    let anchor_msg = send_room_turn(&app, &session, api_room.id, "Check nested branching").await;
    assert_eq!(
        app.call(
            Call::post(paths::SEEN)
                .token(&session)
                .json(&json!({ "room": api_room.id.get() })),
        )
        .await
        .status,
        200
    );

    let first: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor_msg.id))
                .token(&session)
                .json(&json!({ "title": "Parent thread", "start": false })),
        )
        .await
        .read_as();

    // Write an assistant reply inside the thread and verify unread rolls up to API room.
    let db = Database::connect(&app.url).await.unwrap();
    let thread_room_id = RoomId::new(first.room.get());
    let first_reply = db
        .messages()
        .append_attributed(
            NewMessage {
                room: thread_room_id,
                author: Author::Assistant,
                text: "First thread answer".to_owned(),
                reply_to: None,
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();

    // Branch a nested child thread from inside the parent thread.
    let child: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(api_msg_id(first_reply.id)))
                .token(&session)
                .json(&json!({ "title": "Child thread", "start": false })),
        )
        .await
        .read_as();
    assert_eq!(child.parent, first.room);

    db.messages()
        .append_attributed(
            NewMessage {
                room: RoomId::new(child.room.get()),
                author: Author::Assistant,
                text: "Child thread answer".to_owned(),
                reply_to: None,
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();

    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let api_row = state
        .rooms
        .iter()
        .find(|r| r.id == api_room_id(api_room.id))
        .expect("API room in switcher");
    assert_eq!(
        api_row.unread, 2,
        "both parent & child unreads roll up to root"
    );
    assert!(!state.rooms.iter().any(|r| r.id == child.room));

    // Mark both threads seen -> API room unread drops to 0.
    for room_id in [first.room, child.room] {
        assert_eq!(
            app.call(
                Call::post(paths::SEEN)
                    .token(&session)
                    .json(&json!({ "room": room_id.get() })),
            )
            .await
            .status,
            200
        );
    }
    let cleared: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let api_after = cleared
        .rooms
        .iter()
        .find(|r| r.id == api_room_id(api_room.id))
        .unwrap();
    assert_eq!(api_after.unread, 0);

    // Family room messages are refused with 400.
    let fam_room = db
        .family()
        .home_room("alex", app.clock_now())
        .await
        .unwrap();
    let fam_msg = db
        .messages()
        .append(
            NewMessage {
                room: fam_room.id,
                author: Author::User,
                text: "Family note".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let refused = app
        .call(
            Call::post(&paths::message_branch(api_msg_id(fam_msg.id)))
                .token(&session)
                .json(&json!({ "start": false })),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text);
}
