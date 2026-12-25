//! `POST /api/messages/{id}/pin`, `DELETE /api/messages/{id}/pin`, and pinned propagation through
//! `/api/state` (including `ETag` invalidation) and `/api/history`.
#![expect(
    clippy::too_many_lines,
    reason = "integration tests assert every status code, header, and state transition explicitly"
)]

use opensecond_api::chat::{ChatPage, PinMessageReply};
use opensecond_api::error::ErrorBody;
use opensecond_api::ids::MessageId;
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage, PAGE_SIZE};
use opensecond_core::upload::{FileKind, NewFile};
use opensecond_db::Database;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn pin_routes_cover_statuses() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let user_msg = db
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Release checklist".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let event_msg = db
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::Event,
                text: "[deploy] finished".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    db.close().await.unwrap();

    let user_pin_path = paths::message_pin(MessageId::new(user_msg.id.get()));
    let event_pin_path = paths::message_pin(MessageId::new(event_msg.id.get()));
    let missing_pin_path = paths::message_pin(MessageId::new(999_999));

    // 401 without a session.
    assert_eq!(app.call(Call::post(&user_pin_path)).await.status, 401);
    assert_eq!(app.call(Call::delete(&user_pin_path)).await.status, 401);

    let session = app.sign_in().await;

    // 400 on invalid path id or event message, 404 on unknown message.
    assert_eq!(
        app.call(Call::post("/api/messages/0/pin").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::delete("/api/messages/not-a-number/pin").token(&session))
            .await
            .status,
        400
    );
    let event_err: ErrorBody = app
        .call(Call::post(&event_pin_path).token(&session))
        .await
        .read_as();
    assert_ne!(event_err.error, "");
    assert_eq!(
        app.call(Call::delete(&event_pin_path).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::post(&missing_pin_path).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::delete(&missing_pin_path).token(&session))
            .await
            .status,
        404
    );

    // 200 on POST and DELETE, both idempotent.
    let first_reply = app.call(Call::post(&user_pin_path).token(&session)).await;
    assert_eq!(first_reply.status, 200);
    let first_body: PinMessageReply = first_reply.read_as();
    assert!(first_body.ok);
    assert_eq!(first_body.room.get(), RoomId::MAIN.get());
    assert_eq!(first_body.pinned.len(), 1);
    assert_eq!(first_body.pinned[0].id.get(), user_msg.id.get());

    app.advance_minutes(5);
    let second_reply = app.call(Call::post(&user_pin_path).token(&session)).await;
    assert_eq!(second_reply.status, 200);
    let second_body: PinMessageReply = second_reply.read_as();
    assert_eq!(
        second_body.pinned, first_body.pinned,
        "idempotent pin keeps pinnedAt unchanged"
    );

    let unpin_reply = app.call(Call::delete(&user_pin_path).token(&session)).await;
    assert_eq!(unpin_reply.status, 200);
    let unpin_body: PinMessageReply = unpin_reply.read_as();
    assert!(unpin_body.ok);
    assert_eq!(unpin_body.pinned, []);

    let unpin_again = app.call(Call::delete(&user_pin_path).token(&session)).await;
    assert_eq!(unpin_again.status, 200);
    assert_eq!(unpin_again.read_as::<PinMessageReply>().pinned, []);
}

#[tokio::test]
pub(crate) async fn pinning_changes_state_etag_and_preserves_older_pinned_messages_with_files() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let stored_file = db
        .files()
        .add(
            NewFile {
                stored_name: "architecture.png".to_owned(),
                name: "architecture.png".to_owned(),
                kind: FileKind::Image,
                size: 256,
                width: None,
                height: None,
                thumbhash: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let old_msg = db
        .messages()
        .append_attributed_with_files(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::Assistant,
                text: "Original design diagram".to_owned(),
                reply_to: None,
            },
            &[stored_file.id],
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();
    for index in 1..=(PAGE_SIZE + 5) {
        db.messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: format!("Follow-up {index}"),
                    reply_to: None,
                },
                app.clock_now(),
            )
            .await
            .unwrap();
    }
    db.close().await.unwrap();

    let session = app.sign_in().await;

    let initial = app.call(Call::get(paths::STATE).token(&session)).await;
    assert_eq!(initial.status, 200);
    let initial_etag = initial.header("etag").to_owned();
    let initial_state: State = initial.read_as();
    assert_eq!(initial_state.pinned, []);
    assert_eq!(
        app.call(
            Call::get(paths::STATE)
                .token(&session)
                .header("if-none-match", &initial_etag),
        )
        .await
        .status,
        304
    );

    // Pin the old message (> 60 messages back). State ETag changes immediately.
    let pin_path = paths::message_pin(MessageId::new(old_msg.id.get()));
    assert_eq!(
        app.call(Call::post(&pin_path).token(&session)).await.status,
        200
    );

    let after_pin = app
        .call(
            Call::get(paths::STATE)
                .token(&session)
                .header("if-none-match", &initial_etag),
        )
        .await;
    assert_eq!(
        after_pin.status, 200,
        "state ETag must invalidate immediately"
    );
    let pinned_etag = after_pin.header("etag").to_owned();
    assert_ne!(pinned_etag, initial_etag);
    let pinned_state: State = after_pin.read_as();
    assert!(
        !pinned_state
            .chat
            .iter()
            .any(|m| m.id.get() == old_msg.id.get())
    );
    assert_eq!(pinned_state.pinned.len(), 1);
    assert_eq!(pinned_state.pinned[0].id.get(), old_msg.id.get());
    assert_eq!(
        pinned_state.pinned[0]
            .file
            .as_ref()
            .map(|f| f.name.as_str()),
        Some("architecture.png")
    );

    // Re-pinning idempotently leaves state and its ETag unchanged.
    assert_eq!(
        app.call(Call::post(&pin_path).token(&session)).await.status,
        200
    );
    assert_eq!(
        app.call(
            Call::get(paths::STATE)
                .token(&session)
                .header("if-none-match", &pinned_etag),
        )
        .await
        .status,
        304
    );

    // Earlier history page includes `pinned: true` on the older pinned message.
    let first_newest_id = pinned_state.chat.first().unwrap().id.get();
    let history: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!(
                    "room={}&before={first_newest_id}",
                    RoomId::MAIN.get()
                ))
                .token(&session),
        )
        .await
        .read_as();
    let fetched_old = history
        .chat
        .iter()
        .find(|m| m.id.get() == old_msg.id.get())
        .unwrap();
    assert!(fetched_old.pinned);

    // Unpinning changes ETag immediately again.
    assert_eq!(
        app.call(Call::delete(&pin_path).token(&session))
            .await
            .status,
        200
    );
    let after_unpin = app
        .call(
            Call::get(paths::STATE)
                .token(&session)
                .header("if-none-match", &pinned_etag),
        )
        .await;
    assert_eq!(after_unpin.status, 200);
    let unpinned_state: State = after_unpin.read_as();
    assert_eq!(unpinned_state.pinned, []);
}
