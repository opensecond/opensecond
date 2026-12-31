//! `OpenAPI` status-code coverage and delivery tests for Phase 5A routes:
//! - `POST /api/talk` with `sendAt`
//! - `GET /api/rooms/{id}/scheduled`
//! - `DELETE /api/scheduled/{id}`
//! - `POST /api/messages/{id}/pull-back`

use jiff::SignedDuration;
use opensecond_core::RoomId;
use opensecond_core::message::{Author, HistoryQuery, NewMessage};
use opensecond_db::Database;
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "single OpenAPI coverage test exercising every documented status across Phase 5A routes"
)]
pub(crate) async fn phase5a_routes_cover_documented_statuses() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let main_room = RoomId::MAIN.get();

    // --- POST /api/talk with sendAt (400 past, 200 future) ---
    let past_ts = (app.clock_now() - SignedDuration::from_mins(5)).to_string();
    assert_eq!(
        app.call(
            Call::post("/api/talk")
                .token(&session)
                .json(&json!({ "text": "Too late", "room": main_room, "sendAt": past_ts })),
        )
        .await
        .status,
        400
    );

    let future_ts = (app.clock_now() + SignedDuration::from_mins(10)).to_string();
    let scheduled = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Send this later",
            "room": main_room,
            "sendAt": future_ts,
        })))
        .await;
    assert_eq!(scheduled.status, 200, "{}", scheduled.text);
    let scheduled_json = scheduled.json();
    assert_eq!(scheduled_json["ok"], true);
    assert_eq!(scheduled_json["started"], false);
    assert!(scheduled_json["id"].is_null());
    let scheduled_id = scheduled_json["scheduledId"].as_i64().unwrap();
    assert!(scheduled_id > 0);

    // --- GET /api/rooms/{id}/scheduled (200, 400, 401, 404) ---
    assert_eq!(
        app.call(Call::get(&format!("/api/rooms/{main_room}/scheduled")))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::get("/api/rooms/0/scheduled").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::get("/api/rooms/999999/scheduled").token(&session))
            .await
            .status,
        404
    );
    let listed = app
        .call(Call::get(&format!("/api/rooms/{main_room}/scheduled")).token(&session))
        .await;
    assert_eq!(listed.status, 200, "{}", listed.text);
    let items = listed.json()["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], scheduled_id);
    assert_eq!(items[0]["roomId"], main_room);
    assert_eq!(items[0]["text"], "Send this later");
    assert_eq!(items[0]["status"], "pending");

    // --- DELETE /api/scheduled/{id} (200, 400, 401, 404) ---
    assert_eq!(
        app.call(Call::delete(&format!("/api/scheduled/{scheduled_id}")))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::delete("/api/scheduled/0").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::delete("/api/scheduled/999999").token(&session))
            .await
            .status,
        404
    );
    let cancelled = app
        .call(Call::delete(&format!("/api/scheduled/{scheduled_id}")).token(&session))
        .await;
    assert_eq!(cancelled.status, 200, "{}", cancelled.text);
    assert_eq!(cancelled.json()["ok"], true);

    let after_cancel = app
        .call(Call::get(&format!("/api/rooms/{main_room}/scheduled")).token(&session))
        .await;
    assert_eq!(after_cancel.status, 200, "{}", after_cancel.text);
    assert_eq!(after_cancel.json()["items"], json!([]));

    // Cancelling an already-cancelled scheduled message returns 404.
    assert_eq!(
        app.call(Call::delete(&format!("/api/scheduled/{scheduled_id}")).token(&session))
            .await
            .status,
        404
    );

    // --- POST /api/messages/{id}/pull-back (200, 400, 401, 404, 409) ---
    assert_eq!(
        app.call(Call::post("/api/messages/1/pull-back"))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::post("/api/messages/0/pull-back").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::post("/api/messages/999999/pull-back").token(&session))
            .await
            .status,
        404
    );

    // User message with no reply after it can be pulled back (200) and is removed.
    let pending_user_msg = app
        .state
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Oops, wrong draft".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let pulled = app
        .call(
            Call::post(&format!(
                "/api/messages/{}/pull-back",
                pending_user_msg.id.get()
            ))
            .token(&session),
        )
        .await;
    assert_eq!(pulled.status, 200, "{}", pulled.text);
    let pulled_json = pulled.json();
    assert_eq!(pulled_json["recalled"], true);
    assert_eq!(pulled_json["messageId"], pending_user_msg.id.get());
    assert_eq!(pulled_json["roomId"], main_room);
    assert_eq!(pulled_json["text"], "Oops, wrong draft");
    assert!(
        app.state
            .messages()
            .get(pending_user_msg.id)
            .await
            .unwrap()
            .is_none()
    );

    // Pulling back the same message again returns 404.
    assert_eq!(
        app.call(
            Call::post(&format!(
                "/api/messages/{}/pull-back",
                pending_user_msg.id.get()
            ))
            .token(&session),
        )
        .await
        .status,
        404
    );

    // User message followed by an assistant reply cannot be pulled back (409),
    // and neither can an assistant message itself (409).
    let replied_user_msg = app
        .state
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Already answered".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let assistant_msg = app
        .state
        .talk()
        .post_assistant_message(RoomId::MAIN, "Here is the reply".to_owned(), &[], &[])
        .await
        .unwrap();
    assert_eq!(
        app.call(
            Call::post(&format!(
                "/api/messages/{}/pull-back",
                replied_user_msg.id.get()
            ))
            .token(&session),
        )
        .await
        .status,
        409
    );
    assert_eq!(
        app.call(
            Call::post(&format!(
                "/api/messages/{}/pull-back",
                assistant_msg.id.get()
            ))
            .token(&session),
        )
        .await
        .status,
        409
    );
}

#[tokio::test]
async fn scheduled_message_is_delivered_when_due() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let main_room = RoomId::MAIN.get();

    let send_at = (app.clock_now() + SignedDuration::from_mins(5)).to_string();
    let scheduled = app
        .call(Call::post("/api/talk").token(&session).json(&json!({
            "text": "Morning standup reminder",
            "room": main_room,
            "sendAt": send_at,
        })))
        .await;
    assert_eq!(scheduled.status, 200, "{}", scheduled.text);
    let scheduled_id = scheduled.json()["scheduledId"].as_i64().unwrap();

    // Not due yet: deliver_due does nothing.
    assert_eq!(
        app.state.scheduled_messages().deliver_due().await.unwrap(),
        0
    );

    // Advance past sendAt and deliver.
    app.advance_minutes(6);
    assert_eq!(
        app.state.scheduled_messages().deliver_due().await.unwrap(),
        1
    );

    let after_delivery = app
        .call(Call::get(&format!("/api/rooms/{main_room}/scheduled")).token(&session))
        .await;
    assert_eq!(after_delivery.status, 200, "{}", after_delivery.text);
    assert_eq!(after_delivery.json()["items"], json!([]));

    let messages = app
        .state
        .messages()
        .page(RoomId::MAIN, HistoryQuery::default())
        .await
        .unwrap();
    assert!(
        messages
            .iter()
            .any(|msg| msg.author == Author::User && msg.text == "Morning standup reminder")
    );

    let db = Database::open_existing(&app.url).await.unwrap();
    let row = db
        .scheduled_messages()
        .get(scheduled_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.status, "delivered");
}
