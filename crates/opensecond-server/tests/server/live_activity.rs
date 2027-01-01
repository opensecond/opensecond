//! Live-activity push token registration and removal routes (`/api/push/live-activity`).
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::sync::Arc;

use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::live_activity::LiveActivityRegistration;
use opensecond_api::paths;
use opensecond_core::DeviceId;
use opensecond_core::session::Session;
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::fake_push::FakePush;

/// A hex token of 160 digits (APNs live-activity tokens are 160-character hex strings).
fn token(digit: char) -> String {
    digit.to_string().repeat(160)
}

async fn app() -> (TestApp, Arc<FakePush>, Session) {
    let (apns, _fcm, senders) = FakePush::pair();
    let app = TestApp::with_dependencies(AuthMode::Enforce, |dependencies, _| Dependencies {
        task_plans: true,
        push: senders,
        ..dependencies
    })
    .await;
    let session = app.sign_in().await;
    register(&app, session.device, None, 'a').await;
    (app, apns, session)
}

async fn register(app: &TestApp, device: DeviceId, key: Option<&str>, digit: char) {
    app.state
        .live_activities()
        .register(
            &LiveActivityRegistration {
                token: token(digit),
                activity_key: key.map(str::to_owned),
                env: Some("sandbox".to_owned()),
            },
            device,
        )
        .await
        .unwrap();
}

#[tokio::test]
pub(crate) async fn a_phone_registers_and_forgets_its_live_activity_tokens() {
    let (app, _apns, session) = app().await;
    for body in [
        json!({ "token": token('b') }),
        json!({ "token": token('c'), "activityKey": "task-1", "env": "production" }),
    ] {
        let kept = app
            .call(Call::post(paths::LIVE_ACTIVITY).token(&session).json(&body))
            .await;
        assert_eq!(kept.status, 200, "{}", kept.text);
        assert_eq!(kept.read_as::<OkReply>(), OkReply::OK);
    }

    let gone = app
        .call(
            Call::delete(paths::LIVE_ACTIVITY)
                .query("activityKey=task-1")
                .token(&session),
        )
        .await;
    assert_eq!(gone.status, 200, "{}", gone.text);

    let all = app
        .call(Call::delete(paths::LIVE_ACTIVITY).token(&session))
        .await;
    assert_eq!(all.status, 200);
}

#[tokio::test]
pub(crate) async fn what_is_not_a_token_or_a_key_is_refused() {
    let (app, _apns, session) = app().await;
    for (body, error) in [
        (json!({ "token": "not hex" }), "not a live activity token"),
        (json!({}), "not a live activity token"),
        (
            json!({ "token": token('a'), "activityKey": "area-1" }),
            "not an activity key",
        ),
    ] {
        let refused = app
            .call(Call::post(paths::LIVE_ACTIVITY).token(&session).json(&body))
            .await;
        assert_eq!(refused.status, 400, "{body}");
        assert_eq!(refused.read_as::<ErrorBody>(), ErrorBody::new(error));
    }
    let refused = app
        .call(
            Call::delete(paths::LIVE_ACTIVITY)
                .query("activityKey=area-1")
                .token(&session),
        )
        .await;
    assert_eq!(refused.status, 400);
    let huge = format!(r#"{{"token":"{}"}}"#, "a".repeat(3 * 1024 * 1024));
    let too_large = app
        .call(Call::post(paths::LIVE_ACTIVITY).token(&session).raw(&huge))
        .await;
    assert_eq!(too_large.status, 413);
}

#[tokio::test]
pub(crate) async fn live_activity_tokens_need_a_session() {
    let app = TestApp::with_push(AuthMode::Report, FakePush::pair().2).await;
    let kept = app
        .call(Call::post(paths::LIVE_ACTIVITY).json(&json!({ "token": token('a') })))
        .await;
    assert_eq!(kept.status, 401);
    let gone = app.call(Call::delete(paths::LIVE_ACTIVITY)).await;
    assert_eq!(gone.status, 401);
}
