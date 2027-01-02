//! Without a worker runtime in Core, legacy `/api/runner/sessions/w-<task>/*` endpoints return
//! 404 `no such task` (and 401 when unauthenticated).

use opensecond_api::error::ErrorBody;
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn worker_session_routes_return_not_found_without_worker_runtime() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let answer = app
        .call(Call::get("/api/runner/sessions/w-12/transcript").token(&session))
        .await;
    assert_eq!(answer.status, 404);
    assert_eq!(answer.read_as::<ErrorBody>().error, "no such task");

    let answer = app
        .call(Call::get("/api/runner/sessions/w-12/live").token(&session))
        .await;
    assert_eq!(answer.status, 404);

    for what in ["send", "stop", "interrupt"] {
        let answer = app
            .call(
                Call::post(&format!("/api/runner/sessions/w-12/{what}"))
                    .token(&session)
                    .json(&json!({ "text": "Hi" })),
            )
            .await;
        assert_eq!(answer.status, 404, "{what}");
    }

    for (method, what) in [
        ("GET", "transcript"),
        ("GET", "live"),
        ("POST", "send"),
        ("POST", "stop"),
        ("POST", "interrupt"),
    ] {
        let path = format!("/api/runner/sessions/w-12/{what}");
        let call = if method == "GET" {
            Call::get(&path)
        } else {
            Call::post(&path)
        };
        assert_eq!(app.call(call).await.status, 401, "{what}");
    }
}
