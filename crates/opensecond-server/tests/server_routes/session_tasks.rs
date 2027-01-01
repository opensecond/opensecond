//! Legacy `POST /api/runner/sessions/r-{id}/task`: task session moves are managed by the tasks
//! plugin, so Core returns 401 (unauthenticated), 400 (missing/invalid `{ task }`), or 404.

use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn a_move_needs_a_known_session_and_an_open_task() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // 401 without session.
    assert_eq!(
        app.call(Call::post("/api/runner/sessions/r-abc123/task").json(&json!({ "task": 1 })))
            .await
            .status,
        401
    );

    // 400 on missing or invalid task id.
    assert_eq!(
        app.call(
            Call::post("/api/runner/sessions/r-abc123/task")
                .token(&session)
                .json(&json!({ "task": 0 }))
        )
        .await
        .status,
        400
    );

    // 404 on valid session id & positive task id (managed by tasks plugin).
    assert_eq!(
        app.call(
            Call::post("/api/runner/sessions/r-abc123/task")
                .token(&session)
                .json(&json!({ "task": 1 }))
        )
        .await
        .status,
        404
    );
}
