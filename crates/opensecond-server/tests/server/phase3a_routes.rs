//! `OpenAPI` status-code coverage tests for Phase 3A routes:
//! - `POST /api/agents/hatch`
//! - `POST /api/messages/{id}/actions/{action_id}`
//! - `POST /api/threads/{id}/move-device`

use opensecond_api::chat::{ActionPromptBlock, ActionPromptButton, MessageBlock};
use opensecond_core::RoomId;
use opensecond_server::services::canonical_threads::CALLER_SCOPE_HEADER;
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "single OpenAPI coverage test exercising every documented status across Phase 3A routes"
)]
pub(crate) async fn phase3a_routes_cover_documented_statuses() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // --- POST /api/agents/hatch (201, 400, 401, 404) ---
    assert_eq!(
        app.call(Call::post("/api/agents/hatch").json(&json!({ "prompt": "Inbox helper" })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/agents/hatch")
                .token(&session)
                .json(&json!({ "prompt": "   " })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/agents/hatch")
                .token(&session)
                .json(&json!({ "prompt": "Inbox helper", "roomId": 999_999 })),
        )
        .await
        .status,
        404
    );
    let hatched = app
        .call(
            Call::post("/api/agents/hatch")
                .token(&session)
                .json(&json!({
                    "prompt": "A bot that watches our CI builds and summarizes failures",
                    "roomId": RoomId::MAIN.get(),
                })),
        )
        .await;
    assert_eq!(hatched.status, 201, "{}", hatched.text);
    let hatched_json = hatched.json();
    assert!(hatched_json["dmRoomId"].as_i64().is_some());
    assert!(hatched_json["messageId"].as_i64().is_some());
    assert_eq!(hatched_json["block"]["suggestedConnector"], "github");

    // --- POST /api/messages/{id}/actions/{action_id} (200, 400, 401, 404, 409) ---
    assert_eq!(
        app.call(Call::post("/api/messages/1/actions/yes").json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/messages/0/actions/yes")
                .token(&session)
                .json(&json!({})),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/messages/999999/actions/yes")
                .token(&session)
                .json(&json!({})),
        )
        .await
        .status,
        404
    );
    let prompt_block = MessageBlock::ActionPrompt(Box::new(ActionPromptBlock {
        prompt: "Deploy now?".to_owned(),
        actions: vec![
            ActionPromptButton {
                id: "yes".to_owned(),
                label: "Deploy".to_owned(),
                style: Some("primary".to_owned()),
                reply_text: None,
            },
            ActionPromptButton {
                id: "no".to_owned(),
                label: "Skip".to_owned(),
                style: Some("secondary".to_owned()),
                reply_text: None,
            },
        ],
        resolved_action_id: None,
        resolved_label: None,
    }));
    let posted = app
        .state
        .talk()
        .post_assistant_message(RoomId::MAIN, "Deploy now?".to_owned(), &[prompt_block], &[])
        .await
        .unwrap();
    let msg_id = posted.id.get();

    // Missing action id on an existing prompt returns 404.
    assert_eq!(
        app.call(
            Call::post(&format!("/api/messages/{msg_id}/actions/missing"))
                .token(&session)
                .json(&json!({})),
        )
        .await
        .status,
        404
    );

    let resolved = app
        .call(
            Call::post(&format!("/api/messages/{msg_id}/actions/yes"))
                .token(&session)
                .json(&json!({})),
        )
        .await;
    assert_eq!(resolved.status, 200, "{}", resolved.text);
    let resolved_json = resolved.json();
    assert_eq!(resolved_json["block"]["resolvedActionId"], "yes");
    assert_eq!(resolved_json["block"]["resolvedLabel"], "Deploy");

    // Re-submitting the same action is idempotent (200).
    let replayed = app
        .call(
            Call::post(&format!("/api/messages/{msg_id}/actions/yes"))
                .token(&session)
                .json(&json!({})),
        )
        .await;
    assert_eq!(replayed.status, 200, "{}", replayed.text);

    // Resolving to a different action conflicts (409).
    let conflict = app
        .call(
            Call::post(&format!("/api/messages/{msg_id}/actions/no"))
                .token(&session)
                .json(&json!({})),
        )
        .await;
    assert_eq!(conflict.status, 409, "{}", conflict.text);

    // --- POST /api/threads/{id}/move-device (200, 400, 401, 403, 404) ---
    let thread_res = app
        .call(
            Call::post("/api/threads")
                .token(&session)
                .json(&json!({ "title": "Move device coverage" })),
        )
        .await;
    assert_eq!(thread_res.status, 200, "{}", thread_res.text);
    let thread_id = thread_res.json()["id"].as_i64().unwrap();
    let move_path = format!("/api/threads/{thread_id}/move-device");

    assert_eq!(
        app.call(Call::post(&move_path).json(&json!({ "device": "server" })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(&move_path)
                .token(&session)
                .json(&json!({ "device": "   " })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/threads/999999/move-device")
                .token(&session)
                .json(&json!({ "device": "server" })),
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post(&move_path)
                .header(CALLER_SCOPE_HEADER, "999999")
                .token(&session)
                .json(&json!({ "device": "server" })),
        )
        .await
        .status,
        403
    );
    let moved = app
        .call(Call::post(&move_path).token(&session).json(&json!({
            "device": "server",
            "branch": "main",
            "note": "Continue here",
        })))
        .await;
    assert_eq!(moved.status, 200, "{}", moved.text);
    let moved_json = moved.json();
    assert_eq!(moved_json["threadId"], thread_id);
    assert_eq!(moved_json["targetDevice"], "server");
    assert_eq!(moved_json["handoverPending"], true);
}
