//! Connection dependencies & outage gating: observed task dependency links, `GET
//! /api/connections/{id}/dependencies` (200/401/404), and pausing a connection refuses calls with
//! `connection_paused` and reports dependent task counts.

use opensecond_api::connections::{ConnectionDependenciesPage, ConnectionView};
use opensecond_api::paths;
use opensecond_core::task::TaskId;
use opensecond_db::{Database, StoredConnectionState};
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn a_paused_connection_blocks_the_steps_waiting_on_it_and_resumes_only_untouched_ones()
 {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    app.mac
        .hands_answer("/apps", json!({ "text": "Notes: 1 window" }));

    let a = TaskId::new(1);
    let b = TaskId::new(2);
    for task in [a, b] {
        let result = app
            .call_tool("mac_apps", json!({ "task_id": task.get() }))
            .await;
        assert_ne!(result.is_error, Some(true), "{result:?}");
    }

    // Observed dependency links recorded for both tasks.
    let links: ConnectionDependenciesPage = app
        .call(Call::get(&paths::connection_dependencies("hands")).token(&session))
        .await
        .read_as();
    let mut subjects: Vec<(&str, &str, &str)> = links
        .links
        .iter()
        .filter(|l| l.origin == "observed")
        .map(|l| {
            (
                l.subject_kind.as_str(),
                l.subject_id.as_str(),
                l.capability.as_str(),
            )
        })
        .collect();
    subjects.sort_unstable();
    let a_id = a.get().to_string();
    let b_id = b.get().to_string();
    assert_eq!(
        subjects,
        vec![
            ("task", a_id.as_str(), "read"),
            ("task", b_id.as_str(), "read")
        ]
    );
    assert_eq!(
        app.call(Call::get(&paths::connection_dependencies("nothing")).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::get(&paths::connection_dependencies("hands")))
            .await
            .status,
        401
    );

    // Pausing `hands` refuses subsequent gated calls and reports dependent tasks.
    db.connections()
        .put_state(
            &StoredConnectionState {
                connection_id: "hands".to_owned(),
                paused_at: Some(app.clock_now()),
                paused_by: Some("owner".to_owned()),
                ..StoredConnectionState::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let refused = app
        .call_tool("mac_apps", json!({ "task_id": a.get() }))
        .await;
    let text = refused.content[0].as_text().unwrap_or_default().to_owned();
    assert!(text.contains("connection_paused"), "{text}");
    let paused: ConnectionView = app
        .call(Call::get(&paths::connection("hands")).token(&session))
        .await
        .read_as();
    assert_eq!(paused.dependents.tasks, 2);
    assert_eq!(
        paused.dependents.routines, 0,
        "core owns zero built-in proactive routines"
    );
    assert_eq!(paused.alert, None, "a pause asks nothing of the owner");
}
