//! `OpenAPI` status-code coverage tests for `/api/issues/*`.

use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "single OpenAPI coverage test exercising 200/400/401/404 across all four /api/issues routes"
)]
pub(crate) async fn issues_routes_cover_documented_statuses() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // 401 without session on all four routes.
    assert_eq!(
        app.call(Call::post("/api/issues/channel").json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::post("/api/issues/check-duplicate").json(&json!({ "text": "test" })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::post("/api/issues/track").json(&json!({ "text": "test" })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/issues/resolve-duplicate")
                .json(&json!({ "messageId": 1, "action": "merge" }))
        )
        .await
        .status,
        401
    );

    // 400 validation errors on all four routes.
    assert_eq!(
        app.call(
            Call::post("/api/issues/channel")
                .token(&session)
                .json(&json!({ "spaceId": 0 }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/issues/check-duplicate")
                .token(&session)
                .json(&json!({ "text": "   " }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/issues/track")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/issues/resolve-duplicate")
                .token(&session)
                .json(&json!({ "messageId": 1, "action": "bogus" }))
        )
        .await
        .status,
        400
    );

    // 200 happy paths.
    let ch = app
        .call(
            Call::post("/api/issues/channel")
                .token(&session)
                .json(&json!({ "spaceId": 1 })),
        )
        .await;
    assert_eq!(ch.status, 200);
    let issues_room = ch.json()["room"].as_i64().unwrap();
    assert_eq!(
        app.call(
            Call::post("/api/issues/track")
                .token(&session)
                .json(&json!({ "text": "Push tokens expire on iOS", "spaceId": 1 }))
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::post("/api/issues/check-duplicate")
                .token(&session)
                .json(&json!({ "text": "Push tokens expiring on iOS", "spaceId": 1 }))
        )
        .await
        .status,
        200
    );
    // Create an inline duplicate prompt in # issues and resolve it (200).
    let talk = app
        .call(
            Call::post("/api/talk")
                .token(&session)
                .json(&json!({ "room": issues_room, "text": "iOS push tokens keep expiring" })),
        )
        .await;
    assert_eq!(talk.status, 200);
    let st = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={issues_room}"))
                .token(&session),
        )
        .await;
    assert_eq!(st.status, 200);
    let dup_msg_id = st.json()["chat"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| {
            m["blocks"]
                .as_array()
                .is_some_and(|bs| bs.iter().any(|b| b["kind"] == "issue_duplicate"))
        })
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        app.call(
            Call::post("/api/issues/resolve-duplicate")
                .token(&session)
                .json(&json!({ "messageId": dup_msg_id, "action": "create_new" }))
        )
        .await
        .status,
        200
    );

    // 404 not found on track & resolve-duplicate.
    assert_eq!(
        app.call(
            Call::post("/api/issues/track")
                .token(&session)
                .json(&json!({ "messageId": 999_999, "text": "missing" }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post("/api/issues/resolve-duplicate")
                .token(&session)
                .json(&json!({ "messageId": 999_999, "action": "merge" }))
        )
        .await
        .status,
        404
    );
}
