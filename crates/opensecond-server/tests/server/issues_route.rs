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
    assert!(issues_room >= 1);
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
    // Trigger a duplicate prompt via POST /api/issues/track with a messageId and resolve it (200).
    let dup_msg_id = 42_i64;
    let dup_track = app
        .call(
            Call::post("/api/issues/track")
                .token(&session)
                .json(&json!({
                    "text": "iOS push tokens keep expiring",
                    "spaceId": 1,
                    "channelId": issues_room,
                    "messageId": dup_msg_id
                })),
        )
        .await;
    assert_eq!(dup_track.status, 200);
    assert_eq!(dup_track.json()["duplicateFound"], true);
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

    // 404 not found on track (unknown merge target) & resolve-duplicate (unknown prompt message).
    assert_eq!(
        app.call(
            Call::post("/api/issues/track")
                .token(&session)
                .json(&json!({ "mergeIntoTaskId": 999_999, "text": "missing" }))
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
